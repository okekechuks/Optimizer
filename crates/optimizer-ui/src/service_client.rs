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
    Outcome, PIPE_NAME, PROTOCOL_VERSION, RejectReason, Request, RestoreReport, ServerMessage,
    ServiceIssue, ServiceStatus,
};
use optimizer_core::session::SessionState as CoreState;
use process_engine::{AudioSessions, AudioState};
use slint::{ModelRc, SharedString, VecModel, Weak};
use tokio::io::WriteHalf;
use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeClient};
use tokio::sync::mpsc;
use tokio::time::MissedTickBehavior;

use crate::{GameRow, MainWindow, ReportVerdict, SessionState};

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
                Answer::Network => apply_network_answer(&ui, text),
                Answer::Home if !text.is_empty() => ui.set_status_detail(text.into()),
                Answer::Home | Answer::Silent => {}
            });
        }
    }
    Ok(())
}

/// "1 background app", "3 background apps".
fn plural(n: u32, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}

fn apps(n: u32) -> String {
    plural(n, "background app", "background apps")
}

fn programs(n: u32) -> String {
    plural(n, "program", "programs")
}

fn changes(n: u32) -> String {
    plural(n, "change", "changes")
}

/// "it was" for one, "they were" for more.
fn was(n: u32) -> &'static str {
    if n == 1 { "was" } else { "were" }
}

/// What one module reported, or nothing when it is not in the report.
#[derive(Clone, Copy, Default)]
struct Tally {
    present: bool,
    changed: u32,
    skipped: u32,
    failed: u32,
}

fn tally(modules: &[ModuleReport], id: ModuleId) -> Tally {
    modules
        .iter()
        .find(|m| m.module == id)
        .map_or_else(Tally::default, |m| Tally {
            present: true,
            changed: m.changed,
            skipped: m.skipped,
            failed: m.failed,
        })
}

/// How the session's start went, for the title and colour (GO-065). Full
/// when nothing failed, partial when something failed but something was
/// changed, failed when something failed and nothing was changed. A module
/// that left everything alone is not a failure.
pub fn session_verdict(modules: &[ModuleReport]) -> ReportVerdict {
    let failed = modules.iter().any(|m| m.failed > 0);
    let changed = modules.iter().any(|m| m.changed > 0);
    match (failed, changed) {
        (false, _) => ReportVerdict::Full,
        (true, true) => ReportVerdict::Partial,
        (true, false) => ReportVerdict::Failed,
    }
}

