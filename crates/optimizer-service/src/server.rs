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

use std::collections::{BTreeSet, HashMap, HashSet};
use std::future::Future;
use std::io;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use game_detection::sys::{self, ProcessTrace, TraceEvent};
use game_detection::{
    FollowedGame, ForegroundReport, GameFollower, GameProfile, ProcessKey, ProcessTracker,
    ProfileSet,
};
use network_engine::session::{Problem, Release};
use optimizer_core::frame::{self, FrameError};
use optimizer_core::protocol::{
    AudioUse, Command, GAME_EXIT_GRACE_SECS, GameSummary, MAX_AUDIO_SESSIONS, ModuleId,
    ModuleReport, NetworkStatus, Outcome, PIPE_NAME, PROTOCOL_VERSION, RejectReason, Request,
    RestoreReport, ServerMessage, ServiceIssue, ServiceStatus, SessionGame,
};
use optimizer_core::session::{SessionMachine, SessionState, StartDecision, StopDecision};
use process_engine::network::{KeepOnline, Scope, check_file_name};
use process_engine::{AudioSessions, AudioState, Context, Foreground};
use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};
use tokio::sync::{mpsc, oneshot, watch};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Pipes::{GetNamedPipeClientProcessId, GetNamedPipeClientSessionId};

use crate::background;
use crate::data_dir;
use crate::ecoqos::ProcessEcoQos;
use crate::games::GameStore;
use crate::gpu_pref::{self, GpuPreference};
use crate::journal::{self, Journal, JournalStats, RestoreSummary, Restorer};
use crate::log::{log_error, log_info, log_warn};
use crate::memory;
use crate::nagle::{self, NagleOff};
use crate::network::{self, Blocker, OpenRules, SessionRules};
use crate::operation::ApplyOutcome;
use crate::operation::OperationRestorer;
use crate::os_check;
use crate::plan_setting::{self, PlanValue, Setting};
use crate::power::{self, PowerScheme};
use crate::priority::{self, ProcessPriority};
use crate::security::{PIPE_SDDL, SecurityDescriptor};
use crate::updates::{self, WindowsUpdatePause};
use crate::wifi_scan::{self, WifiScan};

/// How long a session's game may be gone before the session is restored.
/// Covers games that restart themselves or hand over between executables.
const GAME_EXIT_GRACE: Duration = Duration::from_secs(GAME_EXIT_GRACE_SECS);
/// How often ETW's lost-event counters are checked during a session.
const LOST_CHECK_INTERVAL: Duration = Duration::from_secs(5);
/// How often the process list is read when ETW is refused or stops. Each
/// read lists every process and opens it for its name and start time, as
/// Task Manager does, so a start or an exit is seen within this time.
const POLL_INTERVAL: Duration = Duration::from_secs(2);
/// How long a background pass that could not run waits before trying again.
const BACKGROUND_RETRY: Duration = Duration::from_secs(30);
/// How old the UI's audio report may be for a background pass to use it.
/// The UI sends one every 2 s (`optimizer-ui` `AUDIO_REPORT_INTERVAL`), so
/// this allows two to go missing.
const AUDIO_REPORT_MAX_AGE: Duration = Duration::from_secs(6);
/// How often a session that blocks the network brings its rules in line
/// with the processes running (GO-044). A program started in between may
/// reach the internet for up to this long.
const NETWORK_INTERVAL: Duration = Duration::from_secs(2);
/// How often a session that blocks the network checks that Windows still
/// lists its rules. They end without a word if the Base Filtering Engine
/// restarts.
const NETWORK_CHECK_INTERVAL: Duration = Duration::from_secs(30);
/// How often the follow task sets the Wi-Fi settings again after a reconnect
/// (ADR-050).
const WIFI_CHECK_INTERVAL: Duration = Duration::from_secs(30);
/// How many times Stop reads the process list for heirs, so that one started
/// by a heir while that heir was being put back is found too.
const HEIR_ROUNDS: usize = 3;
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
    /// Lock order: `core`, then `games`. `journal` is held during a restore,
    /// so restorers and modules must not take `core` or `games`, and nothing
    /// may take `journal` while holding either.
    journal: Mutex<Journal>,
    /// The session the background policy may apply changes for, if any.
    /// A pass holds it, then `journal`, for as long as it applies. Stop sets
    /// it to `None` before restoring, which waits for a running pass, so no
    /// change can be made after the restore has run. Never taken while
    /// holding `core` or `games`.
    applying: Mutex<Option<u64>>,
    /// The processes the current session lowered, to recognise their heirs
    /// (ADR-033); here so that Stop can find the heirs no pass has reached.
    /// A pass adds to it while it holds `applying`, so Stop sees every one
    /// once it has closed the gate. Taken after `applying` and `journal`,
    /// when held with them.
    lowered: Mutex<background::Lowered>,
    /// The network block of the current session, if it blocks the network
    /// (GO-044). Never taken while holding `core`, `games` or `journal`, and
    /// takes none of them itself.
    network: Mutex<Option<NetworkBlock>>,
    /// The Wi-Fi interfaces whose scan and streaming settings this session
    /// holds (ADR-050). Cleared before a restore, so that no check writes
    /// after it. Taken on its own.
    wifi_held: Mutex<Vec<wifi_scan::Adapter>>,
    /// Opens the WFP rules of a session; a fake in tests.
    open_network: OpenRules,
    /// How often the follow task checks that the network rules are still
    /// listed: [`NETWORK_CHECK_INTERVAL`], shorter in tests.
    network_check_interval: Duration,
    /// Whether the journal could be opened. Fixed at startup, so Start can
    /// check it without waiting for a restore that holds the lock. An
    /// unusable journal is only looked at again when the service restarts.
    journal_usable: bool,
    /// One per module operation, so recovery can undo what a module recorded
    /// even when that module is not active (ADR-019).
    restorers: Vec<Box<dyn Restorer>>,
    os_supported: bool,
    /// `None` turns process tracing off (unit tests).
    trace_session: Option<&'static str>,
    status_tx: watch::Sender<ServiceStatus>,
    games_tx: watch::Sender<Vec<GameSummary>>,
}

struct Core {
    machine: SessionMachine,
    game: Option<SessionGame>,
    /// Several listed games run; waiting for one in the foreground.
    choosing_game: bool,
    issues: BTreeSet<ServiceIssue>,
    /// Process tracing for the current session, while it works.
    tracing: Option<Tracing>,
    /// The service is stopping: no new session may start.
    closing: bool,
    /// What the background policy did in this session; `None` when the
    /// user did not turn it on.
    background: Option<background::Results>,
    /// What the power-plan switch did; `None` when not turned on.
    power: Option<ModuleReport>,
    /// What the Windows Update pause did; `None` when not turned on.
    updates: Option<ModuleReport>,
    /// What the hardware switches did, each `None` when not turned on
    /// (ADR-026, ADR-040, ADR-042).
    nagle: Option<ModuleReport>,
    wifi: Option<ModuleReport>,
    disks: Option<ModuleReport>,
    /// The graphics preference: changed, skipped and failed so far, as the
    /// followed game's programs are seen.
    gpu: Option<(u32, u32, u32)>,
    /// What the network block did, and what it blocks now; `None` when not
    /// turned on. The status is `None` when the block could not start.
    network: Option<(ModuleReport, Option<NetworkStatus>)>,
    /// What the last restore did, kept until the next session starts
    /// (GO-065). `None` when there was nothing to restore.
    restore: Option<RestoreReport>,
}

/// A session's network block.
struct NetworkBlock {
    session_id: u64,
    blocker: Blocker<SessionRules>,
}

struct Tracing {
    /// Dropping it stops the ETW session. `None` while the session follows
    /// processes by reading the list every `POLL_INTERVAL` instead, because
    /// Windows refused the trace or it stopped.
    trace: Option<ProcessTrace>,
    /// Dropping it ends the session's follow task.
    _cancel: oneshot::Sender<()>,
    /// The latest foreground report and the client that sent it (ADR-018).
    /// A watch channel, so a burst of reports wakes the follow task once.
    foreground: watch::Sender<Option<(u64, ForegroundReport)>>,
    /// The latest audio report (ADR-021). Receivers are woken only when its
    /// content changes; a repeat only refreshes its time.
    audio: watch::Sender<Option<AudioReport>>,
}

/// The audio sessions a UI reported, read in its desktop session.
#[derive(Clone, Debug)]
struct AudioReport {
    client: u64,
    /// The sender's Windows session, read from the pipe by the kernel.
    windows_session: u32,
    at: Instant,
    sessions: AudioSessions,
}

impl AudioReport {
    /// The sessions, if this report is recent and from the user's desktop
    /// session. Anything else means audio use is unknown, and the background
    /// policy waits: a program playing sound must never be throttled
    /// because the service could not see it.
    fn usable(&self, user_session: u32, now: Instant) -> Option<&AudioSessions> {
        (self.windows_session == user_session
            && now.saturating_duration_since(self.at) <= AUDIO_REPORT_MAX_AGE)
            .then_some(&self.sessions)
    }
}

/// One background pass, handed to a blocking thread.
struct BackgroundPass {
    session_id: u64,
    candidates: Vec<background::Candidate>,
    tracker: ProcessTracker,
    profiles: ProfileSet,
    foreground: Foreground,
    /// Seen as changed when the UI reports a new foreground during the pass.
    foreground_changes: watch::Receiver<Option<(u64, ForegroundReport)>>,
    audio: AudioSessions,
    /// Seen as changed when the UI reports different audio sessions.
    audio_changes: watch::Receiver<Option<AudioReport>>,
    user_session: u32,
    /// How many more processes may be throttled (`background::MAX_THROTTLED`).
    room: usize,
    /// How long the pass rests after a program that wrote to the journal.
    pacing: background::Pacing,
    policy: background::Policy,
}

impl BackgroundPass {
    /// The foreground or the audio sessions changed, or the session ended
    /// (which drops the senders): what the pass is looking at is out of date.
    fn interrupted(&self) -> bool {
        self.foreground_changes.has_changed().unwrap_or(true)
            || self.audio_changes.has_changed().unwrap_or(true)
    }

    /// Rests for up to `total`, in short steps, and stops early once the
    /// pass is [`interrupted`](Self::interrupted). Holds no lock, so nothing
    /// waits for it. Returns how long it rested.
    fn pause(&self, total: Duration) -> Duration {
        if total.is_zero() {
            return Duration::ZERO;
        }
        let started = Instant::now();
        let step = self.pacing.slice();
        loop {
            let left = total.saturating_sub(started.elapsed());
            if left.is_zero() || self.interrupted() {
                break;
            }
            std::thread::sleep(left.min(step));
        }
        started.elapsed()
    }
}

/// What one background pass did.
#[derive(Default)]
struct PassResult {
    /// The candidates it looked at.
    done: Vec<ProcessKey>,
    /// The processes it changed.
    throttled: Vec<(ProcessKey, background::Throttled)>,
    /// How long it rested between programs (ADR-034).
    rested: Duration,
}

/// What the follow task needs, handed over when a session starts.
struct Follow {
    tracker: ProcessTracker,
    events: mpsc::UnboundedReceiver<TraceEvent>,
    cancel: oneshot::Receiver<()>,
    foreground: watch::Receiver<Option<(u64, ForegroundReport)>>,
    audio: watch::Receiver<Option<AudioReport>>,
    /// No ETW session: follow processes by reading the list.
    polling: bool,
}

/// The hardware switches of a Start (ADR-026, ADR-040, ADR-042).
#[derive(Clone, Debug, Default)]
struct Hardware {
    nagle: bool,
    wifi: bool,
    disks: bool,
    /// `Some` when the graphics preference is on: the SID of the user who
    /// pressed Start, or `None` if it could not be read.
    gpu: Option<Option<String>>,
}

/// A connected pipe client.
#[derive(Clone, Copy, Debug)]
struct Client {
    /// Unique for the life of the service.
    id: u64,
    /// The client's Windows session, read from the pipe by the kernel.
    /// `None` if it could not be read.
    session_id: Option<u32>,
    /// The client's process ID, read from the pipe by the kernel. `None` if
    /// it could not be read.
    pid: Option<u32>,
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
        foreground: game.foreground,
    }
}

impl Shared {
    fn new(
        os_supported: bool,
        trace_session: Option<&'static str>,
        games: GameStore,
        mut journal: Journal,
        restorers: Vec<Box<dyn Restorer>>,
        mut issues: BTreeSet<ServiceIssue>,
    ) -> Self {
        // Recovery comes before anything else: changes left by a crashed or
        // interrupted session are undone before a new session can start.
        let journal_usable = journal.problem().is_none();
        if !journal_usable {
            issues.insert(ServiceIssue::JournalUnavailable);
        }
        let before = journal.stats();
        let recovery_started = Instant::now();
        // Noted before the restore closes the records: what the last service
        // had lowered may have handed that on (ADR-033). Kept, so that Restore
        // finds it too if a program cannot be put back now.
        let mut lowered = background::Lowered::from_journal(&journal);
        let summary = {
            let refs: Vec<&dyn Restorer> = restorers.iter().map(|r| r.as_ref()).collect();
            let session = journal.last_session_id();
            let recorded = journal.restore_incomplete(&refs);
            recorded.plus(sweep_heirs(&mut journal, session, &mut lowered, &refs))
        };
        wifi_scan::release();
        let (spent, took) = (journal.stats().since(before), recovery_started.elapsed());
        if only_unrestorable_left(&summary) {
            issues.insert(ServiceIssue::UnrestorableChanges);
        }
        let unrestored = (summary.remaining > 0)
            .then(|| journal.incomplete_session())
            .flatten();
        match unrestored {
            Some(session) => log_error!(
                "recovery left {} change(s) of session {session} unrestored; \
                 Restore will try again",
                summary.remaining
            ),
            None if summary.restored > 0 => {
                log_info!(
                    "recovery restored {} change(s) from earlier runs; journal: {spent}; \
                     took {} ms",
                    summary.restored,
                    took.as_millis()
                );
            }
            None => {}
        }
        let core = Core {
            machine: SessionMachine::after_restart(journal.last_session_id(), unrestored),
            game: None,
            choosing_game: false,
            issues,
            tracing: None,
            closing: false,
            background: None,
            power: None,
            updates: None,
            nagle: None,
            wifi: None,
            disks: None,
            gpu: None,
            network: None,
            restore: restore_report(&summary),
        };
        let (status_tx, _) = watch::channel(ServiceStatus::idle(os_supported));
        let (games_tx, _) = watch::channel(games.summaries());
        let shared = Self {
            core: Mutex::new(core),
            games: Mutex::new(games),
            journal: Mutex::new(journal),
            applying: Mutex::new(None),
            lowered: Mutex::new(lowered),
            network: Mutex::new(None),
            wifi_held: Mutex::new(Vec::new()),
            open_network: network::open_wfp(),
            network_check_interval: NETWORK_CHECK_INTERVAL,
            journal_usable,
            restorers,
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
            modules: core
                .background
                .as_ref()
                .map(background::Results::reports)
                .unwrap_or_default()
                .into_iter()
                .chain(core.power.clone())
                .chain(core.updates.clone())
                .chain(core.nagle.clone())
                .chain(core.wifi.clone())
                .chain(core.disks.clone())
                .chain(
                    core.gpu.map(|(c, s, f)| {
                        ModuleReport::from_counts(ModuleId::GpuPreference, c, s, f)
                    }),
                )
                .chain(core.network.as_ref().map(|(report, _)| report.clone()))
                .collect(),
            game: core.game.clone(),
            issues: core.issues.iter().copied().collect(),
            choosing_game: core.choosing_game,
            network: core.network.as_ref().and_then(|(_, status)| status.clone()),
            restore: core.restore,
        }
    }

    fn publish(&self, core: &Core) {
        self.status_tx.send_replace(self.status(core));
    }

