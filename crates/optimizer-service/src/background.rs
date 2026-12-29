//! The background-app policy (GO-035, ADR-024, ADR-032, ADR-033,
//! docs/OPTIMIZATION_SAFETY.md §3).
//!
//! Which processes the per-process modules may change during a session, and
//! how. By the owner's decision (ADR-032) the policy throttles every program
//! in the user's session that the classifier does not protect (ADR-021).
//! Protected means, among others: Windows itself, security, audio, display,
//! input, network and storage software, drivers, anti-cheat, the games in
//! the list and the programs they start, launchers, this product, other
//! users' programs, and any process the service could not verify. The
//! program in the foreground and programs with an audio session are left
//! alone too, and so is every other process of the same program and every
//! process they started.
//!
//! Every action is reversible and recorded first: EcoQoS (ADR-023) and Below
//! Normal priority (ADR-022). There is no action that ends, suspends or
//! pauses a process, and none can be added without a new variant here, an
//! operation with a restorer, and a review.
//!
//! With "Improve input delay" on, each process the policy may change also
//! has its working set trimmed once ([`memory`], ADR-049). That changes no
//! setting, so it has nothing to record or put back. It is the only step
//! that is not an [`Action`], and it passes the same gates first.
//!
//! A process is looked at once it has run for [`MIN_AGE_SECS`], so the many
//! short-lived helpers that tools start and end are left alone.
//!
//! Windows gives a new process its creator's priority class when that class
//! is Below Normal. A process started by one this session lowered is
//! therefore at Below Normal because of the session (ADR-033). It is
//! recorded as such, so Stop puts it back to Normal; and if it is protected
//! or in use it is put back to Normal at once, as it is when no more
//! processes may be throttled. One that no pass has reached when the session
//! ends is found then and put back the same way ([`put_back_heirs`]).
//!
//! A throttled program the user switches to, or that opens an audio
//! session, gets its changes put back at once and is left alone for the rest
//! of the session. The changes of a throttled process that exits are closed
//! in the journal, so a long session does not fill it.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use game_detection::{ProcessInfo, ProcessKey, ProcessTracker};
use optimizer_core::protocol::{ModuleId, ModuleReport};
use process_engine::{AudioSessions, Context, Facts};

use crate::ecoqos;
use crate::journal::{Journal, RestoreSummary, Restorer};
use crate::log::{log_info, log_warn};
use crate::memory::{self, Trimmed};
use crate::operation::ApplyOutcome;
use crate::priority;
use crate::process_target::{self, Approved, Refusal};

/// A reversible change the policy may ask for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Mark as EcoQoS (ADR-023).
    EcoQos,
    /// Lower from Normal to Below Normal (ADR-022).
    LowerPriority,
}

impl Action {
    pub const ALL: [Action; 2] = [Action::EcoQos, Action::LowerPriority];

    pub fn module(self) -> ModuleId {
        match self {
            Self::EcoQos => ModuleId::ProcessEcoqos,
            Self::LowerPriority => ModuleId::ProcessPriority,
        }
    }
}

use Action::{EcoQos, LowerPriority};

/// What a session's policy does to each process it may change.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Policy {
    /// EcoQoS and Below Normal ("Throttle idle apps").
    pub throttle: bool,
    /// Trim its working set once ("Improve input delay", ADR-049).
    pub trim: bool,
}

impl Policy {
    /// Throttle only, as before the trim existed.
    #[cfg(test)]
    pub const THROTTLE: Self = Self {
        throttle: true,
        trim: false,
    };

    /// Whether the policy does anything, so the session runs its passes.
    pub fn any(self) -> bool {
        self.throttle || self.trim
    }
}

/// The most processes throttled at a time in one session. Each takes up to
/// two journal records; this keeps a quarter of the journal free for the
/// other modules. Processes beyond it are left alone, and the log says so.
pub const MAX_THROTTLED: usize = 384;

/// How long a process must have run before the policy looks at it. Tools
/// such as shells and build systems start and end many helpers a second;
/// changing each would cost journal writes and gain nothing.
pub const MIN_AGE_SECS: u64 = 10;

/// How long a pass rests between programs, so that its journal saves leave
/// the disk time for the game (ADR-034). The minimum age above cannot do
/// this at Start, because every program already running is old enough.
///
/// After a program that cost journal writes, the pass rests for a multiple
/// of the time those writes took, within bounds. That keeps the saves to
/// about a third of the pass's time while one program's saves take between
/// 2.5 and 125 ms. On a slower disk the rest stops at its upper bound and
/// the share is larger. The rest holds no lock and is taken in short slices,
/// so the caller can end it early, and Stop and putting a program back never
/// wait for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pacing {
    /// The rest is this many times the time the saves took. 0 for none.
    factor: u32,
    /// The shortest and longest rest after a program that wrote.
    min: Duration,
    max: Duration,
    /// The rest is taken in steps of this length.
    slice: Duration,
}

impl Pacing {
    pub const DEFAULT: Self = Self {
        factor: 2,
        min: Duration::from_millis(5),
        max: Duration::from_millis(250),
        slice: Duration::from_millis(10),
    };

    /// No rest. For tests.
    #[cfg(test)]
    pub const OFF: Self = Self {
        factor: 0,
        min: Duration::ZERO,
        max: Duration::ZERO,
        slice: Duration::from_millis(10),
    };

    /// The rest after a program whose journal saves took `spent`.
    pub fn nap(&self, spent: Duration) -> Duration {
        if self.factor == 0 {
            return Duration::ZERO;
        }
        spent
            .saturating_mul(self.factor)
            .clamp(self.min.min(self.max), self.max)
    }

    /// A rest of exactly `nap` after every program that wrote. For tests.
    #[cfg(test)]
    pub const fn fixed(nap: Duration) -> Self {
        Self {
            factor: 1,
            min: nap,
            max: nap,
            slice: Duration::from_millis(10),
        }
    }

    /// A rest of `factor` times the time the saves took, at most `max`, with
    /// no minimum. For tests: only the measured time can make it more than
    /// nothing.
    #[cfg(test)]
    pub const fn scaled(factor: u32, max: Duration) -> Self {
        Self {
            factor,
            min: Duration::ZERO,
            max,
            slice: Duration::from_millis(10),
        }
    }

    /// The length of one step of a rest, never zero.
    pub fn slice(&self) -> Duration {
        self.slice.max(Duration::from_millis(1))
    }
}

/// FILETIME units (100 ns) per second.
const FILETIME_PER_SEC: u64 = 10_000_000;
/// FILETIME of the Unix epoch.
const FILETIME_UNIX_EPOCH: u64 = 116_444_736_000_000_000;

