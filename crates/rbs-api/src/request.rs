//! Requests and responses of protocol version 1 (first slice, control API spec "Initial
//! method set"). [`Request`] is everything a client may send; [`Command`] is the part
//! the session forwards to the control thread's [`ControlTarget`](crate::ControlTarget).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::event::Topic;
use crate::scope::{Scope, ScopeSet};
use crate::types::ItemStyle;
pub use crate::types::SyncDeviceList;
use crate::types::{
    CalibrationState, CanvasRecordState, CanvasStreamState, CaptureTarget, EstimateAnswer,
    EstimateSummary, FilterTypeList, Library, LoudnessStatus, MonitorDeviceList, MonitorMode,
    MonitorStatus, OutputCanvas, OutputKind, OutputProfile, OutputTarget, OutputsResult,
    ProtectionStatus, RecordState, ReplayStatus, SceneList, SeqMap, Settings, SkippedTrack,
    Snapshot, SourceInfo, SourceKind, StreamState, StudioInfo, VcamStatus,
};

mod access;
mod add_source;
mod added;
mod area;
mod arrange;
mod automation;
mod browser;
mod browser_panel;
mod buses;
mod canvas;
mod device_send;
mod edit_apply;
mod events;
mod groups;
mod guest;
mod guest_source;
mod item_cues;
mod item_edits;
mod markers;
mod media;
mod methods;
mod network;
mod obs_import;
mod response;
mod scene_refs;
mod screenshot;
mod scroll;
mod session;
mod settings_patch;
mod source_schema;
mod sync_measure;
mod token_answers;
mod transform;
mod transition;
mod voice_check;
mod wire;
pub use access::*;
pub use add_source::AddSource;
pub use added::*;
pub use area::{AreaGet, AreaInfo, AreaPart, AreaScope, SetArea, Zoom};
pub use arrange::*;
pub use automation::*;
pub use browser::*;
pub use browser_panel::*;
pub use buses::*;
pub use canvas::*;
pub use device_send::*;
pub use edit_apply::*;
pub use events::{Subscribe, Unsubscribe};
pub use groups::*;
pub use guest::*;
pub use guest_source::*;
pub use item_cues::*;
pub use item_edits::*;
pub use markers::*;
pub use media::{MediaPlayState, MediaSeek, MediaSource, MediaStateInfo};
pub use methods::{METHODS, MethodInfoOwned, UI_METHODS};
pub use obs_import::{ObsImport, ObsImportChoice};
pub use response::*;
pub use scene_refs::*;
pub use screenshot::ScreenshotTaken;
pub use scroll::*;
pub use session::{Authenticate, ClientInfo, Hello};
pub use settings_patch::SettingsPatch;
pub use source_schema::*;
pub use sync_measure::*;
pub use token_answers::{TokenCreated, TokenInfo, TokenList};
pub use transform::*;
pub use transition::*;
pub use voice_check::*;
pub(crate) use wire::WireRequest;

/// Parameters of a method that takes none. Unknown fields are ignored.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Empty {}

/// `source.set_text` (protocol 1.75, ADR-0129 decision 8): replaces a text source's
/// `text` only. One undo step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SetText {
    /// The text source's id.
    pub source: u32,
    /// The new text.
    pub text: String,
}

/// What `text.timer` does (protocol 1.84, ADR-0129 decision 11).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum TimerAction {
    /// Runs it from its value; a countdown at zero starts over.
    Start,
    /// Stops it at its value.
    Pause,
    /// Back to zero, stopped.
    Reset,
}

/// `text.timer` (protocol 1.84, ADR-0129 decision 11): starts, pauses or resets a
/// countdown (by duration) or stopwatch text source. A live action: not an undo step
/// and not in the scene collection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct TextTimer {
    /// The text source's id.
    pub source: u32,
    /// What to do.
    pub action: TimerAction,
}

/// `source.set_companion_audio` (protocol 1.26, ADR-0096): adds or removes the "Capture
/// audio too" companion of a display or window source. One undo step each way. Adding
/// one that exists, or removing one that does not, changes nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SetCompanionAudio {
    /// The picture source's id.
    pub source: u32,
    /// Whether it has a companion sound.
    pub enabled: bool,
}

/// `collection.set_glide` (protocol 1.35, ADR-0100): collection morph defaults.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SetCollectionGlide {
    /// Milliseconds in `0..=5000`. `0` jumps.
    pub duration_ms: u32,
    /// Slide easing (`"linear"` or `"ease-in-out"`).
    pub easing: crate::types::GlideEasing,
}

/// `source.set_glide` (protocol 1.35, ADR-0100): per-source slide override, or `null`
/// to clear.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SetSourceGlide {
    /// The source's id.
    pub source: u32,
    /// Override, or `null` to use the collection defaults.
    pub glide: Option<crate::types::Glide>,
}

/// `source.set_activity` (protocol 1.95, ADR-0152): replaces a source's activity
/// policy. A key left out (or `null`) is the type's default, so `{source}` alone
/// resets it. One undo step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SetSourceActivity {
    /// The source's id.
    pub source: u32,
    /// When it runs; absent is the type's default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<crate::types::ActivityRun>,
    /// What it does when it goes on air again; absent is the type's default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_return: Option<crate::types::ActivityReturn>,
    /// Seconds it stays Active after it stops being needed (`0..=600`); absent is 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linger_s: Option<u16>,
}

/// The policy in force for a source (protocol 1.95, ADR-0152).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct EffectiveActivity {
    /// When it runs.
    pub run: crate::types::ActivityRun,
    /// What it does when it comes back; absent for types without the choice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_return: Option<crate::types::ActivityReturn>,
    /// Seconds it lingers.
    pub linger_s: u16,
}

/// `source.get_activity`'s answer (protocol 1.95, ADR-0152).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SourceActivityInfo {
    /// The source's id.
    pub source: u32,
    /// The saved choice; each key absent is the type's default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<crate::types::ActivityRun>,
    /// The saved choice for the return.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_return: Option<crate::types::ActivityReturn>,
    /// The saved linger.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linger_s: Option<u16>,
    /// The policy in force: the saved choice merged with the type's defaults, or the
    /// defaults alone when `supported` is false.
    pub effective: EffectiveActivity,
    /// False when the saved choice uses a value the type does not allow (the
    /// `activity_unsupported` warning).
    pub supported: bool,
    /// The `run` values the source's type allows.
    pub runs: Vec<crate::types::ActivityRun>,
    /// The `on_return` values the type allows; empty when it has none.
    pub on_returns: Vec<crate::types::ActivityReturn>,
}

/// How a display's work area is placed on the canvas (protocol 1.41, ADR-0104).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum ChromeFill {
    /// Cover the canvas (layout fill).
    #[default]
    Cover,
    /// Fit inside the canvas (layout fit).
    Fit,
}

impl ChromeFill {
    /// True for [`ChromeFill::Cover`], which documents and answers omit.
    pub fn is_cover(&self) -> bool {
        *self == Self::Cover
    }
}

/// Display chrome insets in capture pixels (protocol 1.41, ADR-0104).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ChromeSpec {
    /// Pixels cut from the top.
    #[serde(default)]
    pub top: u32,
    /// Pixels cut from the right.
    #[serde(default)]
    pub right: u32,
    /// Pixels cut from the bottom.
    #[serde(default)]
    pub bottom: u32,
    /// Pixels cut from the left.
    #[serde(default)]
    pub left: u32,
    /// `"cover"` (default) or `"fit"`. Not part of the stored region.
    #[serde(default, skip_serializing_if = "ChromeFill::is_cover")]
    pub fill: ChromeFill,
}

