//! Transition requests: the collection's transition, one-off kinds and a scene's
//! override (protocol 1.81 onwards; type ids since 1.137, ADR-0221).

use serde::{Deserialize, Serialize};

/// `collection.set_transition` (protocol 1.81, ADR-0128): the collection's transition.
/// Only the given parts change; one undo step.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SetCollectionTransition {
    /// The kind a program change uses in studio mode (in every mode before 1.97).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<crate::types::TransitionKind>,
    /// The kind a program change uses outside studio mode (protocol 1.97, ADR-0153).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direct_kind: Option<crate::types::TransitionKind>,
    /// `kind` by type id (protocol 1.137, ADR-0221 decision 11). Naming a kind by id
    /// replaces a missing kind even with `org.rbs.transition.cut`; `kind: "cut"` keeps
    /// it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind_id: Option<String>,
    /// `direct_kind` by type id, as `kind_id` (protocol 1.137).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direct_kind_id: Option<String>,
    /// Fade settings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fade: Option<crate::types::FadeTransition>,
    /// Swipe settings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub swipe: Option<crate::types::SwipeTransition>,
    /// Slide settings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slide: Option<crate::types::SwipeTransition>,
    /// Stinger settings, replaced whole (protocol 1.89, ADR-0140 decision 9).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stinger: Option<crate::types::StingerTransition>,
}

/// The answer to `collection.set_transition` (protocol 1.89): empty, or a warning about
/// the stinger (ADR-0140 decision 9).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TransitionSet {
    /// The stinger's file has transparency no decoder on this computer keeps, so
    /// each Stinger change runs as a Cut; absent when false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub alpha_unsupported: bool,
}

/// A transition for one program change only (protocol 1.81, ADR-0128 decision 13):
/// `kind` and `duration_ms` replace the collection's for this change; absent ones keep
/// it. With kind `move`, `duration_ms` replaces the glide's duration and every
/// per-source override for this change.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct TransitionOnce {
    /// The kind for this change.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<crate::types::TransitionKind>,
    /// `kind` by type id (protocol 1.137, ADR-0221 decision 11).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind_id: Option<String>,
    /// Milliseconds in `0..=5000` for this change.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u32>,
}

/// `scene.switch` (protocol 1.6; `kind` and `duration_ms` since 1.81).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SwitchScene {
    /// The scene's id (`scene.list`).
    pub scene: u32,
    /// The kind for this change only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<crate::types::TransitionKind>,
    /// `kind` by type id (protocol 1.137, ADR-0221 decision 11).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind_id: Option<String>,
    /// Milliseconds for this change only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u32>,
}

impl SwitchScene {
    /// The one-off transition of this switch.
    pub fn once(&self) -> TransitionOnce {
        TransitionOnce {
            kind: self.kind,
            kind_id: self.kind_id.clone(),
            duration_ms: self.duration_ms,
        }
    }
}

/// `scene.set_transition` (protocol 1.86, ADR-0135 decision 10): sets or clears the
/// transition into a scene; one undo step. `null` or `{}` clears it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SetSceneTransition {
    /// The scene's id.
    pub scene: u32,
    /// The override, or `null` to clear it.
    #[serde(default)]
    pub transition: Option<crate::types::SceneTransition>,
    /// The override's kind by type id (protocol 1.137, ADR-0221 decision 11); with
    /// `transition: null` it is `invalid_params`. Naming a kind by id replaces a
    /// missing kind, even with `org.rbs.transition.cut`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind_id: Option<String>,
}