/// The current time as a FILETIME, the unit of process creation times.
pub fn filetime_now() -> u64 {
    let since = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    FILETIME_UNIX_EPOCH + since.as_secs() * FILETIME_PER_SEC + u64::from(since.subsec_nanos()) / 100
}

/// Whether `process` has run for at least [`MIN_AGE_SECS`] at `now`.
fn old_enough(process: &ProcessInfo, now: u64) -> bool {
    now.saturating_sub(process.key.create_time) >= MIN_AGE_SECS * FILETIME_PER_SEC
}

/// A program, for "same program" checks: its image path, lowercase. Empty
/// for kernel pseudo-processes, which are never candidates.
pub fn program(process: &ProcessInfo) -> String {
    process.image.to_lowercase()
}

/// What is in use: the program in the foreground and those with an audio
/// session, every process of those programs, and every process they started.
/// None of these is throttled, so a browser's helpers, or the terminal and
/// tools an editor runs, are not throttled while it is in use.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InUse {
    pub programs: HashSet<String>,
    /// Processes started, directly or not, by a process of those programs.
    pub started: HashSet<ProcessKey>,
}

impl InUse {
    pub fn contains(&self, process: &ProcessInfo) -> bool {
        self.programs.contains(&program(process)) || self.started.contains(&process.key)
    }
}

/// See [`InUse`].
pub fn in_use(
    tracker: &ProcessTracker,
    foreground: Option<ProcessKey>,
    audio: Option<&AudioSessions>,
) -> InUse {
    let foreground = foreground.and_then(|key| tracker.get(key));
    let audio = audio
        .into_iter()
        .flat_map(|a| a.iter())
        .filter_map(|(pid, _)| tracker.get_by_pid(pid));
    let programs: HashSet<String> = foreground
        .into_iter()
        .chain(audio)
        .map(program)
        .filter(|p| !p.is_empty())
        .collect();
    if programs.is_empty() {
        return InUse::default();
    }
    // Children by parent, checked by start time so a reused ID is not taken
    // for the parent.
    let mut children: HashMap<ProcessKey, Vec<&ProcessInfo>> = HashMap::new();
    for child in tracker.iter() {
        if let Some(parent) = tracker.get_by_pid(child.parent_pid)
            && child.is_child_of(parent)
        {
            children.entry(parent.key).or_default().push(child);
        }
    }
    let mut started = HashSet::new();
    let mut queue: Vec<ProcessKey> = tracker
        .iter()
        .filter(|p| programs.contains(&program(p)))
        .map(|p| p.key)
        .collect();
    while let Some(key) = queue.pop() {
        for child in children.get(&key).into_iter().flatten() {
            if started.insert(child.key) {
                queue.push(child.key);
            }
        }
    }
    InUse { programs, started }
}

/// The processes whose priority this session lowered, and when, so a
/// process they started can be recognised as having inherited Below Normal
/// (ADR-033).
#[derive(Clone, Debug, Default)]
pub struct Lowered {
    by_pid: HashMap<u32, Vec<Span>>,
    /// Heirs found at another priority than Below Normal. Whatever they are
    /// set to later is not from the session.
    cleared: HashSet<ProcessKey>,
}

#[derive(Clone, Copy, Debug)]
struct Span {
    key: ProcessKey,
    /// FILETIME from which it was at Below Normal because of the session.
    from: u64,
    /// FILETIME from which it no longer was, once put back or ended.
    until: Option<u64>,
}

impl Lowered {
    /// What `journal` still lists as lowered and still runs, for a service
    /// that starts again (ADR-033).
    pub fn from_journal(journal: &Journal) -> Self {
        let mut lowered = Self::default();
        for (key, recorded) in priority::lowered_since(journal) {
            let since = recorded.saturating_mul(FILETIME_PER_SEC);
            lowered.add(key, FILETIME_UNIX_EPOCH.saturating_add(since));
        }
        lowered
    }

    /// `key` is at Below Normal because of the session from `from` on.
    pub fn add(&mut self, key: ProcessKey, from: u64) {
        self.by_pid.entry(key.pid).or_default().push(Span {
            key,
            from,
            until: None,
        });
    }

    /// `key` was put back or ended, at the latest at `at`.
    pub fn end(&mut self, key: ProcessKey, at: u64) {
        if let Some(span) = self
            .by_pid
            .get_mut(&key.pid)
            .into_iter()
            .flatten()
            .find(|s| s.key == key && s.until.is_none())
        {
            span.until = Some(at);
        }
    }

    /// Every process but those in `still` was no longer lowered at `at`.
    pub fn end_all_but(&mut self, still: &HashSet<ProcessKey>, at: u64) {
        for span in self.by_pid.values_mut().flatten() {
            if span.until.is_none() && !still.contains(&span.key) {
                span.until = Some(at);
            }
        }
    }

    /// Whether no process was lowered.
    pub fn is_empty(&self) -> bool {
        self.by_pid.is_empty()
    }

    /// Notes at `at` what putting back the heir `key` found, so that what it
    /// started is recognised too and it is not looked at again.
    pub fn settle(&mut self, key: ProcessKey, found: PutBack, at: u64) {
        match found {
            // It was at Below Normal from its start until now.
            PutBack::Restored => {
                self.add(key, key.create_time);
                self.end(key, at);
            }
            PutBack::Failed => self.add(key, key.create_time),
            PutBack::NothingToDo => {
                self.cleared.insert(key);
            }
            PutBack::CannotSet => {}
        }
    }

    /// Whether the session has dealt with this process's priority: lowered or
    /// recorded it, or found nothing of its own to put back.
    fn handled(&self, key: ProcessKey) -> bool {
        self.cleared.contains(&key)
            || self
                .by_pid
                .get(&key.pid)
                .is_some_and(|spans| spans.iter().any(|s| s.key == key))
    }

    /// Whether `child` was started by a process while the session had that
    /// process at Below Normal. The parent is the newest process with the
    /// parent ID that started before the child; one the tracker knows of
    /// counts too, so a reused ID is not taken for a lowered parent.
    pub fn is_heir(&self, child: &ProcessInfo, tracker: &ProcessTracker) -> bool {
        let born = child.key.create_time;
        if !child.key.create_time_known() {
            return false;
        }
        let Some(span) = self
            .by_pid
            .get(&child.parent_pid)
            .into_iter()
            .flatten()
            .filter(|s| s.key.create_time <= born && s.key != child.key)
            .max_by_key(|s| s.key.create_time)
        else {
            return false;
        };
        if let Some(other) = tracker.get_by_pid(child.parent_pid)
            && other.key != span.key
            && other.key.create_time > span.key.create_time
            && other.key.create_time <= born
        {
            return false;
        }
        span.from <= born && span.until.is_none_or(|until| born < until)
    }
}