/// `source.set_region` (protocol 1.41, ADR-0103). One undo step, distinct from
/// `item.set_crop`. `null` clears the region.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SetSourceRegion {
    /// The source's id.
    pub source: u32,
    /// `[left, top, right, bottom]` in full-picture pixels, or `null`.
    pub region: Option<[u32; 4]>,
}

/// `source.set_record_separately` (protocol 1.46, ADR-0086; `video`, `audio` and
/// `video_as` 1.52, ADR-0117). One undo step. A patch: an absent field keeps the
/// source's value. The per-track options of ADR-0086 decision 2 are later minors, so
/// they are refused as unknown fields.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SetRecordSeparately {
    /// The source's id.
    pub source: u32,
    /// Record its main feed as a file of its own from the next recording on: the
    /// sound of a sound source or of a media file (as in 1.46), the picture of a
    /// picture source (1.52).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    /// Record its picture separately (1.52).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video: Option<bool>,
    /// Record its sound separately (1.52).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio: Option<bool>,
    /// The picture's form (1.52, ADR-0117): `image` only for a still source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video_as: Option<VideoAs>,
}

/// The form of a separate picture file (protocol 1.52, ADR-0117 decision 1).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum VideoAs {
    /// Images for a still source, a video file otherwise.
    #[default]
    Auto,
    /// A video file.
    Video,
    /// PNG images, one per change; a still source only.
    Image,
}

/// `project.export` (protocol 1.58, ADR-0089 decisions 8 and 11): an editor project
/// from a finished recording's manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ProjectExport {
    /// The recording's folder name, or a plain recording's file name, inside the
    /// profile's recordings folder: one path segment.
    pub recording: String,
    /// The project format.
    pub format: crate::types::ProjectFormat,
}

/// `recording.render_cursor` (protocol 1.168, ADR-0247 decision 11): makes the
/// cursor layer of a finished recording whose cursor data is still there, in the
/// background, after any layer already being made.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct RenderCursor {
    /// The recording's folder name, or a plain recording's manifest or file name,
    /// inside the profile's recordings folder: one path segment (as for
    /// `project.export`).
    pub recording: String,
    /// The cursor's size in the layer in percent, 25 to 400; absent: the saved
    /// `settings.cursor_track.layer_size`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u32>,
}

/// `recording.render_cursor`'s answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CursorRenderQueued {
    /// The layer file that will be written, next to the master (never an absolute
    /// path).
    pub layer: String,
    /// Layers to be made before this one: 0 when it started now.
    pub ahead: u32,
}

/// `project.export`'s answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ProjectExported {
    /// The project's file name, next to the manifest (never an absolute path).
    pub file: String,
    /// Separate files the manifest names that were not in the folder; left out.
    pub missing: Vec<String>,
}

/// `source.get_region`'s answer (protocol 1.41).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SourceRegionInfo {
    /// The source's id.
    pub source: u32,
    /// The region, or `null` for the whole picture.
    pub region: Option<[u32; 4]>,
}

/// `source.set_chrome` (protocol 1.41, ADR-0104). Writes the insets and the region
/// they describe. Does not move the item box. `null` clears chrome and the region.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SetSourceChrome {
    /// The source's id.
    pub source: u32,
    /// The insets, or `null` to turn chrome off.
    pub chrome: Option<ChromeSpec>,
}

/// `source.get_chrome`'s answer (protocol 1.41).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SourceChromeInfo {
    /// The source's id.
    pub source: u32,
    /// The chrome, or `null` when it is off.
    pub chrome: Option<ChromeSpec>,
}

/// `source.delete`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SourceRef {
    /// The source's id.
    pub source: u32,
}

/// `source.fit_chrome` (protocol 1.165, ADR-0189): places an item with the source's
/// stored display chrome fill.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct FitChrome {
    /// The source's id.
    pub source: u32,
    /// The placement whose box is fitted: an item placing `source` in the scene being
    /// edited or the canvas's global scene. Absent: the source's first item there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<u32>,
}

/// `item.set_style` (protocol 1.3, ADR-0053): replaces the whole style of the item's
/// layout on the studio's canvas.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SetItemStyle {
    /// The item's id (`source.list` gives each video source's program-scene item).
    pub item: u32,
    /// The new style.
    pub style: ItemStyle,
    /// The canvas whose layout changes: `"main"` (the default) or `"vertical"`, the
    /// vertical canvas's own layout (protocol 1.44, ADR-0093 decision 4).
    #[serde(default, skip_serializing_if = "is_main")]
    pub canvas: OutputCanvas,
    /// Calls with the same non-zero gesture and edit kind that follow each other are
    /// one undo step (one drag, protocol 1.100, ADR-0164 decision 2); 0, the default,
    /// is a step of its own. A gesture never refuses a call.
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub gesture: u64,
}

/// `item.set_crop` (protocol 1.5, ADR-0058): the source pixels cut from each edge of
/// an item's picture, on the item's layout on the studio's canvas.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SetItemCrop {
    /// The item's id (`source.list` gives each video source's program-scene item).
    pub item: u32,
    /// Pixels cut from the left, top, right and bottom.
    pub crop: [u32; 4],
    /// Keep the size of a source pixel on the canvas and the place of what stays (the
    /// box changes); `false` sets only the crop, and what stays fills the box. Default
    /// `true`.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub keep_scale: bool,
    /// The canvas whose layout changes: `"main"` (the default) or `"vertical"`, the
    /// vertical canvas's own layout (protocol 1.44, ADR-0093 decision 4).
    #[serde(default, skip_serializing_if = "is_main")]
    pub canvas: OutputCanvas,
    /// Calls with the same non-zero gesture and edit kind that follow each other are
    /// one undo step (one drag, protocol 1.100, ADR-0164 decision 2); 0, the default,
    /// is a step of its own. A gesture never refuses a call.
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub gesture: u64,
}

fn yes() -> bool {
    true
}

#[allow(clippy::trivially_copy_pass_by_ref)] // serde passes a reference.
fn is_true(v: &bool) -> bool {
    *v
}

/// `scene.add` (protocol 1.6): an empty shared scene, not on air.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct AddScene {
    /// Its name; `null` lets the server pick "Scene", "Scene 2", ...
    #[serde(default)]
    pub name: Option<String>,
}

/// `scene.duplicate` (protocol 1.43; `sources` from 1.68, ADR-0133 decision 4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct DuplicateScene {
    /// The scene's id (`scene.list`).
    pub scene: u32,
    /// `shared` (default) or `copied`.
    #[serde(default)]
    pub sources: crate::types::DuplicateSources,
}

/// `source.duplicate` and `source.copy_attributes` (protocol 1.68, ADR-0133): a source,
/// its item in `scene` (default: the scene being edited) or its global item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SourceInScene {
    /// The source's id.
    pub source: u32,
    /// The placement to act on (protocol 1.165, ADR-0189): an item placing `source`,
    /// in `scene` when given, else in the scene being edited or the canvas's global
    /// scene. Absent: the source's first item there, as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<u32>,
    /// The scene; absent for the scene being edited. Not allowed for a global source.
    #[serde(default)]
    pub scene: Option<u32>,
    /// The canvas whose layout is read (`source.copy_attributes` only).
    #[serde(default)]
    pub canvas: OutputCanvas,
}

