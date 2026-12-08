//! The service's data folder: logs and the game list (ADR-017).
//!
//! The service runs as SYSTEM, reads trusted configuration from this folder
//! and writes logs into it. By default ProgramData lets standard users
//! create files and folders inside its subfolders, and a user who creates
//! the folder first owns it. Either would let a user plant configuration or
//! redirect SYSTEM's writes with links. So the folder:
//! - is created with a protected DACL (security::DATA_DIR_SDDL), and that
//!   DACL is re-applied every time it is opened;
//! - is refused outright if it is a link (reparse point) or is owned by an
//!   account other than SYSTEM, Administrators, TrustedInstaller or the
//!   account this process runs as.
//!
//! A refused folder is not used at all: no logs and no game list.

use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};

use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, ERROR_SUCCESS, HANDLE, HLOCAL, LocalFree,
};
use windows::Win32::Security::Authorization::{
    ConvertSidToStringSidW, GetNamedSecurityInfoW, SE_FILE_OBJECT, SetNamedSecurityInfoW,
};
use windows::Win32::Security::{
    DACL_SECURITY_INFORMATION, GetTokenInformation, OWNER_SECURITY_INFORMATION,
    PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, TOKEN_QUERY, TOKEN_USER,
    TokenUser,
};
use windows::Win32::Storage::FileSystem::{CreateDirectoryW, FILE_ATTRIBUTE_REPARSE_POINT};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::core::{PCWSTR, PWSTR};

use crate::security::{DATA_DIR_SDDL, PRIVATE_DIR_SDDL, SecurityDescriptor};

const SYSTEM_SID: &str = "S-1-5-18";
const ADMINISTRATORS_SID: &str = "S-1-5-32-544";
const TRUSTED_INSTALLER_SID: &str =
    "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464";

/// `%ProgramData%\GameOptimizer`, used by the installed service.
pub fn service_dir() -> PathBuf {
    std::env::var_os("ProgramData")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"))
        .join("GameOptimizer")
}

/// `%LOCALAPPDATA%\GameOptimizer\service-dev`, used by `run` in a console,
/// so development never touches the installed service's data.
pub fn console_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("GameOptimizer")
        .join("service-dev")
}

/// Creates or re-secures `dir` and returns it, or explains why it cannot
/// be trusted.
pub fn prepare(dir: &Path) -> Result<PathBuf, String> {
    prepare_with(dir, DATA_DIR_SDDL)
}

/// Like [`prepare`] for a folder inside the data folder that standard users
/// may not even read (the recovery journal).
pub fn prepare_private(dir: &Path) -> Result<PathBuf, String> {
    prepare_with(dir, PRIVATE_DIR_SDDL)
}

fn prepare_with(dir: &Path, sddl: &str) -> Result<PathBuf, String> {
    let shown = dir.display();
    if let Some(parent) = dir.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
    }
    let descriptor = SecurityDescriptor::from_sddl(sddl).map_err(|e| e.to_string())?;
    let wide = wide(dir);
    // SAFETY: NUL-terminated path; the attributes outlive the call.
    match unsafe { CreateDirectoryW(PCWSTR(wide.as_ptr()), Some(descriptor.attributes())) } {
        Ok(()) => {}
        Err(e) if e.code() == ERROR_ALREADY_EXISTS.to_hresult() => {}
        Err(e) => return Err(format!("cannot create {shown}: {e}")),
    }

    let meta = std::fs::symlink_metadata(dir).map_err(|e| format!("cannot read {shown}: {e}"))?;
    if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        return Err(format!(
            "{shown} is a link, not a folder; refusing to use it"
        ));
    }
    if !meta.is_dir() {
        return Err(format!("{shown} is not a folder"));
    }
    let owner = owner_sid(&wide).map_err(|e| format!("cannot read the owner of {shown}: {e}"))?;
    let me = current_user_sid().map_err(|e| format!("cannot read this process's account: {e}"))?;
    if !is_trusted_owner(&owner, &me) {
        return Err(format!(
            "{shown} is owned by {owner}, not by SYSTEM or Administrators; refusing to use it. \
             An administrator should make Administrators its owner \
             (icacls \"{shown}\" /setowner *S-1-5-32-544) and restart the service. \
             Do not delete it: a journal subfolder holds the original state of changes."
        ));
    }

    let dacl = descriptor.dacl().map_err(|e| e.to_string())?;
    // SAFETY: NUL-terminated path; the DACL lives in `descriptor`.
    let status = unsafe {
        SetNamedSecurityInfoW(
            PCWSTR(wide.as_ptr()),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            None,
            None,
            Some(dacl),
            None,
        )
    };
    if status != ERROR_SUCCESS {
        return Err(format!(
            "cannot secure {shown}: {}",
            std::io::Error::from_raw_os_error(status.0 as i32)
        ));
    }
    Ok(dir.to_path_buf())
}

