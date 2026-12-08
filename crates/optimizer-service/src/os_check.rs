//! Supported-OS check (ADR-012: Windows 11 24H2+, build 26100 or later).

use winreg::RegKey;
use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_QUERY_VALUE};

pub const MIN_SUPPORTED_BUILD: u32 = 26100;

/// Current Windows build number, read from the registry because
/// GetVersionEx reports a compatibility version to unmanifested programs.
pub fn current_build() -> Option<u32> {
    RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(
            r"SOFTWARE\Microsoft\Windows NT\CurrentVersion",
            KEY_QUERY_VALUE,
        )
        .and_then(|key| key.get_value::<String, _>("CurrentBuildNumber"))
        .ok()
        .and_then(|build| build.trim().parse().ok())
}

pub fn is_supported(build: Option<u32>) -> bool {
    build.is_some_and(|b| b >= MIN_SUPPORTED_BUILD)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn supported_builds() {
        assert!(is_supported(Some(26100)));
        assert!(is_supported(Some(26200)));
        assert!(!is_supported(Some(22631)));
        assert!(!is_supported(Some(19045)));
        // Unknown build: refuse rather than guess.
        assert!(!is_supported(None));
    }
}
