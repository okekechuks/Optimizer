//! UI <-> service IPC protocol, version 1 (docs/ARCHITECTURE.md §4).
//!
//! The UI may only send the fixed commands below. There is no way to pass
//! paths, command lines or other free-form instructions to the service.
//! Unknown fields, commands and enum values fail to parse.

use serde::{Deserialize, Serialize};

use crate::session::SessionState;

pub const PROTOCOL_VERSION: u32 = 1;

/// Local named pipe. Remote clients are rejected by the server.
pub const PIPE_NAME: &str = r"\\.\pipe\GameOptimizer.Service.v1";

/// Windows Service name (SCM key).
pub const SERVICE_NAME: &str = "GameOptimizerSvc";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub protocol_version: u32,
    pub request_id: u64,
    pub command: Command,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Command {
    GetStatus,
    StartSession,
    StopSession,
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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Accepted,
    /// Valid, but already in the requested state (e.g. repeated Start).
    NoChange,
    Rejected(RejectReason),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RejectReason {
    UnsupportedProtocolVersion,
    /// A start or restore is in progress, or a failed session must be
    /// restored first.
    Busy,
    /// Windows build below the supported minimum (ADR-012).
    UnsupportedOs,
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
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModuleReport {
    pub module: ModuleId,
    pub outcome: ModuleOutcome,
}

/// Optimisation modules. None are implemented yet; IDs are added here as
/// each module lands so the UI can only ever show known modules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModuleId {
    NetworkBlocklist,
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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_wire_format() {
        let json = serde_json::to_string(&Request::new(7, Command::StartSession)).unwrap();
        assert_eq!(
            json,
            r#"{"protocol_version":1,"request_id":7,"command":"start_session"}"#
        );
    }

    #[test]
    fn unknown_command_is_rejected() {
        let json = r#"{"protocol_version":1,"request_id":1,"command":"run_script"}"#;
        assert!(serde_json::from_str::<Request>(json).is_err());
    }

    #[test]
    fn extra_fields_are_rejected() {
        let json =
            r#"{"protocol_version":1,"request_id":1,"command":"get_status","path":"C:\\x.exe"}"#;
        assert!(serde_json::from_str::<Request>(json).is_err());
    }

    #[test]
    fn server_messages_round_trip() {
        let messages = [
            ServerMessage::response(3, Outcome::Rejected(RejectReason::Busy)),
            ServerMessage::status(ServiceStatus {
                state: SessionState::AttentionRequired,
                session_id: Some(4),
                os_supported: true,
                modules: vec![ModuleReport {
                    module: ModuleId::PowerScheme,
                    outcome: ModuleOutcome::Failed,
                }],
            }),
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
