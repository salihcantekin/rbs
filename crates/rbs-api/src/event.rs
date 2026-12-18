//! Events (ADR-0044 decisions 6 and 13). A state event carries the whole current state
//! of its state key, never a delta, so a newer event replaces an older one without
//! loss; every state key has a change counter `seq`.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::types::{
    CalibrationState, Canvas, CanvasRecordState, CanvasStreamState, MonitorStatus,
    ProtectionStatus, RecordState, ReplayStatus, SceneList, Settings, SourceInfo, SourceLevels,
    StreamState, SyncMeasureChanged, VcamStatus,
};

/// An event topic. Subscriptions and the subscriber mask are per topic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum Topic {
    /// The program scene's source list (state).
    #[serde(rename = "source.changed")]
    SourceChanged,
    /// The recording state (state).
    #[serde(rename = "record.state")]
    RecordState,
    /// The canvas (state).
    #[serde(rename = "canvas.changed")]
    CanvasChanged,
    /// The settings (state; `admin` is needed to subscribe).
    #[serde(rename = "settings.changed")]
    SettingsChanged,
    /// Audio levels (latest value, sampled at the client's rate).
    #[serde(rename = "audio.levels")]
    AudioLevels,
    /// The stream state (state): started, connected, reconnecting, ended.
    #[serde(rename = "stream.state")]
    StreamState,
    /// The scenes, the one on air and the collection's sources (state, protocol 1.6).
    #[serde(rename = "scene.changed")]
    SceneChanged,
    /// The virtual camera, without its counters (state, protocol 1.12).
    #[serde(rename = "vcam.changed")]
    VcamChanged,
    /// The replay buffer: armed, what it holds, the last clip (state, protocol 1.27).
    #[serde(rename = "replay.changed")]
    ReplayChanged,
    /// The recording state of a canvas other than the main one, one key per canvas
    /// (state, protocol 1.29).
    #[serde(rename = "record.canvas_state")]
    RecordCanvasState,
    /// The stream state of a canvas other than the main one, one key per canvas
    /// (state, protocol 1.29).
    #[serde(rename = "stream.canvas_state")]
    StreamCanvasState,
    /// The monitor output: device, volume, solo, whether it plays (state, protocol
    /// 1.30).
    #[serde(rename = "monitor.changed")]
    MonitorChanged,
    /// The main canvas's audio buses (state, protocol 1.115).
    #[serde(rename = "bus.changed")]
    BusChanged,
    /// Guest shares (state, protocol 1.116, ADR-0139); never holds a code.
    #[serde(rename = "guest.changed")]
    GuestChanged,
    /// Recording protection: disks, lag, memory and alerts (state, protocol 1.49,
    /// ADR-0090).
    #[serde(rename = "protection.changed")]
    ProtectionChanged,
    /// The calibration run, *Test this computer* (state, protocol 1.55, ADR-0087).
    #[serde(rename = "calibration.state")]
    CalibrationState,
    /// The sync offset measurement (state, protocol 1.66, ADR-0126).
    #[serde(rename = "sync.measure.changed")]
    SyncMeasureChanged,
    /// The attribute clipboard (state, protocol 1.68, ADR-0133).
    #[serde(rename = "source.attributes_clipboard.changed")]
    AttributesClipboardChanged,
    /// A program change's transition started or ended (protocol 1.81, ADR-0128).
    #[serde(rename = "transition.state")]
    TransitionState,
    /// `item.scroll_finished` (protocol 1.94, ADR-0150): a `Once` scroll ended, per
    /// canvas.
    #[serde(rename = "item.scroll_finished")]
    ItemScrollFinished,
    /// One add-on's status, one key per catalog entry (state, protocol 1.90,
    /// ADR-0145).
    #[serde(rename = "addon.changed")]
    AddonChanged,
    /// One group's `group.get` state, one key per scene, group and canvas (state,
    /// protocol 1.111, ADR-0184).
    #[serde(rename = "group.changed")]
    GroupChanged,
    /// One group's failing rendered occurrences, one key per scene, group and canvas
    /// (state, protocol 1.111, ADR-0193 decision 5).
    #[serde(rename = "group.render_state")]
    GroupRenderState,
    /// A group `Once` Scroll run ended, one key per run (protocol 1.111, ADR-0185).
    #[serde(rename = "group.scroll_finished")]
    GroupScrollFinished,
    /// The automation rules of the collection in use and what happened to them (state,
    /// protocol 1.129, ADR-0200).
    #[serde(rename = "automation.changed")]
    AutomationChanged,
    /// A voice check's progress and result (state, protocol 1.142, ADR-0236).
    #[serde(rename = "voice_check.changed")]
    VoiceCheckChanged,
    /// The device sends (state, protocol 1.149, ADR-0246).
    #[serde(rename = "device_send.changed")]
    DeviceSendChanged,
    /// One media file's or slide show's play state, one key per source (state,
    /// protocol 1.163).
    #[serde(rename = "media.state")]
    MediaState,
    /// The language list's state (state, one key, protocol 1.170, ADR-0273).
    #[serde(rename = "addon.checked")]
    AddonChecked,
}