/// `source.reset` (protocol 1.68, ADR-0133 decision 5).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ResetSource {
    /// The source's id.
    pub source: u32,
    /// The placement to act on (protocol 1.165, ADR-0189): an item placing `source`,
    /// in `scene` when given, else in the scene being edited or the canvas's global
    /// scene. Absent: the source's first item there, as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<u32>,
    /// The scene; absent for the scene being edited.
    #[serde(default)]
    pub scene: Option<u32>,
    /// The canvas whose layout is written.
    #[serde(default)]
    pub canvas: OutputCanvas,
    /// Group ids; absent means every non-live group.
    #[serde(default)]
    pub groups: Option<Vec<String>>,
}

/// `source.paste_attributes` (protocol 1.68, ADR-0133 decision 6).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct PasteAttributes {
    /// The target items, in any scene.
    pub items: Vec<u32>,
    /// Group ids to paste; not empty.
    pub groups: Vec<String>,
    /// `replace` (default) or `append`.
    #[serde(default)]
    pub filters: crate::types::FilterPasteMode,
    /// The canvas whose layouts are written.
    #[serde(default)]
    pub canvas: OutputCanvas,
}

/// `canvas.transition_progress` (protocol 1.87, ADR-0135 decision 1): a T-bar value.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct TransitionProgress {
    /// The canvas; the studio's main canvas when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub canvas: Option<crate::types::OutputCanvas>,
    /// The progress in `0.0..=1.0`: above 0 starts or moves a manual transition to
    /// the preview scene, 1 puts it on air, 0 cancels it.
    pub t: f32,
}

/// `source.rename` (protocol 1.6).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct RenameSource {
    /// The source's id.
    pub source: u32,
    /// The new name, unique among sources.
    pub name: String,
}

/// `source.set_volume` (protocol 1.6).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SetSourceVolume {
    /// The source's id.
    pub source: u32,
    /// A linear factor from 0 to 1.
    pub volume: f32,
}

/// `source.set_muted` (protocol 1.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SetSourceMuted {
    /// The source's id.
    pub source: u32,
    /// Muted.
    pub muted: bool,
}

/// The arrangement `canvas.add_vertical` writes for the new shape (protocol 1.28).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum VerticalLayout {
    /// Each item scaled to fit, letterboxed.
    Fit,
    /// Each item scaled to cover the canvas.
    Fill,
    /// The visible items in equal bands from top to bottom.
    Stack,
}

/// `canvas.add_vertical` (protocol 1.28, ADR-0093 decision 8): adds and runs the
/// second, vertical canvas. At most one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct AddVerticalCanvas {
    /// Picture width in pixels (default 1080).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    /// Picture height in pixels (default 1920).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    /// Shows the main canvas's program scene and switches with it (default true).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub follow: Option<bool>,
    /// Arranges the program scene's sources for the new shape; absent: they keep the
    /// main canvas's layout.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout: Option<VerticalLayout>,
}

/// `canvas.set_vertical_size` (protocol 1.44, ADR-0093 decision 8): the vertical
/// canvas's size in pixels, even and from 64 to 8192.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SetVerticalSize {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
}

/// `source.set_monitor` (protocol 1.30, ADR-0097).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SetSourceMonitor {
    /// The source's id.
    pub source: u32,
    /// Off, only on the monitor, or also on the monitor.
    pub monitor: MonitorMode,
}

/// `monitor.set_device` (protocol 1.30).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SetMonitorDevice {
    /// A `monitor.devices` id; `null`: System default.
    pub device: Option<String>,
}

/// `monitor.set_volume` (protocol 1.30).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SetMonitorVolume {
    /// Linear factor from 0 to 1.
    pub volume: f32,
}

/// `monitor.set_solo` (protocol 1.30).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SetMonitorSolo {
    /// The soloed sources; empty ends solo.
    pub sources: Vec<u32>,
}

/// `loudness.set_enabled` (protocol 1.47, ADR-0092): starts or stops the main canvas's
/// loudness meter. Session state: a restart of the app starts with it off.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SetLoudnessEnabled {
    /// Measure (true) or not.
    pub on: bool,
}

/// `source.set_mixer_hidden` (protocol 1.14, ADR-0080).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SetSourceMixerHidden {
    /// The source's id.
    pub source: u32,
    /// Hidden from the Mixer; still heard.
    pub hidden: bool,
}

/// Which filter types `filter.types` lists (protocol 1.16, ADR-0082).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum FilterDomains {
    /// Video filters only: what a 1.8 to 1.15 server lists, so old clients never meet
    /// the audio kinds.
    #[default]
    Video,
    /// Audio filters only.
    Audio,
    /// Both.
    All,
}

/// `filter.types` (protocol 1.8; `domain` since 1.16).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct FilterTypesParams {
    /// Which types to list; video when absent.
    #[serde(default)]
    pub domain: FilterDomains,
}

/// `filter.add` (protocol 1.8, ADR-0062): a filter at the end of a source's chain, or
/// (protocol 1.166) of a bus's chain. Exactly one of `source` and `bus`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct AddFilter {
    /// The source's id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<u32>,
    /// A bus of the main canvas, by name; `main` is the master chain (protocol 1.166).
    /// Only audio filter types go on a bus.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bus: Option<String>,
    /// The filter type, `org.rbs.filter.<name>` (see `filter.types`).
    #[serde(rename = "type")]
    pub type_id: String,
    /// Settings by key; missing keys take their defaults. Numbers are JSON numbers,
    /// colours `"#rrggbb"` or `"#rrggbbaa"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings: Option<BTreeMap<String, serde_json::Value>>,
}

/// `filter.remove` (protocol 1.8).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct FilterRef {
    /// The filter's id (unique in the collection).
    pub filter: u32,
}

/// `filter.move` (protocol 1.8).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct MoveFilter {
    /// The filter's id.
    pub filter: u32,
    /// Its new position in the chain, from 0.
    pub index: u32,
}

/// `filter.set_enabled` (protocol 1.8).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SetFilterEnabled {
    /// The filter's id.
    pub filter: u32,
    /// Applied or not.
    pub enabled: bool,
}

/// `filter.flip_live` (protocol 1.118, ADR-0202): sets or flips a live toggle of a
/// filter, as a key press does. Not an undo step; saved with the collection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct FlipFilterLive {
    /// The filter's id.
    pub filter: u32,
    /// The key of one of the type's live toggles (`filter.types` marks them `live`).
    pub key: String,
    /// The value to set; absent flips the current one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<bool>,
}

/// `filter.set_settings` (protocol 1.8): a patch on the settings on air.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SetFilterSettings {
    /// The filter's id.
    pub filter: u32,
    /// The keys to replace; the others stay.
    pub settings: BTreeMap<String, serde_json::Value>,
}

/// `source.retarget` (protocol 1.13, ADR-0077): point a source at another listed target
/// of its kind (listed from 1.100). Its name, layout, filters and places stay; one step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct RetargetSource {
    /// The source's id.
    pub source: u32,
    /// The adapter that listed the target (`source.targets`).
    pub adapter: String,
    /// The target's id for that adapter.
    pub target: String,
}

/// `source.reload` (protocol 1.13, ADR-0077): try a source that is not running again with
/// its stored settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ReloadSource {
    /// The source's id.
    pub source: u32,
}

/// `source.get_settings` (protocol 1.17, ADR-0077).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct GetSourceSettings {
    /// The source's id.
    pub source: u32,
}

