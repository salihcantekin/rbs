//! `sync.*` audio sync measurement requests (protocol 1.66, ADR-0126 decision 10).

use serde::{Deserialize, Serialize};

use crate::types::DeviceKey;

/// `sync.measure_start` (protocol 1.66, ADR-0126 decision 10).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SyncMeasureStart {
    /// The audio source to measure.
    pub source: u32,
    /// The picture source to clap in view of; absent: the camera of a camera
    /// microphone, else the only camera in the program scene.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<u32>,
}

/// `sync.measure_start`'s answer (protocol 1.66).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SyncMeasureStarted {
    /// The measurement's id, as `sync.measure.changed` names it.
    pub measurement: String,
    /// The reference picture source used.
    pub reference: u32,
}

/// `sync.measure_cancel` (protocol 1.66).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SyncMeasureCancel {
    /// The id `sync.measure_start` answered.
    pub measurement: String,
}

/// `sync.forget_device` (protocol 1.66).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SyncForgetDevice {
    /// The device, as `sync.devices` lists it.
    pub key: DeviceKey,
}

/// `sync.apply_to_device_sources` (protocol 1.66).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SyncApplyToDeviceSources {
    /// The source whose offset the other sources of its device get.
    pub source: u32,
}

/// `sync.apply_to_device_sources`'s answer (protocol 1.66).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SyncAppliedToDeviceSources {
    /// The sources that changed.
    pub changed: Vec<u32>,
}
