//! Show / hide the main window without ending the tray host.

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use slint::ComponentHandle;
use windows::Win32::Foundation::HWND;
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

/// Record that the window is being hidden (X click): stops telemetry
/// sampling. Does not stop the session or restore settings.
pub fn mark_hidden(ui: &MainWindow) {
    ui.set_window_shown(false);
}

fn bring_to_front(ui: &MainWindow) {
    let handle = ui.window().window_handle();
    let Ok(handle) = handle.window_handle() else {
        return;
    };
    if let RawWindowHandle::Win32(win32) = handle.as_raw() {
        let hwnd = HWND(win32.hwnd.get() as *mut core::ffi::c_void);
        // Allowed because this process just received the tray input event.
        // Failure only means the window stays behind others.
        let _ = unsafe { SetForegroundWindow(hwnd) };
    }
}