/// `source.set_settings` (protocol 1.17, ADR-0077): a patch of a source's stored settings.
/// A key set to `null` is removed; the result is validated for the source's type and the
/// change is one undo step. The source is opened again with the new settings (filters,
/// layout and its place in the scenes stay).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SetSourceSettings {
    /// The source's id.
    pub source: u32,
    /// The keys to change.
    pub settings: BTreeMap<String, serde_json::Value>,
    /// Calls with the same non-zero gesture and edit kind that follow each other are
    /// one undo step (one drag, protocol 1.100, ADR-0164 decision 2); 0, the default,
    /// is a step of its own. A gesture never refuses a call.
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub gesture: u64,
}

/// `source.get_settings`' answer: every stored setting of the source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SourceSettingsInfo {
    /// The source's id.
    pub source: u32,
    /// Its settings.
    pub settings: BTreeMap<String, serde_json::Value>,
}

/// `source.set_sync_offset` (protocol 1.8).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SetSourceSyncOffset {
    /// The source's id.
    pub source: u32,
    /// Milliseconds, `-200..=200`: positive delays the sound, negative advances it.
    pub offset_ms: i32,
}

/// `item.add` (protocol 1.6): a source the collection has, placed on top of the
/// program scene.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct AddItem {
    /// The source's id (`scene.list` lists every source).
    pub source: u32,
    /// The scene it is placed in (protocol 1.9); absent: the program scene.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scene: Option<u32>,
}

/// `source.set_active` (protocol 1.33): keep the device open, or release it.
/// Hiding a source does not release it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SetSourceActive {
    /// The source's id.
    pub source: u32,
    /// Open while a scene that places it is on air or in preview.
    pub active: bool,
}

/// How the Library groups a built-in look (protocol 1.34, ADR-0075).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum LookGroup {
    /// Colour grading.
    Color,
    /// Blur, sharpen, keying.
    Effect,
    /// The shape and border of the picture.
    Shape,
    /// A group this decoder does not know. A client treats it like any other group
    /// it cannot name.
    #[serde(other)]
    Other,
}

/// One built-in look, as `look.list` returns it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct LookInfo {
    /// Stable id, `builtin:<slug>`.
    pub id: String,
    /// Name for lists.
    pub name: String,
    /// Its group.
    pub group: LookGroup,
}

/// `look.list`'s answer (protocol 1.34): the built-in looks, in Library order.
/// There are no user-saved looks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct LookList {
    /// One row per built-in look.
    pub looks: Vec<LookInfo>,
}

/// `look.apply` (protocol 1.34, ADR-0075): copy a built-in look onto a source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ApplyLook {
    /// The source's id.
    pub source: u32,
    /// The look's id (`look.list`).
    pub look: String,
    /// The placement whose style the look sets (protocol 1.165, ADR-0189): an item
    /// placing `source` in the scene being edited or the canvas's global scene. Absent:
    /// the source's first item there, as before. The filters go to the source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<u32>,
}

/// `source.add_sample` (protocol 1.34, ADR-0075): a built-in sample picture.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct AddSample {
    /// The sample's id.
    pub sample: String,
}

/// `item.set_box` (protocol 1.34): the picture's box on the canvas the studio shows.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SetItemBox {
    /// The source's id. The box is the one on the scene being edited.
    pub source: u32,
    /// The placement whose box changes (protocol 1.165, ADR-0189): an item placing
    /// `source` in the scene being edited or the canvas's global scene. Absent: the
    /// source's first item there, as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<u32>,
    /// Top-left corner, in canvas pixels.
    pub position: [f32; 2],
    /// Width and height, in canvas pixels. Zero, or a value that is not finite, is
    /// refused.
    pub size: [f32; 2],
    /// Boxes with the same number other than 0 that follow each other are one undo
    /// step (one drag). 0, the default, is a step of its own.
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub gesture: u64,
    /// The caller's number for this request, echoed in the answer. 0 when the caller
    /// does not track one.
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub seq: u64,
    /// The canvas whose layout changes: `"main"` (the default) or `"vertical"`, the
    /// vertical canvas's own layout (protocol 1.44, ADR-0093 decision 4).
    #[serde(default, skip_serializing_if = "is_main")]
    pub canvas: OutputCanvas,
    /// The scene whose item of `source` is placed (protocol 1.164); absent: the scene
    /// being edited.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scene: Option<u32>,
}

/// `item.set_box`'s answer: the request's `seq`, and that the box is the source's now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct BoxPlaced {
    /// The request's `seq`.
    pub seq: u64,
    /// The box was taken (changed, or it was already that box).
    pub ok: bool,
}

#[allow(clippy::trivially_copy_pass_by_ref)] // serde passes a reference.
fn is_main(c: &OutputCanvas) -> bool {
    *c == OutputCanvas::Main
}

#[allow(clippy::trivially_copy_pass_by_ref)] // serde passes a reference.
fn is_zero_u64(v: &u64) -> bool {
    *v == 0
}

/// `global.add` (protocol 1.10, ADR-0065).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct AddGlobal {
    /// The source's id.
    pub source: u32,
}

/// `global.remove` (protocol 1.10, ADR-0065).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct RemoveGlobal {
    /// The source's id.
    pub source: u32,
    /// Move it into the program scene (in studio mode the preview scene) instead of
    /// removing it.
    #[serde(default)]
    pub keep: bool,
}

/// `canvas.set_preview` (protocol 1.9, ADR-0061): a scene enters studio mode with it in
/// preview, or changes the preview scene; `null` leaves studio mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SetPreview {
    /// The preview scene's id, or `null`.
    pub scene: Option<u32>,
}

/// `calibration.run` (protocol 1.55, ADR-0087 decision 4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CalibrationRun {
    /// The recording profile whose plan is measured (`output.profiles`).
    pub profile: String,
    /// The canvas; the main one when absent or `null`. `all` is `invalid_params`:
    /// one canvas per run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub canvas: Option<OutputTarget>,
}

/// `record.start`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RecordStart {
    /// A recording profile's id (`output.profiles`). The file goes into its folder.
    pub profile: String,
    /// The canvas to record; the main one when absent or `null` (protocol 1.29);
    /// `all` records every canvas, main first (protocol 1.42).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub canvas: Option<OutputTarget>,
    /// Write the separate files of the marked sources (protocol 1.46, ADR-0086); only
    /// the main canvas's recording has them. Absent or `null` follows Settings,
    /// Recording, Separate files (`separate_files.enabled`, ADR-0164 decision 3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iso: Option<bool>,
    /// The caller accepts a `heavy` plan (protocol 1.54, ADR-0087 decision 6). Absent
    /// or `null` is `false`; with this or `on_hardware_limit` set, the start gate may
    /// refuse the start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acknowledge_heavy: Option<bool>,
    /// What to do with separate video files past their encoder's capacity (protocol
    /// 1.54). Absent or `null` uses the profile's `recording.iso.on_hardware_limit`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_hardware_limit: Option<HardwareLimitPolicy>,
}

impl RecordStart {
    /// A start of `profile` on the main canvas, every other field absent.
    pub fn new(profile: impl Into<String>) -> Self {
        Self {
            profile: profile.into(),
            canvas: None,
            iso: None,
            acknowledge_heavy: None,
            on_hardware_limit: None,
        }
    }
}

/// `record.start`'s `on_hardware_limit` (protocol 1.54, ADR-0087 decision 5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum HardwareLimitPolicy {
    /// Refuse the start and say which files do not fit.
    Ask,
    /// Start without the files that do not fit.
    Skip,
    /// Encode the files that do not fit on the CPU (refused until the CPU encoder for
    /// separate files exists, ADR-0119 step (c)).
    Cpu,
}

