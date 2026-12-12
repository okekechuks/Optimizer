//! Process classification for optimisation (ARCHITECTURE §3.5, GO-032).
//!
//! Before any module restricts a process as background work, it asks
//! [`classify`] whether the process is protected. Protected processes are
//! skipped and the reason is recorded (OPTIMIZATION_SAFETY §3.3):
//!
//! - [`rules`]: the protected lists, by file name and by folder.
//! - [`path`]: reads NT and Win32 image paths into folders and a file name.
//! - [`facts`]: what Windows says about a process: critical, protected
//!   process, and which account it runs as.
//! - [`audio`]: which programs have an audio session.
//! - [`classify`]: combines the above with the user's game list, the
//!   foreground program and the process tree.
//! - [`network`]: which program files keep network access during a session
//!   (ADR-031, ADR-038). It works out the plan and blocks nothing.
//!
//! The classifier fails closed: anything that could not be read protects
//! the process, as `Unverified`, saying what was missing. An `Unprotected`
//! answer is not permission to change a process. It only means nothing here
//! forbids it; each module acts on targets its own policy names.

pub mod audio;
pub mod category;
pub mod classify;
pub mod facts;
pub mod network;
pub mod path;
pub mod rules;

pub use audio::{AudioSessions, AudioState};
pub use category::{Category, Classification, Protection};
pub use classify::{Context, Foreground, classify};
pub use facts::{Account, Facts, probe};
