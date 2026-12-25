//! EcoQoS: marking a background process as efficiency work and putting it
//! back (GO-034, ADR-023, docs/OPTIMIZATION_SAFETY.md §4).
//!
//! Windows keeps a power-throttling policy per process. Its execution-speed
//! part has three states: Windows decides (the default), EcoQoS (throttled:
//! lower clock speed, and on hybrid CPUs Windows may prefer efficiency
//! cores), and HighQoS (never throttled). EcoQoS is a scheduling hint, not a
//! placement: nothing here promises which core a process runs on.
//!
//! This module is narrow on purpose:
//!
//! - It only ever sets EcoQoS, and only on a process whose execution speed
//!   Windows decides. A process that chose its own (EcoQoS or HighQoS, or
//!   Efficiency mode in Task Manager) is left alone.
//! - It changes only the execution-speed bit. Other throttling policies of
//!   the process, such as timer resolution, are read and written back as
//!   they are.
//! - A target passes the gates every per-process module shares
//!   (`process_target`): approved, identified, and not protected.
//!
//! The change goes through `operation::apply`, so the original state is in
//! the journal first, and `OperationRestorer` puts it back.

use std::ffi::c_void;
use std::fmt;

use game_detection::ProcessInfo;
use optimizer_core::protocol::ModuleId;
use process_engine::{Context, Facts};
use serde::{Deserialize, Serialize};
use windows::Win32::System::Threading::{
    GetProcessInformation, PROCESS_POWER_THROTTLING_CURRENT_VERSION,
    PROCESS_POWER_THROTTLING_EXECUTION_SPEED, PROCESS_POWER_THROTTLING_STATE,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_INFORMATION, ProcessPowerThrottling,
    SetProcessInformation,
};

use crate::journal::Journal;
use crate::operation::{ApplyOutcome, OpError, Operation, Recorded};
use crate::process_target::{self, Approved, Change, Handle, Target, open, win_error};

/// The execution-speed bit of the throttling masks.
const EXECUTION_SPEED: u32 = PROCESS_POWER_THROTTLING_EXECUTION_SPEED;

/// The execution-speed part of a process's power-throttling policy.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionSpeed {
    /// Windows decides, by its own heuristics.
    Default,
    /// EcoQoS: throttled as efficiency work.
    Eco,
    /// HighQoS: never throttled.
    High,
}

impl ExecutionSpeed {
    fn from_masks(control: u32, state: u32) -> Self {
        match (control & EXECUTION_SPEED != 0, state & EXECUTION_SPEED != 0) {
            (false, _) => Self::Default,
            (true, true) => Self::Eco,
            (true, false) => Self::High,
        }
    }

    /// `masks` with only the execution-speed bit set to this state.
    fn apply_to(self, (control, state): (u32, u32)) -> (u32, u32) {
        let (control, state) = (control & !EXECUTION_SPEED, state & !EXECUTION_SPEED);
        match self {
            Self::Default => (control, state),
            Self::Eco => (control | EXECUTION_SPEED, state | EXECUTION_SPEED),
            Self::High => (control | EXECUTION_SPEED, state),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Default => "decided by Windows",
            Self::Eco => "EcoQoS",
            Self::High => "HighQoS",
        }
    }
}

impl fmt::Display for ExecutionSpeed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// Marks `process` as EcoQoS for `session_id`, if policy allows and Windows
/// decides its execution speed now. Skips, with the reason, anything else.
pub fn use_ecoqos(
    journal: &mut Journal,
    session_id: u64,
    process: &ProcessInfo,
    facts: &Facts,
    ctx: &Context<'_>,
    approved: &Approved,
) -> ApplyOutcome {
    let change = Change {
        op: &ProcessEcoQos,
        label: "ecoqos",
        desired: ExecutionSpeed::Eco,
        ready: |current| match current {
            ExecutionSpeed::Default => Ok(()),
            other => Err(format!("its execution speed is set to {other}, on purpose")),
        },
    };
    process_target::change_process(journal, session_id, process, facts, ctx, approved, &change)
}

/// Reads and sets one process's execution-speed throttling.
pub struct ProcessEcoQos;

impl Operation for ProcessEcoQos {
    type Target = Target;
    type State = ExecutionSpeed;

