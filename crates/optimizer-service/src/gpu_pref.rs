//! "Force High-Performance GPU" for the session (ADR-040, re-enabled by the
//! owner on 27 December 2026).
//!
//! Windows keeps a graphics preference per program and per user: Settings,
//! System, Display, Graphics. It is stored under the user's
//! `Software\Microsoft\DirectX\UserGpuPreferences`, one text value per
//! program path, such as `GpuPreference=2;`, where 2 is high performance.
//! That store is not documented by Microsoft (ADR-040). The same value can
//! hold other settings of that page, such as Auto HDR; those are kept.
//!
//! The session sets it for the followed game's own program files, in the
//! hive of the user who pressed Start, read from the token of the app that
//! sent Start (the service holds no privilege to ask Windows for a session's
//! user token). A game reads it when it creates its
//! graphics device, so a game already running when it is set uses it from
//! its next start. The value as it was goes into the journal first, and
//! `OperationRestorer` puts it back after Stop, a crash or a restart, only
//! while it is still the session's.

use std::io;

use optimizer_core::protocol::ModuleId;
use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HLOCAL, LocalFree};
use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
use windows::Win32::System::Threading::{
    OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::core::PWSTR;
use winreg::RegKey;
use winreg::enums::{HKEY_USERS, KEY_QUERY_VALUE, KEY_SET_VALUE};

use crate::journal::{ErrorInfo, Journal};
use crate::log::log_info;
use crate::operation::{self, ApplyOutcome, OpError, Operation, Recorded};

const KEY: &str = r"Software\Microsoft\DirectX\UserGpuPreferences";
const SETTING: &str = "GpuPreference";
/// High performance, as the Settings page writes it.
const HIGH_PERFORMANCE: &str = "2";

/// One program of one user.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GpuTarget {
    /// The user's SID, such as `S-1-5-21-...`.
    pub sid: String,
    /// The program's full path, such as `C:\Games\game.exe`.
    pub path: String,
}

/// Reads and writes one program's preference. `None`: no value.
pub struct GpuPreference;

impl Operation for GpuPreference {
    type Target = GpuTarget;
    type State = Option<String>;

    fn module(&self) -> ModuleId {
        ModuleId::GpuPreference
    }

    fn name(&self) -> &'static str {
        "set_gpu_preference"
    }

    fn read(&self, target: &GpuTarget) -> Result<Option<String>, OpError> {
        read_value(&user_root(target)?, KEY, &target.path)
    }

    fn write(
        &self,
        _: &Recorded,
        target: &GpuTarget,
        state: &Option<String>,
    ) -> Result<(), OpError> {
        write_value(&user_root(target)?, KEY, &target.path, state.as_deref())
    }
}

/// The user's loaded hive. `Gone` when the user is signed out.
fn user_root(target: &GpuTarget) -> Result<RegKey, OpError> {
    let sid = &target.sid;
    if !sid.starts_with("S-1-") || !sid[4..].chars().all(|c| c.is_ascii_digit() || c == '-') {
        return Err(OpError::Gone(format!("{sid} is not a user SID")));
    }
    match RegKey::predef(HKEY_USERS).open_subkey_with_flags(sid, KEY_QUERY_VALUE) {
        Ok(root) => Ok(root),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Err(OpError::Gone(
            "the user's settings are not loaded (signed out)".into(),
        )),
        Err(e) => Err(OpError::Failed(io_error("opening the user's settings", &e))),
    }
}

fn read_value(root: &RegKey, path: &str, name: &str) -> Result<Option<String>, OpError> {
    let key = match root.open_subkey_with_flags(path, KEY_QUERY_VALUE) {
        Ok(key) => key,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => {
            return Err(OpError::Failed(io_error(
                "reading the graphics preference",
                &e,
            )));
        }
    };
    match key.get_value::<String, _>(name) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(OpError::Gone(
            "the graphics preference is not text, so it is left as it is".into(),
        )),
    }
}

fn write_value(root: &RegKey, path: &str, name: &str, state: Option<&str>) -> Result<(), OpError> {
    let (key, _) = root
        .create_subkey_with_flags(path, KEY_SET_VALUE)
        .map_err(|e| OpError::Failed(io_error("opening the graphics preferences", &e)))?;
    let result = match state {
        Some(text) => key.set_value(name, &text.to_owned()),
        None => match key.delete_value(name) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            other => other,
        },
    };
    result.map_err(|e| OpError::Failed(io_error("writing the graphics preference", &e)))
}

