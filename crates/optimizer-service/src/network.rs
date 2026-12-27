//! The network block of a session (ADR-031, GO-044 to GO-046).
//!
//! A [`Blocker`] keeps the plan of `process_engine::network` in force while
//! a session runs: every program file the plan blocks gets a pair of WFP
//! filters (IPv4 and IPv6) that refuse its connections out of the PC, and a
//! file the plan keeps online again, or the user puts on the keep-online
//! list, gets them taken away. Connections to this PC itself are left alone,
//! so a program still talks to its own helpers.
//!
//! Nothing here needs the recovery journal. The filters live in the
//! service's dynamic WFP session, so Windows removes them when the session
//! is closed, when the service stops and when it crashes (ADR-028). What
//! can fail is only knowing that: [`Blocker::stop`] reports what Windows
//! still lists afterwards.
//!
//! A filter names a file by its native path, the form the process list
//! gives. A program blocked once stays blocked for the rest of the session,
//! after it exits too, so a restart does not get it through.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io;

use game_detection::{ProcessInfo, ProcessKey, ProcessTracker, ProfileSet, sys};
use network_engine::session::{NetworkSession, Problem, Release};
use network_engine::wfp::{self, Action, Condition, FilterSpec, Layer};
use optimizer_core::protocol::{
    MAX_NETWORK_NAMES, ModuleId, ModuleReport, NetworkPreview, NetworkStatus,
};
use process_engine::network::{self, KeepOnline, Plan, Scope};
use process_engine::{Context, Facts, Foreground};
use windows::core::GUID;

use crate::log::{log_info, log_warn};

/// What blocks one program file. [`Wfp`] in the service, a fake in tests.
pub trait Rules {
    /// One rule, as needed to remove it again.
    type Rule: PartialEq;
    /// Blocks connections out of the PC by the program file at `image`, a
    /// native path. All or nothing.
    fn block(&mut self, image: &str) -> Result<Vec<Self::Rule>, String>;
    /// Removes rules that [`block`](Self::block) added.
    fn unblock(&mut self, rules: &[Self::Rule]) -> Result<(), String>;
    /// The rules of this product that Windows lists now.
    fn listed(&mut self) -> Result<Vec<Self::Rule>, Problem>;
    /// Removes every rule and closes, then says what Windows still lists.
    fn release(&mut self) -> Release;
    /// Other programs' rules that Windows weighs before this product's and
    /// that can let through what it blocks (GO-047). Only read.
    fn contenders(&mut self) -> Result<Vec<wfp::Contender>, Problem> {
        Ok(Vec::new())
    }
}

impl<T: Rules + ?Sized> Rules for Box<T> {
    type Rule = T::Rule;

    fn block(&mut self, image: &str) -> Result<Vec<Self::Rule>, String> {
        (**self).block(image)
    }

    fn unblock(&mut self, rules: &[Self::Rule]) -> Result<(), String> {
        (**self).unblock(rules)
    }

    fn listed(&mut self) -> Result<Vec<Self::Rule>, Problem> {
        (**self).listed()
    }

    fn release(&mut self) -> Release {
        (**self).release()
    }

    fn contenders(&mut self) -> Result<Vec<wfp::Contender>, Problem> {
        (**self).contenders()
    }
}

/// The rules a session's blocker uses.
pub type SessionRules = Box<dyn Rules<Rule = GUID> + Send>;

/// Opens the rules of a new session: [`Wfp::open`] in the service.
pub type OpenRules = Box<dyn Fn() -> Result<SessionRules, Problem> + Send + Sync>;

/// The service's [`OpenRules`].
pub fn open_wfp() -> OpenRules {
    Box::new(|| Wfp::open().map(|wfp| Box::new(wfp) as SessionRules))
}

/// The service's WFP session.
pub struct Wfp {
    session: NetworkSession,
}

impl Wfp {
    /// Opens a dynamic WFP session. Nothing is blocked yet.
    pub fn open() -> Result<Self, Problem> {
        let mut session = NetworkSession::default();
        session.start()?;
        Ok(Self { session })
    }
}

impl Rules for Wfp {
    type Rule = GUID;

    fn block(&mut self, image: &str) -> Result<Vec<GUID>, String> {
        let engine = self
            .session
            .engine()
            .ok_or("the network session is closed")?;
        with_block_specs(image, |specs| engine.add_filters(specs)).map_err(|e| e.to_string())
    }

    fn unblock(&mut self, rules: &[GUID]) -> Result<(), String> {
        let engine = self
            .session
            .engine()
            .ok_or("the network session is closed")?;
        engine.delete_filters(rules).map_err(|e| e.to_string())
    }

    /// Asked through a new look at Windows, not through this session: after
    /// the Base Filtering Engine restarts, the session's handle is dead.
    fn listed(&mut self) -> Result<Vec<GUID>, Problem> {
        let inventory = wfp::inventory().map_err(|e| Problem::from(&e))?;
        Ok(inventory.filters.into_iter().map(|f| f.key).collect())
    }

    fn release(&mut self) -> Release {
        self.session.stop()
    }

    fn contenders(&mut self) -> Result<Vec<wfp::Contender>, Problem> {
        wfp::contenders().map_err(|e| Problem::from(&e))
    }
}

/// Another program's rule, for the log: its provider, its name and what it
/// names.
fn describe_contender(c: &wfp::Contender) -> String {
    let provider = c.provider.as_deref().unwrap_or("no provider");
    // The file name only: the path can hold the user's account name.
    let scope = match c.apps.len() {
        0 => "any program".to_owned(),
        1 => c.apps[0].rsplit('\\').next().unwrap_or_default().to_owned(),
        n => format!("{n} programs"),
    };
    format!("{provider}: \"{}\" ({:?}, {scope})", c.name, c.layer)
}

