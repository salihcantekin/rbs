//! A video encoder in `studio.get` (protocol 1.136 adds B-frames per codec, ADR-0219).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// A video encoder the user can pick, with what its quality settings can be. Built
/// with [`EncoderInfo::new`], so later minor versions can add fields.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct EncoderInfo {
    /// Its adapter id.
    pub id: String,
    /// Its name.
    pub name: String,
    /// `cbr`, `cbr_padded`, `vbr`, `constant_quality`.
    pub rate_controls: Vec<String>,
    /// H.264 profile names.
    pub h264_profiles: Vec<String>,
    /// Most B-frames: a bound every codec of the encoder honours.
    pub b_frames_max: u32,
    /// Most B-frames for each codec the encoder lists, by codec name (`h264`, `hevc`,
    /// `av1`); may be above `b_frames_max` (protocol 1.136, ADR-0219). Omitted by older
    /// servers.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub b_frames_max_by_codec: BTreeMap<String, u32>,
}

impl EncoderInfo {
    /// An encoder with no rate controls, profiles or B-frames yet.
    pub fn new(id: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            rate_controls: Vec::new(),
            h264_profiles: Vec::new(),
            b_frames_max: 0,
            b_frames_max_by_codec: BTreeMap::new(),
        }
    }
}
