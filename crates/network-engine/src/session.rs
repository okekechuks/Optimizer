//! The network side of an optimisation session (GO-041, ADR-028).
//!
//! A [`NetworkSession`] holds one dynamic WFP engine ([`Engine`]) for as long
//! as a session needs network rules, and gives it up when the session ends.
//! Giving it up always works: closing the engine makes Windows remove
//! everything it added, so no failure of this module can leave a rule behind.
//! What can fail is knowing that. After closing, [`NetworkSession::stop`]
//! reads WFP again and reports whether anything of the product is left, so
//! the service can say so instead of assuming.
//!
//! A crash of the service needs no code at all: Windows closes the dead
//! process's engine handle and removes its objects. A test kills a process
//! that holds a session to check it.

use std::fmt;
use std::thread;
use std::time::{Duration, Instant};

use crate::wfp::{self, Engine, Inventory, WfpError};

/// How long [`NetworkSession::stop`] waits for Windows to finish removing a
/// closed session's objects before it reports what is left.
const RELEASE_WAIT: Duration = Duration::from_secs(3);
const RELEASE_POLL: Duration = Duration::from_millis(100);

/// Why a network session could not be opened or checked, in terms the UI can
/// act on. None of these leaves a rule active.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Problem {
    /// The Base Filtering Engine service is not running. Windows Firewall is
    /// off too, so this product must not claim any rule is active.
    EngineNotRunning,
    /// The caller is not an administrator or SYSTEM.
    AccessDenied,
    /// Another session of this product holds the provider.
    InUse,
    /// Anything else Windows reported.
    Other(String),
}

impl From<&WfpError> for Problem {
    fn from(error: &WfpError) -> Self {
        match error {
            WfpError::AlreadyRegistered => Self::InUse,
            e if e.is_unavailable() => Self::EngineNotRunning,
            e if e.is_access_denied() => Self::AccessDenied,
            e => Self::Other(e.to_string()),
        }
    }
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EngineNotRunning => f.write_str(
                "the Windows Base Filtering Engine service is not running, so network rules cannot be applied",
            ),
            Self::AccessDenied => f.write_str("network rules need administrator rights"),
            Self::InUse => f.write_str("another network session of this product is open"),
            Self::Other(why) => f.write_str(why),
        }
    }
}

/// What [`NetworkSession::stop`] found after closing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Release {
    /// Nothing of the product is left in WFP.
    Released,
    /// Something of the product is still there after the wait. Closing again
    /// is safe.
    Left(Inventory),
    /// The session is closed, but WFP could not be read to check.
    Unverified(Problem),
}

/// The WFP session of an optimisation session, open or not.
#[derive(Default)]
pub struct NetworkSession {
    engine: Option<Engine>,
}

impl NetworkSession {
    /// Opens the session. Does nothing if it is already open.
    ///
    /// On `Err` the session stays closed and nothing was added.
    pub fn start(&mut self) -> Result<(), Problem> {
        if self.engine.is_none() {
            self.engine = Some(Engine::open().map_err(|e| Problem::from(&e))?);
        }
        Ok(())
    }

    pub fn is_open(&self) -> bool {
        self.engine.is_some()
    }

    /// The engine to add rules with, while the session is open.
    pub fn engine(&mut self) -> Option<&mut Engine> {
        self.engine.as_mut()
    }

    /// Removes the product's filters, closes the session, and checks that
    /// nothing is left. Does nothing, and asks Windows nothing, if the
    /// session is not open.
    ///
    /// The session is closed whatever happens, which releases everything it
    /// added. Failing to remove the filters one by one first changes nothing
    /// about that, so it is not reported on its own.
    pub fn stop(&mut self) -> Release {
        let Some(mut engine) = self.engine.take() else {
            return Release::Released;
        };
        let _ = engine.remove_all_filters();
        drop(engine);
        settle(wfp::inventory, RELEASE_WAIT, RELEASE_POLL)
    }
}