/// `current` with high performance set, every other setting kept.
pub fn with_high_performance(current: Option<&str>) -> String {
    let mut out = String::new();
    let mut found = false;
    for part in current
        .unwrap_or("")
        .split(';')
        .filter(|p| !p.trim().is_empty())
    {
        let (key, _) = part.split_once('=').unwrap_or((part, ""));
        if key.trim().eq_ignore_ascii_case(SETTING) {
            found = true;
            out.push_str(&format!("{SETTING}={HIGH_PERFORMANCE};"));
        } else {
            out.push_str(part);
            out.push(';');
        }
    }
    if !found {
        out.push_str(&format!("{SETTING}={HIGH_PERFORMANCE};"));
    }
    out
}

/// Sets high performance for `path` for the user `sid`.
pub fn apply(journal: &mut Journal, session_id: u64, sid: &str, path: &str) -> ApplyOutcome {
    let target = GpuTarget {
        sid: sid.to_owned(),
        path: path.to_owned(),
    };
    let outcome = apply_with(journal, session_id, &GpuPreference, &target);
    // The file name only: the path can hold the user's account name.
    let file = path.rsplit('\\').next().unwrap_or_default();
    log_info!("gpu preference: {file}: {outcome:?}");
    outcome
}

fn apply_with<O>(journal: &mut Journal, session_id: u64, op: &O, target: &GpuTarget) -> ApplyOutcome
where
    O: Operation<Target = GpuTarget, State = Option<String>>,
{
    match op.read(target) {
        Ok(current) => {
            let desired = Some(with_high_performance(current.as_deref()));
            operation::apply(journal, session_id, op, target, &desired)
        }
        Err(OpError::Gone(why)) => ApplyOutcome::Skipped(why),
        Err(OpError::Failed(error)) => ApplyOutcome::Failed {
            error,
            record: None,
        },
    }
}

/// The SID of the user running process `pid`, as text: the app that sent
/// Start, while it is connected. Reads its token only, with query rights.
pub fn user_of_process(pid: u32) -> Option<String> {
    // SAFETY: handles opened here are closed here.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut token = HANDLE::default();
        let opened = OpenProcessToken(process, TOKEN_QUERY, &mut token);
        let _ = CloseHandle(process);
        opened.ok()?;
        let sid = sid_of(token);
        let _ = CloseHandle(token);
        sid
    }
}

fn sid_of(token: HANDLE) -> Option<String> {
    let mut buffer = vec![0u64; 64];
    let mut len = 0u32;
    // SAFETY: the buffer is 512 bytes, aligned for TOKEN_USER, and its
    // size is passed.
    unsafe {
        GetTokenInformation(
            token,
            TokenUser,
            Some(buffer.as_mut_ptr().cast()),
            (buffer.len() * 8) as u32,
            &mut len,
        )
    }
    .ok()?;
    // SAFETY: Windows filled a TOKEN_USER at the start of the buffer.
    let user = unsafe { &*buffer.as_ptr().cast::<TOKEN_USER>() };
    let mut text = PWSTR::null();
    // SAFETY: a SID inside the buffer; the string is freed below.
    unsafe { ConvertSidToStringSidW(user.User.Sid, &mut text) }.ok()?;
    // SAFETY: Windows returned a null-terminated string it allocated.
    let sid = unsafe { text.to_string() }.ok();
    unsafe {
        let _ = LocalFree(Some(HLOCAL(text.0.cast())));
    }
    sid
}

/// `\Device\HarddiskVolume3\dir\app.exe` as `C:\dir\app.exe`. `None`
/// when no drive letter maps to the device.
pub fn dos_path(native: &str) -> Option<String> {
    use windows::Win32::Storage::FileSystem::QueryDosDeviceW;
    for letter in b'A'..=b'Z' {
        let drive = format!("{}:", letter as char);
        let name: Vec<u16> = drive.encode_utf16().chain(Some(0)).collect();
        let mut target = [0u16; 512];
        // SAFETY: a null-terminated drive name and a buffer of its stated size.
        let len =
            unsafe { QueryDosDeviceW(windows::core::PCWSTR(name.as_ptr()), Some(&mut target)) };
        if len == 0 {
            continue;
        }
        let end = target.iter().position(|&c| c == 0)?;
        let device = String::from_utf16_lossy(&target[..end]);
        if let Some(rest) = native.strip_prefix(&device)
            && rest.starts_with('\\')
        {
            return Some(format!("{drive}{rest}"));
        }
    }
    None
}