impl Topic {
    /// Every topic.
    pub const ALL: [Topic; 29] = [
        Topic::SourceChanged,
        Topic::RecordState,
        Topic::CanvasChanged,
        Topic::SettingsChanged,
        Topic::AudioLevels,
        Topic::StreamState,
        Topic::SceneChanged,
        Topic::VcamChanged,
        Topic::ReplayChanged,
        Topic::RecordCanvasState,
        Topic::StreamCanvasState,
        Topic::MonitorChanged,
        Topic::BusChanged,
        Topic::GuestChanged,
        Topic::ProtectionChanged,
        Topic::CalibrationState,
        Topic::SyncMeasureChanged,
        Topic::AttributesClipboardChanged,
        Topic::TransitionState,
        Topic::AddonChanged,
        Topic::ItemScrollFinished,
        Topic::GroupChanged,
        Topic::GroupRenderState,
        Topic::GroupScrollFinished,
        Topic::AutomationChanged,
        Topic::VoiceCheckChanged,
        Topic::DeviceSendChanged,
        Topic::MediaState,
        Topic::AddonChecked,
    ];

    /// Its name on the wire.
    pub const fn name(self) -> &'static str {
        match self {
            Topic::SourceChanged => "source.changed",
            Topic::RecordState => "record.state",
            Topic::CanvasChanged => "canvas.changed",
            Topic::SettingsChanged => "settings.changed",
            Topic::AudioLevels => "audio.levels",
            Topic::StreamState => "stream.state",
            Topic::SceneChanged => "scene.changed",
            Topic::VcamChanged => "vcam.changed",
            Topic::ReplayChanged => "replay.changed",
            Topic::RecordCanvasState => "record.canvas_state",
            Topic::StreamCanvasState => "stream.canvas_state",
            Topic::MonitorChanged => "monitor.changed",
            Topic::BusChanged => "bus.changed",
            Topic::GuestChanged => "guest.changed",
            Topic::ProtectionChanged => "protection.changed",
            Topic::CalibrationState => "calibration.state",
            Topic::SyncMeasureChanged => "sync.measure.changed",
            Topic::AttributesClipboardChanged => "source.attributes_clipboard.changed",
            Topic::TransitionState => "transition.state",
            Topic::AddonChanged => "addon.changed",
            Topic::ItemScrollFinished => "item.scroll_finished",
            Topic::GroupChanged => "group.changed",
            Topic::GroupRenderState => "group.render_state",
            Topic::GroupScrollFinished => "group.scroll_finished",
            Topic::AutomationChanged => "automation.changed",
            Topic::VoiceCheckChanged => "voice_check.changed",
            Topic::DeviceSendChanged => "device_send.changed",
            Topic::MediaState => "media.state",
            Topic::AddonChecked => "addon.checked",
        }
    }

    /// True for latest-value topics, which the API thread samples at the client's rate
    /// instead of the control thread sending them on change.
    pub const fn is_sampled(self) -> bool {
        matches!(self, Topic::AudioLevels)
    }

    /// The highest sampling rate a client may ask for, in Hz (sampled topics only).
    pub const fn max_rate_hz(self) -> u32 {
        match self {
            Topic::AudioLevels => 30,
            _ => 0,
        }
    }

    const fn bit(self) -> u32 {
        1 << self as u32
    }
}

impl fmt::Display for Topic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// A set of topics: a session's subscriptions, or the subscriber mask the control
/// thread reads to decide which payloads to build.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct TopicSet(u32);

impl TopicSet {
    /// No topic.
    pub const EMPTY: TopicSet = TopicSet(0);

    /// The set of `topics`.
    pub fn of(topics: impl IntoIterator<Item = Topic>) -> Self {
        topics.into_iter().fold(Self::EMPTY, |s, t| s.with(t))
    }

    /// This set plus `topic`.
    pub const fn with(self, topic: Topic) -> Self {
        Self(self.0 | topic.bit())
    }

