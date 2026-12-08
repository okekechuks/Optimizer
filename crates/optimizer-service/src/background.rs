//! The background-app policy (GO-035, ADR-024, docs/OPTIMIZATION_SAFETY.md §3).
//!
//! Which processes the per-process modules may change during a session, and
//! how. The policy is a fixed list of background helpers: sync clients,
//! updaters and similar programs whose work can wait while a game runs. Each
//! entry names the changes it allows. Nothing else is touched.
//!
//! Every action is reversible and recorded first: EcoQoS (ADR-023) and Below
//! Normal priority (ADR-022). There is no action that ends, suspends or
//! pauses a process, and none can be added without a new variant here, an
//! operation with a restorer, and a review.
//!
//! Being on the list is necessary, not sufficient. Each process still passes
//! the shared gates (`process_target`): known start time, not protected by
//! the classifier (ADR-021), and in the state the module may start from.

use game_detection::{ProcessInfo, ProcessKey, ProcessTracker};
use optimizer_core::protocol::{ModuleId, ModuleReport};
use process_engine::{Context, Facts};

use crate::ecoqos;
use crate::journal::Journal;
use crate::log::log_info;
use crate::operation::ApplyOutcome;
use crate::priority;
use crate::process_target::Approved;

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

/// One background helper the policy may change.
pub struct Entry {
    /// File name, lowercase.
    pub executable: &'static str,
    /// What it is, for the log and for review of the list.
    pub what: &'static str,
    pub actions: &'static [Action],
}

use Action::{EcoQos, LowerPriority};

const BOTH: &[Action] = &[EcoQos, LowerPriority];

/// The list. Each entry runs in the user's session, has no work the user is
/// waiting on during a game, and is not protected by the classifier's
/// lists (a test checks that). Sync clients keep syncing, only slower.
pub const ENTRIES: &[Entry] = &[
    Entry {
        executable: "onedrive.exe",
        what: "Microsoft OneDrive file sync",
        actions: BOTH,
    },
    Entry {
        executable: "dropbox.exe",
        what: "Dropbox file sync",
        actions: BOTH,
    },
    Entry {
        executable: "googledrivefs.exe",
        what: "Google Drive for desktop file sync",
        actions: BOTH,
    },
    Entry {
        executable: "iclouddrive.exe",
        what: "iCloud Drive file sync",
        actions: BOTH,
    },
    Entry {
        executable: "icloudphotos.exe",
        what: "iCloud Photos sync",
        actions: BOTH,
    },
    Entry {
        executable: "megasync.exe",
        what: "MEGA file sync",
        actions: BOTH,
    },
    Entry {
        executable: "coresync.exe",
        what: "Adobe Creative Cloud file sync",
        actions: BOTH,
    },
    Entry {
        executable: "ccxprocess.exe",
        what: "Adobe Creative Cloud background helper",
        actions: BOTH,
    },
    Entry {
        executable: "adobecollabsync.exe",
        what: "Adobe Acrobat document sync",
        actions: BOTH,
    },
    Entry {
        executable: "adobearm.exe",
        what: "Adobe Acrobat updater",
        actions: BOTH,
    },
    Entry {
        executable: "jusched.exe",
        what: "Java update scheduler",
        actions: BOTH,
    },
    Entry {
        executable: "sdxhelper.exe",
        what: "Microsoft Office background helper",
        actions: BOTH,
    },
    Entry {
        executable: "microsoftstartfeedprovider.exe",
        what: "Windows widgets news feed",
        actions: BOTH,
    },
];

/// The entry for a file name, if the policy lists it.
pub fn entry(file_name: &str) -> Option<&'static Entry> {
    let name = file_name.to_lowercase();
    ENTRIES.iter().find(|e| e.executable == name)
}

/// Listed processes the session has not looked at yet.
pub fn candidates(
    tracker: &ProcessTracker,
    seen: &std::collections::HashSet<ProcessKey>,
) -> Vec<ProcessInfo> {
    tracker
        .iter()
        .filter(|p| !seen.contains(&p.key) && entry(p.file_name()).is_some())
        .cloned()
        .collect()
}

/// Applies the entry's actions to one listed process. Each action goes
/// through its module, gates and journal record included.
pub fn apply(
    journal: &mut Journal,
    session_id: u64,
    process: &ProcessInfo,
    facts: &Facts,
    ctx: &Context<'_>,
) -> Vec<(Action, ApplyOutcome)> {
    let Some(entry) = entry(process.file_name()) else {
        return Vec::new();
    };
    log_info!(
        "background policy: {} ({}) is {}",
        process.file_name(),
        process.key.pid,
        entry.what
    );
    let approved = Approved::new([entry.executable]);
    entry
        .actions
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
    use std::collections::HashSet;

    #[test]
    fn the_list_is_well_formed_and_never_names_a_protected_program() {
        let mut seen = HashSet::new();
        for e in ENTRIES {
            assert!(e.executable.ends_with(".exe"), "{}", e.executable);
            assert_eq!(e.executable, e.executable.to_lowercase());
            assert!(seen.insert(e.executable), "{} listed twice", e.executable);
            assert!(!e.actions.is_empty() && !e.what.is_empty());
            assert!(
                process_engine::rules::by_name(e.executable).is_none(),
                "{} is on a protected list",
                e.executable
            );
        }
        assert_eq!(entry("OneDrive.EXE").unwrap().executable, "onedrive.exe");
        assert!(entry("game.exe").is_none());
    }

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
    fn a_listed_background_helper_gets_both_changes_and_both_are_restored() {
        // A harmless process under a listed name.
        let sleeper = Sleeper::start_as("jusched.exe");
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
        assert_eq!(journal.incomplete().count(), 2);
        let restorers = crate::server::restorers();
        let refs: Vec<&dyn Restorer> = restorers.iter().map(|r| r.as_ref()).collect();
        let summary = journal.restore_incomplete(&refs);
        assert_eq!((summary.restored, summary.remaining), (2, 0));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn candidates_are_listed_processes_not_yet_seen() {
        let sleeper = Sleeper::start_as("sdxhelper.exe");
        let other = Sleeper::start("bg-other");
        let mut tracker = ProcessTracker::new();
        tracker.apply_start(sleeper.info());
        tracker.apply_start(other.info());
        let mut seen = HashSet::new();
        let found = candidates(&tracker, &seen);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].key, sleeper.info().key);
        seen.insert(found[0].key);
        assert!(candidates(&tracker, &seen).is_empty());
    }
}
