//! One UI/tray host per Windows sign-in session.

use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE};
use windows::Win32::System::Threading::CreateMutexW;
use windows::core::w;

pub struct InstanceGuard(Option<HANDLE>);

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        if let Some(handle) = self.0 {
            let _ = unsafe { CloseHandle(handle) };
        }
    }
}

/// Returns a guard if this is the only running UI host in this session,
/// or `None` if another instance already holds the mutex.
/// If the mutex cannot be created at all, run anyway rather than refuse
/// to start.
pub fn acquire() -> Option<InstanceGuard> {
    let handle = unsafe { CreateMutexW(None, false, w!("Local\\GameOptimizer.UI.SingleInstance")) };
    match handle {
        Ok(handle) => {
            if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
                let _ = unsafe { CloseHandle(handle) };
                None
            } else {
                Some(InstanceGuard(Some(handle)))
            }
        }
        Err(_) => Some(InstanceGuard(None)),
    }
}
