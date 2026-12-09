//! UI <-> service IPC protocol, version 8 (docs/ARCHITECTURE.md §4).
//!
//! The UI may only send the fixed commands below. There is no way to pass
//! paths, command lines or other free-form instructions to the service.
//! The only text the UI sends is a game's display name and executable
//! *file name*, both validated by the service before use (ADR-017).
//! Unknown fields, commands and enum values fail to parse.
//!
//! Version 2 added games: `AddGame`/`RemoveGame`, the `Games` message,
//! and `game` and `issues` in the status. Version 3 added foreground
//! reports (`ReportForeground`), `foreground` on the followed game and
//! `choosing_game` in the status (ADR-018). Version 4 added the recovery
//! journal's `JournalUnavailable` issue and rejection (ADR-019). Version 5
//! added the `UnrestorableChanges` issue. Version 6 added the session option
//! `throttle_background` to `StartSession`, the `process_priority` module,
//! and counts in module reports (ADR-024). Version 7 added the session
//! option `high_performance_power` (ADR-025). Version 8 added audio reports
//! (`ReportAudio`): the service in session 0 cannot see the user's audio
//! sessions (ADR-021).

use serde::{Deserialize, Serialize};

use crate::session::SessionState;

pub const PROTOCOL_VERSION: u32 = 8;

/// The most audio sessions one report may list. Far above any real desktop;
/// a longer report is rejected rather than cut, so nothing is silently
/// left unprotected.
pub const MAX_AUDIO_SESSIONS: usize = 1024;

/// Local named pipe. Remote clients are rejected by the server.
/// The `v1` names the pipe, not the protocol: versions are checked per
/// message (`PROTOCOL_VERSION`), so a UI and service of different versions
/// still connect and can tell the user to reinstall.
pub const PIPE_NAME: &str = r"\\.\pipe\GameOptimizer.Service.v1";

/// Windows Service name (SCM key).
pub const SERVICE_NAME: &str = "GameOptimizerSvc";

/// How long a session's game may stay closed before the service restores
/// the session. Shared so the UI can tell the user.
pub const GAME_EXIT_GRACE_SECS: u64 = 30;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub protocol_version: u32,
    pub request_id: u64,
    pub command: Command,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Command {
    GetStatus,
    /// Start a session with the options the user has turned on.
    StartSession {
        /// The background-app policy: EcoQoS and lower priority for every
        /// program the classifier does not protect (ADR-024, ADR-032).
        throttle_background: bool,
        /// Switch to the High performance power plan while plugged in, if
        /// the PC has it (ADR-025).
        high_performance_power: bool,
    },
    StopSession,
    /// Add a game the user picked. `executable` is a file name such as
    /// `game.exe`, never a path.
    AddGame {
        display_name: String,
        executable: String,
    },
    RemoveGame {
        id: String,
    },
    /// The process that owns the foreground window in the sender's desktop
    /// session (ADR-018). Sent by the UI only during a session. `pid` 0
    /// means no foreground window (lock screen, secure desktop).
    /// `create_time` is the process's FILETIME creation time, or 0 if the UI
    /// could not read it. A supporting signal only: the service checks it
    /// against its own process list and never ends a session because of it.
    ReportForeground {
        pid: u32,
        create_time: u64,
    },
    /// Every program with an audio session in the sender's desktop session,
    /// read by the UI because the service cannot see them (ADR-021). Sent
    /// by the UI every few seconds during a session. The service protects
    /// these programs from the background policy, and applies the policy
    /// only while a recent report is at hand.
    ReportAudio {
        sessions: Vec<AudioUse>,
    },
}