    /// This set without `topic`.
    pub const fn without(self, topic: Topic) -> Self {
        Self(self.0 & !topic.bit())
    }

    /// True when `topic` is in the set.
    pub const fn contains(self, topic: Topic) -> bool {
        self.0 & topic.bit() != 0
    }

    /// Both sets.
    pub const fn union(self, other: TopicSet) -> Self {
        Self(self.0 | other.0)
    }

    /// True when the set is empty.
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// The raw bits (for an atomic mask).
    pub const fn bits(self) -> u32 {
        self.0
    }

    /// A set from raw bits; unknown bits are dropped.
    pub const fn from_bits(bits: u32) -> Self {
        Self(bits & ((1 << Topic::ALL.len()) - 1))
    }

    /// The topics in the set.
    pub fn iter(self) -> impl Iterator<Item = Topic> {
        Topic::ALL.into_iter().filter(move |t| self.contains(*t))
    }
}

impl fmt::Debug for TopicSet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_set().entries(self.iter()).finish()
    }
}

/// A state key: a topic plus an optional object id (for example one key per source).
/// `seq`, event slots and per-session coalescing are per state key. The first slice's
/// topics have no object id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct StateKey {
    /// The topic.
    pub topic: Topic,
    /// The object, when the topic has one key per object.
    pub object: Option<u32>,
}

impl StateKey {
    /// The key of a topic without object ids.
    pub const fn topic(topic: Topic) -> Self {
        Self {
            topic,
            object: None,
        }
    }
}

impl fmt::Display for StateKey {
    /// `record.state`, or `source.changed:7` with an object id: the key in `seq` maps.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.object {
            None => f.write_str(self.topic.name()),
            Some(id) => write!(f, "{}:{id}", self.topic.name()),
        }
    }
}

/// An event's topic and data.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "topic", content = "data")]
pub enum EventPayload {
    /// The whole program-scene source list.
    #[serde(rename = "source.changed")]
    SourceChanged(Vec<SourceInfo>),
    /// The recording state.
    #[serde(rename = "record.state")]
    RecordState(RecordState),
    /// The canvas.
    #[serde(rename = "canvas.changed")]
    CanvasChanged(Canvas),
    /// The settings.
    #[serde(rename = "settings.changed")]
    SettingsChanged(Settings),
    /// Audio levels of every audio source.
    #[serde(rename = "audio.levels")]
    AudioLevels(Vec<SourceLevels>),
    /// The stream state.
    #[serde(rename = "stream.state")]
    StreamState(StreamState),
    /// The scenes (protocol 1.6).
    #[serde(rename = "scene.changed")]
    SceneChanged(SceneList),
    /// The virtual camera, `frames` always `null` (protocol 1.12).
    #[serde(rename = "vcam.changed")]
    VcamChanged(VcamStatus),
    /// The replay buffer (protocol 1.27).
    #[serde(rename = "replay.changed")]
    ReplayChanged(ReplayStatus),
    /// A recording state of a canvas other than the main one (protocol 1.29).
    #[serde(rename = "record.canvas_state")]
    RecordCanvasState(CanvasRecordState),
    /// A stream state of a canvas other than the main one (protocol 1.29).
    #[serde(rename = "stream.canvas_state")]
    StreamCanvasState(CanvasStreamState),
    /// The monitor output (protocol 1.30).
    #[serde(rename = "monitor.changed")]
    MonitorChanged(MonitorStatus),
    /// The main canvas's audio buses (protocol 1.115).
    #[serde(rename = "bus.changed")]
    BusChanged(crate::request::BusList),
    /// Guest shares (protocol 1.116).
    #[serde(rename = "guest.changed")]
    GuestChanged(crate::request::GuestStatus),
    /// Recording protection (protocol 1.49).
    #[serde(rename = "protection.changed")]
    ProtectionChanged(ProtectionStatus),
    /// The calibration run (protocol 1.55).
    #[serde(rename = "calibration.state")]
    CalibrationState(CalibrationState),
    /// The sync offset measurement (protocol 1.66).
    #[serde(rename = "sync.measure.changed")]
    SyncMeasureChanged(SyncMeasureChanged),
    /// The attribute clipboard (protocol 1.68).
    #[serde(rename = "source.attributes_clipboard.changed")]
    AttributesClipboardChanged(crate::types::AttributesClipboardChanged),
    /// A transition started or ended (protocol 1.81).
    #[serde(rename = "transition.state")]
    TransitionState(crate::types::TransitionStateChanged),
    /// `item.scroll_finished` (protocol 1.94).
    #[serde(rename = "item.scroll_finished")]
    ItemScrollFinished(crate::types::ScrollFinished),
    /// One add-on's status (protocol 1.90).
    #[serde(rename = "addon.changed")]
    AddonChanged(crate::types::AddOnChanged),
    /// One group's state or removal (protocol 1.111).
    #[serde(rename = "group.changed")]
    GroupChanged(crate::request::GroupChanged),
    /// One group's render failures (protocol 1.111).
    #[serde(rename = "group.render_state")]
    GroupRenderState(crate::request::GroupRenderState),
    /// A group `Once` run ended (protocol 1.111).
    #[serde(rename = "group.scroll_finished")]
    GroupScrollFinished(crate::request::GroupScrollFinished),
    /// The automation rules (protocol 1.129).
    #[serde(rename = "automation.changed")]
    AutomationChanged(crate::request::AutomationState),
    /// A voice check (protocol 1.142).
    #[serde(rename = "voice_check.changed")]
    VoiceCheckChanged(crate::request::VoiceCheckChanged),
    /// The device sends (protocol 1.149).
    #[serde(rename = "device_send.changed")]
    DeviceSendChanged(crate::request::DeviceSendChanged),
    /// One media source's play state (protocol 1.163).
    #[serde(rename = "media.state")]
    MediaState(crate::request::MediaStateInfo),
    /// The language list's state (protocol 1.170).
    #[serde(rename = "addon.checked")]
    AddonChecked(crate::types::AddOnChecked),
}

