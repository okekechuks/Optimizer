//! Reading an image path as Windows gives it.
//!
//! The process list reports NT paths (`\Device\HarddiskVolume3\Windows\...`).
//! Other sources give `C:\...`, `\\?\C:\...`, `\??\C:\...` or, for the
//! session manager, `\SystemRoot\...`. All of them reduce to the folder
//! names below the volume, lowercase, so rules do not depend on the form.

use std::sync::OnceLock;

use windows::Win32::System::SystemInformation::GetSystemWindowsDirectoryW;

/// An image path split into what rules look at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImagePath {
    /// Folder names below the volume, lowercase, without the file name.
    pub folders: Vec<String>,
    /// The file name, lowercase. Empty for an empty path.
    pub file: String,
    /// More than a bare file name, so the folder is known.
    pub has_folders: bool,
}

impl ImagePath {
    pub fn parse(image: &str) -> Self {
        let lower = image.trim().to_lowercase();
        let parts: Vec<&str> = lower
            .split(['\\', '/'])
            .filter(|part| !part.is_empty())
            .collect();
        let Some((&file, folders)) = parts.split_last() else {
            return Self {
                folders: Vec::new(),
                file: String::new(),
                has_folders: false,
            };
        };
        let has_folders = !folders.is_empty();
        let mut folders: Vec<&str> = folders.to_vec();
        // `\\?\C:`, `\??\C:` and `C:` prefixes, then `\Device\<volume>`.
        if matches!(folders.first(), Some(&"?" | &"??" | &".")) {
            folders.remove(0);
        }
        if folders.first().is_some_and(|f| is_drive(f)) {
            folders.remove(0);
        } else if folders.first() == Some(&"device") {
            // `\Device\HarddiskVolume3` is the volume. `\Device\Mup\server\
            // share` is a network share, which counts as the volume.
            let volume = if folders.get(1) == Some(&"mup") { 4 } else { 2 };
            folders.drain(..folders.len().min(volume));
        } else if folders.first() == Some(&"systemroot") {
            folders.splice(0..1, system_root().iter().map(String::as_str));
        }
        Self {
            folders: folders.into_iter().map(str::to_owned).collect(),
            file: file.to_owned(),
            has_folders,
        }
    }

    /// In the Windows folder or below it. That is the folder this Windows
    /// runs from, whatever it is called, and also any top-level folder named
    /// `Windows` on any volume, which can only protect more.
    pub fn in_windows_folder(&self) -> bool {
        self.folders.starts_with(system_root())
            || self.folders.first().is_some_and(|f| f == "windows")
    }

    /// Whether any folder is named `name`.
    pub fn has_folder(&self, name: &str) -> bool {
        self.folders.iter().any(|f| f == name)
    }

    /// The vendor folder in `Program Files`, `Program Files (x86)` or
    /// `ProgramData` that holds this file, with the folder below it for
    /// `ProgramData\Microsoft`, where Defender keeps its engine.
    pub fn vendor_folder(&self) -> Option<(&str, Option<&str>)> {
        let root = self.folders.iter().position(|f| {
            matches!(
                f.as_str(),
                "program files" | "program files (x86)" | "programdata"
            )
        })?;
        let vendor = self.folders.get(root + 1)?;
        let below = self.folders.get(root + 2).map(String::as_str);
        Some((vendor, below))
    }
}

/// The folders of the Windows folder below its volume, lowercase: usually
/// `["windows"]`. Read once from Windows, not from the environment.
pub fn system_root() -> &'static [String] {
    static ROOT: OnceLock<Vec<String>> = OnceLock::new();
    ROOT.get_or_init(|| {
        let mut buffer = [0u16; 512];
        // SAFETY: the buffer and its length are passed together.
        let len = unsafe { GetSystemWindowsDirectoryW(Some(&mut buffer)) } as usize;
        let folders = (len > 0 && len < buffer.len())
            .then(|| String::from_utf16_lossy(&buffer[..len]))
            .map(|root| ImagePath::parse(&format!(r"{root}\x")).folders)
            .unwrap_or_default();
        if folders.is_empty() {
            vec!["windows".to_owned()]
        } else {
            folders
        }
    })
}

