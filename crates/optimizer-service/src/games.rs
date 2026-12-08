//! The game list: `profiles.json` in the secured data folder (ADR-017).
//!
//! Only the service writes the file. The UI changes it through validated
//! pipe commands. If the file exists but cannot be read, it is left
//! untouched and changes are refused until an administrator fixes or
//! deletes it, so a typo in a hand-edited file is never overwritten.

use std::io;
use std::path::{Path, PathBuf};

use game_detection::ProfileSet;
use optimizer_core::protocol::{GameSummary, RejectReason, ServiceIssue};

use crate::log::log_error;

pub const FILE_NAME: &str = "profiles.json";

pub struct GameStore {
    /// `None` when there is no usable data folder or the file is unreadable.
    file: Option<PathBuf>,
    profiles: ProfileSet,
}

impl GameStore {
    /// Loads the list from a secured data folder. Returns the issue to show
    /// if the file exists but cannot be used.
    pub fn open(data_dir: Option<&Path>) -> (Self, Option<ServiceIssue>) {
        let Some(dir) = data_dir else {
            return (Self::unavailable(), None);
        };
        let file = dir.join(FILE_NAME);
        match ProfileSet::load(&file) {
            Ok(profiles) => (
                Self {
                    file: Some(file),
                    profiles,
                },
                None,
            ),
            Err(err) => {
                log_error!("game list {} not loaded: {err}", file.display());
                (Self::unavailable(), Some(ServiceIssue::GameListUnreadable))
            }
        }
    }

    fn unavailable() -> Self {
        Self {
            file: None,
            profiles: ProfileSet::default(),
        }
    }

    pub fn profiles(&self) -> &ProfileSet {
        &self.profiles
    }

    pub fn summaries(&self) -> Vec<GameSummary> {
        self.profiles
            .profiles()
            .iter()
            .map(|p| GameSummary {
                id: p.id.clone(),
                display_name: p.display_name.clone(),
                executables: p.executables.clone(),
            })
            .collect()
    }

    /// Adds a game and returns its id.
    pub fn add(&mut self, display_name: &str, executable: &str) -> Result<String, RejectReason> {
        self.writable()?;
        let (next, id) = self
            .profiles
            .with_game(display_name, executable)
            .map_err(|e| RejectReason::Invalid(e.reason()))?;
        self.commit(next)?;
        Ok(id)
    }

    /// Removes a game. `Ok(false)` if there is no game with that id.
    pub fn remove(&mut self, id: &str) -> Result<bool, RejectReason> {
        self.writable()?;
        match self.profiles.without(id) {
            Some(next) => self.commit(next).map(|()| true),
            None => Ok(false),
        }
    }

    fn writable(&self) -> Result<&Path, RejectReason> {
        self.file.as_deref().ok_or(RejectReason::GamesUnavailable)
    }

    fn commit(&mut self, next: ProfileSet) -> Result<(), RejectReason> {
        let file = self.writable()?;
        save(file, &next).map_err(|err| {
            log_error!("cannot save the game list {}: {err}", file.display());
            RejectReason::Invalid(format!("The game list could not be saved: {err}"))
        })?;
        self.profiles = next;
        Ok(())
    }
}

/// Writes a temporary file and renames it over the old one, so a crash
/// never leaves a half-written list.
fn save(file: &Path, profiles: &ProfileSet) -> io::Result<()> {
    let text = serde_json::to_string_pretty(&profiles.to_file())?;
    let tmp = file.with_extension("json.tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, file)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("go-games-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn add_remove_and_reload() {
        let dir = temp_dir("roundtrip");
        let (mut store, issue) = GameStore::open(Some(&dir));
        assert!(issue.is_none());
        let id = store.add("Racer", "racer.exe").unwrap();
        assert_eq!(id, "racer");
        assert!(matches!(
            store.add("Racer 2", "RACER.exe"),
            Err(RejectReason::Invalid(_))
        ));

        let (reloaded, _) = GameStore::open(Some(&dir));
        assert_eq!(reloaded.summaries(), store.summaries());

        assert_eq!(store.remove("racer"), Ok(true));
        assert_eq!(store.remove("racer"), Ok(false));
        assert!(GameStore::open(Some(&dir)).0.summaries().is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn unreadable_file_is_left_untouched() {
        let dir = temp_dir("broken");
        let file = dir.join(FILE_NAME);
        std::fs::write(&file, "{ not json").unwrap();
        let (mut store, issue) = GameStore::open(Some(&dir));
        assert_eq!(issue, Some(ServiceIssue::GameListUnreadable));
        assert_eq!(
            store.add("Racer", "racer.exe"),
            Err(RejectReason::GamesUnavailable)
        );
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{ not json");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn no_data_folder_means_no_changes() {
        let (mut store, issue) = GameStore::open(None);
        assert!(issue.is_none());
        assert_eq!(
            store.add("Racer", "racer.exe"),
            Err(RejectReason::GamesUnavailable)
        );
    }
}