    fn module(&self) -> ModuleId {
        ModuleId::ProcessEcoqos
    }

    fn name(&self) -> &'static str {
        "set_execution_speed"
    }

    fn read(&self, target: &Target) -> Result<ExecutionSpeed, OpError> {
        let process = open(target, PROCESS_QUERY_LIMITED_INFORMATION)?;
        let (control, state) = masks(&process)?;
        Ok(ExecutionSpeed::from_masks(control, state))
    }

    fn write(
        &self,
        _recorded: &Recorded,
        target: &Target,
        speed: &ExecutionSpeed,
    ) -> Result<(), OpError> {
        let process = open(
            target,
            PROCESS_SET_INFORMATION | PROCESS_QUERY_LIMITED_INFORMATION,
        )?;
        // Read and write on the same handle, changing only our bit, so the
        // process's other throttling policies stay as they are.
        let (control, state) = speed.apply_to(masks(&process)?);
        let mut info = PROCESS_POWER_THROTTLING_STATE {
            Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: control,
            StateMask: state,
        };
        // SAFETY: the buffer is a PROCESS_POWER_THROTTLING_STATE and its
        // size is passed.
        unsafe {
            SetProcessInformation(
                process.0,
                ProcessPowerThrottling,
                (&mut info as *mut PROCESS_POWER_THROTTLING_STATE).cast::<c_void>(),
                size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
            )
        }
        .map_err(|e| OpError::Failed(win_error("setting power throttling", &e)))
    }
}

