//! Process priority class: lowering a background process and putting it
//! back (GO-033, ADR-022, docs/OPTIMIZATION_SAFETY.md §3 and §4).
//!
//! This module is narrow on purpose:
//!
//! - It only ever sets Below Normal, and only on a process that is at Normal.
//!   A process whose priority someone set on purpose is left alone.
//! - Realtime cannot be expressed. [`PriorityClass`] has no such value, a
//!   journal record that names it cannot be read, and a process found at
//!   Realtime is never touched.
//! - A target must be on an explicit approved list and must not be protected
//!   by `process-engine`. Both are checked before anything is read or written.
//!
//! The change itself goes through [`operation::apply`], so the original class
//! is in the journal before the new one is set, and it is restored by
//! [`OperationRestorer`] like every other module's change.

// Nothing calls `lower_priority` yet: the background-app policy (GO-035)
// chooses the targets, and Start wires it in. Recovery already uses the
// restorer.
#![allow(dead_code)]

use std::collections::HashSet;
use std::fmt;

use game_detection::ProcessInfo;
use optimizer_core::protocol::ModuleId;
use process_engine::{Classification, Context, Facts, Protection, classify};
use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::{CloseHandle, HANDLE, STILL_ACTIVE};
use windows::Win32::System::Threading::{
    ABOVE_NORMAL_PRIORITY_CLASS, BELOW_NORMAL_PRIORITY_CLASS, GetExitCodeProcess, GetPriorityClass,
    GetProcessTimes, HIGH_PRIORITY_CLASS, IDLE_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS, OpenProcess,
    PROCESS_ACCESS_RIGHTS, PROCESS_CREATION_FLAGS, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_SET_INFORMATION, SetPriorityClass,
};

use crate::journal::{ErrorInfo, Journal};
use crate::log::log_info;
use crate::operation::{self, ApplyOutcome, OpError, Operation, Recorded};

/// `REALTIME_PRIORITY_CLASS`. Named here only so it can be refused.
const WINDOWS_REALTIME: u32 = 0x100;

/// A priority class this product can set or restore. There is deliberately
/// no Realtime: a process at Realtime is refused, and nothing can ask for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PriorityClass {
    Idle,
    BelowNormal,
    Normal,
    AboveNormal,
    High,
}

impl PriorityClass {
    fn to_windows(self) -> PROCESS_CREATION_FLAGS {
        match self {
            Self::Idle => IDLE_PRIORITY_CLASS,
            Self::BelowNormal => BELOW_NORMAL_PRIORITY_CLASS,
            Self::Normal => NORMAL_PRIORITY_CLASS,
            Self::AboveNormal => ABOVE_NORMAL_PRIORITY_CLASS,
            Self::High => HIGH_PRIORITY_CLASS,
        }
    }

    /// `None` for Realtime and for any value this product does not manage.
    fn from_windows(value: u32) -> Option<Self> {
        [
            Self::Idle,
            Self::BelowNormal,
            Self::Normal,
            Self::AboveNormal,
            Self::High,
        ]
        .into_iter()
        .find(|class| class.to_windows().0 == value)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Idle => "Idle",
            Self::BelowNormal => "Below Normal",
            Self::Normal => "Normal",
            Self::AboveNormal => "Above Normal",
            Self::High => "High",
        }
    }
}

impl fmt::Display for PriorityClass {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// The only class this module sets, on background processes.
pub const LOWERED: PriorityClass = PriorityClass::BelowNormal;
/// The only class it will lower from. Anything else was set on purpose, by
/// the user or by the program itself, and is not ours to change.
pub const LOWERED_FROM: PriorityClass = PriorityClass::Normal;

/// A process, by ID and start time, so a reused ID is never mistaken for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Target {
    pub pid: u32,
    pub create_time: u64,
}

/// The executables the user or policy has approved for lowering, by file
/// name. Nothing outside it is touched, however it is classified.
#[derive(Clone, Debug, Default)]
pub struct Approved(HashSet<String>);

impl Approved {
    pub fn new<I, S>(names: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        Self(
            names
                .into_iter()
                .map(|n| n.as_ref().trim().to_lowercase())
                .filter(|n| !n.is_empty())
                .collect(),
        )
    }

    fn contains(&self, file_name: &str) -> bool {
        self.0.contains(&file_name.to_lowercase())
    }
}

/// Why a process was not lowered, as the skip reason.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    NotApproved(String),
    Protected(Protection),
    /// Its start time is unknown, so its ID could later belong to another
    /// program.
    NoIdentity,
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotApproved(name) => write!(f, "{name} is not on the approved list"),
            Self::Protected(protection) => protection.fmt(f),
            Self::NoIdentity => f.write_str(
                "its start time could not be read, so it could not be told apart \
                 from a later process with the same ID",
            ),
        }
    }
}

