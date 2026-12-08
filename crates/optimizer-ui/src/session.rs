//! Session control for the UI.
//!
//! PREVIEW ONLY: there is no Windows Service yet (GO-015/GO-016), so this
//! backend walks the session state machine locally and changes nothing on
//! the system. It will be replaced by an IPC client that only reflects
//! service-reported state (docs/ARCHITECTURE.md §3.8).

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use slint::{Timer, TimerMode, Weak};

use crate::{MainWindow, SessionState};

const IDLE_DETAIL: &str = "Your system is ready for optimisation.";
const PREVIEW_ACTIVE_DETAIL: &str = "Preview build: the optimisation service is not installed yet, so no system changes are applied.";
const RESTORING_DETAIL: &str = "Returning settings to their previous values.";
const PREPARING_DETAIL: &str = "Checking which optimisations can be applied.";

/// Simulated time for the service to respond, so busy states are visible.
const STEP_DELAY: Duration = Duration::from_millis(400);

type Continuation = Box<dyn FnOnce()>;

pub struct PreviewSession {
    ui: Weak<MainWindow>,
    timer: Timer,
    /// Runs once the session is back in Idle (used by tray Exit).
    after_restore: Rc<RefCell<Option<Continuation>>>,
}

impl PreviewSession {
    pub fn new(ui: Weak<MainWindow>) -> Self {
        Self {
            ui,
            timer: Timer::default(),
            after_restore: Rc::new(RefCell::new(None)),
        }
    }

    fn state(&self) -> Option<SessionState> {
        self.ui.upgrade().map(|ui| ui.get_session_state())
    }

    fn set(&self, state: SessionState, detail: &str) {
        if let Some(ui) = self.ui.upgrade() {
            ui.set_session_state(state);
            ui.set_status_detail(detail.into());
        }
    }

    /// Idle -> Preparing -> Active. Ignored in any other state, so a
    /// repeated Start cannot apply anything twice.
    pub fn start(&self) {
        if self.state() != Some(SessionState::Idle) {
            return;
        }
        self.set(SessionState::Preparing, PREPARING_DETAIL);
        let ui = self.ui.clone();
        self.timer
            .start(TimerMode::SingleShot, STEP_DELAY, move || {
                if let Some(ui) = ui.upgrade()
                    && ui.get_session_state() == SessionState::Preparing
                {
                    ui.set_session_state(SessionState::Active);
                    ui.set_status_detail(PREVIEW_ACTIVE_DETAIL.into());
                }
            });
    }

    /// Any non-idle state -> Restoring -> Idle, then run `then` (if given).
    /// Repeating Stop while Restoring is harmless.
    pub fn stop(&self, then: Option<Continuation>) {
        if let Some(then) = then {
            *self.after_restore.borrow_mut() = Some(then);
        }
        match self.state() {
            None | Some(SessionState::Idle) => {
                run_pending(&self.after_restore);
                return;
            }
            // The in-flight restore will run the continuation.
            Some(SessionState::Restoring) => return,
            // Abandon the start; restore whatever it may have begun.
            Some(SessionState::Preparing) => self.timer.stop(),
            Some(SessionState::Active) | Some(SessionState::Attention) => {}
        }

        self.set(SessionState::Restoring, RESTORING_DETAIL);
        let ui = self.ui.clone();
        let after = self.after_restore.clone();
        self.timer
            .start(TimerMode::SingleShot, STEP_DELAY, move || {
                if let Some(ui) = ui.upgrade() {
                    ui.set_session_state(SessionState::Idle);
                    ui.set_status_detail(IDLE_DETAIL.into());
                }
                run_pending(&after);
            });
    }

    /// Tray Exit: restore any active session first, then end the UI host.
    pub fn exit(&self) {
        self.stop(Some(Box::new(|| {
            let _ = slint::quit_event_loop();
        })));
    }
}

fn run_pending(slot: &RefCell<Option<Continuation>>) {
    // Take first so the borrow is released before the continuation runs.
    let pending = slot.borrow_mut().take();
    if let Some(f) = pending {
        f();
    }
}
