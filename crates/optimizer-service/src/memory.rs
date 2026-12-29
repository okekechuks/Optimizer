//! Trimming a background program's working set: the "Improve input delay"
//! switch (ADR-049, GO-080).
//!
//! When the switch is on, each program the background policy may change has
//! its memory taken out of its working set once, with
//! `SetProcessWorkingSetSize(-1, -1)`, which Windows documents as removing
//! as many pages as possible. The pages are not lost: Windows keeps them on
//! its standby and modified lists, gives them back when the program touches
//! them again, and otherwise gives the memory to a program that needs it,
//! such as the game.
//!
//! The trim changes no setting. The working-set limits stay as they were,
//! so there is nothing to put back: it has no journal record and no
//! restorer, and Stop does not touch it. It never ends, suspends or pauses
//! a process. It reaches only the processes the policy may change, through
//! the same gates: never a game, anti-cheat, Windows itself or a program in
//! use.

use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::{
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_QUOTA, SetProcessWorkingSetSize,
};

use crate::journal::ErrorInfo;
use crate::operation::OpError;
use crate::process_target::{self, Target};

/// What trimming one process did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Trimmed {
    /// Its working set, in bytes, before and after, where Windows gave it.
    Done {
        before: Option<u64>,
        after: Option<u64>,
    },
    /// It ended, or its ID now belongs to another program.
    Skipped(String),
    Failed(ErrorInfo),
}

impl Trimmed {
    /// Bytes it took out of the working set, where both sizes are known.
    pub fn freed(&self) -> u64 {
        match self {
            Self::Done {
                before: Some(before),
                after: Some(after),
            } => before.saturating_sub(*after),
            _ => 0,
        }
    }
}

/// Takes the pages of `target` out of its working set.
pub fn trim(target: &Target) -> Trimmed {
    let access = PROCESS_SET_QUOTA | PROCESS_QUERY_LIMITED_INFORMATION;
    let handle = match process_target::open(target, access) {
        Ok(handle) => handle,
        Err(OpError::Gone(why)) => return Trimmed::Skipped(why),
        Err(OpError::Failed(error)) => return Trimmed::Failed(error),
    };
    let before = working_set(handle.0);
    // SAFETY: a handle with PROCESS_SET_QUOTA, closed by its guard.
    // (usize::MAX, usize::MAX) is the documented "remove as many pages as
    // possible"; it sets no limit.
    if let Err(e) = unsafe { SetProcessWorkingSetSize(handle.0, usize::MAX, usize::MAX) } {
        return Trimmed::Failed(process_target::win_error("trimming the working set", &e));
    }
    Trimmed::Done {
        before,
        after: working_set(handle.0),
    }
}

/// The working set of a process, in bytes, if Windows gives it.
pub fn working_set(process: HANDLE) -> Option<u64> {
    let size = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    let mut counters = PROCESS_MEMORY_COUNTERS {
        cb: size,
        ..Default::default()
    };
    // SAFETY: a valid handle and an out-pointer of the size given.
    unsafe { K32GetProcessMemoryInfo(process, &mut counters, size) }
        .as_bool()
        .then_some(counters.WorkingSetSize as u64)
}

/// Physical memory Windows can give to programs now, in bytes.
pub fn available() -> Option<u64> {
    let mut status = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: an out-pointer with its length set.
    unsafe { GlobalMemoryStatusEx(&mut status) }.ok()?;
    Some(status.ullAvailPhys)
}

/// Bytes as whole megabytes, for the log.
pub fn mb(bytes: u64) -> u64 {
    bytes / (1024 * 1024)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process_target::testing::Sleeper;

    #[test]
    fn a_trim_takes_pages_out_and_the_program_keeps_running() {
        let sleeper = Sleeper::start("trim");
        // Let it load before it is measured.
        std::thread::sleep(std::time::Duration::from_millis(500));
        let trimmed = trim(&sleeper.target());
        let Trimmed::Done {
            before: Some(before),
            after: Some(after),
        } = trimmed
        else {
            panic!("not trimmed: {trimmed:?}");
        };
        assert!(after < before, "before {before}, after {after}");
        assert_eq!(trimmed.freed(), before - after);
        // Nothing about it was ended or paused.
        let mut sleeper = sleeper;
        assert!(sleeper.child.try_wait().unwrap().is_none(), "still running");
    }

    #[test]
    fn an_ended_program_is_skipped_not_failed() {
        let mut sleeper = Sleeper::start("trim-ended");
        let target = sleeper.target();
        sleeper.child.kill().unwrap();
        sleeper.child.wait().unwrap();
        assert!(matches!(trim(&target), Trimmed::Skipped(_)));
    }

    #[test]
    fn a_reused_id_is_not_trimmed() {
        let sleeper = Sleeper::start("trim-reused");
        let mut target = sleeper.target();
        target.create_time += 1;
        assert!(matches!(trim(&target), Trimmed::Skipped(_)));
    }

    #[test]
    fn available_memory_is_read() {
        let bytes = available().expect("available memory");
        assert!(bytes > 0);
    }
}