/// Policy: may this process be lowered at all? Pure; changes and reads
/// nothing in the system.
pub fn check(
    process: &ProcessInfo,
    facts: &Facts,
    ctx: &Context<'_>,
    approved: &Approved,
) -> Result<Target, Refusal> {
    let name = process.file_name();
    if !approved.contains(name) {
        return Err(Refusal::NotApproved(name.to_owned()));
    }
    // Before classification, which would also protect it, so this rule
    // does not depend on the classifier.
    if !process.key.create_time_known() {
        return Err(Refusal::NoIdentity);
    }
    if let Classification::Protected(protection) = classify(process, facts, ctx) {
        return Err(Refusal::Protected(protection));
    }
    Ok(Target {
        pid: process.key.pid,
        create_time: process.key.create_time,
    })
}

/// Lowers `process` to Below Normal for `session_id`, if policy allows and
/// it is at Normal. Skips, with the reason, anything else.
pub fn lower_priority(
    journal: &mut Journal,
    session_id: u64,
    process: &ProcessInfo,
    facts: &Facts,
    ctx: &Context<'_>,
    approved: &Approved,
) -> ApplyOutcome {
    let name = process.file_name();
    let target = match check(process, facts, ctx, approved) {
        Ok(target) => target,
        Err(refusal) => {
            // Most processes are simply not approved; logging each of them
            // would fill the log on every session.
            if !matches!(refusal, Refusal::NotApproved(_)) {
                log_info!("priority: skipped {name} ({}): {refusal}", process.key.pid);
            }
            return ApplyOutcome::Skipped(refusal.to_string());
        }
    };
    let op = ProcessPriority;
    match op.read(&target) {
        Ok(current) if current == LOWERED_FROM => {}
        Ok(current) => {
            let why = format!("its priority is {current}, which was set on purpose");
            log_info!("priority: skipped {name} ({}): {why}", target.pid);
            return ApplyOutcome::Skipped(why);
        }
        Err(OpError::Gone(why)) => {
            log_info!("priority: skipped {name} ({}): {why}", target.pid);
            return ApplyOutcome::Skipped(why);
        }
        Err(OpError::Failed(error)) => {
            return ApplyOutcome::Failed {
                error,
                record: None,
            };
        }
    }
    let outcome = operation::apply(journal, session_id, &op, &target, &LOWERED);
    log_info!("priority: {name} ({}): {outcome:?}", target.pid);
    outcome
}

/// Reads and sets one process's priority class.
pub struct ProcessPriority;

impl Operation for ProcessPriority {
    type Target = Target;
    type State = PriorityClass;

    fn module(&self) -> ModuleId {
        ModuleId::ProcessPriority
    }

    fn name(&self) -> &'static str {
        "set_priority_class"
    }

    fn read(&self, target: &Target) -> Result<PriorityClass, OpError> {
        let process = open(target, PROCESS_QUERY_LIMITED_INFORMATION)?;
        // SAFETY: a valid process handle with query access.
        let value = unsafe { GetPriorityClass(process.0) };
        if value == 0 {
            return Err(OpError::Failed(last_error("reading the priority")));
        }
        managed(value)
    }

    fn write(
        &self,
        _recorded: &Recorded,
        target: &Target,
        state: &PriorityClass,
    ) -> Result<(), OpError> {
        let process = open(
            target,
            PROCESS_SET_INFORMATION | PROCESS_QUERY_LIMITED_INFORMATION,
        )?;
        // SAFETY: a valid process handle with set access; the class is one
        // of the five this module manages.
        unsafe { SetPriorityClass(process.0, state.to_windows()) }
            .map_err(|e| OpError::Failed(win_error("setting the priority", &e)))
    }
}

/// A value read from Windows as a class this module manages.
fn managed(value: u32) -> Result<PriorityClass, OpError> {
    PriorityClass::from_windows(value).ok_or_else(|| {
        OpError::Gone(if value == WINDOWS_REALTIME {
            "it runs at Realtime priority, which is never changed".to_owned()
        } else {
            format!("its priority class ({value:#x}) is not one this product manages")
        })
    })
}

