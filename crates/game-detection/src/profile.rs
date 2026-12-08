//! Game profiles (GO-023): which executables are a game, and which other
//! processes it depends on.
//!
//! Profiles are versioned and validated before use. Matching is by
//! executable file name, case-insensitively. Only executables a profile
//! lists count as its dependencies: a process the game happens to start is
//! not trusted as a dependency because of that (ARCHITECTURE §3.3).

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::identity::ProcessInfo;
use crate::tracker::ProcessTracker;

pub const PROFILE_SCHEMA_VERSION: u32 = 1;
pub const MAX_PROFILES: usize = 64;
pub const MAX_EXECUTABLES: usize = 16;
pub const MAX_DEPENDENCIES: usize = 32;
const MAX_ID_LEN: usize = 64;
const MAX_DISPLAY_NAME_LEN: usize = 100;
const MAX_FILE_NAME_LEN: usize = 255;
/// Profiles files larger than this are refused without being read.
pub const MAX_PROFILE_FILE_BYTES: u64 = 256 * 1024;

/// Executables that host many unrelated components, belong to Windows, or
/// are this product. Matching them by name would capture far more than one
/// game, so a profile may not list them (OPTIMIZATION_SAFETY §2.2).
const SHARED_HOSTS: &[&str] = &[
    "svchost.exe",
    "dllhost.exe",
    "rundll32.exe",
    "conhost.exe",
    "explorer.exe",
    "runtimebroker.exe",
    "taskhostw.exe",
    "sihost.exe",
    "services.exe",
    "lsass.exe",
    "csrss.exe",
    "wininit.exe",
    "winlogon.exe",
    "smss.exe",
    "dwm.exe",
    "cmd.exe",
    "powershell.exe",
    "pwsh.exe",
    "wscript.exe",
    "cscript.exe",
    "mshta.exe",
    "msiexec.exe",
    "game-optimizer.exe",
    "game-optimizer-service.exe",
];

/// The on-disk format.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProfileFile {
    pub schema_version: u32,
    pub profiles: Vec<GameProfile>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GameProfile {
    /// Stable identifier: lowercase letters, digits and `-`.
    pub id: String,
    pub display_name: String,
    /// File names of the game's own executables, such as `game.exe`.
    pub executables: Vec<String>,
    #[serde(default)]
    pub dependencies: Vec<Dependency>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Dependency {
    /// File name, such as `EasyAntiCheat.exe`.
    pub executable: String,
    pub role: DependencyRole,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DependencyRole {
    Launcher,
    AntiCheat,
    Voice,
    Other,
}

impl DependencyRole {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Launcher => "launcher",
            Self::AntiCheat => "anti-cheat",
            Self::Voice => "voice",
            Self::Other => "other",
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum ProfileError {
    Io(String),
    TooLarge(u64),
    Parse(String),
    UnsupportedSchema(u32),
    Invalid {
        profile: Option<String>,
        reason: String,
    },
}

impl fmt::Display for ProfileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "cannot read profiles: {e}"),
            Self::TooLarge(n) => write!(
                f,
                "profiles file is {n} bytes; the limit is {MAX_PROFILE_FILE_BYTES}"
            ),
            Self::Parse(e) => write!(f, "profiles are not valid: {e}"),
            Self::UnsupportedSchema(v) => write!(
                f,
                "profiles schema version {v} is not supported (expected {PROFILE_SCHEMA_VERSION})"
            ),
            Self::Invalid {
                profile: Some(id),
                reason,
            } => write!(f, "profile '{id}': {reason}"),
            Self::Invalid {
                profile: None,
                reason,
            } => write!(f, "profiles: {reason}"),
        }
    }
}

impl std::error::Error for ProfileError {}

impl ProfileError {
    /// The problem alone, without the profile id, for showing to a user.
    pub fn reason(&self) -> String {
        match self {
            Self::Invalid { reason, .. } => reason.clone(),
            other => other.to_string(),
        }
    }
}

/// A profile id from a display name: lowercase letters and digits with
/// single dashes, made unique with a numeric suffix.
fn unique_id(display_name: &str, existing: &[GameProfile]) -> String {
    let mut base = String::new();
    for c in display_name.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() {
            base.push(c);
        } else if !base.is_empty() && !base.ends_with('-') {
            base.push('-');
        }
    }
    base.truncate(48);
    let base = match base.trim_end_matches('-') {
        "" => "game",
        trimmed => trimmed,
    };
    let taken = |id: &str| existing.iter().any(|p| p.id == id);
    if !taken(base) {
        return base.to_owned();
    }
    (2..)
        .map(|n| format!("{base}-{n}"))
        .find(|id| !taken(id))
        .expect("fewer profiles than integers")
}