/// `record.stop`, `stream.start` and `stream.stop`: one canvas (protocol 1.29) or every
/// canvas the studio runs, main first (`all`, protocol 1.42); also `record.pause`,
/// `record.resume` and `record.pause_toggle` (protocol 1.61). Unknown fields are
/// ignored.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct OnCanvases {
    /// The canvases; the main one when absent or `null`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub canvas: Option<OutputTarget>,
}

impl OnCanvases {
    /// The canvases asked for, the main one by default.
    pub fn target(self) -> OutputTarget {
        self.canvas.unwrap_or_default()
    }
}

/// `stream.destinations` (protocol 1.74, ADR-0127 decision 16): one canvas's
/// destinations, or both canvases' when `canvas` is absent.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct DestinationsOf {
    /// The canvas; both when absent or `null`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub canvas: Option<OutputCanvas>,
}

/// `stream.destination.start` and `stream.destination.stop` (protocol 1.74).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct DestinationRef {
    /// The destination's id (`stream.destinations`).
    pub id: u32,
}

/// `stream.destination.set_enabled` (protocol 1.74).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SetDestinationEnabled {
    /// The destination's id.
    pub id: u32,
    /// Go live sends to it.
    pub enabled: bool,
}

/// `output.set_with_vertical` (protocol 1.42, ADR-0111 decision 4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SetWithVertical {
    /// Recording or stream.
    pub kind: OutputKind,
    /// Record or Go live also act on the vertical output.
    pub on: bool,
}

/// `stream.hold` and `stream.hold_toggle` (protocol 1.64, ADR-0124 decisions 12 and
/// 13): the canvases as in [`OnCanvases`] and the picture sent while held (a scene
/// and its sound from protocol 1.67). Unknown
/// fields are ignored; an unknown `picture` is `invalid_params`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct StreamHold {
    /// The canvases; the main one when absent or `null`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub canvas: Option<OutputTarget>,
    /// What the stream sends while held; the stream settings' `hold_picture` when
    /// absent or `null`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picture: Option<HoldPicture>,
    /// With `picture: "scene"`: the scene shown (protocol 1.67); the stream settings'
    /// `hold_scene` when absent or `null`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scene: Option<u32>,
    /// With `picture: "scene"`: the sound sent (protocol 1.67); the stream settings'
    /// `hold_sound` when absent or `null`. With `freeze` or `black` it is
    /// `invalid_params`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sound: Option<HoldSound>,
}

impl StreamHold {
    /// The canvases asked for, the main one by default.
    pub fn target(self) -> OutputTarget {
        self.canvas.unwrap_or_default()
    }
}

/// What a held stream sends (protocol 1.64, ADR-0124 decision 13).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum HoldPicture {
    /// The program's last frame, repeated.
    #[default]
    Freeze,
    /// A black picture.
    Black,
    /// A scene of the collection, drawn live (protocol 1.67, ADR-0124 phase 2b).
    Scene,
}

/// What Cut to safe goes to (protocol 1.152, ADR-0250 decision 8).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum SafeCutTarget {
    /// The safe scene, live: the program switches to it and the stream runs with no
    /// delay until `stream.restore_delay`.
    #[default]
    Scene,
    /// A still picture (black, or the hold scene pinned as a still) and silence;
    /// `stream.safe_return` takes the stream back to the program.
    Still,
}

/// What a stream held with a scene sends for sound (protocol 1.67, ADR-0124 phase
/// 2b).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum HoldSound {
    /// Silence, as a freeze or black hold.
    #[default]
    Silence,
    /// The scene's own sources, mixed at their levels.
    Scene,
}

/// `record.status` and `stream.status`: the canvas they report (protocol 1.29). Unknown
/// fields are ignored.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct OnCanvas {
    /// The canvas; the main one when absent or `null`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub canvas: Option<OutputCanvas>,
}

impl OnCanvas {
    /// The canvas asked for, the main one by default.
    pub fn canvas(self) -> OutputCanvas {
        self.canvas.unwrap_or_default()
    }
}

/// `replay.save` (protocol 1.27).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ReplaySave {
    /// How many seconds back, 1 to the buffer's length; everything it holds when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seconds: Option<u32>,
}

/// `record.start_to_file` (`admin`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RecordStartToFile {
    /// A recording profile's id, for the encoding settings.
    pub profile: String,
    /// The file, absolute; refused with `file_exists` if it exists.
    pub path: String,
    /// The canvas to record; the main one when absent or `null` (protocol 1.29).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub canvas: Option<OutputCanvas>,
}

/// `profile.switch` and `collection.switch` (protocol 1.4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct EntryRef {
    /// The entry's id (`profile.list`, `collection.list`).
    pub id: String,
}

