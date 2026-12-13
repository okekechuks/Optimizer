//! Connection to the Game Optimizer service (GO-016/GO-017).
//!
//! Runs on its own thread with a small Tokio runtime. The UI sends fixed
//! commands through a channel; everything the window shows about the
//! session and the game list comes from messages sent by the service. The
//! UI never decides on its own that an optimisation succeeded.

use std::collections::HashMap;
use std::time::Duration;

use optimizer_core::frame;
use optimizer_core::protocol::{
    AudioUse, Command, GAME_EXIT_GRACE_SECS, GameSummary, ModuleId, ModuleReport, NetworkStatus,
    Outcome, PIPE_NAME, PROTOCOL_VERSION, RejectReason, Request, ServerMessage, ServiceIssue,
    ServiceStatus,
};
use optimizer_core::session::SessionState as CoreState;
use process_engine::{AudioSessions, AudioState};
use slint::{ModelRc, SharedString, VecModel, Weak};
use tokio::io::WriteHalf;
use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeClient};
use tokio::sync::mpsc;
use tokio::time::MissedTickBehavior;

use crate::{GameRow, MainWindow, SessionState};

const ERROR_PIPE_BUSY: i32 = 231;
const FIRST_RETRY_DELAY: Duration = Duration::from_millis(500);
const MAX_RETRY_DELAY: Duration = Duration::from_secs(10);
/// How often the audio sessions are reported during a session. The service
/// stops using a report after 6 s (ADR-021).
const AUDIO_REPORT_INTERVAL: Duration = Duration::from_secs(2);

pub struct ServiceClient {
    commands: mpsc::UnboundedSender<Command>,
}

impl ServiceClient {
    pub fn spawn(ui: Weak<MainWindow>) -> std::io::Result<Self> {
        let (commands, receiver) = mpsc::unbounded_channel();
        std::thread::Builder::new()
            .name("service-client".into())
            .spawn(move || {
                let runtime = match tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    Ok(runtime) => runtime,
                    Err(_) => return,
                };
                runtime.block_on(connection_loop(ui, receiver));
            })?;
        Ok(Self { commands })
    }

    /// Commands sent while disconnected are dropped; the UI disables its
    /// controls in that state.
    pub fn send(&self, command: Command) {
        let _ = self.commands.send(command);
    }

    /// A sender that does not keep the connection alive, for code that
    /// outlives the window (the foreground hook).
    pub fn downgrade(&self) -> mpsc::WeakUnboundedSender<Command> {
        self.commands.downgrade()
    }
}

/// Why a connection ended.
#[derive(Debug, PartialEq, Eq)]
enum End {
    /// The window side has gone away: stop everything.
    UiClosed,
    /// The pipe broke or the service stopped.
    Lost,
    /// The service speaks a different protocol version.
    VersionMismatch,
}

/// Where to show the answer to a request.
#[derive(Clone, Copy)]
enum Answer {
    /// Session commands: the Home status text.
    Home,
    /// Game list commands: the note under the list in Settings.
    Games,
    /// Network commands: the network panel.
    Network,
    /// Background reports (foreground): nothing to show.
    Silent,
}

impl Answer {
    fn for_command(command: &Command) -> Self {
        match command {
            Command::AddGame { .. } | Command::RemoveGame { .. } => Self::Games,
            Command::PreviewNetwork { .. }
            | Command::KeepOnline { .. }
            | Command::ReleaseNetwork => Self::Network,
            Command::ReportForeground { .. } | Command::ReportAudio { .. } => Self::Silent,
            _ => Self::Home,
        }
    }
}

async fn connection_loop(ui: Weak<MainWindow>, mut commands: mpsc::UnboundedReceiver<Command>) {
    let mut delay = FIRST_RETRY_DELAY;
    loop {
        let mut mismatch = false;
        if let Some(pipe) = connect().await {
            match run_session(&ui, pipe, &mut commands).await {
                End::UiClosed => return,
                End::Lost => delay = FIRST_RETRY_DELAY,
                // Keep backing off: only reinstalling fixes this.
                End::VersionMismatch => mismatch = true,
            }
        }
        show_disconnected(&ui, mismatch);

        // Drop commands that arrived while disconnected, then wait before
        // retrying. Ends if the UI side has gone away.
        tokio::select! {
            _ = tokio::time::sleep(delay) => {}
            command = commands.recv() => {
                if command.is_none() {
                    return;
                }
            }
        }
        while commands.try_recv().is_ok() {}
        delay = (delay * 2).min(MAX_RETRY_DELAY);
    }
}

