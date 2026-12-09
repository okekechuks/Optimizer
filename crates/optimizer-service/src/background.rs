//! The background-app policy (GO-035, ADR-024, ADR-032,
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
//! alone too, and so is every other process of the same program.
//!
//! Every action is reversible and recorded first: EcoQoS (ADR-023) and Below
//! Normal priority (ADR-022). There is no action that ends, suspends or
//! pauses a process, and none can be added without a new variant here, an
//! operation with a restorer, and a review.
//!
//! A throttled program the user switches to, or that opens an audio
//! session, gets its changes put back at once and is left alone for the rest
//! of the session. The changes of a throttled process that exits are closed
//! in the journal, so a long session does not fill it.

use std::collections::{HashMap, HashSet};

use game_detection::{ProcessInfo, ProcessKey, ProcessTracker};
use optimizer_core::protocol::{ModuleId, ModuleReport};
use process_engine::{AudioSessions, Context, Facts};

use crate::ecoqos;
use crate::journal::Journal;
use crate::log::log_info;
use crate::operation::ApplyOutcome;
use crate::priority;
use crate::process_target::{self, Approved};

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

/// The most processes throttled at a time in one session. Each takes up to
/// two journal records; this keeps a quarter of the journal free for the
/// other modules. Processes beyond it are left alone, and the log says so.
pub const MAX_THROTTLED: usize = 384;

/// A program, for "same program" checks: its image path, lowercase. Empty
/// for kernel pseudo-processes, which are never candidates.
pub fn program(process: &ProcessInfo) -> String {
    process.image.to_lowercase()
}

/// The programs in use: the one in the foreground and those with an audio
/// session. Every process of such a program is left alone, so a browser's
/// helper processes are not throttled while its window is in use.
pub fn in_use(
    tracker: &ProcessTracker,
    foreground: Option<ProcessKey>,
    audio: Option<&AudioSessions>,
) -> HashSet<String> {
    let foreground = foreground.and_then(|key| tracker.get(key));
    let audio = audio
        .into_iter()
        .flat_map(|a| a.iter())
        .filter_map(|(pid, _)| tracker.get_by_pid(pid));
    foreground
        .into_iter()
        .chain(audio)
        .map(program)
        .filter(|p| !p.is_empty())
        .collect()
}

/// Processes in the user's session that the session has not looked at yet
/// and whose program is not in use. Whether each may be changed is decided
/// later, by the classifier, in [`apply`].
pub fn candidates(
    tracker: &ProcessTracker,
    seen: &HashSet<ProcessKey>,
    user_session: u32,
    in_use: &HashSet<String>,
) -> Vec<ProcessInfo> {
    tracker
        .iter()
        .filter(|p| {
            !seen.contains(&p.key)
                && p.session_id == Some(user_session)
                && !p.image.is_empty()
                && !in_use.contains(&program(p))
        })
        .cloned()
        .collect()
}

/// Applies both actions to one process, if the classifier leaves it
/// unprotected. Each action goes through its module, gates and journal
/// record included. A protected process gets no outcome at all: most
/// processes are protected, and counting or logging each would hide what
/// the policy did.
pub fn apply(
    journal: &mut Journal,
    session_id: u64,
    process: &ProcessInfo,
    facts: &Facts,
    ctx: &Context<'_>,
) -> Vec<(Action, ApplyOutcome)> {
    // The policy approves this process by name; the classifier decides.
    let approved = Approved::new([process.file_name()]);
    if process_target::check(process, facts, ctx, &approved).is_err() {
        return Vec::new();
    }
    log_info!(
        "background policy: throttling {} ({})",
        process.file_name(),
        process.key.pid
    );
    Action::ALL
        .iter()
        .map(|&action| {
            let outcome = match action {
                EcoQos => ecoqos::use_ecoqos(journal, session_id, process, facts, ctx, &approved),
                LowerPriority => {
                    priority::lower_priority(journal, session_id, process, facts, ctx, &approved)
                }
            };
            (action, outcome)
        })
        .collect()
}

/// A process the policy changed in this session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Throttled {
    pub program: String,
    pub file_name: String,
    /// The journal records of its changes.
    pub records: Vec<u64>,
}

impl Throttled {
    /// What `apply` did to `process`, if it changed anything.
    pub fn from_outcomes(
        process: &ProcessInfo,
        outcomes: &[(Action, ApplyOutcome)],
    ) -> Option<Self> {
        let records: Vec<u64> = outcomes
            .iter()
            .filter_map(|(_, outcome)| match outcome {
                ApplyOutcome::Applied { record } => Some(*record),
                _ => None,
            })
            .collect();
        (!records.is_empty()).then(|| Self {
            program: program(process),
            file_name: process.file_name().to_owned(),
            records,
        })
    }
}

/// Why a throttled process's changes are put back during the session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Release {
    /// Its program came into the foreground or opened an audio session.
    InUse,
    /// It exited; its records are closed.
    Exited,
}

