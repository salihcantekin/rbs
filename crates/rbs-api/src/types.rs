//! The data the first method slice reads and writes: studio, sources, capture targets,
//! recording profiles, recording and stream state and settings. Plain serializable values with no
//! engine types, so clients in any language get them from the JSON Schema.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

mod add_ons;
mod calibration;
mod capture_target;
mod encoder_info;
mod estimate;
mod glide;
mod monitoring;
mod obs_import;
mod os_permissions;
mod output_canvas;
mod output_settings;
mod record_state;
mod scroll;
pub(crate) mod serde_defaults;
mod show_style;
mod snapshot;
mod source_fault;
mod source_kind;
mod sync_device;
mod system_info;
mod transition;
pub use add_ons::*;
pub use calibration::*;
pub use capture_target::{CaptureTarget, TargetPresence};
pub use encoder_info::EncoderInfo;
pub use estimate::*;
pub use glide::{Glide, GlideEasing};
pub use monitoring::*;
pub use obs_import::*;
pub use os_permissions::{OsPermission, OsPermissionKind, OsPermissionStatus, PermissionsStatus};
pub use output_canvas::{OutputCanvas, OutputTarget};
pub use output_settings::{
    CursorTrackSettings, ReplaySettings, SeparateFilesSettings, Settings, StreamSettings,
    StreamSettingsPatch,
};
pub use record_state::{
    AudioTrack, PictureForm, RecordState, RecordTracks, SkipReason, SkippedTrack,
};
pub use scroll::{
    ItemScroll, ScrollDirection, ScrollFinished, ScrollRepeat, ScrollReturn, ScrollStart,
};
use serde_defaults::*;
pub use show_style::{ShowMotion, ShowStyle};
pub use snapshot::{SeqMap, Snapshot};
pub use source_fault::SourceFault;
pub use source_kind::{NamedType, SourceKind};
pub use sync_device::*;
pub use system_info::{
    GpuBackend, GpuKind, OsFamily, SystemCpu, SystemGpu, SystemInfo, SystemMemory, SystemOs,
};
pub use transition::*;

/// Width and height in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Dimensions {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
}

/// The canvas's size and frame rate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Canvas {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Frame rate numerator.
    pub fps_num: u32,
    /// Frame rate denominator.
    pub fps_den: u32,
}

/// How a source is doing.
///
/// Serialised with a `state` tag. A client built for an older protocol treats a `state`
/// it does not know as `failed`; this decoder does the same, taking the words from
/// `reason` or `detail`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum SourceStatus {
    /// It runs.
    Running,
    /// It is not shown or played, so it is not opened.
    Idle,
    /// It is not running.
    Failed {
        /// Why, in words.
        reason: String,
    },
    /// It cannot deliver because its target is gone, refused or busy (protocol 1.20).
    Unavailable {
        /// The typed cause.
        fault: SourceFault,
        /// The adapter's own text.
        detail: String,
    },
}

impl<'de> Deserialize<'de> for SourceStatus {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Raw {
            state: String,
            #[serde(default)]
            reason: Option<String>,
            #[serde(default)]
            fault: Option<SourceFault>,
            #[serde(default)]
            detail: Option<String>,
        }
        let raw = Raw::deserialize(deserializer)?;
        Ok(match raw.state.as_str() {
            "running" => SourceStatus::Running,
            "idle" => SourceStatus::Idle,
            "unavailable" => SourceStatus::Unavailable {
                fault: raw.fault.unwrap_or(SourceFault::Other),
                detail: raw.detail.or(raw.reason).unwrap_or_default(),
            },
            // "failed" and any state a newer server adds.
            _ => SourceStatus::Failed {
                reason: raw.reason.or(raw.detail).unwrap_or_default(),
            },
        })
    }
}

/// One source of the program scene.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SourceInfo {
    /// Its id in the scene collection.
    pub id: u32,
    /// Its name, unique in the collection.
    pub name: String,
    /// Its kind; `null` for a type this server cannot name. `image` and `color` are
    /// picture sources (protocol 1.34).
    pub kind: Option<SourceKind>,
    /// Its stored type id, such as `org.rbs.source.camera` (protocol 1.137,
    /// ADR-0221); `""` from an older server.
    #[serde(default)]
    pub type_id: String,
    /// Its type is not installed on this computer: unknown here, or known with no
    /// adapter to run it (protocol 1.137, ADR-0221). Its settings are kept. Absent
    /// when false.
    #[serde(default, skip_serializing_if = "is_false")]
    pub type_missing: bool,
    /// How it is doing.
    pub status: SourceStatus,
    /// The id of its item in the program scene (protocol 1.3; absent before).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<u32>,
    /// Where its picture is on the studio's canvas; absent for sound-only sources and
    /// before protocol 1.3.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout: Option<ItemLayout>,
    /// Width and height in pixels of the picture it delivers, as last seen while it ran
    /// (protocol 1.5, ADR-0058); absent for sound-only sources and before it ran.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picture_size: Option<[u32; 2]>,
    /// The item is shown (protocol 1.6, ADR-0059; absent before, meaning shown).
    #[serde(default = "shown", skip_serializing_if = "is_shown")]
    pub visible: bool,
    /// The item is locked on the picture panel (protocol 1.6).
    #[serde(default, skip_serializing_if = "is_unlocked")]
    pub locked: bool,
    /// How the item appears and disappears (protocol 1.151, ADR-0252); absent when it
    /// cuts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub show_style: Option<ShowStyle>,
    /// The source's volume, a linear factor from 0 to 1 (protocol 1.6).
    #[serde(default = "full_volume")]
    pub volume: f32,
    /// The source's sound is muted (protocol 1.6).
    #[serde(default)]
    pub muted: bool,
    /// Its filters in chain order (protocol 1.8, ADR-0062; absent when none).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub filters: Vec<FilterInfo>,
    /// Sync offset of its sound in milliseconds (protocol 1.8; absent when 0).
    #[serde(default, skip_serializing_if = "is_zero_ms")]
    pub sync_offset_ms: i32,
    /// The source is kept out of the Mixer but still heard (protocol 1.14, ADR-0080;
    /// absent before, meaning shown).
    #[serde(default, skip_serializing_if = "is_false")]
    pub mixer_hidden: bool,
    /// The picture source this one is the "Capture audio too" companion of (protocol
    /// 1.26, ADR-0096); absent for other sources.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub companion_of: Option<u32>,
    /// The group the item belongs to in this scene (protocol 1.104, ADR-0182); absent
    /// when it is in none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<u32>,
    /// Send levels that differ from the default, 1 to `main` and 0 to other buses
    /// (protocol 1.115, ADR-0097); absent when every level is the default.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sends: Vec<crate::request::SendLevel>,
    /// Whether the source is heard on the monitor output (protocol 1.30, ADR-0097;
    /// absent when off).
    #[serde(default, skip_serializing_if = "MonitorMode::is_off")]
    pub monitor: MonitorMode,
    /// Per-source slide override (protocol 1.35, ADR-0100); absent when the collection
    /// defaults apply.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub glide: Option<Glide>,
    /// The source is marked to record separately (protocol 1.46, ADR-0086); absent
    /// when it is not.
    #[serde(default, skip_serializing_if = "is_false")]
    pub record_separately: bool,
    /// Which feeds are marked, and the picture's form (protocol 1.52, ADR-0117);
    /// absent when none is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub record_tracks: Option<RecordTracks>,
    /// What the mix hears while the program scene, in Own levels, has an entry for the
    /// source (protocol 1.48, ADR-0091); absent otherwise, when `volume` and `muted` are
    /// what is heard.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heard: Option<Heard>,
    /// `L`: the latency of the source's running audio filters, in milliseconds
    /// (protocol 1.77, ADR-0130; absent when 0).
    #[serde(default, skip_serializing_if = "is_zero_f64")]
    pub filter_latency_ms: f64,
    /// `h`: the offset the program hears the source's sound at, in milliseconds: the
    /// input's effective offset plus `filter_latency_ms` (protocol 1.77, ADR-0130
    /// decision 4). It equals `sync_offset_ms` while the input's limits and the filter
    /// compensation do not bite. Absent when 0.
    #[serde(default, skip_serializing_if = "is_zero_f64")]
    pub effective_offset_ms: f64,
    /// The part of `filter_latency_ms` the input's advance limit left uncompensated,
    /// in milliseconds; for a source without an audio input (media, browser audio)
    /// all of it (protocol 1.77; absent when 0).
    #[serde(default, skip_serializing_if = "is_zero_f64")]
    pub uncompensated_ms: f64,
    /// Output frames of the source's audio input that were silence because its audio
    /// had not arrived (protocol 1.77). Only in `source.list` answers, and only for a
    /// source with a running audio input; the count only grows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_late_frames: Option<u64>,
    /// Times the source's audio input resynchronised (protocol 1.77); present like
    /// `input_late_frames`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_resyncs: Option<u64>,
    /// Milliseconds from the last time the source became Active to its first picture
    /// (protocol 1.98, ADR-0152 decision 10), for capture sources once one picture
    /// came; kept while the source sleeps. Only in `source.list` answers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warm_up_ms: Option<u32>,
    /// Live NDI receiver status (protocol 1.138, ADR-0229 decision 12); absent for
    /// non-NDI sources.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ndi: Option<NdiStreamInfo>,
    /// Live SRT connection status (protocol 1.172, ADR-0275 decisions 9 and 10);
    /// absent for non-SRT sources and for an SRT source in Standby. Only in
    /// `source.list` answers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub srt: Option<SrtStreamInfo>,
}

