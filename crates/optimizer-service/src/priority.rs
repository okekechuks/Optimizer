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
//! - A target passes the gates every per-process module shares
//!   (`process_target`): approved, identified, and not protected.
//!
//! The change itself goes through `operation::apply`, so the original class
//! is in the journal before the new one is set, and it is restored by
//! [`OperationRestorer`] like every other module's change.

use std::collections::HashSet;
use std::fmt;

use game_detection::{ProcessInfo, ProcessKey};
use optimizer_core::protocol::ModuleId;
use process_engine::{Context, Facts};
use serde::{Deserialize, Serialize};
use windows::Win32::System::Threading::{
    ABOVE_NORMAL_PRIORITY_CLASS, BELOW_NORMAL_PRIORITY_CLASS, GetPriorityClass,
    HIGH_PRIORITY_CLASS, IDLE_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS, PROCESS_CREATION_FLAGS,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_INFORMATION, SetPriorityClass,
};

use crate::journal::{Journal, Status};
use crate::operation::{self, ApplyOutcome, OpError, Operation, Recorded};
use crate::process_target::{self, Approved, Change, Target, last_error, open, win_error};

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
    let change = Change {
        op: &ProcessPriority,
        label: "priority",
        desired: LOWERED,
        ready: |current| {
            if *current == LOWERED_FROM {
                Ok(())
            } else {
                Err(format!(
                    "its priority is {current}, which was set on purpose"
                ))
            }
        },
    };
    process_target::change_process(journal, session_id, process, facts, ctx, approved, &change)
}

/// Records that `target` is at Below Normal only because it inherited it
/// from a parent this session lowered (ADR-033): Windows gives a new process
/// its creator's class when that class is Below Normal. The record says
/// Normal before and Below Normal after, so Restore puts it back to Normal.
/// Nothing is written. Skipped if the process is not at Below Normal.
pub fn adopt_inherited(journal: &mut Journal, session_id: u64, target: &Target) -> ApplyOutcome {
    operation::adopt(
        journal,
        session_id,
        &ProcessPriority,
        target,
        &LOWERED_FROM,
        &LOWERED,
    )
}

/// What `journal` still lists as lowered and still runs, and when each was
/// recorded, in seconds since the Unix epoch: what a service that starts
/// again knows of what the last one had lowered (ADR-033). The mark that a
/// change was made is saved late (ADR-034), so a record that says only
/// `Recorded` counts if its process is lowered now.
///
/// A process that has ended is left out, with whatever it started: when it
/// ended is not known, and its process ID may since have been another's.
pub fn lowered_since(journal: &Journal) -> Vec<(ProcessKey, u64)> {
    journal
        .incomplete()
        .filter(|r| r.module.known() == Some(ModuleId::ProcessPriority))
        .filter_map(|r| {
            let target = serde_json::from_value::<Target>(r.target.clone()).ok()?;
            // Fails for a process that has ended.
            let now = ProcessPriority.read(&target).ok()?;
            let lowered = r.status != Status::Recorded || now == LOWERED;
            let key = ProcessKey::new(target.pid, target.create_time);
            lowered.then_some((key, r.recorded_at))
        })
        .collect()
}

/// The processes whose priority change in `journal` is still to be restored,
/// so is still in force as far as the service knows.
pub fn unrestored(journal: &Journal) -> HashSet<ProcessKey> {
    journal
        .incomplete()
        .filter(|r| r.module.known() == Some(ModuleId::ProcessPriority))
        .filter_map(|r| serde_json::from_value::<Target>(r.target.clone()).ok())
        .map(|t| ProcessKey::new(t.pid, t.create_time))
        .collect()
}