async fn connect() -> Option<NamedPipeClient> {
    for _ in 0..5 {
        match ClientOptions::new().open(PIPE_NAME) {
            Ok(pipe) => {
                return server_is_trusted(&pipe).then_some(pipe);
            }
            Err(err) if err.raw_os_error() == Some(ERROR_PIPE_BUSY) => {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            Err(_) => return None,
        }
    }
    None
}

/// Release builds only talk to the installed service process, so another
/// program cannot pose as the service by creating the pipe first. Debug
/// builds also accept `game-optimizer-service run` in a console.
fn server_is_trusted(pipe: &NamedPipeClient) -> bool {
    if cfg!(debug_assertions) {
        return true;
    }
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::Pipes::GetNamedPipeServerProcessId;
    use windows_service::service::ServiceAccess;
    use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};

    let mut server_pid = 0u32;
    let handle = HANDLE(pipe.as_raw_handle());
    if unsafe { GetNamedPipeServerProcessId(handle, &mut server_pid) }.is_err() {
        return false;
    }
    let service_pid = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)
        .and_then(|manager| {
            manager.open_service(
                optimizer_core::protocol::SERVICE_NAME,
                ServiceAccess::QUERY_STATUS,
            )
        })
        .and_then(|service| service.query_status())
        .ok()
        .and_then(|status| status.process_id);
    service_pid == Some(server_pid)
}

async fn run_session(
    ui: &Weak<MainWindow>,
    pipe: NamedPipeClient,
    commands: &mut mpsc::UnboundedReceiver<Command>,
) -> End {
    let (mut reader, mut writer) = tokio::io::split(pipe);
    let (message_tx, mut messages) = mpsc::channel::<ServerMessage>(16);
    let reader_task = tokio::spawn(async move {
        while let Ok(message) = frame::read::<_, ServerMessage>(&mut reader).await {
            if message_tx.send(message).await.is_err() {
                break;
            }
        }
    });

    let mut requests = Requests {
        next_id: 1,
        pending: HashMap::new(),
    };
    // Audio sessions are reported while the service follows a game: it runs
    // in session 0 and cannot read them itself (ADR-021). Each read runs on
    // a blocking thread, one at a time, so a stuck audio service stalls
    // only the reports, and the service then waits instead of guessing.
    let mut following = false;
    let mut audio_tick = tokio::time::interval(AUDIO_REPORT_INTERVAL);
    audio_tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let (audio_tx, mut audio_reads) = mpsc::unbounded_channel();
    let mut reading_audio = false;
    let end = loop {
        tokio::select! {
            message = messages.recv() => {
                let Some(message) = message else { break End::Lost };
                let was_following = following;
                if let Err(end) = apply_message(ui, message, &mut requests.pending, &mut following) {
                    break end;
                }
                if following && !was_following {
                    audio_tick.reset_immediately();
                }
            }
            command = commands.recv() => {
                let Some(command) = command else { break End::UiClosed };
                if requests.send(&mut writer, command).await.is_err() {
                    break End::Lost;
                }
            }
            _ = audio_tick.tick(), if following && !reading_audio => {
                reading_audio = true;
                let audio_tx = audio_tx.clone();
                tokio::task::spawn_blocking(move || {
                    let _ = audio_tx.send(process_engine::audio::sessions());
                });
            }
            Some(read) = audio_reads.recv() => {
                reading_audio = false;
                // A failed read sends nothing: the service waits.
                if following
                    && let Ok(found) = read
                    && requests.send(&mut writer, audio_report(&found)).await.is_err()
                {
                    break End::Lost;
                }
            }
        }
    };
    reader_task.abort();
    end
}

/// Requests sent on one connection, and where to show each answer.
struct Requests {
    next_id: u64,
    pending: HashMap<u64, Answer>,
}

impl Requests {
    async fn send(
        &mut self,
        writer: &mut WriteHalf<NamedPipeClient>,
        command: Command,
    ) -> Result<(), frame::FrameError> {
        self.pending
            .insert(self.next_id, Answer::for_command(&command));
        let request = Request::new(self.next_id, command);
        self.next_id += 1;
        frame::write(writer, &request).await
    }
}