/// Refuses a file inside a prepared folder that is a link, is not a plain
/// file, or is owned by an account other than the trusted ones. Securing the
/// folder does not change who owns files that were already in it, and an
/// owner can always read and change its file.
pub fn check_file(file: &Path) -> Result<(), String> {
    let shown = file.display();
    let meta = std::fs::symlink_metadata(file).map_err(|e| format!("cannot read {shown}: {e}"))?;
    if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        return Err(format!("{shown} is a link, not a file; refusing to use it"));
    }
    if !meta.is_file() {
        return Err(format!("{shown} is not a file"));
    }
    let owner =
        owner_sid(&wide(file)).map_err(|e| format!("cannot read the owner of {shown}: {e}"))?;
    let me = current_user_sid().map_err(|e| format!("cannot read this process's account: {e}"))?;
    if !is_trusted_owner(&owner, &me) {
        return Err(format!(
            "{shown} is owned by {owner}, not by SYSTEM or Administrators; refusing to use it. \
             If an administrator edited it, make Administrators its owner \
             (icacls \"{shown}\" /setowner *S-1-5-32-544) and restart the service"
        ));
    }
    Ok(())
}

fn is_trusted_owner(owner: &str, current_user: &str) -> bool {
    [
        SYSTEM_SID,
        ADMINISTRATORS_SID,
        TRUSTED_INSTALLER_SID,
        current_user,
    ]
    .contains(&owner)
}

fn wide(path: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str().encode_wide().chain([0]).collect()
}

fn owner_sid(path: &[u16]) -> Result<String, std::io::Error> {
    let mut owner = PSID::default();
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    // SAFETY: NUL-terminated path; `owner` points into `descriptor`, freed below.
    let status = unsafe {
        GetNamedSecurityInfoW(
            PCWSTR(path.as_ptr()),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION,
            Some(&mut owner),
            None,
            None,
            None,
            &mut descriptor,
        )
    };
    if status != ERROR_SUCCESS {
        return Err(std::io::Error::from_raw_os_error(status.0 as i32));
    }
    let text = sid_string(owner);
    // SAFETY: allocated by GetNamedSecurityInfoW.
    unsafe {
        let _ = LocalFree(Some(HLOCAL(descriptor.0)));
    }
    text
}

fn current_user_sid() -> Result<String, std::io::Error> {
    let mut token = HANDLE::default();
    // SAFETY: pseudo-handle for this process; the token is closed below.
    unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) }?;
    // TOKEN_USER plus the SID it points to; 256 bytes is ample.
    let mut buffer = [0u64; 32];
    let mut len = 0u32;
    // SAFETY: the buffer is 8-byte aligned and its size is passed.
    let result = unsafe {
        GetTokenInformation(
            token,
            TokenUser,
            Some(buffer.as_mut_ptr().cast()),
            size_of_val(&buffer) as u32,
            &mut len,
        )
    };
    // SAFETY: opened above.
    unsafe {
        let _ = CloseHandle(token);
    }
    result?;
    // SAFETY: GetTokenInformation filled a TOKEN_USER at the buffer start.
    let user = unsafe { &*buffer.as_ptr().cast::<TOKEN_USER>() };
    sid_string(user.User.Sid)
}

