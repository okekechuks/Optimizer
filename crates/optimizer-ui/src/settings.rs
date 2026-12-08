//! Per-user UI preferences (%APPDATA%\GameOptimizer\ui-settings.json).
//!
//! Only the theme lives here. The startup checkbox reads the Windows Run
//! key directly so it always reflects the real registration state.

use std::fs;
use std::io;
use std::path::PathBuf;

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
}

impl Default for UiSettings {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            // Approved UI draft defaults to Dark.
            theme: Theme::Dark,
        }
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
        };
        let text = serde_json::to_string(&settings).unwrap();
        assert_eq!(parse(&text), settings);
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
