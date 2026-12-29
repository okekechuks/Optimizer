//! UI <-> service IPC protocol, version 11 (docs/ARCHITECTURE.md §4).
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
//! sessions (ADR-021). Version 9 added the network block (ADR-031, GO-044 to
//! GO-046, ADR-041): `block_network`, `keep_online` and `hold_updates` on
//! `StartSession`, the `windows_update` module,
//! `PreviewNetwork` and its answer, `KeepOnline`, `ReleaseNetwork`, the
//! `network` part of the status and the `NetworkRulesLeft` issue. The
//! keep-online list holds program *file names*, validated like a game's.
//! Version 10 added `restore` to the status: what the last Stop put back
//! (GO-065). Version 11 added the `NetworkRulesLost` issue: the session's
//! network block ended without being asked to. An older UI cannot read an
//! issue it does not know, so it must be told the versions differ instead.
//! Version 12 added the session options `disable_nagle`, `wifi_max_performance`,
//! `gpu_high_performance` and `keep_disks_spinning`, and their modules
//! (ADR-026, ADR-040, ADR-042; re-enabled by the owner on 27 December 2026).
//! Version 13 added the `NetworkRulesOverridden` issue: another program's
//! WFP rule can let through connections the block refuses (GO-047).
//! Version 14 added the session option `trim_background_memory` and its
//! module, `memory_trim` (ADR-049).

use serde::{Deserialize, Serialize};

use crate::session::SessionState;

pub const PROTOCOL_VERSION: u32 = 14;

/// The most program names a preview or the status lists as blocked. Far
/// above a real desktop; the rest are counted in `more`. With names of at
/// most 255 characters, the list stays well inside one frame.
pub const MAX_NETWORK_NAMES: usize = 128;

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
        /// Cut the internet of every program the classifier does not
        /// protect and the keep-online list does not name (ADR-031). Off
        /// unless the user turns it on (ADR-011).
        block_network: bool,
        /// Program file names, such as `app.exe`, that keep network access
        /// (D6, GO-045). At most `MAX_KEEP_ONLINE` of them.
        keep_online: Vec<String>,
        /// Hold updates the user did not start: pause Windows Update and
        /// cut the network of known app updaters for the session (ADR-041).
        hold_updates: bool,
        /// Turn delayed ACK and Nagle off on the interfaces with a default
        /// gateway (ADR-042).
        disable_nagle: bool,
        /// Wi-Fi power saving at maximum performance while plugged in
        /// (ADR-042).
        wifi_max_performance: bool,
        /// Windows' high-performance graphics preference for the followed
        /// game (ADR-040).
        gpu_high_performance: bool,
        /// Hard disks do not turn off while plugged in (ADR-026).
        keep_disks_spinning: bool,
        /// Take the memory of each program the background policy may change
        /// out of its working set, once ("Improve input delay", ADR-049).
        trim_background_memory: bool,
    },
    StopSession,
    /// Which programs a network block started now would cut, with this
    /// keep-online list (D3). Answered with `Outcome::NetworkPreview`.
    /// Changes nothing.
    PreviewNetwork {
        keep_online: Vec<String>,
    },
    /// During a session that blocks the network, give this program file
    /// name its network access back for the rest of the session (D3: one
    /// click from the list). The UI adds it to its own list too.
    KeepOnline {
        executable: String,
    },
    /// Remove every network rule of the session now and block nothing more
    /// in it (GO-046). The rest of the session goes on.
    ReleaseNetwork,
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
    /// The answer to `PreviewNetwork`.
    NetworkPreview(NetworkPreview),
}

/// What a network block started now would do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NetworkPreview {
    /// File names of the programs that would lose network access, in
    /// alphabetical order, at most `MAX_NETWORK_NAMES`.
    pub blocked: Vec<String>,
    /// Blocked programs past the list.
    pub more: u32,
    /// Program files that would keep it. The reasons are in the service
    /// log.
    pub kept: u32,
}

