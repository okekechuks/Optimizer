//! Reports the foreground window's process to the service (GO-024, ADR-018).
//!
//! The service runs in session 0 and cannot see this desktop, so the UI
//! tells it which process owns the foreground window. The hook is installed
//! only while a session is active and is event-driven (no polling): Windows
//! calls back on this thread when the foreground window changes.
//!
//! The service treats a report as a hint. It checks the process against its
//! own process list and this client's Windows session, and never ends a
//! session because of it. No foreground window, or one whose process
//! cannot be read, is reported as 0; the service then changes nothing until
//! a report names a process. A process whose times cannot be read is
//! reported with a creation time of 0 and matched by PID and session.

use std::cell::RefCell;

use optimizer_core::protocol::Command;
use tokio::sync::mpsc::WeakUnboundedSender;
use windows::Win32::Foundation::{CloseHandle, FILETIME, HWND};
use windows::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::WindowsAndMessaging::{
    EVENT_SYSTEM_FOREGROUND, GetForegroundWindow, GetWindowThreadProcessId, OBJID_WINDOW,
    WINEVENT_OUTOFCONTEXT,
};

struct Watcher {
    commands: WeakUnboundedSender<Command>,
    hook: Option<HWINEVENTHOOK>,
    /// The session the hook reports for; a new session gets a fresh report.
    session_id: Option<u64>,
    /// Last PID sent, so repeated events for the same process are not resent.
    last_pid: Option<u32>,
}

thread_local! {
    // The hook calls back on the thread that installed it: the UI thread.
    static WATCHER: RefCell<Option<Watcher>> = const { RefCell::new(None) };
}

/// Call once on the UI thread before any status arrives.
pub fn init(commands: WeakUnboundedSender<Command>) {
    WATCHER.with_borrow_mut(|w| {
        *w = Some(Watcher {
            commands,
            hook: None,
            session_id: None,
            last_pid: None,
        });
    });
}

/// Watches the foreground for `session` (an active session's id), or stops
/// watching with `None`. Called on the UI thread for every status.
pub fn watch_for(session: Option<u64>) {
    WATCHER.with_borrow_mut(|w| {
        let Some(w) = w else { return };
        if w.session_id == session {
            return;
        }
        w.session_id = session;
        w.last_pid = None;
        match (session, w.hook) {
            (Some(_), None) => {
                // SAFETY: out-of-context hook; the callback runs on this
                // thread's message loop. Removed below or at process exit.
                let hook = unsafe {
                    SetWinEventHook(
                        EVENT_SYSTEM_FOREGROUND,
                        EVENT_SYSTEM_FOREGROUND,
                        None,
                        Some(on_foreground),
                        0,
                        0,
                        WINEVENT_OUTOFCONTEXT,
                    )
                };
                // A failed hook only means no foreground context.
                w.hook = (!hook.is_invalid()).then_some(hook);
            }
            (None, Some(hook)) => {
                // SAFETY: installed above on this thread.
                let _ = unsafe { UnhookWinEvent(hook) };
                w.hook = None;
            }
            _ => {}
        }
        if w.hook.is_some() {
            // SAFETY: no preconditions; may return a null window.
            report(w, unsafe { GetForegroundWindow() });
        }
    });
}

unsafe extern "system" fn on_foreground(
    _hook: HWINEVENTHOOK,
    _event: u32,
    hwnd: HWND,
    id_object: i32,
    _id_child: i32,
    _thread: u32,
    _time: u32,
) {
    if id_object != OBJID_WINDOW.0 {
        return;
    }
    // try_borrow: never panic inside a Windows callback.
    WATCHER.with(|cell| {
        if let Ok(mut w) = cell.try_borrow_mut()
            && let Some(w) = w.as_mut()
            && w.hook.is_some()
        {
            report(w, hwnd);
        }
    });
}

fn report(w: &mut Watcher, hwnd: HWND) {
    let pid = window_pid(hwnd);
    if w.last_pid == Some(pid) {
        return;
    }
    w.last_pid = Some(pid);
    let create_time = creation_time(pid).unwrap_or(0);
    if let Some(commands) = w.commands.upgrade() {
        let _ = commands.send(Command::ReportForeground { pid, create_time });
    }
}

/// The process that owns `hwnd`, or 0 for no window.
fn window_pid(hwnd: HWND) -> u32 {
    if hwnd.is_invalid() {
        return 0;
    }
    let mut pid = 0u32;
    // SAFETY: writes one u32; a stale window handle yields 0.
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    pid
}

/// The process's creation time as a FILETIME value. Fails for processes this
/// user may not query; the service then matches by PID and session alone.
fn creation_time(pid: u32) -> Option<u64> {
    if pid == 0 {
        return None;
    }
    // SAFETY: the handle is closed below; the out-parameters are valid.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let (mut created, mut exited, mut kernel, mut user) = (
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
        );
        let times = GetProcessTimes(process, &mut created, &mut exited, &mut kernel, &mut user);
        let _ = CloseHandle(process);
        times.ok()?;
        Some((u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_process_has_a_readable_creation_time() {
        let created = creation_time(std::process::id()).unwrap();
        assert!(created > 0);
        assert_eq!(creation_time(0), None);
        assert_eq!(window_pid(HWND::default()), 0);
    }
}
