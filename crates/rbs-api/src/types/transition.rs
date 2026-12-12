//! Scene transitions: kinds, their settings, the collection's transition and its
//! state events (protocol 1.81 onwards, ADR-0128; type ids since 1.137, ADR-0221).

use serde::{Deserialize, Serialize};

use super::*;

/// A scene's transition override (protocol 1.86, ADR-0135 decision 8): an absent part
/// is the collection's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SceneTransition {
    /// The kind; absent: the collection's kind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<TransitionKind>,
    /// Milliseconds in `0..=5000`; absent: the kind's duration in the collection.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u32>,
}

/// What a program-scene change looks like (protocol 1.81, ADR-0128).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum TransitionKind {
    /// The new scene at once.
    Cut,
    /// The new scene fades in over the old one.
    Fade,
    /// Shared sources slide to their new boxes, new ones fade in (the collection
    /// glide, ADR-0100), leaving ones fade out.
    #[default]
    Move,
    /// The new scene slides in over the old one from an edge.
    Swipe,
    /// The new scene pushes the old one out.
    Slide,
    /// A media file plays over the change; the scenes switch at its cut point
    /// (protocol 1.89, ADR-0140). Its duration is the file's play range.
    Stinger,
}

impl TransitionKind {
    /// Every kind.
    pub const ALL: [TransitionKind; 6] = [
        Self::Cut,
        Self::Fade,
        Self::Move,
        Self::Swipe,
        Self::Slide,
        Self::Stinger,
    ];

    /// True for Move, the default (a field that holds it is not written).
    pub fn is_move(&self) -> bool {
        *self == Self::Move
    }

    /// The kind's type id (protocol 1.137, ADR-0221 decision 8).
    pub const fn type_id(self) -> &'static str {
        match self {
            Self::Cut => "org.rbs.transition.cut",
            Self::Fade => "org.rbs.transition.fade",
            Self::Move => "org.rbs.transition.move",
            Self::Swipe => "org.rbs.transition.swipe",
            Self::Slide => "org.rbs.transition.slide",
            Self::Stinger => "org.rbs.transition.stinger",
        }
    }

    /// The kind of a type id; `None` for an id no built-in kind has.
    pub fn of_type_id(type_id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.type_id() == type_id)
    }

    /// The kind a request names with `kind`, `kind_id` or both (protocol 1.137,
    /// ADR-0221 decision 11): `None` when neither; both must name the same kind, and
    /// an id must name a kind this protocol has. The error is the English sentence
    /// of the `invalid_params` answer.
    pub fn named(kind: Option<Self>, kind_id: Option<&str>) -> Result<Option<Self>, String> {
        let Some(id) = kind_id else {
            return Ok(kind);
        };
        let Some(of) = Self::of_type_id(id) else {
            return Err(format!("There is no transition type {id}."));
        };
        match kind {
            Some(k) if k != of => Err("`kind` and `kind_id` name different transitions.".into()),
            _ => Ok(Some(of)),
        }
    }
}

/// Which way a Swipe or Slide moves (protocol 1.81, ADR-0128).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum SwipeDirection {
    /// Towards the left edge.
    #[default]
    Left,
    /// Towards the right edge.
    Right,
    /// Towards the top edge.
    Up,
    /// Towards the bottom edge.
    Down,
}

/// Fade settings (protocol 1.81, ADR-0128).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct FadeTransition {
    /// Milliseconds in `0..=5000`; `0` cuts.
    pub duration_ms: u32,
    /// How the blend maps unit time.
    pub easing: GlideEasing,
    /// An opaque colour (`"#rrggbb"`) to fade through; absent for a crossfade.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<String>,
}

impl Default for FadeTransition {
    fn default() -> Self {
        Self {
            duration_ms: 300,
            easing: GlideEasing::Linear,
            via: None,
        }
    }
}

/// Swipe or Slide settings (protocol 1.81, ADR-0128).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SwipeTransition {
    /// Milliseconds in `0..=5000`; `0` cuts.
    pub duration_ms: u32,
    /// How the motion maps unit time.
    pub easing: GlideEasing,
    /// Which way it moves.
    pub direction: SwipeDirection,
}