/// Live SRT connection status carried on [`SourceInfo`] (protocol 1.172, ADR-0275
/// decisions 9 and 10, spec `srt-source.md` "Connection life"). Never carries an
/// address, port, stream id or passphrase.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SrtStreamInfo {
    /// The connection state.
    pub state: SrtState,
    /// Why there is no picture, as a stable id of the spec's reasons table
    /// (`srt_waiting`, `srt_unreachable`, `srt_rejected_passphrase`,
    /// `srt_rejected_stream_id`, `srt_busy`, `srt_port_in_use`,
    /// `srt_passphrase_needed`, `srt_waiting_keyframe`, `srt_unsupported_content`)
    /// or `guest_decode_cap`; absent while the picture plays.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// With `srt_unsupported_content`: what is unsupported (`HEVC`, `profile`,
    /// `interlaced`, `chroma`, `bit depth`, `level`, `size`, `reorder depth`,
    /// `channels`, `audio profile` or `no keyframe`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// Round-trip time in milliseconds, while connected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rtt_ms: Option<u32>,
    /// Packets lost per thousand received over the last second, while connected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loss_permille: Option<u32>,
    /// Received bit rate in bits per second, while connected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bit_rate: Option<u64>,
    /// The effective SRT latency in milliseconds (what both ends agreed), while
    /// connected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latency_ms: Option<u32>,
    /// A listener without a passphrase: anyone who can reach its port can send a
    /// picture. Absent when false.
    #[serde(default, skip_serializing_if = "is_false")]
    pub open_listener: bool,
}

/// An SRT source's connection state (protocol 1.172).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum SrtState {
    /// Starting, or a caller connecting.
    Connecting,
    /// A listener waiting for its first caller.
    Listening,
    /// A sender is connected.
    Connected,
    /// The sender left or the connection was lost (*Waiting for the sender*).
    Waiting,
    /// Refused; `reason` says why.
    Refused,
    /// A state this client does not know (a later minor).
    #[serde(other)]
    Other,
}

/// Live NDI stream status carried on [`SourceInfo`] (protocol 1.138, ADR-0229 decision 12).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct NdiStreamInfo {
    /// True when the sender uses NDI HX.
    #[serde(default)]
    pub hx: bool,
    /// Measured frame rate in frames per second.
    #[serde(default)]
    pub fps: f32,
    /// Measured bit rate in bits per second.
    #[serde(default)]
    pub bit_rate: u64,
    /// Total dropped frames (helper + jitter buffer).
    #[serde(default)]
    pub dropped: u64,
    /// Optional status reason id (`ndi_runtime_missing`, `ndi_runtime_too_old`,
    /// `ndi_source_offline`, `ndi_helper_stopped`, `ndi_local_network`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// One filter of a source (protocol 1.8, ADR-0062).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct FilterInfo {
    /// Its id, unique in the collection.
    pub id: u32,
    /// Its type, `org.rbs.filter.<name>`.
    #[serde(rename = "type")]
    pub type_id: String,
    /// Applied or not.
    pub enabled: bool,
    /// Its settings as it runs them on air (every field of a built-in type).
    pub settings: BTreeMap<String, serde_json::Value>,
}

/// `filter.types`' answer (protocol 1.8).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct FilterTypeList {
    /// The built-in filter types, in the order the app lists them.
    pub types: Vec<FilterTypeInfo>,
}

/// A filter type and its settings schema.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct FilterTypeInfo {
    /// `org.rbs.filter.<name>` for a video filter, `org.rbs.audio-filter.<name>` for an
    /// audio filter.
    #[serde(rename = "type")]
    pub type_id: String,
    /// `"video"` or `"audio"` (protocol 1.16, ADR-0082); a 1.8 to 1.15 server omits it,
    /// which means video.
    #[serde(default = "video_domain")]
    pub domain: String,
    /// English display name.
    pub name: String,
    /// Its settings, in display order.
    pub fields: Vec<FilterField>,
    /// The delay, in milliseconds, an instance adds at the running audio graph's format
    /// and block size (protocol 1.77, ADR-0130 decision 2); the studio compensates it
    /// on sources with an audio input. Present for audio types, absent for video types.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latency_ms: Option<f64>,
}

fn video_domain() -> String {
    "video".to_owned()
}

/// One option of a `"choice"` setting (protocol 1.16).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct FilterOption {
    /// The value stored in settings.
    pub key: String,
    /// English label.
    pub label: String,
}