/// Reads the inventory until it is empty or `wait` has passed.
fn settle(
    mut read: impl FnMut() -> Result<Inventory, WfpError>,
    wait: Duration,
    poll: Duration,
) -> Release {
    let deadline = Instant::now() + wait;
    loop {
        match read() {
            Ok(inventory) if inventory.is_empty() => return Release::Released,
            Ok(inventory) if Instant::now() >= deadline => return Release::Left(inventory),
            Ok(_) => thread::sleep(poll),
            Err(e) => return Release::Unverified(Problem::from(&e)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::start;
    use crate::wfp::{Action, Condition, FilterSpec, Layer, Registration};
    use std::io::{BufRead, BufReader};
    use std::process::{Child, Command, Stdio};
    use std::sync::mpsc;

    /// Set in the child process of the crash test.
    const CHILD: &str = "NETWORK_ENGINE_CRASH_CHILD";
    /// What the child prints once it holds a session and a filter.
    const READY: &str = "network-engine child holds a session";

    fn spec(name: &str) -> FilterSpec<'_> {
        FilterSpec {
            name,
            layer: Layer::ConnectV4,
            // Permit: a test filter must never block anything.
            action: Action::Permit,
            conditions: &[Condition::RemotePort(9)],
        }
    }

    fn left(provider: bool) -> Inventory {
        Inventory {
            registration: Registration {
                provider,
                sublayer: false,
            },
            filters: Vec::new(),
        }
    }

    fn call(code: u32) -> WfpError {
        WfpError::Call { call: "x", code }
    }

    #[test]
    fn problems_are_named_for_what_the_user_can_do() {
        assert_eq!(Problem::from(&WfpError::AlreadyRegistered), Problem::InUse);
        // The Base Filtering Engine service is stopped.
        assert_eq!(Problem::from(&call(1722)), Problem::EngineNotRunning);
        assert_eq!(Problem::from(&call(5)), Problem::AccessDenied);
        let other = Problem::from(&call(0x8032_0004));
        assert!(matches!(&other, Problem::Other(why) if why.contains("0x80320004")));
        assert!(
            Problem::EngineNotRunning
                .to_string()
                .contains("Base Filtering Engine")
        );
    }

    #[test]
    fn a_closed_session_is_checked_until_nothing_is_left() {
        let step = Duration::from_millis(1);
        let mut reads = 0;
        let released = settle(
            || {
                reads += 1;
                Ok(if reads < 3 { left(true) } else { left(false) })
            },
            Duration::from_secs(5),
            step,
        );
        assert_eq!(released, Release::Released);
        assert_eq!(reads, 3);

        // Something stays: the last reading is reported.
        let stuck = settle(|| Ok(left(true)), Duration::from_millis(20), step);
        assert_eq!(stuck, Release::Left(left(true)));

        // WFP cannot be read: not claimed as released.
        let unread = settle(|| Err(call(1722)), Duration::from_secs(5), step);
        assert_eq!(unread, Release::Unverified(Problem::EngineNotRunning));
    }

    /// The opposite of the elevated tests: runs only without administrator
    /// rights, to check what Windows really answers then.
    #[test]
    fn a_standard_user_is_told_access_is_denied() {
        if crate::testing::elevated() {
            eprintln!("skipped: running as administrator");
            return;
        }
        let mut session = NetworkSession::default();
        assert_eq!(session.start(), Err(Problem::AccessDenied));
        assert!(!session.is_open());
    }

    #[test]
    fn a_session_that_never_opened_is_released_without_asking_windows() {
        let mut session = NetworkSession::default();
        assert!(!session.is_open());
        assert!(session.engine().is_none());
        assert_eq!(session.stop(), Release::Released);
    }

    #[test]
    fn stopping_removes_everything_the_session_added() {
        let Some(_one) = start() else { return };
        let mut session = NetworkSession::default();
        session.start().unwrap();
        assert!(session.is_open());
        // Starting again keeps the same session.
        let engine = session.engine().unwrap();
        engine.add_filter(&spec("Game Optimizer test 1")).unwrap();
        engine.add_filter(&spec("Game Optimizer test 2")).unwrap();
        session.start().unwrap();
        assert_eq!(session.engine().unwrap().owned_filters().unwrap().len(), 2);
        // The product's objects are visible from outside the session.
        let seen = wfp::inventory().unwrap();
        assert_eq!(seen.filters.len(), 2);
        assert!(seen.registration.provider && seen.registration.sublayer);

        assert_eq!(session.stop(), Release::Released);
        assert!(!session.is_open());
        assert!(wfp::inventory().unwrap().is_empty());
        // Stopping again is harmless.
        assert_eq!(session.stop(), Release::Released);
    }

    #[test]
    fn a_session_cannot_open_while_another_holds_the_provider() {
        let Some(_one) = start() else { return };
        let other = Engine::open().unwrap();
        let mut session = NetworkSession::default();
        assert_eq!(session.start(), Err(Problem::InUse));
        assert!(!session.is_open());
        // Nothing of the refused session was left in the other's way.
        assert_eq!(other.owned_filters().unwrap().len(), 0);
        drop(other);
        session.start().unwrap();
        assert_eq!(session.stop(), Release::Released);
    }

    /// Runs only as the child of the crash test: holds a session with a
    /// filter until it is killed.
    #[test]
    fn crash_child_holds_a_session() {
        if std::env::var_os(CHILD).is_none() {
            return;
        }
        let mut session = NetworkSession::default();
        session.start().expect("the child opens a session");
        session
            .engine()
            .unwrap()
            .add_filter(&spec(
                "Game Optimizer test: held by a process that will crash",
            ))
            .expect("the child adds a filter");
        println!("{READY}");
        // The parent kills this process. The limit only stops an orphan
        // from holding the provider if the parent died first.
        thread::sleep(Duration::from_secs(60));
    }

    /// Kills the child when the test ends, however it ends.
    struct KillOnDrop(Child);

    impl Drop for KillOnDrop {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    #[test]
    fn a_crashed_process_leaves_no_rules_behind() {
        let Some(_one) = start() else { return };
        let exe = std::env::current_exe().unwrap();
        let mut child = Command::new(exe)
            .args([
                "--exact",
                "session::tests::crash_child_holds_a_session",
                "--nocapture",
                "--test-threads=1",
            ])
            .env(CHILD, "1")
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("starting the child process");
        let stdout = child.stdout.take().unwrap();
        let child = KillOnDrop(child);

        // Wait for the child to say it holds a session and a filter.
        let (ready_tx, ready) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                // The test harness may have started the line already.
                if line.contains(READY) {
                    let _ = ready_tx.send(());
                    return;
                }
            }
        });
        ready
            .recv_timeout(Duration::from_secs(20))
            .expect("the child should open a session");

        // The child's session is there: its filter is listed, and a session
        // of ours is refused.
        let held = wfp::inventory().unwrap();
        assert_eq!(held.filters.len(), 1, "{held:?}");
        assert!(held.registration.provider && held.registration.sublayer);
        assert_eq!(NetworkSession::default().start(), Err(Problem::InUse));

        // Crash it: no Drop, no clean shutdown.
        let mut child = child;
        child.0.kill().expect("killing the child");
        child.0.wait().unwrap();

        // Windows removes the dead process's objects.
        assert_eq!(
            settle(
                wfp::inventory,
                Duration::from_secs(10),
                Duration::from_millis(100)
            ),
            Release::Released
        );
        // And a new session starts clean.
        let mut session = NetworkSession::default();
        session.start().unwrap();
        assert!(
            session
                .engine()
                .unwrap()
                .owned_filters()
                .unwrap()
                .is_empty()
        );
        assert_eq!(session.stop(), Release::Released);
    }
}
