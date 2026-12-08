//! What a protected process is, and why it is protected.

use std::fmt;

/// Why a process is protected from being treated as background work.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Category {
    // Infrastructure. Critical: never offered for override (§3.3).
    /// Part of Windows, or Windows says it cannot be stopped safely.
    WindowsCore,
    /// Windows Defender and other security or endpoint protection.
    Security,
    /// Audio services, drivers and their control panels.
    Audio,
    /// Graphics drivers, display services and their control panels.
    Display,
    /// Keyboard, mouse, controller and accessibility software.
    Input,
    /// Network stack helpers, VPNs and network adapter software.
    Networking,
    /// Storage drivers and essential disk services.
    Storage,
    /// Hardware drivers, vendor utilities and device services.
    Driver,
    /// Anti-cheat components, whether or not a profile lists them.
    AntiCheat,
    /// This product's own programs.
    Product,
    /// Runs under a system or service account, or in the services session.
    ServiceAccount,

    // Game side and context. Not critical: the user can change the game
    // list, or the situation passes.
    /// A game from the user's game list.
    Game,
    /// A dependency listed in a game's profile, or started by a running game.
    GameDependency,
    /// A known game launcher or store client.
    Launcher,
    /// The program the user is working in right now.
    Foreground,
    /// A program with an audio session, playing or recording or just open.
    ActiveAudio,
    /// Belongs to another Windows session than the one being optimised.
    OtherSession,
    /// Something needed to judge it could not be read, so it is left alone.
    Unverified,
}

impl Category {
    /// A critical category is never offered to the user for override.
    pub fn critical(self) -> bool {
        matches!(
            self,
            Self::WindowsCore
                | Self::Security
                | Self::Audio
                | Self::Display
                | Self::Input
                | Self::Networking
                | Self::Storage
                | Self::Driver
                | Self::AntiCheat
                | Self::Product
                | Self::ServiceAccount
        )
    }

    /// Plain-language name, for the UI and for skip notes.
    pub fn label(self) -> &'static str {
        match self {
            Self::WindowsCore => "Windows component",
            Self::Security => "security software",
            Self::Audio => "audio",
            Self::Display => "display and graphics",
            Self::Input => "keyboard, mouse and controllers",
            Self::Networking => "networking",
            Self::Storage => "storage",
            Self::Driver => "hardware driver or device utility",
            Self::AntiCheat => "anti-cheat",
            Self::Product => "Game Optimizer",
            Self::ServiceAccount => "system or service program",
            Self::Game => "game",
            Self::GameDependency => "game dependency",
            Self::Launcher => "game launcher",
            Self::Foreground => "program in use",
            Self::ActiveAudio => "program using audio",
            Self::OtherSession => "another Windows session",
            Self::Unverified => "could not be verified",
        }
    }
}

/// A process that must not be restricted, and the reason.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Protection {
    pub category: Category,
    /// What specifically matched, for the log and for support.
    pub detail: String,
}

impl Protection {
    pub(crate) fn new(category: Category, detail: impl Into<String>) -> Self {
        Self {
            category,
            detail: detail.into(),
        }
    }

    pub fn critical(&self) -> bool {
        self.category.critical()
    }
}

/// For the reason recorded with a skipped process (§3.3: "a protected
/// process should be skipped and the reason recorded").
impl fmt::Display for Protection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "protected ({}): {}", self.category.label(), self.detail)
    }
}

/// The answer for one process.
///
/// `Unprotected` means only that nothing here forbids restricting it. It is
/// not permission: each module still acts only on targets its own narrow
/// policy names (GO-033 to GO-035).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Classification {
    Protected(Protection),
    Unprotected,
}

impl Classification {
    pub fn is_protected(&self) -> bool {
        matches!(self, Self::Protected(_))
    }

    pub fn protection(&self) -> Option<&Protection> {
        match self {
            Self::Protected(p) => Some(p),
            Self::Unprotected => None,
        }
    }
}