impl EventPayload {
    /// Its topic.
    pub const fn topic(&self) -> Topic {
        match self {
            EventPayload::SourceChanged(_) => Topic::SourceChanged,
            EventPayload::RecordState(_) => Topic::RecordState,
            EventPayload::CanvasChanged(_) => Topic::CanvasChanged,
            EventPayload::SettingsChanged(_) => Topic::SettingsChanged,
            EventPayload::AudioLevels(_) => Topic::AudioLevels,
            EventPayload::StreamState(_) => Topic::StreamState,
            EventPayload::SceneChanged(_) => Topic::SceneChanged,
            EventPayload::VcamChanged(_) => Topic::VcamChanged,
            EventPayload::ReplayChanged(_) => Topic::ReplayChanged,
            EventPayload::RecordCanvasState(_) => Topic::RecordCanvasState,
            EventPayload::StreamCanvasState(_) => Topic::StreamCanvasState,
            EventPayload::MonitorChanged(_) => Topic::MonitorChanged,
            EventPayload::BusChanged(_) => Topic::BusChanged,
            EventPayload::GuestChanged(_) => Topic::GuestChanged,
            EventPayload::ProtectionChanged(_) => Topic::ProtectionChanged,
            EventPayload::CalibrationState(_) => Topic::CalibrationState,
            EventPayload::SyncMeasureChanged(_) => Topic::SyncMeasureChanged,
            EventPayload::AttributesClipboardChanged(_) => Topic::AttributesClipboardChanged,
            EventPayload::TransitionState(_) => Topic::TransitionState,
            EventPayload::ItemScrollFinished(_) => Topic::ItemScrollFinished,
            EventPayload::AddonChanged(_) => Topic::AddonChanged,
            EventPayload::GroupChanged(_) => Topic::GroupChanged,
            EventPayload::GroupRenderState(_) => Topic::GroupRenderState,
            EventPayload::GroupScrollFinished(_) => Topic::GroupScrollFinished,
            EventPayload::AutomationChanged(_) => Topic::AutomationChanged,
            EventPayload::VoiceCheckChanged(_) => Topic::VoiceCheckChanged,
            EventPayload::DeviceSendChanged(_) => Topic::DeviceSendChanged,
            EventPayload::MediaState(_) => Topic::MediaState,
            EventPayload::AddonChecked(_) => Topic::AddonChecked,
        }
    }
}

/// An event: `{"topic": "record.state", "seq": 42, "data": {...}}` as the params of a
/// JSON-RPC `event` notification.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    /// The object id when the topic has one key per object.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub object: Option<u32>,
    /// The state key's change counter (sampled topics: a sample counter).
    pub seq: u64,
    /// Topic and data.
    #[serde(flatten)]
    pub payload: EventPayload,
}

impl Event {
    /// Its state key.
    pub fn key(&self) -> StateKey {
        StateKey {
            topic: self.payload.topic(),
            object: self.object,
        }
    }
}