/// A request the control thread carries out.
#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    /// `studio.get`.
    StudioGet,
    /// `source.list`.
    SourceList,
    /// `source.targets`.
    SourceTargets(TargetsParams),
    /// `source.add`.
    SourceAdd(AddSource),
    /// `source.delete`.
    SourceDelete(SourceRef),
    /// `item.set_style` (protocol 1.3).
    ItemSetStyle(SetItemStyle),
    /// `item.set_crop` (protocol 1.5).
    ItemSetCrop(SetItemCrop),
    /// `item.flip` (protocol 1.18).
    ItemFlip(FlipItem),
    /// `item.rotate` (protocol 1.18).
    ItemRotate(RotateItem),
    /// `item.fit` (protocol 1.18).
    ItemFit(FitItem),
    /// `item.align` (protocol 1.18).
    ItemAlign(AlignItem),
    /// `item.reset_transform` (protocol 1.18).
    ItemResetTransform(ResetItemTransform),
    /// `item.set_rotation` (protocol 1.100, ADR-0166).
    ItemSetRotation(SetItemRotation),
    /// `item.set_opacity` (protocol 1.155).
    ItemSetOpacity(SetItemOpacity),
    /// `item.align_items` (protocol 1.106).
    ItemAlignItems(AlignItems),
    /// `item.distribute` (protocol 1.106).
    ItemDistribute(DistributeItems),
    /// `item.fit_text_box` (protocol 1.100).
    ItemFitTextBox(FitTextBox),
    /// `item.set_filled` (protocol 1.100).
    ItemSetFilled(SetItemFilled),
    /// `item.set_shown_region` (protocol 1.100).
    ItemSetShownRegion(SetItemShownRegion),
    /// `canvas.auto_layout` (protocol 1.44).
    CanvasAutoLayout(CanvasAutoLayout),
    /// `canvas.set_vertical_size` (protocol 1.44).
    CanvasSetVerticalSize(SetVerticalSize),
    /// `scene.list` (protocol 1.6).
    SceneList,
    /// `scene.add` (protocol 1.6).
    SceneAdd(AddScene),
    /// `scene.remove` (protocol 1.6).
    SceneRemove(SceneRef),
    /// `scene.rename` (protocol 1.6).
    SceneRename(RenameScene),
    /// `scene.set_active` (protocol 1.112, ADR-0195).
    SceneSetActive(SetSceneActive),
    /// `scene.step` (protocol 1.112, ADR-0195).
    SceneStep(StepScene),
    /// `scene.position` (protocol 1.112, ADR-0195).
    ScenePosition(ScenePosition),
    /// `group.create` (protocol 1.104, ADR-0182).
    GroupCreate(CreateGroup),
    /// `group.remove` (protocol 1.104): ungroups.
    GroupRemove(GroupRef),
    /// `group.rename` (protocol 1.104).
    GroupRename(RenameGroup),
    /// `group.list` (protocol 1.104).
    GroupList(SceneRef),
    /// `group.get` (protocol 1.111, ADR-0184).
    GroupGet(GetGroup),
    /// `group.apply` (protocol 1.111, ADR-0184): one all-or-none group edit.
    GroupApply(ApplyGroup),
    /// `scene.set_transition` (protocol 1.86).
    SceneSetTransition(SetSceneTransition),
    /// `scene.duplicate` (protocol 1.43): a copy of the scene, not on air.
    SceneDuplicate(DuplicateScene),
    /// `source.duplicate` (protocol 1.68).
    SourceDuplicate(SourceInScene),
    /// `source.reset` (protocol 1.68).
    SourceReset(ResetSource),
    /// `source.copy_attributes` (protocol 1.68).
    SourceCopyAttributes(SourceInScene),
    /// `source.attributes_clipboard` (protocol 1.68).
    SourceAttributesClipboard,
    /// `source.paste_attributes` (protocol 1.68).
    SourcePasteAttributes(PasteAttributes),
    /// `source.set_text` (protocol 1.75).
    SourceSetText(SetText),
    /// `text.fonts` (protocol 1.75).
    TextFonts,
    /// `scene.switch` (protocol 1.6).
    SceneSwitch(SwitchScene),
    /// `source.rename` (protocol 1.6).
    SourceRename(RenameSource),
    /// `source.set_volume` (protocol 1.6).
    SourceSetVolume(SetSourceVolume),
    /// `source.set_muted` (protocol 1.6).
    SourceSetMuted(SetSourceMuted),
    /// `source.set_mixer_hidden` (protocol 1.14, ADR-0080).
    SourceSetMixerHidden(SetSourceMixerHidden),
    /// `canvas.set_master_volume` (protocol 1.15, ADR-0081).
    CanvasSetMasterVolume(SetMasterVolume),
    /// `canvas.set_master_muted` (protocol 1.15, ADR-0081).
    CanvasSetMasterMuted(SetMasterMuted),
    /// The bus methods and `source.set_sends` (protocol 1.115, ADR-0097).
    Bus(BusCommand),
    /// The guest methods (protocol 1.116, ADR-0139).
    Guest(GuestCommand),
    /// The automation methods (protocol 1.129, ADR-0200).
    Automation(AutomationCommand),
    /// The voice check methods (protocol 1.142, ADR-0236).
    VoiceCheck(VoiceCheckCommand),
    /// The device send methods (protocol 1.149, ADR-0246).
    DeviceSend(DeviceSendCommand),
    /// The browser panel methods (protocol 1.174, ADR-0278).
    BrowserPanel(BrowserPanelCommand),
    /// `source.types` and `source.field_options` (protocol 1.130).
    SourceSchema(SourceSchemaCommand),
    /// `item.add` (protocol 1.6).
    ItemAdd(AddItem),
    /// `filter.types` (protocol 1.8; the `domain` parameter since 1.16, ADR-0082).
    FilterTypes(FilterTypesParams),
    /// `filter.add` (protocol 1.8).
    FilterAdd(AddFilter),
    /// `filter.add_voice_chain` (protocol 1.100).
    FilterAddVoiceChain(SourceRef),
    /// `filter.remove` (protocol 1.8).
    FilterRemove(FilterRef),
    /// `filter.move` (protocol 1.8).
    FilterMove(MoveFilter),
    /// `filter.set_enabled` (protocol 1.8).
    FilterSetEnabled(SetFilterEnabled),
    /// `filter.set_settings` (protocol 1.8).
    FilterSetSettings(SetFilterSettings),
    /// `filter.flip_live` (protocol 1.118).
    FilterFlipLive(FlipFilterLive),
    /// `source.set_sync_offset` (protocol 1.8).
    SourceSetSyncOffset(SetSourceSyncOffset),
    /// `sync.measure_start` (protocol 1.66, ADR-0126).
    SyncMeasureStart(SyncMeasureStart),
    /// `sync.measure_cancel` (protocol 1.66).
    SyncMeasureCancel(SyncMeasureCancel),
    /// `sync.devices` (protocol 1.66).
    SyncDevices,
    /// `sync.forget_device` (protocol 1.66).
    SyncForgetDevice(SyncForgetDevice),
    /// `sync.apply_to_device_sources` (protocol 1.66).
    SyncApplyToDeviceSources(SyncApplyToDeviceSources),
    /// `source.retarget` (protocol 1.13).
    SourceRetarget(RetargetSource),
    /// `source.reload` (protocol 1.13).
    SourceReload(ReloadSource),
    /// `browser.reload` (protocol 1.91, ADR-0132).
    BrowserReload(BrowserReload),
    /// `browser.run_script` (protocol 1.91, ADR-0149).
    BrowserRunScript(BrowserRunScript),
    /// `browser.forget_sign_in` (protocol 1.96, ADR-0132).
    BrowserForgetSignIn(BrowserForgetSignIn),
    /// `browser.input` (protocol 1.96, ADR-0132).
    BrowserInput(BrowserInput),
    /// `source.get_settings` (protocol 1.17).
    SourceGetSettings(GetSourceSettings),
    /// `media.play` (protocol 1.83, ADR-0108).
    MediaPlay(MediaSource),
    /// `media.pause` (protocol 1.83).
    MediaPause(MediaSource),
    /// `media.seek` (protocol 1.83).
    MediaSeek(MediaSeek),
    /// `media.restart` (protocol 1.83).
    MediaRestart(MediaSource),
    /// `media.state` (protocol 1.83).
    MediaState(MediaSource),
    /// `media.next` (protocol 1.102, ADR-0171): a slide show's next picture.
    MediaNext(MediaSource),
    /// `media.previous` (protocol 1.102, ADR-0171): a slide show's previous picture.
    MediaPrevious(MediaSource),
    /// `source.set_settings` (protocol 1.17).
    SourceSetSettings(SetSourceSettings),
    /// `source.set_companion_audio` (protocol 1.26).
    SourceSetCompanionAudio(SetCompanionAudio),
    /// `canvas.add_vertical` (protocol 1.28, ADR-0093).
    CanvasAddVertical(AddVerticalCanvas),
    /// `canvas.remove_vertical` (protocol 1.28, ADR-0093).
    CanvasRemoveVertical(Empty),
    /// `settings.recent_targets` (protocol 1.13).
    SettingsRecentTargets(TargetsParams),
    /// `settings.clear_recent_targets` (protocol 1.13).
    SettingsClearRecentTargets(TargetsParams),
    /// `item.set_visible` (protocol 1.6).
    ItemSetVisible(SetItemVisible),
    /// `item.set_locked` (protocol 1.6).
    ItemSetLocked(SetItemLocked),
    /// `item.set_show_for` (ADR-0105). Undoable. No protocol minor.
    ItemSetShowFor(SetItemShowFor),
    /// `item.set_show_style` (protocol 1.151, ADR-0252). Undoable.
    ItemSetShowStyle(SetItemShowStyle),
    /// `item.show` (ADR-0105). Live, not undoable. No protocol minor.
    ItemShow(ShowItem),
    /// `item.set_scroll` (protocol 1.94, ADR-0150). Undoable.
    ItemSetScroll(SetItemScroll),
    /// `item.scroll_pause` (protocol 1.94). Live.
    ItemScrollPause(ScrollItem),
    /// `item.scroll_resume` (protocol 1.94). Live.
    ItemScrollResume(ScrollItem),
    /// `item.scroll_restart` (protocol 1.94). Live.
    ItemScrollRestart(ScrollItem),
    /// `item.scroll_speed` (protocol 1.94). Live.
    ItemScrollSpeed(SetScrollSpeed),
    /// `scene.sources` (protocol 1.9): the source items of any scene.
    SceneSources(SceneRef),
    /// `canvas.set_preview` (protocol 1.9).
    CanvasSetPreview(SetPreview),
    /// `canvas.transition` (protocol 1.9).
    CanvasTransition(TransitionOnce),
    /// `canvas.rehearse` (protocol 1.100).
    CanvasRehearse(Rehearse),
    /// `canvas.transition_progress` (protocol 1.87, ADR-0135): a T-bar value.
    CanvasTransitionProgress(TransitionProgress),
    /// `item.remove` (protocol 1.10).
    ItemRemove(ItemRef),
    /// `item.move` (protocol 1.32).
    ItemMove(MoveItem),
    /// `scene.move` (protocol 1.33).
    SceneMove(MoveScene),
    /// `source.set_active` (protocol 1.33).
    SourceSetActive(SetSourceActive),
    /// `look.list` (protocol 1.34).
    LookList,
    /// `look.apply` (protocol 1.34).
    LookApply(ApplyLook),
    /// `source.add_sample` (protocol 1.34).
    SourceAddSample(AddSample),
    /// `item.set_box` (protocol 1.34).
    ItemSetBox(SetItemBox),
    /// `global.list` (protocol 1.10).
    GlobalList,
    /// `global.add` (protocol 1.10).
    GlobalAdd(AddGlobal),
    /// `global.remove` (protocol 1.10).
    GlobalRemove(RemoveGlobal),
    /// `edit.undo`.
    EditUndo,
    /// `edit.redo`.
    EditRedo,
    /// `edit.undo_delete` (protocol 1.100).
    EditUndoDelete,
    /// `edit.apply` (protocol 1.164, ADR-0052 decision 7): several scene edits as one
    /// undo step.
    EditApply(EditApply),
    /// `output.profiles`.
    OutputProfiles,
    /// `record.start`.
    RecordStart(RecordStart),
    /// `record.estimate` (protocol 1.53, ADR-0087).
    RecordEstimate(RecordStart),
    /// `record.start_to_file`.
    RecordStartToFile(RecordStartToFile),
    /// `record.stop`.
    RecordStop(OnCanvases),
    /// `record.pause` (protocol 1.61, ADR-0124).
    RecordPause(OnCanvases),
    /// `record.resume` (protocol 1.61, ADR-0124).
    RecordResume(OnCanvases),
    /// `record.pause_toggle` (protocol 1.61, ADR-0124).
    RecordPauseToggle(OnCanvases),
    /// `record.status`.
    RecordStatus(OnCanvas),
    /// `stream.start`.
    StreamStart(OnCanvases),
    /// `stream.stop`.
    StreamStop(OnCanvases),
    /// `stream.hold` (protocol 1.64, ADR-0124).
    StreamHold(StreamHold),
    /// `stream.resume` (protocol 1.64, ADR-0124).
    StreamResume(OnCanvases),
    /// `stream.hold_toggle` (protocol 1.64, ADR-0124).
    StreamHoldToggle(StreamHold),
    /// `stream.safe_cut` (protocol 1.152, ADR-0250).
    StreamSafeCut(OnCanvases),
    /// `stream.safe_return` (protocol 1.152, ADR-0250).
    StreamSafeReturn(OnCanvases),
    /// `stream.restore_delay` (protocol 1.152, ADR-0250).
    StreamRestoreDelay(OnCanvases),
    /// `stream.end_now` (protocol 1.152, ADR-0250).
    StreamEndNow(OnCanvases),
    /// `output.break_toggle` (protocol 1.64, ADR-0124 decision 15).
    OutputBreakToggle,
    /// `stream.status`.
    StreamStatus(OnCanvas),
    /// `stream.destinations` (protocol 1.74).
    StreamDestinations(DestinationsOf),
    /// `stream.destination.start` (protocol 1.74).
    StreamDestinationStart(DestinationRef),
    /// `stream.destination.stop` (protocol 1.74).
    StreamDestinationStop(DestinationRef),
    /// `stream.destination.set_enabled` (protocol 1.74).
    StreamDestinationSetEnabled(SetDestinationEnabled),
    /// `output.set_with_vertical` (protocol 1.42).
    OutputSetWithVertical(SetWithVertical),
    /// `replay.status` (protocol 1.27).
    ReplayStatus,
    /// `protection.status` (protocol 1.49, ADR-0090).
    ProtectionStatus,
    /// `system.info` (protocol 1.154, ADR-0262): a short description of this computer.
    SystemInfo,
    /// `permissions.status` (protocol 1.158, ADR-0141 decision 13): the OS permissions.
    PermissionsStatus,
    /// `calibration.run` (protocol 1.55, ADR-0087 decision 4): *Test this computer*.
    CalibrationRun(CalibrationRun),
    /// `calibration.cancel` (protocol 1.55).
    CalibrationCancel,
    /// `calibration.status` (protocol 1.55).
    CalibrationStatus,
    /// `source.set_monitor` (protocol 1.30).
    SourceSetMonitor(SetSourceMonitor),
    /// `monitor.status` (protocol 1.30).
    MonitorStatus,
    /// `monitor.devices` (protocol 1.30).
    MonitorDevices,
    /// `monitor.set_device` (protocol 1.30).
    MonitorSetDevice(SetMonitorDevice),
    /// `monitor.set_volume` (protocol 1.30).
    MonitorSetVolume(SetMonitorVolume),
    /// `monitor.set_solo` (protocol 1.30).
    MonitorSetSolo(SetMonitorSolo),
    /// `loudness.status` (protocol 1.47, ADR-0092).
    LoudnessStatus,
    /// `loudness.set_enabled` (protocol 1.47).
    LoudnessSetEnabled(SetLoudnessEnabled),
    /// `loudness.reset` (protocol 1.47).
    LoudnessReset,
    /// `replay.arm` (protocol 1.27).
    ReplayArm,
    /// `replay.disarm` (protocol 1.27).
    ReplayDisarm,
    /// `replay.save` (protocol 1.27).
    ReplaySave(ReplaySave),
    /// `screenshot.take` (protocol 1.120).
    ScreenshotTake,
    /// `area.get` (protocol 1.126, ADR-0204).
    AreaGet(AreaGet),
    /// `area.set` (protocol 1.126, ADR-0204).
    AreaSet(SetArea),
    /// `vcam.status` (protocol 1.12).
    VcamStatus,
    /// `vcam.start` (protocol 1.12).
    VcamStart,
    /// `vcam.stop` (protocol 1.12).
    VcamStop,
    /// `settings.get`.
    SettingsGet,
    /// `settings.set`.
    SettingsSet(SettingsPatch),
    /// `profile.list` (protocol 1.4).
    ProfileList,
    /// `profile.switch` (protocol 1.4).
    ProfileSwitch(EntryRef),
    /// `collection.list` (protocol 1.4).
    CollectionList,
    /// `collection.switch` (protocol 1.4).
    CollectionSwitch(EntryRef),
    /// `collection.set_glide` (protocol 1.35, ADR-0100).
    CollectionSetGlide(SetCollectionGlide),
    /// `collection.set_stinger_file` (protocol 1.100).
    CollectionSetStingerFile(SetStingerFile),
    /// `collection.set_transition` (protocol 1.81, ADR-0128).
    CollectionSetTransition(SetCollectionTransition),
    /// `source.set_glide` (protocol 1.35, ADR-0100).
    SourceSetGlide(SetSourceGlide),
    /// `source.set_activity` (protocol 1.95, ADR-0152).
    SourceSetActivity(SetSourceActivity),
    /// `source.get_activity` (protocol 1.95, ADR-0152).
    SourceGetActivity(SourceRef),
    /// `source.set_region` (protocol 1.41, ADR-0103).
    SourceSetRegion(SetSourceRegion),
    /// `source.set_record_separately` (protocol 1.46, ADR-0086).
    SourceSetRecordSeparately(SetRecordSeparately),
    /// `marker.add` (protocol 1.50, ADR-0089).
    MarkerAdd(MarkerAdd),
    /// `marker.remove` (protocol 1.50, ADR-0089).
    MarkerRemove(MarkerRemove),
    /// `project.export` (protocol 1.58, ADR-0089).
    ProjectExport(ProjectExport),
    /// `recording.render_cursor` (protocol 1.168, ADR-0247).
    RecordingRenderCursor(RenderCursor),
    /// `source.get_region` (protocol 1.41).
    SourceGetRegion(SourceRef),
    /// `source.set_chrome` (protocol 1.41, ADR-0104).
    SourceSetChrome(SetSourceChrome),
    /// `source.get_chrome` (protocol 1.41).
    SourceGetChrome(SourceRef),
    /// `source.fit_chrome` (protocol 1.41): places the item with the stored fill.
    SourceFitChrome(FitChrome),
    /// `source.reset_chrome` (protocol 1.41): copies insets from `work_rect`.
    /// A no-op when the adapter did not report one.
    SourceResetChrome(SourceRef),
    /// `scene.audio.get` (protocol 1.48, ADR-0091).
    SceneAudioGet(SceneRef),
    /// `scene.audio.set` (protocol 1.48).
    SceneAudioSet(SetSceneLevel),
    /// `scene.audio.own` (protocol 1.48): Own levels, copying what is heard.
    SceneAudioOwn(SceneRef),
    /// `scene.audio.shared` (protocol 1.48): Shared levels, discarding the entries.
    SceneAudioShared(SceneRef),
    /// `scene.audio.reset_source` (protocol 1.48): removes one entry.
    SceneAudioResetSource(SceneSourceRef),
    /// `events.subscribe`: answered on the control thread with the `seq` of the topics'
    /// state keys, read after the subscriber mask was set. The target never sees it.
    EventsSubscribe(Subscribe),
    /// `tokens.list`.
    TokensList,
    /// `tokens.create`.
    TokensCreate(CreateToken),
    /// `tokens.revoke`.
    TokensRevoke(TokenRef),
    /// `import.obs.scan` (protocol 1.82): the OBS collections and profiles on this
    /// computer, by name.
    ImportObsScan,
    /// `import.obs.check` (protocol 1.82): the report of an import, nothing written.
    ImportObsCheck(ObsImport),
    /// `import.obs.run` (protocol 1.82): imports as a new scene collection and output
    /// profile.
    ImportObsRun(ObsImport),
    /// `text.timer` (protocol 1.84): starts, pauses or resets a countdown or stopwatch.
    TextTimer(TextTimer),
    /// `addon.list` (protocol 1.90, ADR-0145): every add-on of the catalog.
    AddonList,
    /// `addon.install` (protocol 1.90): starts a download; progress through
    /// `addon.changed`.
    AddonInstall(AddOnRef),
    /// `addon.update` (protocol 1.100).
    AddonUpdate(AddOnRef),
    /// `addon.cancel` (protocol 1.90): stops a running install.
    AddonCancel(AddOnRef),
    /// `addon.clean` (protocol 1.90): removes versions older than the one before the
    /// catalog's.
    AddonClean(AddOnRef),
    /// `addon.remove` (protocol 1.90): removes every version.
    AddonRemove(AddOnRef),
    /// `addon.check` (protocol 1.170, ADR-0273 decision 10): fetches the language list;
    /// answers at once, the result arrives on `addon.checked`.
    AddonCheck,
}

