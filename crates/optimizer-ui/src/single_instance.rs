//! One UI/tray host per Windows sign-in session.
//!
//! A second launch (Start menu, desktop shortcut) signals the running
//! instance to show its window, then exits. The running instance waits on a
//! named event in a blocked thread, so listening costs no CPU.

use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, WAIT_OBJECT_0,
};
use windows::Win32::System::Threading::{
    CreateEventW, CreateMutexW, INFINITE, SetEvent, WaitForSingleObject,
};
use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};
use windows::core::w;

pub struct InstanceGuard {
    mutex: Option<HANDLE>,
    show_event: Option<HANDLE>,
}

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        if let Some(handle) = self.mutex {
            let _ = unsafe { CloseHandle(handle) };
        }
        // `show_event` is owned by the listener thread once started; it is
        // released when the process exits.
    }
}

impl InstanceGuard {
    /// Call `on_show` (from a background thread) each time another launch
    /// asks this instance to show its window.
    pub fn listen_for_show_requests(&mut self, on_show: impl Fn() + Send + 'static) {
        let Some(event) = self.show_event.take() else {
            return;
        };
        // HANDLE is a raw pointer wrapper; pass its value to the thread.
        let raw = event.0 as usize;
        let spawned = std::thread::Builder::new()
            .name("show-request-listener".into())
            .spawn(move || {
                let event = HANDLE(raw as *mut core::ffi::c_void);
                while unsafe { WaitForSingleObject(event, INFINITE) } == WAIT_OBJECT_0 {
                    on_show();
                }
            });
        if spawned.is_err() {
            let _ = unsafe { CloseHandle(event) };
        }
    }
}

/// Returns a guard if this is the first UI host in this session. Otherwise
/// asks the running instance to show its window and returns `None`.
/// If the mutex cannot be created at all, run anyway rather than refuse
/// to start.
pub fn acquire() -> Option<InstanceGuard> {
    // Auto-reset event. Created before the mutex check so a request sent
    // while the first instance is still starting up stays signalled.
    let show_event =
        unsafe { CreateEventW(None, false, false, w!("Local\\GameOptimizer.UI.ShowWindow")) }.ok();

    let mutex = unsafe { CreateMutexW(None, false, w!("Local\\GameOptimizer.UI.SingleInstance")) };
    let already_running = mutex.is_ok() && unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;

    if already_running {
        if let Some(event) = show_event {
            unsafe {
                // This process was just launched by the user, so it may pass
                // its foreground right on to the running instance.
                let _ = AllowSetForegroundWindow(ASFW_ANY);
                let _ = SetEvent(event);
                let _ = CloseHandle(event);
            }
        }
        if let Ok(handle) = mutex {
            let _ = unsafe { CloseHandle(handle) };
        }
        return None;
    }

    Some(InstanceGuard {
        mutex: mutex.ok(),
        show_event,
    })
}