/// One setting of a filter type.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct FilterField {
    /// Settings key.
    pub key: String,
    /// English label.
    pub label: String,
    /// `"number"`, `"color"`, `"toggle"`, `"choice"` (the last two since protocol 1.16) or `"source"` (protocol 1.19).
    pub kind: String,
    /// One sentence that explains the setting (protocol 1.16); absent when none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub help: Option<String>,
    /// `"linear"` or `"log"` for a number (protocol 1.16); absent for other kinds. A
    /// log number is meant for a log-scaled slider.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub curve: Option<String>,
    /// The options of a `"choice"` (protocol 1.16); absent for other kinds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub options: Option<Vec<FilterOption>>,
    /// Smallest number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f32>,
    /// Largest number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f32>,
    /// The UI's increment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<f32>,
    /// Shown after the value; absent when none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    /// The default: a number, a `"#rrggbb"` / `"#rrggbbaa"` string, a boolean for a
    /// toggle, or an option key for a choice.
    pub default: serde_json::Value,
    /// A live toggle (protocol 1.118, ADR-0202): changed with `filter.flip_live`, not
    /// `filter.set_settings`, and not an undo step. Absent (false) for other fields.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub live: bool,
}

/// A scene as `scene.list` lists it (protocol 1.6, ADR-0059).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SceneInfo {
    /// Its id in the scene collection.
    pub id: u32,
    /// Its name, unique in the collection.
    pub name: String,
    /// The scene keeps its own levels (protocol 1.48, ADR-0091); absent when false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub own_audio: bool,
    /// The transition into this scene (protocol 1.86, ADR-0135); absent: the
    /// collection's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transition_in: Option<SceneTransition>,
    /// The type id of `transition_in`'s kind (protocol 1.137, ADR-0221 decision 11):
    /// the stored id when that kind is not installed. Absent without a kind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transition_in_kind_id: Option<String>,
    /// `transition_in`'s kind is not installed: it plays as `cut` (protocol 1.137).
    /// Absent when false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub transition_in_missing: bool,
    /// Whether next, previous and slot navigation reach it (protocol 1.112,
    /// ADR-0195); absent means true.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub active: bool,
}

/// When a source runs (protocol 1.95, ADR-0152): the lowest level at which it is
/// Active.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ActivityRun {
    /// While it is in any scene, hidden or off air.
    Placed,
    /// While a shown scene (program or studio-mode preview) draws it.
    Shown,
    /// Only while on air.
    OnAir,
}

/// What a source does when it goes on air again (protocol 1.95, ADR-0152).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ActivityReturn {
    /// As if it had kept running while away.
    Continue,
    /// Where it stopped.
    Resume,
    /// From the beginning.
    Restart,
}

/// A source of the collection, wherever it is placed (protocol 1.6).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SourceEntry {
    /// Its id.
    pub id: u32,
    /// Its name.
    pub name: String,
    /// Its kind; `null` for a type this server cannot name. `image` and `color` are
    /// picture sources (protocol 1.34).
    pub kind: Option<SourceKind>,
    /// Its stored type id (protocol 1.137, ADR-0221); `""` from an older server.
    #[serde(default)]
    pub type_id: String,
    /// Its type is not installed on this computer (protocol 1.137, as on
    /// [`SourceInfo`]). Absent when false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub type_missing: bool,
    /// A global source of the studio's canvas (protocol 1.10, ADR-0065): `item.add`
    /// refuses it. Absent when false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub global: bool,
    /// Per-source slide override (protocol 1.35, ADR-0100); absent when the collection
    /// defaults apply.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub glide: Option<Glide>,
}

/// The studio canvas's master volume and mute (protocol 1.15, ADR-0081).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Master {
    /// A linear factor from 0 to 1.
    pub volume: f32,
    /// Muted; the volume is kept.
    pub muted: bool,
}

impl Default for Master {
    fn default() -> Self {
        Self {
            volume: 1.0,
            muted: false,
        }
    }
}

impl Master {
    /// True for full volume, not muted (left out of the answer).
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// `scene.list` and `scene.changed` (protocol 1.6): the scenes the studio's canvas may
/// show in the Scenes panel's order, the one on air, and every source of the
/// collection by name (what `item.add` can place).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SceneList {
    /// The scenes.
    pub scenes: Vec<SceneInfo>,
    /// The id of the scene on air.
    pub program: u32,
    /// The preview scene in studio mode (protocol 1.9, ADR-0061); absent outside it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<u32>,
    /// The canvas's master volume and mute (protocol 1.15, ADR-0081); absent when it is
    /// 1.0 and not muted.
    #[serde(default, skip_serializing_if = "Master::is_default")]
    pub master: Master,
    /// Collection morph defaults (protocol 1.35, ADR-0100); absent when 400 ms and
    /// ease-in-out.
    #[serde(default, skip_serializing_if = "Glide::is_default")]
    pub glide: Glide,
    /// The collection's transition (protocol 1.81, ADR-0128); absent when Move with
    /// the default settings.
    #[serde(default, skip_serializing_if = "Transition::is_default")]
    pub transition: Transition,
    /// Every source of the collection.
    pub sources: Vec<SourceEntry>,
}

/// A picture's place on the canvas (protocol 1.3): the layout the studio's canvas
/// shows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ItemLayout {
    /// Top-left corner of the unrotated box, canvas pixels.
    pub position: [f32; 2],
    /// Box size in canvas pixels; negative flips.
    pub size: [f32; 2],
    /// Clockwise rotation in degrees about the box centre.
    pub rotation: f32,
    /// Source pixels cut from the left, top, right and bottom.
    pub crop: [u32; 4],
    /// 0 to 1.
    pub opacity: f32,
    /// Shape, border and shadow (ADR-0053).
    pub style: ItemStyle,
    /// The picture moving through the box (protocol 1.94, ADR-0150); absent when it
    /// does not scroll.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scroll: Option<ItemScroll>,
}

mod style;
pub use style::{ItemStyle, ShapeKind, StyleBackground, StyleBorder, StyleShadow};

/// `#rrggbb` (opaque) or `#rrggbbaa` as red, green, blue, alpha; `None` otherwise.
pub fn parse_color(text: &str) -> Option<[u8; 4]> {
    let hex = text.strip_prefix('#')?;
    if !(hex.len() == 6 || hex.len() == 8) || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let byte = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
    let alpha = if hex.len() == 8 { byte(6)? } else { 255 };
    Some([byte(0)?, byte(2)?, byte(4)?, alpha])
}

/// `#rrggbbaa`.
pub fn format_color(c: [u8; 4]) -> String {
    format!("#{:02x}{:02x}{:02x}{:02x}", c[0], c[1], c[2], c[3])
}

/// The studio: canvas, what can be added, encoders, whether recording is possible.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct StudioInfo {
    /// The canvas.
    pub canvas: Canvas,
    /// Kinds of source the adapters can add.
    pub kinds: Vec<SourceKind>,
    /// Video encoders, best first.
    pub encoders: Vec<EncoderInfo>,
    /// Why this system cannot record, or `null` when it can.
    pub cannot_record: Option<String>,
}

/// A recording container.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Container {
    /// Matroska (`.mkv`).
    Mkv,
    /// Fragmented MP4 (`.mp4`).
    Mp4,
    /// WAV (`.wav`): the mix as PCM, with no picture (protocol 1.42).
    Wav,
    /// FLAC (`.flac`): the mix, lossless, with no picture (protocol 1.43).
    Flac,
    /// QuickTime (`.mov`), written fragmented like MP4 (protocol 1.51, ADR-0085).
    Mov,
}

/// How the encoder spends bits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum RateMode {
    /// Constant bitrate.
    Cbr,
    /// Variable bitrate with a peak.
    Vbr,
    /// Constant quality.
    ConstantQuality,
}