    fn handle(self: &Arc<Self>, request: &Request, client: Client) -> Outcome {
        if request.protocol_version != PROTOCOL_VERSION {
            return Outcome::Rejected(RejectReason::UnsupportedProtocolVersion);
        }
        match &request.command {
            Command::GetStatus => Outcome::Accepted,
            Command::StartSession {
                throttle_background,
                high_performance_power,
                block_network,
                keep_online,
                hold_updates,
                disable_nagle,
                wifi_max_performance,
                gpu_high_performance,
                keep_disks_spinning,
                trim_background_memory,
            } => {
                let policy = background::Policy {
                    throttle: *throttle_background,
                    trim: *trim_background_memory,
                };
                let hardware = Hardware {
                    nagle: *disable_nagle,
                    wifi: *wifi_max_performance,
                    disks: *keep_disks_spinning,
                    // The preference is the user's own, in their hive.
                    gpu: gpu_high_performance
                        .then(|| client.pid.and_then(gpu_pref::user_of_process)),
                };
                let network = if *block_network {
                    match network_request(client, keep_online) {
                        Ok((keep, user_session)) => Some((keep, user_session, Scope::Everything)),
                        Err(reason) => return Outcome::Rejected(reason),
                    }
                } else if *hold_updates {
                    // Updaters are blocked by name, whoever runs them, so
                    // the user's session is not needed.
                    match KeepOnline::with_names(keep_online) {
                        Ok(keep) => {
                            Some((keep, client.session_id.unwrap_or(0), Scope::UpdatersOnly))
                        }
                        Err(why) => return Outcome::Rejected(RejectReason::Invalid(why)),
                    }
                } else {
                    None
                };
                self.start(
                    policy,
                    *high_performance_power,
                    network,
                    *hold_updates,
                    hardware,
                )
            }
            Command::StopSession => self.stop(None, "requested"),
            Command::PreviewNetwork { keep_online } => self.preview_network(client, keep_online),
            Command::KeepOnline { executable } => self.keep_online(executable),
            Command::ReleaseNetwork => self.release_network(),
            Command::AddGame {
                display_name,
                executable,
            } => self.add_game(display_name, executable),
            Command::RemoveGame { id } => self.remove_game(id),
            Command::ReportForeground { pid, create_time } => {
                self.report_foreground(client, *pid, *create_time)
            }
            Command::ReportAudio { sessions } => self.report_audio(client, sessions),
        }
    }

    /// Keeps a UI's audio report for the session's background passes
    /// (ADR-021). Ignored without a session, without process tracing, or if
    /// the client's Windows session is unknown.
    fn report_audio(&self, client: Client, sessions: &[AudioUse]) -> Outcome {
        if sessions.len() > MAX_AUDIO_SESSIONS {
            return Outcome::Rejected(RejectReason::Invalid(format!(
                "an audio report may list at most {MAX_AUDIO_SESSIONS} sessions"
            )));
        }
        let Some(windows_session) = client.session_id else {
            return Outcome::NoChange;
        };
        let core = self.lock();
        let Some(tracing) = &core.tracing else {
            return Outcome::NoChange;
        };
        let mut found = AudioSessions::default();
        for session in sessions {
            let state = if session.playing {
                AudioState::Active
            } else {
                AudioState::Idle
            };
            found.insert(session.pid, state);
        }
        let report = AudioReport {
            client: client.id,
            windows_session,
            at: Instant::now(),
            sessions: found,
        };
        tracing.audio.send_if_modified(|current| {
            let changed = current.as_ref().is_none_or(|c| {
                c.client != report.client
                    || c.windows_session != report.windows_session
                    || c.sessions != report.sessions
            });
            *current = Some(report);
            changed
        });
        Outcome::Accepted
    }

    /// Passes a UI's foreground report to the session's follow task, which
    /// checks it against the process list (ADR-018). Ignored without a
    /// session, without process tracing, or if the client's Windows session
    /// is unknown.
    fn report_foreground(&self, client: Client, pid: u32, create_time: u64) -> Outcome {
        let Some(session_id) = client.session_id else {
            return Outcome::NoChange;
        };
        let core = self.lock();
        let Some(tracing) = &core.tracing else {
            return Outcome::NoChange;
        };
        let report = ForegroundReport {
            pid,
            create_time,
            session_id,
        };
        tracing.foreground.send_replace(Some((client.id, report)));
        Outcome::Accepted
    }

    /// Forgets the foreground and audio reports of a client that
    /// disconnected.
    fn client_gone(&self, client: Client) {
        let core = self.lock();
        if let Some(tracing) = &core.tracing {
            tracing
                .foreground
                .send_if_modified(|current| match current {
                    Some((id, _)) if *id == client.id => {
                        *current = None;
                        true
                    }
                    _ => false,
                });
            tracing.audio.send_if_modified(|current| match current {
                Some(report) if report.client == client.id => {
                    *current = None;
                    true
                }
                _ => false,
            });
        }
    }

    /// Starts a session. `network` is the keep-online list, the user's
    /// Windows session and what to block, when the user turned the network
    /// block or the update hold on. `hold_updates` also pauses Windows
    /// Update (ADR-041).
    fn start(
        self: &Arc<Self>,
        policy: background::Policy,
        high_performance_power: bool,
        network: Option<(KeepOnline, u32, Scope)>,
        hold_updates: bool,
        hardware: Hardware,
    ) -> Outcome {
        if !self.os_supported {
            return Outcome::Rejected(RejectReason::UnsupportedOs);
        }
        // Nothing may be changed without a durable record of the original
        // state (OPTIMIZATION_SAFETY §6.1), so no journal means no session.
        if !self.journal_usable {
            return Outcome::Rejected(RejectReason::JournalUnavailable);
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
                None,
                Instant::now(),
            );
        }
        // The background policy applies as listed processes are seen, from
        // the follow task, once the foreground is known (ADR-024). Opening
        // the gate here, while Preparing, is safe: Stop answers Busy until
        // the session is active, and no follow task runs yet.
        *lock(&self.lowered) = background::Lowered::default();
        if policy.any() {
            *lock(&self.applying) = Some(session_id);
        }
        // The power plan is one machine-wide change, made once at Start.
        let power = high_performance_power.then(|| {
            let mut journal = lock(&self.journal);
            let outcome = power::use_high_performance(&mut journal, session_id);
            // Its mark is saved now, not left for a save that may be far off.
            if let Err(err) = journal.flush() {
                log_warn!("session {session_id}: the power plan's mark was not saved: {err}");
            }
            outcome
        });
        // Windows Update's pause is one machine-wide change too (ADR-041).
        let updates = hold_updates.then(|| {
            let mut journal = lock(&self.journal);
            let outcome = updates::hold(&mut journal, session_id);
            if let Err(err) = journal.flush() {
                log_warn!("session {session_id}: the update pause's mark was not saved: {err}");
            }
            outcome
        });
        // The hardware switches are machine-wide changes made once at Start,
        // except the graphics preference, set as the game's programs are seen.
        let nagle = hardware
            .nagle
            .then(|| self.machine_change(session_id, "nagle", |j| nagle::apply(j, session_id)));
        let wifi = hardware.wifi.then(|| {
            let mut outcomes = vec![self.machine_change(session_id, "wi-fi power", |j| {
                plan_setting::apply(j, session_id, Setting::WifiPower)
            })];
            let (scan, held) = self.machine_change(session_id, "wi-fi scan", |j| {
                wifi_scan::apply(j, session_id, &WifiScan(wifi_scan::System))
            });
            outcomes.extend(scan);
            *lock(&self.wifi_held) = held;
            outcomes
        });
        let disks = hardware.disks.then(|| {
            self.machine_change(session_id, "disk sleep", |j| {
                plan_setting::apply(j, session_id, Setting::DiskTimeout)
            })
        });
        let gpu_user = match &hardware.gpu {
            Some(None) => {
                log_info!(
                    "session {session_id}: gpu preference: skipped, the user who pressed Start \
                     is not known"
                );
                None
            }
            Some(Some(sid)) => Some(sid.clone()),
            None => None,
        };
        // A game reads its graphics preference as it starts, so the games
        // seen before get theirs now, not once they run (ADR-040).
        let gpu_known = match &gpu_user {
            Some(sid) => {
                let known = lock(&self.games).known_paths();
                self.machine_change(session_id, "gpu preference", |journal| {
                    known
                        .iter()
                        .map(|path| gpu_pref::apply(journal, session_id, sid, path))
                        .collect::<Vec<_>>()
                })
            }
            None => Vec::new(),
        };
        // A change that failed and could not be put back needs Restore.
        let all_applied = ![&power, &updates, &disks]
            .iter()
            .any(|o| matches!(o, Some(ApplyOutcome::NeedsRestore { .. })))
            && !nagle
                .iter()
                .chain(&wifi)
                .flatten()
                .chain(&gpu_known)
                .any(|o| matches!(o, ApplyOutcome::NeedsRestore { .. }));
        // The network block needs no journal: its rules end with the WFP
        // session, whatever happens to the service (ADR-028).
        let block_network = network.is_some();
        let network = network.map(|(keep, user_session, scope)| {
            let tracker = match &started {
                Ok(Some((_, follow))) => Some(follow.tracker.clone()),
                _ => snapshot_tracker(session_id),
            };
            self.start_network(
                session_id,
                keep,
                user_session,
                scope,
                hold_updates,
                tracker.as_ref(),
            )
        });
        let (network, overridden) = match network {
            Some((shown, overridden)) => (Some(shown), overridden),
            None => (None, false),
        };

