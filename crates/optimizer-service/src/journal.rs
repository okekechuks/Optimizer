//! The recovery journal (GO-030, ADR-019, docs/OPTIMIZATION_SAFETY.md §6).
//!
//! Before a module changes anything on the system, it records the original
//! state here and the record is made durable. Only then may it apply the
//! change. If the service crashes or Windows restarts in the middle, the next
//! start finds the incomplete records and restores them before any new
//! session can begin.
//!
//! A record moves through a validated lifecycle:
//!
//! ```text
//! Recorded ──► Applied ──► Restored
//!    │            │
//!    │            └──────► RestoreFailed ──► Restored / NotRestorable
//!    ├──► NotApplied            (apply failed, nothing was changed)
//!    └──► Restored / RestoreFailed / NotRestorable
//! ```
//!
//! `Recorded` means the original is saved but the change may or may not have
//! happened (the crash could have come at either point), so recovery treats
//! it like `Applied`. Restoring must therefore be idempotent and must check
//! the target first: if it changed in the meantime or no longer exists, the
//! restorer reports `NotRestorable` rather than guessing (§6.4).
//!
//! Every change to the journal is a whole-file atomic replace: write a
//! temporary file, flush it to disk, then rename it over the old file with
//! write-through. The file is versioned, bounded in size, and kept in a
//! private folder that standard users cannot read.
//!
//! The bounds fit together: each part of a record is limited when it is
//! recorded and again when a file is loaded, the file is written compactly,
//! and the file limit is derived from the record limits. So a journal that
//! loads can always be saved again, including the change that marks a
//! restore as done.
//!
//! A journal that exists but cannot be read is never overwritten. It is
//! reported as unavailable, and no session starts until an administrator
//! fixes or deletes it and restarts the service, because it may hold the
//! only record of a change.

use std::collections::HashSet;
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::thread::sleep;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use optimizer_core::protocol::ModuleId;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION};
use windows::Win32::Storage::FileSystem::{
    MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
};
use windows::core::PCWSTR;

use crate::data_dir;
use crate::log::{log_error, log_info, log_warn};

/// The private folder inside the data folder.
pub const DIR_NAME: &str = "journal";
pub const FILE_NAME: &str = "journal.json";
pub const SCHEMA_VERSION: u32 = 1;

/// Records that still need restoring. New operations are refused beyond it.
/// The background policy uses up to two per program it throttles (ADR-032),
/// at most `background::MAX_THROTTLED` programs at a time, which leaves a
/// quarter of this for everything else.
pub const MAX_INCOMPLETE: usize = 1024;
/// Finished records kept for diagnostics; older ones are dropped on save.
const KEEP_FINISHED: usize = 64;
/// Each of a record's target, original and desired state, as compact JSON.
const MAX_STATE_BYTES: usize = 4 * 1024;
const MAX_TEXT_CHARS: usize = 500;
/// One record written compactly, at most: its three states, plus its other
/// fields with an error text of `MAX_TEXT_CHARS` characters (up to 6 bytes
/// each once escaped).
const MAX_RECORD_BYTES: usize = 3 * MAX_STATE_BYTES + 6 * 1024;
/// Larger files are refused. Derived from the record limits, so any journal
/// that passes them fits.
const MAX_FILE_BYTES: u64 = ((MAX_INCOMPLETE + KEEP_FINISHED) * MAX_RECORD_BYTES + 4096) as u64;
/// Session and record numbers beyond this are refused, so counting up can
/// never overflow, even from a hand-edited file.
const MAX_ID: u64 = 1 << 53;
/// An antivirus or backup program may hold the journal open for a moment,
/// which fails the rename; it is tried again this often.
const REPLACE_ATTEMPTS: u32 = 20;
const REPLACE_BACKOFF: Duration = Duration::from_millis(50);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// The original state is saved; the change may or may not have happened.
    Recorded,
    /// The change was made and verified.
    Applied,
    /// The original state was put back and verified.
    Restored,
    /// Applying failed and nothing was changed. Nothing to restore.
    NotApplied,
    /// Restoring was tried and failed. It is tried again.
    RestoreFailed,
    /// Restoring would be unsafe, for example because the target changed or
    /// no longer exists. Kept for diagnostics; nothing more is done.
    NotRestorable,
}

impl Status {
    /// Still needs restoring.
    pub fn is_incomplete(self) -> bool {
        matches!(self, Self::Recorded | Self::Applied | Self::RestoreFailed)
    }
}

/// Whether a record may move from `from` to `to`.
fn allowed(from: Status, to: Status) -> bool {
    use Status::*;
    matches!(
        (from, to),
        (
            Recorded,
            Applied | NotApplied | Restored | RestoreFailed | NotRestorable
        ) | (Applied, Restored | RestoreFailed | NotRestorable)
            | (RestoreFailed, Restored | RestoreFailed | NotRestorable)
    )
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ErrorInfo {
    /// A Windows error code, when there is one.
    pub code: Option<u32>,
    pub detail: String,
}

impl ErrorInfo {
    pub fn new(code: Option<u32>, detail: impl Into<String>) -> Self {
        Self {
            code,
            detail: detail.into().chars().take(MAX_TEXT_CHARS).collect(),
        }
    }
}

/// The module of a record. A journal written by a newer version may name a
/// module this version does not know. Such a record is kept and reported as
/// one nobody here can restore; it is not treated as a damaged file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Module {
    Known(ModuleId),
    Unknown(String),
}

impl Module {
    pub fn known(&self) -> Option<ModuleId> {
        match self {
            Self::Known(id) => Some(*id),
            Self::Unknown(_) => None,
        }
    }
}

impl fmt::Display for Module {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Known(id) => write!(f, "{id:?}"),
            Self::Unknown(name) => write!(f, "{name}"),
        }
    }
}