/// A process for the policy to look at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub process: ProcessInfo,
    /// Started by a process the session had lowered (ADR-033).
    pub heir: bool,
    /// Its program is in use, or a program in use started it. Only a heir is
    /// a candidate then, so its inherited priority can be put back.
    pub in_use: bool,
}

/// Processes in the user's session that the session has not looked at yet:
/// those not in use that have run for [`MIN_AGE_SECS`], and heirs of a
/// lowered process that are in use, whatever their age. Whether each may be
/// changed is decided later, by the classifier, in [`apply`].
pub fn candidates(
    tracker: &ProcessTracker,
    seen: &HashSet<ProcessKey>,
    user_session: u32,
    in_use: &InUse,
    lowered: &Lowered,
    now: u64,
) -> Vec<Candidate> {
    tracker
        .iter()
        .filter(|p| !seen.contains(&p.key) && p.session_id == Some(user_session))
        .filter(|p| !p.image.is_empty())
        .filter_map(|p| {
            let used = in_use.contains(p);
            let heir = lowered.is_heir(p, tracker);
            let wanted = if used { heir } else { old_enough(p, now) };
            wanted.then(|| Candidate {
                process: p.clone(),
                heir,
                in_use: used,
            })
        })
        .collect()
}

/// What [`apply`] did with one candidate.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Done {
    /// What each action did. Empty if the process was left alone.
    pub outcomes: Vec<(Action, ApplyOutcome)>,
    /// Why it was left alone, if it is protected: the category, for the
    /// pass summary.
    pub protected: Option<&'static str>,
    /// For a heir that was not to be lowered: what putting it back found.
    pub put_back: Option<PutBack>,
    /// What trimming its working set did, if the policy trims.
    pub trimmed: Option<Trimmed>,
}

/// What putting back a heir found (ADR-033).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PutBack {
    /// It was at Below Normal, was recorded, and is at Normal again.
    Restored,
    /// It was recorded, and putting it back failed. Stop tries again.
    Failed,
    /// It is not at a priority it inherited from the session, or it has ended.
    NothingToDo,
    /// It could not be recorded, or its priority cannot be set.
    CannotSet,
}

/// Applies the policy to one candidate, if the classifier leaves it
/// unprotected and it is not in use: both actions when it throttles, each
/// through its module, gates and journal record included, then the trim
/// when it trims. A heir has its inherited priority recorded rather than
/// set; if it is protected or in use, that is put back at once.
pub fn apply(
    journal: &mut Journal,
    session_id: u64,
    candidate: &Candidate,
    facts: &Facts,
    ctx: &Context<'_>,
    restorers: &[&dyn Restorer],
    policy: Policy,
) -> Done {
    let process = &candidate.process;
    let name = process.file_name();
    let pid = process.key.pid;
    // The policy approves this process by name; the classifier decides.
    let approved = Approved::new([name]);
    let checked = process_target::check(process, facts, ctx, &approved);
    let protected = match &checked {
        Err(Refusal::Protected(p)) => Some(p.category.label()),
        _ => None,
    };
    let target = match checked {
        Ok(target) if !candidate.in_use => target,
        _ => {
            let put_back = candidate
                .heir
                .then(|| put_back(journal, session_id, process, restorers));
            return Done {
                outcomes: Vec::new(),
                protected,
                put_back,
                trimmed: None,
            };
        }
    };
    if !policy.throttle {
        // Nothing was lowered, so there are no heirs to look after.
        return Done {
            trimmed: Some(trim(name, &target)),
            ..Done::default()
        };
    }
    if candidate.heir {
        log_info!("background policy: throttling {name} ({pid}), started by a throttled program");
    } else {
        log_info!("background policy: throttling {name} ({pid})");
    }
    let outcomes: Vec<(Action, ApplyOutcome)> = Action::ALL
        .iter()
        .map(|&action| {
            let outcome = match action {
                EcoQos => ecoqos::use_ecoqos(journal, session_id, process, facts, ctx, &approved),
                LowerPriority if candidate.heir => {
                    adopt(journal, session_id, process, facts, ctx, &approved)
                }
                LowerPriority => {
                    priority::lower_priority(journal, session_id, process, facts, ctx, &approved)
                }
            };
            (action, outcome)
        })
        .collect();
    // A heir whose priority was left as it was, because it was set on
    // purpose, has nothing to put back later.
    let left_as_set = candidate.heir
        && outcomes.iter().any(|(action, outcome)| {
            *action == LowerPriority && matches!(outcome, ApplyOutcome::Skipped(_))
        });
    Done {
        outcomes,
        protected: None,
        put_back: left_as_set.then_some(PutBack::NothingToDo),
        trimmed: policy.trim.then(|| trim(name, &target)),
    }
}

/// Trims one process the gates let through, and logs what it freed.
fn trim(name: &str, target: &process_target::Target) -> Trimmed {
    let trimmed = memory::trim(target);
    let pid = target.pid;
    match &trimmed {
        Trimmed::Done { .. } => log_info!(
            "memory trim: {name} ({pid}): {} MB out of its working set",
            memory::mb(trimmed.freed())
        ),
        Trimmed::Skipped(why) => log_info!("memory trim: skipped {name} ({pid}): {why}"),
        Trimmed::Failed(error) => log_warn!("memory trim: {name} ({pid}): {}", error.detail),
    }
    trimmed
}

/// A heir's priority: recorded as the session's if it inherited Below
/// Normal, or lowered as usual if it did not.
fn adopt(
    journal: &mut Journal,
    session_id: u64,
    process: &ProcessInfo,
    facts: &Facts,
    ctx: &Context<'_>,
    approved: &Approved,
) -> ApplyOutcome {
    let Ok(target) = process_target::check(process, facts, ctx, approved) else {
        return ApplyOutcome::Skipped("refused".into());
    };
    match priority::adopt_inherited(journal, session_id, &target) {
        ApplyOutcome::Skipped(_) => {
            priority::lower_priority(journal, session_id, process, facts, ctx, approved)
        }
        outcome => outcome,
    }
}