/// Hands `add` the rules that block the program file at `image`, a native
/// path: its connections out of the PC, over IPv4 and over IPv6. Each names
/// the program: a rule that did not would cut every program off (GO-048).
fn with_block_specs<T>(image: &str, add: impl FnOnce(&[FilterSpec<'_>]) -> T) -> T {
    let conditions = [Condition::NativeApp(image), Condition::NotLoopback];
    add(&[
        FilterSpec {
            name: "Game Optimizer: no internet for this program (IPv4)",
            layer: Layer::ConnectV4,
            action: Action::Block,
            conditions: &conditions,
        },
        FilterSpec {
            name: "Game Optimizer: no internet for this program (IPv6)",
            layer: Layer::ConnectV6,
            action: Action::Block,
            conditions: &conditions,
        },
    ])
}

/// One blocked program file.
struct Blocked<T> {
    /// The file name, lowercase.
    name: String,
    rules: Vec<T>,
}

/// Lists the processes running now: [`sys::snapshot`] in the service.
type Look = Box<dyn Fn() -> io::Result<Vec<ProcessInfo>> + Send>;

/// The network block of one session.
pub struct Blocker<R: Rules> {
    rules: R,
    keep: KeepOnline,
    /// The user's Windows session: only its programs are blocked.
    user_session: u32,
    own_pid: u32,
    /// By image path, lowercase.
    blocked: BTreeMap<String, Blocked<R::Rule>>,
    /// Files that could not be blocked, by image path, lowercase, with their
    /// file name. Not tried again in this session.
    failed: BTreeMap<String, String>,
    /// Program files the last plan kept online.
    kept: u32,
    /// What the system said about each process, read once, or a second time
    /// if it could not be read.
    facts: HashMap<ProcessKey, Facts>,
    /// The processes that kept a blocked file online on the last pass only
    /// because they could not be read.
    unsure: HashSet<ProcessKey>,
    /// Asked before such a process lifts a block: the tracker can be behind.
    look: Look,
    /// The user released the network (GO-046), or the rules were given up.
    released: bool,
    /// What the plan blocks (ADR-041).
    scope: Scope,
    /// Other programs' rules that let through what this block refuses, as
    /// last found, described.
    overriders: Vec<String>,
    /// Callouts that might were logged: once a session.
    callouts_logged: bool,
}

impl<R: Rules> Blocker<R> {
    pub fn new(rules: R, keep: KeepOnline, user_session: u32, scope: Scope) -> Self {
        Self {
            rules,
            keep,
            user_session,
            own_pid: std::process::id(),
            blocked: BTreeMap::new(),
            failed: BTreeMap::new(),
            kept: 0,
            facts: HashMap::new(),
            unsure: HashSet::new(),
            look: Box::new(sys::snapshot),
            released: false,
            scope,
            overriders: Vec::new(),
            callouts_logged: false,
        }
    }

    /// How many programs the user put on the keep-online list.
    pub fn keep_list_len(&self) -> usize {
        self.keep.added().count()
    }

    /// Brings the rules in line with the processes running now: blocks the
    /// files the plan blocks that are not blocked yet, and lifts the block
    /// of files it now keeps online. `probe` reads a process's facts
    /// (`process_engine::probe`); each process is probed once, and once more
    /// if it could not be read while its file is blocked. Returns whether
    /// anything the status shows changed.
    pub fn update(
        &mut self,
        session_id: u64,
        tracker: &ProcessTracker,
        profiles: &ProfileSet,
        mut probe: impl FnMut(&ProcessInfo) -> Facts,
    ) -> bool {
        if self.released {
            return false;
        }
        let running: HashSet<ProcessKey> = tracker.iter().map(|p| p.key).collect();
        let unsure_before = std::mem::take(&mut self.unsure);
        // A process that could not be read is read again: it may be now.
        self.facts
            .retain(|key, _| running.contains(key) && !unsure_before.contains(key));
        let plan = {
            let ctx = context(profiles, tracker, self.own_pid, self.user_session);
            let facts = &mut self.facts;
            let scope = self.scope;
            network::plan_in(
                scope,
                tracker.iter(),
                // Holding updates alone decides by file name: no process is
                // opened.
                |p| match scope {
                    Scope::Everything => *facts.entry(p.key).or_insert_with(|| probe(p)),
                    Scope::UpdatersOnly => Facts::default(),
                },
                &ctx,
                &self.keep,
            )
        };
        let before = (self.blocked.len(), self.failed.len(), self.kept);
        let mut newly = Vec::new();
        // The processes running now, listed only if a lift asks for them.
        let mut now = None;
        for file in plan.files() {
            let key = file.image.to_lowercase();
            match &file.keep {
                None if !self.blocked.contains_key(&key) && !self.failed.contains_key(&key) => {
                    match self.rules.block(&file.image) {
                        Ok(rules) => {
                            newly.push(file.name.clone());
                            self.blocked.insert(
                                key,
                                Blocked {
                                    name: file.name.clone(),
                                    rules,
                                },
                            );
                        }
                        Err(why) => {
                            // The name only: the path can hold the user's
                            // account name.
                            log_warn!(
                                "session {session_id}: network: could not block {}: {why}",
                                file.name
                            );
                            self.failed.insert(key, file.name.clone());
                        }
                    }
                }
                Some(why) if self.blocked.contains_key(&key) => {
                    // A process that exited while it was inspected cannot be
                    // read either, and its exit can reach the tracker later
                    // than the next pass. So an unread process lifts a block
                    // only if it was unread on the pass before too and a
                    // fresh list of the processes still has it.
                    let lift = file.certain
                        || file.unsure.iter().any(|k| {
                            unsure_before.contains(k)
                                && tracker.get_by_pid(k.pid).is_some_and(|known| {
                                    known.key == *k
                                        && now
                                            .get_or_insert_with(|| self.look_now(session_id))
                                            .iter()
                                            .any(|p| p.same_instance(known))
                                })
                        });
                    if lift {
                        log_info!(
                            "session {session_id}: network: {}: {why}; lifting its block",
                            file.name
                        );
                        self.lift(session_id, &key);
                    } else {
                        self.unsure.extend(file.unsure.iter().copied());
                    }
                }
                Some(_) => {
                    self.failed.remove(&key);
                }
                None => {}
            }
        }
        // A file whose lift is put off counts as blocked only.
        self.kept = count(
            plan.kept()
                .filter(|f| !self.blocked.contains_key(&f.image.to_lowercase())),
        );
        if !newly.is_empty() {
            newly.sort();
            newly.dedup();
            log_info!(
                "session {session_id}: network: blocked {} program file(s): {}",
                newly.len(),
                newly.join(", ")
            );
        }
        before != (self.blocked.len(), self.failed.len(), self.kept)
    }

    /// The processes running now; none if the list cannot be read, so that
    /// nothing is lifted on its word.
    fn look_now(&self, session_id: u64) -> Vec<ProcessInfo> {
        (self.look)().unwrap_or_else(|err| {
            log_warn!("session {session_id}: network: reading the process list failed: {err}");
            Vec::new()
        })
    }

    /// Blocks program files that are not running yet, such as an updater a
    /// service or a scheduled task starts later (ADR-041). `images` are
    /// native paths. A file the user keeps online is left alone. Returns
    /// whether anything was blocked.
    pub fn block_images(&mut self, session_id: u64, images: &[String]) -> bool {
        if self.released {
            return false;
        }
        let mut newly = Vec::new();
        for image in images {
            let key = image.trim().to_lowercase();
            let name = key.rsplit('\\').next().unwrap_or_default().to_owned();
            if name.is_empty()
                || self.blocked.contains_key(&key)
                || self.failed.contains_key(&key)
                || self.keep.added().any(|n| n == name)
            {
                continue;
            }
            match self.rules.block(image.trim()) {
                Ok(rules) => {
                    newly.push(name.clone());
                    self.blocked.insert(key, Blocked { name, rules });
                }
                Err(why) => {
                    log_warn!("session {session_id}: network: could not block {name}: {why}");
                    self.failed.insert(key, name);
                }
            }
        }
        if !newly.is_empty() {
            log_info!(
                "session {session_id}: network: blocked {} updater(s) before they run: {}",
                newly.len(),
                newly.join(", ")
            );
        }
        !newly.is_empty()
    }

    /// Removes the rules of one blocked file. On failure the file stays
    /// blocked and listed, so the user sees it and can ask again.
    fn lift(&mut self, session_id: u64, key: &str) -> bool {
        let Some(blocked) = self.blocked.get(key) else {
            return true;
        };
        match self.rules.unblock(&blocked.rules) {
            Ok(()) => {
                self.blocked.remove(key);
                true
            }
            Err(why) => {
                log_warn!(
                    "session {session_id}: network: could not lift the block of {}: {why}",
                    blocked.name
                );
                false
            }
        }
    }

    /// Keeps every program file named `file_name` (checked and lowercase,
    /// `network::check_file_name`) online for the rest of the session, and
    /// lifts its block now (D3, D6). `Err` if a block could not be lifted.
    pub fn keep_online(&mut self, session_id: u64, file_name: &str) -> Result<bool, String> {
        let added = !self.keep.added().any(|n| n == file_name);
        self.keep.add(file_name);
        self.failed.retain(|_, name| *name != file_name);
        let keys: Vec<String> = self
            .blocked
            .iter()
            .filter(|(_, b)| b.name == file_name)
            .map(|(key, _)| key.clone())
            .collect();
        let mut lifted = 0;
        for key in &keys {
            if !self.lift(session_id, key) {
                return Err(format!(
                    "{file_name} is still blocked: Windows did not remove its rule"
                ));
            }
            lifted += 1;
        }
        if added || lifted > 0 {
            log_info!(
                "session {session_id}: network: {file_name} added to the keep-online list; \
                 lifted {lifted} block(s)"
            );
        }
        Ok(added || lifted > 0)
    }

    /// Whether Windows no longer lists every rule of the block. Rules can end
    /// without a word: a restart of the Base Filtering Engine removes them
    /// all. False when they are all listed, or there is none to look for.
    /// `Err` when Windows could not be asked, which says nothing either way.
    pub fn rules_lost(&mut self) -> Result<bool, Problem> {
        if self.released || self.blocked.is_empty() {
            return Ok(false);
        }
        match self.rules.listed() {
            Ok(listed) => Ok(self
                .blocked
                .values()
                .flat_map(|b| &b.rules)
                .any(|rule| !listed.contains(rule))),
            // Without the engine nothing is filtered.
            Err(Problem::EngineNotRunning) => Ok(true),
            Err(problem) => Err(problem),
        }
    }

    /// Whether another program's rule lets through connections this block
    /// refuses (GO-047): a hard Permit that Windows weighs first and that
    /// names no program or a program the block cuts off. Callouts that
    /// could do so are logged once and not counted: what they do is decided
    /// at run time, and a live block held with two such products running
    /// (GO-047).
    /// A change in what is found is logged. `Err` when Windows could not be
    /// asked, which says nothing either way.
    pub fn overridden(&mut self, session_id: u64) -> Result<bool, Problem> {
        if self.released || self.blocked.is_empty() {
            self.overriders.clear();
            return Ok(false);
        }
        let contenders = self.rules.contenders()?;
        if !self.callouts_logged {
            self.callouts_logged = true;
            let callouts: BTreeSet<String> = contenders
                .iter()
                .filter(|c| c.kind == wfp::ContenderKind::Callout)
                .map(describe_contender)
                .collect();
            if !callouts.is_empty() {
                log_info!(
                    "session {session_id}: network: {} rule(s) of other programs decide at run \
                     time and could let blocked programs through: {}",
                    callouts.len(),
                    callouts.into_iter().collect::<Vec<_>>().join("; ")
                );
            }
        }
        let found: Vec<String> = contenders
            .iter()
            .filter(|c| c.kind == wfp::ContenderKind::HardPermit)
            .filter(|c| c.apps.is_empty() || c.apps.iter().any(|a| self.blocked.contains_key(a)))
            .map(describe_contender)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        if found != self.overriders {
            if found.is_empty() {
                log_info!(
                    "session {session_id}: network: no rule of another program overrides the \
                     block any more"
                );
            } else {
                log_warn!(
                    "session {session_id}: network: {} rule(s) of other programs let through \
                     connections the block refuses: {}",
                    found.len(),
                    found.join("; ")
                );
            }
            self.overriders = found;
        }
        Ok(!self.overriders.is_empty())
    }

    /// Removes every rule now and blocks nothing more in this session
    /// (GO-046). `None` if it was already released.
    pub fn release(&mut self, session_id: u64) -> Option<Release> {
        if self.released {
            return None;
        }
        self.released = true;
        let lifted = self.blocked.len();
        self.blocked.clear();
        self.failed.clear();
        let release = self.rules.release();
        log_info!(
            "session {session_id}: network: released; {lifted} program file(s) have their \
             internet back; {}",
            describe(&release)
        );
        Some(release)
    }

    /// Ends the block with the session. `None` if it was released before.
    pub fn stop(&mut self, session_id: u64) -> Option<Release> {
        self.release(session_id)
    }

    pub fn report(&self) -> ModuleReport {
        ModuleReport::from_counts(
            ModuleId::NetworkBlocklist,
            count(self.blocked.values()),
            self.kept,
            count(self.failed.values()),
        )
    }

    pub fn status(&self) -> NetworkStatus {
        let names: BTreeSet<&str> = self.blocked.values().map(|b| b.name.as_str()).collect();
        let (blocked, more) = capped(names);
        NetworkStatus {
            blocked,
            more,
            released: self.released,
        }
    }
}

/// What a network block started now would do, for the user to check before
/// Start (D3). Blocks nothing.
pub fn preview(
    tracker: &ProcessTracker,
    profiles: &ProfileSet,
    user_session: u32,
    keep: &KeepOnline,
    probe: impl FnMut(&ProcessInfo) -> Facts,
) -> NetworkPreview {
    let ctx = context(profiles, tracker, std::process::id(), user_session);
    let plan: Plan = network::plan(tracker.iter(), probe, &ctx, keep);
    let names: BTreeSet<&str> = plan.blocked().map(|f| f.name.as_str()).collect();
    let (blocked, more) = capped(names);
    NetworkPreview {
        blocked,
        more,
        kept: count(plan.kept()),
    }
}

/// The native paths of the app updaters that run as Windows services, from
/// the services' image paths in the registry (ADR-041). They are blocked at
/// Start, before they run. An image path that cannot be read or turned into
/// a native path is left out.
pub fn updater_services() -> Vec<String> {
    use winreg::RegKey;
    use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ};
    let Ok(services) = RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(r"SYSTEM\CurrentControlSet\Services", KEY_READ)
    else {
        return Vec::new();
    };
    let mut found: Vec<String> = services
        .enum_keys()
        .flatten()
        .filter_map(|name| services.open_subkey_with_flags(name, KEY_READ).ok())
        .filter_map(|key| key.get_value::<String, _>("ImagePath").ok())
        .filter_map(|command| program_of(&command))
        .filter(|path| {
            let file = path.rsplit('\\').next().unwrap_or_default();
            network::updater(file).is_some()
        })
        .filter_map(|path| native_path(&expand(&path)))
        .collect();
    found.sort();
    found.dedup();
    found
}

/// The program of a service's command line: the quoted path, or everything
/// up to `.exe`.
fn program_of(command: &str) -> Option<String> {
    let command = command.trim();
    if let Some(rest) = command.strip_prefix('"') {
        return rest.split('"').next().map(str::to_owned);
    }
    let end = command.to_lowercase().find(".exe")? + 4;
    Some(command[..end].to_owned())
}

/// Expands `%NAME%` from the environment. A name that is not set is kept.
fn expand(path: &str) -> String {
    let mut out = String::new();
    let mut rest = path;
    while let Some(start) = rest.find('%') {
        let Some(len) = rest[start + 1..].find('%') else {
            break;
        };
        let name = &rest[start + 1..start + 1 + len];
        out.push_str(&rest[..start]);
        match std::env::var(name) {
            Ok(value) if !name.is_empty() => out.push_str(&value),
            _ => out.push_str(&rest[start..start + len + 2]),
        }
        rest = &rest[start + len + 2..];
    }
    out.push_str(rest);
    out
}

/// `C:\dir\app.exe` as `\Device\HarddiskVolume3\dir\app.exe`, the form the
/// rules name files by. `None` for anything without a drive letter.
#[cfg(test)]
pub(crate) fn native_path_for_tests(path: &str) -> Option<String> {
    native_path(path)
}

fn native_path(path: &str) -> Option<String> {
    use windows::Win32::Storage::FileSystem::QueryDosDeviceW;
    let bytes = path.as_bytes();
    if bytes.len() < 3 || bytes[1] != b':' || bytes[2] != b'\\' || !bytes[0].is_ascii_alphabetic() {
        return None;
    }
    let drive: Vec<u16> = path[..2].encode_utf16().chain(Some(0)).collect();
    let mut target = [0u16; 512];
    // SAFETY: a null-terminated drive name and a buffer of its stated size.
    let len = unsafe { QueryDosDeviceW(windows::core::PCWSTR(drive.as_ptr()), Some(&mut target)) };
    if len == 0 {
        return None;
    }
    let device = String::from_utf16_lossy(&target[..target.iter().position(|&c| c == 0)?]);
    Some(format!("{device}{}", &path[2..]))
}

/// How a release ended, for the log.
pub fn describe(release: &Release) -> String {
    match release {
        Release::Released => "Windows lists no rule of this product".to_owned(),
        Release::Left(inventory) => format!(
            "Windows still lists {} rule(s) of this product",
            inventory.filters.len()
        ),
        Release::Unverified(problem) => format!("could not check what is left: {problem}"),
    }
}

fn context<'a>(
    profiles: &'a ProfileSet,
    tracker: &'a ProcessTracker,
    own_pid: u32,
    user_session: u32,
) -> Context<'a> {
    Context {
        profiles,
        tracker,
        // Not used: the plan asks without them (D3).
        foreground: Foreground::Nothing,
        own_pid,
        user_session: Some(user_session),
        audio: None,
    }
}