/// One reversible operation (§6.2).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Record {
    /// Unique in this journal, increasing.
    pub id: u64,
    pub session_id: u64,
    /// The category.
    pub module: Module,
    /// The kind of operation, for example `set_priority_class`. The module
    /// defines the kinds and the shape of the three states below.
    pub operation: String,
    /// Identity and validation data for the target, so a restorer can tell
    /// whether it is still the same target (for a process: PID and creation
    /// time).
    pub target: Value,
    pub original: Value,
    pub desired: Value,
    pub status: Status,
    /// Seconds since the Unix epoch.
    pub recorded_at: u64,
    pub applied_at: Option<u64>,
    /// When the record reached `Restored`, `NotApplied` or `NotRestorable`.
    pub finished_at: Option<u64>,
    pub error: Option<ErrorInfo>,
}

/// What a module hands over before it applies a change.
#[derive(Clone, Debug)]
pub struct NewRecord {
    pub session_id: u64,
    pub module: ModuleId,
    pub operation: String,
    pub target: Value,
    pub original: Value,
    pub desired: Value,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Contents {
    schema_version: u32,
    /// The highest session ID ever recorded, so IDs are not reused after a
    /// restart while records of earlier sessions still exist.
    last_session_id: u64,
    next_record_id: u64,
    records: Vec<Record>,
}

impl Contents {
    fn empty() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            last_session_id: 0,
            next_record_id: 1,
            records: Vec::new(),
        }
    }
}

#[derive(Debug)]
pub enum JournalError {
    /// The journal cannot be used; nothing may be applied.
    Unavailable(String),
    NotFound(u64),
    BadTransition {
        id: u64,
        from: Status,
        to: Status,
    },
    /// Too many records still need restoring.
    TooMany,
    /// A part of the record, or the whole file, is over its size limit.
    TooLarge(&'static str),
    BadOperation,
    /// A session or record number is out of range.
    OutOfRange(&'static str),
    Io(io::Error),
}

impl fmt::Display for JournalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable(why) => write!(f, "the recovery journal is unavailable: {why}"),
            Self::NotFound(id) => write!(f, "no journal record {id}"),
            Self::BadTransition { id, from, to } => {
                write!(f, "journal record {id} cannot go from {from:?} to {to:?}")
            }
            Self::TooMany => write!(f, "too many journal records still need restoring"),
            Self::TooLarge(what) => write!(f, "the journal {what} is too large"),
            Self::BadOperation => write!(f, "the operation name is not valid"),
            Self::OutOfRange(what) => write!(f, "the journal {what} is out of range"),
            Self::Io(err) => write!(f, "the journal could not be saved: {err}"),
        }
    }
}

impl std::error::Error for JournalError {}

impl From<io::Error> for JournalError {
    fn from(err: io::Error) -> Self {
        Self::Io(err)
    }
}

/// How a module undoes its operations. One restorer per module, registered
/// with the service, so recovery after a crash can restore records without
/// the module that wrote them being active.
pub trait Restorer: Send + Sync {
    /// Whether this restorer knows how to undo `record`.
    fn handles(&self, record: &Record) -> bool;

