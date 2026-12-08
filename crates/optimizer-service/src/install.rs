//! Development installer (the signed installer is GO-075).
//!
//! The binary is copied to %ProgramFiles%\GameOptimizer before it is
//! registered. A LocalSystem service must never run from a folder a
//! standard user can write to (such as the build folder), or that user
//! could replace the executable and run code as SYSTEM.

use std::error::Error;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::thread::sleep;
use std::time::{Duration, Instant};

use optimizer_core::protocol::SERVICE_NAME;

use crate::data_dir;
use crate::journal::{self, Journal};
use windows::Win32::System::Services::{
    ChangeServiceConfig2W, SC_HANDLE, SERVICE_CONFIG_REQUIRED_PRIVILEGES_INFO,
    SERVICE_REQUIRED_PRIVILEGES_INFOW,
};
use windows::core::PWSTR;
use windows_service::service::{
    Service, ServiceAccess, ServiceAction, ServiceActionType, ServiceErrorControl,
    ServiceFailureActions, ServiceFailureResetPeriod, ServiceInfo, ServiceSidType,
    ServiceStartType, ServiceState, ServiceType,
};
use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};

const DISPLAY_NAME: &str = "Game Optimizer Service";
const DESCRIPTION: &str =
    "Applies and restores Game Optimizer session changes. Stopping it restores any active session.";
