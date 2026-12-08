//! Named-pipe IPC server, session ownership and game following.
//!
//! The service is the only place session state lives. Each connected UI
//! gets the current status and game list on connect and after every
//! change, and may send the fixed commands in `optimizer_core::protocol`.
//!
//! While a session runs, process tracing follows its game (ADR-017). When
//! the game has been closed for `GAME_EXIT_GRACE`, the session is restored
//! (TESTING_RELEASE §4: "Game exits unexpectedly"). Detection never starts
//! a session (ADR-013).

use std::collections::BTreeSet;
use std::future::Future;
use std::io;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use game_detection::sys::{self, ProcessTrace, TraceEvent};
use game_detection::{FollowedGame, GameFollower, ProcessTracker};
use optimizer_core::frame::{self, FrameError};
use optimizer_core::protocol::{
    Command, GAME_EXIT_GRACE_SECS, GameSummary, Outcome, PIPE_NAME, PROTOCOL_VERSION, RejectReason,
    Request, ServerMessage, ServiceIssue, ServiceStatus, SessionGame,
};
use optimizer_core::session::{SessionMachine, SessionState, StartDecision, StopDecision};
use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};
use tokio::sync::{mpsc, oneshot, watch};

use crate::games::GameStore;
use crate::log::{log_error, log_info, log_warn};
use crate::os_check;
use crate::security::{PIPE_SDDL, SecurityDescriptor};

/// How long a session's game may be gone before the session is restored.
/// Covers games that restart themselves or hand over between executables.
const GAME_EXIT_GRACE: Duration = Duration::from_secs(GAME_EXIT_GRACE_SECS);
/// How often ETW's lost-event counters are checked during a session.
const LOST_CHECK_INTERVAL: Duration = Duration::from_secs(5);
/// How long shutdown waits for a start or stop in progress to finish.
/// Within the 30 s pre-shutdown timeout set by the installer.
const SHUTDOWN_WAIT: Duration = Duration::from_secs(20);

pub struct Config {
    /// The secured data folder (`data_dir::prepare`), if one is usable.
    pub data_dir: Option<PathBuf>,
    /// ETW session name. The installed service and the console mode use
    /// different names, because starting a trace replaces any running
    /// session with the same name.
    pub trace_session: &'static str,
}

/// Run the server until `shutdown` becomes true, then restore any active
/// session. `side_task` is spawned alongside (console mode uses it to turn
/// Ctrl+C into a shutdown).
pub fn run(
    config: Config,
    shutdown: watch::Receiver<bool>,
    side_task: impl Future<Output = ()> + Send + 'static,
) -> io::Result<()> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async move {
        tokio::spawn(side_task);
        serve(config, shutdown).await
    })
}

struct Shared {
    core: Mutex<Core>,
    games: Mutex<GameStore>,
    os_supported: bool,
    /// `None` turns process tracing off (unit tests).
    trace_session: Option<&'static str>,
    status_tx: watch::Sender<ServiceStatus>,
    games_tx: watch::Sender<Vec<GameSummary>>,
}

struct Core {
    machine: SessionMachine,
    game: Option<SessionGame>,
    issues: BTreeSet<ServiceIssue>,
    /// Process tracing for the current session, while it works.
    tracing: Option<Tracing>,
    /// The service is stopping: no new session may start.
    closing: bool,
}

struct Tracing {
    /// Dropping it stops the ETW session.
    trace: ProcessTrace,
    /// Dropping it ends the session's follow task.
    _cancel: oneshot::Sender<()>,
}

/// What the follow task needs, handed over when a session starts.
struct Follow {
    tracker: ProcessTracker,
    events: mpsc::UnboundedReceiver<TraceEvent>,
    cancel: oneshot::Receiver<()>,
}

/// Locks a mutex even if a panic poisoned it: a panic while holding a lock
/// must not wedge the service.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Core {
    /// Whether a follow task for `session_id` may still report. Not once
    /// the session is restoring: stopping the trace closes the event
    /// channel, which must not be reported as a detection failure.
    fn follows(&self, session_id: u64) -> bool {
        self.machine.session_id() == Some(session_id)
            && matches!(
                self.machine.state(),
                SessionState::Active | SessionState::AttentionRequired
            )
    }
}

fn session_game(game: &FollowedGame) -> SessionGame {
    SessionGame {
        id: game.id.clone(),
        display_name: game.display_name.clone(),
        running: game.running,
    }
}