/// The audio sessions as a report for the service.
fn audio_report(found: &AudioSessions) -> Command {
    let mut sessions: Vec<AudioUse> = found
        .iter()
        .map(|(pid, state)| AudioUse {
            pid,
            playing: state == AudioState::Active,
        })
        .collect();
    sessions.sort_by_key(|s| s.pid);
    Command::ReportAudio { sessions }
}

fn version(protocol_version: u32) -> Result<(), End> {
    if protocol_version == PROTOCOL_VERSION {
        Ok(())
    } else {
        Err(End::VersionMismatch)
    }
}

/// Applies one message; `Err` ends the connection. `following` is set
/// from each status: whether the service follows a game, so audio reports
/// are wanted.
fn apply_message(
    ui: &Weak<MainWindow>,
    message: ServerMessage,
    pending: &mut HashMap<u64, Answer>,
    following: &mut bool,
) -> Result<(), End> {
    match message {
        ServerMessage::Status {
            protocol_version,
            status,
        } => {
            version(protocol_version)?;
            *following = follows_game(status.state);
            let _ = ui.upgrade_in_event_loop(move |ui| apply_status(&ui, &status));
        }
        ServerMessage::Games {
            protocol_version,
            games,
        } => {
            version(protocol_version)?;
            let _ = ui.upgrade_in_event_loop(move |ui| apply_games(&ui, &games));
        }
        ServerMessage::Response {
            protocol_version,
            request_id,
            outcome,
        } => {
            version(protocol_version)?;
            let answer = pending.remove(&request_id).unwrap_or(Answer::Home);
            let text = match &outcome {
                Outcome::Rejected(reason) => rejection_text(reason),
                Outcome::Accepted | Outcome::NoChange | Outcome::NetworkPreview(_) => String::new(),
            };
            let _ = ui.upgrade_in_event_loop(move |ui| match answer {
                Answer::Games => ui.set_games_note(text.into()),
                Answer::Network => apply_network_answer(&ui, outcome, text),
                Answer::Home if !text.is_empty() => ui.set_status_detail(text.into()),
                Answer::Home | Answer::Silent => {}
            });
        }
    }
    Ok(())
}

/// What the service reports it changed, in words. Only what it reports:
/// nothing is claimed that the service did not do (ADR-011). `watching` is
/// whether the service still sees programs start, which background
/// throttling of later programs needs.
fn modules_text(modules: &[ModuleReport], watching: bool) -> String {
    if modules.is_empty() {
        // Some toggles are shown but not yet applied by the service.
        return "None of the optimisations this version can apply are turned on, so nothing on the system was changed.".into();
    }
    let count = |id| {
        modules
            .iter()
            .find(|m| m.module == id)
            .map_or((0, 0), |m| (m.changed, m.failed))
    };
    let apps = |n: u32| {
        if n == 1 {
            "1 background app".to_owned()
        } else {
            format!("{n} background apps")
        }
    };
    let (eco, eco_failed) = count(ModuleId::ProcessEcoqos);
    let (priority, priority_failed) = count(ModuleId::ProcessPriority);
    let (power, power_failed) = count(ModuleId::PowerScheme);
    let (net, net_failed) = count(ModuleId::NetworkBlocklist);
    let (updates, updates_failed) = count(ModuleId::WindowsUpdate);
    let mut done = Vec::new();
    if power > 0 {
        done.push("High Performance power plan on".to_owned());
    }
    if updates > 0 {
        done.push("Windows Update paused".to_owned());
    }
    if net > 0 {
        done.push(if net == 1 {
            "internet cut for 1 program".to_owned()
        } else {
            format!("internet cut for {net} programs")
        });
    }
    if eco > 0 {
        done.push(format!("EcoQoS set on {}", apps(eco)));
    }
    if priority > 0 {
        done.push(format!("priority lowered on {}", apps(priority)));
    }
    let background_on = modules.iter().any(|m| {
        matches!(
            m.module,
            ModuleId::ProcessEcoqos | ModuleId::ProcessPriority
        )
    });
    let mut text = if done.is_empty() && background_on && watching {
        "No background apps needed throttling so far; any that start are throttled then.".to_owned()
    } else if done.is_empty() && background_on {
        "No background apps were throttled.".to_owned()
    } else if done.is_empty() {
        "Nothing on the system needed changing.".to_owned()
    } else {
        let joined = done.join(", ");
        let mut chars = joined.chars();
        let first = chars
            .next()
            .map(|c| c.to_uppercase().collect::<String>())
            .unwrap_or_default();
        format!("{first}{}.", chars.as_str())
    };
    if modules.iter().any(|m| m.module == ModuleId::PowerScheme) && power == 0 && power_failed == 0
    {
        text.push_str(" The power plan was left as it is (see the service log for why).");
    }
    if net_failed > 0 && net == 0 {
        text.push_str(" Internet isolation could not start, so no program was cut off (see the service log for why).");
    } else if net_failed > 0 {
        text.push_str(" Some programs could not be cut off and keep the internet.");
    }
    if updates_failed > 0 {
        text.push_str(" Windows Update could not be paused (see the service log for why).");
    }
    if eco_failed + priority_failed + power_failed > 0 {
        text.push_str(" Some changes could not be made; they were left as they were.");
    }
    text
}

