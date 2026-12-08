//! Foreground context: a supporting signal, never a lifecycle source
//! (GO-024, ADR-018).
//!
//! The service runs in session 0 and cannot see any user's foreground
//! window, so the UI in the user's session reports it. The report is not
//! trusted on its own. It only counts if it names a process this service
//! already tracks from ETW or a snapshot, in the same Windows session as the
//! UI that sent it, with the same creation time when both sides know it.

use crate::identity::ProcessKey;
use crate::tracker::ProcessTracker;

/// What a UI reported, plus the session it reported from (read by the
/// service from the pipe, not from the message).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ForegroundReport {
    /// 0 when no window is in the foreground.
    pub pid: u32,
    /// FILETIME creation time, or 0 if the UI could not read it.
    pub create_time: u64,
    /// Windows session of the reporting UI.
    pub session_id: u32,
}

impl ForegroundReport {
    /// The tracked process this report names, if it passes the checks.
    /// Resolved again on every update, so a report that arrived before ETW
    /// saw the process starts counting once the process is tracked.
    pub fn resolve(&self, tracker: &ProcessTracker) -> Option<ProcessKey> {
        if self.pid == 0 {
            return None;
        }
        let process = tracker.get_by_pid(self.pid)?;
        if process.session_id != Some(self.session_id) {
            return None;
        }
        let reported = ProcessKey::new(self.pid, self.create_time);
        if reported.create_time_known()
            && process.key.create_time_known()
            && reported.create_time != process.key.create_time
        {
            return None;
        }
        Some(process.key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identity::{UNKNOWN_CREATE_TIME, info};

    fn report(pid: u32, create_time: u64, session_id: u32) -> ForegroundReport {
        ForegroundReport {
            pid,
            create_time,
            session_id,
        }
    }

    #[test]
    fn names_a_tracked_process_in_the_same_session() {
        let mut t = ProcessTracker::new();
        let game = info(10, 100, 1, "game.exe"); // session 1
        t.apply_start(game.clone());
        assert_eq!(report(10, 100, 1).resolve(&t), Some(game.key));
        // The UI could not read the creation time: the PID still counts.
        assert_eq!(
            report(10, UNKNOWN_CREATE_TIME, 1).resolve(&t),
            Some(game.key)
        );
    }

    #[test]
    fn refuses_what_the_service_cannot_confirm() {
        let mut t = ProcessTracker::new();
        t.apply_start(info(10, 100, 1, "game.exe"));
        assert_eq!(report(0, 0, 1).resolve(&t), None, "no foreground window");
        assert_eq!(report(11, 0, 1).resolve(&t), None, "not tracked");
        assert_eq!(report(10, 100, 2).resolve(&t), None, "other session");
        assert_eq!(report(10, 999, 1).resolve(&t), None, "PID reused");

        let mut unknown_session = info(12, 120, 1, "x.exe");
        unknown_session.session_id = None;
        t.apply_start(unknown_session);
        assert_eq!(report(12, 120, 1).resolve(&t), None);
    }

    #[test]
    fn counts_once_the_process_is_tracked() {
        let mut t = ProcessTracker::new();
        let early = report(10, 100, 1);
        assert_eq!(early.resolve(&t), None);
        t.apply_start(info(10, 100, 1, "game.exe"));
        assert!(early.resolve(&t).is_some());
    }
}
