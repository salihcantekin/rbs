//! Built-in GPU video filters (spec `docs/specs/video-filters.md`, ADR-0062).
//!
//! A filter type ([`FilterType`]) is a schema, one or two WGSL passes and a pure
//! function from values to uniforms. [`FilterNode`] runs any filter type as a
//! `VideoFilter` node on the render executor: textures of its input's size from the
//! pool, settings through its parameter channel (ADR-0023), no readback (P4).
//! [`FilterRegistry`] holds every type by id ([`registry()`] is the session's, ADR-0162
//! step 1); [`conformance`] is the suite every type passes.

pub mod catalogue;
pub mod conformance;
pub mod node;
pub mod normalise;
pub mod pointer;
pub mod pointer_types;
pub mod registry;
pub mod types;

pub use node::{FilterNode, FilterStats, PRELUDE, descriptor};
pub use normalise::{NORMALISE, Normalise};
pub use pointer::{
    Click, Effect, EffectState, Effects, MAX_CLICKS, MAX_EFFECTS, Needs, PointerFeed, PointerView,
};
pub use pointer_types::{
    CLICK_RINGS, ClickRings, POINTER_HALO, POINTER_ZOOM, PointerHalo, PointerZoom, ZoomMotion,
    ZoomSettings,
};
pub use registry::{FilterRegistry, RegisterError, install, label_entries, registry};
pub use types::{
    CustomNode, Field, FieldKind, FilterType, MAX_FIELDS, MAX_PASSES, Options, ParamError, Pass,
    PassSource, Scale, Schema, Text, Uniforms, Value, Values, color_text, parse_color,
};