/// Speed versus quality.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Preset {
    /// Best quality the machine sustains.
    Quality,
    /// The default.
    Balanced,
    /// Least GPU use.
    Speed,
}

/// A recording profile as `output.profiles` lists it (`read`): no folder, which only
/// `settings.get` (`admin`) shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct OutputProfile {
    /// Its id, passed to `record.start`.
    pub id: String,
    /// Its name.
    pub name: String,
    /// The container.
    pub container: Container,
    /// The video encoder's adapter id, or `null` for the best one.
    pub encoder: Option<String>,
    /// Rate control.
    pub rate_control: RateMode,
    /// Video bitrate in kbit/s (CBR rate or VBR target).
    pub video_kbps: u32,
    /// Audio bitrate in kbit/s.
    pub audio_kbps: u32,
}

/// Every setting of a recording profile (`settings.get`, `settings.set`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RecordingProfile {
    /// Its id.
    pub id: String,
    /// Its name.
    pub name: String,
    /// Where recordings are written (absolute).
    pub folder: String,
    /// The container.
    pub container: Container,
    /// The video encoder's adapter id, or `null` for the best one.
    pub encoder: Option<String>,
    /// H.264, HEVC or AV1. Omitted when H.264, so a 1.33 client still reads the object.
    /// `"av1"` is protocol 1.40.
    #[serde(default, skip_serializing_if = "VideoCodec::is_h264")]
    pub video_codec: VideoCodec,
    /// Rate control.
    pub rate_control: RateMode,
    /// Video bitrate in kbit/s: the CBR rate, or the VBR target.
    pub video_kbps: u32,
    /// VBR peak in kbit/s; `null` is 1.5 times the target.
    pub max_video_kbps: Option<u32>,
    /// Constant-quality level, 0 (best) to 51.
    pub quality: u8,
    /// Seconds between keyframes.
    pub keyframe_seconds: u32,
    /// Codec profile (`high`, `main`, `baseline`); `null` lets the encoder pick.
    pub profile: Option<String>,
    /// Speed versus quality.
    pub preset: Preset,
    /// Most B-frames.
    pub b_frames: u32,
    /// With CBR, pad the video to its full bitrate.
    pub cbr_padding: bool,
    /// Audio bitrate in kbit/s.
    pub audio_kbps: u32,
    /// Sample width of a WAV or FLAC recording. WAV is 16, 24 or 32 (float). FLAC
    /// is 16 or 24. Omitted when 16 (protocol 1.42; FLAC is protocol 1.43).
    #[serde(default = "default_pcm_bits", skip_serializing_if = "is_pcm_16")]
    pub bit_depth: u16,
    /// Colour encoding. Omitted when [`Delivery::Video`] (protocol 1.37).
    #[serde(default, skip_serializing_if = "Delivery::is_video")]
    pub delivery: Delivery,
    /// Lifts only the darkest tones on a Video encode. Omitted when off (protocol 1.38).
    #[serde(default, skip_serializing_if = "is_false")]
    pub open_shadows: bool,
    /// Encoded picture size. Omitted or `null`: the same as this recording's canvas
    /// (protocol 1.39, ADR-0102).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_size: Option<Dimensions>,
    /// Write an editor project next to the recording when it stops (protocol 1.58,
    /// ADR-0089 decision 10). Omitted or `null`: off. Also what makes a plain
    /// recording keep its files' timing for a later `project.export`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub editor_project: Option<ProjectFormat>,
    /// Markers: the reaction-time offset and the automatic markers (protocol 1.62,
    /// ADR-0089 decisions 3 and 4). Absent: the defaults.
    #[serde(default, skip_serializing_if = "RecordingMarkers::is_default")]
    pub markers: RecordingMarkers,
    /// The buses the recording writes as audio tracks, by name, track 1 first
    /// (protocol 1.103, ADR-0170 decisions 3 and 11). Omitted when `["main"]`. In
    /// `settings.set`, absent keeps the stored tracks. One track for now; several
    /// are `invalid_params` until multi-track recording is built.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_tracks: Option<Vec<String>>,
}

/// A recording profile's markers (protocol 1.62, ADR-0089 decisions 3 and 4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct RecordingMarkers {
    /// Moves a manual marker this many milliseconds earlier, 0 to 30 000.
    pub lead_ms: u32,
    /// A marker each time the program scene changes (on by default).
    pub scene_changes: bool,
    /// A marker when a stream starts and when it ends (off by default).
    pub stream_events: bool,
    /// One marker per pause on its join in the editor project (on by default;
    /// protocol 1.63, ADR-0124 decision 10).
    pub pause_markers: bool,
}

impl Default for RecordingMarkers {
    fn default() -> Self {
        Self {
            lead_ms: 0,
            scene_changes: true,
            stream_events: false,
            pause_markers: true,
        }
    }
}

impl RecordingMarkers {
    /// The defaults, which the wire omits.
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// An editor project format (protocol 1.58, ADR-0089 decision 9).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ProjectFormat {
    /// FCPXML 1.9, one `.fcpxml` file (Final Cut Pro).
    Fcpxml,
    /// FCP7 XML (xmeml version 5), one `.xml` file (DaVinci Resolve, Premiere Pro;
    /// protocol 1.60).
    Xmeml,
}

/// The video codec of a recording or a stream. H.264 is omitted on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum VideoCodec {
    /// H.264.
    #[default]
    H264,
    /// HEVC (H.265).
    Hevc,
    /// AV1 (protocol 1.40). A 1.39 client treats the value as unknown.
    Av1,
}

impl VideoCodec {
    /// True for H.264, so the field can be omitted on the wire.
    fn is_h264(codec: &Self) -> bool {
        *codec == Self::H264
    }
}

/// How a recording or a stream encodes colour (protocol 1.37). Omitted when
/// [`Delivery::Video`], so an older file and a 1.36 client stay on Rec. 709 limited range.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum Delivery {
    /// Rec. 709 camera encoding, limited range. YouTube, TV and streams.
    #[default]
    Video,
    /// sRGB transfer, full range. Matches a desktop display.
    Screen,
}

impl Delivery {
    /// True for [`Delivery::Video`], so the field can be omitted on the wire.
    fn is_video(delivery: &Self) -> bool {
        *delivery == Self::Video
    }
}

/// How a stream is encoded (`settings.get`, `settings.set`; protocol 1.2). The same
/// fields as a [`RecordingProfile`]'s encoding.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Encoding {
    /// The video encoder's adapter id, or `null` for the best one.
    pub encoder: Option<String>,
    /// H.264, HEVC or AV1. Omitted when H.264, so a 1.33 client still reads the object.
    /// `"av1"` is protocol 1.40.
    #[serde(default, skip_serializing_if = "VideoCodec::is_h264")]
    pub video_codec: VideoCodec,
    /// Rate control.
    pub rate_control: RateMode,
    /// Video bitrate in kbit/s: the CBR rate, or the VBR target.
    pub video_kbps: u32,
    /// VBR peak in kbit/s; `null` is 1.5 times the target.
    pub max_video_kbps: Option<u32>,
    /// Constant-quality level, 0 (best) to 51.
    pub quality: u8,
    /// Seconds between keyframes.
    pub keyframe_seconds: u32,
    /// Codec profile (`high`, `main`, `baseline`); `null` lets the encoder pick.
    pub profile: Option<String>,
    /// Speed versus quality.
    pub preset: Preset,
    /// Most B-frames.
    pub b_frames: u32,
    /// With CBR, pad the video to its full bitrate.
    pub cbr_padding: bool,
    /// Audio bitrate in kbit/s.
    pub audio_kbps: u32,
    /// Colour encoding. Omitted when [`Delivery::Video`] (protocol 1.37).
    #[serde(default, skip_serializing_if = "Delivery::is_video")]
    pub delivery: Delivery,
    /// Lifts only the darkest tones on a Video encode. Omitted when off (protocol 1.38).
    #[serde(default, skip_serializing_if = "is_false")]
    pub open_shadows: bool,
}

