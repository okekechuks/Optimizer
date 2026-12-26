//! Per-user UI preferences (%APPDATA%\GameOptimizer\ui-settings.json).
//!
//! The theme and the keep-online list (GO-045) live here. The startup
//! checkbox reads the Windows Run key directly so it always reflects the
//! real registration state.

use std::fs;
use std::io;
use std::path::PathBuf;

use process_engine::network::MAX_KEEP_ONLINE;
use serde::{Deserialize, Serialize};

use crate::ThemeMode;

pub const SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    Light,
    Dark,
    System,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UiSettings {
    pub schema_version: u32,
    pub theme: Theme,
    /// Program file names, lowercase, that keep the internet when the
    /// network block is on (D6). Sent with Start; the service checks them.
    /// Absent in files saved before it existed.
    #[serde(default)]
    pub keep_online: Vec<String>,
}

impl Default for UiSettings {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            // Approved UI draft defaults to Dark.
            theme: Theme::Dark,
            keep_online: Vec::new(),
        }
    }
}

impl UiSettings {
    /// Adds a program to the keep-online list. False if it was there.
    pub fn keep(&mut self, file_name: &str) -> bool {
        let name = file_name.trim().to_lowercase();
        if name.is_empty() || self.keep_online.contains(&name) {
            return false;
        }
        self.keep_online.push(name);
        self.keep_online.sort();
        true
    }

    /// Adds several programs and returns those that were new. Refuses them all
    /// if the list would grow past what the service accepts.
    pub fn keep_all(&mut self, file_names: &[String]) -> Result<Vec<String>, String> {
        let mut grown = self.clone();
        let added: Vec<String> = file_names
            .iter()
            .filter(|name| grown.keep(name))
            .map(|name| name.trim().to_lowercase())
            .collect();
        if grown.keep_online.len() > MAX_KEEP_ONLINE {
            return Err(format!(
                "At most {MAX_KEEP_ONLINE} apps can be listed. Remove some first."
            ));
        }
        *self = grown;
        Ok(added)
    }

    /// Takes a program off the keep-online list. False if it was not there.
    pub fn forget(&mut self, file_name: &str) -> bool {
        let before = self.keep_online.len();
        self.keep_online.retain(|n| n != file_name);
        self.keep_online.len() != before
    }
}

impl From<Theme> for ThemeMode {
    fn from(theme: Theme) -> Self {
        match theme {
            Theme::Light => ThemeMode::Light,
            Theme::Dark => ThemeMode::Dark,
            Theme::System => ThemeMode::System,
        }
    }
}

impl From<ThemeMode> for Theme {
    fn from(mode: ThemeMode) -> Self {
        match mode {
            ThemeMode::Light => Theme::Light,
            ThemeMode::Dark => Theme::Dark,
            ThemeMode::System => Theme::System,
        }
    }
}

fn settings_path() -> Option<PathBuf> {
    let appdata = std::env::var_os("APPDATA")?;
    Some(
        PathBuf::from(appdata)
            .join("GameOptimizer")
            .join("ui-settings.json"),
    )
}

/// Parse settings; anything invalid or from an unknown schema yields defaults.
pub fn parse(text: &str) -> UiSettings {
    match serde_json::from_str::<UiSettings>(text) {
        Ok(settings) if settings.schema_version == SCHEMA_VERSION => settings,
        _ => UiSettings::default(),
    }
}

pub fn load() -> UiSettings {
    settings_path()
        .and_then(|path| fs::read_to_string(path).ok())
        .map(|text| parse(&text))
        .unwrap_or_default()
}

/// Atomic save: write a temp file, then replace the real one.
pub fn save(settings: &UiSettings) -> io::Result<()> {
    let path = settings_path()
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "APPDATA is not set"))?;
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    let text = serde_json::to_string_pretty(settings).map_err(io::Error::other)?;
    fs::write(&tmp, text)?;
    fs::rename(&tmp, &path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips() {
        let settings = UiSettings {
            schema_version: SCHEMA_VERSION,
            theme: Theme::System,
            keep_online: vec!["brave.exe".into()],
        };
        let text = serde_json::to_string(&settings).unwrap();
        assert_eq!(parse(&text), settings);
    }

    #[test]
    fn a_file_from_before_the_keep_online_list_still_loads() {
        let text = r#"{"schema_version":1,"theme":"light"}"#;
        let settings = parse(text);
        assert_eq!(settings.theme, Theme::Light);
        assert!(settings.keep_online.is_empty());
    }

    #[test]
    fn the_keep_online_list_is_sorted_lowercase_and_without_repeats() {
        let mut settings = UiSettings::default();
        assert!(settings.keep("Code.exe"));
        assert!(settings.keep("brave.exe"));
        assert!(!settings.keep("CODE.EXE"));
        assert_eq!(settings.keep_online, ["brave.exe", "code.exe"]);
        assert!(settings.forget("brave.exe"));
        assert!(!settings.forget("brave.exe"));
        assert_eq!(settings.keep_online, ["code.exe"]);
    }

    #[test]
    fn several_apps_are_added_together_or_not_at_all() {
        let mut settings = UiSettings::default();
        settings.keep("a.exe");
        let added = settings.keep_all(&["B.exe".into(), "a.exe".into()]);
        assert_eq!(added, Ok(vec!["b.exe".to_owned()]));
        assert_eq!(settings.keep_online, ["a.exe", "b.exe"]);

        let too_many: Vec<String> = (0..MAX_KEEP_ONLINE).map(|n| format!("{n}.exe")).collect();
        assert!(settings.keep_all(&too_many).is_err());
        assert_eq!(settings.keep_online, ["a.exe", "b.exe"]);
    }

    #[test]
    fn invalid_json_falls_back_to_defaults() {
        assert_eq!(parse("not json"), UiSettings::default());
        assert_eq!(parse(""), UiSettings::default());
    }

    #[test]
    fn unknown_theme_falls_back_to_defaults() {
        let text = r#"{"schema_version":1,"theme":"neon"}"#;
        assert_eq!(parse(text), UiSettings::default());
    }

    #[test]
    fn unknown_schema_falls_back_to_defaults() {
        let text = r#"{"schema_version":99,"theme":"light"}"#;
        assert_eq!(parse(text), UiSettings::default());
    }

    #[test]
    fn theme_maps_both_ways() {
        for theme in [Theme::Light, Theme::Dark, Theme::System] {
            assert_eq!(Theme::from(ThemeMode::from(theme)), theme);
        }
    }
}