const EXE_NAME: &str = "game-optimizer-service.exe";
/// The only privilege the service keeps for now. Add privileges here as
/// features need them, each with a reason (ADR-015).
const REQUIRED_PRIVILEGES: &[&str] = &["SeChangeNotifyPrivilege"];
const ERROR_SERVICE_DOES_NOT_EXIST: i32 = 1060;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn install_dir() -> PathBuf {
    std::env::var_os("ProgramW6432")
        .or_else(|| std::env::var_os("ProgramFiles"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Program Files"))
        .join("GameOptimizer")
}

fn open_manager(access: ServiceManagerAccess) -> Result<ServiceManager> {
    ServiceManager::local_computer(None::<&str>, access).map_err(|err| {
        format!("cannot open the Service Control Manager ({err}). Run this from an administrator terminal.").into()
    })
}

fn is_missing(err: &windows_service::Error) -> bool {
    matches!(err, windows_service::Error::Winapi(io) if io.raw_os_error() == Some(ERROR_SERVICE_DOES_NOT_EXIST))
}

pub fn install() -> Result<()> {
    let source = std::env::current_exe()?;
    let dir = install_dir();
    let target = dir.join(EXE_NAME);

    let manager =
        open_manager(ServiceManagerAccess::CONNECT | ServiceManagerAccess::CREATE_SERVICE)?;
    // Create or re-secure the data folder before anything is registered or
    // copied, so a folder that cannot be trusted leaves the system as it was.
    let data = data_dir::prepare(&data_dir::service_dir())
        .map_err(|err| format!("the data folder cannot be used: {err}"))?;
    println!("Data folder secured: {}", data.display());
    let access = ServiceAccess::QUERY_STATUS
        | ServiceAccess::START
        | ServiceAccess::STOP
        | ServiceAccess::CHANGE_CONFIG;

    let info = ServiceInfo {
        name: OsString::from(SERVICE_NAME),
        display_name: OsString::from(DISPLAY_NAME),
        service_type: ServiceType::OWN_PROCESS,
        start_type: ServiceStartType::AutoStart,
        error_control: ServiceErrorControl::Normal,
        executable_path: target.clone(),
        launch_arguments: Vec::new(),
        dependencies: Vec::new(),
        account_name: None, // LocalSystem (ADR-015)
        account_password: None,
    };

    let service = match manager.open_service(SERVICE_NAME, access) {
        Ok(service) => {
            println!("Updating the installed service...");
            stop_and_wait(&service)?;
            // Not refused: the new version may well restore them at its
            // start. But an older one may not know how (ADR-019).
            if let Some(left) = unrestored_changes(&data.join(journal::DIR_NAME)) {
                println!(
                    "Note: {}. The new version restores them when it starts if it can; \
                     if it cannot, it reports them and the version that made them is needed.",
                    left.describe()
                );
            }
            copy_binary(&source, &dir, &target)?;
            service.change_config(&info)?;
            service
        }
        Err(err) if is_missing(&err) => {
            println!("Installing the service...");
            copy_binary(&source, &dir, &target)?;
            manager.create_service(&info, access)?
        }
        Err(err) => return Err(err.into()),
    };

    configure(&service)?;
    service.start::<&str>(&[])?;
    wait_for(&service, ServiceState::Running)?;
    println!(
        "Service '{SERVICE_NAME}' is running from {}",
        target.display()
    );
    Ok(())
}

/// Why the recovery journal does not show a clean system.
#[derive(Debug)]
enum Left {
    /// Records still to restore, described.
    Changes(String),
    /// It cannot be read, so it is not known.
    Unreadable(String),
}

impl Left {
    fn describe(&self) -> String {
        match self {
            Self::Changes(text) => text.clone(),
            Self::Unreadable(problem) => format!(
                "the recovery journal cannot be read ({problem}), so it is not known whether changes remain"
            ),
        }
    }
}

/// What the recovery journal still lists after the service has stopped.
/// `None` when nothing is left to restore.
fn unrestored_changes(journal_dir: &Path) -> Option<Left> {
    let journal = Journal::open(Some(journal_dir));
    if let Some(problem) = journal.problem() {
        return Some(Left::Unreadable(problem.to_owned()));
    }
    let count = journal.incomplete().count();
    (count > 0).then(|| {
        let session = journal
            .incomplete_session()
            .map_or(String::new(), |s| format!(" of session {s}"));
        Left::Changes(format!(
            "{count} change(s){session} are still in the recovery journal"
        ))
    })
}

pub fn uninstall(force: bool) -> Result<()> {
    let manager = open_manager(ServiceManagerAccess::CONNECT)?;
    let access = ServiceAccess::QUERY_STATUS
        | ServiceAccess::START
        | ServiceAccess::STOP
        | ServiceAccess::DELETE;
    let service = match manager.open_service(SERVICE_NAME, access) {
        Ok(service) => service,
        Err(err) if is_missing(&err) => {
            println!("Service '{SERVICE_NAME}' is not installed.");
            return Ok(());
        }
        Err(err) => return Err(err.into()),
    };
    let was_running = service.query_status()?.current_state != ServiceState::Stopped;
    // Stopping restores any active session before removal.
    stop_and_wait(&service)?;
    // The service is what restores changes, so it must not be removed while
    // the journal says some are still in effect. Stopping it exits normally
    // even when the restore failed, so the journal is checked here.
    let journal_dir = data_dir::service_dir().join(journal::DIR_NAME);
    if let Some(left) = unrestored_changes(&journal_dir) {
        if !force {
            // Running again, it retries the restore at every start. Only if
            // it was running, and only if there is something it could retry.
            let restarted = was_running
                && matches!(left, Left::Changes(_))
                && service.start::<&str>(&[]).is_ok();
            return Err(format!(
                "not removed: {}. Removing the service would leave them in place.{} \
                 Check {} and try again, or run uninstall --force to remove it anyway.",
                left.describe(),
                if restarted {
                    " The service was started again so that it retries the restore."
                } else {
                    ""
                },
                journal_dir.display()
            )
            .into());
        }
        println!(
            "Warning: {}. Removing anyway (--force). Keep {}: it holds the original state of those changes.",
            left.describe(),
            journal_dir.display()
        );
    }
    service.delete()?;
    drop(service);
    println!("Service '{SERVICE_NAME}' removed.");

    let dir = install_dir();
    let target = dir.join(EXE_NAME);
    let running_from_target = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.canonicalize().ok())
        == target.canonicalize().ok();
    if running_from_target {
        println!(
            "Delete {} manually after this program exits.",
            dir.display()
        );
    } else if target.exists() {
        fs::remove_file(&target)?;
        let _ = fs::remove_dir(&dir); // only succeeds if empty
    }
    println!(
        "Logs, the game list and the recovery journal are kept in {}. \
         Do not delete the journal folder while it still lists changes; it holds their original state.",
        data_dir::service_dir().display()
    );
    Ok(())
}

fn copy_binary(source: &Path, dir: &Path, target: &Path) -> Result<()> {
    if source.canonicalize().ok() == target.canonicalize().ok() {
        return Ok(());
    }
    fs::create_dir_all(dir)?;
    fs::copy(source, target)
        .map_err(|err| format!("cannot copy the service to {}: {err}", target.display()))?;
    Ok(())
}

fn configure(service: &Service) -> Result<()> {
    service.set_description(DESCRIPTION)?;
    // Start after boot-critical services; the service is idle until used.
    service.set_delayed_auto_start(true)?;
    // Gives the service its own SID (NT SERVICE\GameOptimizerSvc) for ACLs.
    service.set_config_service_sid_info(ServiceSidType::Unrestricted)?;
    // Time to restore an active session during Windows shutdown.
    service.set_preshutdown_timeout(Duration::from_secs(30))?;
    // Restart after a crash; startup recovery then restores any session
    // left in the journal (GO-030).
    let restart = ServiceAction {
        action_type: ServiceActionType::Restart,
        delay: Duration::from_secs(5),
    };
    service.update_failure_actions(ServiceFailureActions {
        reset_period: ServiceFailureResetPeriod::After(Duration::from_secs(24 * 60 * 60)),
        reboot_msg: None,
        command: None,
        actions: Some(vec![
            restart.clone(),
            restart,
            ServiceAction {
                action_type: ServiceActionType::None,
                delay: Duration::default(),
            },
        ]),
    })?;
    set_required_privileges(service)?;
    Ok(())
}

/// Strip every privilege the service does not list (takes effect on start).
fn set_required_privileges(service: &Service) -> Result<()> {
    let mut multi_sz: Vec<u16> = Vec::new();
    for name in REQUIRED_PRIVILEGES {
        multi_sz.extend(name.encode_utf16());
        multi_sz.push(0);
    }
    multi_sz.push(0);
    let info = SERVICE_REQUIRED_PRIVILEGES_INFOW {
        pmszRequiredPrivileges: PWSTR(multi_sz.as_mut_ptr()),
    };
    let handle = SC_HANDLE(service.raw_handle());
    unsafe {
        ChangeServiceConfig2W(
            handle,
            SERVICE_CONFIG_REQUIRED_PRIVILEGES_INFO,
            Some((&info as *const SERVICE_REQUIRED_PRIVILEGES_INFOW).cast()),
        )?;
    }
    Ok(())
}

fn stop_and_wait(service: &Service) -> Result<()> {
    if service.query_status()?.current_state != ServiceState::Stopped {
        println!("Stopping the service (restores any active session)...");
        service.stop()?;
        wait_for(service, ServiceState::Stopped)?;
    }
    Ok(())
}

fn wait_for(service: &Service, state: ServiceState) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(30);
    while service.query_status()?.current_state != state {
        if Instant::now() > deadline {
            return Err(format!("timed out waiting for the service to reach {state:?}").into());
        }
        sleep(Duration::from_millis(250));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::journal::NewRecord;
    use optimizer_core::protocol::ModuleId;

    fn temp(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("go-install-test-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn uninstall_checks_what_the_journal_still_lists() {
        // Nothing recorded, or no journal at all: nothing is left.
        let dir = temp("clean");
        assert!(unrestored_changes(&dir).is_none());

        let mut journal = Journal::open(Some(&dir));
        let id = journal
            .begin(NewRecord {
                session_id: 6,
                module: ModuleId::PowerScheme,
                operation: "set_scheme".into(),
                target: serde_json::json!({}),
                original: serde_json::json!({}),
                desired: serde_json::json!({}),
            })
            .unwrap();
        let left = unrestored_changes(&dir).expect("an unfinished record must be reported");
        assert!(matches!(left, Left::Changes(_)), "{left:?}");
        assert!(
            left.describe().contains("1 change(s) of session 6"),
            "{left:?}"
        );

        journal.mark_restored(id).unwrap();
        assert!(unrestored_changes(&dir).is_none());

        // An unreadable journal could hide changes, so it is not "clean".
        fs::write(dir.join(journal::FILE_NAME), "{ damaged").unwrap();
        let left = unrestored_changes(&dir).unwrap();
        assert!(matches!(left, Left::Unreadable(_)), "{left:?}");
        assert!(left.describe().contains("cannot be read"), "{left:?}");
        fs::remove_dir_all(&dir).unwrap();
    }
}
