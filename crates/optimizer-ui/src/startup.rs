//! "Launch on startup": per-user Run key entry for the UI/tray host.
//!
//! Registers only the UI host, started with `--minimized` so it goes
//! straight to the tray. It never starts an optimisation session.

use std::io;
use std::path::Path;

use winreg::RegKey;
use winreg::enums::{HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE};

pub const MINIMIZED_ARG: &str = "--minimized";
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const VALUE_NAME: &str = "GameOptimizer";

/// Command line stored in the Run key.
pub fn command_line(exe: &Path) -> String {
    format!("\"{}\" {MINIMIZED_ARG}", exe.display())
}

/// True only if the stored entry launches *this* executable. A stale entry
/// (exe moved or reinstalled elsewhere) is reported as not enabled, so the
/// checkbox never claims a startup that would launch the wrong path.
pub fn is_registered_for(stored: &str, exe: &Path) -> bool {
    stored.eq_ignore_ascii_case(&command_line(exe))
}

pub fn is_enabled() -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey_with_flags(RUN_KEY, KEY_QUERY_VALUE)
        .and_then(|key| key.get_value::<String, _>(VALUE_NAME))
        .is_ok_and(|stored| is_registered_for(&stored, &exe))
}

pub fn set_enabled(enable: bool) -> io::Result<()> {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    if enable {
        let (key, _) = hkcu.create_subkey(RUN_KEY)?;
        let exe = std::env::current_exe()?;
        key.set_value(VALUE_NAME, &command_line(&exe))
    } else {
        let key = match hkcu.open_subkey_with_flags(RUN_KEY, KEY_SET_VALUE) {
            Ok(key) => key,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(err) => return Err(err),
        };
        match key.delete_value(VALUE_NAME) {
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
            other => other,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stale_entry_is_not_enabled() {
        let exe = Path::new(r"C:\Apps\game-optimizer.exe");
        let current = command_line(exe);
        assert!(is_registered_for(&current, exe));
        assert!(is_registered_for(&current.to_uppercase(), exe));
        assert!(!is_registered_for(
            r#""C:\Old\game-optimizer.exe" --minimized"#,
            exe
        ));
        assert!(!is_registered_for(r#""C:\Apps\game-optimizer.exe""#, exe));
    }

    #[test]
    fn command_line_quotes_path_with_spaces() {
        let exe = Path::new(r"C:\Program Files\Game Optimizer\game-optimizer.exe");
        assert_eq!(
            command_line(exe),
            r#""C:\Program Files\Game Optimizer\game-optimizer.exe" --minimized"#
        );
    }
}
