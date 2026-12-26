//! Game and process detection for the service (ARCHITECTURE §3.3, §5).
//!
//! - [`identity`]: a process is identified by PID *and* creation time, so a
//!   reused PID is never mistaken for the process that used it before.
//! - [`tracker`]: the set of running processes, kept current from ETW events
//!   and rebuilt from a snapshot at startup and after event loss.
//! - [`profile`]: versioned, validated game profiles and matching against
//!   the tracker.
//! - [`follower`]: which game a session follows, and when it has been gone
//!   long enough to restore.
//! - [`foreground`]: checks the UI's foreground report against the tracker;
//!   a supporting signal only (ADR-018).
//! - [`sys`]: the Windows sources: the process snapshot and the
//!   Microsoft-Windows-Kernel-Process ETW consumer.
//!
//! Detection supplies session context only. It never starts an optimisation
//! session by itself (ADR-013).

pub mod follower;
pub mod foreground;
pub mod identity;
pub mod profile;
pub mod sys;
pub mod tracker;

pub use follower::{FollowUpdate, FollowedGame, GameFollower};
pub use foreground::ForegroundReport;
pub use identity::{ProcessInfo, ProcessKey};
pub use profile::{DependencyRole, GameMatch, GameProfile, Listed, ProfileError, ProfileSet};
pub use tracker::{Change, ProcessTracker};