/// What the service reports it changed, in words. Only what it reports:
/// nothing is claimed that the service did not do (ADR-011). `watching` is
/// whether the service still sees programs start, which background
/// throttling of later programs needs.
///
/// A session that was not fully applied says so first, then what was done,
/// what was left alone, and what failed, with counts (GO-065).
fn modules_text(modules: &[ModuleReport], watching: bool) -> String {
    if modules.is_empty() {
        // Some toggles are shown but not yet applied by the service.
        return "None of the optimisations this version can apply are turned on, so nothing on the system was changed.".into();
    }
    let eco = tally(modules, ModuleId::ProcessEcoqos);
    let priority = tally(modules, ModuleId::ProcessPriority);
    let power = tally(modules, ModuleId::PowerScheme);
    let net = tally(modules, ModuleId::NetworkBlocklist);
    let updates = tally(modules, ModuleId::WindowsUpdate);
    let trim = tally(modules, ModuleId::MemoryTrim);
    // The hardware switches (ADR-026, ADR-040, ADR-042): what each did when
    // it changed something, and its name when it did not.
    let hardware = [
        (
            tally(modules, ModuleId::Nagle),
            "Nagle delay off",
            "Nagle setting",
        ),
        (
            tally(modules, ModuleId::WifiPower),
            "Wi-Fi at maximum performance",
            "Wi-Fi power setting",
        ),
        (
            tally(modules, ModuleId::GpuPreference),
            "high-performance GPU set for the game",
            "GPU preference",
        ),
        (
            tally(modules, ModuleId::DiskSleep),
            "hard disks kept spinning",
            "Hard disk setting",
        ),
    ];
    let verdict = session_verdict(modules);
    let failures = verdict != ReportVerdict::Full;

    let mut done = Vec::new();
    if power.changed > 0 {
        done.push("High Performance power plan on".to_owned());
    }
    if updates.changed > 0 {
        done.push("Windows Update paused".to_owned());
    }
    if net.changed > 0 {
        done.push(format!("internet cut for {}", programs(net.changed)));
    }
    for (count, did, _) in &hardware {
        if count.changed > 0 {
            done.push((*did).to_owned());
        }
    }
    if eco.changed > 0 {
        done.push(format!("EcoQoS on {}", apps(eco.changed)));
    }
    // The home card has room for about five lines, so the second count
    // leans on the first: "EcoQoS on 82 background apps, lower priority
    // on 73".
    if priority.changed > 0 && eco.changed > 0 {
        done.push(format!("lower priority on {}", priority.changed));
    } else if priority.changed > 0 {
        done.push(format!("lower priority on {}", apps(priority.changed)));
    }
    if trim.changed > 0 && eco.changed + priority.changed > 0 {
        done.push(format!("memory trimmed on {}", trim.changed));
    } else if trim.changed > 0 {
        done.push(format!("memory trimmed on {}", apps(trim.changed)));
    }
    let background_on = eco.present || priority.present || trim.present;
    let mut text = match verdict {
        ReportVerdict::Partial => "Partly applied. ".to_owned(),
        ReportVerdict::Failed => "Nothing could be applied. ".to_owned(),
        ReportVerdict::Full => String::new(),
    };
    if !done.is_empty() {
        let joined = done.join(", ");
        let mut chars = joined.chars();
        let first = chars
            .next()
            .map(|c| c.to_uppercase().collect::<String>())
            .unwrap_or_default();
        text.push_str(&format!("{first}{}.", chars.as_str()));
    } else if !failures && background_on && watching {
        text.push_str(
            "No background apps needed throttling so far; any that start are throttled then.",
        );
    } else if !failures && background_on {
        text.push_str("No background apps were throttled.");
    } else if !failures {
        text.push_str("Nothing on the system needed changing.");
    }
    // What was left alone, so a count that looks small is not a surprise.
    let left_alone = eco.skipped.max(priority.skipped);
    if eco.changed + priority.changed > 0 && left_alone > 0 {
        text.push_str(&format!(
            " {} {} left alone.",
            apps(left_alone),
            was(left_alone)
        ));
    }
    // True whatever the block's scope: a session that cuts only the app
    // updaters leaves every other program online too.
    if net.changed > 0 && net.skipped > 0 {
        text.push_str(&format!(
            " {} other {} the internet.",
            net.skipped,
            if net.skipped == 1 {
                "program keeps"
            } else {
                "programs keep"
            }
        ));
    }
    if power.present && power.changed == 0 && power.failed == 0 {
        text.push_str(" Power plan unchanged (see the service log).");
    }
    if updates.present && updates.changed == 0 && updates.failed == 0 {
        text.push_str(" Windows Update unchanged (see the service log).");
    }
    // What failed, and that a failed change was left as it was.
    if net.failed > 0 && net.changed == 0 {
        text.push_str(
            " Internet isolation could not start, so no program was cut off (see the service log).",
        );
    } else if net.failed > 0 {
        text.push_str(&format!(
            " {} could not be cut off and {} the internet.",
            programs(net.failed),
            if net.failed == 1 { "keeps" } else { "keep" }
        ));
    }
    if updates.failed > 0 {
        text.push_str(" Windows Update could not be paused (see the service log).");
    }
    for (count, _, name) in &hardware {
        if count.failed > 0 {
            text.push_str(&format!(
                " {name} could not be changed and was left as it was."
            ));
        }
    }
    if power.failed > 0 {
        text.push_str(" The power plan could not be changed and was left as it was.");
    }
    let left = |n: u32| {
        if n == 1 {
            "it was left as it was"
        } else {
            "they were left as they were"
        }
    };
    if eco.failed > 0 {
        text.push_str(&format!(
            " EcoQoS could not be set on {}; {}.",
            apps(eco.failed),
            left(eco.failed)
        ));
    }
    if priority.failed > 0 {
        text.push_str(&format!(
            " Priority could not be lowered on {}; {}.",
            apps(priority.failed),
            left(priority.failed)
        ));
    }
    if trim.failed > 0 {
        text.push_str(&format!(
            " Memory could not be trimmed on {}.",
            apps(trim.failed)
        ));
    }
    // The verdict ends in a space and a sentence after it starts with one.
    text.replace("  ", " ").trim().to_owned()
}

