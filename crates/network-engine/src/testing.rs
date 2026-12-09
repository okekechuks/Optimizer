//! Helpers shared by the tests that need administrator rights.

use std::ffi::c_void;
use std::sync::{Mutex, MutexGuard};

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

/// Setting this fails the tests that need administrator rights instead of
/// skipping them.
pub const REQUIRE_ELEVATED: &str = "NETWORK_ENGINE_REQUIRE_ELEVATED";

/// One provider key exists, so only one engine may be open at a time, and the
/// tests that open one take this first.
static ONE_ENGINE: Mutex<()> = Mutex::new(());

pub fn elevated() -> bool {
    let mut token = HANDLE::default();
    // SAFETY: valid out-parameters, and the token is closed below.
    unsafe {
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let mut elevation = TOKEN_ELEVATION::default();
        let mut length = 0u32;
        let read = GetTokenInformation(
            token,
            TokenElevation,
            Some((&raw mut elevation).cast::<c_void>()),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut length,
        );
        let _ = CloseHandle(token);
        read.is_ok() && elevation.TokenIsElevated != 0
    }
}

/// The lock for the test, or `None` to skip it when not elevated.
pub fn start() -> Option<MutexGuard<'static, ()>> {
    let guard = ONE_ENGINE.lock().unwrap_or_else(|p| p.into_inner());
    if elevated() {
        return Some(guard);
    }
    assert!(
        std::env::var_os(REQUIRE_ELEVATED).is_none(),
        "this test needs administrator rights"
    );
    eprintln!("skipped: not running as administrator");
    None
}
