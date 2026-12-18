//! `permissions.status` (protocol 1.158, ADR-0141 decision 13): the operating
//! system's permissions as Settings › Permissions shows them, so a client (an AI agent
//! over MCP) can tell why a camera, microphone or screen source shows nothing.
//! Read-only: asking the OS stays a press in the window.

use serde::{Deserialize, Serialize};

/// The answer of `permissions.status`: one row per permission kind this computer
/// has an adapter for, in the order Settings › Permissions lists them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct PermissionsStatus {
    /// The kinds; a kind no installed adapter serves is left out.
    pub kinds: Vec<OsPermission>,
}

/// One permission kind and its status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct OsPermission {
    /// What the permission is for.
    pub kind: OsPermissionKind,
    /// Its status, folded over every adapter that serves the kind.
    pub status: OsPermissionStatus,
    /// `not_asked` and the window's **Allow** shows the OS prompt now; otherwise the
    /// user changes it in the OS settings.
    pub can_ask: bool,
    /// A grant takes effect only after RBS restarts (macOS screen recording).
    pub restart: bool,
}

/// What a permission is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum OsPermissionKind {
    /// Cameras.
    Camera,
    /// Microphones and other audio inputs.
    Microphone,
    /// Screens, windows and applications.
    Screen,
    /// The sound of the computer or of one application.
    SystemSound,
    /// Mouse input anywhere on the desktop (pointer effects, cursor track).
    InputMonitoring,
    /// Local network discovery and traffic (NDI on macOS).
    LocalNetwork,
    /// A kind this client does not know.
    #[serde(other)]
    Other,
}

/// A permission's status, in the words of Settings › Permissions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum OsPermissionStatus {
    /// "Allowed".
    Allowed,
    /// "Not asked yet": the OS asks when RBS requests it.
    NotAsked,
    /// "Blocked": refused; only the OS settings change it.
    Blocked,
    /// "Managed by your organization": forbidden, and the user cannot change it.
    Managed,
    /// The OS asks the first time the kind is used; it cannot be read before.
    Unknown,
    /// "Asked each time": the OS asks in its own dialog on every pick.
    AskedEachTime,
    /// "No permission needed on this computer".
    NotNeeded,
    /// A status this client does not know.
    #[serde(other)]
    Other,
}