/// The network block of the current session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NetworkStatus {
    /// File names of the programs blocked now, in alphabetical order, at
    /// most `MAX_NETWORK_NAMES`.
    pub blocked: Vec<String>,
    /// Blocked programs past the list.
    pub more: u32,
    /// The user released the network (GO-046): nothing is blocked for the
    /// rest of the session.
    pub released: bool,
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
    /// The session's network block, if it blocks the network.
    #[serde(default)]
    pub network: Option<NetworkStatus>,
    /// What the last Stop, or the recovery at service start, did with the
    /// recorded changes. Kept until the next session starts, so the UI can
    /// say what was put back even when the status is Idle again.
    #[serde(default)]
    pub restore: Option<RestoreReport>,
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
            network: None,
            restore: None,
        }
    }
}

/// What one restore did with the journal's recorded changes (GO-065).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RestoreReport {
    /// Changes put back as they were.
    pub restored: u32,
    /// Changes left as they are because putting them back would have been a
    /// guess: the setting had changed since, or no longer exists (§6.4).
    pub not_restorable: u32,
    /// Changes still not put back. Restore tries them again.
    pub remaining: u32,
}

impl RestoreReport {
    /// Whether the restore had anything to report.
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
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
    /// After a network block ended, Windows still listed a rule of this
    /// product, or could not be asked. Restarting the service or the PC
    /// removes them: every rule ends with the service's WFP session.
    NetworkRulesLeft,
    /// During a session, Windows no longer listed the rules of its network
    /// block, as after a restart of the Base Filtering Engine: the block has
    /// ended. It is not applied again; Stop and Start block anew.
    NetworkRulesLost,
    /// Another program, such as a firewall or a VPN, has a WFP rule that
    /// Windows weighs before the block's and that permits connections the
    /// block refuses, for every program or for one the block cuts off. Those
    /// connections get through. The other program's rule is left alone.
    NetworkRulesOverridden,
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
    /// Windows Update paused for the session (ADR-041).
    WindowsUpdate,
    /// Delayed ACK and Nagle off (ADR-042).
    Nagle,
    /// Wi-Fi power saving at maximum performance (ADR-042).
    WifiPower,
    /// The followed game's graphics preference (ADR-040).
    GpuPreference,
    /// Hard disks kept spinning (ADR-026).
    DiskSleep,
    /// Background programs' working sets trimmed (ADR-049).
    MemoryTrim,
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
            block_network: true,
            keep_online: vec!["brave.exe".into()],
            hold_updates: true,
            disable_nagle: false,
            wifi_max_performance: true,
            gpu_high_performance: false,
            keep_disks_spinning: true,
            trim_background_memory: true,
        };
        let json = serde_json::to_string(&Request::new(7, start)).unwrap();
        assert_eq!(
            json,
            r#"{"protocol_version":14,"request_id":7,"command":{"start_session":{"throttle_background":true,"high_performance_power":false,"block_network":true,"keep_online":["brave.exe"],"hold_updates":true,"disable_nagle":false,"wifi_max_performance":true,"gpu_high_performance":false,"keep_disks_spinning":true,"trim_background_memory":true}}}"#
        );
        // A version 13 Start, without the memory trim, does not parse.
        let v13 = r#"{"protocol_version":14,"request_id":7,"command":{"start_session":{"throttle_background":true,"high_performance_power":false,"block_network":true,"keep_online":["brave.exe"],"hold_updates":true,"disable_nagle":false,"wifi_max_performance":true,"gpu_high_performance":false,"keep_disks_spinning":true}}}"#;
        assert!(serde_json::from_str::<Request>(v13).is_err());
        // A version 11 Start, without the four hardware options, does not parse.
        let v11 = r#"{"protocol_version":14,"request_id":7,"command":{"start_session":{"throttle_background":true,"high_performance_power":false,"block_network":true,"keep_online":[],"hold_updates":true}}}"#;
        assert!(serde_json::from_str::<Request>(v11).is_err());
        // The option must be stated: an older UI's bare Start does not parse.
        let bare = r#"{"protocol_version":14,"request_id":7,"command":"start_session"}"#;
        assert!(serde_json::from_str::<Request>(bare).is_err());
        let empty = r#"{"protocol_version":14,"request_id":7,"command":{"start_session":{}}}"#;
        assert!(serde_json::from_str::<Request>(empty).is_err());
        // Nor does a version 8 Start, which says nothing about the network.
        let v8 = r#"{"protocol_version":14,"request_id":7,"command":{"start_session":{"throttle_background":true,"high_performance_power":false}}}"#;
        assert!(serde_json::from_str::<Request>(v8).is_err());
        let preview = Command::PreviewNetwork {
            keep_online: Vec::new(),
        };
        assert_eq!(
            serde_json::to_string(&Request::new(11, preview)).unwrap(),
            r#"{"protocol_version":14,"request_id":11,"command":{"preview_network":{"keep_online":[]}}}"#
        );
        let keep = Command::KeepOnline {
            executable: "code.exe".into(),
        };
        assert_eq!(
            serde_json::to_string(&Request::new(12, keep)).unwrap(),
            r#"{"protocol_version":14,"request_id":12,"command":{"keep_online":{"executable":"code.exe"}}}"#
        );
        assert_eq!(
            serde_json::to_string(&Request::new(13, Command::ReleaseNetwork)).unwrap(),
            r#"{"protocol_version":14,"request_id":13,"command":"release_network"}"#
        );
        let add = Command::AddGame {
            display_name: "Racer".into(),
            executable: "racer.exe".into(),
        };
        assert_eq!(
            serde_json::to_string(&Request::new(8, add)).unwrap(),
            r#"{"protocol_version":14,"request_id":8,"command":{"add_game":{"display_name":"Racer","executable":"racer.exe"}}}"#
        );
        let fg = Command::ReportForeground {
            pid: 42,
            create_time: 7,
        };
        assert_eq!(
            serde_json::to_string(&Request::new(9, fg)).unwrap(),
            r#"{"protocol_version":14,"request_id":9,"command":{"report_foreground":{"pid":42,"create_time":7}}}"#
        );
        let audio = Command::ReportAudio {
            sessions: vec![AudioUse {
                pid: 42,
                playing: true,
            }],
        };
        assert_eq!(
            serde_json::to_string(&Request::new(10, audio)).unwrap(),
            r#"{"protocol_version":14,"request_id":10,"command":{"report_audio":{"sessions":[{"pid":42,"playing":true}]}}}"#
        );
    }

    #[test]
    fn unknown_command_is_rejected() {
        let json = r#"{"protocol_version":14,"request_id":1,"command":"run_script"}"#;
        assert!(serde_json::from_str::<Request>(json).is_err());
    }

    #[test]
    fn extra_fields_are_rejected() {
        let json =
            r#"{"protocol_version":14,"request_id":1,"command":"get_status","path":"C:\\x.exe"}"#;
        assert!(serde_json::from_str::<Request>(json).is_err());
        let json = r#"{"protocol_version":14,"request_id":1,"command":{"remove_game":{"id":"a","path":"x"}}}"#;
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
    fn a_status_without_a_restore_report_has_none() {
        // The field defaults, so an older status still parses and the
        // version mismatch can be shown.
        let json = r#"{"kind":"status","protocol_version":9,"status":{"state":"idle","session_id":null,"os_supported":true,"modules":[]}}"#;
        let ServerMessage::Status { status, .. } = serde_json::from_str(json).unwrap() else {
            panic!("expected a status");
        };
        assert_eq!(status.restore, None);
        assert!(RestoreReport::default().is_empty());
        assert!(
            !RestoreReport {
                restored: 1,
                ..RestoreReport::default()
            }
            .is_empty()
        );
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
                    ServiceIssue::NetworkRulesLeft,
                    ServiceIssue::NetworkRulesLost,
                    ServiceIssue::NetworkRulesOverridden,
                ],
                choosing_game: true,
                network: Some(NetworkStatus {
                    blocked: vec!["code.exe".into(), "widgets.exe".into()],
                    more: 0,
                    released: false,
                }),
                restore: Some(RestoreReport {
                    restored: 12,
                    not_restorable: 1,
                    remaining: 2,
                }),
            }),
            ServerMessage::response(
                5,
                Outcome::NetworkPreview(NetworkPreview {
                    blocked: vec!["code.exe".into()],
                    more: 2,
                    kept: 140,
                }),
            ),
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