/// Puts a heir that is not to be throttled back to Normal, if it inherited
/// Below Normal: recorded first, then restored. For one that is protected or
/// in use, or when no more processes may be throttled.
pub fn put_back(
    journal: &mut Journal,
    session_id: u64,
    process: &ProcessInfo,
    restorers: &[&dyn Restorer],
) -> PutBack {
    let record = match record_inherited(journal, session_id, process) {
        Ok(record) => record,
        Err(found) => return found,
    };
    let name = process.file_name();
    let pid = process.key.pid;
    let summary = journal.restore(&[record], restorers);
    if summary.restored == 1 {
        log_info!(
            "background policy: {name} ({pid}) inherited Below Normal from a throttled \
             program; put back to Normal"
        );
        PutBack::Restored
    } else {
        log_warn!(
            "background policy: {name} ({pid}) inherited Below Normal from a throttled \
             program; putting it back failed, Stop tries again"
        );
        PutBack::Failed
    }
}

/// Records `process` as at Below Normal by inheritance, if it is and its
/// priority can be set. `Err` says why there is no record.
fn record_inherited(
    journal: &mut Journal,
    session_id: u64,
    process: &ProcessInfo,
) -> Result<u64, PutBack> {
    if !process.key.create_time_known() {
        return Err(PutBack::CannotSet);
    }
    let target = process_target::Target {
        pid: process.key.pid,
        create_time: process.key.create_time,
    };
    // Nothing is recorded that could not be put back.
    if !priority::can_set(&target) {
        return Err(PutBack::CannotSet);
    }
    match priority::adopt_inherited(journal, session_id, &target) {
        ApplyOutcome::Applied { record } => Ok(record),
        ApplyOutcome::Skipped(_) => Err(PutBack::NothingToDo),
        ApplyOutcome::Failed { error, .. } | ApplyOutcome::NeedsRestore { error, .. } => {
            log_warn!(
                "background policy: {} ({}) could not be recorded: {}",
                process.file_name(),
                process.key.pid,
                error.detail
            );
            Err(PutBack::CannotSet)
        }
    }
}

/// Puts back to Normal every process in `tracker` that inherited Below
/// Normal from one the session lowered and that no pass has recorded
/// (ADR-033), whatever its age: Stop restores only what the journal lists.
/// Protected programs are included, as this only undoes the session's own
/// change. Each is recorded first, and all are restored together. What could
/// not be put back stays in the journal for Restore.
pub fn put_back_heirs(
    journal: &mut Journal,
    session_id: u64,
    tracker: &ProcessTracker,
    lowered: &mut Lowered,
    restorers: &[&dyn Restorer],
) -> RestoreSummary {
    // Oldest first, so what a heir started is found after the heir.
    let mut processes: Vec<&ProcessInfo> = tracker.iter().collect();
    processes.sort_unstable_by_key(|p| p.key.create_time);
    let mut records = Vec::new();
    let mut found = Vec::new();
    for process in processes {
        let key = process.key;
        if lowered.handled(key) || !lowered.is_heir(process, tracker) {
            continue;
        }
        match record_inherited(journal, session_id, process) {
            Ok(record) => {
                log_info!(
                    "background policy: {} ({}) inherited Below Normal from a throttled \
                     program; putting it back",
                    process.file_name(),
                    key.pid
                );
                lowered.add(key, key.create_time);
                records.push(record);
                found.push(key);
            }
            Err(why) => lowered.settle(key, why, filetime_now()),
        }
    }
    let summary = journal.restore(&records, restorers);
    // One that could not be put back stays lowered.
    let still = priority::unrestored(journal);
    let at = filetime_now();
    for key in found.into_iter().filter(|key| !still.contains(key)) {
        lowered.end(key, at);
    }
    summary
}

/// Protected processes a pass left alone, by category, for one log line
/// (docs/OPTIMIZATION_SAFETY.md §3.3).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProtectedCount(BTreeMap<&'static str, u32>);

impl ProtectedCount {
    pub fn add(&mut self, category: &'static str) {
        *self.0.entry(category).or_default() += 1;
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl std::fmt::Display for ProtectedCount {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut first = true;
        for (category, count) in &self.0 {
            if !first {
                f.write_str(", ")?;
            }
            first = false;
            write!(f, "{category} {count}")?;
        }
        Ok(())
    }
}

/// A process the policy changed in this session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Throttled {
    pub program: String,
    pub file_name: String,
    /// The journal records of its changes.
    pub records: Vec<u64>,
    /// FILETIME from which its priority was Below Normal because of the
    /// session, if it was lowered or inherited Below Normal.
    pub lowered_since: Option<u64>,
}

impl Throttled {
    /// What `apply` did to `candidate`, if it changed anything. `started`
    /// is a FILETIME taken before `apply` ran.
    pub fn from_outcomes(
        candidate: &Candidate,
        outcomes: &[(Action, ApplyOutcome)],
        started: u64,
    ) -> Option<Self> {
        let process = &candidate.process;
        let mut lowered_since = None;
        let records: Vec<u64> = outcomes
            .iter()
            .filter_map(|(action, outcome)| match outcome {
                ApplyOutcome::Applied { record } => {
                    if *action == LowerPriority {
                        lowered_since = Some(if candidate.heir {
                            process.key.create_time.min(started)
                        } else {
                            started
                        });
                    }
                    Some(*record)
                }
                _ => None,
            })
            .collect();
        (!records.is_empty()).then(|| Self {
            program: program(process),
            file_name: process.file_name().to_owned(),
            records,
            lowered_since,
        })
    }
}

/// Why a throttled process's changes are put back during the session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Release {
    /// Its program came into the foreground or opened an audio session, or
    /// a program in use started it.
    InUse,
    /// It exited; its records are closed.
    Exited,
}

/// The throttled processes whose changes should be put back now.
pub fn to_release(
    throttled: &HashMap<ProcessKey, Throttled>,
    tracker: &ProcessTracker,
    in_use: &InUse,
) -> Vec<(ProcessKey, Release)> {
    let mut found: Vec<(ProcessKey, Release)> = throttled
        .iter()
        .filter_map(|(key, t)| {
            if tracker.get(*key).is_none() {
                Some((*key, Release::Exited))
            } else if in_use.programs.contains(&t.program) || in_use.started.contains(key) {
                Some((*key, Release::InUse))
            } else {
                None
            }
        })
        .collect();
    found.sort_unstable_by_key(|(key, _)| key.pid);
    found
}

/// What the policy did in one session, per module.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Results {
    policy: Policy,
    /// changed, skipped, failed; in the order of `Action::ALL`.
    counts: [(u32, u32, u32); 2],
    /// changed, skipped, failed, for the trim.
    trims: (u32, u32, u32),
}