/// Opens the process, and confirms it is still the one in `target`.
fn open(target: &Target, access: PROCESS_ACCESS_RIGHTS) -> Result<Handle, OpError> {
    // SAFETY: plain Win32 call; the handle is closed by the guard.
    let handle = unsafe { OpenProcess(access, false, target.pid) }.map_err(|e| {
        if win32_code(&e) == 87 {
            // ERROR_INVALID_PARAMETER: no process has this ID.
            OpError::Gone("the process has ended".into())
        } else {
            OpError::Failed(win_error("opening the process", &e))
        }
    })?;
    let handle = Handle(handle);
    match creation_time(handle.0) {
        Some(time) if time == target.create_time => {}
        Some(_) => {
            return Err(OpError::Gone(
                "its process ID now belongs to a different program".into(),
            ));
        }
        None => {
            return Err(OpError::Failed(last_error(
                "confirming which process this is",
            )));
        }
    }
    let mut exit_code = 0u32;
    // SAFETY: a valid handle and an out-pointer.
    unsafe { GetExitCodeProcess(handle.0, &mut exit_code) }
        .map_err(|e| OpError::Failed(win_error("checking the process", &e)))?;
    if exit_code != STILL_ACTIVE.0 as u32 {
        return Err(OpError::Gone("the process has ended".into()));
    }
    Ok(handle)
}

fn creation_time(process: HANDLE) -> Option<u64> {
    let (mut created, mut exited, mut kernel, mut user) = Default::default();
    // SAFETY: four valid FILETIME out-pointers.
    unsafe { GetProcessTimes(process, &mut created, &mut exited, &mut kernel, &mut user) }.ok()?;
    Some((u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime))
}

struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle was returned open by the call that created it.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// The Win32 error code inside an `HRESULT` made from one.
fn win32_code(error: &windows::core::Error) -> u32 {
    let hr = error.code().0 as u32;
    if hr >> 16 == 0x8007 { hr & 0xFFFF } else { hr }
}

fn win_error(what: &str, error: &windows::core::Error) -> ErrorInfo {
    ErrorInfo::new(
        Some(win32_code(error)),
        format!("{what} failed: {}", error.message()),
    )
}

