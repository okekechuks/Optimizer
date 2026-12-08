//! Connection to the Game Optimizer service (GO-016/GO-017).
//!
//! Runs on its own thread with a small Tokio runtime. The UI sends fixed
//! commands through a channel; everything the window shows about the
//! session comes from status messages sent by the service. The UI never
//! decides on its own that an optimisation succeeded.

use std::time::Duration;

use optimizer_core::frame;
use optimizer_core::protocol::{
    Command, Outcome, PIPE_NAME, PROTOCOL_VERSION, RejectReason, Request, ServerMessage,
    ServiceStatus,
};
use optimizer_core::session::SessionState as CoreState;
use slint::Weak;
use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeClient};
use tokio::sync::mpsc;

use crate::{MainWindow, SessionState};

const ERROR_PIPE_BUSY: i32 = 231;
const MAX_RETRY_DELAY: Duration = Duration::from_secs(10);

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
}

async fn connection_loop(ui: Weak<MainWindow>, mut commands: mpsc::UnboundedReceiver<Command>) {
    let mut delay = Duration::from_millis(500);
    loop {
        if let Some(pipe) = connect().await {
            delay = Duration::from_millis(500);
            let ui_closed = run_session(&ui, pipe, &mut commands).await;
            if ui_closed {
                return;
            }
        }
        show_disconnected(&ui);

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

/// Returns true if the UI has closed its side (stop everything).
async fn run_session(
    ui: &Weak<MainWindow>,
    pipe: NamedPipeClient,
    commands: &mut mpsc::UnboundedReceiver<Command>,
) -> bool {
    let (mut reader, mut writer) = tokio::io::split(pipe);
    let (message_tx, mut messages) = mpsc::channel::<ServerMessage>(16);
    let reader_task = tokio::spawn(async move {
        while let Ok(message) = frame::read::<_, ServerMessage>(&mut reader).await {
            if message_tx.send(message).await.is_err() {
                break;
            }
        }
    });

    let mut next_request_id = 1u64;
    let ui_closed = loop {
        tokio::select! {
            message = messages.recv() => {
                let Some(message) = message else { break false };
                if !apply_message(ui, message) {
                    break false;
                }
            }
            command = commands.recv() => {
                let Some(command) = command else { break true };
                let request = Request::new(next_request_id, command);
                next_request_id += 1;
                if frame::write(&mut writer, &request).await.is_err() {
                    break false;
                }
            }
        }
    };
    reader_task.abort();
    ui_closed
}

/// Returns false if the connection should be dropped.
fn apply_message(ui: &Weak<MainWindow>, message: ServerMessage) -> bool {
    match message {
        ServerMessage::Status {
            protocol_version,
            status,
        } => {
            if protocol_version != PROTOCOL_VERSION {
                return false;
            }
            let _ = ui.upgrade_in_event_loop(move |ui| apply_status(&ui, &status));
        }
        ServerMessage::Response {
            outcome: Outcome::Rejected(reason),
            ..
        } => {
            let text = rejection_text(reason);
            let _ = ui.upgrade_in_event_loop(move |ui| ui.set_status_detail(text.into()));
        }
        ServerMessage::Response { .. } => {}
    }
    true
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

pub fn status_text(status: &ServiceStatus) -> &'static str {
    match status.state {
        CoreState::Idle if !status.os_supported => {
            "This Windows version is not supported. Game Optimizer needs Windows 11 24H2 or later."
        }
        CoreState::Idle => "Your system is ready for optimisation.",
        CoreState::Preparing => "Checking which optimisations can be applied.",
        CoreState::Active if status.modules.is_empty() => {
            "Session active. No optimisation modules are available in this build yet, so nothing on the system was changed."
        }
        CoreState::Active => "Optimisations are applied.",
        CoreState::Restoring => "Returning settings to their previous values.",
        CoreState::AttentionRequired => {
            "Some changes could not be applied or restored. Select Restore settings to try again."
        }
    }
}

fn rejection_text(reason: RejectReason) -> &'static str {
    match reason {
        RejectReason::Busy => "Another change is still in progress. Try again in a moment.",
        RejectReason::UnsupportedOs => {
            "This Windows version is not supported. Game Optimizer needs Windows 11 24H2 or later."
        }
        RejectReason::UnsupportedProtocolVersion => {
            "The service and this app are different versions. Reinstall Game Optimizer."
        }
    }
}

fn apply_status(ui: &MainWindow, status: &ServiceStatus) {
    ui.set_service_connected(true);
    ui.set_os_supported(status.os_supported);
    ui.set_session_state(ui_state(status.state));
    ui.set_status_detail(status_text(status).into());
    if ui.get_exit_pending() && status.state == CoreState::Idle {
        let _ = slint::quit_event_loop();
    }
}

fn show_disconnected(ui: &Weak<MainWindow>) {
    let _ = ui.upgrade_in_event_loop(|ui| {
        ui.set_service_connected(false);
        ui.set_session_state(SessionState::Idle);
        ui.set_status_detail(
            "The Game Optimizer service is not running, so optimisation is unavailable. Install or start the service."
                .into(),
        );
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

    fn status(state: CoreState, os_supported: bool) -> ServiceStatus {
        ServiceStatus {
            state,
            session_id: None,
            os_supported,
            modules: Vec::new(),
        }
    }

    #[test]
    fn active_without_modules_says_nothing_changed() {
        let text = status_text(&status(CoreState::Active, true));
        assert!(text.contains("nothing on the system was changed"));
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
    fn every_core_state_maps_to_a_ui_state() {
        assert_eq!(
            ui_state(CoreState::AttentionRequired),
            SessionState::Attention
        );
        assert_eq!(ui_state(CoreState::Active), SessionState::Active);
    }
}