fn is_drive(part: &str) -> bool {
    matches!(part.as_bytes(), [letter, b':'] if letter.is_ascii_alphabetic())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folders(image: &str) -> Vec<String> {
        ImagePath::parse(image).folders
    }

    #[test]
    fn every_form_of_a_path_gives_the_same_folders() {
        let expected = vec!["windows".to_owned(), "system32".to_owned()];
        for image in [
            r"\Device\HarddiskVolume3\Windows\System32\svchost.exe",
            r"C:\Windows\System32\svchost.exe",
            r"\\?\C:\Windows\System32\svchost.exe",
            r"\??\C:\Windows\System32\svchost.exe",
            r"\SystemRoot\System32\svchost.exe",
            "c:/windows/system32/SVCHOST.EXE",
        ] {
            let path = ImagePath::parse(image);
            assert_eq!(path.folders, expected, "{image}");
            assert_eq!(path.file, "svchost.exe", "{image}");
            assert!(path.has_folders && path.in_windows_folder(), "{image}");
        }
    }

    #[test]
    fn a_bare_name_has_no_known_folder() {
        let path = ImagePath::parse("Game.exe");
        assert_eq!((path.file.as_str(), path.has_folders), ("game.exe", false));
        assert!(!path.in_windows_folder());
        let none = ImagePath::parse("");
        assert_eq!((none.file.as_str(), none.has_folders), ("", false));
        assert!(!ImagePath::parse("   ").has_folders);
    }

    #[test]
    fn network_and_odd_prefixes_do_not_look_like_the_windows_folder() {
        assert!(folders(r"\Device\Mup\server\share\game.exe").is_empty());
        assert!(!ImagePath::parse(r"\Device\Mup\server\windows\x.exe").in_windows_folder());
        assert!(!ImagePath::parse(r"C:\Users\me\AppData\Windows\x.exe").in_windows_folder());
        assert!(!ImagePath::parse(r"C:\Program Files\Windows Defender\x.exe").in_windows_folder());
    }

    #[test]
    fn vendor_folder_is_the_one_below_program_files() {
        let path = ImagePath::parse(
            r"\Device\HarddiskVolume3\Program Files\NVIDIA Corporation\Display.NvContainer\a.exe",
        );
        assert_eq!(
            path.vendor_folder(),
            Some(("nvidia corporation", Some("display.nvcontainer")))
        );
        let defender = ImagePath::parse(
            r"C:\ProgramData\Microsoft\Windows Defender\Platform\4.18\MsMpEng.exe",
        );
        assert_eq!(
            defender.vendor_folder(),
            Some(("microsoft", Some("windows defender")))
        );
        assert_eq!(
            ImagePath::parse(r"D:\Games\Foo\foo.exe").vendor_folder(),
            None
        );
        // A file directly in Program Files has no vendor folder.
        assert_eq!(
            ImagePath::parse(r"C:\Program Files\x.exe").vendor_folder(),
            None
        );
    }

    #[test]
    fn the_real_windows_folder_is_recognised() {
        let root = system_root();
        assert!(!root.is_empty());
        let from_env = std::env::var("SystemRoot").unwrap();
        assert_eq!(ImagePath::parse(&format!(r"{from_env}\x")).folders, root);
        let inside = ImagePath::parse(&format!(r"{from_env}\System32\x.exe"));
        assert!(inside.in_windows_folder());
        let session_manager = ImagePath::parse(r"\SystemRoot\System32\smss.exe");
        assert!(session_manager.in_windows_folder());
        assert!(session_manager.folders.starts_with(root));
    }

    #[test]
    fn odd_input_never_panics() {
        for image in [
            "\\",
            "\\\\",
            "\\Device",
            "\\Device\\",
            "C:",
            "C:\\",
            "?",
            "\\??\\",
            "a\\",
            "\u{0}",
            "é\\ü.exe",
        ] {
            let _ = ImagePath::parse(image);
        }
    }
}