fn io_error(what: &str, error: &io::Error) -> ErrorInfo {
    ErrorInfo::new(
        error.raw_os_error().map(|c| c as u32),
        format!("{what} failed: {error}"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::operation::OperationRestorer;
    use crate::process_target::testing::temp_dir;
    use std::sync::Arc;
    use winreg::enums::HKEY_CURRENT_USER;

    fn hkcu() -> RegKey {
        RegKey::predef(HKEY_CURRENT_USER)
    }

    /// [`GpuPreference`] on a key of the test's own under HKCU.
    struct TestStore(String);

    impl TestStore {
        fn new(tag: &str) -> Arc<Self> {
            let path = format!(r"Software\GameOptimizer-test-{}-{tag}", std::process::id());
            let _ = hkcu().delete_subkey_all(&path);
            Arc::new(Self(path))
        }
    }

    impl Drop for TestStore {
        fn drop(&mut self) {
            let _ = hkcu().delete_subkey_all(&self.0);
        }
    }

    impl Operation for TestStore {
        type Target = GpuTarget;
        type State = Option<String>;
        fn module(&self) -> ModuleId {
            GpuPreference.module()
        }
        fn name(&self) -> &'static str {
            GpuPreference.name()
        }
        fn read(&self, t: &GpuTarget) -> Result<Option<String>, OpError> {
            read_value(&hkcu(), &self.0, &t.path)
        }
        fn write(&self, _: &Recorded, t: &GpuTarget, s: &Option<String>) -> Result<(), OpError> {
            write_value(&hkcu(), &self.0, &t.path, s.as_deref())
        }
    }

    #[test]
    fn high_performance_is_set_and_other_settings_are_kept() {
        assert_eq!(with_high_performance(None), "GpuPreference=2;");
        assert_eq!(
            with_high_performance(Some("GpuPreference=1;")),
            "GpuPreference=2;"
        );
        assert_eq!(
            with_high_performance(Some("AutoHDREnable=1;GpuPreference=0;")),
            "AutoHDREnable=1;GpuPreference=2;"
        );
        assert_eq!(
            with_high_performance(Some("SwapEffectUpgradeEnable=1;")),
            "SwapEffectUpgradeEnable=1;GpuPreference=2;"
        );
    }

    #[test]
    fn the_preference_is_set_and_put_back_as_it_was() {
        let path = r"C:\Games\Test\game.exe";
        for (case, before) in [None, Some("AutoHDREnable=1;")].into_iter().enumerate() {
            let store = TestStore::new(&format!("gpu-{case}"));
            let target = GpuTarget {
                sid: "S-1-5-21-1".into(),
                path: path.into(),
            };
            let none: &Recorded = &unsafe_recorded();
            if let Some(text) = before {
                store.write(none, &target, &Some(text.into())).unwrap();
            }
            let dir = temp_dir(&format!("gpu-{case}"));
            let mut journal = Journal::open(Some(&dir));
            let outcome = apply_with(&mut journal, 1, &*store, &target);
            assert!(
                matches!(outcome, ApplyOutcome::Applied { .. }),
                "{outcome:?}"
            );
            assert_eq!(
                store.read(&target).unwrap(),
                Some(with_high_performance(before))
            );
            drop(journal);
            let mut journal = Journal::open(Some(&dir));
            let summary = journal.restore_incomplete(&[&OperationRestorer(store.clone())]);
            assert_eq!((summary.restored, summary.remaining), (1, 0), "{case}");
            assert_eq!(
                store.read(&target).unwrap(),
                before.map(str::to_owned),
                "{case}"
            );
            std::fs::remove_dir_all(&dir).unwrap();
        }
    }

    /// Writing the test's starting value needs no journal record.
    fn unsafe_recorded() -> Recorded {
        crate::operation::testing::recorded(0)
    }

    #[test]
    fn this_pcs_system_drive_maps_back_from_its_device() {
        let windir = std::env::var("WINDIR").unwrap();
        let native = crate::network::native_path_for_tests(&windir).unwrap();
        assert_eq!(
            dos_path(&native).unwrap().to_lowercase(),
            windir.to_lowercase()
        );
        assert_eq!(dos_path(r"\Device\NoSuchDevice\x.exe"), None);
    }

    #[test]
    fn this_processs_user_is_read_from_its_token() {
        let sid = user_of_process(std::process::id()).unwrap();
        assert!(sid.starts_with("S-1-5-"), "{sid}");
        assert_eq!(user_of_process(0), None);
    }

    #[test]
    fn a_sid_that_is_not_one_is_refused() {
        for bad in ["", "S-1-5-21-1\\..\\x", "HKLM"] {
            let target = GpuTarget {
                sid: bad.into(),
                path: "x".into(),
            };
            assert!(matches!(user_root(&target), Err(OpError::Gone(_))), "{bad}");
        }
    }
}