/// A field that is present, `null` included: `Some(value)`. An absent field takes the
/// `default` (`None`).
pub(crate) fn present<'de, D, T>(d: D) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(d).map(Some)
}

/// One separate file of a running recording (protocol 1.46, ADR-0086).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RecordTrack {
    /// The file's name inside the recording's folder. No directory. For `image`, the
    /// first image (`<name>.png`; later ones are `<name>-2.png`, ...).
    pub file: String,
    /// What it carries. Only `audio` in 1.46; `video` and `image` from 1.52.
    pub role: TrackRole,
    /// The source it records (`source.list`).
    pub source: u32,
}

/// What a separate file carries (protocol 1.46).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum TrackRole {
    /// The source's picture as a video file (written from 1.52).
    Video,
    /// The source's sound.
    Audio,
    /// A still source's picture as PNG images (protocol 1.52, ADR-0117).
    Image,
    /// A role this client does not know (a later minor).
    #[serde(other)]
    Other,
}

/// What a call with `canvas: "all"` did with one canvas's output (protocol 1.42).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum OutputOutcome {
    /// Start: it started now.
    Started,
    /// Start: it was already starting or running.
    Running,
    /// Stop: it was stopped now.
    Stopped,
    /// Stop: it was not running (idle, or still ending). Pause and resume: no
    /// recording runs (protocol 1.61).
    NotRunning,
    /// Pause: it was paused now (protocol 1.61).
    Paused,
    /// Resume: it was resumed now (protocol 1.61); for a stream, back on the
    /// program (protocol 1.64).
    Resumed,
    /// Hold: the stream was put on hold now (protocol 1.64).
    Held,
    /// Start of a vertical stream with no server saved: skipped, not an error.
    NotConfigured,
    /// Start: refused; `error` says why. Pause and resume: refused (already in the
    /// asked state, or the pause cannot be made); `error` says why (protocol 1.61).
    Refused,
}

/// The error object of a refused entry: the same `code`, `message` and `data.kind` a
/// single-canvas call would answer with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct OutputError {
    /// The JSON-RPC error code.
    pub code: i32,
    /// What went wrong, in words.
    pub message: String,
    /// `{ "kind": ... }`.
    pub data: OutputErrorData,
}

/// `data` of an [`OutputError`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct OutputErrorData {
    /// The machine-readable error.
    pub kind: crate::error::ErrorKind,
    /// The members a single-canvas call adds beside `kind` (protocol 1.54), such as a
    /// refused start's `reason`, `estimate` and `tracks`.
    #[serde(flatten)]
    pub more: serde_json::Map<String, serde_json::Value>,
}

impl From<&crate::error::ApiError> for OutputError {
    fn from(e: &crate::error::ApiError) -> Self {
        let mut more = e.wire_data();
        more.remove("kind");
        Self {
            code: e.kind.code(),
            message: e.message.clone(),
            data: OutputErrorData { kind: e.kind, more },
        }
    }
}

/// One canvas's entry in an `all` answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct OutputEntry {
    /// The canvas.
    pub canvas: OutputCanvas,
    /// Which output of the canvas, on `output.break_toggle` only (protocol 1.64),
    /// which answers for recordings and streams.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<OutputKind>,
    /// What happened.
    pub outcome: OutputOutcome,
    /// On `started`: the video encoder's name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video_encoder: Option<String>,
    /// On `started`: the audio encoder's name, absent when no audio is encoded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_encoder: Option<String>,
    /// On `refused`: why.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<OutputError>,
    /// On a started main recording: the estimate of its plan (protocol 1.53).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimate: Option<EstimateSummary>,
    /// On a started main recording: marked sources left without a file (protocol
    /// 1.53).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skipped: Vec<SkippedTrack>,
}

/// The answer of `record.start`, `record.stop`, `stream.start` and `stream.stop` with
/// `canvas: "all"` (protocol 1.42): one entry per canvas, main first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct OutputsResult {
    /// The entries.
    pub outputs: Vec<OutputEntry>,
}

/// Which output kind `output.set_with_vertical` changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum OutputKind {
    /// Recording.
    Record,
    /// Stream.
    Stream,
}

/// Whether Record and Go live also start and stop the vertical output (protocol 1.42,
/// ADR-0111 decision 4). A server older than 1.42 has none: main only.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct VerticalWithMain {
    /// Record also starts and stops the vertical recording.
    pub record_with_main: bool,
    /// Go live also starts and stops the vertical stream.
    pub stream_with_main: bool,
}

/// The loudness meter's target and true-peak limit (protocol 1.59, ADR-0092 decision
/// 5): part of `settings.get`, `settings.set` and `settings.changed`, and of
/// `loudness.status`. Values are finite; equality compares them bit for bit.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct LoudnessSettings {
    /// The target, LUFS (-40 to -5): the mark on the Master's loudness bar.
    pub target: f32,
    /// The true-peak limit, dBTP (-10 to 0): the Master's dot lights once the true
    /// peak has passed it since the meter started or was reset.
    pub true_peak_limit: f32,
}

impl PartialEq for LoudnessSettings {
    fn eq(&self, other: &Self) -> bool {
        self.target.to_bits() == other.target.to_bits()
            && self.true_peak_limit.to_bits() == other.true_peak_limit.to_bits()
    }
}

impl Eq for LoudnessSettings {}

/// A recording state of a canvas other than the main one (`record.canvas_state`,
/// protocol 1.29): the `record.state` object with `canvas` added.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CanvasRecordState {
    /// The canvas.
    pub canvas: OutputCanvas,
    /// Its recording state.
    #[serde(flatten)]
    pub state: RecordState,
}

/// A stream state of a canvas other than the main one (`stream.canvas_state`,
/// protocol 1.29): the `stream.state` object with `canvas` added.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CanvasStreamState {
    /// The canvas.
    pub canvas: OutputCanvas,
    /// Its stream state.
    #[serde(flatten)]
    pub state: StreamState,
}

/// How a recording ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RecordingSummary {
    /// Why it stopped on its own, or `null` when it was asked to.
    pub failure: Option<String>,
    /// Video frames encoded.
    pub frames: u64,
    /// Video frames dropped.
    pub dropped: u64,
}

/// How a stream reaches its server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum StreamProtocol {
    /// RTMP (`rtmp://`), with a stream key.
    Rtmp,
    /// SRT (`srt://`).
    Srt,
}