fn sid_string(sid: PSID) -> Result<String, std::io::Error> {
    let mut text = PWSTR::null();
    // SAFETY: valid SID; the string is freed below.
    unsafe { ConvertSidToStringSidW(sid, &mut text) }?;
    // SAFETY: NUL-terminated string from the call above.
    let result = unsafe { text.to_string() }.map_err(std::io::Error::other);
    // SAFETY: allocated by ConvertSidToStringSidW.
    unsafe {
        let _ = LocalFree(Some(HLOCAL(text.0.cast())));
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("go-datadir-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn trusted_owners() {
        let me = "S-1-5-21-1-2-3-1001";
        assert!(is_trusted_owner(SYSTEM_SID, me));
        assert!(is_trusted_owner(ADMINISTRATORS_SID, me));
        assert!(is_trusted_owner(me, me));
        assert!(!is_trusted_owner("S-1-5-21-1-2-3-1002", me));
    }

    #[test]
    fn creates_a_protected_folder() {
        let dir = temp("create");
        assert_eq!(prepare(&dir).unwrap(), dir);
        // Secured again on the next start without complaint.
        prepare(&dir).unwrap();
        let sddl = std::process::Command::new("icacls")
            .arg(&dir)
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&sddl.stdout);
        assert!(
            !text.contains("(I)"),
            "nothing inherited from the parent: {text}"
        );
        assert!(!text.contains("WD,AD"), "users cannot add files: {text}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_private_folder_has_no_access_for_users() {
        let dir = temp("private");
        assert_eq!(prepare_private(&dir).unwrap(), dir);
        prepare_private(&dir).unwrap();
        // Read back as SDDL, which names accounts by locale-neutral codes
        // (icacls prints localised names).
        let sddl = dacl_sddl(&dir);
        assert!(
            sddl.starts_with("D:P"),
            "the DACL must be protected: {sddl}"
        );
        for code in ["SY", "BA"] {
            assert!(
                sddl.contains(&format!(";;;{code})")),
                "{code} missing: {sddl}"
            );
        }
        for code in ["BU", "WD", "AU", "IU"] {
            assert!(
                !sddl.contains(&format!(";;;{code})")),
                "{code} has access: {sddl}"
            );
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn dacl_sddl(path: &Path) -> String {
        use windows::Win32::Security::Authorization::ConvertSecurityDescriptorToStringSecurityDescriptorW;
        let wide = wide(path);
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        // SAFETY: NUL-terminated path; the descriptor is freed below.
        let status = unsafe {
            GetNamedSecurityInfoW(
                PCWSTR(wide.as_ptr()),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                None,
                None,
                None,
                None,
                &mut descriptor,
            )
        };
        assert_eq!(status, ERROR_SUCCESS);
        let mut text = PWSTR::null();
        // SAFETY: a valid descriptor; the string is freed below.
        unsafe {
            ConvertSecurityDescriptorToStringSecurityDescriptorW(
                descriptor,
                1,
                DACL_SECURITY_INFORMATION,
                &mut text,
                None,
            )
        }
        .unwrap();
        // SAFETY: NUL-terminated string from the call above.
        let result = unsafe { text.to_string() }.unwrap();
        // SAFETY: both allocated by the calls above.
        unsafe {
            let _ = LocalFree(Some(HLOCAL(text.0.cast())));
            let _ = LocalFree(Some(HLOCAL(descriptor.0)));
        }
        result
    }

    #[test]
    fn a_file_is_checked_for_links_and_owner() {
        let dir = temp("file-check");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.json");
        std::fs::write(&file, "{}").unwrap();
        check_file(&file).unwrap();
        assert!(check_file(&dir.join("missing.json")).is_err());
        assert!(check_file(&dir).unwrap_err().contains("not a file"));

        let link = dir.join("link.json");
        // Needs a privilege that ordinary accounts may lack; skip then.
        if std::os::windows::fs::symlink_file(&file, &link).is_ok() {
            assert!(check_file(&link).unwrap_err().contains("is a link"));
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn refuses_a_junction() {
        let target = temp("target");
        let link = temp("junction");
        std::fs::create_dir(&target).unwrap();
        let made = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(&link)
            .arg(&target)
            .output()
            .unwrap();
        assert!(made.status.success());
        let err = prepare(&link).unwrap_err();
        assert!(err.contains("is a link"), "{err}");
        std::fs::remove_dir(&link).unwrap();
        std::fs::remove_dir(&target).unwrap();
    }
}
