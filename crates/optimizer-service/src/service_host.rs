//! Service Control Manager integration.

use std::error::Error;
use std::ffi::OsString;
use std::time::Duration;

use optimizer_core::protocol::SERVICE_NAME;
use windows_service::service::{
    ServiceControl, ServiceControlAccept, ServiceExitCode, ServiceState, ServiceStatus, ServiceType,
};
use windows_service::service_control_handler::{self, ServiceControlHandlerResult};
use windows_service::{define_windows_service, service_dispatcher};

use crate::log::{self, log_error, log_info};
use crate::{data_dir, server};

define_windows_service!(ffi_service_main, service_main);

/// Hand the process to the SCM. Fails if not started as a service.
pub fn run_dispatcher() -> windows_service::Result<()> {
    service_dispatcher::start(SERVICE_NAME, ffi_service_main)
}

/// ETW session name of the installed service.
const TRACE_SESSION: &str = "GameOptimizer-ProcessTrace";

fn service_main(_arguments: Vec<OsString>) {
    let data_dir = data_dir::prepare(&data_dir::service_dir());
    log::init_file(data_dir.as_deref().ok());
    if let Err(err) = &data_dir {
        // Only reaches the log if a later fix makes one available; the
        // status reports DataFolderUnavailable to the UI either way.
        log_error!("data folder unavailable: {err}");
    }
    let config = server::Config {
        data_dir: data_dir.ok(),
        trace_session: TRACE_SESSION,
    };
    if let Err(err) = run_service(config) {
        log_error!("service failed: {err}");
    }
}

fn status(state: ServiceState, accept: ServiceControlAccept, exit_code: u32) -> ServiceStatus {
    ServiceStatus {
        service_type: ServiceType::OWN_PROCESS,
        current_state: state,
        controls_accepted: accept,
        exit_code: ServiceExitCode::Win32(exit_code),
        checkpoint: 0,
        wait_hint: Duration::default(),
        process_id: None,
    }
}

fn run_service(config: server::Config) -> Result<(), Box<dyn Error>> {
    let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);

    // Stop and pre-shutdown both restore the active session, then exit.
    // Pre-shutdown (instead of shutdown) gives restoration time to finish
    // before Windows stops services.
    let handler = move |control| match control {
        ServiceControl::Stop | ServiceControl::Preshutdown => {
            let _ = shutdown_tx.send(true);
            ServiceControlHandlerResult::NoError
        }
        ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
        _ => ServiceControlHandlerResult::NotImplemented,
    };
    let status_handle = service_control_handler::register(SERVICE_NAME, handler)?;

    status_handle.set_service_status(status(
        ServiceState::Running,
        ServiceControlAccept::STOP | ServiceControlAccept::PRESHUTDOWN,
        0,
    ))?;

    let result = server::run(config, shutdown_rx, async {});
    let exit_code = if result.is_ok() { 0 } else { 1 };
    log_info!("service stopped (exit code {exit_code})");

    status_handle.set_service_status(status(
        ServiceState::Stopped,
        ServiceControlAccept::empty(),
        exit_code,
    ))?;
    result.map_err(Into::into)
}