/// What the stream is doing. The server's address is not part of it: it is a setting,
/// and the stream key is never shown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum StreamState {
    /// Nothing streams.
    Idle {
        /// How the last stream of this server run ended, if one ran.
        last: Option<StreamSummary>,
        /// Streaming is available on the canvas (protocol 1.94, ADR-0148): one of its
        /// destinations is on. Absent from an older server: read as true.
        #[serde(default = "crate::types::yes")]
        available: bool,
    },
    /// A stream runs; it connects, and reconnects, in the background.
    Live {
        /// Streaming is available on the canvas (protocol 1.94, ADR-0148). A running
        /// stream goes on when it turns false.
        #[serde(default = "crate::types::yes")]
        available: bool,
        /// How it reaches the server.
        protocol: StreamProtocol,
        /// The server takes the stream now.
        connected: bool,
        /// Times it connected so far (0: it has not reached the server yet).
        connects: u64,
        /// Reconnect attempts so far.
        reconnect_attempts: u64,
        /// The video encoder's name.
        video_encoder: String,
        /// The audio encoder's name, when audio is sent.
        audio_encoder: Option<String>,
        /// On hold (protocol 1.64, ADR-0124): the connection stays up and a hold
        /// picture goes out with silence. Set from the call on, including while the
        /// hold waits for a recording sharing the encoder to pause.
        #[serde(default)]
        held: bool,
        /// Time on hold so far, in milliseconds, as of this state (an open hold
        /// counted up to the change) (protocol 1.64).
        #[serde(default)]
        held_ms: u64,
        /// What the hold sends while held (protocol 1.67); `null` while not held. A
        /// scene hold that fell back says `freeze`.
        #[serde(default)]
        hold_picture: Option<crate::request::HoldPicture>,
        /// The hold scene while held with one (protocol 1.67).
        #[serde(default)]
        hold_scene: Option<u32>,
        /// The sound asked for while held with a scene (protocol 1.67).
        #[serde(default)]
        hold_sound: Option<crate::request::HoldSound>,
        /// The scene hold fell back to the last frame and silence (protocol 1.67), with
        /// why in `hold_fallback_reason`.
        #[serde(default)]
        hold_fallback: bool,
        /// The hold scene's sound alone fell back to silence while its picture runs on
        /// (protocol 1.67), with why in `hold_fallback_reason`.
        #[serde(default)]
        hold_sound_fallback: bool,
        /// Why the hold fell back, while it does (protocol 1.67).
        #[serde(default)]
        hold_fallback_reason: Option<String>,
        /// The stream's delay in milliseconds (protocol 1.152, ADR-0250); `null` for a
        /// stream without one, and from older servers.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        delay_ms: Option<u64>,
        /// Where the delay stands (protocol 1.152); `null` without a delay.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        delay_state: Option<DelayState>,
        /// Time queued for viewers now, in milliseconds (protocol 1.152), as of this
        /// state; omitted when 0.
        #[serde(default, skip_serializing_if = "crate::types::is_zero")]
        delay_held_ms: u64,
        /// Packets sent early because the delay queue was full (protocol 1.152,
        /// ADR-0250 decision 4): the delay shrank for a moment. Omitted when 0.
        #[serde(default, skip_serializing_if = "crate::types::is_zero")]
        delay_shrunk: u64,
        /// Why the last Cut to safe used the still picture instead of the safe scene
        /// (protocol 1.152, decision 8): no safe scene set, or it was not drawn in
        /// time. Omitted otherwise.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        delay_reason: Option<String>,
        /// Each destination of the stream (protocol 1.77, ADR-0127 decision 16), in
        /// the order Go live started them; the top-level `connected`, `connects` and
        /// `reconnect_attempts` sum the running ones.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        destinations: Vec<LiveDestination>,
    },
}

/// Where a delayed stream's delay stands (protocol 1.152, ADR-0250 decision 13).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum DelayState {
    /// Filling: viewers see nothing yet, or the program is not one delay behind.
    Filling,
    /// The program goes out one full delay late.
    Full,
    /// Cut to safe with a still: viewers see the safe picture.
    Safe,
    /// Cut to a live safe scene: the stream runs with no delay until Restore delay.
    Undelayed,
    /// Back to program: the safe picture goes out while the delay is rebuilt.
    Rebuilding,
    /// Ended: the queue drains to viewers.
    Ending,
}

impl StreamState {
    /// An idle stream that never ran, streaming available.
    pub fn idle() -> Self {
        StreamState::Idle {
            last: None,
            available: true,
        }
    }

    /// Whether streaming is available on the canvas (protocol 1.94).
    pub fn available(&self) -> bool {
        match self {
            StreamState::Idle { available, .. } | StreamState::Live { available, .. } => *available,
        }
    }

    /// The state with `available` set.
    pub fn with_available(mut self, on: bool) -> Self {
        match &mut self {
            StreamState::Idle { available, .. } | StreamState::Live { available, .. } => {
                *available = on;
            }
        }
        self
    }
}

/// Serde's skip test for a counter that is left out while 0.
pub(crate) fn is_zero(n: &u64) -> bool {
    *n == 0
}

/// Serde's default for a flag that an older peer leaves out and that means "yes".
pub(crate) fn yes() -> bool {
    true
}

/// One destination of a live stream (protocol 1.77, ADR-0127 decision 16). Never its
/// server or key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct LiveDestination {
    /// Its id in the output profile (`stream.destinations`).
    pub id: u32,
    /// Its name.
    pub name: String,
    /// Its service preset's id, or `custom`.
    pub service: String,
    /// Where it stands.
    pub state: DestinationState,
    /// Times it connected so far.
    pub connects: u64,
    /// Reconnect attempts so far.
    pub reconnect_attempts: u64,
    /// Items its transport dropped while the connection was slow or down.
    pub dropped: u64,
    /// Time since it first connected, in milliseconds, as of this state; 0 before.
    pub on_air_ms: u64,
    /// Why it failed; never the server or the key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Where one destination of a live stream stands (protocol 1.77).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum DestinationState {
    /// Started; not connected yet.
    Connecting,
    /// Connected and sending.
    Live,
    /// The connection dropped; it tries again.
    Reconnecting,
    /// Refused at start, gave up, or failed; the others go on.
    Failed,
    /// Stopped with `stream.destination.stop` while the others go on.
    Stopped,
}

/// One saved destination (`stream.destinations`, protocol 1.77, ADR-0127 decision 16).
/// Never its server or key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct StreamDestination {
    /// Its id, unique in the output profile and never reused.
    pub id: u32,
    /// Its name.
    pub name: String,
    /// Its service preset's id, or `custom`.
    pub service: String,
    /// The canvas it belongs to.
    pub canvas: OutputCanvas,
    /// Go live sends to it.
    pub enabled: bool,
    /// A server is saved for it (a key may still be missing; Go live says so).
    pub configured: bool,
    /// The stream's encoding, or its own.
    pub encoding: DestinationEncodingKind,
}

/// Whether a destination shares the stream's encoding (protocol 1.77).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum DestinationEncodingKind {
    /// The stream's encoder, shared.
    Shared,
    /// An encoder of its own.
    Own,
}

/// `stream.destinations` (protocol 1.77).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct StreamDestinations {
    /// The asked canvas's destinations (both canvases' without `canvas`), by id.
    pub destinations: Vec<StreamDestination>,
}

