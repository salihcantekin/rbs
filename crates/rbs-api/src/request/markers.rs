//! Markers in the running recordings (protocol 1.50, ADR-0089).

use serde::{Deserialize, Serialize};

use crate::types::{OutputCanvas, OutputTarget};

/// A marker colour (protocol 1.50, ADR-0089 decision 2): a fixed, semantic set that
/// mirrors the recording manifest's. The app draws each from a theme token.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum MarkerColor {
    /// The default.
    #[default]
    Blue,
    /// Red.
    Red,
    /// Orange.
    Orange,
    /// Yellow.
    Yellow,
    /// Green.
    Green,
    /// Purple.
    Purple,
}

/// `marker.add` (protocol 1.50, ADR-0089): a manual marker in the running
/// recordings.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct MarkerAdd {
    /// One line of at most 200 characters; absent or blank is "Marker N".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Absent is `blue`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<MarkerColor>,
    /// `main`, `vertical` or `all`; absent is `all` (every running recording).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub canvas: Option<OutputTarget>,
}

/// `marker.remove` (protocol 1.50, ADR-0089): takes one marker back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct MarkerRemove {
    /// The recording's canvas.
    pub canvas: OutputCanvas,
    /// The marker's `index` from `marker.add`.
    pub index: u32,
}

/// One marker `marker.add` placed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct MarkerPlaced {
    /// The recording's canvas.
    pub canvas: OutputCanvas,
    /// 1-based, in the order the recording's markers were added.
    pub index: u32,
    /// Position from the recording's start (`t0`), after the reaction-time offset, in
    /// nanoseconds. File time: the pauses before it are left out (protocol 1.63).
    pub t_ns: u64,
    /// Added while the recording was paused: the marker sits on that pause's join
    /// (protocol 1.63, ADR-0124 decision 10). Absent when false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub while_paused: bool,
}

/// `marker.add`'s answer: one entry per recording that got the marker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct MarkersAdded {
    /// Main canvas first.
    pub markers: Vec<MarkerPlaced>,
}