/// What a Stop, or the recovery at service start, put back, in words
/// (GO-065). Only what the service counted.
fn restore_text(restore: &RestoreReport) -> String {
    let mut parts = Vec::new();
    if restore.restored > 0 {
        parts.push(format!(
            "Settings restored: {} put back.",
            changes(restore.restored)
        ));
    } else if restore.remaining == 0 {
        parts.push("Nothing was put back.".to_owned());
    }
    if restore.not_restorable > 0 {
        let n = restore.not_restorable;
        parts.push(format!(
            "{} {} left as {} because the program closed or its setting changed (see the service log).",
            changes(n),
            was(n),
            if n == 1 { "it is" } else { "they are" }
        ));
    }
    if restore.remaining > 0 {
        parts.push(format!(
            "{} could not be put back yet.",
            changes(restore.remaining)
        ));
    }
    parts.join(" ")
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

/// Said when the session's network block ended without being asked to. It
/// may have been the whole block or only the updaters' (ADR-041).
const BLOCK_ENDED: &str = "The network block ended: Windows no longer holds its rules.";
/// The same when a rule may be left, so it cannot be said that none is held.
const BLOCK_ENDED_LEFT: &str = "The network block ended.";
/// Said when another program's rules override the block (GO-047).
const BLOCK_OVERRIDDEN: &str = "Another firewall may let blocked programs online.";

/// What the other modules did, for a session whose network block has ended:
/// the network module's counts no longer say what is so. Empty when they
/// changed nothing and nothing failed, as "nothing needed changing" would not
/// be true of such a session.
fn without_network(modules: &[ModuleReport], watching: bool) -> String {
    let others: Vec<ModuleReport> = modules
        .iter()
        .filter(|m| m.module != ModuleId::NetworkBlocklist)
        .cloned()
        .collect();
    if others.iter().any(|m| m.changed > 0 || m.failed > 0) {
        modules_text(&others, watching)
    } else {
        String::new()
    }
}

/// The verdict shown for a session, for the title and colour. A session whose
/// network block has ended is never a full success.
fn shown_verdict(status: &ServiceStatus) -> ReportVerdict {
    let verdict = session_verdict(&status.modules);
    let weakened = status.issues.contains(&ServiceIssue::NetworkRulesLost)
        || status
            .issues
            .contains(&ServiceIssue::NetworkRulesOverridden);
    if verdict == ReportVerdict::Full && weakened {
        ReportVerdict::Partial
    } else {
        verdict
    }
}

pub fn status_text(status: &ServiceStatus) -> String {
    let watching = !status.issues.contains(&ServiceIssue::DetectionUnavailable);
    let block_ended = status.issues.contains(&ServiceIssue::NetworkRulesLost);
    let applied = if block_ended {
        without_network(&status.modules, watching)
    } else {
        modules_text(&status.modules, watching)
    };
    // After a Stop the modules are gone, so what was put back comes from the
    // restore report (GO-065).
    let restore = status.restore.as_ref().map(restore_text);
    let ready = match &restore {
        Some(done) => format!("{done} Your system is ready for optimisation."),
        None => "Your system is ready for optimisation.".to_owned(),
    };
    let needs_restore = match &restore {
        Some(done) => format!("{done} Select Restore settings to try again."),
        None => {
            "Some changes could not be applied or restored. Select Restore settings to try again."
                .to_owned()
        }
    };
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
        CoreState::Idle => ready.as_str(),
        CoreState::Preparing => "Checking which optimisations can be applied.",
        CoreState::Active => applied.as_str(),
        CoreState::Restoring => "Returning settings to their previous values.",
        CoreState::AttentionRequired
            if status.issues.contains(&ServiceIssue::UnrestorableChanges) =>
        {
            "Changes made by another version of Game Optimizer are still in effect, and this version cannot undo them. Install the version that made them, or ask an administrator to check the recovery journal in %ProgramData%\\GameOptimizer\\journal."
        }
        CoreState::AttentionRequired => needs_restore.as_str(),
    };
    let (rules_left, ended) = if status.issues.contains(&ServiceIssue::NetworkRulesLeft) {
        (
            " Windows may still hold a network rule of Game Optimizer, so a program may stay offline. Restarting the PC removes it.",
            BLOCK_ENDED_LEFT,
        )
    } else {
        ("", BLOCK_ENDED)
    };
    if status.state == CoreState::AttentionRequired && block_ended {
        return format!("{ended} {base}{rules_left}");
    }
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
        // Nothing follows new processes then, so what is blocked stays blocked
        // and nothing is added to it.
        let cut = status
            .modules
            .iter()
            .any(|m| m.module == ModuleId::NetworkBlocklist && m.changed > 0);
        if cut && !block_ended {
            text.push_str(" No further programs will be cut off.");
        }
        text.push_str(
            " Game detection is unavailable, so settings will not be restored automatically when the game closes.",
        );
    }
    text.push_str(rules_left);
    if block_ended {
        // First, as a text too long for the home card loses its end. With no
        // other module to report, the text above can hold a double space.
        text = format!("{ended} Stop and Start again to block. {}", text.trim_end())
            .replace("  ", " ");
    } else if status
        .issues
        .contains(&ServiceIssue::NetworkRulesOverridden)
    {
        // First, for the same reason.
        text = format!("{BLOCK_OVERRIDDEN} {}", text.trim_end()).replace("  ", " ");
    }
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
    ui.set_report_verdict(shown_verdict(status));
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