impl Shared {
    fn new(
        os_supported: bool,
        trace_session: Option<&'static str>,
        games: GameStore,
        issues: BTreeSet<ServiceIssue>,
    ) -> Self {
        let core = Core {
            machine: SessionMachine::new(),
            game: None,
            issues,
            tracing: None,
            closing: false,
        };
        let (status_tx, _) = watch::channel(ServiceStatus::idle(os_supported));
        let (games_tx, _) = watch::channel(games.summaries());
        let shared = Self {
            core: Mutex::new(core),
            games: Mutex::new(games),
            os_supported,
            trace_session,
            status_tx,
            games_tx,
        };
        shared.publish(&shared.lock());
        shared
    }

    fn lock(&self) -> MutexGuard<'_, Core> {
        lock(&self.core)
    }

    fn status(&self, core: &Core) -> ServiceStatus {
        ServiceStatus {
            state: core.machine.state(),
            session_id: core.machine.session_id(),
            os_supported: self.os_supported,
            // No optimisation modules exist yet (M3/M4).
            modules: Vec::new(),
            game: core.game.clone(),
            issues: core.issues.iter().copied().collect(),
        }
    }

    fn publish(&self, core: &Core) {
        self.status_tx.send_replace(self.status(core));
    }

    fn handle(self: &Arc<Self>, request: &Request) -> Outcome {
        if request.protocol_version != PROTOCOL_VERSION {
            return Outcome::Rejected(RejectReason::UnsupportedProtocolVersion);
        }
        match &request.command {
            Command::GetStatus => Outcome::Accepted,
            Command::StartSession => self.start(),
            Command::StopSession => self.stop(None, "requested"),
            Command::AddGame {
                display_name,
                executable,
            } => self.add_game(display_name, executable),
            Command::RemoveGame { id } => self.remove_game(id),
        }
    }

    fn start(self: &Arc<Self>) -> Outcome {
        if !self.os_supported {
            return Outcome::Rejected(RejectReason::UnsupportedOs);
        }
        let session_id = {
            let mut core = self.lock();
            if core.closing {
                return Outcome::Rejected(RejectReason::Busy);
            }
            let session_id = match core.machine.begin_start() {
                StartDecision::Begin { session_id } => session_id,
                StartDecision::AlreadyActive => return Outcome::NoChange,
                StartDecision::Busy => return Outcome::Rejected(RejectReason::Busy),
            };
            log_info!("session {session_id}: preparing");
            self.publish(&core);
            session_id
        };

        // Slow work runs without the lock, so status updates and other
        // clients keep moving. While Preparing, the state machine answers
        // Busy to any other start or stop.
        let started = self.start_tracing();
        let mut follower = GameFollower::new(GAME_EXIT_GRACE);
        if let Ok(Some((_, follow))) = &started {
            follower.update(
                lock(&self.games).profiles(),
                &follow.tracker,
                Instant::now(),
            );
        }
        // Modules will be applied here, each recorded in the recovery
        // journal first (GO-030/GO-031). None exist yet.
        let all_applied = true;

        let mut core = self.lock();
        core.game = follower.game().map(session_game);
        let follow = match started {
            Ok(Some((tracing, follow))) => {
                core.tracing = Some(tracing);
                Some(follow)
            }
            Ok(None) => None,
            Err(err) => {
                log_warn!("game detection unavailable for this session: {err}");
                core.issues.insert(ServiceIssue::DetectionUnavailable);
                None
            }
        };
        if core.machine.finish_start(all_applied).is_ok() {
            let game = core
                .game
                .as_ref()
                .map_or("no game yet", |g| g.display_name.as_str());
            log_info!(
                "session {session_id}: {:?}, following {game}",
                core.machine.state()
            );
        }
        self.publish(&core);
        drop(core);

        if let Some(follow) = follow {
            tokio::spawn(follow_game(self.clone(), session_id, follower, follow));
        }
        Outcome::Accepted
    }

    /// Starts ETW and takes the first snapshot. `Ok(None)` when tracing is
    /// turned off (unit tests). On `Err` the session still runs, without
    /// following its game.
    fn start_tracing(&self) -> Result<Option<(Tracing, Follow)>, String> {
        let Some(name) = self.trace_session else {
            return Ok(None);
        };
        let (tx, events) = mpsc::unbounded_channel();
        let trace = ProcessTrace::start(name, move |event| {
            let _ = tx.send(event);
        })
        .map_err(|e| e.to_string())?;
        let snapshot = sys::snapshot().map_err(|e| e.to_string())?;
        let mut tracker = ProcessTracker::new();
        tracker.reconcile(snapshot);
        let (cancel_tx, cancel) = oneshot::channel();
        let tracing = Tracing {
            trace,
            _cancel: cancel_tx,
        };
        let follow = Follow {
            tracker,
            events,
            cancel,
        };
        Ok(Some((tracing, follow)))
    }

    /// Restores the session. With `expected`, only if that session is
    /// still the current one (a follow task acting on an older session
    /// must not stop a newer one).
    fn stop(&self, expected: Option<u64>, why: &str) -> Outcome {
        let (session_id, tracing) = {
            let mut core = self.lock();
            if expected.is_some() && core.machine.session_id() != expected {
                return Outcome::NoChange;
            }
            match core.machine.begin_stop() {
                StopDecision::Begin { session_id } => {
                    log_info!("session {session_id}: restoring ({why})");
                    self.publish(&core);
                    (session_id, core.tracing.take())
                }
                StopDecision::NothingToStop => return Outcome::NoChange,
                StopDecision::Busy => return Outcome::Rejected(RejectReason::Busy),
            }
        };

        // Slow work runs without the lock. While Restoring, the state
        // machine answers Busy to any other start or stop, so the trace is
        // fully stopped before a new session can start one with the same
        // name. Dropping it also ends the follow task.
        drop(tracing);
        // Modules will be restored here from the journal. None exist yet.
        let all_restored = true;

        let mut core = self.lock();
        core.game = None;
        core.issues.remove(&ServiceIssue::DetectionUnavailable);
        if core.machine.finish_stop(all_restored).is_ok() {
            log_info!("session {session_id}: {:?}", core.machine.state());
        }
        self.publish(&core);
        Outcome::Accepted
    }

    /// Refuses new sessions from now on (service stopping).
    fn close(&self) {
        self.lock().closing = true;
    }

    fn set_game(&self, session_id: u64, game: Option<SessionGame>) {
        let mut core = self.lock();
        if core.follows(session_id) {
            core.game = game;
            self.publish(&core);
        }
    }

    fn tracing_failed(&self, session_id: u64, why: &str) {
        let tracing = {
            let mut core = self.lock();
            if !core.follows(session_id) {
                return;
            }
            log_warn!("session {session_id}: game detection stopped: {why}");
            core.issues.insert(ServiceIssue::DetectionUnavailable);
            self.publish(&core);
            core.tracing.take()
        };
        // Stopped outside the lock.
        drop(tracing);
    }

    fn lost_count(&self) -> Option<u64> {
        self.lock().tracing.as_ref()?.trace.lost_count()
    }

    fn add_game(&self, display_name: &str, executable: &str) -> Outcome {
        let mut games = lock(&self.games);
        match games.add(display_name, executable) {
            Ok(id) => {
                // Logged only after validation, so the text is safe to log.
                log_info!("game added: {id} ({})", executable.trim());
                self.games_tx.send_replace(games.summaries());
                Outcome::Accepted
            }
            Err(reason) => Outcome::Rejected(reason),
        }
    }

    fn remove_game(&self, id: &str) -> Outcome {
        let mut games = lock(&self.games);
        match games.remove(id) {
            Ok(true) => {
                log_info!("game removed: {id}");
                self.games_tx.send_replace(games.summaries());
                Outcome::Accepted
            }
            Ok(false) => Outcome::NoChange,
            Err(reason) => Outcome::Rejected(reason),
        }
    }
}