impl Results {
    pub fn new(policy: Policy) -> Self {
        Self {
            policy,
            ..Self::default()
        }
    }

    pub fn record(&mut self, action: Action, outcome: &ApplyOutcome) {
        let index = Action::ALL.iter().position(|a| *a == action).unwrap_or(0);
        let (changed, skipped, failed) = &mut self.counts[index];
        let counter = match outcome {
            ApplyOutcome::Applied { .. } => changed,
            ApplyOutcome::Skipped(_) => skipped,
            ApplyOutcome::Failed { .. } | ApplyOutcome::NeedsRestore { .. } => failed,
        };
        *counter = counter.saturating_add(1);
    }

    pub fn record_trim(&mut self, trimmed: &Trimmed) {
        let (changed, skipped, failed) = &mut self.trims;
        let counter = match trimmed {
            Trimmed::Done { .. } => changed,
            Trimmed::Skipped(_) => skipped,
            Trimmed::Failed(_) => failed,
        };
        *counter = counter.saturating_add(1);
    }

    /// A report for each module the policy uses.
    pub fn reports(&self) -> Vec<ModuleReport> {
        let throttle = Action::ALL
            .iter()
            .zip(self.counts)
            .filter(|_| self.policy.throttle)
            .map(|(action, (c, s, f))| ModuleReport::from_counts(action.module(), c, s, f));
        let (c, s, f) = self.trims;
        let trim = self
            .policy
            .trim
            .then(|| ModuleReport::from_counts(ModuleId::MemoryTrim, c, s, f));
        throttle.chain(trim).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::journal::NewRecord;
    use crate::process_target::testing::{Family, Sleeper, temp_dir, with_context};
    use game_detection::sys;
    use optimizer_core::protocol::ModuleOutcome;
    use process_engine::AudioState;
    use windows::Win32::System::Threading::{
        BELOW_NORMAL_PRIORITY_CLASS, GetPriorityClass, IDLE_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS,
        SetPriorityClass,
    };

    fn restorers() -> Vec<Box<dyn Restorer>> {
        crate::server::restorers()
    }

    fn refs(restorers: &[Box<dyn Restorer>]) -> Vec<&dyn Restorer> {
        restorers.iter().map(|r| r.as_ref()).collect()
    }

    fn candidate(process: ProcessInfo) -> Candidate {
        Candidate {
            process,
            heir: false,
            in_use: false,
        }
    }

    /// Later than any process started so far by [`MIN_AGE_SECS`].
    fn later() -> u64 {
        filetime_now() + (MIN_AGE_SECS + 1) * FILETIME_PER_SEC
    }

    fn own_process() -> ProcessInfo {
        sys::snapshot()
            .unwrap()
            .into_iter()
            .find(|p| p.key.pid == std::process::id())
            .unwrap()
    }

    #[test]
    fn every_action_is_reversible_by_a_registered_restorer() {
        // Each action's module has a restorer that recovery runs.
        let dir = temp_dir("bg-restorers");
        let mut journal = Journal::open(Some(&dir));
        let restorers = restorers();
        let operation = |action| match action {
            EcoQos => "set_execution_speed",
            LowerPriority => "set_priority_class",
        };
        for action in Action::ALL {
            let id = journal
                .begin(NewRecord {
                    session_id: 1,
                    module: action.module(),
                    operation: operation(action).into(),
                    target: serde_json::json!({"pid": 1, "create_time": 1}),
                    original: serde_json::json!("x"),
                    desired: serde_json::json!("y"),
                })
                .unwrap();
            let record = journal
                .records()
                .iter()
                .find(|r| r.id == id)
                .unwrap()
                .clone();
            assert!(
                restorers.iter().any(|r| r.handles(&record)),
                "{action:?} has no restorer"
            );
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_cap_fits_in_the_journal_with_room_to_spare() {
        let per_process = Action::ALL.len();
        assert!(MAX_THROTTLED * per_process <= crate::journal::MAX_INCOMPLETE * 3 / 4);
    }

    #[test]
    fn results_count_per_module() {
        // Only the modules the policy uses are reported.
        assert!(Results::default().reports().is_empty());
        let trim_only = Results::new(Policy {
            throttle: false,
            trim: true,
        });
        let modules: Vec<ModuleId> = trim_only.reports().iter().map(|m| m.module).collect();
        assert_eq!(modules, [ModuleId::MemoryTrim]);
        let mut both = Results::new(Policy {
            throttle: true,
            trim: true,
        });
        both.record_trim(&Trimmed::Done {
            before: None,
            after: None,
        });
        both.record_trim(&Trimmed::Skipped("ended".into()));
        let trim = both.reports()[2].clone();
        assert_eq!(
            (trim.module, trim.outcome, trim.changed, trim.skipped),
            (ModuleId::MemoryTrim, ModuleOutcome::Applied, 1, 1)
        );

        let mut r = Results::new(Policy::THROTTLE);
        let reports = r.reports();
        assert_eq!(reports.len(), 2);
        assert!(reports.iter().all(|m| m.outcome == ModuleOutcome::Skipped));
        r.record(EcoQos, &ApplyOutcome::Applied { record: 1 });
        r.record(EcoQos, &ApplyOutcome::Skipped("protected".into()));
        r.record(
            LowerPriority,
            &ApplyOutcome::NeedsRestore {
                error: crate::journal::ErrorInfo::new(None, "x"),
                record: 2,
            },
        );
        let reports = r.reports();
        assert_eq!(
            (
                reports[0].module,
                reports[0].outcome,
                reports[0].changed,
                reports[0].skipped
            ),
            (ModuleId::ProcessEcoqos, ModuleOutcome::Applied, 1, 1)
        );
        assert_eq!(
            (reports[1].module, reports[1].outcome, reports[1].failed),
            (ModuleId::ProcessPriority, ModuleOutcome::Failed, 1)
        );
    }

    #[test]
    fn the_rest_after_a_program_scales_with_its_disk_time_and_is_bounded() {
        let pacing = Pacing::DEFAULT;
        let ms = Duration::from_millis;
        // Short saves still rest a little; typical ones rest twice as long.
        assert_eq!(pacing.nap(Duration::ZERO), ms(5));
        assert_eq!(pacing.nap(ms(18)), ms(36));
        // A slow disk is never waited out for more than a quarter of a second.
        assert_eq!(pacing.nap(Duration::from_secs(1)), ms(250));
        assert_eq!(pacing.nap(Duration::MAX), ms(250));
        // Off means off, and a step is never zero.
        assert_eq!(Pacing::OFF.nap(Duration::from_secs(1)), Duration::ZERO);
        let zero = Pacing {
            slice: Duration::ZERO,
            ..Pacing::DEFAULT
        };
        assert_eq!(zero.slice(), ms(1));
        // A minimum above the maximum does not panic.
        let odd = Pacing {
            min: ms(300),
            ..Pacing::DEFAULT
        };
        assert_eq!(odd.nap(Duration::ZERO), ms(250));
    }

    #[test]
    fn filetime_now_matches_process_start_times() {
        let sleeper = Sleeper::start("bg-clock");
        let born = sleeper.info().key.create_time;
        let now = filetime_now();
        assert!(now >= born && now - born < 60 * FILETIME_PER_SEC);
        assert!(!old_enough(&sleeper.info(), now));
        assert!(old_enough(&sleeper.info(), later()));
    }

    #[test]
    fn an_unknown_program_gets_both_changes_and_both_are_restored() {
        // Any name: the policy has no list.
        let sleeper = Sleeper::start("bg-unknown");
        let dir = temp_dir("bg-apply");
        let mut journal = Journal::open(Some(&dir));
        let restorers = restorers();
        let c = candidate(sleeper.info());
        let facts = process_engine::probe(&c.process);
        let started = filetime_now();
        let done = with_context(|ctx| {
            apply(
                &mut journal,
                1,
                &c,
                &facts,
                ctx,
                &refs(&restorers),
                Policy::THROTTLE,
            )
        });
        assert_eq!(done.outcomes.len(), 2);
        for (action, outcome) in &done.outcomes {
            assert!(
                matches!(outcome, ApplyOutcome::Applied { .. }),
                "{action:?}: {outcome:?}"
            );
        }
        let throttled = Throttled::from_outcomes(&c, &done.outcomes, started).unwrap();
        assert_eq!(throttled.records.len(), 2);
        assert_eq!(throttled.lowered_since, Some(started));
        assert_eq!(journal.incomplete().count(), 2);
        // Put back by record, as when the user switches to it.
        let summary = journal.restore(&throttled.records, &refs(&restorers));
        assert_eq!((summary.restored, summary.remaining), (2, 0));
        assert_eq!(journal.incomplete().count(), 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_protected_process_gets_no_outcome_and_is_counted() {
        // This test process runs in the session being optimised, but it is
        // the foreground here, which the classifier protects.
        let sleeper = Sleeper::start("bg-foreground");
        let dir = temp_dir("bg-protected");
        let mut journal = Journal::open(Some(&dir));
        let restorers = restorers();
        let c = candidate(sleeper.info());
        let facts = process_engine::probe(&c.process);
        let done = with_context(|ctx| {
            let ctx = Context {
                foreground: process_engine::Foreground::Process(c.process.key),
                ..*ctx
            };
            apply(
                &mut journal,
                1,
                &c,
                &facts,
                &ctx,
                &refs(&restorers),
                Policy::THROTTLE,
            )
        });
        assert!(done.outcomes.is_empty(), "{done:?}");
        assert!(done.protected.is_some() && done.put_back.is_none());
        assert_eq!(journal.incomplete().count(), 0);
        let mut count = ProtectedCount::default();
        count.add("Windows component");
        count.add("audio");
        count.add("Windows component");
        assert_eq!(count.to_string(), "Windows component 2, audio 1");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_trim_alone_changes_nothing_it_would_have_to_put_back() {
        let sleeper = Sleeper::start("bg-trim");
        let dir = temp_dir("bg-trim");
        let mut journal = Journal::open(Some(&dir));
        let restorers = restorers();
        let c = candidate(sleeper.info());
        let facts = process_engine::probe(&c.process);
        let trim_only = Policy {
            throttle: false,
            trim: true,
        };
        let done = with_context(|ctx| {
            apply(
                &mut journal,
                1,
                &c,
                &facts,
                ctx,
                &refs(&restorers),
                trim_only,
            )
        });
        assert!(done.outcomes.is_empty(), "{done:?}");
        assert!(
            matches!(done.trimmed, Some(Trimmed::Done { .. })),
            "{done:?}"
        );
        assert_eq!(journal.records().len(), 0);
        assert!(Throttled::from_outcomes(&c, &done.outcomes, filetime_now()).is_none());
        // Its priority is as it was.
        assert_eq!(priority_of(&sleeper), NORMAL_PRIORITY_CLASS.0);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn with_both_the_throttle_is_recorded_and_the_trim_is_not() {
        let sleeper = Sleeper::start("bg-trim-both");
        let dir = temp_dir("bg-trim-both");
        let mut journal = Journal::open(Some(&dir));
        let restorers = restorers();
        let c = candidate(sleeper.info());
        let facts = process_engine::probe(&c.process);
        let both = Policy {
            throttle: true,
            trim: true,
        };
        let done =
            with_context(|ctx| apply(&mut journal, 1, &c, &facts, ctx, &refs(&restorers), both));
        assert_eq!(done.outcomes.len(), 2);
        assert!(
            matches!(done.trimmed, Some(Trimmed::Done { .. })),
            "{done:?}"
        );
        assert_eq!(journal.incomplete().count(), 2);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_protected_process_is_not_trimmed() {
        let sleeper = Sleeper::start("bg-trim-foreground");
        let dir = temp_dir("bg-trim-protected");
        let mut journal = Journal::open(Some(&dir));
        let restorers = restorers();
        let c = candidate(sleeper.info());
        let facts = process_engine::probe(&c.process);
        let both = Policy {
            throttle: true,
            trim: true,
        };
        let done = with_context(|ctx| {
            let ctx = Context {
                foreground: process_engine::Foreground::Process(c.process.key),
                ..*ctx
            };
            apply(&mut journal, 1, &c, &facts, &ctx, &refs(&restorers), both)
        });
        assert!(
            done.protected.is_some() && done.trimmed.is_none(),
            "{done:?}"
        );
        // Nor is a program in use.
        let used = Candidate {
            in_use: true,
            ..candidate(sleeper.info())
        };
        let done =
            with_context(|ctx| apply(&mut journal, 1, &used, &facts, ctx, &refs(&restorers), both));
        assert!(
            done.trimmed.is_none() && done.outcomes.is_empty(),
            "{done:?}"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn candidates_skip_seen_young_other_sessions_and_programs_in_use() {
        let a = Sleeper::start_as("bg-a.exe");
        let b = Sleeper::start_as("bg-b.exe");
        let mut tracker = ProcessTracker::new();
        tracker.apply_start(a.info());
        tracker.apply_start(b.info());
        let session = a.info().session_id.unwrap();
        let mut seen = HashSet::new();
        let none = InUse::default();
        let lowered = Lowered::default();
        let found = |seen: &HashSet<ProcessKey>, session, used: &InUse, now| {
            candidates(&tracker, seen, session, used, &lowered, now)
        };
        assert_eq!(found(&seen, session, &none, later()).len(), 2);
        // Too young yet.
        assert!(found(&seen, session, &none, filetime_now()).is_empty());
        assert!(found(&seen, session + 1, &none, later()).is_empty());
        seen.insert(a.info().key);
        let left = found(&seen, session, &none, later());
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].process.key, b.info().key);
        assert!(!left[0].heir && !left[0].in_use);
        // b in the foreground: its program is in use.
        let used = in_use(&tracker, Some(b.info().key), None);
        assert!(found(&seen, session, &used, later()).is_empty());
    }

    #[test]
    fn processes_a_program_in_use_started_are_in_use_too() {
        // The test process stands for an editor in the foreground; the
        // sleepers are the tools it started.
        let child = Sleeper::start_as("bg-tool.exe");
        let own = own_process();
        let mut tracker = ProcessTracker::new();
        tracker.apply_start(own.clone());
        tracker.apply_start(child.info());
        let used = in_use(&tracker, Some(own.key), None);
        assert!(used.contains(&child.info()));
        assert!(used.started.contains(&child.info().key));
        let mut throttled = HashMap::new();
        throttled.insert(
            child.info().key,
            Throttled {
                program: program(&child.info()),
                file_name: "bg-tool.exe".into(),
                records: vec![1],
                lowered_since: None,
            },
        );
        assert_eq!(
            to_release(&throttled, &tracker, &used),
            vec![(child.info().key, Release::InUse)]
        );
        // Nothing in use: nothing started by it either.
        assert_eq!(in_use(&tracker, None, None), InUse::default());
    }

    #[test]
    fn programs_in_use_cover_every_process_of_the_program() {
        let main = Sleeper::start_as("bg-browser.exe");
        let mut tracker = ProcessTracker::new();
        let mut helper = main.info();
        helper.key.pid += 100_000;
        tracker.apply_start(main.info());
        tracker.apply_start(helper.clone());
        let mut audio = AudioSessions::default();
        audio.insert(helper.key.pid, AudioState::Active);
        let used = in_use(&tracker, None, Some(&audio));
        assert_eq!(used.programs, HashSet::from([program(&main.info())]));
        // The main process was throttled; the helper's sound releases it.
        let mut throttled = HashMap::new();
        throttled.insert(
            main.info().key,
            Throttled {
                program: program(&main.info()),
                file_name: "bg-browser.exe".into(),
                records: vec![1, 2],
                lowered_since: None,
            },
        );
        assert_eq!(
            to_release(&throttled, &tracker, &used),
            vec![(main.info().key, Release::InUse)]
        );
        assert!(to_release(&throttled, &tracker, &InUse::default()).is_empty());
        // Once it exits, its records are closed.
        tracker.apply_stop(main.info().key, &main.info().image);
        assert_eq!(
            to_release(&throttled, &tracker, &InUse::default()),
            vec![(main.info().key, Release::Exited)]
        );
    }

    fn info(pid: u32, create_time: u64, parent_pid: u32) -> ProcessInfo {
        ProcessInfo {
            key: ProcessKey::new(pid, create_time),
            parent_pid,
            session_id: Some(1),
            image: format!(r"C:\Tools\p{pid}.exe"),
        }
    }

    #[test]
    fn a_heir_is_a_child_started_while_its_parent_was_lowered() {
        let tracker = ProcessTracker::new();
        let mut lowered = Lowered::default();
        let parent = ProcessKey::new(10, 100);
        lowered.add(parent, 200);
        // Started before the parent was lowered: born at Normal.
        assert!(!lowered.is_heir(&info(11, 150, 10), &tracker));
        assert!(lowered.is_heir(&info(12, 250, 10), &tracker));
        lowered.end(parent, 300);
        assert!(lowered.is_heir(&info(13, 299, 10), &tracker));
        // Started after the parent was put back.
        assert!(!lowered.is_heir(&info(14, 300, 10), &tracker));
        // Another parent ID, or an unknown start time.
        assert!(!lowered.is_heir(&info(15, 250, 99), &tracker));
        assert!(!lowered.is_heir(&info(16, 0, 10), &tracker));
    }

    #[test]
    fn a_reused_parent_id_is_not_taken_for_a_lowered_parent() {
        let mut lowered = Lowered::default();
        lowered.add(ProcessKey::new(10, 100), 200);
        // The lowered parent ended unnoticed; a new process took its ID and
        // started the child.
        let mut tracker = ProcessTracker::new();
        tracker.apply_start(info(10, 400, 1));
        assert!(!lowered.is_heir(&info(20, 500, 10), &tracker));
        // Without that newer process, the lowered one is the parent.
        assert!(lowered.is_heir(&info(20, 500, 10), &ProcessTracker::new()));
    }

    #[test]
    fn heirs_in_use_are_candidates_whatever_their_age() {
        let child = Sleeper::start_as("bg-heir-young.exe");
        let own = own_process();
        let mut tracker = ProcessTracker::new();
        tracker.apply_start(own.clone());
        tracker.apply_start(child.info());
        let session = child.info().session_id.unwrap();
        let mut lowered = Lowered::default();
        lowered.add(own.key, own.key.create_time);
        let used = in_use(&tracker, Some(own.key), None);
        let now = filetime_now();
        let found = candidates(&tracker, &HashSet::new(), session, &used, &lowered, now);
        let heir = found
            .iter()
            .find(|c| c.process.key == child.info().key)
            .unwrap();
        assert!(heir.heir && heir.in_use);
        // Not a heir: an in-use process is never a candidate.
        let found = candidates(
            &tracker,
            &HashSet::new(),
            session,
            &used,
            &Lowered::default(),
            later(),
        );
        assert!(found.iter().all(|c| c.process.key != child.info().key));
    }

    fn priority_of(sleeper: &Sleeper) -> u32 {
        // SAFETY: std's child handle has full access.
        unsafe { GetPriorityClass(sleeper.handle()) }
    }

    /// As if the sleeper inherited Below Normal from a lowered parent.
    fn inherit(sleeper: &Sleeper) {
        // SAFETY: as above.
        unsafe { SetPriorityClass(sleeper.handle(), BELOW_NORMAL_PRIORITY_CLASS) }.unwrap();
    }

    #[test]
    fn a_heir_in_use_is_put_back_to_normal_at_once() {
        let sleeper = Sleeper::start("bg-heir-used");
        inherit(&sleeper);
        let dir = temp_dir("bg-heir-used");
        let mut journal = Journal::open(Some(&dir));
        let restorers = restorers();
        let c = Candidate {
            process: sleeper.info(),
            heir: true,
            in_use: true,
        };
        let facts = process_engine::probe(&c.process);
        let done = with_context(|ctx| {
            apply(
                &mut journal,
                1,
                &c,
                &facts,
                ctx,
                &refs(&restorers),
                Policy::THROTTLE,
            )
        });
        assert!(done.outcomes.is_empty(), "{done:?}");
        assert_eq!(done.put_back, Some(PutBack::Restored));
        assert_eq!(priority_of(&sleeper), NORMAL_PRIORITY_CLASS.0);
        assert_eq!(journal.incomplete().count(), 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn stop_finds_the_heirs_no_pass_reached_and_nothing_else() {
        // At Below Normal before the parent was lowered: not from the session.
        let before = Sleeper::start("bg-stop-before");
        inherit(&before);
        std::thread::sleep(Duration::from_millis(100));
        // The test process stands for the program the session lowered.
        let own = own_process();
        let mut lowered = Lowered::default();
        lowered.add(own.key, filetime_now());
        std::thread::sleep(Duration::from_millis(100));
        // Too young for a pass, one that did not inherit, and one at a
        // priority this product never sets.
        let young = Sleeper::start("bg-stop-young");
        inherit(&young);
        let normal = Sleeper::start("bg-stop-normal");
        let idle = Sleeper::start("bg-stop-idle");
        // SAFETY: std's child handle has full access.
        unsafe { SetPriorityClass(idle.handle(), IDLE_PRIORITY_CLASS) }.unwrap();
        let mut tracker = ProcessTracker::new();
        for sleeper in [&before, &young, &normal, &idle] {
            tracker.apply_start(sleeper.info());
        }
        let dir = temp_dir("bg-stop-heirs");
        let mut journal = Journal::open(Some(&dir));
        let restorers = restorers();

        let summary = put_back_heirs(&mut journal, 1, &tracker, &mut lowered, &refs(&restorers));
        assert_eq!((summary.restored, summary.remaining), (1, 0));
        assert_eq!(priority_of(&young), NORMAL_PRIORITY_CLASS.0);
        assert_eq!(priority_of(&before), BELOW_NORMAL_PRIORITY_CLASS.0);
        assert_eq!(priority_of(&normal), NORMAL_PRIORITY_CLASS.0);
        assert_eq!(priority_of(&idle), IDLE_PRIORITY_CLASS.0);
        assert_eq!(journal.records().len(), 1);

        // Each is looked at once: Below Normal set afterwards is not ours.
        inherit(&young);
        inherit(&normal);
        let again = put_back_heirs(&mut journal, 1, &tracker, &mut lowered, &refs(&restorers));
        assert_eq!(again, RestoreSummary::default());
        assert_eq!(priority_of(&young), BELOW_NORMAL_PRIORITY_CLASS.0);
        assert_eq!(priority_of(&normal), BELOW_NORMAL_PRIORITY_CLASS.0);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn what_a_heir_started_is_put_back_too() {
        // cmd at Below Normal, and the program it started, which inherited it.
        let family = Family::start("bg-chain");
        let own = own_process();
        let mut lowered = Lowered::default();
        lowered.add(own.key, own.key.create_time);
        let mut tracker = ProcessTracker::new();
        tracker.apply_start(family.parent());
        tracker.apply_start(family.child());
        let dir = temp_dir("bg-chain");
        let mut journal = Journal::open(Some(&dir));
        let restorers = restorers();
        assert_eq!(family.child_class(), BELOW_NORMAL_PRIORITY_CLASS.0);
        let summary = put_back_heirs(&mut journal, 1, &tracker, &mut lowered, &refs(&restorers));
        assert_eq!((summary.restored, summary.remaining), (2, 0));
        assert_eq!(family.child_class(), NORMAL_PRIORITY_CLASS.0);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_heir_left_to_run_is_recorded_and_stop_puts_it_back_to_normal() {
        let sleeper = Sleeper::start("bg-heir-kept");
        inherit(&sleeper);
        let dir = temp_dir("bg-heir-kept");
        let mut journal = Journal::open(Some(&dir));
        let restorers = restorers();
        let c = Candidate {
            process: sleeper.info(),
            heir: true,
            in_use: false,
        };
        let facts = process_engine::probe(&c.process);
        let started = filetime_now();
        let done = with_context(|ctx| {
            apply(
                &mut journal,
                1,
                &c,
                &facts,
                ctx,
                &refs(&restorers),
                Policy::THROTTLE,
            )
        });
        assert!(
            done.outcomes
                .iter()
                .all(|(_, o)| matches!(o, ApplyOutcome::Applied { .. })),
            "{done:?}"
        );
        // Recorded, not written: it is still at Below Normal.
        assert_eq!(priority_of(&sleeper), BELOW_NORMAL_PRIORITY_CLASS.0);
        let throttled = Throttled::from_outcomes(&c, &done.outcomes, started).unwrap();
        assert_eq!(throttled.lowered_since, Some(c.process.key.create_time));
        // Stop restores everything still incomplete.
        let summary = journal.restore_incomplete(&refs(&restorers));
        assert_eq!((summary.restored, summary.remaining), (2, 0));
        assert_eq!(priority_of(&sleeper), NORMAL_PRIORITY_CLASS.0);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_heir_at_normal_is_lowered_as_usual() {
        let sleeper = Sleeper::start("bg-heir-normal");
        let dir = temp_dir("bg-heir-normal");
        let mut journal = Journal::open(Some(&dir));
        let restorers = restorers();
        let c = Candidate {
            process: sleeper.info(),
            heir: true,
            in_use: false,
        };
        let facts = process_engine::probe(&c.process);
        let done = with_context(|ctx| {
            apply(
                &mut journal,
                1,
                &c,
                &facts,
                ctx,
                &refs(&restorers),
                Policy::THROTTLE,
            )
        });
        assert_eq!(done.outcomes.len(), 2);
        assert_eq!(priority_of(&sleeper), BELOW_NORMAL_PRIORITY_CLASS.0);
        let summary = journal.restore_incomplete(&refs(&restorers));
        assert_eq!(summary.remaining, 0);
        assert_eq!(priority_of(&sleeper), NORMAL_PRIORITY_CLASS.0);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
