//! The range of each number a user types in the Properties panel (the fields the style
//! model checks), declared once. The model's `is_valid`, the control API and file load
//! use the constants in [`crate::model`]; the UI reads the same numbers through
//! [`range`], so a typed value and a stored value cannot disagree.

use crate::collection::MAX_CANVAS_SIDE;
use crate::model::{
    MAX_BORDER_WIDTH, MAX_CORNER_RADIUS, MAX_GLIDE_MS, MAX_GRADIENT_ANGLE, MAX_ROTATE_SPEED,
    MAX_SCROLL_FADE, MAX_SCROLL_GAP, MAX_SCROLL_SPEED, MAX_SHOW_FOR_MS, MAX_SLIDE_SPEED,
    MAX_SYNC_OFFSET_MS, MIN_BORDER_WIDTH, MIN_ROTATE_SPEED, MIN_SCROLL_SPEED, MIN_SLIDE_SPEED,
};

/// The inclusive range of one number, in the unit the field shows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NumRange {
    /// Smallest value.
    pub min: f32,
    /// Largest value.
    pub max: f32,
}

impl NumRange {
    /// `v` held inside the range; NaN becomes `min`.
    pub fn clamp(self, v: f32) -> f32 {
        if v.is_nan() {
            self.min
        } else {
            v.clamp(self.min, self.max)
        }
    }
}

/// Seconds in a minute: the slide speed is stored per second and shown per minute.
const SECS_PER_MIN: f32 = 60.0;

/// How far an item's position or size may reach in the fields: four canvases.
const BOX_REACH: f32 = 4.0 * MAX_CANVAS_SIDE as f32;
/// Minutes in a year (the longest countdown a text source takes).
const MAX_COUNTDOWN_MINUTES: f32 = 365.0 * 24.0 * 60.0;

/// Every key the UI may ask [`range`] for.
pub const KEYS: [&str; 16] = [
    "border-width",
    "corner-radius",
    "border-angle",
    "border-slide-speed",
    "border-rotate-speed",
    "scroll-speed",
    "scroll-gap",
    "scroll-edge-fade",
    "duration-ms",
    "show-for-ms",
    "sync-offset-ms",
    "box-position",
    "box-size",
    "crop",
    "chrome-thickness",
    "countdown-minutes",
];

/// The range behind a UI key (see [`KEYS`]), `None` for a key that is not declared.
pub fn range(key: &str) -> Option<NumRange> {
    let (min, max) = match key {
        "border-width" => (MIN_BORDER_WIDTH, MAX_BORDER_WIDTH),
        "corner-radius" => (0.0, MAX_CORNER_RADIUS),
        "border-angle" => (-MAX_GRADIENT_ANGLE, MAX_GRADIENT_ANGLE),
        // Shown as cycles per minute.
        "border-slide-speed" => (
            MIN_SLIDE_SPEED * SECS_PER_MIN,
            MAX_SLIDE_SPEED * SECS_PER_MIN,
        ),
        "border-rotate-speed" => (MIN_ROTATE_SPEED, MAX_ROTATE_SPEED),
        // Scrolling text and pictures, in box units per second and box units.
        "scroll-speed" => (MIN_SCROLL_SPEED, MAX_SCROLL_SPEED),
        "scroll-gap" => (0.0, MAX_SCROLL_GAP),
        "scroll-edge-fade" => (0.0, MAX_SCROLL_FADE),
        // A glide or a transition, in milliseconds (the control API uses the same cap).
        "duration-ms" => (0.0, MAX_GLIDE_MS as f32),
        "show-for-ms" => (0.0, MAX_SHOW_FOR_MS as f32),
        "sync-offset-ms" => (-(MAX_SYNC_OFFSET_MS as f32), MAX_SYNC_OFFSET_MS as f32),
        // Where an item sits and how big it is, in canvas pixels. These are UI limits: the
        // model takes any finite box, and an item may reach past the canvas.
        "box-position" => (-BOX_REACH, BOX_REACH),
        "box-size" => (1.0, BOX_REACH),
        // Pixels cropped from one edge; the picture's size caps it further.
        "crop" => (0.0, MAX_CANVAS_SIDE as f32),
        "chrome-thickness" => (1.0, MAX_CANVAS_SIDE as f32),
        // A countdown "for a length", in minutes: a year, the longest the text source runs.
        "countdown-minutes" => (0.0, MAX_COUNTDOWN_MINUTES),
        _ => return None,
    };
    Some(NumRange { min, max })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_declared_key_has_a_sane_range() {
        for key in KEYS {
            let r = range(key).expect("a declared key has a range");
            assert!(
                r.min.is_finite() && r.max.is_finite() && r.min < r.max,
                "{key}"
            );
        }
        assert_eq!(range("nothing"), None);
    }

    #[test]
    fn the_slide_speed_is_shown_per_minute() {
        let r = range("border-slide-speed").expect("declared");
        assert_eq!((r.min, r.max), (3.0, 240.0));
    }

    #[test]
    fn clamp_holds_a_value_and_replaces_nan() {
        let r = range("border-width").expect("declared");
        assert_eq!(r.clamp(0.0), r.min);
        assert_eq!(r.clamp(1.0e9), r.max);
        assert_eq!(r.clamp(f32::NAN), r.min);
        assert_eq!(r.clamp(5.0), 5.0);
    }

    #[test]
    fn the_model_accepts_the_range_ends_and_refuses_past_them() {
        use crate::model::{Border, ItemStyle, Shape};
        let border = |w| ItemStyle::new(Shape::Circle).with_border(Some(Border::new(w, [0; 4])));
        let radius = |r| ItemStyle::new(Shape::Rectangle { radius: r });
        let w = range("border-width").expect("declared");
        assert!(border(w.min).is_valid() && border(w.max).is_valid());
        assert!(!border(w.min - 0.5).is_valid() && !border(w.max + 1.0).is_valid());
        let r = range("corner-radius").expect("declared");
        assert!(radius(r.min).is_valid() && radius(r.max).is_valid());
        assert!(!radius(r.min - 1.0).is_valid() && !radius(r.max + 1.0).is_valid());
    }
}
