//! `device_send.*`: play a bus on a second audio device, such as a virtual cable a
//! call app listens to, without chosen sources (protocol 1.149, ADR-0246 decision 10).

use serde::{Deserialize, Serialize};

use super::SettingField;

/// A call of the `device_send` namespace.
#[derive(Debug, Clone, PartialEq)]
pub enum DeviceSendCommand {
    /// `device_send.list`.
    List,
    /// `device_send.set`.
    Set(DeviceSendSet),
    /// `device_send.remove`.
    Remove(DeviceSendRef),
    /// `device_send.set_left_out`.
    SetLeftOut(DeviceSendLeftOut),
}

impl DeviceSendCommand {
    /// The method's wire name.
    pub fn method(&self) -> &'static str {
        match self {
            Self::List => "device_send.list",
            Self::Set(_) => "device_send.set",
            Self::Remove(_) => "device_send.remove",
            Self::SetLeftOut(_) => "device_send.set_left_out",
        }
    }
}

/// `device_send.set` (protocol 1.149): creates send `send` or changes the fields given;
/// an absent field keeps its value (on a new send: its default). A new send needs a
/// `device`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct DeviceSendSet {
    /// The send's number, 1 to `max` of `device_send.list`.
    pub send: u8,
    /// Whether it plays while RBS is open. Default true.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    /// The playback device, a `device` of `monitor.devices`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
    /// The bus it plays: `main` or a bus of the main canvas. Default `main`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bus: Option<String>,
    /// Linear gain, 0 to 1. Default 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume: Option<f32>,
    /// Both channels mixed into one, played on every speaker. Default false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mono: Option<bool>,
}

/// `device_send.remove` (protocol 1.149).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct DeviceSendRef {
    /// The send's number.
    pub send: u8,
}

/// `device_send.set_left_out` (protocol 1.149): the sources of the main canvas that
/// send `send` leaves out (mix-minus), replacing the list. Saved in the scene
/// collection and an undo step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct DeviceSendLeftOut {
    /// The send's number, 1 to `max`; the send itself need not exist.
    pub send: u8,
    /// Source ids; empty leaves nothing out.
    pub sources: Vec<u32>,
}

/// One device send as `device_send.list` and `device_send.changed` show it (protocol
/// 1.149).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct DeviceSendStatus {
    /// The send's number.
    pub send: u8,
    /// Whether it should play.
    pub enabled: bool,
    /// The playback device.
    pub device: String,
    /// The bus it plays.
    pub bus: String,
    /// Linear gain, 0 to 1.
    pub volume: f32,
    /// Mixed to one channel.
    pub mono: bool,
    /// The sources left out of it by the user.
    pub left_out: Vec<u32>,
    /// It plays now.
    pub playing: bool,
    /// The device's delay while it plays, milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latency_ms: Option<u32>,
    /// Why it does not play (the device failed, the bus is gone), until it plays.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Sources left out on their own because they capture this send's device, which
    /// would play the send back into itself.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub feedback: Vec<u32>,
    /// The monitor plays on the same device, so both are heard there.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub same_as_monitor: bool,
}

/// `device_send.list`'s answer (protocol 1.149).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct DeviceSendList {
    /// How many sends there can be.
    pub max: u8,
    /// The sends set, by number.
    pub sends: Vec<DeviceSendStatus>,
    /// A send's settings, in display order (the `org.rbs.output.device-send` schema).
    /// `device` is a host choice of `playback_devices` (`monitor.devices`) and `bus`
    /// of `buses` (`main`, then the main canvas's buses); both carry their options as
    /// they are when listed.
    pub fields: Vec<SettingField>,
}

/// `device_send.changed` (state, protocol 1.149): every send, after any change.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct DeviceSendChanged {
    /// The sends set, by number.
    pub sends: Vec<DeviceSendStatus>,
}
