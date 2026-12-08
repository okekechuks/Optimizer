//! What Windows says about a process, as classification needs it.
//!
//! Each fact is `None` when it could not be read (access denied, the
//! process ended, or its PID went to another program). The classifier
//! protects a process whose facts are missing, so a failed read never makes
//! a process look ordinary.

use std::ffi::c_void;

use game_detection::ProcessInfo;
use windows::Win32::Foundation::{CloseHandle, HANDLE, HLOCAL, LocalFree};
use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
use windows::Win32::System::Threading::{
    GetProcessInformation, GetProcessTimes, IsProcessCritical, OpenProcess, OpenProcessToken,
    PROCESS_PROTECTION_LEVEL_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION,
    ProcessProtectionLevelInfo,
};
use windows::core::{BOOL, PWSTR};

/// Who a process runs as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Account {
    /// An ordinary user account.
    User,
    /// SYSTEM, LOCAL SERVICE, NETWORK SERVICE, or a per-service or
    /// per-session virtual account (`NT SERVICE\...`, `Window Manager\...`).
    Windows,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Facts {
    /// Windows would crash if the process ended (`IsProcessCritical`).
    pub critical: Option<bool>,
    /// Runs as a protected process (PP or PPL), such as anti-malware.
    pub protected: Option<bool>,
    pub account: Option<Account>,
}

impl Facts {
    /// An ordinary user program: everything read, nothing special. For tests
    /// and for callers that have checked these themselves.
    pub fn ordinary() -> Self {
        Self {
            critical: Some(false),
            protected: Some(false),
            account: Some(Account::User),
        }
    }
}

/// Reads the facts of `process`. The process must still be the one in
/// `process.key`: if its creation time differs, the PID was reused and
/// nothing is read.
pub fn probe(process: &ProcessInfo) -> Facts {
    // SAFETY: plain Win32 calls; the handle is closed by the guard.
    let Ok(handle) =
        (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process.key.pid) })
    else {
        return Facts::default();
    };
    let handle = Handle(handle);
    if process.key.create_time_known() && creation_time(handle.0) != Some(process.key.create_time) {
        return Facts::default();
    }
    Facts {
        critical: critical(handle.0),
        protected: protected(handle.0),
        account: account(handle.0),
    }
}

fn creation_time(process: HANDLE) -> Option<u64> {
    let (mut created, mut exited, mut kernel, mut user) = Default::default();
    // SAFETY: four valid FILETIME out-pointers.
    unsafe { GetProcessTimes(process, &mut created, &mut exited, &mut kernel, &mut user) }.ok()?;
    Some((u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime))
}

fn critical(process: HANDLE) -> Option<bool> {
    let mut critical = BOOL(0);
    // SAFETY: one valid BOOL out-pointer.
    unsafe { IsProcessCritical(process, &mut critical) }.ok()?;
    Some(critical.as_bool())
}

fn protected(process: HANDLE) -> Option<bool> {
    let mut info = PROCESS_PROTECTION_LEVEL_INFORMATION::default();
    // SAFETY: the buffer is a PROCESS_PROTECTION_LEVEL_INFORMATION and its
    // size is passed.
    unsafe {
        GetProcessInformation(
            process,
            ProcessProtectionLevelInfo,
            (&mut info as *mut PROCESS_PROTECTION_LEVEL_INFORMATION).cast::<c_void>(),
            size_of::<PROCESS_PROTECTION_LEVEL_INFORMATION>() as u32,
        )
    }
    .ok()?;
    // PROTECTION_LEVEL_NONE is 0xFFFFFFFE; any other level is protected.
    Some(info.ProtectionLevel.0 != 0xFFFF_FFFE)
}