/// Everything a client may send.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(from = "WireRequest", into = "WireRequest")]
pub enum Request {
    /// `session.hello`.
    Hello(Hello),
    /// `session.authenticate`.
    Authenticate(Authenticate),
    /// `api.describe`.
    Describe(DescribeParams),
    /// `events.unsubscribe`.
    Unsubscribe(Unsubscribe),
    /// A command for the control thread.
    Command(Command),
    /// A client-scoped UI request, outside the engine catalogue.
    Ui(crate::ui::UiRequest),
}

impl Command {
    /// What this call does (ADR-0052 decision 4): the method's effect, except that
    /// `settings.set` with a `canvas` is `live`, because it restarts the studio,
    /// which clears the undo history and re-arms the replay buffer empty. A method
    /// missing from the table counts as `destructive`.
    pub fn effect(&self) -> Effect {
        match self {
            Command::SettingsSet(p) if p.canvas.is_some() => Effect::Live,
            c => method_effect(c.method()).unwrap_or(Effect::Destructive),
        }
    }
}

impl Command {
    /// The call's parameters as on the wire (`params`), for checks that look at
    /// which scene, item, source or filter a call names (ADR-0052 decision 4).
    /// `null` for a method without parameters.
    pub fn params_json(&self) -> serde_json::Value {
        let wire = WireRequest::from(Request::Command(self.clone()));
        serde_json::to_value(wire)
            .ok()
            .and_then(|mut v| v.get_mut("params").map(serde_json::Value::take))
            .unwrap_or(serde_json::Value::Null)
    }
}