/// The process's throttling control and state masks.
fn masks(process: &Handle) -> Result<(u32, u32), OpError> {
    let mut info = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ..Default::default()
    };
    // SAFETY: as in `write`.
    unsafe {
        GetProcessInformation(
            process.0,
            ProcessPowerThrottling,
            (&mut info as *mut PROCESS_POWER_THROTTLING_STATE).cast::<c_void>(),
            size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
        )
    }
    .map_err(|e| OpError::Failed(win_error("reading power throttling", &e)))?;
    Ok((info.ControlMask, info.StateMask))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::background::filetime_now;
    use crate::journal::Status;
    use crate::operation::{self, OperationRestorer};
    use crate::process_target::testing::{Family, Sleeper, temp_dir, with_context};
    use windows::Win32::System::Threading::{
        BELOW_NORMAL_PRIORITY_CLASS, PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION,
    };

    const TIMER: u32 = PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION;

    fn masks_of(sleeper: &Sleeper) -> (u32, u32) {
        masks(&Handle(duplicate(sleeper))).unwrap()
    }

    fn set_masks(sleeper: &Sleeper, control: u32, state: u32) {
        let mut info = PROCESS_POWER_THROTTLING_STATE {
            Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: control,
            StateMask: state,
        };
        // SAFETY: std's child handle has full access; the buffer is sized.
        unsafe {
            SetProcessInformation(
                sleeper.handle(),
                ProcessPowerThrottling,
                (&mut info as *mut PROCESS_POWER_THROTTLING_STATE).cast::<c_void>(),
                size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
            )
        }
        .unwrap();
    }

    /// A handle of our own, so `Handle`'s drop does not close std's.
    fn duplicate(sleeper: &Sleeper) -> windows::Win32::Foundation::HANDLE {
        use windows::Win32::Foundation::{DUPLICATE_SAME_ACCESS, DuplicateHandle};
        use windows::Win32::System::Threading::GetCurrentProcess;
        let mut copy = Default::default();
        // SAFETY: duplicating a valid handle within this process.
        unsafe {
            DuplicateHandle(
                GetCurrentProcess(),
                sleeper.handle(),
                GetCurrentProcess(),
                &mut copy,
                0,
                false,
                DUPLICATE_SAME_ACCESS,
            )
        }
        .unwrap();
        copy
    }

    fn eco(journal: &mut Journal, sleeper: &Sleeper) -> ApplyOutcome {
        let info = sleeper.info();
        let facts = process_engine::probe(&info);
        with_context(|ctx| use_ecoqos(journal, 1, &info, &facts, ctx, &sleeper.approved()))
    }

    #[test]
    fn the_three_states_map_to_the_execution_speed_bit_only() {
        use ExecutionSpeed::*;
        assert_eq!(ExecutionSpeed::from_masks(0, 0), Default);
        assert_eq!(ExecutionSpeed::from_masks(TIMER, TIMER), Default);
        assert_eq!(ExecutionSpeed::from_masks(1, 1), Eco);
        assert_eq!(ExecutionSpeed::from_masks(1, 0), High);
        // Writing changes only bit 0; other bits pass through.
        let other = (TIMER, TIMER);
        assert_eq!(Eco.apply_to(other), (TIMER | 1, TIMER | 1));
        assert_eq!(High.apply_to(other), (TIMER | 1, TIMER));
        assert_eq!(Default.apply_to((TIMER | 1, TIMER | 1)), other);
        for speed in [Default, Eco, High] {
            let (c, s) = speed.apply_to(other);
            assert_eq!(ExecutionSpeed::from_masks(c, s), speed);
        }
        // Records name the state, and nothing else parses.
        assert_eq!(serde_json::to_value(Eco).unwrap(), serde_json::json!("eco"));
        assert!(serde_json::from_str::<ExecutionSpeed>("\"turbo\"").is_err());
    }

    #[test]
    fn an_approved_process_is_marked_ecoqos_recorded_and_restored() {
        let sleeper = Sleeper::start("q1");
        assert_eq!(
            ProcessEcoQos.read(&sleeper.target()),
            Ok(ExecutionSpeed::Default)
        );
        let dir = temp_dir("q1");
        let mut journal = Journal::open(Some(&dir));

        let outcome = eco(&mut journal, &sleeper);
        let ApplyOutcome::Applied { record } = outcome else {
            panic!("{outcome:?}");
        };
        assert_eq!(masks_of(&sleeper), (1, 1), "Windows reports EcoQoS");
        // The record is on disk. Its mark may still be only in memory, until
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
        assert_eq!(r.module.known(), Some(ModuleId::ProcessEcoqos));
        assert_eq!(r.original, serde_json::json!("default"));
        assert_eq!(r.desired, serde_json::json!("eco"));
        assert_eq!(status_of(&journal), Status::Applied, "in memory");
        journal.flush().unwrap();
        assert_eq!(status_of(&Journal::open(Some(&dir))), Status::Applied);

        let summary = journal.restore_incomplete(&[&OperationRestorer(ProcessEcoQos)]);
        assert_eq!((summary.restored, summary.remaining), (1, 0));
        assert_eq!(masks_of(&sleeper), (0, 0), "back to Windows deciding");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn other_throttling_policies_of_the_process_are_kept() {
        let sleeper = Sleeper::start("q2");
        set_masks(&sleeper, TIMER, TIMER);
        let dir = temp_dir("q2");
        let mut journal = Journal::open(Some(&dir));
        let outcome = eco(&mut journal, &sleeper);
        assert!(
            matches!(outcome, ApplyOutcome::Applied { .. }),
            "{outcome:?}"
        );
        assert_eq!(masks_of(&sleeper), (TIMER | 1, TIMER | 1));
        journal.restore_incomplete(&[&OperationRestorer(ProcessEcoQos)]);
        assert_eq!(masks_of(&sleeper), (TIMER, TIMER));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn recovery_after_the_service_dies_restores_it() {
        let sleeper = Sleeper::start("q3");
        let dir = temp_dir("q3");
        {
            let mut journal = Journal::open(Some(&dir));
            assert!(matches!(
                eco(&mut journal, &sleeper),
                ApplyOutcome::Applied { .. }
            ));
        }
        assert_eq!(masks_of(&sleeper), (1, 1));
        let mut journal = Journal::open(Some(&dir));
        let summary = journal.restore_incomplete(&[&OperationRestorer(ProcessEcoQos)]);
        assert_eq!((summary.restored, summary.remaining), (1, 0));
        assert_eq!(masks_of(&sleeper), (0, 0));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_process_that_chose_its_own_execution_speed_is_left_alone() {
        let sleeper = Sleeper::start("q4");
        let dir = temp_dir("q4");
        let mut journal = Journal::open(Some(&dir));
        for (control, state) in [(1, 1), (1, 0)] {
            set_masks(&sleeper, control, state);
            let outcome = eco(&mut journal, &sleeper);
            assert!(
                matches!(&outcome, ApplyOutcome::Skipped(why) if why.contains("on purpose")),
                "{outcome:?}"
            );
            assert_eq!(masks_of(&sleeper), (control, state));
        }
        assert!(journal.records().is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// GO-035: Windows gives a program the Below Normal class of the one that
    /// started it (ADR-033), but not its EcoQoS. Stop relies on that: it looks
    /// for what a throttled program started by priority only. If this fails,
    /// those programs keep EcoQoS after Stop.
    #[test]
    fn a_program_started_by_a_throttled_one_does_not_inherit_ecoqos() {
        let dir = temp_dir("q7");
        let mut journal = Journal::open(Some(&dir));
        let mut throttled_at = 0;
        // `cmd` is at Below Normal, and is marked before it starts its program.
        let family = Family::start_after("ecoqos", |parent| {
            let target = Target {
                pid: parent.key.pid,
                create_time: parent.key.create_time,
            };
            let outcome = operation::apply(
                &mut journal,
                1,
                &ProcessEcoQos,
                &target,
                &ExecutionSpeed::Eco,
            );
            assert!(
                matches!(outcome, ApplyOutcome::Applied { .. }),
                "{outcome:?}"
            );
            throttled_at = filetime_now();
        });
        let child = family.child();
        assert!(
            child.key.create_time > throttled_at,
            "the program started before its parent was marked, so this shows nothing"
        );
        let masks_at = |pid, create_time| {
            let target = Target { pid, create_time };
            masks(&open(&target, PROCESS_QUERY_LIMITED_INFORMATION).unwrap()).unwrap()
        };
        let parent = family.parent().key;
        assert_eq!(masks_at(parent.pid, parent.create_time), (1, 1));
        assert_eq!(family.child_class(), BELOW_NORMAL_PRIORITY_CLASS.0);
        assert_eq!(masks_at(child.key.pid, child.key.create_time), (0, 0));

        let summary = journal.restore_incomplete(&[&OperationRestorer(ProcessEcoQos)]);
        assert_eq!((summary.restored, summary.remaining), (1, 0));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn restore_does_not_guess_when_the_state_changed_or_the_process_ended() {
        let dir = temp_dir("q5");
        let mut journal = Journal::open(Some(&dir));
        let changed = Sleeper::start("q5a");
        let mut ended = Sleeper::start("q5b");
        for sleeper in [&changed, &ended] {
            assert!(matches!(
                eco(&mut journal, sleeper),
                ApplyOutcome::Applied { .. }
            ));
        }
        set_masks(&changed, 1, 0); // the program asked for HighQoS meanwhile
        ended.child.kill().unwrap();
        ended.child.wait().unwrap();

        let summary = journal.restore_incomplete(&[&OperationRestorer(ProcessEcoQos)]);
        assert_eq!((summary.not_restorable, summary.remaining), (2, 0));
        assert_eq!(masks_of(&changed), (1, 0), "the program's choice is kept");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn unapproved_and_reused_processes_are_never_touched() {
        let sleeper = Sleeper::start("q6");
        let dir = temp_dir("q6");
        let mut journal = Journal::open(Some(&dir));
        let info = sleeper.info();
        let facts = process_engine::probe(&info);
        let outcome = with_context(|ctx| {
            use_ecoqos(
                &mut journal,
                1,
                &info,
                &facts,
                ctx,
                &Approved::new(["other.exe"]),
            )
        });
        assert!(matches!(outcome, ApplyOutcome::Skipped(_)));

        let real = sleeper.target();
        let impostor = Target {
            create_time: real.create_time + 1,
            ..real
        };
        assert!(matches!(
            ProcessEcoQos.read(&impostor),
            Err(OpError::Gone(_))
        ));
        assert!(matches!(
            operation::apply(
                &mut journal,
                1,
                &ProcessEcoQos,
                &impostor,
                &ExecutionSpeed::Eco
            ),
            ApplyOutcome::Skipped(_)
        ));
        assert_eq!(masks_of(&sleeper), (0, 0));
        assert!(journal.records().is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
