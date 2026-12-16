//! How the layer draws the cursor (ADR-0247 decision 9). The studio host maps its
//! `rbs-params` style schema onto [`Style`].

use std::time::Duration;

/// How long a click ring grows and fades.
pub const RING: Duration = Duration::from_millis(400);

/// Which picture stands for the cursor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ShapeChoice {
    /// The shapes recorded with the take (a standard arrow where one is missing).
    #[default]
    Recorded,
    /// A standard arrow for every shape.
    Arrow,
}

/// The layer's look.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Style {
    /// Cursor size as a factor around the hot spot, 0.25 to 4.
    pub size: f32,
    /// Cursor opacity, 0 (hidden) to 1.
    pub opacity: f32,
    /// A ring grows from each button press. Off by default (owner, 2026-12-16): the
    /// Click rings filter already draws clicks when a user wants them, so the layer
    /// shows only the cursor unless a style asks for rings (ADR-0259 decision 5).
    pub click_rings: bool,
    /// Hide the cursor once it has not moved for this long.
    pub hide_when_still: Option<Duration>,
    /// Which picture stands for the cursor.
    pub shape: ShapeChoice,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            size: 1.0,
            opacity: 1.0,
            click_rings: false,
            hide_when_still: None,
            shape: ShapeChoice::Recorded,
        }
    }
}

impl Style {
    /// The style with its numbers in range (a NaN takes the default).
    pub fn clamped(self) -> Self {
        let size = if self.size.is_nan() { 1.0 } else { self.size };
        let opacity = if self.opacity.is_nan() {
            1.0
        } else {
            self.opacity
        };
        Self {
            size: size.clamp(0.25, 4.0),
            opacity: opacity.clamp(0.0, 1.0),
            ..self
        }
    }
}