/// Shows why a network command was refused, in the network panel.
fn apply_network_answer(ui: &MainWindow, text: String) {
    if !text.is_empty() {
        ui.set_net_note(text.into());
    }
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
            ui.set_show_offline(false);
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
    use crate::settings::UiSettings;
    use crate::ui_tests::{
        click, control, controls, main_window, press, property, recording, shows, tab_to,
    };
    use i_slint_backend_testing::AccessibleRole;
    use i_slint_core::accessibility::{AccessibilityAction, AccessibleStringProperty};
    use optimizer_core::protocol::SessionGame;
    use slint::platform::Key;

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
        assert!(!text.contains("No further programs"), "{text}");
        let throttle_only = s.modules.clone();
        s.modules = vec![ModuleReport::from_counts(
            ModuleId::NetworkBlocklist,
            3,
            0,
            0,
        )];
        let text = status_text(&s);
        assert!(
            text.contains("No further programs will be cut off."),
            "{text}"
        );
        s.modules = throttle_only;
        s.issues.clear();
        s.modules = vec![
            report(ModuleId::ProcessEcoqos, 2, 0, 0),
            report(ModuleId::ProcessPriority, 1, 1, 0),
        ];
        let text = status_text(&s);
        assert!(
            text.contains("EcoQoS on 2 background apps, lower priority on 1."),
            "{text}"
        );
        assert!(!text.contains("could not"));
        s.modules[1] = report(ModuleId::ProcessPriority, 1, 0, 1);
        let text = status_text(&s);
        assert!(
            text.contains(
                "Priority could not be lowered on 1 background app; it was left as it was."
            ),
            "{text}"
        );

        s.modules = vec![report(ModuleId::PowerScheme, 1, 0, 0)];
        assert!(status_text(&s).contains("High Performance power plan on."));
        s.modules = vec![report(ModuleId::PowerScheme, 0, 1, 0)];
        let text = status_text(&s);
        assert!(
            text.contains("Nothing on the system needed changing."),
            "{text}"
        );
        assert!(
            text.contains("Power plan unchanged (see the service log)."),
            "{text}"
        );
        // Without EcoQoS the priority count says what it counts.
        s.modules = vec![report(ModuleId::ProcessPriority, 3, 0, 0)];
        assert!(status_text(&s).contains("Lower priority on 3 background apps."));

        // The memory trim (ADR-049), alone and with the throttle.
        s.modules = vec![report(ModuleId::MemoryTrim, 4, 1, 0)];
        let text = status_text(&s);
        assert!(
            text.contains("Memory trimmed on 4 background apps."),
            "{text}"
        );
        s.modules = vec![
            report(ModuleId::ProcessEcoqos, 2, 0, 0),
            report(ModuleId::ProcessPriority, 2, 0, 0),
            report(ModuleId::MemoryTrim, 2, 0, 1),
        ];
        let text = status_text(&s);
        assert!(
            text.contains("EcoQoS on 2 background apps, lower priority on 2, memory trimmed on 2."),
            "{text}"
        );
        assert!(
            text.contains("Memory could not be trimmed on 1 background app."),
            "{text}"
        );
        // Started with nothing to trim yet, it says later ones will be.
        s.modules = vec![report(ModuleId::MemoryTrim, 0, 0, 0)];
        assert!(status_text(&s).contains("No background apps needed"));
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
        assert!(status_text(&s).contains("1 program could not be cut off and keeps the internet."));
        s.modules = vec![
            report(ModuleId::Nagle, 1, 0, 0),
            report(ModuleId::WifiPower, 0, 1, 0),
            report(ModuleId::DiskSleep, 0, 0, 1),
        ];
        let text = status_text(&s);
        assert!(text.contains("Nagle delay off"), "{text}");
        assert!(!text.contains("Wi-Fi"), "{text}");
        assert!(
            text.contains("Hard disk setting could not be changed"),
            "{text}"
        );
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
    fn a_block_that_ended_on_its_own_is_said_plainly() {
        let mut s = status(CoreState::Active, true);
        let report = ModuleReport::from_counts;
        // As the service reports it: nothing is blocked any more.
        s.modules = vec![report(ModuleId::NetworkBlocklist, 0, 140, 0)];
        s.issues = vec![ServiceIssue::NetworkRulesLost];
        assert_eq!(
            status_text(&s),
            "The network block ended: Windows no longer holds its rules. Stop and Start again to block. Session active."
        );
        assert_eq!(shown_verdict(&s), ReportVerdict::Partial);
        // What else the session did is still said, and nothing of the block.
        s.modules.push(report(ModuleId::WindowsUpdate, 1, 0, 0));
        let text = status_text(&s);
        assert!(
            text.ends_with("Session active. Windows Update paused."),
            "{text}"
        );
        // With a rule left behind, it is not said that Windows holds none.
        s.modules.pop();
        s.issues.push(ServiceIssue::NetworkRulesLeft);
        let text = status_text(&s);
        assert!(
            text.starts_with(
                "The network block ended. Stop and Start again to block. Session active. Windows may still hold"
            ),
            "{text}"
        );
        s.issues.clear();
        assert_eq!(shown_verdict(&s), ReportVerdict::Full);
    }

    #[test]
    fn a_block_another_firewall_overrides_is_said_first() {
        let mut s = status(CoreState::Active, true);
        s.modules = vec![ModuleReport::from_counts(
            ModuleId::NetworkBlocklist,
            3,
            140,
            0,
        )];
        let plain = status_text(&s);
        assert_eq!(shown_verdict(&s), ReportVerdict::Full);
        s.issues = vec![ServiceIssue::NetworkRulesOverridden];
        let text = status_text(&s);
        assert_eq!(
            text,
            format!("Another firewall may let blocked programs online. {plain}")
        );
        assert_eq!(shown_verdict(&s), ReportVerdict::Partial);
        // A block that has ended says that instead.
        s.issues.push(ServiceIssue::NetworkRulesLost);
        assert!(!status_text(&s).contains("Another firewall"));
        // Not while idle.
        let mut idle = status(CoreState::Idle, true);
        idle.issues = vec![ServiceIssue::NetworkRulesOverridden];
        assert!(!status_text(&idle).contains("Another firewall"));
    }

    #[test]
    fn the_verdict_tells_full_success_from_partial_and_failed() {
        let report = ModuleReport::from_counts;
        assert_eq!(session_verdict(&[]), ReportVerdict::Full);
        // Leaving things alone is not a failure.
        assert_eq!(
            session_verdict(&[
                report(ModuleId::PowerScheme, 0, 1, 0),
                report(ModuleId::ProcessEcoqos, 0, 4, 0),
            ]),
            ReportVerdict::Full
        );
        assert_eq!(
            session_verdict(&[
                report(ModuleId::PowerScheme, 1, 0, 0),
                report(ModuleId::WindowsUpdate, 0, 0, 1),
            ]),
            ReportVerdict::Partial
        );
        // A module that changed some and failed some is partial on its own.
        assert_eq!(
            session_verdict(&[report(ModuleId::NetworkBlocklist, 3, 0, 1)]),
            ReportVerdict::Partial
        );
        assert_eq!(
            session_verdict(&[
                report(ModuleId::PowerScheme, 0, 1, 0),
                report(ModuleId::NetworkBlocklist, 0, 0, 1),
            ]),
            ReportVerdict::Failed
        );
    }

    #[test]
    fn a_session_not_fully_applied_says_so_first_with_counts() {
        let mut s = status(CoreState::Active, true);
        let report = ModuleReport::from_counts;
        s.modules = vec![
            report(ModuleId::PowerScheme, 1, 0, 0),
            report(ModuleId::WindowsUpdate, 0, 0, 1),
            report(ModuleId::ProcessEcoqos, 5, 0, 2),
        ];
        let text = status_text(&s);
        assert!(
            text.starts_with("Session active. Partly applied. "),
            "{text}"
        );
        assert!(text.contains("High Performance power plan on, EcoQoS on 5 background apps."));
        assert!(
            text.contains("Windows Update could not be paused"),
            "{text}"
        );
        assert!(
            text.contains(
                "EcoQoS could not be set on 2 background apps; they were left as they were."
            ),
            "{text}"
        );

        // Nothing changed and something failed: no claim that nothing needed
        // changing, even with a module that only left things alone first.
        s.modules = vec![
            report(ModuleId::PowerScheme, 0, 1, 0),
            report(ModuleId::NetworkBlocklist, 0, 0, 1),
        ];
        let text = status_text(&s);
        assert!(text.contains("Nothing could be applied."), "{text}");
        assert!(!text.contains("needed changing"), "{text}");
        assert!(text.contains("Power plan unchanged"), "{text}");
        assert!(
            text.contains("Internet isolation could not start"),
            "{text}"
        );
    }

    #[test]
    fn what_was_left_alone_is_counted() {
        let mut s = status(CoreState::Active, true);
        let report = ModuleReport::from_counts;
        s.modules = vec![
            report(ModuleId::ProcessEcoqos, 2, 3, 0),
            report(ModuleId::ProcessPriority, 2, 3, 0),
            report(ModuleId::NetworkBlocklist, 12, 140, 0),
            report(ModuleId::WindowsUpdate, 0, 1, 0),
        ];
        let text = status_text(&s);
        assert!(
            text.contains("3 background apps were left alone."),
            "{text}"
        );
        assert!(
            text.contains("140 other programs keep the internet."),
            "{text}"
        );
        assert!(text.contains("Windows Update unchanged"), "{text}");
        // All of it is a full success: nothing failed.
        assert!(!text.contains("Partly applied"), "{text}");
        s.modules = vec![report(ModuleId::ProcessEcoqos, 1, 1, 0)];
        assert!(status_text(&s).contains("1 background app was left alone."));
    }

    #[test]
    fn what_a_stop_put_back_is_said_after_it() {
        let restored = RestoreReport {
            restored: 14,
            not_restorable: 0,
            remaining: 0,
        };
        let mut s = status(CoreState::Idle, true);
        assert_eq!(status_text(&s), "Your system is ready for optimisation.");
        s.restore = Some(restored);
        assert_eq!(
            status_text(&s),
            "Settings restored: 14 changes put back. Your system is ready for optimisation."
        );
        s.restore = Some(RestoreReport {
            restored: 1,
            not_restorable: 2,
            remaining: 0,
        });
        let text = status_text(&s);
        assert!(
            text.starts_with(
                "Settings restored: 1 change put back. 2 changes were left as they are"
            ),
            "{text}"
        );
        assert!(text.contains("(see the service log)"), "{text}");
        // Nothing put back at all is not called a restore.
        s.restore = Some(RestoreReport {
            restored: 0,
            not_restorable: 1,
            remaining: 0,
        });
        let text = status_text(&s);
        assert!(
            text.starts_with("Nothing was put back. 1 change was left as it is"),
            "{text}"
        );
    }

    #[test]
    fn a_failed_stop_says_how_much_is_still_to_do() {
        let mut s = status(CoreState::AttentionRequired, true);
        // A failed start has no restore report: the general text.
        assert!(status_text(&s).starts_with("Some changes could not be applied or restored."));
        s.restore = Some(RestoreReport {
            restored: 12,
            not_restorable: 0,
            remaining: 2,
        });
        let text = status_text(&s);
        assert_eq!(
            text,
            "Settings restored: 12 changes put back. 2 changes could not be put back yet. Select Restore settings to try again."
        );
        // Nothing was put back and everything is still to do.
        s.restore = Some(RestoreReport {
            restored: 0,
            not_restorable: 0,
            remaining: 3,
        });
        assert_eq!(
            status_text(&s),
            "3 changes could not be put back yet. Select Restore settings to try again."
        );
    }

    /// The counts of the 19 December Apex Legends session, whose text ran
    /// into the Stop button. The home card has room for about five lines of
    /// about 60 characters.
    #[test]
    fn a_busy_session_fits_the_home_card() {
        let mut s = status(CoreState::Active, true);
        s.game = Some(SessionGame {
            id: "apex".into(),
            display_name: "r5apex_dx12".into(),
            running: true,
            foreground: true,
        });
        let report = ModuleReport::from_counts;
        s.modules = vec![
            report(ModuleId::PowerScheme, 0, 1, 0),
            report(ModuleId::WindowsUpdate, 1, 0, 0),
            report(ModuleId::NetworkBlocklist, 4, 134, 0),
            report(ModuleId::ProcessEcoqos, 82, 16, 0),
            report(ModuleId::ProcessPriority, 73, 16, 0),
        ];
        let text = status_text(&s);
        assert_eq!(
            text,
            "Following r5apex_dx12. Windows Update paused, internet cut for 4 programs, EcoQoS on 82 background apps, lower priority on 73. 16 background apps were left alone. 134 other programs keep the internet. Power plan unchanged (see the service log)."
        );
        assert!(text.chars().count() <= 260, "{}", text.chars().count());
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
        for (state, shown) in [
            (CoreState::Idle, SessionState::Idle),
            (CoreState::Preparing, SessionState::Preparing),
            (CoreState::Active, SessionState::Active),
            (CoreState::Restoring, SessionState::Restoring),
            (CoreState::AttentionRequired, SessionState::Attention),
        ] {
            assert_eq!(ui_state(state), shown, "{state:?}");
        }
    }

    /// GO-037: each state is named on screen and a click does only what it
    /// allows: nothing while the service is still preparing or restoring. The
    /// screen reader and the keyboard are tested below.
    #[test]
    fn each_state_is_named_and_offers_only_what_it_allows() {
        let ui = main_window();
        let sent = recording(&ui, UiSettings::default());
        let start = Command::StartSession {
            throttle_background: true,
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
        for (state, pill, button, command) in [
            (CoreState::Idle, "IDLE", "START OPTIMISATION", Some(start)),
            (CoreState::Preparing, "STARTING", "PREPARING…", None),
            (
                CoreState::Active,
                "ACTIVE",
                "STOP OPTIMISATION",
                Some(Command::StopSession),
            ),
            (CoreState::Restoring, "RESTORING", "RESTORING…", None),
            (
                CoreState::AttentionRequired,
                "ATTENTION",
                "RESTORE SETTINGS",
                Some(Command::StopSession),
            ),
        ] {
            apply_status(&ui, &status(state, true));
            assert!(shows(&ui, pill), "{state:?}");
            click(&ui, &control(&ui, AccessibleRole::Button, button));
            assert_eq!(sent.take(), Vec::from_iter(command), "{state:?}");
        }
    }

    /// GO-045: with isolation on, Start is sent at once, with the apps the
    /// user listed to keep their internet.
    #[test]
    fn isolation_starts_at_once_with_the_saved_list() {
        let ui = main_window();
        let saved = vec!["brave.exe".to_owned()];
        let sent = recording(
            &ui,
            UiSettings {
                keep_online: saved.clone(),
                ..UiSettings::default()
            },
        );
        apply_status(&ui, &status(CoreState::Idle, true));
        ui.set_net_isolate_game(true);
        click(
            &ui,
            &control(&ui, AccessibleRole::Button, "START OPTIMISATION"),
        );
        assert_eq!(
            sent.take(),
            vec![Command::StartSession {
                throttle_background: true,
                high_performance_power: false,
                block_network: true,
                keep_online: saved,
                hold_updates: true,
                disable_nagle: false,
                wifi_max_performance: false,
                gpu_high_performance: false,
                keep_disks_spinning: false,
                trim_background_memory: false,
            }]
        );
    }

    /// GO-037, D3: a disabled button is reported as disabled, and a screen
    /// reader's action on it sends nothing.
    #[test]
    fn a_disabled_button_ignores_a_screen_reader() {
        let ui = main_window();
        let sent = recording(&ui, UiSettings::default());
        let act = |label: &str| {
            let button = control(&ui, AccessibleRole::Button, label);
            button.accessible_action(&AccessibilityAction::Default);
            button
        };
        let enabled = AccessibleStringProperty::Enabled;
        // The action does reach an enabled button.
        apply_status(&ui, &status(CoreState::Active, true));
        act("STOP OPTIMISATION");
        assert_eq!(sent.take(), vec![Command::StopSession]);

        for (state, label) in [
            (CoreState::Preparing, "PREPARING…"),
            (CoreState::Restoring, "RESTORING…"),
        ] {
            apply_status(&ui, &status(state, true));
            let button = act(label);
            assert_eq!(sent.take(), Vec::new(), "{state:?}");
            assert_eq!(property(&button, enabled), "false", "{state:?}");
        }
    }

    /// GO-037, D3: a button that is disabled while it has the keyboard focus
    /// ignores Enter and Space.
    #[test]
    fn a_disabled_button_ignores_the_keyboard() {
        let ui = main_window();
        let sent = recording(&ui, UiSettings::default());
        apply_status(&ui, &status(CoreState::Idle, true));
        let primary = control(&ui, AccessibleRole::Button, "START OPTIMISATION");
        tab_to(&ui, &primary);
        // The key does reach an enabled button.
        press(&ui, Key::Return);
        assert!(matches!(
            sent.take().as_slice(),
            [Command::StartSession { .. }]
        ));

        for (state, key) in [
            (CoreState::Preparing, SharedString::from(Key::Return)),
            (CoreState::Restoring, SharedString::from(" ")),
        ] {
            apply_status(&ui, &status(state, true));
            press(&ui, key);
            assert_eq!(sent.take(), Vec::new(), "{state:?}");
        }
    }

    /// GO-046: both Restore network buttons ask the service to release the
    /// block.
    #[test]
    fn restore_network_sends_the_release_command() {
        let ui = main_window();
        let sent = recording(&ui, UiSettings::default());
        let mut s = status(CoreState::Active, true);
        let block = |released| {
            Some(NetworkStatus {
                blocked: vec!["updater.exe".into()],
                more: 0,
                released,
            })
        };
        s.network = block(false);
        apply_status(&ui, &s);

        // The button on the home screen.
        let home = control(&ui, AccessibleRole::Button, "Restore network");
        click(&ui, &home);
        assert_eq!(sent.take(), vec![Command::ReleaseNetwork]);
        // The one under the list of what is offline, which comes later in the
        // markup than the home screen's.
        click(&ui, &control(&ui, AccessibleRole::Button, "Show"));
        assert!(ui.get_show_offline());
        let mut both = controls(&ui, AccessibleRole::Button, "Restore network");
        assert_eq!(both.len(), 2);
        click(&ui, &both.remove(1));
        assert_eq!(sent.take(), vec![Command::ReleaseNetwork]);

        // Released: neither is offered any more.
        s.network = block(true);
        apply_status(&ui, &s);
        assert!(controls(&ui, AccessibleRole::Button, "Restore network").is_empty());
    }
}