fn last_error(what: &str) -> ErrorInfo {
    win_error(what, &windows::core::Error::from_thread())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::journal::Status;
    use crate::operation::OperationRestorer;
    use game_detection::{ProcessKey, ProcessTracker, ProfileSet, sys};
    use process_engine::{AudioSessions, Foreground};
    use std::os::windows::io::AsRawHandle;
    use std::path::PathBuf;
    use std::process::{Child, Command, Stdio};

    /// A real, harmless process outside the Windows folder: a copy of ping
    /// that waits two minutes.
    struct Sleeper {
        child: Child,
        dir: PathBuf,
        name: String,
    }

    impl Sleeper {
        fn start(tag: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("go-prio-{}-{tag}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let name = format!("gotest-sleeper-{tag}.exe");
            let system = std::env::var("SystemRoot").unwrap_or(r"C:\Windows".into());
            std::fs::copy(
                PathBuf::from(system).join(r"System32\PING.EXE"),
                dir.join(&name),
            )
            .unwrap();
            let child = Command::new(dir.join(&name))
                .args(["-n", "120", "127.0.0.1"])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap();
            Self { child, dir, name }
        }

        fn handle(&self) -> HANDLE {
            HANDLE(self.child.as_raw_handle())
        }

        fn target(&self) -> Target {
            Target {
                pid: self.child.id(),
                create_time: creation_time(self.handle()).unwrap(),
            }
        }

        fn class(&self) -> u32 {
            // SAFETY: std's child handle has full access.
            unsafe { GetPriorityClass(self.handle()) }
        }

        fn set(&self, class: PROCESS_CREATION_FLAGS) {
            // SAFETY: as above.
            unsafe { SetPriorityClass(self.handle(), class) }.unwrap();
        }

        fn info(&self) -> ProcessInfo {
            sys::snapshot()
                .unwrap()
                .into_iter()
                .find(|p| p.key.pid == self.child.id())
                .expect("the sleeper is in the process list")
        }
    }

    impl Drop for Sleeper {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn lower(journal: &mut Journal, info: &ProcessInfo, approved: &Approved) -> ApplyOutcome {
        let snapshot = sys::snapshot().unwrap();
        // The session being optimised is this test's own.
        let user_session = snapshot
            .iter()
            .find(|p| p.key.pid == std::process::id())
            .and_then(|p| p.session_id);
        let mut tracker = ProcessTracker::new();
        tracker.reconcile(snapshot);
        let profiles = ProfileSet::default();
        let audio = AudioSessions::default();
        let ctx = Context {
            profiles: &profiles,
            tracker: &tracker,
            foreground: Foreground::Nothing,
            own_pid: std::process::id(),
            user_session,
            audio: Some(&audio),
        };
        let facts = process_engine::probe(info);
        lower_priority(journal, 1, info, &facts, &ctx, approved)
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("go-prio-j-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn normal() -> u32 {
        NORMAL_PRIORITY_CLASS.0
    }

    #[test]
    fn realtime_cannot_be_expressed_asked_for_or_touched() {
        // No class maps to Realtime, and Realtime maps to no class.
        for class in [
            PriorityClass::Idle,
            PriorityClass::BelowNormal,
            PriorityClass::Normal,
            PriorityClass::AboveNormal,
            PriorityClass::High,
        ] {
            assert_ne!(class.to_windows().0, WINDOWS_REALTIME);
            assert_eq!(
                PriorityClass::from_windows(class.to_windows().0),
                Some(class)
            );
        }
        assert_eq!(PriorityClass::from_windows(WINDOWS_REALTIME), None);
        // Policy lowers to Below Normal only.
        assert_eq!(LOWERED, PriorityClass::BelowNormal);
        // A record or policy file that names it cannot be read.
        for text in [
            "\"realtime\"",
            "\"REALTIME\"",
            "\"real_time\"",
            "256",
            "\"extreme\"",
        ] {
            assert!(
                serde_json::from_str::<PriorityClass>(text).is_err(),
                "{text}"
            );
        }
        // A process found at Realtime is never changed: applying skips it
        // and restoring leaves it.
        assert!(
            matches!(managed(WINDOWS_REALTIME), Err(OpError::Gone(why)) if why.contains("Realtime"))
        );
        assert!(matches!(managed(0x1234), Err(OpError::Gone(_))));
    }

    #[test]
    fn an_approved_process_at_normal_is_lowered_recorded_and_restored() {
        let sleeper = Sleeper::start("a");
        let info = sleeper.info();
        assert_eq!(sleeper.class(), normal());
        let dir = temp_dir("a");
        let mut journal = Journal::open(Some(&dir));

        let outcome = lower(&mut journal, &info, &Approved::new([&sleeper.name]));
        let ApplyOutcome::Applied { record } = outcome else {
            panic!("{outcome:?}");
        };
        assert_eq!(sleeper.class(), BELOW_NORMAL_PRIORITY_CLASS.0);

        // The original is on disk, with the identity of the process.
        let saved = Journal::open(Some(&dir));
        let r = saved.records().iter().find(|r| r.id == record).unwrap();
        assert_eq!(
            (r.status, r.module.known()),
            (Status::Applied, Some(ModuleId::ProcessPriority))
        );
        assert_eq!(r.original, serde_json::json!("normal"));
        assert_eq!(r.desired, serde_json::json!("below_normal"));
        assert_eq!(r.target["pid"], sleeper.child.id());

        let summary = journal.restore_incomplete(&[&OperationRestorer(ProcessPriority)]);
        assert_eq!((summary.restored, summary.remaining), (1, 0));
        assert_eq!(sleeper.class(), normal());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn recovery_after_the_service_dies_restores_the_priority() {
        let sleeper = Sleeper::start("b");
        let info = sleeper.info();
        let dir = temp_dir("b");
        {
            let mut journal = Journal::open(Some(&dir));
            let outcome = lower(&mut journal, &info, &Approved::new([&sleeper.name]));
            assert!(
                matches!(outcome, ApplyOutcome::Applied { .. }),
                "{outcome:?}"
            );
        } // the service dies here, the process keeps running lowered
        assert_eq!(sleeper.class(), BELOW_NORMAL_PRIORITY_CLASS.0);

        let mut journal = Journal::open(Some(&dir));
        let summary = journal.restore_incomplete(&[&OperationRestorer(ProcessPriority)]);
        assert_eq!((summary.restored, summary.remaining), (1, 0));
        assert_eq!(sleeper.class(), normal());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn restore_does_not_guess_when_the_priority_changed_or_the_process_ended() {
        let dir = temp_dir("c");
        let mut journal = Journal::open(Some(&dir));
        let changed = Sleeper::start("c1");
        let ended = Sleeper::start("c2");
        for sleeper in [&changed, &ended] {
            let outcome = lower(
                &mut journal,
                &sleeper.info(),
                &Approved::new([&sleeper.name]),
            );
            assert!(
                matches!(outcome, ApplyOutcome::Applied { .. }),
                "{outcome:?}"
            );
        }
        changed.set(HIGH_PRIORITY_CLASS); // someone else raised it meanwhile
        let mut ended = ended;
        ended.child.kill().unwrap();
        ended.child.wait().unwrap();

        let summary = journal.restore_incomplete(&[&OperationRestorer(ProcessPriority)]);
        assert_eq!((summary.not_restorable, summary.remaining), (2, 0));
        assert_eq!(
            changed.class(),
            HIGH_PRIORITY_CLASS.0,
            "the other change is kept"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_priority_set_on_purpose_is_left_alone() {
        let sleeper = Sleeper::start("d");
        let dir = temp_dir("d");
        let mut journal = Journal::open(Some(&dir));
        for class in [
            ABOVE_NORMAL_PRIORITY_CLASS,
            HIGH_PRIORITY_CLASS,
            IDLE_PRIORITY_CLASS,
        ] {
            sleeper.set(class);
            let outcome = lower(
                &mut journal,
                &sleeper.info(),
                &Approved::new([&sleeper.name]),
            );
            assert!(matches!(outcome, ApplyOutcome::Skipped(_)), "{outcome:?}");
            assert_eq!(sleeper.class(), class.0);
        }
        assert!(journal.records().is_empty(), "nothing was recorded");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn unapproved_protected_and_unidentified_processes_are_refused() {
        let sleeper = Sleeper::start("e");
        let dir = temp_dir("e");
        let mut journal = Journal::open(Some(&dir));

        // Not on the approved list, even though it is an ordinary program.
        let outcome = lower(&mut journal, &sleeper.info(), &Approved::new(["other.exe"]));
        assert!(
            matches!(&outcome, ApplyOutcome::Skipped(why) if why.contains("not on the approved list")),
            "{outcome:?}"
        );
        let outcome = lower(&mut journal, &sleeper.info(), &Approved::default());
        assert!(matches!(outcome, ApplyOutcome::Skipped(_)));

        // Approved, but protected: this very process, and the sleeper as if
        // it ran from the Windows folder.
        let own = sys::snapshot()
            .unwrap()
            .into_iter()
            .find(|p| p.key.pid == std::process::id())
            .unwrap();
        let mut in_windows = sleeper.info();
        let root = std::env::var("SystemRoot").unwrap();
        in_windows.image = format!(r"{root}\System32\{}", sleeper.name);
        for (info, expected) in [
            (&own, "protected (Game Optimizer)"),
            (
                &in_windows,
                "protected (Windows component): it runs from the Windows folder",
            ),
        ] {
            let outcome = lower(&mut journal, info, &Approved::new([info.file_name()]));
            assert!(
                matches!(&outcome, ApplyOutcome::Skipped(why) if why.starts_with(expected)),
                "{}: {outcome:?}",
                info.file_name()
            );
        }

        // Approved and ordinary, but its start time is unknown.
        let mut nameless = sleeper.info();
        nameless.key = ProcessKey::new(nameless.key.pid, 0);
        let outcome = lower(&mut journal, &nameless, &Approved::new([&sleeper.name]));
        assert_eq!(
            outcome,
            ApplyOutcome::Skipped(Refusal::NoIdentity.to_string())
        );

        assert_eq!(sleeper.class(), normal());
        assert!(journal.records().is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_reused_process_id_or_an_ended_process_is_never_touched() {
        let sleeper = Sleeper::start("f");
        let real = sleeper.target();
        let op = ProcessPriority;
        assert_eq!(op.read(&real), Ok(PriorityClass::Normal));

        // Same ID, another start time: a different program.
        let impostor = Target {
            create_time: real.create_time + 1,
            ..real
        };
        assert!(matches!(op.read(&impostor), Err(OpError::Gone(_))));
        let dir = temp_dir("f");
        let mut journal = Journal::open(Some(&dir));
        assert!(matches!(
            operation::apply(&mut journal, 1, &op, &impostor, &LOWERED),
            ApplyOutcome::Skipped(_)
        ));
        assert_eq!(sleeper.class(), normal());

        // An ID that no process has.
        let nobody = Target {
            pid: 0x7FFF_FFF0,
            create_time: 1,
        };
        assert!(matches!(op.read(&nobody), Err(OpError::Gone(_))));
        assert!(journal.records().is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_restorer_handles_priority_records_only() {
        let dir = temp_dir("g");
        let mut journal = Journal::open(Some(&dir));
        let sleeper = Sleeper::start("g");
        let outcome = lower(
            &mut journal,
            &sleeper.info(),
            &Approved::new([&sleeper.name]),
        );
        assert!(matches!(outcome, ApplyOutcome::Applied { .. }));
        let restorer = OperationRestorer(ProcessPriority);
        let record = journal.records()[0].clone();
        assert!(crate::journal::Restorer::handles(&restorer, &record));
        let mut other = record;
        other.operation = "something_else".into();
        assert!(!crate::journal::Restorer::handles(&restorer, &other));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
