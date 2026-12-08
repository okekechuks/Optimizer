//! Named-pipe IPC server and session ownership.
//!
//! The service is the only place session state lives. Each connected UI
//! gets the current status on connect and after every change, and may send
//! the fixed commands in `optimizer_core::protocol`.

use std::future::Future;
use std::io;
use std::sync::{Arc, Mutex, MutexGuard};

use optimizer_core::frame::{self, FrameError};
use optimizer_core::protocol::{
    Command, Outcome, PIPE_NAME, PROTOCOL_VERSION, RejectReason, Request, ServerMessage,
    ServiceStatus,
};
use optimizer_core::session::{SessionMachine, StartDecision, StopDecision};
use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};
use tokio::sync::{mpsc, watch};

use crate::log::{log_error, log_info, log_warn};
use crate::os_check;
use crate::pipe_security::PipeSecurity;

/// Run the server until `shutdown` becomes true, then restore any active
/// session. `side_task` is spawned alongside (console mode uses it to turn
/// Ctrl+C into a shutdown).
pub fn run(
    shutdown: watch::Receiver<bool>,
    side_task: impl Future<Output = ()> + Send + 'static,
) -> io::Result<()> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async move {
        tokio::spawn(side_task);
        serve(shutdown).await
    })
}

struct Shared {
    machine: Mutex<SessionMachine>,
    os_supported: bool,
    status_tx: watch::Sender<ServiceStatus>,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, SessionMachine> {
        // A panic while holding the lock must not wedge the service.
        self.machine
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn snapshot(&self, machine: &SessionMachine) -> ServiceStatus {
        ServiceStatus {
            state: machine.state(),
            session_id: machine.session_id(),
            os_supported: self.os_supported,
            // No optimisation modules exist yet (M3/M4).
            modules: Vec::new(),
        }
    }

    fn publish(&self, machine: &SessionMachine) {
        self.status_tx.send_replace(self.snapshot(machine));
    }

    fn handle(&self, request: &Request) -> Outcome {
        if request.protocol_version != PROTOCOL_VERSION {
            return Outcome::Rejected(RejectReason::UnsupportedProtocolVersion);
        }
        match request.command {
            Command::GetStatus => Outcome::Accepted,
            Command::StartSession => self.start(),
            Command::StopSession => self.stop(),
        }
    }

    fn start(&self) -> Outcome {
        if !self.os_supported {
            return Outcome::Rejected(RejectReason::UnsupportedOs);
        }
        let mut machine = self.lock();
        match machine.begin_start() {
            StartDecision::Begin { session_id } => {
                log_info!("session {session_id}: preparing");
                self.publish(&machine);
                // Modules will be applied here, each recorded in the recovery
                // journal first (GO-030/GO-031). None exist yet.
                let all_applied = true;
                if machine.finish_start(all_applied).is_ok() {
                    log_info!("session {session_id}: {:?}", machine.state());
                }
                self.publish(&machine);
                Outcome::Accepted
            }
            StartDecision::AlreadyActive => Outcome::NoChange,
            StartDecision::Busy => Outcome::Rejected(RejectReason::Busy),
        }
    }

    fn stop(&self) -> Outcome {
        let mut machine = self.lock();
        match machine.begin_stop() {
            StopDecision::Begin { session_id } => {
                log_info!("session {session_id}: restoring");
                self.publish(&machine);
                // Modules will be restored here from the journal. None exist yet.
                let all_restored = true;
                if machine.finish_stop(all_restored).is_ok() {
                    log_info!("session {session_id}: {:?}", machine.state());
                }
                self.publish(&machine);
                Outcome::Accepted
            }
            StopDecision::NothingToStop => Outcome::NoChange,
            StopDecision::Busy => Outcome::Rejected(RejectReason::Busy),
        }
    }
}

fn create_instance(security: &mut PipeSecurity, first: bool) -> io::Result<NamedPipeServer> {
    let mut options = ServerOptions::new();
    // `first_pipe_instance` makes startup fail if another process already
    // owns this pipe name, rather than silently sharing it.
    options
        .first_pipe_instance(first)
        .reject_remote_clients(true);
    unsafe { options.create_with_security_attributes_raw(PIPE_NAME, security.as_raw()) }
}

async fn serve(mut shutdown: watch::Receiver<bool>) -> io::Result<()> {
    let build = os_check::current_build();
    let os_supported = os_check::is_supported(build);
    log_info!("service starting: Windows build {build:?}, supported: {os_supported}");

    let machine = SessionMachine::new();
    let (status_tx, _) = watch::channel(ServiceStatus {
        state: machine.state(),
        session_id: None,
        os_supported,
        modules: Vec::new(),
    });
    let shared = Arc::new(Shared {
        machine: Mutex::new(machine),
        os_supported,
        status_tx,
    });

    let mut security = PipeSecurity::new().map_err(io::Error::other)?;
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
    if shared.stop() == Outcome::Accepted {
        log_info!("active session restored before stopping");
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
    let initial = status_rx.borrow_and_update().clone();
    if frame::write(&mut writer, &ServerMessage::status(initial))
        .await
        .is_ok()
    {
        loop {
            tokio::select! {
                request = request_rx.recv() => {
                    let Some(request) = request else { break };
                    let outcome = shared.handle(&request);
                    let response = ServerMessage::response(request.request_id, outcome);
                    if frame::write(&mut writer, &response).await.is_err() {
                        break;
                    }
                    if request.command == Command::GetStatus {
                        let status = status_rx.borrow_and_update().clone();
                        if frame::write(&mut writer, &ServerMessage::status(status)).await.is_err() {
                            break;
                        }
                    }
                }
                changed = status_rx.changed() => {
                    if changed.is_err() {
                        break;
                    }
                    let status = status_rx.borrow_and_update().clone();
                    if frame::write(&mut writer, &ServerMessage::status(status)).await.is_err() {
                        break;
                    }
                }
                _ = shutdown.changed() => break,
            }
        }
    }
    reader_task.abort();
}

#[cfg(test)]
mod tests {
    use super::*;
    use optimizer_core::session::SessionState;

    fn shared(os_supported: bool) -> Shared {
        let (status_tx, _) = watch::channel(ServiceStatus {
            state: SessionState::Idle,
            session_id: None,
            os_supported,
            modules: Vec::new(),
        });
        Shared {
            machine: Mutex::new(SessionMachine::new()),
            os_supported,
            status_tx,
        }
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
    fn unsupported_os_refuses_start() {
        let s = shared(false);
        assert_eq!(
            s.handle(&request(Command::StartSession)),
            Outcome::Rejected(RejectReason::UnsupportedOs)
        );
        assert_eq!(s.lock().state(), SessionState::Idle);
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
        assert_eq!(s.lock().state(), SessionState::Idle);
    }
}
