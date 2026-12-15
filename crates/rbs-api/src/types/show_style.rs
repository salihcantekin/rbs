//! How an item appears and disappears for timed show and the eye (protocol 1.151,
//! ADR-0252).

use serde::{Deserialize, Serialize};

use super::{GlideEasing, SwipeDirection};

/// One motion (protocol 1.151, ADR-0252 decision 1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ShowMotion {
    /// The motion's type id: `"cut"`, `"fade"`, `"slide"` or `"zoom"`. Another id is
    /// stored as given and drawn as a cut by a server that does not know it.
    pub kind: String,
    /// Milliseconds in `0..=5000`; `0` cuts.
    pub duration_ms: u32,
    /// How it maps unit time (default `ease-in-out`).
    #[serde(default)]
    pub easing: GlideEasing,
    /// For `"slide"`: an enter moves towards this edge from beyond the opposite one,
    /// an exit leaves past it (default `left`). Other kinds ignore it.
    #[serde(default)]
    pub direction: SwipeDirection,
}

/// An item's Appear and Disappear (protocol 1.151, ADR-0252).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ShowStyle {
    /// Played when the item starts to be drawn: Show, or the eye turned on.
    pub enter: ShowMotion,
    /// Played when it stops: the end of a timed show, a second Show, or the eye
    /// turned off.
    pub exit: ShowMotion,
}