/// A running game and its running dependencies.
#[derive(Debug, PartialEq, Eq)]
pub struct GameMatch<'a> {
    pub profile: &'a GameProfile,
    /// Running game processes, oldest first.
    pub game: Vec<&'a ProcessInfo>,
    /// Running processes this profile lists as dependencies, by PID.
    pub dependencies: Vec<(&'a ProcessInfo, DependencyRole)>,
}

/// An executable's place in the profiles.
#[derive(Debug, PartialEq, Eq)]
pub enum Listed<'a> {
    /// One of the profile's own game executables.
    Game(&'a GameProfile),
    /// One of the profile's listed dependencies.
    Dependency(&'a GameProfile, DependencyRole),
}

/// Validated profiles, indexed for matching.
#[derive(Clone, Debug, Default)]
pub struct ProfileSet {
    profiles: Vec<GameProfile>,
    /// Lowercase file name -> profile index.
    games: HashMap<String, usize>,
    /// Lowercase file name -> (profile index, role) for every profile listing it.
    dependencies: HashMap<String, Vec<(usize, DependencyRole)>>,
}

impl ProfileSet {
    pub fn from_json(text: &str) -> Result<Self, ProfileError> {
        // Editors such as Notepad and Windows PowerShell add a byte order
        // mark to UTF-8 files; JSON parsers reject it.
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let file: ProfileFile =
            serde_json::from_str(text).map_err(|e| ProfileError::Parse(e.to_string()))?;
        Self::from_file(file)
    }

    /// Reads a profiles file. A missing file is an empty set.
    pub fn load(path: &Path) -> Result<Self, ProfileError> {
        let len = match std::fs::metadata(path) {
            Ok(meta) => meta.len(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(ProfileError::Io(e.to_string())),
        };
        if len > MAX_PROFILE_FILE_BYTES {
            return Err(ProfileError::TooLarge(len));
        }
        let text = std::fs::read_to_string(path).map_err(|e| ProfileError::Io(e.to_string()))?;
        Self::from_json(&text)
    }

    pub fn from_file(file: ProfileFile) -> Result<Self, ProfileError> {
        validate(&file)?;
        let mut set = Self::default();
        for (index, profile) in file.profiles.iter().enumerate() {
            for exe in &profile.executables {
                set.games.insert(exe.to_lowercase(), index);
            }
            for dep in &profile.dependencies {
                set.dependencies
                    .entry(dep.executable.to_lowercase())
                    .or_default()
                    .push((index, dep.role));
            }
        }
        set.profiles = file.profiles;
        Ok(set)
    }

    pub fn profiles(&self) -> &[GameProfile] {
        &self.profiles
    }

    pub fn is_empty(&self) -> bool {
        self.profiles.is_empty()
    }

    /// The on-disk form of this set.
    pub fn to_file(&self) -> ProfileFile {
        ProfileFile {
            schema_version: PROFILE_SCHEMA_VERSION,
            profiles: self.profiles.clone(),
        }
    }

    /// A copy with one more game, validated as a whole. Returns the new set
    /// and the id given to the game (derived from its display name).
    pub fn with_game(
        &self,
        display_name: &str,
        executable: &str,
    ) -> Result<(Self, String), ProfileError> {
        let (display_name, executable) = (display_name.trim(), executable.trim());
        if let Some(&index) = self.games.get(&executable.to_lowercase()) {
            return Err(ProfileError::Invalid {
                profile: None,
                reason: format!(
                    "'{executable}' is already in the game list as '{}'",
                    self.profiles[index].display_name
                ),
            });
        }
        let id = unique_id(display_name, &self.profiles);
        let mut file = self.to_file();
        file.profiles.push(GameProfile {
            id: id.clone(),
            display_name: display_name.to_owned(),
            executables: vec![executable.to_owned()],
            dependencies: Vec::new(),
        });
        Ok((Self::from_file(file)?, id))
    }

    /// A copy without the game `id`, or `None` if there is no such game.
    pub fn without(&self, id: &str) -> Option<Self> {
        let mut file = self.to_file();
        let before = file.profiles.len();
        file.profiles.retain(|p| p.id != id);
        if file.profiles.len() == before {
            return None;
        }
        // Removing a profile cannot make a valid set invalid.
        Self::from_file(file).ok()
    }

    /// Every way the profiles list an executable, by file name and without
    /// regard to whether it is running. A name can be one profile's game and
    /// another's dependency.
    pub fn listed_as(&self, file_name: &str) -> Vec<Listed<'_>> {
        let name = file_name.to_lowercase();
        let game = self
            .games
            .get(&name)
            .map(|&index| Listed::Game(&self.profiles[index]));
        let dependencies = self
            .dependencies
            .get(&name)
            .into_iter()
            .flatten()
            .map(|&(index, role)| Listed::Dependency(&self.profiles[index], role));
        game.into_iter().chain(dependencies).collect()
    }

    /// Games with at least one running process, in profile order.
    pub fn running<'a>(&'a self, tracker: &'a ProcessTracker) -> Vec<GameMatch<'a>> {
        let n = self.profiles.len();
        let mut games: Vec<Vec<&ProcessInfo>> = vec![Vec::new(); n];
        let mut deps: Vec<Vec<(&ProcessInfo, DependencyRole)>> = vec![Vec::new(); n];
        for process in tracker.iter() {
            let name = process.file_name().to_lowercase();
            if let Some(&index) = self.games.get(&name) {
                games[index].push(process);
            }
            for &(index, role) in self.dependencies.get(&name).into_iter().flatten() {
                deps[index].push((process, role));
            }
        }
        games
            .into_iter()
            .zip(deps)
            .enumerate()
            .filter(|(_, (game, _))| !game.is_empty())
            .map(|(index, (mut game, mut dependencies))| {
                game.sort_by_key(|p| (p.key.create_time, p.key.pid));
                dependencies.sort_by_key(|(p, _)| p.key.pid);
                GameMatch {
                    profile: &self.profiles[index],
                    game,
                    dependencies,
                }
            })
            .collect()
    }
}

fn validate(file: &ProfileFile) -> Result<(), ProfileError> {
    if file.schema_version != PROFILE_SCHEMA_VERSION {
        return Err(ProfileError::UnsupportedSchema(file.schema_version));
    }
    if file.profiles.len() > MAX_PROFILES {
        return Err(ProfileError::Invalid {
            profile: None,
            reason: format!(
                "{} profiles; the limit is {MAX_PROFILES}",
                file.profiles.len()
            ),
        });
    }
    let mut ids = HashSet::new();
    let mut game_owner: HashMap<String, &str> = HashMap::new();
    for p in &file.profiles {
        let invalid = |reason: String| ProfileError::Invalid {
            profile: Some(p.id.clone()),
            reason,
        };
        check_id(&p.id).map_err(invalid)?;
        if !ids.insert(p.id.as_str()) {
            return Err(invalid("the id is used by another profile".into()));
        }
        check_display_name(&p.display_name).map_err(invalid)?;
        if p.executables.is_empty() || p.executables.len() > MAX_EXECUTABLES {
            return Err(invalid(format!(
                "needs 1 to {MAX_EXECUTABLES} executables, has {}",
                p.executables.len()
            )));
        }
        if p.dependencies.len() > MAX_DEPENDENCIES {
            return Err(invalid(format!(
                "has {} dependencies; the limit is {MAX_DEPENDENCIES}",
                p.dependencies.len()
            )));
        }
        let mut seen = HashSet::new();
        let listed = p
            .executables
            .iter()
            .chain(p.dependencies.iter().map(|d| &d.executable));
        for exe in listed {
            check_executable(exe).map_err(invalid)?;
            if !seen.insert(exe.to_lowercase()) {
                return Err(invalid(format!("'{exe}' is listed more than once")));
            }
        }
        for exe in &p.executables {
            if let Some(other) = game_owner.insert(exe.to_lowercase(), &p.id) {
                return Err(invalid(format!(
                    "'{exe}' is already the game executable of profile '{other}'"
                )));
            }
        }
    }
    Ok(())
}

fn check_id(id: &str) -> Result<(), String> {
    let ok = !id.is_empty()
        && id.len() <= MAX_ID_LEN
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if ok {
        Ok(())
    } else {
        Err(format!(
            "the id must be 1 to {MAX_ID_LEN} characters of a-z, 0-9 and '-'"
        ))
    }
}

fn check_display_name(name: &str) -> Result<(), String> {
    let trimmed = name.trim();
    if trimmed.is_empty()
        || name.chars().count() > MAX_DISPLAY_NAME_LEN
        || name.chars().any(char::is_control)
    {
        return Err(format!(
            "the display name must be 1 to {MAX_DISPLAY_NAME_LEN} characters without control characters"
        ));
    }
    Ok(())
}

fn check_executable(name: &str) -> Result<(), String> {
    let lower = name.to_lowercase();
    if name.is_empty()
        || name.len() > MAX_FILE_NAME_LEN
        || name.trim() != name
        || name
            .chars()
            .any(|c| c.is_control() || "\\/:*?\"<>|".contains(c))
    {
        return Err(format!(
            "'{name}' must be a bare file name such as game.exe, not a path"
        ));
    }
    if lower.len() <= 4 || !lower.ends_with(".exe") {
        return Err(format!("'{name}' must be an .exe file name"));
    }
    if SHARED_HOSTS.contains(&lower.as_str()) {
        return Err(format!(
            "'{name}' is a shared Windows host or part of this product and cannot be matched by name"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identity::info;

    const SAMPLE: &str = r#"{
        "schema_version": 1,
        "profiles": [
            {
                "id": "space-shooter",
                "display_name": "Space Shooter",
                "executables": ["SpaceShooter.exe", "SpaceShooter-Win64.exe"],
                "dependencies": [
                    { "executable": "Launcher.exe", "role": "launcher" },
                    { "executable": "EasyAntiCheat.exe", "role": "anti_cheat" }
                ]
            },
            {
                "id": "racer",
                "display_name": "Racer",
                "executables": ["racer.exe"],
                "dependencies": [{ "executable": "launcher.exe", "role": "launcher" }]
            }
        ]
    }"#;

    fn invalid(json: &str) -> String {
        ProfileSet::from_json(json).unwrap_err().to_string()
    }

    fn one(profile: &str) -> String {
        format!(r#"{{"schema_version":1,"profiles":[{profile}]}}"#)
    }

    #[test]
    fn sample_parses() {
        let set = ProfileSet::from_json(SAMPLE).unwrap();
        assert_eq!(set.profiles().len(), 2);
        assert_eq!(
            set.profiles()[0].dependencies[1].role,
            DependencyRole::AntiCheat
        );
    }

    #[test]
    fn schema_and_unknown_fields_are_checked() {
        assert!(invalid(r#"{"schema_version":2,"profiles":[]}"#).contains("version 2"));
        assert!(
            invalid(r#"{"schema_version":1,"profiles":[],"extra":1}"#).contains("unknown field")
        );
        let unknown_role = one(
            r#"{"id":"a","display_name":"A","executables":["a.exe"],"dependencies":[{"executable":"b.exe","role":"trusted"}]}"#,
        );
        assert!(invalid(&unknown_role).contains("unknown variant"));
    }

    #[test]
    fn bad_profiles_are_rejected() {
        let cases = [
            (
                r#"{"id":"Bad Id","display_name":"A","executables":["a.exe"]}"#,
                "the id",
            ),
            (
                r#"{"id":"a","display_name":" ","executables":["a.exe"]}"#,
                "display name",
            ),
            (
                r#"{"id":"a","display_name":"A","executables":[]}"#,
                "1 to 16",
            ),
            (
                r#"{"id":"a","display_name":"A","executables":["C:\\Games\\a.exe"]}"#,
                "not a path",
            ),
            (
                r#"{"id":"a","display_name":"A","executables":["a.bat"]}"#,
                ".exe file",
            ),
            (
                r#"{"id":"a","display_name":"A","executables":["svchost.exe"]}"#,
                "shared Windows host",
            ),
            (
                r#"{"id":"a","display_name":"A","executables":["a.exe","A.EXE"]}"#,
                "more than once",
            ),
            (
                r#"{"id":"a","display_name":"A","executables":["a.exe"],"dependencies":[{"executable":"a.exe","role":"other"}]}"#,
                "more than once",
            ),
        ];
        for (profile, expected) in cases {
            let err = invalid(&one(profile));
            assert!(err.contains(expected), "{profile}: {err}");
        }
    }

    #[test]
    fn ids_and_game_executables_are_unique_across_profiles() {
        let dup_id = r#"{"schema_version":1,"profiles":[
            {"id":"a","display_name":"A","executables":["a.exe"]},
            {"id":"a","display_name":"B","executables":["b.exe"]}]}"#;
        assert!(invalid(dup_id).contains("used by another profile"));
        let dup_exe = r#"{"schema_version":1,"profiles":[
            {"id":"a","display_name":"A","executables":["game.exe"]},
            {"id":"b","display_name":"B","executables":["GAME.exe"]}]}"#;
        assert!(invalid(dup_exe).contains("already the game executable"));
    }

    #[test]
    fn matching_is_case_insensitive_and_trusts_only_listed_dependencies() {
        let set = ProfileSet::from_json(SAMPLE).unwrap();
        let mut t = ProcessTracker::new();
        t.apply_start(info(10, 100, 1, r"\Device\HarddiskVolume3\L\launcher.exe"));
        t.apply_start(info(
            20,
            200,
            10,
            r"\Device\HarddiskVolume3\G\spaceshooter.EXE",
        ));
        t.apply_start(info(
            30,
            300,
            20,
            r"\Device\HarddiskVolume3\G\crashreporter.exe",
        ));
        t.apply_start(info(40, 400, 1, "EasyAntiCheat.exe"));

        let running = set.running(&t);
        assert_eq!(
            running.len(),
            1,
            "racer is not running; its launcher alone is not a game"
        );
        let m = &running[0];
        assert_eq!(m.profile.id, "space-shooter");
        assert_eq!(
            m.game.iter().map(|p| p.key.pid).collect::<Vec<_>>(),
            vec![20]
        );
        let deps: Vec<(u32, DependencyRole)> = m
            .dependencies
            .iter()
            .map(|(p, r)| (p.key.pid, *r))
            .collect();
        // crashreporter.exe is the game's child but not listed: not a dependency.
        assert_eq!(
            deps,
            vec![
                (10, DependencyRole::Launcher),
                (40, DependencyRole::AntiCheat)
            ]
        );
    }

    #[test]
    fn listed_as_finds_games_and_dependencies_by_name_alone() {
        let set = ProfileSet::from_json(SAMPLE).unwrap();
        // Case does not matter and nothing needs to be running.
        let game = set.listed_as("SPACESHOOTER.exe");
        assert!(matches!(game.as_slice(), [Listed::Game(p)] if p.id == "space-shooter"));
        let launcher = set.listed_as("launcher.exe");
        assert!(
            launcher
                .iter()
                .all(|l| matches!(l, Listed::Dependency(_, DependencyRole::Launcher)))
                && !launcher.is_empty()
        );
        assert!(
            set.listed_as("EasyAntiCheat.exe")
                .iter()
                .any(|l| matches!(l, Listed::Dependency(_, DependencyRole::AntiCheat)))
        );
        // Unlisted names, including a game's unlisted child, are not listed.
        assert!(set.listed_as("crashreporter.exe").is_empty());
        assert!(set.listed_as("").is_empty());
        assert!(ProfileSet::default().listed_as("anything.exe").is_empty());
    }

    #[test]
    fn adding_games_validates_and_makes_unique_ids() {
        let set = ProfileSet::default();
        let (set, id) = set
            .with_game("  Space Shooter: Remastered! ", "Shooter.exe")
            .unwrap();
        assert_eq!(id, "space-shooter-remastered");
        let (set, id2) = set
            .with_game("Space Shooter: Remastered", "Shooter2.exe")
            .unwrap();
        assert_eq!(id2, "space-shooter-remastered-2");
        let (set, id3) = set.with_game("日本語", "jp.exe").unwrap();
        assert_eq!(id3, "game");
        assert_eq!(set.profiles().len(), 3);

        let dup = set.with_game("Again", "SHOOTER.EXE").unwrap_err();
        assert!(
            dup.reason().contains("already in the game list as"),
            "{dup}"
        );
        let host = set.with_game("Bad", "svchost.exe").unwrap_err();
        assert!(
            host.reason().starts_with("'svchost.exe' is a shared"),
            "{host}"
        );
        assert!(set.with_game("Path", r"C:\x\y.exe").is_err());
        assert!(set.with_game(" ", "ok.exe").is_err());

        let file = set.to_file();
        let reloaded = ProfileSet::from_json(&serde_json::to_string(&file).unwrap()).unwrap();
        assert_eq!(reloaded.profiles(), set.profiles());
    }

    #[test]
    fn a_byte_order_mark_from_an_editor_is_accepted() {
        let with_mark = format!("\u{feff}{}", r#"{"schema_version":1,"profiles":[]}"#);
        assert!(ProfileSet::from_json(&with_mark).unwrap().is_empty());
    }

    #[test]
    fn removing_games() {
        let set = ProfileSet::from_json(SAMPLE).unwrap();
        assert!(set.without("nope").is_none());
        let smaller = set.without("racer").unwrap();
        assert_eq!(smaller.profiles().len(), 1);
        // The removed game's executable can be added again.
        assert!(smaller.with_game("Racer", "racer.exe").is_ok());
    }

    #[test]
    fn missing_file_is_an_empty_set() {
        let path = std::env::temp_dir().join("game-detection-test-no-such-profiles.json");
        assert!(ProfileSet::load(&path).unwrap().is_empty());
    }
}