/// Whether this service may set the priority of `target`, which is still
/// the process it names. Asked before adopting a change that is put back at
/// once, so nothing is recorded that cannot be restored.
pub fn can_set(target: &Target) -> bool {
    open(
        target,
        PROCESS_SET_INFORMATION | PROCESS_QUERY_LIMITED_INFORMATION,
    )
    .is_ok()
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::journal::Status;
    use crate::operation::{self, OperationRestorer};
    use crate::process_target::Refusal;
    use crate::process_target::testing::{Sleeper, temp_dir, with_context};
    use game_detection::sys;

    fn class_of(sleeper: &Sleeper) -> u32 {
        // SAFETY: std's child handle has full access.
        unsafe { GetPriorityClass(sleeper.handle()) }
    }

    fn set(sleeper: &Sleeper, class: PROCESS_CREATION_FLAGS) {
        // SAFETY: as above.
        unsafe { SetPriorityClass(sleeper.handle(), class) }.unwrap();
    }

    fn lower(journal: &mut Journal, info: &ProcessInfo, approved: &Approved) -> ApplyOutcome {
        let facts = process_engine::probe(info);
        with_context(|ctx| lower_priority(journal, 1, info, &facts, ctx, approved))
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
        assert_eq!(class_of(&sleeper), normal());
        let dir = temp_dir("a");
        let mut journal = Journal::open(Some(&dir));

        let outcome = lower(&mut journal, &info, &Approved::new([&sleeper.name]));
        let ApplyOutcome::Applied { record } = outcome else {
            panic!("{outcome:?}");
        };
        assert_eq!(class_of(&sleeper), BELOW_NORMAL_PRIORITY_CLASS.0);

        // The original is on disk, with the identity of the process. The
        // mark that says it was applied may still be only in memory, until
        // the next save (ADR-034).
        let status_of = |journal: &Journal| {
            journal
                .records()
                .iter()
                .find(|r| r.id == record)
                .unwrap()
                .status
        };
        let saved = Journal::open(Some(&dir));
        let r = saved.records().iter().find(|r| r.id == record).unwrap();
        assert!(matches!(r.status, Status::Recorded | Status::Applied));
        assert_eq!(r.module.known(), Some(ModuleId::ProcessPriority));
        assert_eq!(r.original, serde_json::json!("normal"));
        assert_eq!(r.desired, serde_json::json!("below_normal"));
        assert_eq!(r.target["pid"], sleeper.child.id());
        assert_eq!(status_of(&journal), Status::Applied, "in memory");
        journal.flush().unwrap();
        assert_eq!(status_of(&Journal::open(Some(&dir))), Status::Applied);

        let summary = journal.restore_incomplete(&[&OperationRestorer(ProcessPriority)]);
        assert_eq!((summary.restored, summary.remaining), (1, 0));
        assert_eq!(class_of(&sleeper), normal());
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
        assert_eq!(class_of(&sleeper), BELOW_NORMAL_PRIORITY_CLASS.0);

        let mut journal = Journal::open(Some(&dir));
        let summary = journal.restore_incomplete(&[&OperationRestorer(ProcessPriority)]);
        assert_eq!((summary.restored, summary.remaining), (1, 0));
        assert_eq!(class_of(&sleeper), normal());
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
        set(&changed, HIGH_PRIORITY_CLASS); // someone else raised it meanwhile
        let mut ended = ended;
        ended.child.kill().unwrap();
        ended.child.wait().unwrap();

        let summary = journal.restore_incomplete(&[&OperationRestorer(ProcessPriority)]);
        assert_eq!((summary.not_restorable, summary.remaining), (2, 0));
        assert_eq!(
            class_of(&changed),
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
            set(&sleeper, class);
            let outcome = lower(
                &mut journal,
                &sleeper.info(),
                &Approved::new([&sleeper.name]),
            );
            assert!(matches!(outcome, ApplyOutcome::Skipped(_)), "{outcome:?}");
            assert_eq!(class_of(&sleeper), class.0);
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

        assert_eq!(class_of(&sleeper), normal());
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
        assert_eq!(class_of(&sleeper), normal());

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