fn count<T>(items: impl Iterator<Item = T>) -> u32 {
    u32::try_from(items.count()).unwrap_or(u32::MAX)
}

/// The first `MAX_NETWORK_NAMES` names, and how many more there are.
fn capped(names: BTreeSet<&str>) -> (Vec<String>, u32) {
    let more = count(names.iter().skip(MAX_NETWORK_NAMES));
    let list = names
        .into_iter()
        .take(MAX_NETWORK_NAMES)
        .map(str::to_owned)
        .collect();
    (list, more)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::{Arc, Mutex};

    const BRAVE: &str = r"\Device\HarddiskVolume3\Program Files\Brave\brave.exe";
    const CODE: &str = r"\Device\HarddiskVolume3\Users\me\AppData\Local\Programs\Code\Code.exe";
    const WIDGETS: &str = r"\Device\HarddiskVolume3\Program Files\WindowsApps\Widgets.exe";
    const STEAM: &str = r"\Device\HarddiskVolume3\Program Files (x86)\Steam\steam.exe";
    const RACER: &str = r"\Device\HarddiskVolume3\Games\Racer\racer.exe";
    const NOTEPAD: &str = r"\Device\HarddiskVolume3\Windows\System32\notepad.exe";

    /// What the fake rules were asked to do.
    struct Log {
        blocked: Vec<String>,
        lifted: Vec<u32>,
        released: u32,
        /// Images whose block fails.
        refuse: Vec<String>,
        /// Lifting fails.
        stuck: bool,
        next: u32,
        /// Rules Windows no longer lists.
        gone: Vec<u32>,
        /// Listing fails with this.
        unlisted: Option<Problem>,
        /// Other programs' rules.
        contenders: Result<Vec<wfp::Contender>, Problem>,
    }

    impl Default for Log {
        fn default() -> Self {
            Self {
                blocked: Vec::new(),
                lifted: Vec::new(),
                released: 0,
                refuse: Vec::new(),
                stuck: false,
                next: 0,
                gone: Vec::new(),
                unlisted: None,
                contenders: Ok(Vec::new()),
            }
        }
    }

    #[derive(Clone, Default)]
    struct Fake(Rc<RefCell<Log>>);

    impl Rules for Fake {
        type Rule = u32;

        fn block(&mut self, image: &str) -> Result<Vec<u32>, String> {
            let mut log = self.0.borrow_mut();
            if log.refuse.iter().any(|r| r == image) {
                return Err("refused".into());
            }
            log.blocked.push(image.to_owned());
            log.next += 2;
            Ok(vec![log.next - 1, log.next])
        }

        fn unblock(&mut self, rules: &[u32]) -> Result<(), String> {
            let mut log = self.0.borrow_mut();
            if log.stuck {
                return Err("stuck".into());
            }
            log.lifted.extend_from_slice(rules);
            Ok(())
        }

        fn listed(&mut self) -> Result<Vec<u32>, Problem> {
            let log = self.0.borrow();
            if let Some(problem) = &log.unlisted {
                return Err(problem.clone());
            }
            Ok((1..=log.next)
                .filter(|r| !log.lifted.contains(r) && !log.gone.contains(r))
                .collect())
        }

        fn release(&mut self) -> Release {
            self.0.borrow_mut().released += 1;
            Release::Released
        }

        fn contenders(&mut self) -> Result<Vec<wfp::Contender>, Problem> {
            self.0.borrow().contenders.clone()
        }
    }

    fn app(pid: u32, image: &str) -> ProcessInfo {
        ProcessInfo {
            key: ProcessKey::new(pid, 1_000 + u64::from(pid)),
            parent_pid: 4,
            session_id: Some(1),
            image: image.to_owned(),
        }
    }

    fn tracker(processes: &[ProcessInfo]) -> ProcessTracker {
        let mut tracker = ProcessTracker::new();
        tracker.reconcile(processes.to_vec());
        tracker
    }

    fn profiles() -> ProfileSet {
        ProfileSet::from_json(
            r#"{"schema_version":1,"profiles":[
                {"id":"racer","display_name":"Racer","executables":["racer.exe"]}]}"#,
        )
        .unwrap()
    }

    fn blocker(keep: &[&str]) -> (Blocker<Fake>, Fake) {
        let fake = Fake::default();
        let keep = KeepOnline::with_names(keep).unwrap();
        (Blocker::new(fake.clone(), keep, 1, Scope::Everything), fake)
    }

    fn ordinary(_: &ProcessInfo) -> Facts {
        Facts::ordinary()
    }

    #[test]
    fn a_programs_rules_block_it_over_both_ip_versions_and_nothing_else() {
        with_block_specs(BRAVE, |specs| {
            let layers: Vec<Layer> = specs.iter().map(|s| s.layer).collect();
            assert_eq!(layers, [Layer::ConnectV4, Layer::ConnectV6]);
            for spec in specs {
                assert_eq!(spec.action, Action::Block, "{}", spec.name);
                // All conditions must match: only this program, and only its
                // connections that leave the PC. Without the program this
                // would be the strict mode that is not approved.
                assert_eq!(
                    spec.conditions,
                    [Condition::NativeApp(BRAVE), Condition::NotLoopback],
                    "{}",
                    spec.name
                );
            }
        });
    }

    /// The service's rules, added to Windows, listed and removed again. Needs
    /// administrator rights. The path names no file, so nothing is cut off.
    #[test]
    fn windows_lists_the_real_rules_until_they_are_removed() {
        let mut real = match Wfp::open() {
            Ok(real) => real,
            Err(Problem::AccessDenied) => {
                assert!(
                    std::env::var_os("NETWORK_ENGINE_REQUIRE_ELEVATED").is_none(),
                    "this test needs administrator rights"
                );
                eprintln!("skipped: not running as administrator");
                return;
            }
            Err(problem) => panic!("{problem}"),
        };
        let image = r"\Device\HarddiskVolume3\go-test\no-such-program.exe";
        let rules = real.block(image).unwrap();
        assert_eq!(rules.len(), 2);
        let listed = real.listed().unwrap();
        assert!(rules.iter().all(|r| listed.contains(r)), "{listed:?}");
        real.unblock(&rules).unwrap();
        let listed = real.listed().unwrap();
        assert!(!rules.iter().any(|r| listed.contains(r)), "{listed:?}");
        real.block(image).unwrap();
        assert_eq!(real.release(), Release::Released);
    }

    #[test]
    fn unprotected_programs_lose_the_internet_and_the_rest_keep_it() {
        let (mut b, fake) = blocker(&[]);
        let all = [
            app(10, BRAVE),
            app(11, CODE),
            app(12, WIDGETS),
            app(13, STEAM),
            app(14, RACER),
            app(15, NOTEPAD),
        ];
        assert!(b.update(1, &tracker(&all), &profiles(), ordinary));
        let mut blocked = fake.0.borrow().blocked.clone();
        blocked.sort();
        let mut expected = [BRAVE, CODE, WIDGETS];
        expected.sort();
        assert_eq!(blocked, expected);
        assert_eq!(
            b.status(),
            NetworkStatus {
                blocked: vec!["brave.exe".into(), "code.exe".into(), "widgets.exe".into()],
                more: 0,
                released: false,
            }
        );
        let report = b.report();
        assert_eq!((report.changed, report.skipped, report.failed), (3, 3, 0));
        // Nothing new: nothing asked again.
        assert!(!b.update(1, &tracker(&all), &profiles(), ordinary));
        assert_eq!(fake.0.borrow().blocked.len(), 3);
    }

    #[test]
    fn each_process_is_probed_once_and_forgotten_when_it_exits() {
        let (mut b, _) = blocker(&[]);
        let mut probed = Vec::new();
        let first = [app(10, BRAVE), app(11, CODE)];
        b.update(1, &tracker(&first), &profiles(), |p| {
            probed.push(p.key.pid);
            Facts::ordinary()
        });
        b.update(1, &tracker(&first), &profiles(), |p| {
            probed.push(p.key.pid);
            Facts::ordinary()
        });
        probed.sort();
        assert_eq!(probed, [10, 11]);
        b.update(1, &tracker(&first[..1]), &profiles(), ordinary);
        assert_eq!(b.facts.len(), 1);
    }

    #[test]
    fn a_program_stays_blocked_after_it_exits() {
        let (mut b, fake) = blocker(&[]);
        b.update(1, &tracker(&[app(10, BRAVE)]), &profiles(), ordinary);
        b.update(1, &tracker(&[]), &profiles(), ordinary);
        // Started again: still blocked, not blocked twice.
        b.update(1, &tracker(&[app(20, BRAVE)]), &profiles(), ordinary);
        assert_eq!(fake.0.borrow().blocked, [BRAVE]);
        assert_eq!(b.status().blocked, ["brave.exe"]);
        assert!(fake.0.borrow().lifted.is_empty());
    }

    #[test]
    fn a_file_a_protected_process_also_runs_gets_its_block_lifted() {
        let (mut b, fake) = blocker(&[]);
        let tool = r"\Device\HarddiskVolume3\Tools\helper.exe";
        b.update(1, &tracker(&[app(10, tool)]), &profiles(), ordinary);
        assert_eq!(b.status().blocked, ["helper.exe"]);
        // The same file now runs as the game's child: the game's programs
        // keep their access.
        let game = app(20, RACER);
        let child = ProcessInfo {
            parent_pid: 20,
            ..app(21, tool)
        };
        assert!(b.update(
            1,
            &tracker(&[app(10, tool), game, child]),
            &profiles(),
            ordinary
        ));
        assert!(b.status().blocked.is_empty());
        assert_eq!(fake.0.borrow().lifted, [1, 2]);
    }

    /// What a fresh list of the processes gives in a test.
    fn looks(b: &mut Blocker<Fake>) -> Arc<Mutex<Vec<ProcessInfo>>> {
        let present = Arc::new(Mutex::new(Vec::new()));
        let list = present.clone();
        b.look = Box::new(move || Ok(list.lock().unwrap().clone()));
        present
    }

    fn unread_11(p: &ProcessInfo) -> Facts {
        if p.key.pid == 11 {
            Facts::default()
        } else {
            Facts::ordinary()
        }
    }

    #[test]
    fn a_copy_that_exits_while_it_is_read_lifts_no_block() {
        let (mut b, fake) = blocker(&[]);
        let present = looks(&mut b);
        let one = tracker(&[app(10, BRAVE)]);
        let both = tracker(&[app(10, BRAVE), app(11, BRAVE)]);
        b.update(1, &one, &profiles(), unread_11);
        // A short-lived copy that cannot be read, gone by the next pass.
        b.update(1, &both, &profiles(), unread_11);
        b.update(1, &one, &profiles(), unread_11);
        // One whose exit has not reached the tracker: a fresh list of the
        // processes no longer has it.
        *present.lock().unwrap() = vec![app(10, BRAVE)];
        b.update(1, &both, &profiles(), unread_11);
        b.update(1, &both, &profiles(), unread_11);
        b.update(1, &both, &profiles(), unread_11);
        assert!(fake.0.borrow().lifted.is_empty());
        assert_eq!(b.status().blocked, ["brave.exe"]);
        // While the lift is put off the file is not counted as kept too.
        let report = b.report();
        assert_eq!((report.changed, report.skipped), (1, 0));
    }

    #[test]
    fn a_process_that_stays_unread_keeps_its_file_online() {
        let (mut b, fake) = blocker(&[]);
        let present = looks(&mut b);
        let both = [app(10, BRAVE), app(11, BRAVE)];
        *present.lock().unwrap() = both.to_vec();
        b.update(1, &tracker(&both[..1]), &profiles(), unread_11);
        b.update(1, &tracker(&both), &profiles(), unread_11);
        assert!(fake.0.borrow().lifted.is_empty());
        b.update(1, &tracker(&both), &profiles(), unread_11);
        assert_eq!(fake.0.borrow().lifted, [1, 2]);
        assert!(b.status().blocked.is_empty());
    }

    #[test]
    fn a_process_that_is_read_the_second_time_leaves_the_block() {
        let (mut b, fake) = blocker(&[]);
        let present = looks(&mut b);
        let both = [app(10, BRAVE), app(11, BRAVE)];
        *present.lock().unwrap() = both.to_vec();
        b.update(1, &tracker(&both[..1]), &profiles(), unread_11);
        b.update(1, &tracker(&both), &profiles(), unread_11);
        b.update(1, &tracker(&both), &profiles(), ordinary);
        assert!(fake.0.borrow().lifted.is_empty());
        assert_eq!(b.status().blocked, ["brave.exe"]);
    }

    #[test]
    fn the_keep_online_list_is_honoured_at_start_and_during_the_session() {
        let (mut b, fake) = blocker(&["code.exe"]);
        let all = [app(10, BRAVE), app(11, CODE)];
        b.update(1, &tracker(&all), &profiles(), ordinary);
        assert_eq!(fake.0.borrow().blocked, [BRAVE]);
        assert_eq!(b.keep_online(1, "brave.exe"), Ok(true));
        assert_eq!(fake.0.borrow().lifted, [1, 2]);
        assert!(b.status().blocked.is_empty());
        // Already kept: nothing to do.
        assert_eq!(b.keep_online(1, "brave.exe"), Ok(false));
        // Not blocked again later.
        b.update(1, &tracker(&all), &profiles(), ordinary);
        assert_eq!(fake.0.borrow().blocked, [BRAVE]);
    }

    #[test]
    fn a_block_that_cannot_be_lifted_is_reported_and_kept_listed() {
        let (mut b, fake) = blocker(&[]);
        b.update(1, &tracker(&[app(10, BRAVE)]), &profiles(), ordinary);
        fake.0.borrow_mut().stuck = true;
        assert!(b.keep_online(1, "brave.exe").is_err());
        assert_eq!(b.status().blocked, ["brave.exe"]);
        fake.0.borrow_mut().stuck = false;
        assert_eq!(b.keep_online(1, "brave.exe"), Ok(true));
        assert!(b.status().blocked.is_empty());
    }

    #[test]
    fn a_file_that_cannot_be_blocked_is_counted_and_not_tried_again() {
        let (mut b, fake) = blocker(&[]);
        fake.0.borrow_mut().refuse.push(BRAVE.into());
        b.update(
            1,
            &tracker(&[app(10, BRAVE), app(11, CODE)]),
            &profiles(),
            ordinary,
        );
        b.update(
            1,
            &tracker(&[app(10, BRAVE), app(11, CODE)]),
            &profiles(),
            ordinary,
        );
        assert_eq!(fake.0.borrow().blocked, [CODE]);
        let report = b.report();
        assert_eq!((report.changed, report.failed), (1, 1));
    }

    #[test]
    fn rules_windows_no_longer_lists_are_found() {
        let (mut b, fake) = blocker(&[]);
        // Nothing to look for yet, so Windows is not asked.
        fake.0.borrow_mut().unlisted = Some(Problem::AccessDenied);
        assert_eq!(b.rules_lost(), Ok(false));
        fake.0.borrow_mut().unlisted = None;
        b.update(
            1,
            &tracker(&[app(10, BRAVE), app(11, CODE)]),
            &profiles(),
            ordinary,
        );
        assert_eq!(b.rules_lost(), Ok(false));
        // A lifted rule is not looked for.
        b.keep_online(1, "code.exe").unwrap();
        assert_eq!(b.rules_lost(), Ok(false));
        // One of a program's two rules is enough.
        let one = b.blocked.values().next().unwrap().rules[1];
        fake.0.borrow_mut().gone.push(one);
        assert_eq!(b.rules_lost(), Ok(true));
        fake.0.borrow_mut().gone.clear();
        // Not being able to ask says nothing, unless the engine is not
        // running: then nothing is filtered.
        fake.0.borrow_mut().unlisted = Some(Problem::AccessDenied);
        assert_eq!(b.rules_lost(), Err(Problem::AccessDenied));
        fake.0.borrow_mut().unlisted = Some(Problem::EngineNotRunning);
        assert_eq!(b.rules_lost(), Ok(true));
        // A released block has no rules to lose.
        b.release(1);
        assert_eq!(b.rules_lost(), Ok(false));
    }

    fn contender(kind: wfp::ContenderKind, apps: &[&str]) -> wfp::Contender {
        wfp::Contender {
            provider: Some("Other Firewall".into()),
            name: "allow".into(),
            layer: Layer::ConnectV4,
            kind,
            apps: apps.iter().map(|a| a.to_lowercase()).collect(),
        }
    }

    #[test]
    fn a_hard_permit_for_any_or_a_blocked_program_overrides_the_block() {
        use wfp::ContenderKind::{Callout, HardPermit};
        let (mut b, fake) = blocker(&[]);
        // Nothing blocked yet, so Windows is not asked.
        fake.0.borrow_mut().contenders = Err(Problem::AccessDenied);
        assert_eq!(b.overridden(1), Ok(false));
        b.update(
            1,
            &tracker(&[app(10, BRAVE), app(11, CODE)]),
            &profiles(),
            ordinary,
        );
        assert!(!b.blocked.is_empty());
        // Not being able to ask says nothing.
        assert_eq!(b.overridden(1), Err(Problem::AccessDenied));
        let set = |rules: Vec<wfp::Contender>| fake.0.borrow_mut().contenders = Ok(rules);
        set(vec![]);
        assert_eq!(b.overridden(1), Ok(false));
        // A callout may or may not permit: not counted.
        set(vec![contender(Callout, &[])]);
        assert_eq!(b.overridden(1), Ok(false));
        // A hard Permit for a program the block leaves alone changes nothing.
        set(vec![contender(HardPermit, &[WIDGETS])]);
        assert_eq!(b.overridden(1), Ok(false));
        // For a blocked program, or for any, it lets through what is blocked.
        set(vec![contender(HardPermit, &[CODE])]);
        assert_eq!(b.overridden(1), Ok(true));
        set(vec![contender(HardPermit, &[])]);
        assert_eq!(b.overridden(1), Ok(true));
        // Gone again.
        set(vec![]);
        assert_eq!(b.overridden(1), Ok(false));
        // A released block blocks nothing to override.
        set(vec![contender(HardPermit, &[])]);
        b.release(1);
        assert_eq!(b.overridden(1), Ok(false));
    }

    #[test]
    fn release_lifts_everything_once_and_blocks_nothing_more() {
        let (mut b, fake) = blocker(&[]);
        b.update(1, &tracker(&[app(10, BRAVE)]), &profiles(), ordinary);
        assert_eq!(b.release(1), Some(Release::Released));
        assert!(b.status().released);
        assert!(b.status().blocked.is_empty());
        assert!(!b.update(1, &tracker(&[app(11, CODE)]), &profiles(), ordinary));
        assert_eq!(fake.0.borrow().blocked, [BRAVE]);
        // Stop after a release asks Windows nothing more.
        assert_eq!(b.stop(1), None);
        assert_eq!(fake.0.borrow().released, 1);
    }

    #[test]
    fn the_preview_lists_what_would_be_blocked_by_name() {
        let all = [
            app(10, BRAVE),
            app(11, BRAVE),
            app(12, CODE),
            app(13, STEAM),
            app(14, NOTEPAD),
        ];
        let keep = KeepOnline::with_names(&["code.exe"]).unwrap();
        let preview = preview(&tracker(&all), &profiles(), 1, &keep, ordinary);
        assert_eq!(preview.blocked, ["brave.exe"]);
        assert_eq!((preview.more, preview.kept), (0, 3));
    }

    const EDGE_UPDATE: &str =
        r"\Device\HarddiskVolume3\Program Files (x86)\Microsoft\EdgeUpdate\MicrosoftEdgeUpdate.exe";

    #[test]
    fn holding_updates_alone_blocks_only_updaters_and_opens_no_process() {
        let fake = Fake::default();
        let mut b = Blocker::new(fake.clone(), KeepOnline::new(), 1, Scope::UpdatersOnly);
        let service = ProcessInfo {
            session_id: Some(0),
            ..app(30, EDGE_UPDATE)
        };
        let all = [app(10, BRAVE), app(11, CODE), service];
        let mut probed = 0;
        b.update(1, &tracker(&all), &profiles(), |_| {
            probed += 1;
            Facts::ordinary()
        });
        assert_eq!(fake.0.borrow().blocked, [EDGE_UPDATE]);
        assert_eq!(probed, 0);
    }

    #[test]
    fn updaters_can_be_blocked_before_they_run() {
        let (mut b, fake) = blocker(&["officeclicktorun.exe"]);
        let office = r"\Device\HarddiskVolume3\Program Files\Common Files\Microsoft Shared\ClickToRun\OfficeClickToRun.exe";
        assert!(b.block_images(1, &[EDGE_UPDATE.to_owned(), office.to_owned()]));
        // The user keeps Office's updater online.
        assert_eq!(fake.0.borrow().blocked, [EDGE_UPDATE]);
        assert_eq!(b.status().blocked, ["microsoftedgeupdate.exe"]);
        // Not twice, and it stays blocked when it starts.
        assert!(!b.block_images(1, &[EDGE_UPDATE.to_owned()]));
        b.update(1, &tracker(&[app(30, EDGE_UPDATE)]), &profiles(), ordinary);
        assert_eq!(fake.0.borrow().blocked, [EDGE_UPDATE]);
    }

    #[test]
    fn service_command_lines_give_their_program() {
        assert_eq!(
            program_of(
                r#""C:\Program Files (x86)\Microsoft\EdgeUpdate\MicrosoftEdgeUpdate.exe" /svc"#
            )
            .as_deref(),
            Some(r"C:\Program Files (x86)\Microsoft\EdgeUpdate\MicrosoftEdgeUpdate.exe")
        );
        assert_eq!(
            program_of(r"C:\WINDOWS\system32\svchost.exe -k netsvcs -p").as_deref(),
            Some(r"C:\WINDOWS\system32\svchost.exe")
        );
        assert_eq!(program_of(r"\SystemRoot\System32\drivers\x.sys"), None);
        // SAFETY of the test: SystemRoot is always set on Windows.
        let root = std::env::var("SystemRoot").unwrap();
        assert_eq!(expand(r"%SystemRoot%\x.exe"), format!(r"{root}\x.exe"));
        assert_eq!(expand(r"%NO_SUCH_VAR_GO%\x.exe"), r"%NO_SUCH_VAR_GO%\x.exe");
        assert_eq!(expand("100%"), "100%");
        let native = native_path(&format!(r"{root}\notepad.exe")).unwrap();
        assert!(native.starts_with(r"\Device\"), "{native}");
        assert!(
            native.to_lowercase().ends_with(r"\windows\notepad.exe"),
            "{native}"
        );
        assert_eq!(native_path(r"\\server\share\x.exe"), None);
    }

    #[test]
    fn long_lists_are_cut_and_counted() {
        let names: BTreeSet<String> = (0..MAX_NETWORK_NAMES + 5)
            .map(|i| format!("p{i:03}.exe"))
            .collect();
        let (list, more) = capped(names.iter().map(String::as_str).collect());
        assert_eq!((list.len(), more), (MAX_NETWORK_NAMES, 5));
        assert_eq!(list[0], "p000.exe");
    }
}
