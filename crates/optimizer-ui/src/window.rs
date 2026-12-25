//! Show / hide the main window without ending the tray host.

use std::time::Duration;

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use slint::{CloseRequestResponse, ComponentHandle};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Threading::{GetCurrentProcess, SetProcessWorkingSetSize};
use windows::Win32::UI::WindowsAndMessaging::SetForegroundWindow;

use crate::{MainWindow, theme};

/// Restore and activate the main window (tray click / tray Open).
pub fn show(ui: &MainWindow) -> Result<(), slint::PlatformError> {
    // The OS theme may have changed while hidden.
    ui.set_os_dark_mode(theme::os_prefers_dark());
    ui.window().set_minimized(false);
    ui.show()?;
    ui.set_window_shown(true);
    // Refresh telemetry immediately rather than waiting for the next tick.
    ui.invoke_sample_telemetry();
    bring_to_front(ui);
    Ok(())
}

/// Clicking X hides the window; the tray host keeps running because the
/// event loop only ends on slint::quit_event_loop() (tray Exit).
pub fn hide_on_close(ui: &MainWindow) {
    ui.window().on_close_requested({
        let ui = ui.as_weak();
        move || {
            if let Some(ui) = ui.upgrade() {
                mark_hidden(&ui);
            }
            CloseRequestResponse::HideWindow
        }
    });
}

/// How long after hiding the app gives memory back, so the hide has
/// finished drawing and a quick reopen does not pay for it.
const TRIM_AFTER_HIDE: Duration = Duration::from_secs(2);

/// Record that the window is being hidden (X click): stops telemetry
/// sampling, then gives the memory the hidden window no longer needs back
/// to Windows (ADR-044). Does not stop the session or restore settings.
pub fn mark_hidden(ui: &MainWindow) {
    ui.set_window_shown(false);
    let ui = ui.as_weak();
    slint::Timer::single_shot(TRIM_AFTER_HIDE, move || {
        if ui.upgrade().is_some_and(|ui| !ui.get_window_shown()) {
            trim_own_working_set();
        }
    });
}

/// Asks Windows to take this process's pages out of its working set. The
/// pages stay in memory as standby and come back on use without reading the
/// disk. Only this process is touched. A failure only means the memory is
/// not given back, so it is ignored.
fn trim_own_working_set() {
    // SAFETY: the pseudo-handle of the current process needs no closing;
    // (usize::MAX, usize::MAX) is the documented "trim as much as possible".
    let _ = unsafe { SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX) };
}

/// The native window handle, once the window exists.
pub fn hwnd(ui: &MainWindow) -> Option<HWND> {
    let handle = ui.window().window_handle();
    let handle = handle.window_handle().ok()?;
    match handle.as_raw() {
        RawWindowHandle::Win32(win32) => Some(HWND(win32.hwnd.get() as *mut core::ffi::c_void)),
        _ => None,
    }
}

fn bring_to_front(ui: &MainWindow) {
    if let Some(hwnd) = hwnd(ui) {
        // Allowed because this process just received the tray input event.
        // Failure only means the window stays behind others.
        let _ = unsafe { SetForegroundWindow(hwnd) };
    }
}