fn ui_state(state: CoreState) -> SessionState {
    match state {
        CoreState::Idle => SessionState::Idle,
        CoreState::Preparing => SessionState::Preparing,
        CoreState::Active => SessionState::Active,
        CoreState::Restoring => SessionState::Restoring,
        CoreState::AttentionRequired => SessionState::Attention,
    }
}

pub fn status_text(status: &ServiceStatus) -> String {
    let watching = !status.issues.contains(&ServiceIssue::DetectionUnavailable);
    let applied = modules_text(&status.modules, watching);
    let base = match status.state {
        CoreState::Idle if !status.os_supported => {
            "This Windows version is not supported. Game Optimizer needs Windows 11 24H2 or later."
        }
        // Without a data folder there is no journal folder either; the data
        // folder is what an administrator has to fix.
        CoreState::Idle if status.issues.contains(&ServiceIssue::DataFolderUnavailable) => {
            "Optimisation is unavailable because the service could not secure its data folder, so changes made by an earlier session may not have been restored. An administrator should fix the owner of %ProgramData%\\GameOptimizer and reinstall the service. Do not delete the folder: its journal subfolder holds the original settings."
        }
        CoreState::Idle if status.issues.contains(&ServiceIssue::JournalUnavailable) => {
            journal_problem()
        }
        CoreState::Idle => "Your system is ready for optimisation.",
        CoreState::Preparing => "Checking which optimisations can be applied.",
        CoreState::Active => applied.as_str(),
        CoreState::Restoring => "Returning settings to their previous values.",
        CoreState::AttentionRequired
            if status.issues.contains(&ServiceIssue::UnrestorableChanges) =>
        {
            "Changes made by another version of Game Optimizer are still in effect, and this version cannot undo them. Install the version that made them, or ask an administrator to check the recovery journal in %ProgramData%\\GameOptimizer\\journal."
        }
        CoreState::AttentionRequired => {
            "Some changes could not be applied or restored. Select Restore settings to try again."
        }
    };
    let rules_left = if status.issues.contains(&ServiceIssue::NetworkRulesLeft) {
        " Windows may still hold a network rule of Game Optimizer, so a program may stay offline. Restarting the PC removes it."
    } else {
        ""
    };
    if status.state != CoreState::Active {
        return format!("{base}{rules_left}");
    }
    let mut text = match &status.game {
        Some(game) if game.running => format!("Following {}. {base}", game.display_name),
        Some(game) => format!(
            "{} has closed. Settings are restored in {GAME_EXIT_GRACE_SECS} seconds unless it starts again.",
            game.display_name
        ),
        None if status.choosing_game => "Several games from your list are running. Switch to the one you are playing, and the session will follow it.".to_owned(),
        None => format!("Session active. {base}"),
    };
    if status.issues.contains(&ServiceIssue::DetectionUnavailable) {
        text.push_str(
            " Game detection is unavailable, so settings will not be restored automatically when the game closes.",
        );
    }
    text.push_str(rules_left);
    text
}

fn rejection_text(reason: &RejectReason) -> String {
    match reason {
        RejectReason::Busy => "Another change is still in progress. Try again in a moment.".into(),
        RejectReason::UnsupportedOs => {
            "This Windows version is not supported. Game Optimizer needs Windows 11 24H2 or later."
                .into()
        }
        RejectReason::UnsupportedProtocolVersion => {
            "The service and this app are different versions. Reinstall Game Optimizer.".into()
        }
        RejectReason::GamesUnavailable => "The game list is unavailable.".into(),
        RejectReason::JournalUnavailable => {
            "Optimisation is unavailable because the recovery journal cannot be used. See the message on the home screen.".into()
        }
        RejectReason::Invalid(text) => text.clone(),
    }
}