fn account(process: HANDLE) -> Option<Account> {
    let mut token = HANDLE::default();
    // SAFETY: the token is closed by the guard.
    unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) }.ok()?;
    let token = Handle(token);
    // TOKEN_USER plus the SID it points to; 512 bytes is ample.
    let mut buffer = [0u64; 64];
    let mut len = 0u32;
    // SAFETY: the buffer is 8-byte aligned and its size is passed.
    unsafe {
        GetTokenInformation(
            token.0,
            TokenUser,
            Some(buffer.as_mut_ptr().cast()),
            size_of_val(&buffer) as u32,
            &mut len,
        )
    }
    .ok()?;
    // SAFETY: GetTokenInformation filled a TOKEN_USER at the buffer start.
    let user = unsafe { &*buffer.as_ptr().cast::<TOKEN_USER>() };
    let mut text = PWSTR::null();
    // SAFETY: a valid SID; the string is freed below.
    unsafe { ConvertSidToStringSidW(user.User.Sid, &mut text) }.ok()?;
    // SAFETY: NUL-terminated string from the call above.
    let sid = unsafe { text.to_string() }.ok();
    // SAFETY: allocated by ConvertSidToStringSidW.
    unsafe {
        let _ = LocalFree(Some(HLOCAL(text.0.cast())));
    }
    sid.map(|sid| account_from_sid(&sid))
}

/// Whether a token's user SID is a Windows account rather than a person's.
pub fn account_from_sid(sid: &str) -> Account {
    const WINDOWS: &[&str] = &[
        "S-1-5-17", // IUSR
        "S-1-5-18", // SYSTEM
        "S-1-5-19", // LOCAL SERVICE
        "S-1-5-20", // NETWORK SERVICE
    ];
    // Per-service (80), app pool (82), Window Manager (90) and font driver
    // host (96) virtual accounts.
    const WINDOWS_PREFIXES: &[&str] = &["S-1-5-80-", "S-1-5-82-", "S-1-5-90-", "S-1-5-96-"];
    if WINDOWS.contains(&sid) || WINDOWS_PREFIXES.iter().any(|p| sid.starts_with(p)) {
        Account::Windows
    } else {
        Account::User
    }
}

struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle was returned open by the call that created it.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use game_detection::ProcessKey;

    #[test]
    fn sids_of_windows_accounts_are_told_from_users() {
        for sid in [
            "S-1-5-18",
            "S-1-5-19",
            "S-1-5-20",
            "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464",
            "S-1-5-90-0-1",
            "S-1-5-96-0-2",
        ] {
            assert_eq!(account_from_sid(sid), Account::Windows, "{sid}");
        }
        for sid in [
            "S-1-5-21-1-2-3-1001",
            "S-1-5-21-1-2-3-500",
            "S-1-12-1-1-2-3-4",
        ] {
            assert_eq!(account_from_sid(sid), Account::User, "{sid}");
        }
        // A user SID that merely contains a service prefix is still a user.
        assert_eq!(account_from_sid("S-1-5-21-80-1"), Account::User);
    }

    #[test]
    fn this_process_reads_as_an_ordinary_program() {
        let me = std::process::id();
        let time = game_detection::sys::snapshot()
            .unwrap()
            .into_iter()
            .find(|p| p.key.pid == me)
            .unwrap();
        let facts = probe(&time);
        assert_eq!(facts.critical, Some(false));
        assert_eq!(facts.protected, Some(false));
        assert!(facts.account.is_some());
    }

    #[test]
    fn a_reused_pid_or_a_missing_process_reads_as_unknown() {
        let me = game_detection::sys::snapshot()
            .unwrap()
            .into_iter()
            .find(|p| p.key.pid == std::process::id())
            .unwrap();
        // Same PID, but a creation time that is not this process's.
        let mut impostor = me.clone();
        impostor.key = ProcessKey::new(me.key.pid, me.key.create_time + 1);
        assert_eq!(probe(&impostor), Facts::default());
        // A PID that no process has.
        let mut gone = me;
        gone.key = ProcessKey::new(0x7FFF_FFF0, 1);
        assert_eq!(probe(&gone), Facts::default());
    }

    #[test]
    fn ordinary_and_unknown_facts_differ() {
        assert_ne!(Facts::ordinary(), Facts::default());
    }
}
