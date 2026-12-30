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
/// The program paths games have run from, written by the service (ADR-040).
pub const PATHS_FILE_NAME: &str = "game-paths.json";
/// More than any list of games needs; the oldest go first.
const MAX_PATHS: usize = 32;

pub struct GameStore {
    /// `None` when there is no usable data folder or the file is unreadable.
    file: Option<PathBuf>,
    profiles: ProfileSet,
    /// Where `paths` is saved; `None` keeps it in memory.
    paths_file: Option<PathBuf>,
    paths: Vec<String>,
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
            Ok(profiles) => {
                let paths_file = dir.join(PATHS_FILE_NAME);
                // Only a memory: one that cannot be read starts empty.
                let paths = std::fs::read_to_string(&paths_file)
                    .ok()
                    .and_then(|text| serde_json::from_str(&text).ok())
                    .unwrap_or_default();
                (
                    Self {
                        file: Some(file),
                        profiles,
                        paths_file: Some(paths_file),
                        paths,
                    },
                    None,
                )
            }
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
            paths_file: None,
            paths: Vec::new(),
        }
    }

    /// The remembered paths whose program is still on the list and on disk,
    /// so that its graphics preference can be set before it next starts.
    pub fn known_paths(&self) -> Vec<String> {
        let listed = |name: &str| {
            self.profiles
                .profiles()
                .iter()
                .any(|g| g.executables.iter().any(|e| e.eq_ignore_ascii_case(name)))
        };
        self.paths
            .iter()
            .filter(|path| {
                let path = Path::new(path);
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(listed)
                    && path.is_file()
            })
            .cloned()
            .collect()
    }

    /// Keeps the paths a game was seen running from.
    pub fn remember_paths(&mut self, paths: &[String]) {
        let before = self.paths.len();
        for path in paths {
            if !self.paths.iter().any(|k| k.eq_ignore_ascii_case(path)) {
                self.paths.push(path.clone());
            }
        }
        if self.paths.len() == before {
            return;
        }
        let over = self.paths.len().saturating_sub(MAX_PATHS);
        self.paths.drain(..over);
        if let Some(file) = &self.paths_file
            && let Err(err) = save_paths(file, &self.paths)
        {
            log_error!("cannot save the game paths {}: {err}", file.display());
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

fn save_paths(file: &Path, paths: &[String]) -> io::Result<()> {
    let tmp = file.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(paths)?)?;
    std::fs::rename(&tmp, file)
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
    fn a_games_path_is_remembered_while_it_is_listed_and_present() {
        let dir = temp_dir("paths");
        let program = dir.join("racer.exe");
        std::fs::write(&program, "").unwrap();
        let path = program.to_string_lossy().into_owned();
        let (mut store, _) = GameStore::open(Some(&dir));
        store.add("Racer", "racer.exe").unwrap();
        store.remember_paths(&[path.clone(), path.to_uppercase()]);
        assert_eq!(store.known_paths(), std::slice::from_ref(&path));

        let (mut store, _) = GameStore::open(Some(&dir));
        assert_eq!(
            store.known_paths(),
            std::slice::from_ref(&path),
            "kept on disk"
        );
        store.remove("racer").unwrap();
        assert!(store.known_paths().is_empty(), "no longer listed");
        store.add("Racer", "racer.exe").unwrap();
        std::fs::remove_file(&program).unwrap();
        assert!(store.known_paths().is_empty(), "no longer on disk");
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