fn journal_problem() -> &'static str {
    "Optimisation is unavailable because the recovery journal cannot be used. Changes made by an earlier session may not have been restored. An administrator should fix or delete %ProgramData%\\GameOptimizer\\journal\\journal.json and then restart the Game Optimizer service."
}

/// Why the game list cannot be used, if it cannot.
fn games_problem(issues: &[ServiceIssue]) -> Option<&'static str> {
    if issues.contains(&ServiceIssue::DataFolderUnavailable) {
        Some(
            "The service could not secure its data folder, so the game list is unavailable. Reinstall the service as an administrator.",
        )
    } else if issues.contains(&ServiceIssue::GameListUnreadable) {
        Some(
            "The game list file could not be read and has been left unchanged. An administrator can fix or delete profiles.json in %ProgramData%\\GameOptimizer.",
        )
    } else {
        None
    }
}

/// Whether the service follows a game in this state, so foreground and
/// audio reports are wanted.
fn follows_game(state: CoreState) -> bool {
    matches!(state, CoreState::Active | CoreState::AttentionRequired)
}

fn apply_status(ui: &MainWindow, status: &ServiceStatus) {
    ui.set_service_connected(true);
    ui.set_os_supported(status.os_supported);
    ui.set_session_state(ui_state(status.state));
    ui.set_restore_blocked(status.issues.contains(&ServiceIssue::UnrestorableChanges));
    // Foreground context only while the service follows a game (ADR-018).
    let following = follows_game(status.state);
    crate::foreground::watch_for(status.session_id.filter(|_| following));
    ui.set_status_detail(status_text(status).into());
    apply_network_status(ui, status.network.as_ref());
    match games_problem(&status.issues) {
        Some(problem) => {
            ui.set_games_available(false);
            ui.set_games_note(problem.into());
        }
        None => ui.set_games_available(true),
    }
    if ui.get_exit_pending() && status.state == CoreState::Idle {
        let _ = slint::quit_event_loop();
    }
}

/// Shows the answer to a network command in the network panel.
fn apply_network_answer(ui: &MainWindow, outcome: Outcome, text: String) {
    if let Outcome::NetworkPreview(preview) = outcome {
        ui.set_net_preview(names_model(&preview.blocked));
        ui.set_net_preview_more(count(preview.more));
        ui.set_net_preview_kept(count(preview.kept));
        ui.set_net_note("".into());
    } else if !text.is_empty() {
        ui.set_net_note(text.into());
    }
    ui.set_net_preview_loading(false);
}

/// The session's network block, as the status reports it.
fn apply_network_status(ui: &MainWindow, network: Option<&NetworkStatus>) {
    match network {
        Some(network) => {
            ui.set_net_blocking(true);
            ui.set_net_blocked(names_model(&network.blocked));
            ui.set_net_blocked_more(count(network.more));
            ui.set_net_released(network.released);
        }
        None => {
            ui.set_net_blocking(false);
            ui.set_net_blocked(ModelRc::default());
            ui.set_net_blocked_more(0);
            ui.set_net_released(false);
            // The session's list has nothing left to show.
            if ui.get_net_panel() == 2 {
                ui.set_net_panel(0);
            }
        }
    }
}

fn names_model(names: &[String]) -> ModelRc<SharedString> {
    let rows: Vec<SharedString> = names.iter().map(|n| n.as_str().into()).collect();
    ModelRc::new(VecModel::from(rows))
}

fn count(n: u32) -> i32 {
    i32::try_from(n).unwrap_or(i32::MAX)
}

fn apply_games(ui: &MainWindow, games: &[GameSummary]) {
    let rows: Vec<GameRow> = games
        .iter()
        .map(|g| GameRow {
            id: g.id.as_str().into(),
            name: g.display_name.as_str().into(),
            executable: g.executables.join(", ").into(),
        })
        .collect();
    ui.set_games(ModelRc::new(VecModel::from(rows)));
}

