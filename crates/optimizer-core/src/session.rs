//! Optimisation session state machine (docs/PROJECT_GUIDELINE.md §5.1).
//!
//! Pure state: it decides whether a transition is allowed. Applying and
//! restoring the actual system changes is done by the caller between the
//! `begin_*` and `finish_*` calls.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionState {
    Idle,
    Preparing,
    Active,
    Restoring,
    AttentionRequired,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartDecision {
    /// Moved to Preparing; apply modules for this session ID next.
    Begin { session_id: u64 },
    /// A session is already active: nothing to do (no duplicate changes).
    AlreadyActive,
    /// A transition is in progress, or a failed session must be restored first.
    Busy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopDecision {
    /// Moved to Restoring; restore the modules of this session next.
    Begin { session_id: u64 },
    /// No session to stop.
    NothingToStop,
    /// Preparing or already Restoring.
    Busy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidTransition {
    pub from: SessionState,
}

#[derive(Debug, Clone)]
pub struct SessionMachine {
    state: SessionState,
    session_id: Option<u64>,
    next_id: u64,
}

impl Default for SessionMachine {
    fn default() -> Self {
        Self::new()
    }
}

impl SessionMachine {
    pub fn new() -> Self {
        Self {
            state: SessionState::Idle,
            session_id: None,
            next_id: 1,
        }
    }

    /// The machine of a service that has just started. `last_session_id` is
    /// the highest session ID the recovery journal has seen, so IDs are not
    /// reused. `unrestored` is a session whose changes recovery could not
    /// fully undo: it starts in AttentionRequired, and Stop retries.
    pub fn after_restart(last_session_id: u64, unrestored: Option<u64>) -> Self {
        let highest = last_session_id.max(unrestored.unwrap_or(0));
        Self {
            state: if unrestored.is_some() {
                SessionState::AttentionRequired
            } else {
                SessionState::Idle
            },
            session_id: unrestored,
            // Saturating: a corrupt number must not wrap and reuse low IDs.
            // The journal also refuses numbers anywhere near the limit.
            next_id: highest.saturating_add(1),
        }
    }

    pub fn state(&self) -> SessionState {
        self.state
    }

    pub fn session_id(&self) -> Option<u64> {
        self.session_id
    }

    /// Idle -> Preparing. Repeated starts never begin a second session.
    pub fn begin_start(&mut self) -> StartDecision {
        match self.state {
            SessionState::Idle => {
                let session_id = self.next_id;
                self.next_id = self.next_id.saturating_add(1);
                self.session_id = Some(session_id);
                self.state = SessionState::Preparing;
                StartDecision::Begin { session_id }
            }
            SessionState::Active => StartDecision::AlreadyActive,
            // AttentionRequired must be restored (Stop) before a new start.
            SessionState::Preparing | SessionState::Restoring | SessionState::AttentionRequired => {
                StartDecision::Busy
            }
        }
    }

    /// Preparing -> Active (everything applied) or AttentionRequired.
    pub fn finish_start(&mut self, all_applied: bool) -> Result<(), InvalidTransition> {
        if self.state != SessionState::Preparing {
            return Err(InvalidTransition { from: self.state });
        }
        self.state = if all_applied {
            SessionState::Active
        } else {
            SessionState::AttentionRequired
        };
        Ok(())
    }

    /// Active -> AttentionRequired: a change made during the session failed
    /// and could not be put back. The session goes on; Stop restores it.
    pub fn change_failed(&mut self) -> Result<(), InvalidTransition> {
        match self.state {
            SessionState::Active => {
                self.state = SessionState::AttentionRequired;
                Ok(())
            }
            SessionState::AttentionRequired => Ok(()),
            from => Err(InvalidTransition { from }),
        }
    }

    /// Active/AttentionRequired -> Restoring. Repeated stops are safe.
    pub fn begin_stop(&mut self) -> StopDecision {
        match (self.state, self.session_id) {
            (SessionState::Active | SessionState::AttentionRequired, Some(session_id)) => {
                self.state = SessionState::Restoring;
                StopDecision::Begin { session_id }
            }
            (SessionState::Preparing | SessionState::Restoring, _) => StopDecision::Busy,
            _ => StopDecision::NothingToStop,
        }
    }

    /// Restoring -> Idle (everything restored) or AttentionRequired.
    pub fn finish_stop(&mut self, all_restored: bool) -> Result<(), InvalidTransition> {
        if self.state != SessionState::Restoring {
            return Err(InvalidTransition { from: self.state });
        }
        if all_restored {
            self.state = SessionState::Idle;
            self.session_id = None;
        } else {
            // Keep the session ID so a retry restores the same session.
            self.state = SessionState::AttentionRequired;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_change_mid_session_needs_attention_and_stop_still_works() {
        let mut m = SessionMachine::new();
        assert!(m.change_failed().is_err(), "no session");
        let StartDecision::Begin { session_id } = m.begin_start() else {
            panic!("start from idle must begin");
        };
        assert!(m.change_failed().is_err(), "while preparing");
        m.finish_start(true).unwrap();
        m.change_failed().unwrap();
        m.change_failed().unwrap();
        assert_eq!(m.state(), SessionState::AttentionRequired);
        assert_eq!(m.begin_stop(), StopDecision::Begin { session_id });
        assert!(m.change_failed().is_err(), "while restoring");
        m.finish_stop(true).unwrap();
        assert_eq!(m.state(), SessionState::Idle);
    }

    #[test]
    fn full_cycle() {
        let mut m = SessionMachine::new();
        assert_eq!(m.state(), SessionState::Idle);
        let StartDecision::Begin { session_id } = m.begin_start() else {
            panic!("start from idle must begin");
        };
        assert_eq!(m.state(), SessionState::Preparing);
        m.finish_start(true).unwrap();
        assert_eq!(m.state(), SessionState::Active);
        assert_eq!(m.begin_stop(), StopDecision::Begin { session_id });
        assert_eq!(m.state(), SessionState::Restoring);
        m.finish_stop(true).unwrap();
        assert_eq!(m.state(), SessionState::Idle);
        assert_eq!(m.session_id(), None);
    }

    #[test]
    fn duplicate_start_does_not_begin_again() {
        let mut m = SessionMachine::new();
        assert!(matches!(m.begin_start(), StartDecision::Begin { .. }));
        assert_eq!(m.begin_start(), StartDecision::Busy);
        m.finish_start(true).unwrap();
        assert_eq!(m.begin_start(), StartDecision::AlreadyActive);
    }

    #[test]
    fn duplicate_stop_is_safe() {
        let mut m = SessionMachine::new();
        assert_eq!(m.begin_stop(), StopDecision::NothingToStop);
        m.begin_start();
        assert_eq!(m.begin_stop(), StopDecision::Busy);
        m.finish_start(true).unwrap();
        assert!(matches!(m.begin_stop(), StopDecision::Begin { .. }));
        assert_eq!(m.begin_stop(), StopDecision::Busy);
        m.finish_stop(true).unwrap();
        assert_eq!(m.begin_stop(), StopDecision::NothingToStop);
    }

    #[test]
    fn partial_apply_needs_restore_before_new_start() {
        let mut m = SessionMachine::new();
        let StartDecision::Begin { session_id } = m.begin_start() else {
            panic!()
        };
        m.finish_start(false).unwrap();
        assert_eq!(m.state(), SessionState::AttentionRequired);
        assert_eq!(m.begin_start(), StartDecision::Busy);
        assert_eq!(m.begin_stop(), StopDecision::Begin { session_id });
    }

    #[test]
    fn failed_restore_keeps_session_for_retry() {
        let mut m = SessionMachine::new();
        let StartDecision::Begin { session_id } = m.begin_start() else {
            panic!()
        };
        m.finish_start(true).unwrap();
        m.begin_stop();
        m.finish_stop(false).unwrap();
        assert_eq!(m.state(), SessionState::AttentionRequired);
        assert_eq!(m.session_id(), Some(session_id));
        assert_eq!(m.begin_stop(), StopDecision::Begin { session_id });
    }

    #[test]
    fn session_ids_are_unique() {
        let mut m = SessionMachine::new();
        let StartDecision::Begin { session_id: first } = m.begin_start() else {
            panic!()
        };
        m.finish_start(true).unwrap();
        m.begin_stop();
        m.finish_stop(true).unwrap();
        let StartDecision::Begin { session_id: second } = m.begin_start() else {
            panic!()
        };
        assert_ne!(first, second);
    }

    #[test]
    fn a_restarted_machine_continues_the_session_numbers() {
        let mut m = SessionMachine::after_restart(7, None);
        assert_eq!(m.state(), SessionState::Idle);
        assert_eq!(m.begin_start(), StartDecision::Begin { session_id: 8 });
    }

    #[test]
    fn a_huge_last_session_number_does_not_overflow() {
        let m = SessionMachine::after_restart(u64::MAX, None);
        assert_eq!(m.next_id, u64::MAX);
        let m = SessionMachine::after_restart(0, Some(u64::MAX));
        assert_eq!(m.state(), SessionState::AttentionRequired);
    }

    #[test]
    fn unrestored_changes_need_attention_before_a_new_session() {
        let mut m = SessionMachine::after_restart(9, Some(9));
        assert_eq!(m.state(), SessionState::AttentionRequired);
        assert_eq!(m.session_id(), Some(9));
        assert_eq!(m.begin_start(), StartDecision::Busy);
        assert_eq!(m.begin_stop(), StopDecision::Begin { session_id: 9 });
        m.finish_stop(true).unwrap();
        assert_eq!(m.begin_start(), StartDecision::Begin { session_id: 10 });
    }

    #[test]
    fn finish_in_wrong_state_is_rejected() {
        let mut m = SessionMachine::new();
        assert_eq!(
            m.finish_start(true),
            Err(InvalidTransition {
                from: SessionState::Idle
            })
        );
        assert!(m.finish_stop(true).is_err());
        assert_eq!(m.state(), SessionState::Idle);
    }
}