/// A method and the scope it needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct MethodInfo {
    /// `namespace.verb`.
    pub name: &'static str,
    /// The scope it needs; `null` for the handshake.
    pub scope: Option<Scope>,
    /// What it does to the studio (protocol 1.76, ADR-0052 decision 4).
    pub effect: Effect,
}

/// What a method does to the studio (protocol 1.76, ADR-0052 decision 4). A client
/// treats a missing or unknown effect as [`Effect::Destructive`]. Without the token
/// permission "Allow actions that cannot be undone", `live` and `destructive`
/// methods are refused with `not_permitted`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Effect {
    /// Reads state; changes nothing.
    Read,
    /// Undoable, or reversed by another call with nothing lost, or only adds a new
    /// file and never replaces one.
    Edit,
    /// Starts or stops what goes out: recordings, streams, the virtual camera, the
    /// replay buffer, a calibration run; switches the output profile.
    Live,
    /// Removes something outside the undo history.
    Destructive,
}

impl Effect {
    /// Whether it needs the irreversible-actions permission.
    pub fn is_irreversible(self) -> bool {
        matches!(self, Effect::Live | Effect::Destructive)
    }
}

const fn m(name: &'static str, scope: Option<Scope>, effect: Effect) -> MethodInfo {
    MethodInfo {
        name,
        scope,
        effect,
    }
}

/// The effect of a method name, `None` for an unknown method (ADR-0052 decision 4).
pub fn method_effect(name: &str) -> Option<Effect> {
    METHODS.iter().find(|i| i.name == name).map(|i| i.effect)
}

/// The scope of a method name: `None` for an unknown method, `Some(None)` for the
/// handshake.
pub fn method_scope(name: &str) -> Option<Option<Scope>> {
    METHODS.iter().find(|i| i.name == name).map(|i| i.scope)
}

/// The scope needed to subscribe to a topic: `settings.changed` carries folders, which
/// only `admin` may read; every other topic needs `read`.
pub const fn topic_scope(topic: Topic) -> Scope {
    match topic {
        Topic::SettingsChanged => Scope::Admin,
        _ => Scope::Read,
    }
}