/// One program's audio session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AudioUse {
    pub pid: u32,
    /// Playing or recording now, rather than an open idle session.
    pub playing: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ServerMessage {
    /// Answer to one request.
    Response {
        protocol_version: u32,
        request_id: u64,
        outcome: Outcome,
    },
    /// Current status. Sent on connect and after every state change.
    Status {
        protocol_version: u32,
        status: ServiceStatus,
    },
    /// The configured games. Sent on connect and after every change.
    Games {
        protocol_version: u32,
        games: Vec<GameSummary>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Accepted,
    /// Valid, but already in the requested state (e.g. repeated Start).
    NoChange,
    Rejected(RejectReason),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RejectReason {
    UnsupportedProtocolVersion,
    /// A start or restore is in progress, or a failed session must be
    /// restored first.
    Busy,
    /// Windows build below the supported minimum (ADR-012).
    UnsupportedOs,
    /// The game list cannot be changed (its folder or file is not usable).
    GamesUnavailable,
    /// The recovery journal cannot be used, so no session may start.
    JournalUnavailable,
    /// The request was understood but its content is not acceptable; the
    /// text says why and is shown to the user.
    Invalid(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServiceStatus {
    pub state: SessionState,
    pub session_id: Option<u64>,
    /// False when the Windows build is below the supported minimum.
    pub os_supported: bool,
    /// Per-module results for the current session (empty when idle).
    pub modules: Vec<ModuleReport>,
    /// The game this session follows, if one is running or has run.
    /// Defaults (like `issues`) so a version 1 status still parses and the
    /// UI can report the version mismatch instead of a broken connection.
    #[serde(default)]
    pub game: Option<SessionGame>,
    /// Problems the UI should mention.
    #[serde(default)]
    pub issues: Vec<ServiceIssue>,
    /// Several listed games are running and the session waits for one of
    /// them to come to the foreground before following it (ADR-018).
    #[serde(default)]
    pub choosing_game: bool,
}

impl ServiceStatus {
    pub fn idle(os_supported: bool) -> Self {
        Self {
            state: SessionState::Idle,
            session_id: None,
            os_supported,
            modules: Vec::new(),
            game: None,
            issues: Vec::new(),
            choosing_game: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionGame {
    pub id: String,
    pub display_name: String,
    /// False once the game has exited; the session is restored if it does
    /// not come back within the grace period.
    pub running: bool,
    /// A process of the game owns the foreground window, as last reported
    /// by a UI and checked by the service (ADR-018).
    #[serde(default)]
    pub foreground: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServiceIssue {
    /// The data folder could not be secured, so there are no logs and no game list.
    DataFolderUnavailable,
    /// The game list file exists but could not be read; it is left untouched.
    GameListUnreadable,
    /// Process tracing failed, so this session cannot follow its game.
    DetectionUnavailable,
    /// The recovery journal cannot be used, so no session can start: nothing
    /// may be changed without a durable record of the original state.
    JournalUnavailable,
    /// Every change the journal still lists is one this version cannot undo
    /// (made by another version). Restore cannot help; the version that made
    /// them, or an administrator, must deal with them.
    UnrestorableChanges,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GameSummary {
    pub id: String,
    pub display_name: String,
    pub executables: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModuleReport {
    pub module: ModuleId,
    pub outcome: ModuleOutcome,
    /// Processes this module changed in the session.
    pub changed: u32,
    /// Processes it was allowed to consider but left alone, with the reason
    /// in the service log.
    pub skipped: u32,
    /// Processes where the change failed.
    pub failed: u32,
}

impl ModuleReport {
    /// A report from counts: failed if anything failed, applied if anything
    /// changed, otherwise skipped.
    pub fn from_counts(module: ModuleId, changed: u32, skipped: u32, failed: u32) -> Self {
        let outcome = if failed > 0 {
            ModuleOutcome::Failed
        } else if changed > 0 {
            ModuleOutcome::Applied
        } else {
            ModuleOutcome::Skipped
        };
        Self {
            module,
            outcome,
            changed,
            skipped,
            failed,
        }
    }
}

/// Optimisation modules. IDs are added here as each module lands so the UI
/// can only ever show known modules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModuleId {
    NetworkBlocklist,
    ProcessPriority,
    ProcessEcoqos,
    PowerScheme,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModuleOutcome {
    Applied,
    Skipped,
    Failed,
    Restored,
}

impl Request {
    pub fn new(request_id: u64, command: Command) -> Self {
        Self {
            protocol_version: PROTOCOL_VERSION,
            request_id,
            command,
        }
    }
}

impl ServerMessage {
    pub fn response(request_id: u64, outcome: Outcome) -> Self {
        Self::Response {
            protocol_version: PROTOCOL_VERSION,
            request_id,
            outcome,
        }
    }

    pub fn status(status: ServiceStatus) -> Self {
        Self::Status {
            protocol_version: PROTOCOL_VERSION,
            status,
        }
    }

    pub fn games(games: Vec<GameSummary>) -> Self {
        Self::Games {
            protocol_version: PROTOCOL_VERSION,
            games,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_wire_format() {
        let start = Command::StartSession {
            throttle_background: true,
            high_performance_power: false,
        };
        let json = serde_json::to_string(&Request::new(7, start)).unwrap();
        assert_eq!(
            json,
            r#"{"protocol_version":8,"request_id":7,"command":{"start_session":{"throttle_background":true,"high_performance_power":false}}}"#
        );
        // The option must be stated: an older UI's bare Start does not parse.
        let bare = r#"{"protocol_version":8,"request_id":7,"command":"start_session"}"#;
        assert!(serde_json::from_str::<Request>(bare).is_err());
        let empty = r#"{"protocol_version":8,"request_id":7,"command":{"start_session":{}}}"#;
        assert!(serde_json::from_str::<Request>(empty).is_err());
        let add = Command::AddGame {
            display_name: "Racer".into(),
            executable: "racer.exe".into(),
        };
        assert_eq!(
            serde_json::to_string(&Request::new(8, add)).unwrap(),
            r#"{"protocol_version":8,"request_id":8,"command":{"add_game":{"display_name":"Racer","executable":"racer.exe"}}}"#
        );
        let fg = Command::ReportForeground {
            pid: 42,
            create_time: 7,
        };
        assert_eq!(
            serde_json::to_string(&Request::new(9, fg)).unwrap(),
            r#"{"protocol_version":8,"request_id":9,"command":{"report_foreground":{"pid":42,"create_time":7}}}"#
        );
        let audio = Command::ReportAudio {
            sessions: vec![AudioUse {
                pid: 42,
                playing: true,
            }],
        };
        assert_eq!(
            serde_json::to_string(&Request::new(10, audio)).unwrap(),
            r#"{"protocol_version":8,"request_id":10,"command":{"report_audio":{"sessions":[{"pid":42,"playing":true}]}}}"#
        );
    }

    #[test]
    fn unknown_command_is_rejected() {
        let json = r#"{"protocol_version":8,"request_id":1,"command":"run_script"}"#;
        assert!(serde_json::from_str::<Request>(json).is_err());
    }

    #[test]
    fn extra_fields_are_rejected() {
        let json =
            r#"{"protocol_version":8,"request_id":1,"command":"get_status","path":"C:\\x.exe"}"#;
        assert!(serde_json::from_str::<Request>(json).is_err());
        let json = r#"{"protocol_version":8,"request_id":1,"command":{"remove_game":{"id":"a","path":"x"}}}"#;
        assert!(serde_json::from_str::<Request>(json).is_err());
    }

    #[test]
    fn version_1_status_still_parses_so_the_mismatch_can_be_shown() {
        let v1 = r#"{"kind":"status","protocol_version":1,"status":{"state":"idle","session_id":null,"os_supported":true,"modules":[]}}"#;
        let ServerMessage::Status {
            protocol_version,
            status,
        } = serde_json::from_str(v1).unwrap()
        else {
            panic!("expected a status");
        };
        assert_eq!(protocol_version, 1);
        assert_eq!(status, ServiceStatus::idle(true));
    }

    #[test]
    fn module_outcome_follows_the_counts() {
        let outcome = |c, s, f| ModuleReport::from_counts(ModuleId::ProcessEcoqos, c, s, f).outcome;
        assert_eq!(outcome(0, 0, 0), ModuleOutcome::Skipped);
        assert_eq!(outcome(0, 3, 0), ModuleOutcome::Skipped);
        assert_eq!(outcome(1, 3, 0), ModuleOutcome::Applied);
        assert_eq!(outcome(5, 0, 1), ModuleOutcome::Failed);
    }

    #[test]
    fn server_messages_round_trip() {
        let messages = [
            ServerMessage::response(3, Outcome::Rejected(RejectReason::Busy)),
            ServerMessage::response(
                4,
                Outcome::Rejected(RejectReason::Invalid("bad name".into())),
            ),
            ServerMessage::status(ServiceStatus {
                state: SessionState::AttentionRequired,
                session_id: Some(4),
                os_supported: true,
                modules: vec![
                    ModuleReport::from_counts(ModuleId::ProcessEcoqos, 2, 1, 1),
                    ModuleReport::from_counts(ModuleId::ProcessPriority, 2, 0, 0),
                ],
                game: Some(SessionGame {
                    id: "racer".into(),
                    display_name: "Racer".into(),
                    running: false,
                    foreground: false,
                }),
                issues: vec![
                    ServiceIssue::DetectionUnavailable,
                    ServiceIssue::JournalUnavailable,
                    ServiceIssue::UnrestorableChanges,
                ],
                choosing_game: true,
            }),
            ServerMessage::games(vec![GameSummary {
                id: "racer".into(),
                display_name: "Racer".into(),
                executables: vec!["racer.exe".into()],
            }]),
        ];
        for message in messages {
            let json = serde_json::to_string(&message).unwrap();
            assert_eq!(
                serde_json::from_str::<ServerMessage>(&json).unwrap(),
                message
            );
        }
    }
}