    /// Puts the original state back and verifies it. Must be safe to call
    /// again after a partial attempt, and must first check that the target
    /// is still the one in `record.target`.
    fn restore(&self, record: &Record) -> RestoreResult;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RestoreResult {
    Restored,
    /// Restoring would be unsafe; the reason is recorded.
    NotRestorable(String),
    /// Restoring failed; it is tried again later.
    Failed(ErrorInfo),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RestoreSummary {
    pub restored: usize,
    pub not_restorable: usize,
    pub failed: usize,
    /// No restorer in this build knows how to undo the record. It stays
    /// incomplete, for example after a downgrade.
    pub unknown: usize,
    /// Restored, but the new status could not be saved. Restoring is
    /// repeated at the next recovery.
    pub unsaved: usize,
    /// Records it was asked to restore that are still incomplete afterwards.
    pub remaining: usize,
}

enum Access {
    Ready(PathBuf),
    Unavailable(String),
}

pub struct Journal {
    access: Access,
    contents: Contents,
}

impl Journal {
    /// Opens the journal in `dir` (a prepared private folder), or reports it
    /// unavailable if there is no folder or the file cannot be used.
    pub fn open(dir: Option<&Path>) -> Self {
        let Some(dir) = dir else {
            return Self::unavailable("there is no private folder for it".into());
        };
        let file = dir.join(FILE_NAME);
        match load(&file) {
            Ok(contents) => Self {
                access: Access::Ready(file),
                contents,
            },
            Err(reason) => {
                log_error!("recovery journal {} not usable: {reason}", file.display());
                Self::unavailable(reason)
            }
        }
    }

    fn unavailable(reason: String) -> Self {
        Self {
            access: Access::Unavailable(reason),
            contents: Contents::empty(),
        }
    }

    /// Why the journal cannot be used, if it cannot.
    pub fn problem(&self) -> Option<&str> {
        match &self.access {
            Access::Ready(_) => None,
            Access::Unavailable(reason) => Some(reason),
        }
    }

    fn file(&self) -> Result<PathBuf, JournalError> {
        match &self.access {
            Access::Ready(file) => Ok(file.clone()),
            Access::Unavailable(reason) => Err(JournalError::Unavailable(reason.clone())),
        }
    }

    /// Every record, finished ones included. Tests and diagnostics only.
    #[cfg(test)]
    pub fn records(&self) -> &[Record] {
        &self.contents.records
    }

    /// The highest session ID recorded so far. A new session must use a
    /// higher one.
    pub fn last_session_id(&self) -> u64 {
        self.contents.last_session_id
    }

    /// Records that still need restoring.
    pub fn incomplete(&self) -> impl Iterator<Item = &Record> {
        self.contents
            .records
            .iter()
            .filter(|r| r.status.is_incomplete())
    }

    /// The newest session that still has records to restore.
    pub fn incomplete_session(&self) -> Option<u64> {
        self.incomplete().map(|r| r.session_id).max()
    }

    /// Saves the original state of a target before it is changed. Returns
    /// the record's ID once the record is on disk. If this fails, the change
    /// must not be made.
    pub fn begin(&mut self, new: NewRecord) -> Result<u64, JournalError> {
        let file = self.file()?;
        if !valid_name(&new.operation) {
            return Err(JournalError::BadOperation);
        }
        for (what, value) in [
            ("target", &new.target),
            ("original state", &new.original),
            ("desired state", &new.desired),
        ] {
            if !state_fits(value) {
                return Err(JournalError::TooLarge(what));
            }
        }
        if self.incomplete().count() >= MAX_INCOMPLETE {
            return Err(JournalError::TooMany);
        }
        // The same limit as on load, so a saved journal always loads again.
        if new.session_id >= MAX_ID {
            return Err(JournalError::OutOfRange("session number"));
        }

        let mut next = self.contents.clone();
        let id = next.next_record_id;
        if id >= MAX_ID {
            return Err(JournalError::OutOfRange("record number"));
        }
        next.next_record_id = id + 1;
        next.last_session_id = next.last_session_id.max(new.session_id);
        next.records.push(Record {
            id,
            session_id: new.session_id,
            module: Module::Known(new.module),
            operation: new.operation,
            target: new.target,
            original: new.original,
            desired: new.desired,
            status: Status::Recorded,
            recorded_at: now(),
            applied_at: None,
            finished_at: None,
            error: None,
        });
        self.commit(&file, next)?;
        Ok(id)
    }

    /// The change was made and verified.
    pub fn mark_applied(&mut self, id: u64) -> Result<(), JournalError> {
        self.transition(id, Status::Applied, None)
    }

    /// Applying failed and nothing was changed.
    pub fn mark_not_applied(&mut self, id: u64, error: ErrorInfo) -> Result<(), JournalError> {
        self.transition(id, Status::NotApplied, Some(error))
    }

    /// The original state was put back and verified.
    pub fn mark_restored(&mut self, id: u64) -> Result<(), JournalError> {
        self.transition(id, Status::Restored, None)
    }

    /// Restoring was tried and failed; it will be tried again.
    pub fn mark_restore_failed(&mut self, id: u64, error: ErrorInfo) -> Result<(), JournalError> {
        self.transition(id, Status::RestoreFailed, Some(error))
    }

    /// Restoring would be unsafe, so nothing is done.
    pub fn mark_not_restorable(&mut self, id: u64, reason: &str) -> Result<(), JournalError> {
        self.transition(
            id,
            Status::NotRestorable,
            Some(ErrorInfo::new(None, reason)),
        )
    }

    fn transition(
        &mut self,
        id: u64,
        to: Status,
        error: Option<ErrorInfo>,
    ) -> Result<(), JournalError> {
        let file = self.file()?;
        let mut next = self.contents.clone();
        let record = next
            .records
            .iter_mut()
            .find(|r| r.id == id)
            .ok_or(JournalError::NotFound(id))?;
        if !allowed(record.status, to) {
            return Err(JournalError::BadTransition {
                id,
                from: record.status,
                to,
            });
        }
        let at = now();
        record.status = to;
        // `ErrorInfo`'s fields are public, so the length is enforced here.
        record.error = error.map(|e| ErrorInfo::new(e.code, e.detail));
        match to {
            Status::Applied => record.applied_at = Some(at),
            Status::Restored | Status::NotApplied | Status::NotRestorable => {
                record.finished_at = Some(at);
            }
            Status::Recorded | Status::RestoreFailed => {}
        }
        self.commit(&file, next)
    }

    /// Saves `next` and, only if that worked, makes it the current state, so
    /// memory never gets ahead of the disk.
    fn commit(&mut self, file: &Path, mut next: Contents) -> Result<(), JournalError> {
        prune(&mut next);
        save(file, &next)?;
        self.contents = next;
        Ok(())
    }

    /// Restores every incomplete record, newest first, with the restorer
    /// that knows it. Records nobody knows stay incomplete.
    pub fn restore_incomplete(&mut self, restorers: &[&dyn Restorer]) -> RestoreSummary {
        let ids: Vec<u64> = self.incomplete().map(|r| r.id).collect();
        self.restore(&ids, restorers)
    }

    /// Restores the given records that are still incomplete, newest first,
    /// with the restorer that knows each. Used during a session for one
    /// program's changes; other records are left as they are.
    pub fn restore(&mut self, wanted: &[u64], restorers: &[&dyn Restorer]) -> RestoreSummary {
        let wanted: HashSet<u64> = wanted.iter().copied().collect();
        let mut summary = RestoreSummary::default();
        let mut ids: Vec<u64> = self
            .incomplete()
            .map(|r| r.id)
            .filter(|id| wanted.contains(id))
            .collect();
        ids.sort_unstable_by(|a, b| b.cmp(a));
        for id in ids {
            let Some(record) = self.contents.records.iter().find(|r| r.id == id).cloned() else {
                continue;
            };
            // A module this version does not know is never handed to a
            // restorer, even one with an operation of the same name: its
            // states may mean something else.
            let restorer = record
                .module
                .known()
                .and_then(|_| restorers.iter().find(|r| r.handles(&record)));
            let Some(restorer) = restorer else {
                log_warn!(
                    "journal record {id} ({} {}) cannot be restored by this version",
                    record.module,
                    record.operation
                );
                summary.unknown += 1;
                continue;
            };
            let (outcome, saved) = match restorer.restore(&record) {
                RestoreResult::Restored => {
                    summary.restored += 1;
                    ("restored".to_owned(), self.mark_restored(id))
                }
                RestoreResult::NotRestorable(reason) => {
                    summary.not_restorable += 1;
                    let saved = self.mark_not_restorable(id, &reason);
                    (format!("not restorable: {reason}"), saved)
                }
                RestoreResult::Failed(error) => {
                    summary.failed += 1;
                    let outcome = format!("restore failed: {}", error.detail);
                    (outcome, self.mark_restore_failed(id, error))
                }
            };
            log_info!(
                "journal record {id} (session {}, {} {}): {outcome}",
                record.session_id,
                record.module,
                record.operation
            );
            if let Err(err) = saved {
                log_error!("journal record {id}: {err}");
                summary.unsaved += 1;
            }
        }
        summary.remaining = self.incomplete().filter(|r| wanted.contains(&r.id)).count();
        summary
    }
}

/// An operation or module name: short, lowercase, digits and underscores.
fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

fn state_fits(value: &Value) -> bool {
    serde_json::to_string(value).is_ok_and(|s| s.len() <= MAX_STATE_BYTES)
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Drops the oldest finished records beyond the number kept. Records that
/// still need restoring are never dropped.
fn prune(contents: &mut Contents) {
    let mut finished: Vec<u64> = contents
        .records
        .iter()
        .filter(|r| !r.status.is_incomplete())
        .map(|r| r.id)
        .collect();
    if finished.len() > KEEP_FINISHED {
        finished.sort_unstable();
        let oldest_kept = finished[finished.len() - KEEP_FINISHED];
        contents
            .records
            .retain(|r| r.status.is_incomplete() || r.id >= oldest_kept);
    }
}

fn load(file: &Path) -> Result<Contents, String> {
    match fs::symlink_metadata(file) {
        Ok(_) => {}
        // No journal yet: nothing has ever been recorded.
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Contents::empty()),
        Err(err) => return Err(format!("it cannot be read: {err}")),
    }
    // The folder is secured, but a file that was already in it keeps its
    // owner, who could read and change it.
    data_dir::check_file(file)?;
    let meta = fs::metadata(file).map_err(|err| format!("it cannot be read: {err}"))?;
    if meta.len() > MAX_FILE_BYTES {
        return Err("the file is too large".into());
    }
    let text = fs::read_to_string(file).map_err(|err| format!("it cannot be read: {err}"))?;
    parse(&text)
}

fn parse(text: &str) -> Result<Contents, String> {
    // An administrator's editor (Notepad, Windows PowerShell) may have added
    // a byte order mark, which JSON parsers reject.
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let raw: Value =
        serde_json::from_str(text).map_err(|err| format!("it is not valid JSON: {err}"))?;
    // Checked before the full parse, so a newer file with more fields is
    // reported as a newer version, not as damaged.
    match raw.get("schema_version").and_then(Value::as_u64) {
        Some(v) if v == u64::from(SCHEMA_VERSION) => {}
        Some(v) => return Err(format!("it has schema version {v}, not {SCHEMA_VERSION}")),
        None => return Err("it has no schema version".into()),
    }
    let contents: Contents =
        serde_json::from_value(raw).map_err(|err| format!("it is not valid: {err}"))?;
    validate(&contents)?;
    Ok(contents)
}

fn validate(contents: &Contents) -> Result<(), String> {
    let mut seen = HashSet::new();
    for record in &contents.records {
        if !seen.insert(record.id) {
            return Err(format!("record {} appears twice", record.id));
        }
        if record.id >= contents.next_record_id {
            return Err(format!("record {} is newer than the journal", record.id));
        }
        if record.session_id > contents.last_session_id {
            return Err(format!(
                "record {} is from a session newer than the journal",
                record.id
            ));
        }
        if !valid_name(&record.operation) {
            return Err(format!("record {} has an invalid operation", record.id));
        }
        if let Module::Unknown(name) = &record.module
            && !valid_name(name)
        {
            return Err(format!("record {} has an invalid module", record.id));
        }
        // The same limits as when recording, so a journal that loads can
        // always be saved again.
        if ![&record.target, &record.original, &record.desired]
            .into_iter()
            .all(state_fits)
        {
            return Err(format!("record {} is over the size limit", record.id));
        }
        if record
            .error
            .as_ref()
            .is_some_and(|e| e.detail.chars().count() > MAX_TEXT_CHARS)
        {
            return Err(format!("record {} has too long an error text", record.id));
        }
    }
    // Below the limit, so the next session number (one more) can still be
    // recorded.
    if contents.next_record_id > MAX_ID || contents.last_session_id >= MAX_ID {
        return Err("its record or session numbers are out of range".into());
    }
    if contents.records.len() > MAX_INCOMPLETE + KEEP_FINISHED {
        return Err("it has too many records".into());
    }
    Ok(())
}

/// Writes `contents` so that a crash at any point leaves either the old file
/// or the new one, and so that the new one is on disk when this returns.
fn save(file: &Path, contents: &Contents) -> Result<(), JournalError> {
    // Compact, so the limits on each state describe what is written.
    let text = serde_json::to_vec(contents).map_err(io::Error::other)?;
    if text.len() as u64 > MAX_FILE_BYTES {
        return Err(JournalError::TooLarge("file"));
    }
    let tmp = file.with_extension("json.tmp");
    // A leftover or planted temporary file is removed first (a link is
    // removed, never followed), and the new one must not already exist.
    match fs::remove_file(&tmp) {
        Ok(()) => {}
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(err.into()),
    }
    let mut out = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
    out.write_all(&text)?;
    out.sync_all()?;
    drop(out);
    replace(&tmp, file)?;
    // Microsoft only documents MOVEFILE_WRITE_THROUGH for a move done as copy
    // and delete. Flushing the renamed file makes NTFS commit its metadata,
    // the rename included, before this returns.
    OpenOptions::new().write(true).open(file)?.sync_all()?;
    Ok(())
}

/// Renames `from` over `to`, returning only once the rename is on disk.
/// Tried again for a moment if another program has `to` open.
fn replace(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    let wide = |p: &Path| -> Vec<u16> { p.as_os_str().encode_wide().chain([0]).collect() };
    let target = to;
    let (from, to) = (wide(from), wide(to));
    let mut attempt = 1;
    loop {
        // SAFETY: both paths are NUL-terminated and outlive the call.
        let moved = unsafe {
            MoveFileExW(
                PCWSTR(from.as_ptr()),
                PCWSTR(to.as_ptr()),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        };
        match moved {
            // Access denied is also what a read-only file gives, which no
            // amount of waiting fixes, so that is not retried.
            Err(err)
                if attempt < REPLACE_ATTEMPTS
                    && (err.code() == ERROR_SHARING_VIOLATION.to_hresult()
                        || (err.code() == ERROR_ACCESS_DENIED.to_hresult()
                            && !read_only(target))) =>
            {
                attempt += 1;
                sleep(REPLACE_BACKOFF);
            }
            other => return other.map_err(io::Error::from),
        }
    }
}

fn read_only(file: &Path) -> bool {
    fs::metadata(file).is_ok_and(|m| m.permissions().readonly())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::process::Command;

    fn temp_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("go-journal-test-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn new_record(session_id: u64, original: &str) -> NewRecord {
        NewRecord {
            session_id,
            module: ModuleId::PowerScheme,
            operation: "set_text".into(),
            target: json!({"file": "state.txt"}),
            original: json!({"text": original}),
            desired: json!({"text": "changed"}),
        }
    }

    /// Stands in for the system: a text file that "applying" overwrites.
    struct FileRestorer(PathBuf);

    impl Restorer for FileRestorer {
        fn handles(&self, record: &Record) -> bool {
            record.operation == "set_text"
        }

        fn restore(&self, record: &Record) -> RestoreResult {
            let Some(text) = record.original["text"].as_str() else {
                return RestoreResult::NotRestorable("no original text".into());
            };
            match fs::write(&self.0, text) {
                Ok(()) => RestoreResult::Restored,
                Err(err) => RestoreResult::Failed(ErrorInfo::new(
                    err.raw_os_error().map(|c| c as u32),
                    err.to_string(),
                )),
            }
        }
    }

    #[test]
    fn a_record_is_on_disk_when_begin_returns() {
        let dir = temp_dir("durable");
        let mut journal = Journal::open(Some(&dir));
        assert!(journal.problem().is_none());
        let id = journal.begin(new_record(3, "original")).unwrap();

        // A second process opening the file sees it.
        let reopened = Journal::open(Some(&dir));
        let record = &reopened.records()[0];
        assert_eq!(record.id, id);
        assert_eq!(record.status, Status::Recorded);
        assert_eq!(record.original, json!({"text": "original"}));
        assert_eq!(reopened.last_session_id(), 3);
        assert_eq!(reopened.incomplete_session(), Some(3));
        let text = fs::read_to_string(dir.join(FILE_NAME)).unwrap();
        assert!(text.contains("\"schema_version\":1"), "{text}");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn lifecycle_is_validated() {
        let dir = temp_dir("lifecycle");
        let mut journal = Journal::open(Some(&dir));
        let id = journal.begin(new_record(1, "a")).unwrap();
        journal.mark_applied(id).unwrap();
        assert!(journal.records()[0].applied_at.is_some());
        journal
            .mark_restore_failed(id, ErrorInfo::new(Some(5), "denied"))
            .unwrap();
        assert_eq!(journal.records()[0].error.as_ref().unwrap().code, Some(5));
        assert!(
            journal.incomplete().count() == 1,
            "a failed restore is retried"
        );
        journal.mark_restored(id).unwrap();
        let record = &journal.records()[0];
        assert!(record.finished_at.is_some() && record.error.is_none());
        assert!(journal.incomplete().next().is_none());

        // A finished record cannot change again, and unknown IDs are refused.
        assert!(matches!(
            journal.mark_applied(id),
            Err(JournalError::BadTransition { .. })
        ));
        assert!(matches!(
            journal.mark_restored(99),
            Err(JournalError::NotFound(99))
        ));

        let failed = journal.begin(new_record(1, "b")).unwrap();
        journal
            .mark_not_applied(failed, ErrorInfo::new(None, "refused"))
            .unwrap();
        assert!(journal.incomplete().next().is_none());
        assert!(matches!(
            journal.mark_restored(failed),
            Err(JournalError::BadTransition { .. })
        ));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn nothing_is_applied_when_the_record_cannot_be_saved() {
        let dir = temp_dir("unsavable");
        let mut journal = Journal::open(Some(&dir));
        // A directory where the temporary file must go makes every save fail.
        fs::create_dir(dir.join("journal.json.tmp")).unwrap();
        assert!(matches!(
            journal.begin(new_record(1, "a")),
            Err(JournalError::Io(_))
        ));
        assert!(
            journal.records().is_empty(),
            "memory must not get ahead of disk"
        );
        assert!(!dir.join(FILE_NAME).exists());

        // Once saving works again, the same journal carries on.
        fs::remove_dir(dir.join("journal.json.tmp")).unwrap();
        let id = journal.begin(new_record(1, "a")).unwrap();
        fs::create_dir(dir.join("journal.json.tmp")).unwrap();
        assert!(journal.mark_applied(id).is_err());
        assert_eq!(journal.records()[0].status, Status::Recorded);
        fs::remove_dir(dir.join("journal.json.tmp")).unwrap();
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_unusable_journal_refuses_everything_and_is_left_alone() {
        // No folder.
        let mut none = Journal::open(None);
        assert!(none.problem().is_some());
        assert!(matches!(
            none.begin(new_record(1, "a")),
            Err(JournalError::Unavailable(_))
        ));

        for (name, content, expect) in [
            ("garbage", "{ not json", "not valid JSON"),
            (
                "newer",
                r#"{"schema_version":2,"things":[]}"#,
                "schema version 2",
            ),
            ("noversion", r#"{"records":[]}"#, "no schema version"),
            (
                "unknown",
                r#"{"schema_version":1,"last_session_id":0,"next_record_id":1,"records":[],"extra":1}"#,
                "not valid",
            ),
            (
                "future_record",
                r#"{"schema_version":1,"last_session_id":0,"next_record_id":1,"records":[
                    {"id":5,"session_id":0,"module":"power_scheme","operation":"x","target":null,
                     "original":null,"desired":null,"status":"applied","recorded_at":0,
                     "applied_at":null,"finished_at":null,"error":null}]}"#,
                "newer than the journal",
            ),
            (
                "huge_record_number",
                r#"{"schema_version":1,"last_session_id":0,"next_record_id":18446744073709551615,"records":[]}"#,
                "out of range",
            ),
            (
                "huge_session_number",
                r#"{"schema_version":1,"last_session_id":18446744073709551615,"next_record_id":1,"records":[]}"#,
                "out of range",
            ),
            (
                "bad_module_name",
                r#"{"schema_version":1,"last_session_id":0,"next_record_id":2,"records":[
                    {"id":1,"session_id":0,"module":"Bad Name","operation":"x","target":null,
                     "original":null,"desired":null,"status":"applied","recorded_at":0,
                     "applied_at":null,"finished_at":null,"error":null}]}"#,
                "invalid module",
            ),
        ] {
            let dir = temp_dir(name);
            fs::write(dir.join(FILE_NAME), content).unwrap();
            let mut journal = Journal::open(Some(&dir));
            let problem = journal
                .problem()
                .unwrap_or_else(|| panic!("{name} accepted"));
            assert!(problem.contains(expect), "{name}: {problem}");
            assert!(journal.begin(new_record(1, "a")).is_err());
            assert!(journal.restore_incomplete(&[]).remaining == 0);
            assert_eq!(
                fs::read_to_string(dir.join(FILE_NAME)).unwrap(),
                content,
                "{name}"
            );
            fs::remove_dir_all(&dir).unwrap();
        }
    }

    #[test]
    fn a_record_of_an_unknown_module_is_kept_not_treated_as_damage() {
        // As written by a newer version that has a module this one lacks.
        let dir = temp_dir("unknown-module");
        let text = r#"{"schema_version":1,"last_session_id":3,"next_record_id":2,"records":[
            {"id":1,"session_id":3,"module":"future_module","operation":"set_text",
             "target":null,"original":{"text":"x"},"desired":null,"status":"applied",
             "recorded_at":0,"applied_at":0,"finished_at":null,"error":null}]}"#;
        fs::write(dir.join(FILE_NAME), text).unwrap();
        let mut journal = Journal::open(Some(&dir));
        assert!(journal.problem().is_none(), "{:?}", journal.problem());
        assert_eq!(journal.records()[0].module.known(), None);
        // A careless restorer that matches the operation name alone must
        // still never see it: the journal keeps unknown modules from all
        // restorers.
        struct ByOperation;
        impl Restorer for ByOperation {
            fn handles(&self, record: &Record) -> bool {
                record.operation == "set_text"
            }
            fn restore(&self, _: &Record) -> RestoreResult {
                panic!("must not be called");
            }
        }
        let summary = journal.restore_incomplete(&[&ByOperation]);
        assert_eq!((summary.unknown, summary.remaining), (1, 1));
        assert_eq!(fs::read_to_string(dir.join(FILE_NAME)).unwrap(), text);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn numbers_at_the_limit_are_refused_without_wrapping() {
        let dir = temp_dir("numbers");
        // A session number at the limit could never be followed by another,
        // so it is refused on load; one below it loads.
        let at_limit = format!(
            r#"{{"schema_version":1,"last_session_id":{MAX_ID},"next_record_id":1,"records":[]}}"#
        );
        fs::write(dir.join(FILE_NAME), &at_limit).unwrap();
        let refused = Journal::open(Some(&dir));
        assert!(refused.problem().unwrap().contains("out of range"));

        let last = MAX_ID - 1;
        let text = format!(
            r#"{{"schema_version":1,"last_session_id":{last},"next_record_id":{MAX_ID},"records":[]}}"#
        );
        fs::write(dir.join(FILE_NAME), &text).unwrap();
        let mut journal = Journal::open(Some(&dir));
        assert!(journal.problem().is_none(), "{:?}", journal.problem());
        assert!(matches!(
            journal.begin(new_record(1, "a")),
            Err(JournalError::OutOfRange("record number"))
        ));
        for session in [MAX_ID, MAX_ID + 1] {
            assert!(matches!(
                journal.begin(new_record(session, "a")),
                Err(JournalError::OutOfRange("session number"))
            ));
        }
        assert!(journal.records().is_empty());
        assert_eq!(fs::read_to_string(dir.join(FILE_NAME)).unwrap(), text);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_journal_at_every_limit_can_still_be_saved_and_updated() {
        let dir = temp_dir("worst-case");
        // Control characters are the largest once escaped: 6 bytes each.
        let heavy = Value::String("\u{1}".repeat((MAX_STATE_BYTES - 2) / 6));
        assert!(state_fits(&heavy));
        let error = || {
            Some(ErrorInfo {
                code: Some(u32::MAX),
                detail: "\u{1}".repeat(MAX_TEXT_CHARS),
            })
        };
        let record = |n: usize, status: Status| Record {
            id: MAX_ID - 1 - n as u64,
            session_id: MAX_ID - 1,
            module: Module::Unknown("m".repeat(64)),
            operation: "o".repeat(64),
            target: heavy.clone(),
            original: heavy.clone(),
            desired: heavy.clone(),
            status,
            recorded_at: u64::MAX,
            applied_at: Some(u64::MAX),
            finished_at: Some(u64::MAX),
            error: error(),
        };
        let mut records: Vec<Record> = (0..MAX_INCOMPLETE)
            .map(|n| record(n, Status::RestoreFailed))
            .collect();
        records.extend((0..KEEP_FINISHED).map(|n| record(MAX_INCOMPLETE + n, Status::Restored)));
        let contents = Contents {
            schema_version: SCHEMA_VERSION,
            last_session_id: MAX_ID - 1,
            next_record_id: MAX_ID,
            records,
        };
        let file = dir.join(FILE_NAME);
        save(&file, &contents).expect("the largest allowed journal must fit");
        let size = fs::metadata(&file).unwrap().len();
        assert!(size <= MAX_FILE_BYTES, "{size} > {MAX_FILE_BYTES}");

        // It loads, and the change that records a restore still fits.
        let mut journal = Journal::open(Some(&dir));
        assert!(journal.problem().is_none(), "{:?}", journal.problem());
        let id = journal.incomplete().next().unwrap().id;
        journal.mark_restored(id).unwrap();
        let other = journal.incomplete().next().unwrap().id;
        journal
            .mark_restore_failed(other, ErrorInfo::new(Some(1), "\u{1}".repeat(2000)))
            .unwrap();
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_save_is_retried_while_another_program_holds_the_file() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = temp_dir("held");
        let mut journal = Journal::open(Some(&dir));
        let id = journal.begin(new_record(1, "a")).unwrap();
        // Like a virus scanner: the file is open, and nothing may replace it.
        let held = OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(dir.join(FILE_NAME))
            .unwrap();
        let release = std::thread::spawn(move || {
            // Well inside the retry budget, so a slow machine does not fail it.
            sleep(Duration::from_millis(150));
            drop(held);
        });
        journal
            .mark_applied(id)
            .expect("the save should be retried");
        release.join().unwrap();
        assert_eq!(
            Journal::open(Some(&dir)).records()[0].status,
            Status::Applied
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_read_only_journal_fails_at_once_instead_of_being_retried() {
        let dir = temp_dir("read-only");
        let mut journal = Journal::open(Some(&dir));
        let id = journal.begin(new_record(1, "a")).unwrap();
        let file = dir.join(FILE_NAME);
        let mut permissions = fs::metadata(&file).unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&file, permissions.clone()).unwrap();

        let started = std::time::Instant::now();
        assert!(journal.mark_applied(id).is_err());
        let took = started.elapsed();
        assert!(took < REPLACE_BACKOFF * 4, "retried for {took:?}");

        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        fs::set_permissions(&file, permissions).unwrap();
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_hand_edited_file_with_a_byte_order_mark_is_accepted() {
        let dir = temp_dir("bom");
        let mut journal = Journal::open(Some(&dir));
        journal.begin(new_record(3, "a")).unwrap();
        let text = fs::read_to_string(dir.join(FILE_NAME)).unwrap();
        fs::write(dir.join(FILE_NAME), format!("\u{feff}{text}")).unwrap();
        let reopened = Journal::open(Some(&dir));
        assert!(reopened.problem().is_none(), "{:?}", reopened.problem());
        assert_eq!(reopened.records().len(), 1);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_leftover_temporary_file_is_ignored() {
        let dir = temp_dir("leftover");
        let mut journal = Journal::open(Some(&dir));
        let id = journal.begin(new_record(1, "a")).unwrap();
        // As left by a crash after writing the temporary file, before the rename.
        fs::write(dir.join("journal.json.tmp"), "{ half a fi").unwrap();
        let mut reopened = Journal::open(Some(&dir));
        assert!(reopened.problem().is_none());
        assert_eq!(reopened.records()[0].id, id);
        reopened.mark_applied(id).unwrap();
        assert_eq!(
            Journal::open(Some(&dir)).records()[0].status,
            Status::Applied
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn records_and_files_are_bounded() {
        let dir = temp_dir("bounds");
        let mut journal = Journal::open(Some(&dir));
        let mut big = new_record(1, "a");
        big.original = json!({"text": "x".repeat(MAX_STATE_BYTES)});
        assert!(matches!(journal.begin(big), Err(JournalError::TooLarge(_))));
        let mut bad = new_record(1, "a");
        bad.operation = "Set Priority".into();
        assert!(matches!(
            journal.begin(bad),
            Err(JournalError::BadOperation)
        ));

        // Finished records are dropped oldest first; incomplete ones never.
        let keep = journal.begin(new_record(1, "keep")).unwrap();
        for i in 0..KEEP_FINISHED + 10 {
            let id = journal.begin(new_record(2, &format!("{i}"))).unwrap();
            journal.mark_restored(id).unwrap();
        }
        let finished = journal
            .records()
            .iter()
            .filter(|r| !r.status.is_incomplete())
            .count();
        assert_eq!(finished, KEEP_FINISHED);
        assert!(
            journal.records().iter().any(|r| r.id == keep),
            "incomplete record dropped"
        );
        assert_eq!(journal.last_session_id(), 2);

        // Too many records waiting to be restored.
        let dir2 = temp_dir("bounds2");
        let mut full = Journal::open(Some(&dir2));
        for _ in 0..MAX_INCOMPLETE {
            full.begin(new_record(1, "a")).unwrap();
        }
        assert!(matches!(
            full.begin(new_record(1, "a")),
            Err(JournalError::TooMany)
        ));
        assert!(
            Journal::open(Some(&dir2)).problem().is_none(),
            "a full journal must still load"
        );
        fs::remove_dir_all(&dir).unwrap();
        fs::remove_dir_all(&dir2).unwrap();
    }

    #[test]
    fn recovery_restores_newest_first_and_keeps_what_it_cannot() {
        let dir = temp_dir("recovery");
        let state = dir.join("state.txt");
        let mut journal = Journal::open(Some(&dir));
        let first = journal.begin(new_record(4, "first")).unwrap();
        let second = journal.begin(new_record(4, "second")).unwrap();
        journal.mark_applied(second).unwrap();
        let mut other = new_record(4, "other");
        other.operation = "something_else".into();
        let unknown = journal.begin(other).unwrap();
        let mut broken = new_record(4, "x");
        broken.original = json!({"no_text": true});
        let unsafe_id = journal.begin(broken).unwrap();

        let restorer = FileRestorer(state.clone());
        let summary = journal.restore_incomplete(&[&restorer]);
        assert_eq!(
            summary,
            RestoreSummary {
                restored: 2,
                not_restorable: 1,
                failed: 0,
                unknown: 1,
                unsaved: 0,
                remaining: 1,
            }
        );
        let status = |id: u64| {
            journal
                .records()
                .iter()
                .find(|r| r.id == id)
                .unwrap()
                .status
        };
        assert_eq!(status(first), Status::Restored);
        assert_eq!(status(second), Status::Restored);
        assert_eq!(status(unsafe_id), Status::NotRestorable);
        assert_eq!(
            status(unknown),
            Status::Recorded,
            "an unknown record stays pending"
        );
        // Newest first: the oldest record's value is what remains.
        assert_eq!(fs::read_to_string(&state).unwrap(), "first");
        assert_eq!(journal.incomplete_session(), Some(4));

        // A restorer that fails leaves the record to be retried.
        let blocked = FileRestorer(dir.join("missing-dir").join("state.txt"));
        let mut retry = Journal::open(Some(&dir));
        let id = retry.begin(new_record(5, "again")).unwrap();
        let summary = retry.restore_incomplete(&[&blocked]);
        assert_eq!((summary.failed, summary.remaining), (1, 2));
        assert_eq!(
            retry.records().iter().find(|r| r.id == id).unwrap().status,
            Status::RestoreFailed
        );
        let summary = retry.restore_incomplete(&[&restorer]);
        assert_eq!(summary.restored, 1);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_targeted_restore_touches_only_the_records_named() {
        let dir = temp_dir("targeted");
        let state = dir.join("state.txt");
        let mut journal = Journal::open(Some(&dir));
        let kept = journal.begin(new_record(6, "kept")).unwrap();
        let undone = journal.begin(new_record(6, "undone")).unwrap();
        journal.mark_applied(undone).unwrap();
        let restorer = FileRestorer(state.clone());
        // A finished record or an unknown ID named again is ignored.
        let summary = journal.restore(&[undone, 999], &[&restorer]);
        assert_eq!((summary.restored, summary.remaining), (1, 0));
        let summary = journal.restore(&[undone], &[&restorer]);
        assert_eq!(summary, RestoreSummary::default());
        let status = |id: u64| {
            journal
                .records()
                .iter()
                .find(|r| r.id == id)
                .unwrap()
                .status
        };
        assert_eq!(status(undone), Status::Restored);
        assert_eq!(status(kept), Status::Recorded);
        assert_eq!(fs::read_to_string(&state).unwrap(), "undone");
        fs::remove_dir_all(&dir).unwrap();
    }

    /// Runs as a child process of `crashes_at_every_step_are_recovered`:
    /// does a journalled change and kills itself at the chosen point.
    #[test]
    fn crash_child() {
        let Ok(point) = std::env::var("GO_JOURNAL_CRASH") else {
            return;
        };
        let dir = PathBuf::from(std::env::var("GO_JOURNAL_DIR").unwrap());
        let state = dir.join("state.txt");
        let mut journal = Journal::open(Some(&dir));
        let original = fs::read_to_string(&state).unwrap();

        let id = journal.begin(new_record(7, &original)).unwrap();
        if point == "after_record" {
            std::process::abort();
        }
        fs::write(&state, "changed").unwrap();
        if point == "after_apply" {
            std::process::abort();
        }
        journal.mark_applied(id).unwrap();
        if point == "after_mark" {
            std::process::abort();
        }
        // Restoring starts, and the process dies before it is recorded.
        fs::write(&state, &original).unwrap();
        if point == "during_restore" {
            std::process::abort();
        }
    }

    #[test]
    fn crashes_at_every_step_are_recovered() {
        for (point, status_after_crash) in [
            ("after_record", Status::Recorded),
            ("after_apply", Status::Recorded),
            ("after_mark", Status::Applied),
            ("during_restore", Status::Applied),
        ] {
            let dir = temp_dir(point);
            let state = dir.join("state.txt");
            fs::write(&state, "original").unwrap();

            let exit = Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "journal::tests::crash_child", "--test-threads=1"])
                .env("GO_JOURNAL_CRASH", point)
                .env("GO_JOURNAL_DIR", &dir)
                .output()
                .unwrap();
            assert!(!exit.status.success(), "{point}: the child must die");

            // The service starts again.
            let mut journal = Journal::open(Some(&dir));
            assert!(journal.problem().is_none(), "{point}");
            assert_eq!(journal.records().len(), 1, "{point}");
            assert_eq!(journal.records()[0].status, status_after_crash, "{point}");
            assert_eq!(journal.incomplete_session(), Some(7), "{point}");
            assert_eq!(
                journal.last_session_id(),
                7,
                "{point}: IDs must not be reused"
            );

            let summary = journal.restore_incomplete(&[&FileRestorer(state.clone())]);
            assert_eq!((summary.restored, summary.remaining), (1, 0), "{point}");
            assert_eq!(fs::read_to_string(&state).unwrap(), "original", "{point}");
            assert_eq!(journal.records()[0].status, Status::Restored, "{point}");
            assert!(
                Journal::open(Some(&dir)).incomplete().next().is_none(),
                "{point}"
            );
            fs::remove_dir_all(&dir).unwrap();
        }
    }
}