/// Keeps the session's process view current and restores the session once
/// its game has been gone for the grace period.
async fn follow_game(
    shared: Arc<Shared>,
    session_id: u64,
    mut follower: GameFollower,
    follow: Follow,
) {
    let Follow {
        mut tracker,
        mut events,
        mut cancel,
    } = follow;
    let mut lost = shared.lost_count().unwrap_or(0);
    let mut lost_check = tokio::time::interval(LOST_CHECK_INTERVAL);
    lost_check.tick().await; // the first tick is immediate

    loop {
        let deadline = follower.restore_deadline();
        tokio::select! {
            // Cancellation first: when the session stops, the event channel
            // closes at the same moment.
            biased;
            _ = &mut cancel => return,
            _ = sleep_until(deadline) => {}
            _ = lost_check.tick() => {
                if let Some(now) = shared.lost_count() && now > lost {
                    lost = now;
                    resync(&mut tracker, session_id, "ETW counters report lost events");
                }
            }
            event = events.recv() => match event {
                Some(TraceEvent::Started(info)) => {
                    tracker.apply_start(info);
                }
                Some(TraceEvent::Stopped { key, image }) => {
                    tracker.apply_stop(key, &image);
                }
                Some(TraceEvent::Lost) => resync(&mut tracker, session_id, "ETW reported lost events"),
                Some(TraceEvent::Ended(code)) => {
                    let why = if code == 0 {
                        "the trace was stopped by another program".to_owned()
                    } else {
                        io::Error::from_raw_os_error(code as i32).to_string()
                    };
                    shared.tracing_failed(session_id, &why);
                    return;
                }
                None => {
                    shared.tracing_failed(session_id, "no more events");
                    return;
                }
            }
        }

        let update = follower.update(lock(&shared.games).profiles(), &tracker, Instant::now());
        if update.changed {
            shared.set_game(session_id, follower.game().map(session_game));
        }
        if update.restore_due {
            let name = follower.game().map_or("", |g| g.display_name.as_str());
            let why = format!("{name} closed for {} s", GAME_EXIT_GRACE.as_secs());
            // Restoring blocks (ETW stop, later the modules), so it runs
            // off the runtime thread.
            let _ = tokio::task::spawn_blocking(move || shared.stop(Some(session_id), &why)).await;
            return;
        }
    }
}