        let mut core = self.lock();
        core.background = policy.any().then(|| background::Results::new(policy));
        core.power = power.as_ref().map(power_report);
        core.updates = updates
            .as_ref()
            .map(|o| outcome_report(ModuleId::WindowsUpdate, o));
        core.nagle = nagle
            .as_deref()
            .map(|o| outcomes_report(ModuleId::Nagle, o));
        core.wifi = wifi
            .as_deref()
            .map(|o| outcomes_report(ModuleId::WifiPower, o));
        core.disks = disks
            .as_ref()
            .map(|o| outcome_report(ModuleId::DiskSleep, o));
        core.gpu = hardware.gpu.as_ref().map(|sid| {
            if sid.is_some() {
                gpu_counts(&gpu_known)
            } else {
                (0, 1, 0)
            }
        });
        core.network = network;
        if overridden {
            core.issues.insert(ServiceIssue::NetworkRulesOverridden);
        } else {
            core.issues.remove(&ServiceIssue::NetworkRulesOverridden);
        }
        // A new session: the last restore is old news.
        core.restore = None;
        core.game = follower.game().map(session_game);
        core.choosing_game = follower.choosing();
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
            tokio::spawn(follow_game(
                self.clone(),
                session_id,
                follower,
                follow,
                policy,
                block_network,
                gpu_user,
            ));
        } else if block_network {
            log_warn!(
                "session {session_id}: network: programs started from now on are not blocked, \
                 because this session cannot follow processes"
            );
        }
        Outcome::Accepted
    }

    /// Opens the session's WFP rules and blocks what the plan blocks among
    /// the processes in `tracker`. Returns what to show; a failure to open
    /// is a failed module, and the session goes on without the block.
    fn start_network(
        &self,
        session_id: u64,
        keep: KeepOnline,
        user_session: u32,
        scope: Scope,
        hold_updates: bool,
        tracker: Option<&ProcessTracker>,
    ) -> ((ModuleReport, Option<NetworkStatus>), bool) {
        let failed = || ModuleReport::from_counts(ModuleId::NetworkBlocklist, 0, 0, 1);
        let rules = match (self.open_network)() {
            Ok(rules) => rules,
            Err(problem) => {
                log_warn!("session {session_id}: network: cannot block: {problem}");
                return ((failed(), None), false);
            }
        };
        let mut blocker = Blocker::new(rules, keep, user_session, scope);
        let added = blocker.keep_list_len();
        // Updaters that services start later lose the internet now
        // (ADR-041).
        if hold_updates {
            blocker.block_images(session_id, &network::updater_services());
        }
        if let Some(tracker) = tracker {
            let profiles = lock(&self.games).profiles().clone();
            let started = Instant::now();
            blocker.update(session_id, tracker, &profiles, process_engine::probe);
            log_info!(
                "session {session_id}: network: blocking started with {added} program(s) on \
                 the keep-online list; took {} ms",
                started.elapsed().as_millis()
            );
        }
        let overridden = overridden(&mut blocker, session_id);
        let shown = (blocker.report(), Some(blocker.status()));
        *lock(&self.network) = Some(NetworkBlock {
            session_id,
            blocker,
        });
        (shown, overridden)
    }

    /// One machine-wide change at Start, with its journal mark saved at once.
    fn machine_change<T>(
        &self,
        session_id: u64,
        what: &str,
        change: impl FnOnce(&mut Journal) -> T,
    ) -> T {
        let mut journal = lock(&self.journal);
        let outcome = change(&mut journal);
        if let Err(err) = journal.flush() {
            log_warn!("session {session_id}: the {what} mark was not saved: {err}");
        }
        outcome
    }

    /// Sets the session's Wi-Fi settings again if a reconnect reset them.
    fn keep_wifi(&self) {
        let held = lock(&self.wifi_held);
        if !held.is_empty() {
            wifi_scan::keep(&WifiScan(wifi_scan::System), &held);
        }
    }

    /// Sets the graphics preference of the followed game's `paths` for the
    /// user `sid`, from the follow task, and counts the outcomes.
    fn set_gpu(&self, session_id: u64, sid: &str, paths: &[String]) {
        let outcomes: Vec<ApplyOutcome> = {
            let mut journal = lock(&self.journal);
            let outcomes = paths
                .iter()
                .map(|path| gpu_pref::apply(&mut journal, session_id, sid, path))
                .collect();
            if let Err(err) = journal.flush() {
                log_warn!("session {session_id}: the gpu preference mark was not saved: {err}");
            }
            outcomes
        };
        let mut core = self.lock();
        if core.machine.session_id() != Some(session_id) {
            return;
        }
        if let Some(counts) = core.gpu.as_mut() {
            let (changed, skipped, failed) = gpu_counts(&outcomes);
            counts.0 += changed;
            counts.1 += skipped;
            counts.2 += failed;
        }
        if outcomes
            .iter()
            .any(|o| matches!(o, ApplyOutcome::NeedsRestore { .. }))
        {
            let _ = core.machine.change_failed();
        }
        self.publish(&core);
    }

    /// Checks that Windows still lists the session's network rules, from the
    /// follow task. If one is gone, the block is given up and reported:
    /// nothing is blocked again, and the rest of the session goes on.
    fn check_network(&self, session_id: u64) {
        let (release, report, status) = {
            let mut network = lock(&self.network);
            let Some(block) = network.as_mut().filter(|b| b.session_id == session_id) else {
                return;
            };
            match block.blocker.rules_lost() {
                Ok(false) => {
                    let found = overridden(&mut block.blocker, session_id);
                    drop(network);
                    self.note_overridden(session_id, found);
                    return;
                }
                Ok(true) => {}
                Err(problem) => {
                    log_warn!(
                        "session {session_id}: network: could not check the rules: {problem}"
                    );
                    return;
                }
            }
            log_error!(
                "session {session_id}: network: Windows no longer lists the rules of the \
                 block; it has ended and is not applied again"
            );
            // Removes what may be left, so that no program stays offline.
            let release = block.blocker.release(session_id);
            (release, block.blocker.report(), block.blocker.status())
        };
        // With the engine not running nothing can be listed and nothing is
        // filtered, so that is not reported as a rule left behind.
        if let Some(release) = &release
            && *release != Release::Unverified(Problem::EngineNotRunning)
        {
            self.note_release(release);
        }
        let mut core = self.lock();
        if core.follows(session_id) {
            core.issues.remove(&ServiceIssue::NetworkRulesOverridden);
            core.issues.insert(ServiceIssue::NetworkRulesLost);
            core.network = Some((report, Some(status)));
            self.publish(&core);
        }
    }

    /// Shows or clears that another program's rules override the block.
    fn note_overridden(&self, session_id: u64, found: bool) {
        let mut core = self.lock();
        if !core.follows(session_id) {
            return;
        }
        let changed = if found {
            core.issues.insert(ServiceIssue::NetworkRulesOverridden)
        } else {
            core.issues.remove(&ServiceIssue::NetworkRulesOverridden)
        };
        if changed {
            self.publish(&core);
        }
    }

    /// Brings the session's network rules in line with `tracker`, from the
    /// follow task.
    fn update_network(&self, session_id: u64, tracker: &ProcessTracker, profiles: &ProfileSet) {
        let shown = {
            let mut network = lock(&self.network);
            let Some(block) = network.as_mut().filter(|b| b.session_id == session_id) else {
                return;
            };
            if !block
                .blocker
                .update(session_id, tracker, profiles, process_engine::probe)
            {
                return;
            }
            (block.blocker.report(), Some(block.blocker.status()))
        };
        let mut core = self.lock();
        if core.follows(session_id) {
            core.network = Some(shown);
            self.publish(&core);
        }
    }

    /// What a network block started now would cut (D3). Changes nothing.
    fn preview_network(&self, client: Client, keep_online: &[String]) -> Outcome {
        let (keep, user_session) = match network_request(client, keep_online) {
            Ok(network) => network,
            Err(reason) => return Outcome::Rejected(reason),
        };
        let tracker = match sys::snapshot() {
            Ok(snapshot) => {
                let mut tracker = ProcessTracker::new();
                tracker.reconcile(snapshot);
                tracker
            }
            Err(err) => {
                return Outcome::Rejected(RejectReason::Invalid(format!(
                    "The list of running programs could not be read: {err}"
                )));
            }
        };
        let profiles = lock(&self.games).profiles().clone();
        let preview = network::preview(
            &tracker,
            &profiles,
            user_session,
            &keep,
            process_engine::probe,
        );
        Outcome::NetworkPreview(preview)
    }

    /// Gives a program back its network access for the rest of the session
    /// (D3, D6). No change without a network block.
    fn keep_online(&self, executable: &str) -> Outcome {
        let name = match check_file_name(executable) {
            Ok(name) => name,
            Err(why) => return Outcome::Rejected(RejectReason::Invalid(why)),
        };
        let (result, shown) = {
            let mut network = lock(&self.network);
            let Some(block) = network.as_mut() else {
                return Outcome::NoChange;
            };
            let result = block.blocker.keep_online(block.session_id, &name);
            (
                result,
                (
                    block.blocker.report(),
                    Some(block.blocker.status()),
                    block.session_id,
                ),
            )
        };
        self.show_network(shown);
        match result {
            Ok(true) => Outcome::Accepted,
            Ok(false) => Outcome::NoChange,
            Err(why) => Outcome::Rejected(RejectReason::Invalid(why)),
        }
    }

    /// Lifts every network rule of the session now (GO-046). The session
    /// goes on without the block.
    fn release_network(&self) -> Outcome {
        let (release, shown) = {
            let mut network = lock(&self.network);
            let Some(block) = network.as_mut() else {
                return Outcome::NoChange;
            };
            let release = block.blocker.release(block.session_id);
            (
                release,
                (
                    block.blocker.report(),
                    Some(block.blocker.status()),
                    block.session_id,
                ),
            )
        };
        let Some(release) = release else {
            return Outcome::NoChange;
        };
        self.note_release(&release);
        self.show_network(shown);
        Outcome::Accepted
    }

    /// Puts a network status in the published status, if its session is
    /// still the current one.
    fn show_network(
        &self,
        (report, status, session_id): (ModuleReport, Option<NetworkStatus>, u64),
    ) {
        let mut core = self.lock();
        if core.machine.session_id() == Some(session_id) && core.network.is_some() {
            core.network = Some((report, status));
            self.publish(&core);
        }
    }

    /// Raises or clears `NetworkRulesLeft` after the rules were given up.
    fn note_release(&self, release: &Release) {
        let mut core = self.lock();
        let changed = match release {
            Release::Released => core.issues.remove(&ServiceIssue::NetworkRulesLeft),
            Release::Left(_) | Release::Unverified(_) => {
                log_error!("network: {}", network::describe(release));
                core.issues.insert(ServiceIssue::NetworkRulesLeft)
            }
        };
        if changed {
            self.publish(&core);
        }
    }

    /// Starts ETW and takes the first snapshot. `Ok(None)` when tracing is
    /// turned off (unit tests). On `Err` the session still runs, without
    /// following its game.
    fn start_tracing(&self) -> Result<Option<(Tracing, Follow)>, String> {
        let Some(name) = self.trace_session else {
            return Ok(None);
        };
        let (tx, events) = mpsc::unbounded_channel();
        // Windows can refuse the trace even to this service: on 11 December
        // it was refused with "Access is denied" whenever Apex Legends and
        // its anti-cheat were running. The session then reads the process
        // list instead of going without game detection (ADR-037).
        let trace = match ProcessTrace::start(name, move |event| {
            let _ = tx.send(event);
        }) {
            Ok(trace) => Some(trace),
            Err(err) => {
                log_warn!(
                    "process tracing unavailable ({err}); following processes by reading \
                     the list every {} s instead",
                    POLL_INTERVAL.as_secs()
                );
                None
            }
        };
        let polling = trace.is_none();
        let snapshot = sys::snapshot().map_err(|e| e.to_string())?;
        let mut tracker = ProcessTracker::new();
        tracker.reconcile(snapshot);
        let (cancel_tx, cancel) = oneshot::channel();
        let (foreground_tx, foreground) = watch::channel(None);
        let (audio_tx, audio) = watch::channel(None);
        let tracing = Tracing {
            trace,
            _cancel: cancel_tx,
            foreground: foreground_tx,
            audio: audio_tx,
        };
        let follow = Follow {
            tracker,
            events,
            cancel,
            foreground,
            audio,
            polling,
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
        // The network comes back first: it takes one call, and the user
        // waits for it most. A follow task's update that is running finishes
        // first, and later ones find nothing.
        let network = lock(&self.network).take();
        if let Some(mut block) = network
            && let Some(release) = block.blocker.stop(session_id)
        {
            self.note_release(&release);
        }
        // Closing the gate waits for a background pass that is applying, so
        // the restore below sees every change it made.
        *lock(&self.applying) = None;
        // Waits for a Wi-Fi check that is writing, and stops later ones.
        lock(&self.wifi_held).clear();
        // Everything the journal still lists is restored, not only this
        // session's records: recovery after a crash may have left older ones.
        let recorded = self.restore_from_journal();
        // And what inherited Below Normal that no pass had recorded (ADR-033).
        let summary = recorded.plus(self.restore_heirs(session_id));

        let mut core = self.lock();
        core.game = None;
        core.choosing_game = false;
        core.background = None;
        core.power = None;
        core.updates = None;
        core.nagle = None;
        core.wifi = None;
        core.disks = None;
        core.gpu = None;
        core.network = None;
        core.restore = after_retry(core.restore, restore_report(&summary));
        core.issues.remove(&ServiceIssue::DetectionUnavailable);
        core.issues.remove(&ServiceIssue::NetworkRulesLost);
        core.issues.remove(&ServiceIssue::NetworkRulesOverridden);
        if only_unrestorable_left(&summary) {
            core.issues.insert(ServiceIssue::UnrestorableChanges);
        } else {
            core.issues.remove(&ServiceIssue::UnrestorableChanges);
        }
        let all_restored = summary.remaining == 0;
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

    /// Restores every incomplete journal record.
    fn restore_from_journal(&self) -> RestoreSummary {
        let refs: Vec<&dyn Restorer> = self.restorers.iter().map(|r| r.as_ref()).collect();
        let (summary, spent, took) = {
            let mut journal = lock(&self.journal);
            let before = journal.stats();
            let started = Instant::now();
            let summary = journal.restore_incomplete(&refs);
            (summary, journal.stats().since(before), started.elapsed())
        };
        // The Wi-Fi settings are back; the handle is no longer needed.
        wifi_scan::release();
        if summary != RestoreSummary::default() {
            log_info!(
                "restored {} change(s), {} not restorable, {} failed; journal: {spent}; \
                 took {} ms",
                summary.restored,
                summary.not_restorable,
                summary.failed,
                took.as_millis()
            );
        }
        if summary.remaining > 0 {
            log_error!(
                "{} change(s) could not be restored ({} failed, {} unknown to this version)",
                summary.remaining,
                summary.failed,
                summary.unknown
            );
        }
        summary
    }

    /// Puts back the processes that inherited Below Normal from one this
    /// session lowered and that no pass has recorded (ADR-033): the journal's
    /// restore cannot know them. Called with the gate closed and after that
    /// restore, so the programs it put back start no more of them.
    fn restore_heirs(&self, session_id: u64) -> RestoreSummary {
        let refs: Vec<&dyn Restorer> = self.restorers.iter().map(|r| r.as_ref()).collect();
        let mut journal = lock(&self.journal);
        let mut lowered = lock(&self.lowered);
        sweep_heirs(&mut journal, session_id, &mut lowered, &refs)
    }

    fn set_game(&self, session_id: u64, game: Option<SessionGame>, choosing: bool) {
        let mut core = self.lock();
        if core.follows(session_id) {
            core.game = game;
            core.choosing_game = choosing;
            self.publish(&core);
        }
    }

    /// The ETW session ended during the session: stop it and follow
    /// processes by reading the list instead. False if the session is no
    /// longer the one this task follows.
    fn tracing_stopped(&self, session_id: u64, why: &str) -> bool {
        let trace = {
            let mut core = self.lock();
            if !core.follows(session_id) {
                return false;
            }
            log_warn!(
                "session {session_id}: process tracing stopped: {why}; following processes \
                 by reading the list every {} s instead",
                POLL_INTERVAL.as_secs()
            );
            core.tracing.as_mut().and_then(|t| t.trace.take())
        };
        // Stopped outside the lock.
        drop(trace);
        true
    }

    fn lost_count(&self) -> Option<u64> {
        self.lock().tracing.as_ref()?.trace.as_ref()?.lost_count()
    }

    /// Applies the background policy to the candidates of one pass, if the
    /// session may still change things. Returns the candidates it looked at
    /// and the processes it changed. It stops early if the foreground or the
    /// audio sessions change, so the rest are looked at with the new ones,
    /// and when it reaches `room` changed processes. `None` if the session
    /// is restoring before it started, so the candidates are tried again
    /// later.
    fn background_pass(&self, pass: &BackgroundPass) -> Option<PassResult> {
        let session_id = pass.session_id;
        let pass_started = Instant::now();
        let ctx = Context {
            profiles: &pass.profiles,
            tracker: &pass.tracker,
            foreground: pass.foreground,
            own_pid: std::process::id(),
            user_session: Some(pass.user_session),
            audio: Some(&pass.audio),
        };
        let refs: Vec<&dyn Restorer> = self.restorers.iter().map(|r| r.as_ref()).collect();
        let mut result = PassResult::default();
        let mut outcomes = Vec::new();
        let mut trims = Vec::new();
        // What the trims did to the memory Windows can give out (ADR-049).
        let available_before = pass.policy.trim.then(memory::available).flatten();
        let mut protected = background::ProtectedCount::default();
        // What the pass's journal saves cost, and how long it rested to
        // leave the disk to the game (ADR-034).
        let mut spent = JournalStats::default();
        let mut rested = Duration::ZERO;
        let mut owed = Duration::ZERO;
        for candidate in &pass.candidates {
            let process = &candidate.process;
            // At the cap nothing more is throttled. A heir is still looked at:
            // it is put back to Normal, which takes no room, and is then left
            // alone like any program already looked at (ADR-033).
            let full = result.throttled.len() >= pass.room;
            if full && !candidate.heir {
                continue;
            }
            // The rest after the previous program comes first, so none
            // follows the last one, and a change of foreground during it is
            // seen at once by the check below.
            rested += pass.pause(owed);
            owed = Duration::ZERO;
            // Each change takes journal writes, so the foreground may move
            // during a pass. The program the user switched to, or one that
            // just opened an audio session, is never changed with the old
            // answer.
            if pass.interrupted() {
                break;
            }
            // Putting a heir back needs nothing to be known about it.
            let facts = (!full).then(|| process_engine::probe(process));
            // The gate and the journal are taken for one process at a time,
            // so Stop never waits for a whole pass.
            let gate = lock(&self.applying);
            if *gate != Some(session_id) {
                break;
            }
            let mut journal = lock(&self.journal);
            // Taken before any change, so a process started while this one
            // is lowered is never missed as its heir (ADR-033).
            let started = background::filetime_now();
            let before = journal.stats();
            let done = match &facts {
                Some(facts) => background::apply(
                    &mut journal,
                    session_id,
                    candidate,
                    facts,
                    &ctx,
                    &refs,
                    pass.policy,
                ),
                None => background::Done {
                    put_back: Some(background::put_back(
                        &mut journal,
                        session_id,
                        process,
                        &refs,
                    )),
                    ..background::Done::default()
                },
            };
            let wrote = journal.stats().since(before);
            drop(journal);
            let throttled =
                background::Throttled::from_outcomes(candidate, &done.outcomes, started);
            // Noted before the gate is let go, so Stop sees it.
            {
                let mut lowered = lock(&self.lowered);
                if let Some(found) = done.put_back {
                    lowered.settle(process.key, found, background::filetime_now());
                }
                if let Some(since) = throttled.as_ref().and_then(|t| t.lowered_since) {
                    lowered.add(process.key, since);
                }
            }
            drop(gate);
            spent = spent.plus(wrote);
            if wrote.saves > 0 {
                owed = pass.pacing.nap(wrote.time());
            }
            result.done.push(process.key);
            if let Some(category) = done.protected {
                protected.add(category);
            }
            if let Some(throttled) = throttled {
                result.throttled.push((process.key, throttled));
            }
            outcomes.extend(done.outcomes);
            trims.extend(done.trimmed);
        }
        // The marks of this pass are saved now, not left for a later save.
        // This takes the journal alone, after the gate was let go, so Stop
        // waits for at most this one save.
        {
            let mut journal = lock(&self.journal);
            let before = journal.stats();
            if let Err(err) = journal.flush() {
                log_warn!("session {session_id}: the journal could not be saved: {err}");
            }
            spent = spent.plus(journal.stats().since(before));
        }
        if result.done.is_empty() && !pass.candidates.is_empty() {
            return None;
        }
        result.rested = rested;
        if spent.saves > 0 {
            log_info!(
                "session {session_id}: background pass looked at {} program(s) and changed {}; \
                 journal: {spent}; rested {} ms; took {} ms",
                result.done.len(),
                result.throttled.len(),
                rested.as_millis(),
                pass_started.elapsed().as_millis()
            );
        }
        if !protected.is_empty() {
            log_info!(
                "session {session_id}: background policy left protected programs alone: {protected}"
            );
        }
        let trimmed = trims
            .iter()
            .filter(|t| matches!(t, memory::Trimmed::Done { .. }))
            .count();
        if trimmed > 0 {
            let freed: u64 = trims.iter().map(memory::Trimmed::freed).sum();
            let available = |bytes: Option<u64>| {
                bytes.map_or_else(|| "unknown".to_owned(), |b| format!("{} MB", memory::mb(b)))
            };
            log_info!(
                "session {session_id}: memory trim: {trimmed} program(s), {} MB out of their \
                 working sets; memory available {} before, {} after",
                memory::mb(freed),
                available(available_before),
                available(memory::available())
            );
        }
        let mut core = self.lock();
        if core.follows(session_id)
            && let Some(results) = core.background.as_mut()
        {
            for (action, outcome) in &outcomes {
                results.record(*action, outcome);
            }
            for trimmed in &trims {
                results.record_trim(trimmed);
            }
            // A change that failed and could not be put back waits in the
            // journal: the UI asks for Restore, as after a failed start.
            if outcomes
                .iter()
                .any(|(_, outcome)| matches!(outcome, ApplyOutcome::NeedsRestore { .. }))
                && core.machine.change_failed().is_ok()
            {
                log_warn!("session {session_id}: a background change needs Restore");
            }
            self.publish(&core);
        }
        Some(result)
    }

    /// Puts back the changes of throttled processes during the session: the
    /// user switched to their program, or they exited. `keys` are the
    /// processes of `records`. False if the session is restoring, which puts
    /// back everything anyway.
    fn release(&self, session_id: u64, keys: &[ProcessKey], records: &[u64]) -> bool {
        let gate = lock(&self.applying);
        if *gate != Some(session_id) {
            return false;
        }
        let refs: Vec<&dyn Restorer> = self.restorers.iter().map(|r| r.as_ref()).collect();
        let (summary, spent, took) = {
            let mut journal = lock(&self.journal);
            let before = journal.stats();
            let started = Instant::now();
            let summary = journal.restore(records, &refs);
            let spent = journal.stats().since(before);
            // Taken after the changes are put back, so a process started
            // before then still counts as a heir. One that could not be put
            // back stays lowered.
            let still = priority::unrestored(&journal);
            let now = background::filetime_now();
            let mut lowered = lock(&self.lowered);
            for key in keys.iter().filter(|&key| !still.contains(key)) {
                lowered.end(*key, now);
            }
            (summary, spent, started.elapsed())
        };
        drop(gate);
        // A program that ended in the meantime is closed, not put back, so
        // the line says both.
        log_info!(
            "session {session_id}: put back {} of {} background change(s), {} not restorable \
             (the program ended or was changed since), {} failed; journal: {spent}; took {} ms",
            summary.restored,
            records.len(),
            summary.not_restorable,
            summary.failed,
            took.as_millis()
        );
        if summary.unsaved > 0 {
            // The targets are back; only the journal could not be saved.
            log_warn!(
                "session {session_id}: {} background change(s) were handled but the journal \
                 could not be saved; Stop repeats it",
                summary.unsaved
            );
        }
        let not_back = summary.remaining.saturating_sub(summary.unsaved);
        if not_back > 0 {
            // Left for Stop, which restores everything still incomplete.
            log_warn!(
                "session {session_id}: {not_back} background change(s) could not be put back yet"
            );
        }
        true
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
    policy: background::Policy,
    block_network: bool,
    gpu_user: Option<String>,
) {
    // Program paths whose graphics preference this session has dealt with.
    // Start has dealt with the ones it remembered.
    let mut gpu_done: HashSet<String> = if gpu_user.is_some() {
        lock(&shared.games).known_paths().into_iter().collect()
    } else {
        HashSet::new()
    };
    let Follow {
        mut tracker,
        mut events,
        mut cancel,
        mut foreground,
        mut audio,
        mut polling,
    } = follow;
    // Processes the background policy already looked at in this session.
    let mut seen: HashSet<ProcessKey> = HashSet::new();
    // Processes it changed whose changes are not put back yet.
    let mut throttled: HashMap<ProcessKey, background::Throttled> = HashMap::new();
    // Whether reaching `background::MAX_THROTTLED` was logged.
    let mut cap_logged = false;
    // Whether "waiting for an audio report" was logged in this session.
    let mut audio_wait_logged = false;
    let mut next_pass = Instant::now();
    let mut lost = shared.lost_count().unwrap_or(0);
    let mut lost_check = tokio::time::interval(LOST_CHECK_INTERVAL);
    lost_check.tick().await; // the first tick is immediate
    let mut poll = tokio::time::interval(POLL_INTERVAL);
    poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    poll.tick().await; // the tracker was just filled from a snapshot
    let mut network_tick = tokio::time::interval(NETWORK_INTERVAL);
    network_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    network_tick.tick().await; // Start just blocked what runs
    let mut next_network = Instant::now() + NETWORK_INTERVAL;
    let mut next_network_check = Instant::now() + shared.network_check_interval;
    let mut next_wifi_check = Instant::now() + WIFI_CHECK_INTERVAL;

    loop {
        let deadline = follower.restore_deadline();
        tokio::select! {
            // Cancellation first: when the session stops, the event channel
            // closes at the same moment.
            biased;
            _ = &mut cancel => return,
            _ = sleep_until(deadline) => {}
            changed = foreground.changed() => {
                // Closed only when the session's tracing is dropped, which
                // also cancels this task.
                if changed.is_err() {
                    return;
                }
            }
            changed = audio.changed() => {
                if changed.is_err() {
                    return;
                }
            }
            _ = lost_check.tick(), if !polling => {
                if let Some(now) = shared.lost_count() && now > lost {
                    lost = now;
                    resync(&mut tracker, session_id, "ETW counters report lost events");
                }
            }
            _ = poll.tick(), if polling => poll_processes(&mut tracker, session_id),
            _ = network_tick.tick(), if block_network => {}
            event = events.recv(), if !polling => match event {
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
                    if !shared.tracing_stopped(session_id, &why) {
                        return;
                    }
                    polling = true;
                    poll_processes(&mut tracker, session_id);
                }
                None => {
                    if !shared.tracing_stopped(session_id, "no more events") {
                        return;
                    }
                    polling = true;
                    poll_processes(&mut tracker, session_id);
                }
            }
        }

        let report = *foreground.borrow_and_update();
        let foreground_key = report.and_then(|(_, report)| report.resolve(&tracker));
        let update = follower.update(
            lock(&shared.games).profiles(),
            &tracker,
            foreground_key,
            Instant::now(),
        );
        if update.chosen_by_foreground
            && let Some(game) = follower.game()
        {
            log_info!(
                "session {session_id}: following {} (in the foreground)",
                game.display_name
            );
        }
        if let Some(sid) = &gpu_user
            && !update.restore_due
        {
            let paths = {
                let games = lock(&shared.games);
                game_paths(&follower, games.profiles().profiles(), &tracker)
            };
            let new: Vec<String> = paths
                .into_iter()
                .filter(|p| gpu_done.insert(p.clone()))
                .collect();
            if !new.is_empty() {
                lock(&shared.games).remember_paths(&new);
                let worker = shared.clone();
                let sid = sid.clone();
                let _ = tokio::task::spawn_blocking(move || worker.set_gpu(session_id, &sid, &new))
                    .await;
            }
        }
        if update.changed || update.choosing_changed {
            shared.set_game(
                session_id,
                follower.game().map(session_game),
                follower.choosing(),
            );
        }
        // New programs lose the internet within `NETWORK_INTERVAL`. Process
        // events come in bursts, so the rules are not brought in line on
        // each one.
        if block_network && !update.restore_due && Instant::now() >= next_network {
            next_network = Instant::now() + NETWORK_INTERVAL;
            // So the next tick comes a whole interval from now: one timed from
            // the last tick could come a moment early and be skipped, leaving
            // a new program online for two intervals.
            network_tick.reset();
            let check = Instant::now() >= next_network_check;
            if check {
                next_network_check = Instant::now() + shared.network_check_interval;
            }
            let worker = shared.clone();
            let tracker = tracker.clone();
            let profiles = lock(&shared.games).profiles().clone();
            // Probing processes and WFP calls block.
            let _ = tokio::task::spawn_blocking(move || {
                // First, so that a block that has ended is not added to.
                if check {
                    worker.check_network(session_id);
                }
                worker.update_network(session_id, &tracker, &profiles);
            })
            .await;
        }
        // The loop wakes at least every `LOST_CHECK_INTERVAL` or
        // `POLL_INTERVAL`, so no timer of its own is needed.
        if !update.restore_due && Instant::now() >= next_wifi_check {
            next_wifi_check = Instant::now() + WIFI_CHECK_INTERVAL;
            let worker = shared.clone();
            let _ = tokio::task::spawn_blocking(move || worker.keep_wifi()).await;
        }
        // The programs in use, from the latest reports whatever their age:
        // to put changes back, any sign of use is enough.
        let used = if policy.any() && !update.restore_due {
            let audio = audio.borrow();
            background::in_use(
                &tracker,
                foreground_key,
                audio.as_ref().map(|a| &a.sessions),
            )
        } else {
            background::InUse::default()
        };
        if policy.throttle && !update.restore_due && !throttled.is_empty() {
            let release = background::to_release(&throttled, &tracker, &used);
            let mut records = Vec::new();
            let mut released = Vec::new();
            for (key, why) in release {
                if let Some(t) = throttled.remove(&key) {
                    released.push(key);
                    if why == background::Release::InUse {
                        log_info!(
                            "session {session_id}: {} ({}) is in use; putting its changes back",
                            t.file_name,
                            key.pid
                        );
                    }
                    records.extend(t.records);
                }
            }
            // Released processes stay in `seen`, so they are left alone for
            // the rest of the session.
            if !records.is_empty() {
                let worker = shared.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    worker.release(session_id, &released, &records)
                })
                .await;
            }
        }
        if policy.any()
            && !update.restore_due
            && Instant::now() >= next_pass
            && let Some((_, report)) = report
        {
            // Without a known foreground nothing is applied: a process the
            // user is working in must never be throttled (ADR-024). A report
            // of 0 means no window or that the UI could not tell whose it
            // is, so it waits too, for the next report.
            let known = foreground_key.map(Foreground::Process);
            let room = background::MAX_THROTTLED.saturating_sub(throttled.len());
            if room == 0 && !cap_logged {
                cap_logged = true;
                log_info!(
                    "session {session_id}: {} processes are throttled, the most at a time; \
                     new ones are left alone until some exit, and one that inherited Below \
                     Normal is put back to Normal and left at it",
                    background::MAX_THROTTLED
                );
            }
            let mut candidates = background::candidates(
                &tracker,
                &seen,
                report.session_id,
                &used,
                &lock(&shared.lowered),
                background::filetime_now(),
            );
            // At the cap only heirs are looked at: they are put back to
            // Normal, not throttled.
            if room == 0 {
                candidates.retain(|c| c.heir);
            }
            // Without a recent audio report from the user's desktop session
            // nothing is applied either (ADR-021).
            let audio_now = audio
                .borrow_and_update()
                .as_ref()
                .and_then(|a| a.usable(report.session_id, Instant::now()).cloned());
            if known.is_some()
                && !candidates.is_empty()
                && audio_now.is_none()
                && !audio_wait_logged
            {
                audio_wait_logged = true;
                log_info!(
                    "session {session_id}: background policy waits for the UI's audio report"
                );
            }
            if let Some(known) = known
                && let Some(audio_now) = audio_now
                && !candidates.is_empty()
            {
                let pass = BackgroundPass {
                    session_id,
                    candidates,
                    tracker: tracker.clone(),
                    profiles: lock(&shared.games).profiles().clone(),
                    foreground: known,
                    foreground_changes: foreground.clone(),
                    audio: audio_now,
                    audio_changes: audio.clone(),
                    user_session: report.session_id,
                    room,
                    pacing: background::Pacing::DEFAULT,
                    policy,
                };
                let worker = shared.clone();
                // Journal writes and Windows calls block, so the pass runs
                // off the runtime thread. Candidates it did not reach, after
                // a foreground change, are looked at on the next turn.
                match tokio::task::spawn_blocking(move || worker.background_pass(&pass)).await {
                    Ok(Some(result)) => {
                        seen.extend(result.done);
                        throttled.extend(result.throttled);
                    }
                    // Tried again after a pause, not on every event.
                    _ => next_pass = Instant::now() + BACKGROUND_RETRY,
                }
            }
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

/// The keep-online list and the user's Windows session of a request that
/// blocks or previews the network. The client's session, read from the pipe
/// by the kernel, is the user's: only programs there are blocked.
fn network_request(
    client: Client,
    keep_online: &[String],
) -> Result<(KeepOnline, u32), RejectReason> {
    let keep = KeepOnline::with_names(keep_online).map_err(RejectReason::Invalid)?;
    let user_session = client.session_id.ok_or_else(|| {
        RejectReason::Invalid(
            "The service could not tell which Windows session you are signed in to, so it \
             cannot tell your programs from others'."
                .to_owned(),
        )
    })?;
    Ok((keep, user_session))
}

/// Puts back what inherited Below Normal from the processes in `lowered` and
/// that no record lists (ADR-033), after the journal's own restore: at Stop,
/// and when a service starts after one that did not stop its session.
fn sweep_heirs(
    journal: &mut Journal,
    session_id: u64,
    lowered: &mut background::Lowered,
    restorers: &[&dyn Restorer],
) -> RestoreSummary {
    let mut total = RestoreSummary::default();
    if lowered.is_empty() {
        return total;
    }
    // What a program that is back at Normal starts from now on has nothing
    // to inherit.
    lowered.end_all_but(&priority::unrestored(journal), background::filetime_now());
    for _ in 0..HEIR_ROUNDS {
        let Some(tracker) = snapshot_tracker(session_id) else {
            break;
        };
        let summary = background::put_back_heirs(journal, session_id, &tracker, lowered, restorers);
        if summary == RestoreSummary::default() {
            break;
        }
        total = total.plus(summary);
    }
    if total != RestoreSummary::default() {
        log_info!(
            "session {session_id}: put back {} process(es) that inherited Below Normal and no \
             pass had recorded; {} could not be put back",
            total.restored,
            total.remaining
        );
    }
    total
}

/// A tracker filled from a fresh process list, when the session has none.
/// Whether another program's rules override `blocker`'s block (GO-047).
/// Not knowing is logged and shown as not overridden: the check is a
/// warning, and a failed one says nothing either way.
fn overridden<R: network::Rules>(blocker: &mut Blocker<R>, session_id: u64) -> bool {
    blocker.overridden(session_id).unwrap_or_else(|problem| {
        log_warn!("session {session_id}: network: could not read other programs' rules: {problem}");
        false
    })
}

fn snapshot_tracker(session_id: u64) -> Option<ProcessTracker> {
    match sys::snapshot() {
        Ok(snapshot) => {
            let mut tracker = ProcessTracker::new();
            tracker.reconcile(snapshot);
            Some(tracker)
        }
        Err(err) => {
            log_warn!("session {session_id}: reading the process list failed: {err}");
            None
        }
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

/// Changed, skipped and failed, of the graphics preference changes.
fn gpu_counts(outcomes: &[ApplyOutcome]) -> (u32, u32, u32) {
    let mut counts = (0, 0, 0);
    for outcome in outcomes {
        match outcome {
            ApplyOutcome::Applied { .. } => counts.0 += 1,
            ApplyOutcome::Skipped(_) => counts.1 += 1,
            ApplyOutcome::Failed { .. } | ApplyOutcome::NeedsRestore { .. } => counts.2 += 1,
        }
    }
    counts
}

/// The full paths of the followed game's own running programs, as Windows
/// names them in the graphics settings (`C:\...\game.exe`).
fn game_paths(
    follower: &GameFollower,
    profiles: &[GameProfile],
    tracker: &ProcessTracker,
) -> Vec<String> {
    let Some(game) = follower.game().filter(|g| g.running) else {
        return Vec::new();
    };
    let Some(profile) = profiles.iter().find(|p| p.id == game.id) else {
        return Vec::new();
    };
    let mut paths: Vec<String> = tracker
        .iter()
        .filter(|p| {
            profile
                .executables
                .iter()
                .any(|e| e.eq_ignore_ascii_case(p.file_name()))
        })
        .filter_map(|p| gpu_pref::dos_path(&p.image))
        .collect();
    paths.sort();
    paths.dedup();
    paths
}

/// Brings the tracker up to date from a fresh process list, when there is
/// no ETW session. Quiet unless the list cannot be read.
fn poll_processes(tracker: &mut ProcessTracker, session_id: u64) {
    if let Err(err) = sys::snapshot().map(|snapshot| tracker.reconcile(snapshot)) {
        log_warn!("session {session_id}: reading the process list failed: {err}");
    }
}

/// The power-plan outcome as a module report.
fn power_report(outcome: &ApplyOutcome) -> ModuleReport {
    outcome_report(ModuleId::PowerScheme, outcome)
}

/// Several outcomes of one module as one report.
fn outcomes_report(module: ModuleId, outcomes: &[ApplyOutcome]) -> ModuleReport {
    let mut counts = (0, 0, 0);
    for outcome in outcomes {
        match outcome {
            ApplyOutcome::Applied { .. } => counts.0 += 1,
            ApplyOutcome::Skipped(_) => counts.1 += 1,
            ApplyOutcome::Failed { .. } | ApplyOutcome::NeedsRestore { .. } => counts.2 += 1,
        }
    }
    ModuleReport::from_counts(module, counts.0, counts.1, counts.2)
}

/// The outcome of one machine-wide change as a module report.
fn outcome_report(module: ModuleId, outcome: &ApplyOutcome) -> ModuleReport {
    let (changed, skipped, failed) = match outcome {
        ApplyOutcome::Applied { .. } => (1, 0, 0),
        ApplyOutcome::Skipped(_) => (0, 1, 0),
        ApplyOutcome::Failed { .. } | ApplyOutcome::NeedsRestore { .. } => (0, 0, 1),
    };
    ModuleReport::from_counts(module, changed, skipped, failed)
}

/// What a restore did, for the status. `None` when it had nothing to do.
fn restore_report(summary: &RestoreSummary) -> Option<RestoreReport> {
    let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
    let report = RestoreReport {
        restored: count(summary.restored),
        not_restorable: count(summary.not_restorable),
        remaining: count(summary.remaining),
    };
    (!report.is_empty()).then_some(report)
}

/// The report of a restore that follows one which left changes behind: a
/// retry only does what the first pass left, so the first pass's counts are
/// added and the user sees the whole session's total. A report that left
/// nothing behind starts afresh.
fn after_retry(
    earlier: Option<RestoreReport>,
    now: Option<RestoreReport>,
) -> Option<RestoreReport> {
    match (earlier.filter(|e| e.remaining > 0), now) {
        (Some(e), Some(n)) => Some(RestoreReport {
            restored: e.restored.saturating_add(n.restored),
            not_restorable: e.not_restorable.saturating_add(n.not_restorable),
            remaining: n.remaining,
        }),
        (Some(e), None) => Some(RestoreReport { remaining: 0, ..e }),
        (None, now) => now,
    }
}

/// Everything left is a record no restorer here knows, so retrying cannot
/// help. With a failure among them, Restore may still undo some.
fn only_unrestorable_left(summary: &RestoreSummary) -> bool {
    summary.unknown > 0 && summary.unknown == summary.remaining
}

/// The restorers of every operation a module can perform, one
/// `operation::OperationRestorer` each, so recovery can undo any record
/// without the module being active (ADR-020). Each module adds its own here
/// when it lands.
pub fn restorers() -> Vec<Box<dyn Restorer>> {
    vec![
        Box::new(OperationRestorer(ProcessPriority)),
        Box::new(OperationRestorer(ProcessEcoQos)),
        Box::new(OperationRestorer(PowerScheme)),
        Box::new(OperationRestorer(WindowsUpdatePause)),
        Box::new(OperationRestorer(NagleOff)),
        Box::new(OperationRestorer(PlanValue(Setting::WifiPower))),
        Box::new(OperationRestorer(PlanValue(Setting::DiskTimeout))),
        Box::new(OperationRestorer(PlanValue(Setting::EnergyPreference))),
        Box::new(OperationRestorer(WifiScan(wifi_scan::System))),
        Box::new(OperationRestorer(GpuPreference)),
    ]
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
    // Network rules end with the WFP session that added them, so none should
    // be here. One that is belongs to another running copy of the service.
    match network_engine::wfp::inventory() {
        Ok(inventory) if !inventory.is_empty() => log_warn!(
            "WFP lists {} network rule(s) of this product from another running copy",
            inventory.filters.len()
        ),
        Ok(_) => {}
        Err(err) => log_warn!("could not list this product's network rules: {err}"),
    }
    let mut issues = BTreeSet::new();
    if config.data_dir.is_none() {
        issues.insert(ServiceIssue::DataFolderUnavailable);
    }
    let (games, games_issue) = GameStore::open(config.data_dir.as_deref());
    issues.extend(games_issue);
    log_info!("{} games in the game list", games.summaries().len());
    let journal_dir = config.data_dir.as_deref().and_then(|dir| {
        data_dir::prepare_private(&dir.join(journal::DIR_NAME))
            .inspect_err(|err| log_error!("recovery journal folder unusable: {err}"))
            .ok()
    });
    let journal = Journal::open(journal_dir.as_deref());
    let shared = Arc::new(Shared::new(
        os_supported,
        Some(config.trace_session),
        games,
        journal,
        restorers(),
        issues,
    ));

    let mut security = SecurityDescriptor::from_sddl(PIPE_SDDL).map_err(io::Error::other)?;
    let mut server = create_instance(&mut security, true).inspect_err(|err| {
        log_error!("cannot create pipe {PIPE_NAME}: {err}");
    })?;

    let mut next_client_id = 1u64;
    while !*shutdown.borrow() {
        tokio::select! {
            connected = server.connect() => {
                let next = create_instance(&mut security, false)?;
                let pipe = std::mem::replace(&mut server, next);
                match connected {
                    Ok(()) => {
                        let client = Client {
                            id: next_client_id,
                            session_id: client_session(&pipe),
                            pid: client_pid(&pipe),
                        };
                        next_client_id += 1;
                        tokio::spawn(handle_client(pipe, client, shared.clone(), shutdown.clone()));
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
                // Accepted also covers a restore that left changes behind.
                if shared.lock().machine.state() == SessionState::Idle {
                    log_info!("active session restored before stopping");
                } else {
                    log_error!(
                        "changes remain in the recovery journal; \
                         they are restored when the service next starts"
                    );
                }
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

/// The process at the other end of the pipe.
fn client_pid(pipe: &NamedPipeServer) -> Option<u32> {
    use std::os::windows::io::AsRawHandle;
    let mut pid = 0u32;
    // SAFETY: a valid, connected pipe handle; writes one u32.
    unsafe { GetNamedPipeClientProcessId(HANDLE(pipe.as_raw_handle()), &mut pid) }
        .ok()
        .map(|()| pid)
}

/// The Windows session of the process at the other end of the pipe.
fn client_session(pipe: &NamedPipeServer) -> Option<u32> {
    use std::os::windows::io::AsRawHandle;
    let mut session = 0u32;
    // SAFETY: a valid, connected pipe handle; writes one u32.
    unsafe { GetNamedPipeClientSessionId(HANDLE(pipe.as_raw_handle()), &mut session) }
        .ok()
        .map(|()| session)
}

async fn handle_client(
    pipe: NamedPipeServer,
    client: Client,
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
                // Requests can block (ETW, file writes, the modules), so they
                // run off the runtime thread that serves every client.
                let mut handler = {
                    let (shared, request) = (shared.clone(), request.clone());
                    tokio::task::spawn_blocking(move || shared.handle(&request, client))
                };
                // Status changes made while the request runs, such as
                // Preparing and Restoring, reach this client as they happen,
                // so its UI shows them until the request is done (GO-037).
                let handled = loop {
                    tokio::select! {
                        handled = &mut handler => break handled,
                        changed = status_rx.changed(), if connected => {
                            if changed.is_err() {
                                connected = false;
                                continue;
                            }
                            let status = status_rx.borrow_and_update().clone();
                            connected = frame::write(&mut writer, &ServerMessage::status(status))
                                .await
                                .is_ok();
                        }
                    }
                };
                if !connected {
                    break;
                }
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
    shared.client_gone(client);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::journal::{ErrorInfo, NewRecord, Record, RestoreResult, Status};
    use crate::operation::{self, Operation};
    use crate::power::ActiveScheme;
    use crate::power::testing::TempScheme;
    use crate::process_target::testing::{Family, Sleeper};
    use game_detection::ProcessInfo;
    use optimizer_core::protocol::ModuleId;
    use std::path::Path;
    use std::sync::atomic::{AtomicBool, Ordering};
    use windows::Win32::System::Threading::{
        BELOW_NORMAL_PRIORITY_CLASS, GetPriorityClass, NORMAL_PRIORITY_CLASS, SetPriorityClass,
    };

    const CLIENT: Client = Client {
        id: 1,
        session_id: Some(1),
        pid: None,
    };

    impl Shared {
        fn handle_test(self: &Arc<Self>, request: &Request) -> Outcome {
            self.handle(request, CLIENT)
        }
    }

    #[test]
    fn foreground_reports_need_a_traced_session_and_a_known_client_session() {
        let s = shared(true);
        let report = Command::ReportForeground {
            pid: 10,
            create_time: 100,
        };
        // No session.
        assert_eq!(s.handle_test(&request(report.clone())), Outcome::NoChange);
        // A session without process tracing (as when ETW is unavailable).
        s.handle_test(&request(start()));
        assert_eq!(s.handle_test(&request(report.clone())), Outcome::NoChange);
        // A client whose Windows session could not be read.
        let unknown = Client {
            id: 2,
            session_id: None,
            pid: None,
        };
        assert_eq!(s.handle(&request(report), unknown), Outcome::NoChange);
        s.client_gone(unknown);
        assert_eq!(s.lock().machine.state(), SessionState::Active);
    }

    #[test]
    fn audio_reports_need_a_traced_session_and_a_bounded_list() {
        let s = shared(true);
        let one = AudioUse {
            pid: 10,
            playing: true,
        };
        let report = Command::ReportAudio {
            sessions: vec![one],
        };
        assert_eq!(s.handle_test(&request(report.clone())), Outcome::NoChange);
        s.handle_test(&request(start()));
        assert_eq!(s.handle_test(&request(report)), Outcome::NoChange);
        let too_long = Command::ReportAudio {
            sessions: vec![one; MAX_AUDIO_SESSIONS + 1],
        };
        assert!(matches!(
            s.handle_test(&request(too_long)),
            Outcome::Rejected(RejectReason::Invalid(_))
        ));
        assert_eq!(s.lock().machine.state(), SessionState::Active);
    }

    #[test]
    fn only_a_recent_audio_report_from_the_users_session_is_used() {
        let now = Instant::now();
        let mut sessions = AudioSessions::default();
        sessions.insert(10, AudioState::Active);
        let report = AudioReport {
            client: 1,
            windows_session: 1,
            at: now,
            sessions: sessions.clone(),
        };
        assert_eq!(report.usable(1, now), Some(&sessions));
        assert_eq!(
            report.usable(1, now + AUDIO_REPORT_MAX_AGE),
            Some(&sessions)
        );
        // Too old: the UI stopped reporting.
        let late = now + AUDIO_REPORT_MAX_AGE + Duration::from_millis(1);
        assert_eq!(report.usable(1, late), None);
        // From another desktop session than the foreground's.
        assert_eq!(report.usable(2, now), None);
    }

    /// A folder that does not exist, so nothing can be saved in it.
    const NO_SUCH_FOLDER: &str = r"C:\go-server-test-no-such-folder";

    /// A usable journal that has never recorded anything: its folder does not
    /// exist, which `Journal::open` treats as an empty journal.
    fn empty_journal() -> Journal {
        Journal::open(Some(Path::new(NO_SUCH_FOLDER)))
    }

    fn shared(os_supported: bool) -> Arc<Shared> {
        let (games, _) = GameStore::open(None);
        Arc::new(Shared::new(
            os_supported,
            None,
            games,
            empty_journal(),
            Vec::new(),
            BTreeSet::new(),
        ))
    }

    fn shared_with(journal: Journal, restorers: Vec<Box<dyn Restorer>>) -> Arc<Shared> {
        let (games, _) = GameStore::open(None);
        Arc::new(Shared::new(
            true,
            None,
            games,
            journal,
            restorers,
            BTreeSet::new(),
        ))
    }

    fn journal_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("go-server-journal-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn change(session_id: u64) -> NewRecord {
        NewRecord {
            session_id,
            module: ModuleId::PowerScheme,
            operation: "set_text".into(),
            target: serde_json::json!({}),
            original: serde_json::json!({"text": "original"}),
            desired: serde_json::json!({"text": "changed"}),
        }
    }

    /// Restores when `works` is true, and fails like a busy target otherwise.
    struct Flaky(Arc<AtomicBool>);

    impl Restorer for Flaky {
        fn handles(&self, record: &Record) -> bool {
            record.operation == "set_text"
        }

        fn restore(&self, _record: &Record) -> RestoreResult {
            if self.0.load(Ordering::SeqCst) {
                RestoreResult::Restored
            } else {
                RestoreResult::Failed(ErrorInfo::new(Some(32), "in use"))
            }
        }
    }

    #[test]
    fn no_session_starts_without_a_usable_journal() {
        let (games, _) = GameStore::open(None);
        let s = Arc::new(Shared::new(
            true,
            None,
            games,
            Journal::open(None),
            Vec::new(),
            BTreeSet::new(),
        ));
        assert_eq!(
            s.status_tx.borrow().issues,
            vec![ServiceIssue::JournalUnavailable]
        );
        assert_eq!(
            s.handle_test(&request(start())),
            Outcome::Rejected(RejectReason::JournalUnavailable)
        );
        assert_eq!(s.lock().machine.state(), SessionState::Idle);
    }

    #[test]
    fn session_numbers_continue_after_a_restart() {
        let dir = journal_dir("numbers");
        let mut journal = Journal::open(Some(&dir));
        let id = journal.begin(change(7)).unwrap();
        journal.mark_applied(id).unwrap();
        journal.mark_restored(id).unwrap();

        let s = shared_with(Journal::open(Some(&dir)), Vec::new());
        assert_eq!(s.handle_test(&request(start())), Outcome::Accepted);
        assert_eq!(s.lock().machine.session_id(), Some(8));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn changes_left_by_a_crash_are_restored_before_the_service_serves() {
        let dir = journal_dir("recovered");
        let mut journal = Journal::open(Some(&dir));
        journal.begin(change(4)).unwrap();

        let works = Arc::new(AtomicBool::new(true));
        let s = shared_with(Journal::open(Some(&dir)), vec![Box::new(Flaky(works))]);
        assert_eq!(s.lock().machine.state(), SessionState::Idle);
        assert_eq!(lock(&s.journal).incomplete().count(), 0);
        assert_eq!(
            lock(&s.journal).records()[0].status,
            crate::journal::Status::Restored
        );
        // The status says what recovery put back (GO-065) until a session
        // starts.
        assert_eq!(
            s.status_tx.borrow().restore,
            Some(RestoreReport {
                restored: 1,
                not_restorable: 0,
                remaining: 0,
            })
        );
        assert_eq!(s.handle_test(&request(start())), Outcome::Accepted);
        assert_eq!(s.lock().machine.session_id(), Some(5));
        assert_eq!(s.status_tx.borrow().restore, None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_failed_recovery_needs_attention_and_stop_retries_it() {
        let dir = journal_dir("retry");
        let mut journal = Journal::open(Some(&dir));
        journal.begin(change(9)).unwrap();

        let works = Arc::new(AtomicBool::new(false));
        let s = shared_with(
            Journal::open(Some(&dir)),
            vec![Box::new(Flaky(works.clone()))],
        );
        // Not restorable yet: the service starts, but asks for attention and
        // refuses a new session.
        assert_eq!(s.lock().machine.state(), SessionState::AttentionRequired);
        assert_eq!(s.lock().machine.session_id(), Some(9));
        assert_eq!(s.status_tx.borrow().state, SessionState::AttentionRequired);
        assert_eq!(
            s.handle_test(&request(start())),
            Outcome::Rejected(RejectReason::Busy)
        );

        // Restore while it still fails: stays in AttentionRequired.
        assert_eq!(
            s.handle_test(&request(Command::StopSession)),
            Outcome::Accepted
        );
        assert_eq!(s.lock().machine.state(), SessionState::AttentionRequired);
        // The status says how much is still not put back, though the
        // session's modules are gone.
        assert_eq!(
            s.status_tx.borrow().restore,
            Some(RestoreReport {
                restored: 0,
                not_restorable: 0,
                remaining: 1,
            })
        );

        // The target is free now: Restore succeeds and sessions can start,
        // with a number above the old one.
        works.store(true, Ordering::SeqCst);
        assert_eq!(
            s.handle_test(&request(Command::StopSession)),
            Outcome::Accepted
        );
        assert_eq!(s.lock().machine.state(), SessionState::Idle);
        assert_eq!(
            s.status_tx.borrow().restore,
            Some(RestoreReport {
                restored: 1,
                not_restorable: 0,
                remaining: 0,
            })
        );
        assert_eq!(s.handle_test(&request(start())), Outcome::Accepted);
        assert_eq!(s.lock().machine.session_id(), Some(10));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_record_this_version_cannot_restore_is_kept_and_reported() {
        let dir = journal_dir("unknown");
        let mut journal = Journal::open(Some(&dir));
        journal.begin(change(2)).unwrap();

        let s = shared_with(Journal::open(Some(&dir)), Vec::new());
        assert_eq!(s.lock().machine.state(), SessionState::AttentionRequired);
        // Retrying cannot help, and the UI is told so, unlike a failure
        // that a retry may fix.
        assert!(
            s.status_tx
                .borrow()
                .issues
                .contains(&ServiceIssue::UnrestorableChanges)
        );
        s.handle_test(&request(Command::StopSession));
        assert_eq!(s.lock().machine.state(), SessionState::AttentionRequired);
        assert_eq!(
            lock(&s.journal).incomplete().count(),
            1,
            "the record is not dropped"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_failure_that_a_retry_may_fix_is_not_reported_as_unrestorable() {
        let dir = journal_dir("retryable");
        let mut journal = Journal::open(Some(&dir));
        journal.begin(change(3)).unwrap();
        // Alongside one that nobody here can undo: a retry still helps the
        // first, so the UI must keep offering it.
        let mut unknown = change(3);
        unknown.operation = "unknown_here".into();
        journal.begin(unknown).unwrap();
        let works = Arc::new(AtomicBool::new(false));
        let s = shared_with(Journal::open(Some(&dir)), vec![Box::new(Flaky(works))]);
        assert_eq!(s.lock().machine.state(), SessionState::AttentionRequired);
        assert!(s.status_tx.borrow().issues.is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Start takes the journal only for the power plan (ADR-025), which
    /// this test leaves off. Waiting there is fine: a restore holds the
    /// journal only while Restoring, when Start answers Busy, or at startup
    /// before clients are served.
    #[test]
    fn a_start_without_the_power_plan_does_not_take_the_journal() {
        let s = shared(true);
        let guard = lock(&s.journal);
        let (done, answer) = std::sync::mpsc::channel();
        let worker = {
            let s = s.clone();
            std::thread::spawn(move || {
                let _ = done.send(s.handle_test(&request(start())));
            })
        };
        let outcome = answer.recv_timeout(Duration::from_secs(5));
        drop(guard);
        worker.join().unwrap();
        assert_eq!(outcome, Ok(Outcome::Accepted));
    }

    fn request(command: Command) -> Request {
        Request::new(1, command)
    }

    fn start() -> Command {
        Command::StartSession {
            throttle_background: false,
            high_performance_power: false,
            block_network: false,
            keep_online: Vec::new(),
            hold_updates: false,
            disable_nagle: false,
            wifi_max_performance: false,
            gpu_high_performance: false,
            keep_disks_spinning: false,
            trim_background_memory: false,
        }
    }

    fn start_blocking(keep_online: &[&str]) -> Command {
        Command::StartSession {
            throttle_background: false,
            high_performance_power: false,
            block_network: true,
            keep_online: keep_online.iter().map(|s| (*s).to_owned()).collect(),
            hold_updates: false,
            disable_nagle: false,
            wifi_max_performance: false,
            gpu_high_performance: false,
            keep_disks_spinning: false,
            trim_background_memory: false,
        }
    }

    /// What the fake network rules were asked to do.
    #[derive(Default)]
    struct NetLog {
        opened: u32,
        blocked: Vec<String>,
        released: u32,
        /// Opening fails with this.
        refuse: Option<network_engine::session::Problem>,
        /// Release reports rules left.
        leave: bool,
        /// Windows no longer lists any rule, as after its engine restarted.
        gone: bool,
        /// Another program has a hard Permit for every program, weighed
        /// before the block.
        overridden: bool,
    }

    struct FakeRules(Arc<Mutex<NetLog>>);

    impl network::Rules for FakeRules {
        type Rule = windows::core::GUID;

        fn block(&mut self, image: &str) -> Result<Vec<Self::Rule>, String> {
            lock(&self.0).blocked.push(image.to_owned());
            Ok(vec![windows::core::GUID::zeroed()])
        }

        fn unblock(&mut self, _rules: &[Self::Rule]) -> Result<(), String> {
            Ok(())
        }

        fn listed(&mut self) -> Result<Vec<Self::Rule>, network_engine::session::Problem> {
            Ok(if lock(&self.0).gone {
                Vec::new()
            } else {
                vec![windows::core::GUID::zeroed()]
            })
        }

        fn release(&mut self) -> Release {
            let mut log = lock(&self.0);
            log.released += 1;
            if log.leave {
                Release::Left(network_engine::wfp::Inventory {
                    registration: network_engine::wfp::Registration {
                        provider: true,
                        sublayer: false,
                    },
                    filters: Vec::new(),
                })
            } else {
                Release::Released
            }
        }

        fn contenders(
            &mut self,
        ) -> Result<Vec<network_engine::wfp::Contender>, network_engine::session::Problem> {
            let overridden = lock(&self.0).overridden;
            Ok(overridden
                .then(|| network_engine::wfp::Contender {
                    provider: Some("Other Firewall".into()),
                    name: "allow all".into(),
                    layer: network_engine::wfp::Layer::ConnectV4,
                    kind: network_engine::wfp::ContenderKind::HardPermit,
                    apps: Vec::new(),
                })
                .into_iter()
                .collect())
        }
    }

    fn shared_with_network() -> (Arc<Shared>, Arc<Mutex<NetLog>>) {
        let (games, _) = GameStore::open(None);
        let mut s = Shared::new(
            true,
            None,
            games,
            empty_journal(),
            Vec::new(),
            BTreeSet::new(),
        );
        let log = Arc::new(Mutex::new(NetLog::default()));
        let opened = log.clone();
        s.open_network = Box::new(move || {
            let mut l = lock(&opened);
            if let Some(problem) = l.refuse.clone() {
                return Err(problem);
            }
            l.opened += 1;
            Ok(Box::new(FakeRules(opened.clone())) as SessionRules)
        });
        (Arc::new(s), log)
    }

    #[test]
    fn a_session_that_blocks_the_network_releases_it_at_stop() {
        let (s, log) = shared_with_network();
        assert_eq!(
            s.handle_test(&request(start_blocking(&[]))),
            Outcome::Accepted
        );
        let status = s.status_tx.borrow().clone();
        let report = status
            .modules
            .iter()
            .find(|m| m.module == ModuleId::NetworkBlocklist)
            .expect("a network report");
        assert_eq!(report.failed, 0);
        assert!(!status.network.expect("a network status").released);
        assert_eq!(lock(&log).opened, 1);
        // Only native paths of this PC's programs are named.
        let other: Vec<String> = lock(&log)
            .blocked
            .iter()
            .filter(|i| !i.starts_with(r"\Device\"))
            .cloned()
            .collect();
        assert!(other.is_empty(), "not native paths: {other:?}");

        assert_eq!(
            s.handle_test(&request(Command::StopSession)),
            Outcome::Accepted
        );
        assert_eq!(lock(&log).released, 1);
        let status = s.status_tx.borrow().clone();
        assert!(status.network.is_none());
        assert!(status.modules.is_empty());
        assert!(status.issues.is_empty());
    }

    #[test]
    fn the_network_can_be_released_during_the_session_and_stop_does_not_repeat_it() {
        let (s, log) = shared_with_network();
        assert_eq!(
            s.handle_test(&request(Command::ReleaseNetwork)),
            Outcome::NoChange
        );
        s.handle_test(&request(start_blocking(&[])));
        assert_eq!(
            s.handle_test(&request(Command::ReleaseNetwork)),
            Outcome::Accepted
        );
        assert!(s.status_tx.borrow().network.as_ref().unwrap().released);
        assert_eq!(
            s.handle_test(&request(Command::ReleaseNetwork)),
            Outcome::NoChange
        );
        s.handle_test(&request(Command::StopSession));
        assert_eq!(lock(&log).released, 1);
    }

    #[test]
    fn rules_left_after_a_release_are_reported() {
        let (s, log) = shared_with_network();
        lock(&log).leave = true;
        s.handle_test(&request(start_blocking(&[])));
        s.handle_test(&request(Command::StopSession));
        assert!(
            s.status_tx
                .borrow()
                .issues
                .contains(&ServiceIssue::NetworkRulesLeft)
        );
        // A clean release later clears it.
        lock(&log).leave = false;
        s.handle_test(&request(start_blocking(&[])));
        s.handle_test(&request(Command::StopSession));
        assert!(s.status_tx.borrow().issues.is_empty());
    }

    #[test]
    fn a_network_block_that_cannot_start_is_a_failed_module_not_a_failed_session() {
        let (s, log) = shared_with_network();
        lock(&log).refuse = Some(network_engine::session::Problem::AccessDenied);
        assert_eq!(
            s.handle_test(&request(start_blocking(&[]))),
            Outcome::Accepted
        );
        let status = s.status_tx.borrow().clone();
        assert_eq!(status.state, SessionState::Active);
        assert!(status.network.is_none());
        assert_eq!(
            status.modules,
            [ModuleReport::from_counts(
                ModuleId::NetworkBlocklist,
                0,
                0,
                1
            )]
        );
    }

    #[test]
    fn network_requests_are_checked_before_anything_starts() {
        let (s, log) = shared_with_network();
        let bad = s.handle_test(&request(start_blocking(&[r"C:\Apps\brave.exe"])));
        assert!(matches!(bad, Outcome::Rejected(RejectReason::Invalid(_))));
        assert_eq!(s.lock().machine.state(), SessionState::Idle);
        assert_eq!(lock(&log).opened, 0);
        // A client whose Windows session is unknown cannot ask for a block.
        let unknown = Client {
            id: 2,
            session_id: None,
            pid: None,
        };
        assert!(matches!(
            s.handle(&request(start_blocking(&[])), unknown),
            Outcome::Rejected(RejectReason::Invalid(_))
        ));
        let keep = Command::KeepOnline {
            executable: "../code.exe".into(),
        };
        assert!(matches!(
            s.handle_test(&request(keep)),
            Outcome::Rejected(RejectReason::Invalid(_))
        ));
        let keep = Command::KeepOnline {
            executable: "code.exe".into(),
        };
        // Without a network block there is nothing to lift.
        assert_eq!(s.handle_test(&request(keep.clone())), Outcome::NoChange);
        s.handle_test(&request(start_blocking(&[])));
        assert_eq!(s.handle_test(&request(keep.clone())), Outcome::Accepted);
        assert_eq!(s.handle_test(&request(keep)), Outcome::NoChange);
    }

    #[test]
    fn another_programs_rules_that_override_the_block_are_reported_until_gone() {
        let (s, log) = shared_with_network();
        // Only a block with something blocked can be overridden, so one
        // program is blocked by hand.
        lock(&log).overridden = true;
        s.handle_test(&request(start_blocking(&[])));
        let id = s.lock().machine.session_id().unwrap();
        let updater = r"\Device\HarddiskVolume3\Tools\updater.exe".to_owned();
        lock(&s.network)
            .as_mut()
            .unwrap()
            .blocker
            .block_images(id, std::slice::from_ref(&updater));
        s.check_network(id);
        let overridden = || {
            s.status_tx
                .borrow()
                .issues
                .contains(&ServiceIssue::NetworkRulesOverridden)
        };
        assert!(overridden());
        // Gone when the other program's rule is.
        lock(&log).overridden = false;
        s.check_network(id);
        assert!(!overridden());
        lock(&log).overridden = true;
        s.check_network(id);
        assert!(overridden());
        // Stop clears it, and the other program's rule is never touched:
        // the fake has no way to remove it.
        s.handle_test(&request(Command::StopSession));
        assert!(!overridden());
    }

    #[test]
    fn rules_windows_no_longer_lists_are_reported_and_not_applied_again() {
        let (s, log) = shared_with_network();
        s.handle_test(&request(start_blocking(&[])));
        let id = s.lock().machine.session_id().unwrap();
        // One rule at least, whatever runs on this PC.
        let updater = r"\Device\HarddiskVolume3\Tools\updater.exe".to_owned();
        lock(&s.network)
            .as_mut()
            .unwrap()
            .blocker
            .block_images(id, std::slice::from_ref(&updater));
        s.check_network(id);
        assert!(s.status_tx.borrow().issues.is_empty());
        assert_eq!(lock(&log).released, 0);

        lock(&log).gone = true;
        s.check_network(id);
        let status = s.status_tx.borrow().clone();
        assert_eq!(status.state, SessionState::Active);
        assert_eq!(status.issues, [ServiceIssue::NetworkRulesLost]);
        let network = status.network.expect("a network status");
        assert!(network.released && network.blocked.is_empty());

        // Nothing is blocked again, and the block is given up once.
        let blocked = lock(&log).blocked.len();
        let tracker = snapshot_tracker(id).unwrap();
        s.update_network(id, &tracker, &ProfileSet::default());
        s.check_network(id);
        assert_eq!(lock(&log).blocked.len(), blocked);
        assert_eq!(lock(&log).released, 1);

        s.handle_test(&request(Command::StopSession));
        assert!(s.status_tx.borrow().issues.is_empty());
        assert_eq!(lock(&log).released, 1);
    }

    /// A client in this test's own Windows session, where the programs it
    /// starts run: only that session's programs are blocked.
    fn own_client() -> Client {
        let session_id = sys::snapshot()
            .unwrap()
            .into_iter()
            .find(|p| p.key.pid == std::process::id())
            .and_then(|p| p.session_id);
        Client {
            id: 1,
            session_id,
            pid: Some(std::process::id()),
        }
    }

    #[test]
    fn start_blocks_a_running_program_unless_it_is_kept_online() {
        let program = Sleeper::start("srv-net-start");
        let image = program.info().image;
        let client = own_client();
        let (s, log) = shared_with_network();
        assert_eq!(
            s.handle(&request(start_blocking(&[])), client),
            Outcome::Accepted
        );
        assert!(lock(&log).blocked.contains(&image), "{image} not blocked");
        let network = s.status_tx.borrow().network.clone().unwrap();
        assert!(network.blocked.contains(&program.name), "{network:?}");
        s.handle(&request(Command::StopSession), client);

        lock(&log).blocked.clear();
        // In any case, as the user may type it.
        let keep = program.name.to_uppercase();
        assert_eq!(
            s.handle(&request(start_blocking(&[keep.as_str()])), client),
            Outcome::Accepted
        );
        assert_eq!(lock(&log).opened, 2, "the second block did not start");
        assert!(!lock(&log).blocked.contains(&image), "{image} blocked");
    }

    /// GO-039: holding updates without the network block cuts off the
    /// updaters, by name, and nothing else.
    #[test]
    fn holding_updates_alone_blocks_only_updaters_and_stop_releases_them_once() {
        // Nothing can be recorded there, so the Windows Update pause of this
        // Start is not written to this PC.
        assert!(!Path::new(NO_SUCH_FOLDER).exists());
        let plain = Sleeper::start("srv-hold-plain");
        let updater = Sleeper::start_as("updater.exe");
        let (plain_image, updater_image) = (plain.info().image, updater.info().image);
        let client = own_client();
        let (s, log) = shared_with_network();
        let hold = Command::StartSession {
            throttle_background: false,
            high_performance_power: false,
            block_network: false,
            keep_online: Vec::new(),
            hold_updates: true,
            disable_nagle: false,
            wifi_max_performance: false,
            gpu_high_performance: false,
            keep_disks_spinning: false,
            trim_background_memory: false,
        };
        assert_eq!(s.handle(&request(hold), client), Outcome::Accepted);
        let blocked = lock(&log).blocked.clone();
        assert!(blocked.contains(&updater_image), "{blocked:?}");
        assert!(!blocked.contains(&plain_image), "{blocked:?}");
        // Nor anything else that runs here: every rule names an updater.
        let others: Vec<&String> = blocked
            .iter()
            .filter(|image| {
                let file = image.rsplit('\\').next().unwrap_or_default();
                process_engine::network::updater(file).is_none()
            })
            .collect();
        assert!(others.is_empty(), "not updaters: {others:?}");
        // The updater services this PC has are cut off before they run.
        for service in network::updater_services() {
            assert!(
                blocked.iter().any(|b| b.eq_ignore_ascii_case(&service)),
                "{service} not blocked"
            );
        }

        assert_eq!(
            s.handle_test(&request(Command::StopSession)),
            Outcome::Accepted
        );
        assert_eq!(lock(&log).released, 1);
        assert_eq!(
            s.handle_test(&request(Command::StopSession)),
            Outcome::NoChange
        );
        assert_eq!(lock(&log).released, 1);
    }

    /// Waits until `done`, letting the runtime's tasks run meanwhile.
    async fn wait_until(what: &str, done: impl Fn() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(15);
        while !done() {
            assert!(Instant::now() < deadline, "{what}");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// GO-044: a program that starts during the session loses the internet
    /// from the follow task, and that task's own check finds rules Windows no
    /// longer lists. Without administrator rights the task reads the process
    /// list; with them it traces.
    #[tokio::test]
    async fn the_follow_task_blocks_a_program_started_later_and_finds_lost_rules() {
        let client = own_client();
        let (mut s, log) = shared_with_network();
        let shared = Arc::get_mut(&mut s).unwrap();
        shared.trace_session = Some("GameOptimizerServerTest");
        shared.network_check_interval = Duration::from_secs(1);
        assert_eq!(
            s.handle(&request(start_blocking(&[])), client),
            Outcome::Accepted
        );

        // Started after Start blocked what ran.
        let late = Sleeper::start("srv-net-late");
        let image = late.info().image;
        wait_until("the new program is not blocked and listed", || {
            lock(&log).blocked.contains(&image)
                && s.status_tx
                    .borrow()
                    .network
                    .as_ref()
                    .is_some_and(|n| n.blocked.contains(&late.name))
        })
        .await;

        // As after a restart of the Base Filtering Engine.
        lock(&log).gone = true;
        wait_until("the lost rules are not reported", || {
            s.status_tx
                .borrow()
                .issues
                .contains(&ServiceIssue::NetworkRulesLost)
        })
        .await;
        assert!(s.status_tx.borrow().network.as_ref().unwrap().released);
        assert_eq!(lock(&log).released, 1);
        s.handle(&request(Command::StopSession), client);
    }

    /// The power plan that is active now.
    fn active_plan() -> power::Scheme {
        PowerScheme.read(&ActiveScheme {}).unwrap()
    }

    /// Switches to `plan` with the operation and record that Start uses for
    /// High performance, which a PC may not have.
    fn switch_plan(journal: &mut Journal, session_id: u64, plan: power::Scheme) {
        let outcome = operation::apply(journal, session_id, &PowerScheme, &ActiveScheme {}, &plan);
        assert!(
            matches!(outcome, ApplyOutcome::Applied { .. }),
            "{outcome:?}"
        );
        assert_eq!(active_plan(), plan);
    }

    #[test]
    fn stop_puts_the_users_power_plan_back() {
        let temp = TempScheme::new();
        let dir = journal_dir("power-stop");
        let s = shared_with(Journal::open(Some(&dir)), restorers());
        assert_eq!(s.handle_test(&request(start())), Outcome::Accepted);
        let id = s.lock().machine.session_id().unwrap();
        switch_plan(&mut lock(&s.journal), id, temp.scheme);

        assert_eq!(
            s.handle_test(&request(Command::StopSession)),
            Outcome::Accepted
        );
        assert_eq!(active_plan(), temp.original);
        assert_eq!(s.lock().machine.state(), SessionState::Idle);
        assert_eq!(lock(&s.journal).incomplete().count(), 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_service_that_starts_again_puts_the_users_power_plan_back() {
        let temp = TempScheme::new();
        let dir = journal_dir("power-restart");
        // Switched by a session whose service then died.
        switch_plan(&mut Journal::open(Some(&dir)), 4, temp.scheme);

        let s = shared_with(Journal::open(Some(&dir)), restorers());
        assert_eq!(active_plan(), temp.original);
        assert_eq!(s.lock().machine.state(), SessionState::Idle);
        assert_eq!(lock(&s.journal).incomplete().count(), 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// M3: every change a module journals has exactly one restorer, registered
    /// whether the module is active or not (ADR-020).
    #[test]
    fn every_journaled_change_has_exactly_one_restorer() {
        // The names as they are in journals on users' disks. The network block
        // journals nothing: its rules end with the WFP session.
        let journaled = [
            (ModuleId::ProcessPriority, "set_priority_class"),
            (ModuleId::ProcessEcoqos, "set_execution_speed"),
            (ModuleId::PowerScheme, "set_active_scheme"),
            (ModuleId::WindowsUpdate, "pause_windows_update"),
            (ModuleId::Nagle, "set_tcp_no_delay"),
            (ModuleId::WifiPower, "set_wifi_power_ac"),
            (ModuleId::WifiPower, "set_wifi_scan"),
            (ModuleId::PowerScheme, "set_energy_preference_ac"),
            (ModuleId::DiskSleep, "set_disk_timeout_ac"),
            (ModuleId::GpuPreference, "set_gpu_preference"),
        ];
        let dir = journal_dir("restorers");
        let mut journal = Journal::open(Some(&dir));
        for (module, name) in journaled {
            let record = NewRecord {
                module,
                operation: name.into(),
                ..change(1)
            };
            journal.begin(record).unwrap();
        }
        let restorers = restorers();
        for record in journal.records() {
            let handling = restorers.iter().filter(|r| r.handles(record)).count();
            assert_eq!(handling, 1, "{} {}", record.module, record.operation);
        }
        // And none is for something else: a new one belongs on the list above.
        assert_eq!(restorers.len(), journaled.len());
        // Nor are there more operations than restorers: every change is
        // journaled through one, so a new one has to be registered.
        // `PlanValue` is one operation that serves three plan settings.
        let operations = crate::source_scan::operations();
        assert_eq!(operations.len() + 2, restorers.len(), "{operations:#?}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn stop_puts_back_a_heir_no_pass_has_reached() {
        // cmd at Below Normal, and the program it started, which inherited it.
        let family = Family::start("srv-stop");
        let dir = journal_dir("heir-stop");
        let s = shared_with(Journal::open(Some(&dir)), restorers());
        assert_eq!(s.handle_test(&request(start())), Outcome::Accepted);
        // As if a pass had lowered the parent and none had reached the child.
        let parent = family.parent();
        lock(&s.lowered).add(parent.key, parent.key.create_time);
        assert_eq!(family.child_class(), BELOW_NORMAL_PRIORITY_CLASS.0);

        assert_eq!(
            s.handle_test(&request(Command::StopSession)),
            Outcome::Accepted
        );
        assert_eq!(family.child_class(), NORMAL_PRIORITY_CLASS.0);
        assert_eq!(s.lock().machine.state(), SessionState::Idle);
        let restore = s.status_tx.borrow().restore.expect("a restore report");
        assert!(
            restore.restored >= 1 && restore.remaining == 0,
            "{restore:?}"
        );
        assert_eq!(lock(&s.journal).incomplete().count(), 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_preview_blocks_nothing() {
        let (s, log) = shared_with_network();
        let preview = Command::PreviewNetwork {
            keep_online: vec!["code.exe".into()],
        };
        let Outcome::NetworkPreview(preview) = s.handle_test(&request(preview)) else {
            panic!("expected a preview");
        };
        assert!(preview.kept > 0, "Windows' own programs keep their access");
        assert!(!preview.blocked.iter().any(|n| n == "code.exe"));
        assert_eq!(lock(&log).opened, 0);
        assert_eq!(s.lock().machine.state(), SessionState::Idle);
    }

    #[test]
    fn start_stop_and_duplicates() {
        let s = shared(true);
        let mut rx = s.status_tx.subscribe();
        assert_eq!(s.handle_test(&request(start())), Outcome::Accepted);
        assert_eq!(rx.borrow_and_update().state, SessionState::Active);
        assert_eq!(s.handle_test(&request(start())), Outcome::NoChange);
        assert_eq!(
            s.handle_test(&request(Command::StopSession)),
            Outcome::Accepted
        );
        assert_eq!(rx.borrow_and_update().state, SessionState::Idle);
        assert_eq!(
            s.handle_test(&request(Command::StopSession)),
            Outcome::NoChange
        );
    }

    #[test]
    fn a_follow_task_cannot_stop_a_newer_session() {
        let s = shared(true);
        s.handle_test(&request(start()));
        let first = s.lock().machine.session_id().unwrap();
        s.handle_test(&request(Command::StopSession));
        s.handle_test(&request(start()));
        assert_eq!(s.stop(Some(first), "stale"), Outcome::NoChange);
        assert_eq!(s.lock().machine.state(), SessionState::Active);
    }

    #[test]
    fn a_session_being_restored_ignores_its_follow_task() {
        let s = shared(true);
        s.handle_test(&request(start()));
        let id = s.lock().machine.session_id().unwrap();
        // As during stop(), between taking the trace and finishing.
        let _ = s.lock().machine.begin_stop();
        assert!(!s.tracing_stopped(id, "event channel closed"));
        s.set_game(
            id,
            Some(SessionGame {
                id: "racer".into(),
                display_name: "Racer".into(),
                running: true,
                foreground: false,
            }),
            true,
        );
        let core = s.lock();
        assert!(core.issues.is_empty());
        assert!(core.game.is_none() && !core.choosing_game);
    }

    #[test]
    fn no_session_starts_once_the_service_is_closing() {
        let s = shared(true);
        s.close();
        assert_eq!(
            s.handle_test(&request(start())),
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
                s.handle_test(&request(start()))
            })
            .await
            .unwrap()
        };
        assert_eq!(outcome, Outcome::Accepted);
        assert_eq!(s.lock().machine.state(), SessionState::Active);
    }

    /// GO-037: a UI that pressed Stop shows Restoring until the service is
    /// done, so the status must reach that client while its request runs.
    #[tokio::test]
    // The journal is held on purpose so the stop waits after Restoring.
    #[allow(clippy::await_holding_lock)]
    async fn a_client_sees_restoring_while_its_own_stop_runs() {
        use std::cell::Cell;
        use tokio::net::windows::named_pipe::ClientOptions;
        use tokio::time::{Duration, timeout};

        let s = shared(true);
        assert_eq!(s.handle_test(&request(start())), Outcome::Accepted);
        let name = format!(r"\\.\pipe\go-server-test-stop-{}", std::process::id());
        let server = ServerOptions::new()
            .first_pipe_instance(true)
            .create(&name)
            .unwrap();
        let pipe = ClientOptions::new().open(&name).unwrap();
        server.connect().await.unwrap();
        let (_shutdown_tx, shutdown) = watch::channel(false);
        tokio::spawn(handle_client(server, CLIENT, s.clone(), shutdown));
        let (mut reader, mut writer) = tokio::io::split(pipe);
        // A frame read cannot be given up halfway, so a task of its own reads
        // and the test waits on what it passes on.
        let (received, mut messages) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            while let Ok(message) = frame::read::<_, ServerMessage>(&mut reader).await {
                if received.send(message).is_err() {
                    break;
                }
            }
        });

        // Takes messages until `want` matches one, failing after a while.
        async fn until(
            messages: &mut mpsc::UnboundedReceiver<ServerMessage>,
            want: impl Fn(&ServerMessage) -> bool,
        ) {
            timeout(Duration::from_secs(5), async {
                loop {
                    let message = messages.recv().await.expect("the pipe was closed");
                    if want(&message) {
                        return;
                    }
                }
            })
            .await
            .expect("the message never came");
        }
        let state_is = |state: SessionState| move |m: &ServerMessage| matches!(m, ServerMessage::Status { status, .. } if status.state == state);
        until(&mut messages, state_is(SessionState::Active)).await;

        let journal = lock(&s.journal);
        frame::write(&mut writer, &Request::new(2, Command::StopSession))
            .await
            .unwrap();
        until(&mut messages, state_is(SessionState::Restoring)).await;
        // While the restore is held up, nothing says it is done: neither Idle
        // nor the answer.
        let quiet = tokio::time::Instant::now() + Duration::from_millis(300);
        while let Ok(message) = tokio::time::timeout_at(quiet, messages.recv()).await {
            let done = match &message {
                Some(ServerMessage::Status { status, .. }) => status.state == SessionState::Idle,
                Some(ServerMessage::Games { .. }) => false,
                _ => true,
            };
            assert!(!done, "{message:?}");
        }
        assert_eq!(s.status_tx.borrow().state, SessionState::Restoring);
        drop(journal);
        // Then the answer and the Idle status, in either order.
        let (answered, idle) = (Cell::new(false), Cell::new(false));
        until(&mut messages, |m| {
            match m {
                ServerMessage::Response {
                    request_id: 2,
                    outcome,
                    ..
                } => answered.set(*outcome == Outcome::Accepted),
                ServerMessage::Status { status, .. } => {
                    idle.set(idle.get() || status.state == SessionState::Idle)
                }
                _ => {}
            }
            answered.get() && idle.get()
        })
        .await;
    }

    #[test]
    fn game_state_is_cleared_when_the_session_ends() {
        let s = shared(true);
        s.handle_test(&request(start()));
        let id = s.lock().machine.session_id().unwrap();
        let game = SessionGame {
            id: "racer".into(),
            display_name: "Racer".into(),
            running: true,
            foreground: false,
        };
        s.set_game(id, Some(game.clone()), false);
        assert_eq!(s.status_tx.borrow().game, Some(game));
        // A trace that stops leaves the session following its game.
        assert!(s.tracing_stopped(id, "test"));
        assert!(s.status_tx.borrow().issues.is_empty());
        s.handle_test(&request(Command::StopSession));
        let status = s.status_tx.borrow().clone();
        assert_eq!((status.game, status.issues), (None, vec![]));
        // Updates for a finished session are ignored.
        s.set_game(id, None, false);
    }

    #[test]
    fn games_need_a_data_folder() {
        let s = shared(true);
        let add = Command::AddGame {
            display_name: "Racer".into(),
            executable: "racer.exe".into(),
        };
        assert_eq!(
            s.handle_test(&request(add)),
            Outcome::Rejected(RejectReason::GamesUnavailable)
        );
    }

    #[test]
    fn adding_and_removing_games_publishes_the_list() {
        let dir = std::env::temp_dir().join(format!("go-server-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (games, _) = GameStore::open(Some(&dir));
        let s = Arc::new(Shared::new(
            true,
            None,
            games,
            empty_journal(),
            Vec::new(),
            BTreeSet::new(),
        ));
        let mut rx = s.games_tx.subscribe();

        let add = |name: &str, exe: &str| Command::AddGame {
            display_name: name.into(),
            executable: exe.into(),
        };
        assert_eq!(
            s.handle_test(&request(add("Racer", "racer.exe"))),
            Outcome::Accepted
        );
        assert_eq!(rx.borrow_and_update()[0].id, "racer");
        let Outcome::Rejected(RejectReason::Invalid(text)) =
            s.handle_test(&request(add("Shell", "explorer.exe")))
        else {
            panic!("explorer.exe must be refused");
        };
        assert!(text.contains("shared Windows host"), "{text}");

        let remove = Command::RemoveGame { id: "racer".into() };
        assert_eq!(s.handle_test(&request(remove.clone())), Outcome::Accepted);
        assert!(rx.borrow_and_update().is_empty());
        assert_eq!(s.handle_test(&request(remove)), Outcome::NoChange);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn unsupported_os_refuses_start() {
        let s = shared(false);
        assert_eq!(
            s.handle_test(&request(start())),
            Outcome::Rejected(RejectReason::UnsupportedOs)
        );
        assert_eq!(s.lock().machine.state(), SessionState::Idle);
    }

    #[test]
    fn wrong_protocol_version_is_rejected() {
        let s = shared(true);
        let mut req = request(start());
        req.protocol_version = 99;
        assert_eq!(
            s.handle_test(&req),
            Outcome::Rejected(RejectReason::UnsupportedProtocolVersion)
        );
        assert_eq!(s.lock().machine.state(), SessionState::Idle);
    }

    /// Without ETW the tracker follows the real process list: a process that
    /// starts is found by the next read, and one that ends is gone from it.
    #[test]
    fn reading_the_process_list_finds_starts_and_exits() {
        let mut sleeper = Sleeper::start("poll");
        let pid = sleeper.child.id();
        let mut tracker = ProcessTracker::new();
        poll_processes(&mut tracker, 1);
        let found = tracker.get_by_pid(pid).expect("the new process is listed");
        assert!(found.image.to_lowercase().ends_with(&sleeper.name));
        sleeper.child.kill().unwrap();
        sleeper.child.wait().unwrap();
        poll_processes(&mut tracker, 1);
        assert!(tracker.get_by_pid(pid).is_none());
    }

    /// A background pass over real, harmless processes, with the watch
    /// senders it needs. The senders must stay alive: once one is dropped,
    /// every check of the pass says the foreground changed.
    struct PassKit {
        pass: BackgroundPass,
        foreground_tx: watch::Sender<Option<(u64, ForegroundReport)>>,
        audio_tx: watch::Sender<Option<AudioReport>>,
    }

    fn pass_over(session_id: u64, sleepers: &[Sleeper], pacing: background::Pacing) -> PassKit {
        let mut tracker = ProcessTracker::new();
        for sleeper in sleepers {
            tracker.apply_start(sleeper.info());
        }
        let (foreground_tx, foreground_changes) = watch::channel(None);
        let (audio_tx, audio_changes) = watch::channel(None);
        PassKit {
            pass: BackgroundPass {
                session_id,
                candidates: sleepers
                    .iter()
                    .map(|s| background::Candidate {
                        process: s.info(),
                        heir: false,
                        in_use: false,
                    })
                    .collect(),
                tracker,
                profiles: ProfileSet::default(),
                foreground: Foreground::Nothing,
                foreground_changes,
                audio: AudioSessions::default(),
                audio_changes,
                user_session: sleepers
                    .first()
                    .and_then(|s| s.info().session_id)
                    .unwrap_or(0),
                room: background::MAX_THROTTLED,
                pacing,
                policy: background::Policy::THROTTLE,
            },
            foreground_tx,
            audio_tx,
        }
    }

    fn class_of(sleeper: &Sleeper) -> u32 {
        // SAFETY: std's child handle has full access.
        unsafe { GetPriorityClass(sleeper.handle()) }
    }

    #[test]
    fn a_pass_saves_twice_per_program_and_once_more_at_the_end() {
        let sleepers: Vec<Sleeper> = (0..3)
            .map(|i| Sleeper::start(&format!("srv-pass-{i}")))
            .collect();
        let dir = journal_dir("pass-saves");
        let s = shared_with(Journal::open(Some(&dir)), restorers());
        *lock(&s.applying) = Some(9);
        let kit = pass_over(9, &sleepers, background::Pacing::OFF);

        let before = lock(&s.journal).stats();
        let result = s.background_pass(&kit.pass).expect("the pass ran");
        assert_eq!(result.throttled.len(), 3);
        let spent = lock(&s.journal).stats().since(before);
        // Three programs with two records each, each saved when it is
        // recorded (the baseline also saved each mark: 12), and one save for
        // the marks of the last record.
        assert_eq!(spent.saves, 7, "{spent}");
        assert!(!lock(&s.journal).is_dirty());

        // A separate reader finds every record, all marked.
        let on_disk = Journal::open(Some(&dir));
        assert_eq!(on_disk.records().len(), 6);
        assert!(
            on_disk
                .records()
                .iter()
                .all(|r| r.status == Status::Applied)
        );
        for sleeper in &sleepers {
            assert_eq!(class_of(sleeper), BELOW_NORMAL_PRIORITY_CLASS.0);
        }

        // Putting everything back is one save.
        let before = lock(&s.journal).stats();
        let summary = s.restore_from_journal();
        assert_eq!((summary.restored, summary.remaining), (6, 0));
        assert_eq!(lock(&s.journal).stats().since(before).saves, 1);
        for sleeper in &sleepers {
            assert_eq!(class_of(sleeper), NORMAL_PRIORITY_CLASS.0);
        }
        drop(kit);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_rest_ends_at_once_when_the_foreground_changes_or_the_session_ends() {
        // Nothing happens: it rests for the whole time.
        let kit = pass_over(1, &[], background::Pacing::DEFAULT);
        let slept = kit.pass.pause(Duration::from_millis(120));
        assert!(slept >= Duration::from_millis(110), "{slept:?}");

        // A new foreground report ends it.
        let report = ForegroundReport {
            pid: 1,
            create_time: 1,
            session_id: 1,
        };
        std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(50));
                kit.foreground_tx.send_replace(Some((1, report)));
            });
            let started = Instant::now();
            let slept = kit.pass.pause(Duration::from_secs(10));
            assert!(started.elapsed() < Duration::from_secs(2), "{slept:?}");
            assert!(slept >= Duration::from_millis(30), "{slept:?}");
        });
        assert!(kit.pass.interrupted());

        // So does the session ending, which drops the senders.
        let PassKit {
            pass,
            foreground_tx,
            audio_tx,
        } = pass_over(1, &[], background::Pacing::DEFAULT);
        drop((foreground_tx, audio_tx));
        let started = Instant::now();
        pass.pause(Duration::from_secs(10));
        assert!(started.elapsed() < Duration::from_millis(500));
        // No rest asked for, none taken.
        let kit = pass_over(1, &[], background::Pacing::DEFAULT);
        assert_eq!(kit.pass.pause(Duration::ZERO), Duration::ZERO);
    }

    #[test]
    fn closing_the_gate_during_a_rest_does_not_wait_for_it() {
        let sleepers: Vec<Sleeper> = (0..4)
            .map(|i| Sleeper::start(&format!("srv-rest-{i}")))
            .collect();
        let dir = journal_dir("rest-gate");
        let s = shared_with(Journal::open(Some(&dir)), restorers());
        *lock(&s.applying) = Some(5);
        let PassKit {
            pass,
            foreground_tx,
            audio_tx,
        } = pass_over(
            5,
            &sleepers,
            background::Pacing::fixed(Duration::from_millis(600)),
        );
        let worker = {
            let s = s.clone();
            std::thread::spawn(move || s.background_pass(&pass))
        };
        // Once the first program is done, the pass rests.
        let deadline = Instant::now() + Duration::from_secs(20);
        while lock(&s.journal).stats().saves < 2 {
            assert!(Instant::now() < deadline, "the pass did not start");
            std::thread::sleep(Duration::from_millis(2));
        }

        // Stop closes the gate and restores. Neither waits for the rest.
        let started = Instant::now();
        *lock(&s.applying) = None;
        let closing = started.elapsed();
        assert!(closing < Duration::from_millis(300), "{closing:?}");
        let summary = s.restore_from_journal();
        assert_eq!(summary.remaining, 0);
        assert!(started.elapsed() < Duration::from_millis(500));

        // The pass notices the closed gate when it wakes, and stops.
        let result = worker.join().unwrap().expect("it looked at one program");
        assert!(result.throttled.len() < 4, "{}", result.throttled.len());
        assert_eq!(lock(&s.journal).incomplete().count(), 0);
        for sleeper in &sleepers {
            assert_eq!(class_of(sleeper), NORMAL_PRIORITY_CLASS.0);
        }
        drop((foreground_tx, audio_tx));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_release_is_one_save_and_is_refused_once_the_gate_is_closed() {
        let sleepers = [Sleeper::start("srv-rel-a"), Sleeper::start("srv-rel-b")];
        let dir = journal_dir("release");
        let s = shared_with(Journal::open(Some(&dir)), restorers());
        *lock(&s.applying) = Some(6);
        let kit = pass_over(6, &sleepers, background::Pacing::OFF);
        let result = s.background_pass(&kit.pass).expect("the pass ran");
        assert_eq!(result.throttled.len(), 2);
        let class =
            |key: &ProcessKey| class_of(sleepers.iter().find(|s| s.child.id() == key.pid).unwrap());
        let (first_key, first) = &result.throttled[0];
        let (second_key, second) = &result.throttled[1];

        let before = lock(&s.journal).stats();
        assert!(s.release(6, &[*first_key], &first.records));
        assert_eq!(lock(&s.journal).stats().since(before).saves, 1);
        assert_eq!(lock(&s.journal).incomplete().count(), 2);
        assert_eq!(class(first_key), NORMAL_PRIORITY_CLASS.0);
        assert_eq!(class(second_key), BELOW_NORMAL_PRIORITY_CLASS.0);

        // Once the session is restoring, a late release does nothing: Stop
        // puts everything back itself.
        *lock(&s.applying) = None;
        assert!(!s.release(6, &[*second_key], &second.records));
        assert_eq!(lock(&s.journal).incomplete().count(), 2);
        assert_eq!(class(second_key), BELOW_NORMAL_PRIORITY_CLASS.0);
        let summary = s.restore_from_journal();
        assert_eq!((summary.restored, summary.remaining), (2, 0));
        assert_eq!(class(second_key), NORMAL_PRIORITY_CLASS.0);
        drop(kit);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_service_that_starts_again_puts_back_what_inherited_below_normal() {
        // cmd at Below Normal, recorded as lowered by a session whose service
        // then died, and the program cmd started after that record.
        let dir = journal_dir("crash-heir");
        let family = Family::start_after("srv-crash", |parent| record_lowered(&dir, parent));
        assert_eq!(family.child_class(), BELOW_NORMAL_PRIORITY_CLASS.0);

        let s = shared_with(Journal::open(Some(&dir)), restorers());

        assert_eq!(family.child_class(), NORMAL_PRIORITY_CLASS.0);
        assert_eq!(lock(&s.journal).incomplete().count(), 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// What a session leaves in the journal for a program it lowered, when
    /// its service dies before putting it back.
    fn record_lowered(dir: &Path, process: &ProcessInfo) {
        let record = NewRecord {
            session_id: 4,
            module: ModuleId::ProcessPriority,
            operation: "set_priority_class".into(),
            target: serde_json::json!({
                "pid": process.key.pid,
                "create_time": process.key.create_time,
            }),
            original: serde_json::json!("normal"),
            desired: serde_json::json!("below_normal"),
        };
        Journal::open(Some(dir)).begin(record).unwrap();
    }

    #[test]
    fn after_a_restart_what_an_ended_program_started_is_left_as_it_is() {
        let dir = journal_dir("crash-orphan");
        let mut family = Family::start_after("srv-orphan", |parent| record_lowered(&dir, parent));
        // Its process ID could be another program's by the time of a restart.
        family.end_parent();

        let s = shared_with(Journal::open(Some(&dir)), restorers());

        assert_eq!(family.child_class(), BELOW_NORMAL_PRIORITY_CLASS.0);
        assert_eq!(lock(&s.journal).incomplete().count(), 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn at_the_cap_a_heir_is_put_back_rather_than_left_lowered() {
        let sleepers = [
            Sleeper::start("srv-cap-other"),
            Sleeper::start("srv-cap-heir"),
        ];
        // SAFETY: std's child handle has full access.
        unsafe { SetPriorityClass(sleepers[1].handle(), BELOW_NORMAL_PRIORITY_CLASS) }.unwrap();
        let dir = journal_dir("cap-heir");
        let s = shared_with(Journal::open(Some(&dir)), restorers());
        *lock(&s.applying) = Some(3);
        let mut kit = pass_over(3, &sleepers, background::Pacing::OFF);
        kit.pass.room = 0;
        kit.pass.candidates[1].heir = true;

        let result = s.background_pass(&kit.pass).expect("the pass ran");
        assert_eq!(result.done, [sleepers[1].info().key]);
        assert!(result.throttled.is_empty());
        for sleeper in &sleepers {
            assert_eq!(class_of(sleeper), NORMAL_PRIORITY_CLASS.0);
        }
        assert_eq!(lock(&s.journal).incomplete().count(), 0);
        // What it started while lowered is recognised as a heir too.
        assert!(!lock(&s.lowered).is_empty());
        drop(kit);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_pass_stops_when_the_foreground_or_the_audio_changes_during_a_rest() {
        // Either report means the answer the pass was given is out of date
        // (ADR-021): the programs it has not reached are left alone.
        for audio in [false, true] {
            let sleepers: Vec<Sleeper> = (0..4)
                .map(|i| Sleeper::start(&format!("srv-stale-{audio}-{i}")))
                .collect();
            let dir = journal_dir(if audio {
                "stale-audio"
            } else {
                "stale-foreground"
            });
            let s = shared_with(Journal::open(Some(&dir)), restorers());
            *lock(&s.applying) = Some(8);
            let PassKit {
                pass,
                foreground_tx,
                audio_tx,
            } = pass_over(
                8,
                &sleepers,
                background::Pacing::fixed(Duration::from_millis(1500)),
            );
            let worker = {
                let s = s.clone();
                std::thread::spawn(move || s.background_pass(&pass))
            };
            // The first program is recorded once its two records are saved.
            let deadline = Instant::now() + Duration::from_secs(20);
            while lock(&s.journal).stats().saves < 2 {
                assert!(Instant::now() < deadline, "the pass did not start");
                std::thread::sleep(Duration::from_millis(2));
            }
            if audio {
                audio_tx.send_replace(Some(AudioReport {
                    client: 1,
                    windows_session: 0,
                    at: Instant::now(),
                    sessions: AudioSessions::default(),
                }));
            } else {
                let report = ForegroundReport {
                    pid: 1,
                    create_time: 1,
                    session_id: 1,
                };
                foreground_tx.send_replace(Some((1, report)));
            }
            let started = Instant::now();
            let result = worker.join().unwrap().expect("it looked at one program");
            assert!(
                started.elapsed() < Duration::from_millis(1000),
                "audio {audio}: {:?}",
                started.elapsed()
            );
            assert_eq!(result.throttled.len(), 1, "audio {audio}");
            let lowered = sleepers
                .iter()
                .filter(|sleeper| class_of(sleeper) == BELOW_NORMAL_PRIORITY_CLASS.0)
                .count();
            assert_eq!(lowered, 1, "audio {audio}");
            // What it did is saved, marks included.
            assert!(!lock(&s.journal).is_dirty(), "audio {audio}");
            let summary = s.restore_from_journal();
            assert_eq!(
                (summary.restored, summary.remaining),
                (2, 0),
                "audio {audio}"
            );
            drop((foreground_tx, audio_tx));
            std::fs::remove_dir_all(&dir).unwrap();
        }
    }

    #[test]
    fn the_rest_after_a_program_follows_the_time_its_saves_took() {
        let sleepers: Vec<Sleeper> = (0..3)
            .map(|i| Sleeper::start(&format!("srv-rest-time-{i}")))
            .collect();
        let dir = journal_dir("rest-time");
        let s = shared_with(Journal::open(Some(&dir)), restorers());
        *lock(&s.applying) = Some(10);
        // A thousand times the saves' time, at most 30 ms, no minimum: a rest
        // that is not nothing can only come from the time that was measured.
        let kit = pass_over(
            10,
            &sleepers,
            background::Pacing::scaled(1000, Duration::from_millis(30)),
        );
        let result = s.background_pass(&kit.pass).expect("the pass ran");
        assert_eq!(result.throttled.len(), 3);
        // After the first and the second program, none after the last.
        assert!(result.rested > Duration::ZERO, "{:?}", result.rested);
        assert!(
            result.rested < Duration::from_millis(500),
            "{:?}",
            result.rested
        );

        // With no pacing there is no rest.
        let sleepers: Vec<Sleeper> = (0..2)
            .map(|i| Sleeper::start(&format!("srv-rest-off-{i}")))
            .collect();
        let kit = pass_over(10, &sleepers, background::Pacing::OFF);
        let result = s.background_pass(&kit.pass).expect("the pass ran");
        assert_eq!(result.rested, Duration::ZERO);
        drop(kit);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_restore_is_reported_for_the_status() {
        assert_eq!(restore_report(&RestoreSummary::default()), None);
        let summary = RestoreSummary {
            restored: 12,
            not_restorable: 1,
            failed: 2,
            unknown: 0,
            unsaved: 0,
            remaining: 2,
        };
        assert_eq!(
            restore_report(&summary),
            Some(RestoreReport {
                restored: 12,
                not_restorable: 1,
                remaining: 2,
            })
        );
    }

    #[test]
    fn a_retry_adds_to_the_first_pass_until_nothing_is_left() {
        let first_pass = RestoreReport {
            restored: 10,
            not_restorable: 1,
            remaining: 3,
        };
        let first = Some(first_pass);
        let retry = Some(RestoreReport {
            restored: 3,
            not_restorable: 0,
            remaining: 0,
        });
        assert_eq!(
            after_retry(first, retry),
            Some(RestoreReport {
                restored: 13,
                not_restorable: 1,
                remaining: 0,
            })
        );
        // A retry that finds nothing to do still reports the first pass, with
        // nothing left.
        assert_eq!(
            after_retry(first, None),
            Some(RestoreReport {
                remaining: 0,
                ..first_pass
            })
        );
        // A report that left nothing behind is not carried into a later one.
        let done = Some(RestoreReport {
            restored: 5,
            ..RestoreReport::default()
        });
        assert_eq!(after_retry(done, retry), retry);
        assert_eq!(after_retry(None, None), None);
    }
}