fn show_disconnected(ui: &Weak<MainWindow>, version_mismatch: bool) {
    let detail = if version_mismatch {
        rejection_text(&RejectReason::UnsupportedProtocolVersion)
    } else {
        "The Game Optimizer service is not running, so optimisation is unavailable. Install or start the service."
            .to_owned()
    };
    let _ = ui.upgrade_in_event_loop(move |ui| {
        ui.set_service_connected(false);
        ui.set_session_state(SessionState::Idle);
        crate::foreground::watch_for(None);
        ui.set_status_detail(detail.into());
        ui.set_games(ModelRc::default());
        apply_network_status(&ui, None);
        // A preview cannot arrive any more.
        ui.set_net_panel(0);
        ui.set_net_preview_loading(false);
        // Nothing more can be restored from here; the service owns the
        // session and restores it itself when it stops.
        if ui.get_exit_pending() {
            let _ = slint::quit_event_loop();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use optimizer_core::protocol::SessionGame;

    fn status(state: CoreState, os_supported: bool) -> ServiceStatus {
        ServiceStatus {
            state,
            ..ServiceStatus::idle(os_supported)
        }
    }

    fn game(running: bool) -> Option<SessionGame> {
        Some(SessionGame {
            id: "racer".into(),
            display_name: "Racer".into(),
            running,
            foreground: false,
        })
    }

    #[test]
    fn active_without_modules_says_nothing_changed() {
        let text = status_text(&status(CoreState::Active, true));
        assert!(text.starts_with("Session active."));
        assert!(text.contains("nothing on the system was changed"));
    }

    #[test]
    fn active_text_says_what_the_background_policy_did() {
        let mut s = status(CoreState::Active, true);
        let report = ModuleReport::from_counts;
        s.modules = vec![
            report(ModuleId::ProcessEcoqos, 0, 2, 0),
            report(ModuleId::ProcessPriority, 0, 2, 0),
        ];
        assert!(status_text(&s).contains("any that start are throttled then"));
        // Without game detection nothing is throttled later, so it is not
        // promised.
        s.issues = vec![ServiceIssue::DetectionUnavailable];
        let text = status_text(&s);
        assert!(text.contains("No background apps were throttled."));
        assert!(!text.contains("throttled then"), "{text}");
        s.issues.clear();
        s.modules = vec![
            report(ModuleId::ProcessEcoqos, 2, 0, 0),
            report(ModuleId::ProcessPriority, 1, 1, 0),
        ];
        let text = status_text(&s);
        assert!(
            text.contains("EcoQoS set on 2 background apps, priority lowered on 1 background app."),
            "{text}"
        );
        assert!(!text.contains("could not"));
        s.modules[1] = report(ModuleId::ProcessPriority, 1, 0, 1);
        assert!(status_text(&s).contains("Some changes could not be made"));

        s.modules = vec![report(ModuleId::PowerScheme, 1, 0, 0)];
        assert!(status_text(&s).contains("High Performance power plan on."));
        s.modules = vec![report(ModuleId::PowerScheme, 0, 1, 0)];
        let text = status_text(&s);
        assert!(
            text.contains("Nothing on the system needed changing."),
            "{text}"
        );
        assert!(text.contains("power plan was left as it is"), "{text}");
    }

    #[test]
    fn active_text_says_what_the_network_block_did() {
        let mut s = status(CoreState::Active, true);
        let report = ModuleReport::from_counts;
        s.modules = vec![report(ModuleId::NetworkBlocklist, 12, 140, 0)];
        let text = status_text(&s);
        assert!(text.contains("Internet cut for 12 programs."), "{text}");
        assert!(!text.contains("background apps"), "{text}");
        s.modules = vec![report(ModuleId::NetworkBlocklist, 0, 0, 1)];
        assert!(status_text(&s).contains("Internet isolation could not start"));
        s.modules = vec![report(ModuleId::NetworkBlocklist, 3, 0, 1)];
        assert!(status_text(&s).contains("Some programs could not be cut off"));
        s.modules = vec![report(ModuleId::WindowsUpdate, 1, 0, 0)];
        assert!(status_text(&s).contains("Windows Update paused."));
        s.modules = vec![report(ModuleId::WindowsUpdate, 0, 0, 1)];
        assert!(status_text(&s).contains("could not be paused"));
        // Rules left behind are mentioned whatever the state.
        let mut idle = status(CoreState::Idle, true);
        idle.issues = vec![ServiceIssue::NetworkRulesLeft];
        assert!(status_text(&idle).contains("Restarting the PC removes it."));
    }

    #[test]
    fn active_text_follows_the_game() {
        let mut s = status(CoreState::Active, true);
        s.game = game(true);
        assert!(status_text(&s).starts_with("Following Racer."));
        s.game = game(false);
        assert!(
            status_text(&s).starts_with("Racer has closed. Settings are restored in 30 seconds")
        );
        let mut choosing = status(CoreState::Active, true);
        choosing.choosing_game = true;
        assert!(status_text(&choosing).starts_with("Several games from your list are running."));
        s.issues = vec![ServiceIssue::DetectionUnavailable];
        assert!(status_text(&s).contains("Game detection is unavailable"));
    }

    #[test]
    fn an_unusable_journal_is_explained_when_idle() {
        let mut s = status(CoreState::Idle, true);
        s.issues = vec![ServiceIssue::JournalUnavailable];
        let text = status_text(&s);
        assert!(text.contains("recovery journal"));
        // The two things an administrator needs: where, and that a restart follows.
        assert!(text.contains("journal\\journal.json") && text.contains("restart"));
        assert!(text.contains("may not have been restored"));
        assert!(rejection_text(&RejectReason::JournalUnavailable).contains("recovery journal"));
    }

    #[test]
    fn a_missing_data_folder_is_blamed_before_the_journal() {
        let mut s = status(CoreState::Idle, true);
        s.issues = vec![
            ServiceIssue::DataFolderUnavailable,
            ServiceIssue::JournalUnavailable,
        ];
        let text = status_text(&s);
        assert!(text.contains("data folder"), "{text}");
        assert!(!text.contains("journal cannot be used"), "{text}");
        // Deleting the folder would delete the record of the original state.
        assert!(text.contains("Do not delete") && text.contains("may not have been restored"));
    }

    #[test]
    fn changes_this_version_cannot_undo_are_not_offered_a_retry() {
        let mut s = status(CoreState::AttentionRequired, true);
        assert!(status_text(&s).contains("try again"));
        s.issues = vec![ServiceIssue::UnrestorableChanges];
        let text = status_text(&s);
        assert!(
            text.contains("cannot undo") && !text.contains("try again"),
            "{text}"
        );
    }

    #[test]
    fn unsupported_os_is_explained_when_idle() {
        assert!(status_text(&status(CoreState::Idle, false)).contains("not supported"));
        assert_eq!(
            status_text(&status(CoreState::Idle, true)),
            "Your system is ready for optimisation."
        );
    }

    #[test]
    fn game_list_problems_are_explained() {
        assert!(games_problem(&[]).is_none());
        assert!(games_problem(&[ServiceIssue::DetectionUnavailable]).is_none());
        assert!(
            games_problem(&[ServiceIssue::GameListUnreadable])
                .unwrap()
                .contains("profiles.json")
        );
    }

    #[test]
    fn a_different_protocol_version_ends_the_connection() {
        let mut pending = HashMap::new();
        let message = ServerMessage::Status {
            protocol_version: 1,
            status: ServiceStatus::idle(true),
        };
        let mut following = true;
        assert_eq!(
            apply_message(&Weak::default(), message, &mut pending, &mut following),
            Err(End::VersionMismatch)
        );
    }

    #[test]
    fn audio_is_reported_while_a_game_is_followed() {
        let mut pending = HashMap::new();
        let mut following = false;
        let mut status = ServiceStatus::idle(true);
        for (state, expected) in [
            (CoreState::Active, true),
            (CoreState::AttentionRequired, true),
            (CoreState::Restoring, false),
            (CoreState::Idle, false),
        ] {
            status.state = state;
            let message = ServerMessage::status(status.clone());
            apply_message(&Weak::default(), message, &mut pending, &mut following).unwrap();
            assert_eq!(following, expected, "{state:?}");
        }
    }

    #[test]
    fn audio_reports_list_every_session_in_order() {
        let mut found = AudioSessions::default();
        found.insert(30, AudioState::Idle);
        found.insert(10, AudioState::Active);
        assert_eq!(
            audio_report(&found),
            Command::ReportAudio {
                sessions: vec![
                    AudioUse {
                        pid: 10,
                        playing: true
                    },
                    AudioUse {
                        pid: 30,
                        playing: false
                    },
                ]
            }
        );
    }

    #[test]
    fn every_core_state_maps_to_a_ui_state() {
        assert_eq!(
            ui_state(CoreState::AttentionRequired),
            SessionState::Attention
        );
        assert_eq!(ui_state(CoreState::Active), SessionState::Active);
    }
}