/// The throttled processes whose changes should be put back now.
pub fn to_release(
    throttled: &HashMap<ProcessKey, Throttled>,
    tracker: &ProcessTracker,
    in_use: &HashSet<String>,
) -> Vec<(ProcessKey, Release)> {
    let mut found: Vec<(ProcessKey, Release)> = throttled
        .iter()
        .filter_map(|(key, t)| {
            if tracker.get(*key).is_none() {
                Some((*key, Release::Exited))
            } else if in_use.contains(&t.program) {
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
    /// changed, skipped, failed; in the order of `Action::ALL`.
    counts: [(u32, u32, u32); 2],
}

impl Results {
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

    pub fn reports(&self) -> Vec<ModuleReport> {
        Action::ALL
            .iter()
            .zip(self.counts)
            .map(|(action, (c, s, f))| ModuleReport::from_counts(action.module(), c, s, f))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::journal::{NewRecord, Restorer};
    use crate::process_target::testing::{Sleeper, temp_dir, with_context};
    use optimizer_core::protocol::ModuleOutcome;
    use process_engine::AudioState;

    #[test]
    fn every_action_is_reversible_by_a_registered_restorer() {
        // Each action's module has a restorer that recovery runs.
        let dir = temp_dir("bg-restorers");
        let mut journal = Journal::open(Some(&dir));
        let restorers = crate::server::restorers();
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
        let mut r = Results::default();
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
    fn an_unknown_program_gets_both_changes_and_both_are_restored() {
        // Any name: the policy has no list.
        let sleeper = Sleeper::start("bg-unknown");
        let dir = temp_dir("bg-apply");
        let mut journal = Journal::open(Some(&dir));
        let info = sleeper.info();
        let facts = process_engine::probe(&info);
        let outcomes = with_context(|ctx| apply(&mut journal, 1, &info, &facts, ctx));
        assert_eq!(outcomes.len(), 2);
        for (action, outcome) in &outcomes {
            assert!(
                matches!(outcome, ApplyOutcome::Applied { .. }),
                "{action:?}: {outcome:?}"
            );
        }
        let throttled = Throttled::from_outcomes(&info, &outcomes).unwrap();
        assert_eq!(throttled.records.len(), 2);
        assert_eq!(journal.incomplete().count(), 2);
        // Put back by record, as when the user switches to it.
        let restorers = crate::server::restorers();
        let refs: Vec<&dyn Restorer> = restorers.iter().map(|r| r.as_ref()).collect();
        let summary = journal.restore(&throttled.records, &refs);
        assert_eq!((summary.restored, summary.remaining), (2, 0));
        assert_eq!(journal.incomplete().count(), 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_protected_process_gets_no_outcome() {
        // This test process runs in the session being optimised, but it is
        // the foreground here, which the classifier protects.
        let sleeper = Sleeper::start("bg-foreground");
        let dir = temp_dir("bg-protected");
        let mut journal = Journal::open(Some(&dir));
        let info = sleeper.info();
        let facts = process_engine::probe(&info);
        let outcomes = with_context(|ctx| {
            let ctx = Context {
                foreground: process_engine::Foreground::Process(info.key),
                ..*ctx
            };
            apply(&mut journal, 1, &info, &facts, &ctx)
        });
        assert!(outcomes.is_empty(), "{outcomes:?}");
        assert_eq!(journal.incomplete().count(), 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn candidates_skip_seen_other_sessions_and_programs_in_use() {
        let a = Sleeper::start_as("bg-a.exe");
        let b = Sleeper::start_as("bg-b.exe");
        let mut tracker = ProcessTracker::new();
        tracker.apply_start(a.info());
        tracker.apply_start(b.info());
        let session = a.info().session_id.unwrap();
        let mut seen = HashSet::new();
        let none = HashSet::new();
        assert_eq!(candidates(&tracker, &seen, session, &none).len(), 2);
        assert!(candidates(&tracker, &seen, session + 1, &none).is_empty());
        seen.insert(a.info().key);
        let found = candidates(&tracker, &seen, session, &none);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].key, b.info().key);
        // b in the foreground: its program is in use.
        let used = in_use(&tracker, Some(b.info().key), None);
        assert!(candidates(&tracker, &seen, session, &used).is_empty());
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
        assert_eq!(used, HashSet::from([program(&main.info())]));
        // The main process was throttled; the helper's sound releases it.
        let mut throttled = HashMap::new();
        throttled.insert(
            main.info().key,
            Throttled {
                program: program(&main.info()),
                file_name: "bg-browser.exe".into(),
                records: vec![1, 2],
            },
        );
        assert_eq!(
            to_release(&throttled, &tracker, &used),
            vec![(main.info().key, Release::InUse)]
        );
        assert!(to_release(&throttled, &tracker, &HashSet::new()).is_empty());
        // Once it exits, its records are closed.
        tracker.apply_stop(main.info().key, &main.info().image);
        assert_eq!(
            to_release(&throttled, &tracker, &HashSet::new()),
            vec![(main.info().key, Release::Exited)]
        );
    }
}