/// How a stream ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct StreamSummary {
    /// Why it stopped on its own, or `null` when it was asked to.
    pub failure: Option<String>,
    /// Video frames encoded.
    pub frames: u64,
    /// Video frames dropped, and items the transport dropped while the connection was
    /// slow or down.
    pub dropped: u64,
    /// Times it connected (0: it never reached the server).
    pub connects: u64,
}

/// One audio source's levels, for `audio.levels`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SourceLevels {
    /// The source.
    pub source: u32,
    /// Peak per channel in dBFS. Silence is −120, the floor JSON can carry.
    pub peak_db: Vec<f32>,
    /// RMS per channel in dBFS, the root mean square since the previous sample.
    pub rms_db: Vec<f32>,
}

/// One entry of a user data library (`profile.list`, `collection.list`; protocol 1.4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct LibraryEntry {
    /// Its stable id, passed to `profile.switch` and `collection.switch`.
    pub id: String,
    /// Its name, unique in the library ignoring case.
    pub name: String,
}

/// The output profiles or scene collections (`profile.list`, `collection.list`;
/// protocol 1.4).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Library {
    /// Every entry, by name.
    pub entries: Vec<LibraryEntry>,
    /// The id of the one in use.
    pub current: String,
    /// A switch asked for through the control API is still being made. Once it is
    /// false, a `current` other than the id asked for means the app refused the
    /// switch or could not load the entry (its error line says why).
    #[serde(default)]
    pub pending: bool,
}

/// Whether the virtual camera is on this computer (protocol 1.12, ADR-0066).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum VcamInstall {
    /// Apps can list the camera.
    Added,
    /// The camera is not added.
    NotAdded,
    /// The installed part is from another version of RBS; adding again updates it.
    NeedsUpdate,
    /// This computer cannot have the camera.
    Unavailable,
}

/// What the virtual camera's session did with the frames since sending started
/// (the virtual camera spec, "Ring and stats").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct VcamFrames {
    /// Frames handed to the consumer side.
    pub sent: u64,
    /// Frames a newer frame replaced before the sender took them.
    pub replaced: u64,
    /// Frames the session refused.
    pub refused: u64,
    /// Frames skipped or dropped for lack of room on the consumer side.
    pub consumer_busy: u64,
    /// Frames sent while no app read the camera.
    pub consumer_absent: u64,
    /// Frames dropped while the camera's format was being changed.
    pub format_pending: u64,
    /// Operating system errors.
    pub os_errors: u64,
}

/// `replay.status` and `replay.changed` (protocol 1.27, ADR-0088).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ReplayStatus {
    /// The buffer runs and keeps the past.
    pub armed: bool,
    /// The usable past in whole seconds; `0` while disarmed.
    pub held_secs: u32,
    /// The wanted length in seconds.
    pub length_secs: u32,
    /// Payload bytes held.
    pub bytes: u64,
    /// The memory limit in bytes.
    pub memory_limit: u64,
    /// Memory, not the length setting, is why the past is short.
    pub memory_limited: bool,
    /// A clip is being cut or written.
    pub saving: bool,
    /// The file of the last clip saved since the server started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_saved: Option<String>,
    /// Why the last save failed, until a save succeeds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
}

/// A level of recording protection (protocol 1.49, ADR-0090 decision 9). A client
/// treats a level it does not know as `warning`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ProtectionLevel {
    /// Nothing could be read (the platform has no reading, or the probe timed out).
    /// Never raises the overall level.
    Unavailable,
    /// Fine.
    Ok,
    /// Worth knowing.
    Notice,
    /// Act soon.
    Warning,
    /// Acting now (at the disk reserve the recordings there stop cleanly).
    Critical,
}

/// What a protection alert is about (protocol 1.49).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ProtectionKind {
    /// A disk a recording writes to is filling.
    Disk,
    /// An output loses frames.
    Lag,
    /// The render worker is late (every canvas).
    Render,
    /// The audio worker is late.
    Audio,
    /// System memory is low.
    Memory,
}

/// One disk (volume) at least one running recording writes to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ProtectionDisk {
    /// Its level.
    pub level: ProtectionLevel,
    /// Free bytes at the last reading.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub free_bytes: Option<u64>,
    /// Seconds until the reserve is reached at the measured rate, rounded to whole
    /// minutes; absent while the rate is unknown or free space does not fall.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seconds_left: Option<u64>,
    /// The canvases whose recording writes there.
    pub recordings: Vec<OutputCanvas>,
}

/// One running output's lag level.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ProtectionOutput {
    /// Its canvas.
    pub canvas: OutputCanvas,
    /// Recording or stream.
    pub output: OutputKind,
    /// `ok` or `warning` in this version.
    pub level: ProtectionLevel,
    /// A stream whose bitrate follows the network (protocol 1.159, ADR-0090 decision
    /// 5): absent for a recording, a stream with the setting off, and from older
    /// servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bitrate: Option<AdaptiveBitrate>,
}

/// Where a stream that follows the network stands (protocol 1.159).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AdaptiveBitrate {
    /// The video bitrate of the stream settings, in bits per second; absent when it
    /// cannot adapt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub configured_bps: Option<u64>,
    /// The video bitrate in use, in bits per second; absent when it cannot adapt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_bps: Option<u64>,
    /// Why it cannot adapt now; absent while it can.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unavailable: Option<AdaptiveUnavailable>,
}

/// Why a stream cannot follow the network (protocol 1.159).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum AdaptiveUnavailable {
    /// The rate control is not CBR (VBR or constant quality).
    NotCbr,
    /// The encoder cannot change its bitrate while it runs.
    NotSupported,
    /// A recording or another destination takes the same encoder.
    Shared,
    /// A reason a newer server added.
    #[serde(other)]
    Other,
}

/// System memory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ProtectionMemory {
    /// Its level.
    pub level: ProtectionLevel,
    /// Available bytes at the last reading.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub available_bytes: Option<u64>,
}

/// One thing the user should know, with a plain sentence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ProtectionAlert {
    /// What it is about.
    pub kind: ProtectionKind,
    /// How bad.
    pub level: ProtectionLevel,
    /// The sentence for the user.
    pub text: String,
    /// The canvas, for a lag alert.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub canvas: Option<OutputCanvas>,
    /// The output, for a lag alert.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<OutputKind>,
}

/// `protection.status` and `protection.changed` (protocol 1.49, ADR-0090 decision 9).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ProtectionStatus {
    /// A guard runs: some recording or stream runs. While false the lists are empty.
    pub guarded: bool,
    /// The highest level of all, `ok` when none is higher (`unavailable` never
    /// raises it).
    pub level: ProtectionLevel,
    /// Disks of the running recordings.
    pub disks: Vec<ProtectionDisk>,
    /// Running outputs.
    pub outputs: Vec<ProtectionOutput>,
    /// The render worker.
    pub render: ProtectionLevel,
    /// The audio worker.
    pub audio: ProtectionLevel,
    /// System memory.
    pub memory: ProtectionMemory,
    /// Every item at `notice` or above, and a disk that could not be read, most
    /// severe first.
    pub alerts: Vec<ProtectionAlert>,
}

