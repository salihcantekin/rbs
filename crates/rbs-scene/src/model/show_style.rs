//! How an item appears and disappears for timed show and the eye (ADR-0252).

use super::{GlideEasing, MAX_GLIDE_MS, SwipeDirection};

/// Built-in show motion type id: no motion (ADR-0252 decision 1).
pub const SHOW_MOTION_CUT: &str = "cut";
/// Built-in show motion type id: opacity from or to 0.
pub const SHOW_MOTION_FADE: &str = "fade";
/// Built-in show motion type id: the box moves in from, or out past, a canvas edge.
pub const SHOW_MOTION_SLIDE: &str = "slide";
/// Built-in show motion type id: the box grows from, or shrinks to,
/// [`SHOW_ZOOM_FROM`] about its centre, with a fade.
pub const SHOW_MOTION_ZOOM: &str = "zoom";
/// Every built-in show motion type id, in menu order.
pub const SHOW_MOTION_KINDS: [&str; 4] = [
    SHOW_MOTION_CUT,
    SHOW_MOTION_FADE,
    SHOW_MOTION_SLIDE,
    SHOW_MOTION_ZOOM,
];
/// Scale a Zoom starts from on enter and ends at on exit (ADR-0252 decision 2).
pub const SHOW_ZOOM_FROM: f32 = 0.6;
/// Duration of the [`ShowStyle::default_fade`] preset. Nothing sets it by itself: a
/// first Show for keeps the cut (ADR-0261, superseding ADR-0252 decision 14).
pub const DEFAULT_SHOW_FADE_MS: u32 = 300;
/// Longest show motion type id stored in a document, in bytes.
pub const MAX_SHOW_MOTION_KIND_LEN: usize = 64;

/// One way an item appears or disappears (ADR-0252 decision 1). `kind` is a type id:
/// the built-in ids are [`SHOW_MOTION_KINDS`]; an unknown id draws as a cut and is
/// kept on save, so a later registry can take it over.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ShowMotion {
    /// The type id.
    pub kind: String,
    /// Milliseconds in `0..=MAX_GLIDE_MS`. `0` is a cut.
    pub duration_ms: u32,
    /// How unit time is mapped.
    pub easing: GlideEasing,
    /// The way the box moves for `"slide"`: an enter moves towards this edge from
    /// beyond the opposite one, an exit leaves past it. Other kinds ignore it.
    pub direction: SwipeDirection,
}

impl ShowMotion {
    /// No motion.
    pub fn cut() -> Self {
        Self::new(SHOW_MOTION_CUT, 0)
    }

    /// A motion of `kind` lasting `duration_ms`, eased in and out, sliding left.
    pub fn new(kind: &str, duration_ms: u32) -> Self {
        Self {
            kind: kind.to_owned(),
            duration_ms,
            easing: GlideEasing::EaseInOut,
            direction: SwipeDirection::Left,
        }
    }

    /// Duration in range and a non-blank id of at most [`MAX_SHOW_MOTION_KIND_LEN`] bytes.
    pub fn is_valid(&self) -> bool {
        self.duration_ms <= MAX_GLIDE_MS
            && !self.kind.trim().is_empty()
            && self.kind.len() <= MAX_SHOW_MOTION_KIND_LEN
    }

    /// True when it draws nothing: a cut, a zero duration or an unknown id.
    pub fn is_cut(&self) -> bool {
        self.duration_ms == 0
            || !matches!(
                self.kind.as_str(),
                SHOW_MOTION_FADE | SHOW_MOTION_SLIDE | SHOW_MOTION_ZOOM
            )
    }

    /// True for a kind that moves the box (`"slide"` or `"zoom"`), which a member of
    /// a group with group Scroll may not use (ADR-0252 decision 2).
    pub fn moves_box(&self) -> bool {
        !self.is_cut() && matches!(self.kind.as_str(), SHOW_MOTION_SLIDE | SHOW_MOTION_ZOOM)
    }
}

/// How an item appears and disappears, for timed show and the eye (ADR-0252).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ShowStyle {
    /// Played when the item starts to be drawn.
    pub enter: ShowMotion,
    /// Played when it stops being drawn.
    pub exit: ShowMotion,
}

impl ShowStyle {
    /// Fade [`DEFAULT_SHOW_FADE_MS`] in and out, a preset. A first Show for no longer
    /// sets it (ADR-0261).
    pub fn default_fade() -> Self {
        Self {
            enter: ShowMotion::new(SHOW_MOTION_FADE, DEFAULT_SHOW_FADE_MS),
            exit: ShowMotion::new(SHOW_MOTION_FADE, DEFAULT_SHOW_FADE_MS),
        }
    }

    /// Both motions are valid.
    pub fn is_valid(&self) -> bool {
        self.enter.is_valid() && self.exit.is_valid()
    }

    /// Either motion moves the box.
    pub fn moves_box(&self) -> bool {
        self.enter.moves_box() || self.exit.moves_box()
    }
}