async fn sleep_until(deadline: Option<Instant>) {
    match deadline {
        Some(at) => tokio::time::sleep_until(at.into()).await,
        None => std::future::pending().await,
    }
}

fn resync(tracker: &mut ProcessTracker, session_id: u64, why: &str) {
    match sys::snapshot() {
        Ok(snapshot) => {
            let changes = tracker.reconcile(snapshot).len();
            log_warn!("session {session_id}: {why}; rebuilt process list ({changes} changes)");
        }
        Err(err) => log_warn!("session {session_id}: {why}; snapshot failed: {err}"),
    }
}

fn create_instance(security: &mut SecurityDescriptor, first: bool) -> io::Result<NamedPipeServer> {
    let mut options = ServerOptions::new();
    // `first_pipe_instance` makes startup fail if another process already
    // owns this pipe name, rather than silently sharing it.
    options
        .first_pipe_instance(first)
        .reject_remote_clients(true);
    unsafe { options.create_with_security_attributes_raw(PIPE_NAME, security.as_raw()) }
}

async fn serve(config: Config, mut shutdown: watch::Receiver<bool>) -> io::Result<()> {
    let build = os_check::current_build();
    let os_supported = os_check::is_supported(build);
    log_info!("service starting: Windows build {build:?}, supported: {os_supported}");

    if ProcessTrace::stop_leftover(config.trace_session) {
        log_info!("stopped a process trace left running by a previous instance");
    }
    let mut issues = BTreeSet::new();
    if config.data_dir.is_none() {
        issues.insert(ServiceIssue::DataFolderUnavailable);
    }
    let (games, games_issue) = GameStore::open(config.data_dir.as_deref());
    issues.extend(games_issue);
    log_info!("{} games in the game list", games.summaries().len());
    let shared = Arc::new(Shared::new(
        os_supported,
        Some(config.trace_session),
        games,
        issues,
    ));

    let mut security = SecurityDescriptor::from_sddl(PIPE_SDDL).map_err(io::Error::other)?;
    let mut server = create_instance(&mut security, true).inspect_err(|err| {
        log_error!("cannot create pipe {PIPE_NAME}: {err}");
    })?;

    while !*shutdown.borrow() {
        tokio::select! {
            connected = server.connect() => {
                let next = create_instance(&mut security, false)?;
                let pipe = std::mem::replace(&mut server, next);
                match connected {
                    Ok(()) => {
                        tokio::spawn(handle_client(pipe, shared.clone(), shutdown.clone()));
                    }
                    Err(err) => log_warn!("client connection failed: {err}"),
                }
            }
            _ = shutdown.changed() => break,
        }
    }

    log_info!("service stopping");
    shared.close();
    // A start or stop may still be running on a blocking thread; wait for
    // it so the session it leaves behind is restored too.
    let deadline = Instant::now() + SHUTDOWN_WAIT;
    loop {
        match shared.stop(None, "service stopping") {
            Outcome::Accepted => {
                log_info!("active session restored before stopping");
                break;
            }
            Outcome::Rejected(RejectReason::Busy) if Instant::now() < deadline => {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            Outcome::Rejected(RejectReason::Busy) => {
                log_error!("a session change did not finish before shutdown");
                break;
            }
            _ => break,
        }
    }
    Ok(())
}

async fn handle_client(
    pipe: NamedPipeServer,
    shared: Arc<Shared>,
    mut shutdown: watch::Receiver<bool>,
) {
    let (mut reader, mut writer) = tokio::io::split(pipe);

    // Reading runs in its own task because frame reads are not
    // cancellation-safe inside `select!`.
    let (request_tx, mut request_rx) = mpsc::channel::<Request>(8);
    let reader_task = tokio::spawn(async move {
        loop {
            match frame::read::<_, Request>(&mut reader).await {
                Ok(request) => {
                    if request_tx.send(request).await.is_err() {
                        break;
                    }
                }
                Err(FrameError::Closed) => break,
                Err(err) => {
                    // Malformed or oversized input: drop the connection.
                    log_warn!("closing client connection: {err}");
                    break;
                }
            }
        }
    });

    let mut status_rx = shared.status_tx.subscribe();
    let mut games_rx = shared.games_tx.subscribe();
    let initial = [
        ServerMessage::status(status_rx.borrow_and_update().clone()),
        ServerMessage::games(games_rx.borrow_and_update().clone()),
    ];
    let mut connected = true;
    for message in &initial {
        connected = connected && frame::write(&mut writer, message).await.is_ok();
    }
    while connected {
        let message = tokio::select! {
            request = request_rx.recv() => {
                let Some(request) = request else { break };
                // Requests can block (ETW, file writes, later the modules),
                // so they run off the runtime thread that serves every client.
                let handled = {
                    let (shared, request) = (shared.clone(), request.clone());
                    tokio::task::spawn_blocking(move || shared.handle(&request)).await
                };
                let outcome = match handled {
                    Ok(outcome) => outcome,
                    Err(err) => {
                        log_error!("request handler failed: {err}");
                        break;
                    }
                };
                let response = ServerMessage::response(request.request_id, outcome);
                if frame::write(&mut writer, &response).await.is_err() {
                    break;
                }
                if request.command != Command::GetStatus {
                    continue;
                }
                ServerMessage::status(status_rx.borrow_and_update().clone())
            }
            changed = status_rx.changed() => {
                if changed.is_err() {
                    break;
                }
                ServerMessage::status(status_rx.borrow_and_update().clone())
            }
            changed = games_rx.changed() => {
                if changed.is_err() {
                    break;
                }
                ServerMessage::games(games_rx.borrow_and_update().clone())
            }
            _ = shutdown.changed() => break,
        };
        connected = frame::write(&mut writer, &message).await.is_ok();
    }
    reader_task.abort();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shared(os_supported: bool) -> Arc<Shared> {
        let (games, _) = GameStore::open(None);
        Arc::new(Shared::new(os_supported, None, games, BTreeSet::new()))
    }

    fn request(command: Command) -> Request {
        Request::new(1, command)
    }

    #[test]
    fn start_stop_and_duplicates() {
        let s = shared(true);
        let mut rx = s.status_tx.subscribe();
        assert_eq!(s.handle(&request(Command::StartSession)), Outcome::Accepted);
        assert_eq!(rx.borrow_and_update().state, SessionState::Active);
        assert_eq!(s.handle(&request(Command::StartSession)), Outcome::NoChange);
        assert_eq!(s.handle(&request(Command::StopSession)), Outcome::Accepted);
        assert_eq!(rx.borrow_and_update().state, SessionState::Idle);
        assert_eq!(s.handle(&request(Command::StopSession)), Outcome::NoChange);
    }

    #[test]
    fn a_follow_task_cannot_stop_a_newer_session() {
        let s = shared(true);
        s.handle(&request(Command::StartSession));
        let first = s.lock().machine.session_id().unwrap();
        s.handle(&request(Command::StopSession));
        s.handle(&request(Command::StartSession));
        assert_eq!(s.stop(Some(first), "stale"), Outcome::NoChange);
        assert_eq!(s.lock().machine.state(), SessionState::Active);
    }

    #[test]
    fn a_session_being_restored_ignores_its_follow_task() {
        let s = shared(true);
        s.handle(&request(Command::StartSession));
        let id = s.lock().machine.session_id().unwrap();
        // As during stop(), between taking the trace and finishing.
        let _ = s.lock().machine.begin_stop();
        s.tracing_failed(id, "event channel closed");
        s.set_game(
            id,
            Some(SessionGame {
                id: "racer".into(),
                display_name: "Racer".into(),
                running: true,
            }),
        );
        let core = s.lock();
        assert!(core.issues.is_empty());
        assert!(core.game.is_none());
    }

    #[test]
    fn no_session_starts_once_the_service_is_closing() {
        let s = shared(true);
        s.close();
        assert_eq!(
            s.handle(&request(Command::StartSession)),
            Outcome::Rejected(RejectReason::Busy)
        );
        assert_eq!(s.lock().machine.state(), SessionState::Idle);
    }

    #[tokio::test]
    async fn requests_run_off_the_runtime_thread_and_can_spawn_tasks() {
        // Mirrors handle_client: start runs in spawn_blocking and must still
        // be able to reach the runtime (follow tasks are spawned from there).
        let s = shared(true);
        let outcome = {
            let s = s.clone();
            tokio::task::spawn_blocking(move || {
                tokio::spawn(async {});
                s.handle(&request(Command::StartSession))
            })
            .await
            .unwrap()
        };
        assert_eq!(outcome, Outcome::Accepted);
        assert_eq!(s.lock().machine.state(), SessionState::Active);
    }

    #[test]
    fn game_state_is_cleared_when_the_session_ends() {
        let s = shared(true);
        s.handle(&request(Command::StartSession));
        let id = s.lock().machine.session_id().unwrap();
        let game = SessionGame {
            id: "racer".into(),
            display_name: "Racer".into(),
            running: true,
        };
        s.set_game(id, Some(game.clone()));
        assert_eq!(s.status_tx.borrow().game, Some(game));
        s.tracing_failed(id, "test");
        assert_eq!(
            s.status_tx.borrow().issues,
            vec![ServiceIssue::DetectionUnavailable]
        );
        s.handle(&request(Command::StopSession));
        let status = s.status_tx.borrow().clone();
        assert_eq!((status.game, status.issues), (None, vec![]));
        // Updates for a finished session are ignored.
        s.set_game(id, None);
    }

    #[test]
    fn games_need_a_data_folder() {
        let s = shared(true);
        let add = Command::AddGame {
            display_name: "Racer".into(),
            executable: "racer.exe".into(),
        };
        assert_eq!(
            s.handle(&request(add)),
            Outcome::Rejected(RejectReason::GamesUnavailable)
        );
    }

    #[test]
    fn adding_and_removing_games_publishes_the_list() {
        let dir = std::env::temp_dir().join(format!("go-server-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (games, _) = GameStore::open(Some(&dir));
        let s = Arc::new(Shared::new(true, None, games, BTreeSet::new()));
        let mut rx = s.games_tx.subscribe();

        let add = |name: &str, exe: &str| Command::AddGame {
            display_name: name.into(),
            executable: exe.into(),
        };
        assert_eq!(
            s.handle(&request(add("Racer", "racer.exe"))),
            Outcome::Accepted
        );
        assert_eq!(rx.borrow_and_update()[0].id, "racer");
        let Outcome::Rejected(RejectReason::Invalid(text)) =
            s.handle(&request(add("Shell", "explorer.exe")))
        else {
            panic!("explorer.exe must be refused");
        };
        assert!(text.contains("shared Windows host"), "{text}");

        let remove = Command::RemoveGame { id: "racer".into() };
        assert_eq!(s.handle(&request(remove.clone())), Outcome::Accepted);
        assert!(rx.borrow_and_update().is_empty());
        assert_eq!(s.handle(&request(remove)), Outcome::NoChange);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn unsupported_os_refuses_start() {
        let s = shared(false);
        assert_eq!(
            s.handle(&request(Command::StartSession)),
            Outcome::Rejected(RejectReason::UnsupportedOs)
        );
        assert_eq!(s.lock().machine.state(), SessionState::Idle);
    }

    #[test]
    fn wrong_protocol_version_is_rejected() {
        let s = shared(true);
        let mut req = request(Command::StartSession);
        req.protocol_version = 99;
        assert_eq!(
            s.handle(&req),
            Outcome::Rejected(RejectReason::UnsupportedProtocolVersion)
        );
        assert_eq!(s.lock().machine.state(), SessionState::Idle);
    }
}