impl ProtectionStatus {
    /// The state while no guard runs.
    pub fn idle() -> Self {
        Self {
            guarded: false,
            level: ProtectionLevel::Ok,
            disks: Vec::new(),
            outputs: Vec::new(),
            render: ProtectionLevel::Ok,
            audio: ProtectionLevel::Ok,
            memory: ProtectionMemory {
                level: ProtectionLevel::Ok,
                available_bytes: None,
            },
            alerts: Vec::new(),
        }
    }
}

/// `vcam.status` and `vcam.changed` (protocol 1.12, ADR-0066 decision 13).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct VcamStatus {
    /// Whether the camera is added; `null` while the app has not read it yet.
    pub state: Option<VcamInstall>,
    /// Why, in words for the user, with `needs_update` and `unavailable`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// RBS sends the program to the camera now.
    pub sending: bool,
    /// Width in pixels: sent now, or saved for the next start.
    pub width: u32,
    /// Height in pixels: sent now, or saved for the next start.
    pub height: u32,
    /// Frames per second, rounded: sent now, or saved for the next start.
    pub rate: u32,
    /// While sending, why the camera's node failed, until it runs again.
    pub failure: Option<String>,
    /// While sending, the session's counters when the adapter shares them; always
    /// `null` in `vcam.changed`.
    pub frames: Option<VcamFrames>,
}

/// Why a sync offset measurement ended without a result (protocol 1.66, ADR-0126
/// decision 5). A client reads an unknown reason as `other`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncMeasureFailure {
    /// Fewer than three claps were heard near a movement in the picture. The source's
    /// gate, noise suppression or ducker can remove claps.
    TooFewClaps,
    /// No clap was seen in the picture.
    NoPictureMotion,
    /// The claps disagree by more than one frame.
    Inconsistent,
    /// The program mix stopped hearing the source.
    NotHeard,
    /// The source or the reference closed.
    SourceClosed,
    /// The source's offset changed, or its input resynchronised.
    OffsetChanged,
    /// A filter of either source changed (the nodes measured were replaced).
    ChainChanged,
    /// The studio restarted (a canvas change, a collection switch).
    StudioRestarted,
    /// `sync.measure_cancel`.
    Cancelled,
    /// A reason this client does not know.
    #[serde(other)]
    Other,
}

/// Where a sync offset measurement is (`sync.measure.changed`, protocol 1.66).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum SyncMeasureState {
    /// Running: the user claps in view of the reference.
    Running {
        /// Clap pairs found so far (a sound and a picture event).
        pairs: u32,
    },
    /// Ended with a result. Nothing was applied: a client applies it with
    /// `source.set_sync_offset`.
    Done {
        /// The offset to set, within `-200..=200` and what the input can advance.
        suggested_offset_ms: i32,
        /// The offset measured, before that clamp.
        measured_offset_ms: i32,
        /// The offset the input applied while measuring.
        effective_offset_ms: i32,
        /// The suggestion differs from the measured value.
        clamped: bool,
        /// Pairs the result rests on.
        pairs: u32,
        /// How much the pairs disagree (interquartile range), in milliseconds.
        spread_ms: f64,
    },
    /// Ended without a result; nothing changed.
    Failed {
        /// Why.
        reason: SyncMeasureFailure,
    },
    /// A state this client does not know.
    #[serde(other)]
    Other,
}

/// The topic `sync.measure.changed` (protocol 1.66).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SyncMeasureChanged {
    /// The id `sync.measure_start` answered.
    pub measurement: String,
    /// The measured source.
    pub source: u32,
    /// The reference picture source.
    pub reference: u32,
    /// Where it is.
    #[serde(flatten)]
    pub state: SyncMeasureState,
}

/// `scene.duplicate`'s `sources` (protocol 1.68, ADR-0133 decision 4).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum DuplicateSources {
    /// The copy places the same sources (references), as before 1.68.
    #[default]
    Shared,
    /// The copy places copies of the scene's sources and their companions.
    Copied,
}

/// How pasted filters meet the target's own (protocol 1.68, ADR-0133 decision 6).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum FilterPasteMode {
    /// Replace the target's filters of that kind (default).
    #[default]
    Replace,
    /// Add after them.
    Append,
}

/// A source and its new item (protocol 1.68).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct PlacedCopy {
    /// The copy's id.
    pub source: u32,
    /// Its item.
    pub item: u32,
}

/// An original and its copy (protocol 1.68).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CopiedSource {
    /// The original's id.
    pub from: u32,
    /// The copy's id.
    pub to: u32,
}

/// `source.duplicate`'s answer (protocol 1.68, ADR-0133 decision 3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SourceDuplicated {
    /// The copy's id.
    pub source: u32,
    /// Its item.
    pub item: u32,
    /// False while the copy is in standby (a camera copy starts there).
    pub active: bool,
    /// Copies of the original's companions, each muted.
    pub companions: Vec<PlacedCopy>,
}

/// `scene.duplicate`'s answer (protocol 1.43; `sources` from 1.68).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SceneDuplicated {
    /// The new scene's id.
    pub scene: u32,
    /// With `sources: "copied"`, each original and its copy; absent otherwise.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<CopiedSource>,
}

/// A group not written for a target, and why (protocol 1.68).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SkippedGroup {
    /// The group's id.
    pub group: String,
    /// `not_applicable`, `unchanged`, `locked`, `no_picture_size` or `out_of_picture`.
    pub reason: String,
}

/// What `source.reset` or `source.paste_attributes` did to one target (protocol 1.68).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AttributeTarget {
    /// The source.
    pub source: u32,
    /// The item used; absent when the source has none in the scene.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<u32>,
    /// Groups written in the undo step.
    pub changed: Vec<String>,
    /// Live groups written outside it (not undone by `edit.undo`).
    pub live: Vec<String>,
    /// Groups not written.
    pub skipped: Vec<SkippedGroup>,
}

/// `source.reset`'s and `source.paste_attributes`' answer (protocol 1.68).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AttributesApplied {
    /// One entry per target.
    pub targets: Vec<AttributeTarget>,
}

/// What the attribute clipboard holds (protocol 1.68, ADR-0133 decision 6).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AttributesClipboard {
    /// The source copied.
    pub source: u32,
    /// Its name when copied.
    pub name: String,
    /// Its type id.
    #[serde(rename = "type")]
    pub type_id: String,
    /// Groups whose copied value is not the default.
    pub groups: Vec<String>,
}

/// `text.fonts`' answer (protocol 1.75, ADR-0129 decision 7).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TextFonts {
    /// The installed font families, sorted, without duplicates.
    pub families: Vec<String>,
}

/// `text.timer`'s answer (protocol 1.84, ADR-0129 decision 11): the timer as it
/// stands now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TextTimerState {
    /// The text source's id.
    pub source: u32,
    /// `countdown` or `stopwatch`.
    pub kind: String,
    /// It runs.
    pub running: bool,
    /// Time counted, in milliseconds (a countdown's is the time gone, not the time
    /// left).
    pub value_ms: u64,
}

/// The topic `source.attributes_clipboard.changed` (protocol 1.68).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttributesClipboardChanged {
    /// What it holds; `null` once cleared (a collection switch).
    pub clipboard: Option<AttributesClipboard>,
}

fn is_true(v: &bool) -> bool {
    *v
}