impl Default for SwipeTransition {
    fn default() -> Self {
        Self {
            duration_ms: 500,
            easing: GlideEasing::EaseInOut,
            direction: SwipeDirection::Left,
        }
    }
}

/// Stinger settings (protocol 1.89, ADR-0140).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct StingerTransition {
    /// The media-file source played over the change; `null` for none (a Stinger change
    /// then cuts). It must be placed in no scene.
    #[serde(default)]
    pub source: Option<u32>,
    /// The cut point in milliseconds from the start of the source's play range;
    /// absent or `null` uses the found point.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cut_ms: Option<u32>,
    /// The cut point found from the file (ADR-0140 decision 3); absent until found.
    /// Read only: `collection.set_transition` ignores it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cut_found_ms: Option<u32>,
}

impl StingerTransition {
    /// True when no source is chosen and nothing is set.
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// The collection's transition (protocol 1.81, ADR-0128): the kind and each kind's
/// settings. Move's settings are the collection `glide`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Transition {
    /// The kind a program change uses in studio mode.
    pub kind: TransitionKind,
    /// The kind a program change uses outside studio mode (protocol 1.97, ADR-0153);
    /// absent while Move.
    #[serde(default, skip_serializing_if = "TransitionKind::is_move")]
    pub direct_kind: TransitionKind,
    /// The type id of `kind` (protocol 1.137, ADR-0221 decision 11): the stored id
    /// when that kind is not installed; `""` from an older server.
    #[serde(default)]
    pub kind_id: String,
    /// `kind` is the `cut` stand-in for a kind that is not installed (protocol 1.137).
    /// Absent when false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub kind_missing: bool,
    /// The type id of `direct_kind`, as `kind_id` (protocol 1.137).
    #[serde(default)]
    pub direct_kind_id: String,
    /// `direct_kind` is the `cut` stand-in for a kind that is not installed (protocol
    /// 1.137). Absent when false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub direct_kind_missing: bool,
    /// Fade settings.
    pub fade: FadeTransition,
    /// Swipe settings.
    pub swipe: SwipeTransition,
    /// Slide settings.
    pub slide: SwipeTransition,
    /// Stinger settings (protocol 1.89, ADR-0140); absent while none is set.
    #[serde(default, skip_serializing_if = "StingerTransition::is_default")]
    pub stinger: StingerTransition,
}

impl Transition {
    /// True for the shipped default (Move with the default settings of every kind);
    /// the type ids, which only name the kinds, are not compared.
    pub fn is_default(&self) -> bool {
        let bare = Self {
            kind_id: String::new(),
            direct_kind_id: String::new(),
            ..self.clone()
        };
        bare == Self::default()
    }
}

/// `transition.state` (protocol 1.81, ADR-0128 decision 13): published when a
/// program change's transition starts and when it ends, never per frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TransitionStateChanged {
    /// The canvas.
    pub canvas: OutputCanvas,
    /// `started` or `ended`.
    pub state: TransitionPhase,
    /// The kind that ran.
    pub kind: TransitionKind,
    /// The type id of the kind that ran (protocol 1.137, ADR-0221); `""` from an
    /// older server. A missing kind runs as its `cut` stand-in, so this is the Cut's
    /// id; the stored id is on the collection's and the scene's rows.
    #[serde(default)]
    pub kind_id: String,
    /// Its length in milliseconds.
    pub duration_ms: u32,
    /// The scene that was on air.
    pub from: u32,
    /// The scene going on air.
    pub to: u32,
    /// Engine time of this state, in nanoseconds.
    pub at: u64,
    /// Driven by hand, a T-bar (protocol 1.87, ADR-0135); absent when false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub manual: bool,
    /// Where a manual transition holds (`holding`, protocol 1.87).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub t: Option<f32>,
}

/// Where a transition is (protocol 1.81).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TransitionPhase {
    /// The picture began to change.
    Started,
    /// The new scene is fully on air.
    Ended,
    /// A manual transition holds at `t` (protocol 1.87, ADR-0135 decision 6).
    Holding,
}
