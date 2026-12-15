//! The window's side of the studio (ADR-0041 decision 7): state shown in the `Studio`
//! global, commands to the control thread, the meters' 30 Hz refresh while the Mixer is
//! visible, the Program panel's preview layer, recording and streaming with their
//! output settings.

use rbs_browser_ipc::control::Control;
use rbs_core::log::Area;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ai::unix_now;
use rbs_api::types::{OutputKind, OutputTarget};
use rbs_app::ai_tools::{Forward as AiForward, Tool};
use rbs_app::canvas_profile::{self, CanvasProfile, RATES};
use rbs_app::encoder_form::{Choices, EncoderForm};
use rbs_app::network_access::{self, Source};
use rbs_app::option_lists::{
    EASING, SCROLL_DIRECTIONS, SCROLL_REPEATS, SCROLL_RETURNS, SCROLL_STARTS, SWIPE_DIRECTIONS,
    TRANSITION_KINDS,
};
use rbs_app::record_profile::{
    AUDIO_KBPS, Delivery, EditorProject, Encoding, Format, MAX_MARKER_LEAD_MS, OutputSize,
    RateMode, RecordProfile, SEPARATE_FILES_SECTION, SeparateFiles, VIDEO_KBPS, VideoCodec,
    audio_fact, fit_output_size, output_choice_copy, output_size_options, recommended_video_kbps,
    vertical_recording_from_main,
};
use rbs_app::remote_control::{NetworkOptions, RemoteOptions, RemoteServer, SlotFlags};
use rbs_app::stream_key::{self, KeyStore};
use rbs_app::stream_profile::{
    self, HoldPicture, HoldSound, SRT_DEFAULT_LATENCY_MS, SRT_LATENCIES_MS, StreamProfile,
};
use rbs_app::studio_host::{
    Command, EncoderInfo, EncoderOptions, HoldNote, MainDisplay, OutputCanvas, RecordPatch,
    RecordPause, RecordingUpdate, SEPARATE_VIDEO_LIMIT, SceneList, SourceKind, SourceRow,
    SourceStatus, Stats, StreamHold, StreamRequest, StreamUpdate, StudioHost, SyncMeasurePhase,
    SyncMeasureRefusal, SyncMeasureView, Target, Update,
};
use rbs_app::user_session::{
    DEFAULT_NAME, RECORDING, RECORDING_VERTICAL, STREAM, STREAM_VERTICAL, UserSession,
};
use rbs_app::vertical_outputs::{self, VerticalFlags};
use rbs_app::{edit_history::StepInfo, host_text::text as host_text, permission_text};
use rbs_audio::LevelMeter;
use rbs_core::fault::SourceFault;
use rbs_record::Link;
use rbs_remote_settings::ai_tools::{self as ai_settings, AiToolsSettings};
use rbs_remote_settings::{self as remote_profile, Access, RemoteProfile};
use rbs_scene::activity::OnReturn;
use rbs_scene::model::{
    Border, ItemStyle, Layout, SceneId, Scroll, ScrollDirection, ScrollRepeat, ScrollStart, Shape,
    SourceId, VideoAs,
};
use rbs_sources::permissions::PermissionKind;
use rbs_transport::Secret;
use rbs_ui::fader;
use rbs_ui::meter::{self, Meter};
use rbs_ui::transform::{DragKeys, Guides, MAX_MARKS, Mark, MarkKind, SourceBox};
use rbs_user_data::EntryId;
use slint::{Model, ModelRc, SharedString, VecModel};

use crate::preview_edit::{Effect, Placed, PreviewEdit};
use crate::ui::AttributesData;
use crate::ui::{
    EncoderData, EntryRow, Globals, KindData, LookData, MarkData, MeterRow, Outputs, SampleData,
    ScaleMark, SceneData, SizeBand, SourceData, SourceSettingsData, SourceTargetData, StackData,
    StatRow, SyncMeasureData, TokenRow, WindowAreaData,
};

pub use meter_pace::METER_PERIOD;
/// The speed a source gets when Scroll is first turned on, in canvas pixels per
/// second (ADR-0150 decision 12).
const NEW_SCROLL_SPEED: f32 = 100.0;

/// Codes of `Studio.rec-state`.
pub(crate) mod activity_choice;
mod add_calls;
pub(crate) mod add_picker;
mod border_style;
pub(crate) use picker_calls::PickerView;
pub(crate) mod ai;
mod api_call;
pub(crate) mod attributes;
pub(crate) mod browser_props;
mod crop_calls;
pub(crate) mod destinations;
mod external_commands;
pub(crate) mod filters;
mod helpers;
pub(crate) use helpers::set_rows;
use helpers::*;
pub use helpers::{RangeMark, SourceFacts, active_content, stat_lines, top_problem};
mod init;
mod item_calls;
mod meter_helpers;
use meter_helpers::*;
mod levels_undo;
mod mixer_audio;
mod step_view;
mod token_copy;
mod view_state;
use step_view::step_view;
mod library_ops;
mod option_choices;
mod output_calls;
mod picker_calls;
mod scene_calls;
mod settings_choices;
use settings_choices::{SettingsChoices, source_settings_data};
mod settings_mirror;
mod slides;
pub(crate) mod source_look;
use source_look::{hidden_note, pictured, source_icon, unavailable_text};
pub(crate) mod multi_select;
mod properties_target;
mod sound_nest;
mod source_calls;
mod source_rows;
mod target_calls;
mod text_calls;
pub use library_ops::EntryWrite;
mod list_filter;
mod live_ticks;
pub(crate) mod loudness;
mod meter_pace;
mod meter_values;
mod output_push;
mod status_notes;
mod tracks;
mod updates;
pub use tracks::MAX_TRACKS;
pub(crate) mod monitor;
mod remote_ops;
mod restart;
pub(crate) mod silence;
pub(crate) mod text_props;

pub mod rec_state {
    pub const OFF: i32 = 0;
    pub const STARTING: i32 = 1;
    pub const RECORDING: i32 = 2;
    pub const STOPPING: i32 = 3;
}

/// Codes of `Studio.st-state`.
pub mod st_state {
    pub const OFF: i32 = 0;
    pub const STARTING: i32 = 1;
    pub const LIVE: i32 = 2;
    pub const ENDING: i32 = 3;
}

/// Outputs of `Studio.set-encoding`.
pub mod output {
    pub const RECORDING: i32 = 0;
    pub const STREAM: i32 = 1;
    /// The stream destination being edited, with its own settings (ADR-0127).
    pub const DESTINATION: i32 = 2;
}

/// Field codes of `Studio.set-encoding` (the `EncoderFields` component in studio.slint).
pub mod enc_field {
    pub const ENCODER: i32 = 0;
    pub const VIDEO_RATE: i32 = 1;
    pub const AUDIO_RATE: i32 = 2;
    pub const RATE_MODE: i32 = 3;
    pub const PEAK: i32 = 4;
    pub const QUALITY: i32 = 5;
    pub const PADDING: i32 = 6;
    pub const KEYFRAME: i32 = 7;
    pub const PRESET: i32 = 8;
    pub const PROFILE: i32 = 9;
    pub const B_FRAMES: i32 = 10;
    /// The video codec (H.264 or HEVC).
    pub const VIDEO_CODEC: i32 = 11;
    /// Colour delivery: 0 Video, 1 Screen.
    pub const DELIVERY: i32 = 12;
    /// Open shadows: 0 off, 1 on. Applies while Colour is Video.
    pub const OPEN_SHADOWS: i32 = 13;
}

/// The vertical canvas's picture panel (ADR-0093 decision 7).
pub const VERTICAL_PANEL: &str = rbs_ui::command::VERTICAL_PANEL;

/// Marks the box requests of the vertical picture, so the studio's answers reach its
/// editing state and not the main picture's (both number from 1).
const VERTICAL_SEQ: u64 = 1 << 62;

/// Marks the gestures the UI numbers (`Studio.gesture-serial`: a dragged field or the
/// rotation slider) and the window's (ADR-0164), so no other drag number meets them.
const UI_GESTURE: u64 = rbs_app::studio_host::WINDOW_GESTURE | 1 << 61;

/// The undo gesture of a UI drag number: 0 (or less) is none and never joins a step.
/// A film's play range for Properties: start and end in ms, the end -1 for the end of the file.
fn media_range(media: Option<&crate::studio_host::MediaSettings>) -> (i32, i32) {
    let ms = |v: i64| i32::try_from(v).unwrap_or(i32::MAX);
    (
        media.map_or(0, |m| ms(m.start_ms)),
        media.and_then(|m| m.end_ms).map_or(-1, ms),
    )
}

fn ui_gesture(gesture: i32) -> u64 {
    if gesture > 0 {
        UI_GESTURE | gesture as u64
    } else {
        0
    }
}

/// Each picture panel's state, with the codes of [`preview_state`].
#[derive(Clone, Copy)]
pub struct PictureStates {
    /// The scene on air (Program, or Preview without studio mode).
    pub program: i32,
    /// The preview scene (studio mode).
    pub scene: i32,
    /// The vertical canvas.
    pub vertical: i32,
}

/// Codes of `Studio.preview-state`.
pub mod preview_state {
    pub const SHOWN: i32 = 0;
    pub const STARTING: i32 = 1;
    pub const NO_PLATFORM: i32 = 2;
    pub const NO_SESSION: i32 = 3;
    pub const OTHER_WINDOW: i32 = 4;
    pub const STOPPED: i32 = 5;
    /// No vertical canvas exists (the Vertical panel only).
    pub const NO_CANVAS: i32 = 7;
    /// The vertical canvas's picture did not start (the Vertical panel only).
    pub const FAILED: i32 = 8;
}

struct MeterSlot {
    source: SourceId,
    level: Arc<LevelMeter>,
    ballistics: Meter,
    /// Snapped bar last written for this source, so a tick compares floats and
    /// leaves the row alone when they match.
    shown: Option<MeterSnap>,
    /// Readout last written, so an unchanged accessible value is not formatted again.
    readout: Option<meter::AccessibleLevel>,
}

/// A vertical canvas output as the frame's Record and Go live menus show it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerticalOut {
    Off,
    /// Asked to start; the host has not answered.
    Starting,
    On,
    /// Asked to stop or end; the host has not answered.
    Ending,
}

impl VerticalOut {
    /// It runs or is about to change: its settings and the output profile wait.
    pub fn busy(self) -> bool {
        self != VerticalOut::Off
    }

    /// It runs or starts: the menu offers to stop it, and the 9:16 badge shows.
    pub fn on(self) -> bool {
        matches!(self, VerticalOut::Starting | VerticalOut::On)
    }
}

/// What a vertical output's chip shows (ADR-0111 decision 6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChipState {
    Starting,
    /// A stream that started and has not reached its server yet.
    Connecting,
    /// Recording, or live.
    Running,
    Ending,
}

impl ChipState {
    /// The code `Shell.vertical-*-state` takes: 1 starting, 2 connecting, 3 running,
    /// 4 ending (0: no chip).
    pub fn code(self) -> i32 {
        match self {
            ChipState::Starting => 1,
            ChipState::Connecting => 2,
            ChipState::Running => 3,
            ChipState::Ending => 4,
        }
    }
}

/// A running vertical output, as its chip beside Record or Go live shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VerticalChip {
    pub state: ChipState,
    /// Since it started; `None` until the host said so.
    pub elapsed: Option<Duration>,
}

impl VerticalChip {
    /// The elapsed time as the live indicator writes it (`0:01:05`).
    pub fn time_text(&self) -> String {
        let s = self.elapsed.unwrap_or_default().as_secs();
        format!("{}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
    }
}

/// Why "Go live vertical" cannot start without a server (the toast adds "Vertical canvas: ").
const VERTICAL_SETUP: &str = "Set up the vertical stream in Settings, Stream.";

/// A vertical output's problem as a toast says it.
fn vertical_why(why: &str) -> String {
    format!("Vertical canvas: {why}")
}

/// What the window knows of the studio.
pub struct StudioUi {
    pub host: Option<StudioHost>,
    /// The OS permission statuses as the host last sent them, and the kind whose
    /// prompt shows (ADR-0141); Settings › Permissions reads them.
    pub permissions: (
        Vec<(
            rbs_sources::permissions::PermissionKind,
            rbs_sources::permissions::PermissionInfo,
        )>,
        Option<rbs_sources::permissions::PermissionKind>,
    ),
    /// Counts the statuses the host sent, so the first-run page knows an answer is
    /// newer than its request.
    pub permissions_serial: u64,
    /// Every add-on as the host last reported it (ADR-0145); Settings › Add-ons reads
    /// it. Empty until the page was first shown.
    pub add_ons: Vec<rbs_api::types::AddOnInfo>,
    /// Set when the host asks to show an add-on in Settings › Add-ons (Add Source ›
    /// Browser without its engine, ADR-0145 decision 8); the shell takes it.
    pub open_add_on: Option<String>,
    /// 0 starting, 1 running, 2 failed.
    pub state: i32,
    pub failure: String,
    rows: Vec<SourceRow>,
    sources: Rc<VecModel<SourceData>>,
    /// The scenes and sources as the host last sent them (ADR-0059).
    scene_list: Option<SceneList>,
    /// The list filters of the collection in use (ADR-0195) and the collection they
    /// were read for.
    filters: rbs_user_data::PanelFilters,
    filters_for: Option<EntryId>,
    scenes: Rc<VecModel<SceneData>>,
    /// The sources of other scenes the scene on air does not have (Add source).
    existing: Vec<(SourceId, String, Option<SourceKind>)>,
    /// The open Add source picker (ADR-0094 B1) and whether the dialog must be redrawn.
    pub(super) add_picker: Option<add_picker::AddPicker>,
    picker_dirty: bool,
    /// The font the font picker marks as current, and the ticket of the
    /// `text.fonts` question it waits on.
    font: (String, Option<u64>),
    /// The Library's looks (set once) and sample pictures (made when the panel first
    /// shows, ADR-0075).
    library: init::LibraryUi,
    /// The selected source's id (-1 none). The Sources rows follow this.
    pub selected: i32,
    /// What the attribute clipboard holds (ADR-0133): Paste attributes is offered only
    /// while it holds something. Follows the host, so a copy made through the control
    /// API counts too.
    pub attributes_clipboard: Option<rbs_api::types::AttributesClipboard>,
    /// The Filters tab's selection and the drag in progress (ADR-0062).
    filter_ui: filters::FilterUi,
    /// The pictures whose sound rows are open in the Sources list (ADR-0173).
    nest: sound_nest::Open,
    /// Several sources selected in the Sources list (ADR pending; see multi_select).
    pub picked: multi_select::Picked,
    /// What Properties shows: the source it last showed, or a whole group (ADR-0184).
    props_target: properties_target::PropsTarget,
    /// The play state of each media source and the time left on each Show cue.
    live: live_ticks::LiveTicks,
    /// An Add source is on its way: the next new source is selected.
    adding: bool,
    /// The source just added is a plain frame: Properties opens on its border.
    reveal_shape: bool,
    /// Taken by [`Self::apply`] when a plain frame was selected.
    focus_shape: Option<i32>,
    /// Taken by [`Self::apply`] when a text source was just added: Properties opens
    /// on its Text tab (ADR-0129 decision 13).
    focus_text: Option<i32>,
    /// The stored settings of each text source in the rows, by id: the Text tab's.
    text_settings: std::collections::BTreeMap<i32, rbs_scene::model::Settings>,
    /// Taken by [`Self::apply`] when a browser page was just added: Properties opens
    /// on its Page tab.
    focus_browser: Option<i32>,
    /// The stored settings of each browser source in the rows, by id, and how it
    /// runs: the Page tab's (ADR-0109, ADR-0132, ADR-0149).
    browser_rows: std::collections::BTreeMap<i32, (rbs_scene::model::Settings, browser_props::Run)>,
    /// A file page whose Page tab shows Web address until an address is typed.
    browser_web: Option<i32>,
    /// The script the Page tab last saved, so Run now right after the field saved it
    /// as it lost focus does not save it twice.
    script_sent: Option<(i32, String)>,
    /// Moving and resizing on the picture panel (ADR-0048).
    edit: PreviewEdit,
    /// The selection as marks, panel coordinates; and as the toolkit draws them.
    mark_buf: Vec<Mark>,
    marks: Rc<VecModel<MarkData>>,
    /// The same on the vertical canvas's picture (ADR-0093 decision 4). Its requests
    /// carry [`VERTICAL_SEQ`] so their answers find it.
    vedit: PreviewEdit,
    /// The canvas Properties edits: the vertical one after a source is picked on the
    /// Vertical panel or with its switch (ADR-0093 decision 4).
    props_on: OutputCanvas,
    /// The last scroll of each source turned off in Properties, so turning Scroll on
    /// again brings it back (like a text effect kept while off).
    scroll_kept: std::collections::HashMap<i32, Scroll>,
    /// The vertical picture shows in the main window.
    vertical_shown: bool,
    vmark_buf: Vec<Mark>,
    vertical_marks: Rc<VecModel<MarkData>>,
    kind_list: Vec<SourceKind>,
    kinds: Rc<VecModel<KindData>>,
    /// The Source tab's list (ADR-0077): what the selected source's kind can capture,
    /// filtered by the search field, the source's current target first.
    source_targets: Rc<VecModel<SourceTargetData>>,
    source_target_list: Vec<Target>,
    /// The pictures of the Source tab's targets by (adapter, target), kept only while
    /// the list shows them; dropped when it is listed again (ADR-0077).
    source_pictures: std::collections::HashMap<(String, String), slint::Image>,
    /// The Source settings window's content (ADR-0077): empty until the host answers,
    /// then one entry; and what its choices mean.
    source_settings: Rc<VecModel<SourceSettingsData>>,
    source_settings_view: Option<SettingsChoices>,
    /// The Measure sync offset window's content (ADR-0126 step 6): one row while open.
    sync_measure: Rc<VecModel<SyncMeasureData>>,
    /// The Paste attributes or Reset source window's content (ADR-0133).
    attributes: Rc<VecModel<AttributesData>>,
    /// Its checks while it is open.
    attributes_dialog: Option<attributes::Dialog>,
    /// The non-live groups chosen in the last paste of this session.
    attributes_remembered: Option<Vec<rbs_scene::AttributeGroup>>,
    /// The source the list is for, and what the search field holds.
    source_targets_for: Option<SourceId>,
    source_query: String,
    slots: Vec<MeterSlot>,
    /// The master and track strips (ADR-0081, ADR-0170 decision 9).
    strips: tracks::Strips,
    /// What the Mixer shows or hides, for its menus (ADR-0080): the heard sources.
    heard: Vec<HeardFact>,
    /// The heard sources' names by id, for the monitor's solo line.
    heard_names: Vec<(u32, String)>,
    /// The program scene's sound sources, for the silent output question.
    mics: Vec<silence::MicFact>,
    /// Ask before a silent recording or stream (`app.toml` `warn_silent`); the shell
    /// keeps it in step.
    pub warn_silent: bool,
    /// The press that starts the recording (`[0]`) or stream (`[1]`) already checked
    /// for silence: its start shows no notice. A start without it (a control API
    /// client, a global shortcut) says in a notice that no microphone is heard.
    pub silence_checked: [bool; 2],
    /// The monitor output (ADR-0097): the Mixer's row and Settings › Audio.
    pub monitor: monitor::MonitorUi,
    /// The loudness meter (ADR-0092): the Master strip and Settings › Audio.
    loudness: loudness::LoudnessUi,
    meters: Rc<VecModel<MeterRow>>,
    /// The Mixer rows' accessible values and the source id to row index.
    meter_values: meter_values::MeterValues,
    /// Sources hidden from the Mixer (ADR-0080): names only, no meter slot.
    hidden_meters: Rc<VecModel<MeterRow>>,
    /// The Stats panel's lines ([`stat_lines`]).
    stats: Rc<VecModel<StatRow>>,
    /// The running take's problems and Settings' switch for their strip (ADR-0237).
    pub(crate) problems: ProblemState,
    scale: Rc<VecModel<ScaleMark>>,
    meter_start: Instant,
    /// The meter ticks counted and their pace.
    meter_pace: meter_pace::MeterPace,
    /// The preview endpoint arrived; the platform has a preview.
    pub preview_offered: bool,
    /// The preview layer could not be made in this session.
    pub preview_failed: bool,
    /// The layer exists.
    pub preview_ready: bool,
    /// Studio mode (ADR-0061): the canvas has a preview scene.
    pub studio_mode: bool,
    /// How often a held T-bar ended other than by going to 0 (ADR-0135): each change
    /// puts the rail's T-bar back to 0.
    tbar_resets: i32,
    /// Collection glide defaults (ADR-0100).
    glide: rbs_scene::CollectionGlide,
    /// The collection's transition (ADR-0128).
    transition: rbs_scene::CollectionTransition,
    /// The stinger as its options show it (ADR-0140 decision 10).
    stinger: StingerView,
    /// The preview scene's picture layer exists (studio mode).
    pub scene_preview_ready: bool,
    /// The preview scene's picture layer could not be made in this session.
    pub scene_preview_failed: bool,
    /// The vertical canvas the host runs, if any (ADR-0093).
    pub vertical: Option<rbs_app::studio_host::VerticalState>,
    /// The host has said once whether a vertical canvas runs. Its first word is the
    /// state at start (a saved canvas that runs again), not an Add, so it opens no panel.
    vertical_known: bool,
    /// The vertical canvas's picture layer exists (ADR-0093).
    pub vertical_preview_ready: bool,
    /// The vertical canvas's picture layer could not be made in this session.
    pub vertical_preview_failed: bool,
    /// The studio could not make the vertical canvas's picture; asked again only after
    /// its panel was hidden and shown.
    pub vertical_picture_failed: bool,
    pub deleted: String,
    /// The toast's source was only removed from one scene (ADR-0065).
    pub deleted_from_scene: bool,
    /// The undo toasts' countdowns and the Shared levels toast.
    levels_undo: levels_undo::LevelsUndo,
    /// Settings › Global sources (ADR-0065): the kind picked (an index into
    /// [`Self::kind_codes`], -1 none), its devices and the collection's sources of that
    /// kind that are not global, in the Source field's order.
    pub global_kind: i32,
    global_targets: Vec<Target>,
    global_existing: Vec<SourceId>,
    pub global_option: i32,
    /// What Undo and Redo would apply now (the studio's undo history).
    pub next_undo: Option<StepInfo>,
    pub next_redo: Option<StepInfo>,
    /// [`rec_state`].
    pub rec_state: i32,
    /// The running recording's file and when it started.
    pub rec_file: Option<(PathBuf, Instant)>,
    /// The last recording's outcome, or why one did not start.
    pub rec_note: String,
    /// The note is a problem (shown as an error).
    pub rec_note_bad: bool,
    /// The status bar's notes and their expiry clocks (ADR-0254).
    pub(crate) status: std::cell::RefCell<rbs_ui::status_bar::StatusItems>,
    /// Why this system cannot record (`None`: it can).
    pub cannot_record: Option<String>,
    encoders: Vec<EncoderInfo>,
    /// Video encoders have been probed. Until then the list is empty and recording
    /// is not reported as unavailable.
    pub encoders_ready: bool,
    /// The output settings and where they are saved.
    pub profile: RecordProfile,
    config: PathBuf,
    /// The output profile and scene collection in use, and their writer (ADR-0051).
    pub user: UserSession,
    /// Why the settings could not be saved or loaded.
    pub profile_note: String,
    /// The folder field shows this; it changes only on load and on Return (typing is
    /// never overwritten by a sync).
    pub folder_serial: u64,
    /// The canvas (Settings, Video), as saved; the studio runs it once started.
    pub canvas: CanvasProfile,
    /// The main display's framebuffer and OS scale, when known.
    display: Option<MainDisplay>,
    /// A canvas change was sent; the studio restarts.
    canvas_restarting: bool,
    /// Why the canvas could not be saved, loaded or changed.
    canvas_note: String,
    /// Remote control settings (Settings, Remote control), as saved.
    remote: RemoteProfile,
    /// The control API server while remote control is on and running; `None` otherwise,
    /// so nothing of it exists while off (ADR-0013).
    remote_server: Option<RemoteServer>,
    /// Why remote control is not running although on.
    remote_failure: Option<String>,
    /// A problem with a token or the settings file.
    remote_note: String,
    /// The port field shows `remote_port_text`; bumped when Rust sets it.
    remote_port_serial: u64,
    remote_port_text: String,
    /// A token just made, and its name: shown once, until dismissed.
    new_token: Option<(String, rbs_api::Token)>,
    /// The token revoked last and where it was: "Undo" puts it back (U4).
    revoked: Option<(usize, rbs_api::TokenEntry)>,
    tokens: Rc<VecModel<TokenRow>>,
    token_copy: token_copy::TokenCopy,
    /// Network access while it runs: what clients check (ADR-0046).
    network: Option<NetworkShown>,
    /// Why other computers cannot connect although network access is on.
    network_failure: Option<String>,
    /// AI tools settings (Settings, AI tools; ADR-0134), as saved.
    ai: AiToolsSettings,
    /// AI tools are started.
    ai_started: bool,
    /// Why AI tools are not started although asked (Start failed, the studio stopped).
    ai_failure: Option<String>,
    /// Something to say once on the page (a renamed token, a replaced token file).
    ai_note: String,
    /// The AI tool the connection line is made for.
    ai_tool: Tool,
    /// The flags of the token slot, shared with `tokens.*` on the control thread.
    slot_flags: Arc<SlotFlags>,
    /// Recent actions and connected AI tools, fed from the server's audit.
    pub ai_forward: Arc<AiForward>,
    /// A problem with a network access change (own files, new key, busy settings).
    network_note: String,
    /// The stream's settings (Settings, Stream), as saved.
    pub stream: StreamProfile,
    /// A problem with the stream settings, the key or their file.
    stream_note: String,
    /// The server field shows the saved server; bumped when Rust sets it.
    server_serial: u64,
    /// The server field's text while it is changed and not confirmed yet.
    server_draft: Option<String>,
    /// Bumped when a key was saved or removed: the key field is emptied.
    key_serial: u64,
    /// The key field's hint: where keys are kept.
    key_hint: String,
    /// [`st_state`].
    pub st_state: i32,
    /// The file being recorded has no picture. Set when recording starts.
    rec_file_audio: bool,
    /// The sources the running recording writes as files of their own (ADR-0086).
    rec_separate: Vec<String>,
    /// Markers (ADR-0089 decision 10): the running main recording's manual markers,
    /// whether its marker controls show (it writes an editor project, or has a
    /// marker), and the notice of the marker just added with what its Undo removes.
    rec_markers: u32,
    rec_markers_shown: bool,
    /// Pause (ADR-0124): each running recording's pause state (main, vertical) as the
    /// studio last sent it, and when it came (a pause began then, or the recorded
    /// time moves on from there). `None`: never paused since it started.
    rec_pause: [Option<(RecordPause, Instant)>; 2],
    /// Hold (ADR-0124): each live stream's hold state (main, vertical) as the studio
    /// last sent it, and when the hold began. `None`: never held since it started.
    st_hold: [Option<(StreamHold, Instant)>; 2],
    view: view_state::ViewState,
    /// The scenes a stream of each canvas (main, vertical) may hold with, by id and
    /// name, for Settings › Stream › Hold scene (ADR-0124 phase 2b).
    hold_scenes: [Vec<(SceneId, String)>; 2],
    pub marker_note: String,
    marker_undo: Vec<(OutputCanvas, u32)>,
    marker_serial: u32,
    /// The sources marked to record separately, by name, for Settings › Recording.
    separate_names: String,
    /// What they write, for Settings › Recording: "1 video · 1 image · 1 sound".
    separate_counts: String,
    /// How many video files they would write (before the limit).
    separate_videos: usize,
    /// The output profile's Separate files settings (ADR-0086 decision 4).
    pub separate_files: SeparateFiles,
    /// The vertical canvas's recording and stream (ADR-0093 decision 6): the frame's
    /// Record and Go live menus start and stop them, and an output profile switch
    /// waits for them as for the main ones.
    pub vertical_rec: VerticalOut,
    pub vertical_st: VerticalOut,
    /// When the vertical recording and stream started (ADR-0111 chips), and whether
    /// the vertical stream is connected.
    vertical_rec_since: Option<Instant>,
    vertical_st_since: Option<Instant>,
    vertical_st_connected: bool,
    /// The canvas whose settings the Recording and Stream sections show and change
    /// (ADR-0093 decision 6); the main one while there is no vertical canvas.
    settings_canvas: OutputCanvas,
    /// The vertical canvas's recording settings as saved (`recording-vertical`);
    /// `None`: it uses `profile` until its first change.
    vertical_profile: Option<RecordProfile>,
    /// The vertical canvas's stream settings as saved (`stream-vertical`); `None`:
    /// none saved, so the vertical stream has no server.
    vertical_stream: Option<StreamProfile>,
    /// The stream destinations as saved (`stream-destinations`, ADR-0127); none extra
    /// when the section is absent, does not load or was written by a newer RBS.
    destinations: rbs_app::stream_destinations::Destinations,
    /// Why the saved destinations are not used, if they are not.
    destinations_note: String,
    /// The Destinations card's editor, while open (ADR-0127 decision 17).
    dest_editor: Option<destinations::Editor>,
    /// A removal or a fill of a first slot waiting for its key to be deleted.
    dest_pending: Option<destinations::Pending>,
    /// Bumped when Rust sets the editor's text fields.
    dest_serial: u32,
    /// The main canvas's running destinations, each with when it arrived (the live
    /// chip's list, ADR-0127 decision 17).
    live_dests: Vec<(rbs_api::types::LiveDestination, Instant)>,
    /// Whether Record and Go live also act on the vertical outputs (ADR-0111).
    pub vertical_flags: VerticalFlags,
    /// What the Stream section shows for a vertical stream not saved yet.
    no_stream: StreamProfile,
    /// The running stream's server host and when it went live.
    st_live: Option<(String, Instant)>,
    /// The stream's connection, as reported last.
    st_link: Link,
    /// The last stream's outcome, or why one did not start; `st_bad` marks a problem.
    st_note: String,
    st_bad: bool,
    /// `st_note` asks for a missing setting (server, key): hidden once it is set.
    st_setup_note: bool,
    /// Saved keys survive a restart (else `key_saved` is reset when a profile loads).
    keys_persistent: bool,
    /// Where stream keys are kept ("the macOS Keychain"), for Import from OBS.
    pub key_place: &'static str,
    /// The Output profile menu's entries.
    profile_rows: Rc<VecModel<EntryRow>>,
    /// The Scene collection menu's entries.
    collection_rows: Rc<VecModel<EntryRow>>,
    /// The number of the last [`Command::SwitchCollection`].
    switch_seq: u64,
    /// A scene collection switch the studio has not answered yet.
    switching: Option<Switching>,
    /// What a profile or collection switch still waits for before it is answered.
    wait: SwitchWait,
    /// Shared Slint models for the global-source picker, attached once per window.
    global_models: target_calls::GlobalSourceModels,
}

/// What a profile or collection switch waits for.
#[derive(Default)]
struct SwitchWait {
    /// The writer thread reads a profile or collection for a switch
    /// ([`library_ops::EntryWrite`]): another switch waits for it.
    loading: bool,
    /// The `seq` of a control API switch ([`Update::SwitchRequested`]) to answer with
    /// the next [`Command::SetLibrary`] sent while no switch loads or runs.
    api: Option<u64>,
}

/// A scene collection the studio is asked to run.
struct Switching {
    seq: u64,
    id: EntryId,
    name: String,
    /// The collection to delete once the switch is done (deleting the one in use).
    delete_after: Option<EntryId>,
    /// After a successful switch and delete of the last collection, rename the
    /// replacement to [`DEFAULT_NAME`] once that name is free.
    prefer_default_name: bool,
}

/// What the Remote control section shows while other computers can connect.
struct NetworkShown {
    key_pin: String,
    fingerprint: String,
    /// Where the certificate came from, and whether it was just renewed.
    note: String,
    /// The name other computers may use, worked out once when the server started.
    host: Option<String>,
}

/// The remote control settings are locked by another program.
struct Busy;

impl StudioUi {
    /// Gives a window's `Studio` global the shared models (once per window).
    pub fn attach_models(&self, g: &Globals<'_>) {
        g.sources.set_sources(ModelRc::from(self.sources.clone()));
        g.sources.set_group_props(self.props_target.model());
        g.set_scenes(ModelRc::from(self.scenes.clone()));
        g.sources
            .set_library_looks(ModelRc::from(self.library.looks.clone()));
        g.sources
            .set_library_look_names(ModelRc::new(VecModel::from(library_look_names())));
        g.sources
            .set_library_samples(ModelRc::from(self.library.samples.clone()));
        self.attach_marks(g);
        g.sources.set_kinds(ModelRc::from(self.kinds.clone()));
        g.sources
            .set_source_targets(ModelRc::from(self.source_targets.clone()));
        g.sources
            .set_source_settings(ModelRc::from(self.source_settings.clone()));
        g.sources
            .set_sync_measure(ModelRc::from(self.sync_measure.clone()));
        g.sources
            .set_attributes(ModelRc::from(self.attributes.clone()));
        self.global_models.attach(g);
        g.set_rc_default_port(remote_profile::DEFAULT_PORT.to_string().into());
        g.set_rc_accesses(strings(Access::ALL.iter().map(|a| a.label().to_owned())));
        g.set_rc_access_hints(strings(Access::ALL.iter().map(|a| a.hint().to_owned())));
        if let Some(m) = &g.mixer {
            m.set_meters(ModelRc::from(self.meters.clone()));
            m.set_hidden_meters(ModelRc::from(self.hidden_meters.clone()));
            m.set_loudness_rows(ModelRc::from(self.loudness.rows.clone()));
            m.set_scale(ModelRc::from(self.scale.clone()));
        }
        self.strips.attach(g);
        self.meter_values.attach(g);
        g.set_stats(ModelRc::from(self.stats.clone()));
        g.set_rc_tokens(ModelRc::from(self.tokens.clone()));
        g.set_profiles(ModelRc::from(self.profile_rows.clone()));
        g.set_collections(ModelRc::from(self.collection_rows.clone()));
        option_choices::attach_option_lists(g);
    }

    /// The list filters of the Scenes and Sources lists (ADR-0195).
    fn push_list_filters(&self, g: &Globals<'_>) {
        g.set_show_inactive_scenes(self.filters.show_inactive_scenes);
        g.sources
            .set_show_hidden_sources(self.filters.show_hidden_sources);
        g.sources
            .set_source_category_shown(slint::ModelRc::new(slint::VecModel::from(
                self.source_category_shown(),
            )));
        g.sources.set_sources_filtered(
            !self.filters.show_hidden_sources || !self.filters.hidden_source_categories.is_empty(),
        );
        g.sources
            .set_source_category_present(slint::ModelRc::new(slint::VecModel::from(
                list_filter::categories_present(&self.rows, &self.filters),
            )));
    }

    /// Pushes the scalar state into a window's `Studio` global.
    pub fn push(&self, g: &Globals<'_>, states: PictureStates, picture_panel: &str) {
        let preview_state = states.program;
        g.set_studio_mode(self.studio_mode);
        g.set_tbar_resets(self.tbar_resets);
        g.set_glide_duration(self.glide.duration_ms as i32);
        g.set_glide_easing(EASING.index(self.glide.easing));
        let glide_default = rbs_scene::CollectionGlide::default();
        g.set_glide_default_duration(glide_default.duration_ms as i32);
        g.set_glide_default_easing(EASING.index(glide_default.easing));
        let t = self.transition;
        g.set_transition_kind(TRANSITION_KINDS.index(t.kind));
        g.set_scene_transition_options(option_choices::scene_transition_options(t.kind));
        g.set_fade_duration(t.fade.duration_ms as i32);
        g.set_fade_easing(EASING.index(t.fade.easing));
        g.set_fade_via(t.fade.via.is_some());
        let [r, gr, b] = t.fade.via.unwrap_or([0, 0, 0]);
        g.set_fade_via_color(slint::Color::from_rgb_u8(r, gr, b));
        g.set_swipe_duration(t.swipe.duration_ms as i32);
        g.set_swipe_easing(EASING.index(t.swipe.easing));
        g.set_swipe_direction(SWIPE_DIRECTIONS.index(t.swipe.direction));
        g.set_slide_duration(t.slide.duration_ms as i32);
        g.set_slide_easing(EASING.index(t.slide.easing));
        g.set_slide_direction(SWIPE_DIRECTIONS.index(t.slide.direction));
        g.set_stinger_name(self.stinger.name.as_str().into());
        g.set_stinger_cut_ms(
            t.stinger
                .cut_ms
                .map_or(-1, |v| i32::try_from(v).unwrap_or(i32::MAX)),
        );
        g.set_stinger_found_ms(self.stinger.found_ms);
        g.set_stinger_length_ms(self.stinger.length_ms);
        g.set_stinger_looking(self.stinger.looking);
        g.set_stinger_alpha_unsupported(self.stinger.alpha_unsupported);
        g.set_scene_preview_state(states.scene);
        g.set_vertical_preview_state(states.vertical);
        g.sources.set_selected_source(self.selected);
        let (props_vertical, props_can_vertical) = self.props_vertical();
        g.sources.set_props_vertical(props_vertical);
        g.sources.set_props_can_vertical(props_can_vertical);
        let looks = (0..self.sources.row_count()).any(|i| {
            self.sources
                .row_data(i)
                .is_some_and(|s| s.id == self.selected && s.picture)
        });
        g.set_looks_ready(looks);
        let shown = self.remember_properties();
        g.sources.set_properties_source(shown);
        g.sources.set_text_props(
            self.text_settings
                .get(&shown)
                .map(|s| text_props::text_data(shown, s))
                .unwrap_or_default(),
        );
        g.sources.set_browser_props(self.browser_data(shown));
        g.set_profile_name(self.user.profile_name.as_str().into());
        g.set_collection_name(self.user.collection_name.as_str().into());
        self.push_list_filters(g);
        g.set_switching(self.switching.is_some());
        self.push_outputs(&g.outputs);
        self.push_remote(g);
        self.push_ai(g);
        self.push_stream(g);
        self.push_destinations(g);
        self.push_monitor(g);
        self.push_loudness(g);
        g.set_picture_panel(picture_panel.into());
        g.set_state(self.state);
        g.set_failure(self.failure.as_str().into());
        self.push_problems(g);
        g.set_preview_state(preview_state);
        self.push_undo_toasts(g);
        g.outputs.set_rec_markers(self.rec_markers as i32);
        g.outputs.set_rec_pausable(
            self.rec_state == rec_state::RECORDING || self.vertical_rec == VerticalOut::On,
        );
        g.outputs.set_rec_paused(self.record_paused());
        g.outputs
            .set_st_holdable(self.streams_live().iter().any(|l| *l));
        g.outputs.set_st_held(self.stream_held());
        g.outputs.set_st_hold_note(self.hold_note().into());
        g.outputs.set_rec_markers_shown(
            self.rec_markers_shown && self.rec_state == rec_state::RECORDING,
        );
        g.outputs.set_marker_note(self.marker_note.as_str().into());
        g.outputs.set_marker_generation(self.marker_serial as i32);
        self.global_models.sync(
            self.kind_codes().iter().map(|(_, l)| (*l).into()).collect(),
            self.global_options().into_iter().map(Into::into).collect(),
        );
        g.sources.set_global_kind(self.global_kind);
        g.sources
            .set_global_devices(self.global_targets.len() as i32);
        g.sources.set_global_option(self.global_option);
        g.sources
            .set_global_count(self.rows.iter().filter(|r| r.global).count() as i32);
        if let Some(m) = &g.mixer {
            let globals = self.meters.iter().filter(|m| m.global).count();
            m.set_meter_globals(globals as i32);
            m.set_meter_scenes((self.meters.row_count() - globals) as i32);
            m.set_scene_levels(self.scene_levels().unwrap_or_default().into());
        }
        g.set_program_scene(
            self.scene_list
                .as_ref()
                .map_or(-1, |l| l.program.get() as i32),
        );
        let (kind, name) = step_view(self.next_undo.as_ref());
        g.set_undo_kind(kind);
        g.set_undo_name(name.into());
        let (kind, name) = step_view(self.next_redo.as_ref());
        g.set_redo_kind(kind);
        g.set_redo_name(name.into());
    }

    fn push_remote(&self, g: &Globals<'_>) {
        let r = &self.remote;
        g.set_rc_enabled(r.enabled);
        if g.get_rc_port_serial() != self.remote_port_serial as i32 {
            g.set_rc_port(self.remote_port_text.as_str().into());
            g.set_rc_port_serial(self.remote_port_serial as i32);
        }
        let (status, bad) = self.remote_status();
        g.set_rc_status(status.into());
        g.set_rc_status_bad(bad);
        self.push_token_props(g);
        g.set_rc_network(r.network);
        g.set_rc_remote_admin(r.remote_admin);
        g.set_rc_own(r.own_certificate.is_some());
        let (cert, key) = r
            .own_certificate
            .as_ref()
            .map(|o| {
                (
                    o.certificate.display().to_string(),
                    o.key.display().to_string(),
                )
            })
            .unwrap_or_default();
        g.set_rc_own_cert(cert.into());
        g.set_rc_own_key(key.into());
        let shown = self
            .network
            .as_ref()
            .filter(|_| self.remote_server.is_some());
        g.set_rc_network_on(shown.is_some());
        g.set_rc_key_pin(shown.map(|n| n.key_pin.as_str()).unwrap_or_default().into());
        g.set_rc_fingerprint(
            shown
                .map(|n| n.fingerprint.as_str())
                .unwrap_or_default()
                .into(),
        );
        g.set_rc_cert_note(shown.map(|n| n.note.as_str()).unwrap_or_default().into());
        let (status, bad) = self.network_status();
        g.set_rc_network_status(status.into());
        g.set_rc_network_note(self.network_note.as_str().into());
        g.set_rc_network_status_bad(bad);
    }

    /// What the section says about network access, and whether it is a problem.
    fn network_status(&self) -> (String, bool) {
        if !self.remote.enabled || !self.remote.network || self.remote_server.is_none() {
            return (String::new(), false);
        }
        if let Some(why) = &self.network_failure {
            return (format!("Other computers cannot connect: {why}."), true);
        }
        let name = self
            .network
            .as_ref()
            .and_then(|n| n.host.clone())
            .unwrap_or_else(|| "<this computer's address>".into());
        (
            format!(
                "Other computers connect at wss://{name}:{}, or at this computer's address. They must check the key pin below.",
                self.remote.port
            ),
            false,
        )
    }

    /// What the Remote control section says about the server, and whether it is a problem.
    fn remote_status(&self) -> (String, bool) {
        if !self.remote.enabled {
            return (String::new(), false);
        }
        if let Some(why) = &self.remote_failure {
            return (
                format!(
                    "Remote control is not running: {why}. Choose another port, or turn remote control off{}.",
                    if self.remote.network {
                        " (or turn off access from other computers)"
                    } else {
                        ""
                    }
                ),
                true,
            );
        }
        if self.host.is_none() && self.state == 2 {
            return (
                "Remote control is not running because the studio did not start.".into(),
                true,
            );
        }
        if self.remote_server.is_none() {
            return ("Remote control starts with the studio.".into(), false);
        }
        let status = if self.remote.tokens.is_empty() {
            format!(
                "On. Apps on this computer connect at {}. Create an access token below for each app.",
                self.remote.address()
            )
        } else {
            format!(
                "On. Apps on this computer connect at {}.{}",
                self.remote.address(),
                if self.remote.network {
                    ""
                } else {
                    " Other computers cannot connect."
                }
            )
        };
        (status, false)
    }

    /// The source kinds this system offers: `(code, label)`, code being the index in
    /// `kind_list` (the Add source menu's).
    pub fn kind_codes(&self) -> Vec<(i32, &'static str)> {
        self.kind_list
            .iter()
            .enumerate()
            .map(|(index, kind)| (index as i32, kind.label()))
            .collect()
    }

    /// Add source menu rows: `(code, api kind id, label)`.
    pub fn add_source_kinds(&self) -> Vec<(i32, &'static str, &'static str)> {
        self.kind_list
            .iter()
            .enumerate()
            .map(|(index, kind)| (index as i32, kind.api_id(), kind.label()))
            .collect()
    }

    /// Index in `kind_list` for a `source.add?kind=` value.
    pub fn kind_code_for_api(&self, api_id: &str) -> Option<i32> {
        self.kind_list
            .iter()
            .position(|kind| kind.api_id() == api_id)
            .map(|index| index as i32)
    }

    /// The kind at a menu code, when it is still installed.
    pub fn kind_at(&self, code: i32) -> Option<SourceKind> {
        self.kind_list.get(code as usize).copied()
    }

    /// Whether another scene has a source the scene on air does not (Add source's
    /// "Existing source").
    pub fn has_existing_sources(&self) -> bool {
        !self.existing.is_empty()
    }

    pub fn list_targets(&mut self, code: i32) {
        let Some(kind) = self.kind_list.get(code as usize).copied() else {
            return;
        };
        self.list_kind_targets(kind);
    }

    /// The Source tab opened for a source: its kind's targets are listed again.
    pub fn list_source_targets(&mut self, id: i32) {
        let id = SourceId::from_raw(id as u32);
        let Some(kind) = self.rows.iter().find(|r| r.id == id).and_then(|r| r.kind) else {
            return;
        };
        // A media file has no targets: its Source tab shows the file instead.
        if kind == SourceKind::Media {
            return;
        }
        self.source_targets_for = Some(id);
        self.source_query.clear();
        self.source_pictures.clear();
        self.send(Command::StopThumbnails);
        self.source_targets.set_vec(Vec::new());
        self.list_kind_targets(kind);
    }

    /// The search field of the Source tab changed.
    pub fn filter_source_targets(&mut self, query: &str) {
        self.source_query = query.trim().to_lowercase();
        self.refresh_source_targets();
    }

    /// Makes the Source tab's list from the last answer: no pickers (an OS picker
    /// needs the add flow), the source's current target first, filtered by the search.
    fn refresh_source_targets(&mut self) {
        let current = self
            .source_targets_for
            .and_then(|id| self.rows.iter().find(|r| r.id == id))
            .map(|r| r.target.clone())
            .unwrap_or_default();
        let rows = source_target_rows(&self.source_target_list, &current, &self.source_query);
        let kind = self
            .source_targets_for
            .and_then(|id| self.rows.iter().find(|r| r.id == id))
            .and_then(|r| r.kind);
        let pictured = kind.is_some_and(pictured);
        let data = rows
            .iter()
            .map(|r| {
                let t = &self.source_target_list[r.index];
                let picture = self
                    .source_pictures
                    .get(&(t.adapter.clone(), t.target.clone()));
                SourceTargetData {
                    name: t.name.as_str().into(),
                    current: r.current,
                    index: r.index as i32,
                    heading: r.heading.clone().into(),
                    has_picture: picture.is_some(),
                    picture: picture.cloned().unwrap_or_default(),
                    wants_picture: pictured,
                    note: if r.current { hidden_note(t) } else { "" }.into(),
                    ..add_picker::source_tab_detail(kind, t, &self.source_target_list)
                }
            })
            .collect::<Vec<_>>();
        self.source_targets.set_vec(data);
        // Pictures are asked for the rows shown that have none yet, a few at a time
        // (ADR-0077): the grabs are the host's, off the control thread.
        if let (true, Some(kind)) = (pictured, kind) {
            let asked: Vec<(String, String)> = rows
                .iter()
                .map(|r| &self.source_target_list[r.index])
                .filter(|t| {
                    !self
                        .source_pictures
                        .contains_key(&(t.adapter.clone(), t.target.clone()))
                })
                .take(THUMBS_PER_LIST)
                .map(|t| (t.adapter.clone(), t.target.clone()))
                .collect();
            if !asked.is_empty() {
                self.send(Command::GrabThumbnails {
                    kind,
                    rows: asked,
                    max: (THUMB_REQUEST.0, THUMB_REQUEST.1),
                });
            }
        }
    }

    /// One target's picture arrived for the Source tab's list.
    fn source_picture(
        &mut self,
        adapter: String,
        target: String,
        picture: Option<rbs_capture::Thumbnail>,
    ) {
        let Some(p) = picture else { return };
        let buffer = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
            p.rgba(),
            p.width(),
            p.height(),
        );
        self.source_pictures
            .insert((adapter, target), slint::Image::from_rgba8(buffer));
        if self.add_picker.is_some() {
            self.picker_dirty = true;
        }
        let list = &self.source_target_list;
        let pictures = &self.source_pictures;
        for i in 0..self.source_targets.row_count() {
            let Some(mut row) = self.source_targets.row_data(i) else {
                continue;
            };
            let Some(t) = list.get(row.index as usize) else {
                continue;
            };
            let img = pictures.get(&(t.adapter.clone(), t.target.clone()));
            if let (Some(img), false) = (img, row.has_picture) {
                row.has_picture = true;
                row.picture = img.clone();
                self.source_targets.set_row_data(i, row);
            }
        }
    }

    /// The Source settings window opens for a source: what it shows is asked for.
    pub fn request_source_settings(&mut self, id: i32) {
        self.source_settings.set_vec(Vec::new());
        self.source_settings_view = None;
        self.send(Command::OpenSourceSettings(
            SourceId::from_raw(id as u32),
            false,
        ));
    }

    /// The Source settings window asks for the windows on a display source's screen.
    pub fn list_windows(&mut self, id: i32) {
        self.send(Command::ListWindowAreas(SourceId::from_raw(id as u32)));
    }

    /// The Measure sync offset window opens for a source (ADR-0126 step 6).
    pub fn open_sync_measure(&mut self, id: i32) {
        self.send(Command::OpenSyncMeasure(SourceId::from_raw(id as u32)));
    }

    /// Ask what the Paste attributes (`paste`) or Reset source window shows.
    pub fn open_attributes(&mut self, id: i32, paste: bool) {
        self.attributes_dialog = None;
        self.attributes.set_vec(Vec::new());
        self.send(Command::OpenAttributes {
            source: SourceId::from_raw(id as u32),
            paste,
        });
    }

    /// A check in that window changed.
    pub fn attributes_edit(&mut self, edit: impl FnOnce(&mut attributes::Dialog)) {
        if let Some(d) = &mut self.attributes_dialog {
            edit(d);
            self.attributes.set_vec(vec![d.data()]);
        }
    }

    /// Its confirm button: one reset or paste.
    pub fn attributes_apply(&mut self) {
        let Some(d) = self.attributes_dialog.take() else {
            return;
        };
        if d.paste() {
            self.attributes_remembered = Some(d.remembered());
        }
        if let Some(c) = d.command() {
            self.call(c);
        }
        self.attributes.set_vec(Vec::new());
    }

    /// The window closed.
    pub fn attributes_closed(&mut self) {
        self.attributes_dialog = None;
        self.attributes.set_vec(Vec::new());
    }

    /// The Measure window closed: a measurement it started is cancelled.
    pub fn sync_measure_closed(&mut self) {
        self.sync_measure.set_vec(Vec::new());
        self.send(Command::CloseSyncMeasure);
    }

    /// The other sources of a source's microphone take its sync offset.
    pub fn apply_sync_to_device_sources(&mut self, id: i32) {
        self.call(rbs_api::Command::SyncApplyToDeviceSources(
            rbs_api::request::SyncApplyToDeviceSources { source: id as u32 },
        ));
    }

    /// The Source settings window was closed: its content is dropped.
    pub fn source_settings_closed(&mut self) {
        self.source_settings.set_vec(Vec::new());
        self.source_settings_view = None;
        self.send(Command::CloseSourceSettings);
    }

    /// Apply or OK in the Source settings window: the chosen mode, rate, cursor, a
    /// camera's colour and an application's menu bar and shadows are sent as one patch
    /// (one undo step).
    pub fn apply_capture(
        &mut self,
        id: i32,
        mode: i32,
        rate: i32,
        cursor: bool,
        (matrix, range, bar, shadows): (i32, i32, bool, bool),
    ) {
        let Some(choices) = &self.source_settings_view else {
            return;
        };
        let patch = choices.patch(mode, rate, cursor, (matrix, range), (bar, shadows));
        if patch.is_empty() {
            return;
        }
        self.send_settings(id, patch, 0);
    }

    /// Play or pause a media file, by its play state now (ADR-0108 decision 10).
    pub fn media_play_pause(&mut self, id: i32) {
        let playing = self
            .live
            .media
            .iter()
            .any(|t| t.id.get() as i32 == id && t.state == 0);
        let ended = self
            .live
            .media
            .iter()
            .any(|t| t.id.get() as i32 == id && t.state == 3);
        let on = rbs_api::request::MediaSource { source: id as u32 };
        self.call(if playing {
            rbs_api::Command::MediaPause(on)
        } else if ended {
            rbs_api::Command::MediaRestart(on)
        } else {
            rbs_api::Command::MediaPlay(on)
        });
    }

    /// Play a media file from its start.
    pub fn media_restart(&mut self, id: i32) {
        let on = rbs_api::request::MediaSource { source: id as u32 };
        self.call(rbs_api::Command::MediaRestart(on));
    }

    /// Move a media file's cursor (the scrubber was let go).
    pub fn media_seek(&mut self, id: i32, ms: i32) {
        self.call(rbs_api::Command::MediaSeek(rbs_api::request::MediaSeek {
            source: id as u32,
            position_ms: ms.max(0) as u64,
        }));
    }

    /// One stored setting of a media file (`loop`, `restart_when_shown`, `path`): one
    /// undo step.
    pub fn set_media_setting(&mut self, id: i32, key: &str, value: serde_json::Value) {
        self.deleted.clear();
        self.send_settings(id, std::iter::once((key.to_owned(), value)).collect(), 0);
    }

    /// Sets one end of a media file's play range at `at_ms` of media time, or clears
    /// the range (ADR-0108 decision 11): one settings patch, so one undo step.
    pub fn set_media_range_mark(&mut self, id: i32, mark: RangeMark, at_ms: i32) {
        let Some(media) = self
            .rows
            .iter()
            .find(|r| r.id.get() as i32 == id)
            .and_then(|r| r.media.as_ref())
        else {
            return;
        };
        let Some(patch) = range_patch(media.start_ms, media.end_ms, mark, i64::from(at_ms)) else {
            return;
        };
        self.deleted.clear();
        self.send_settings(id, patch, 0);
    }

    /// Settings › Global sources: a kind was picked; its devices are listed.
    pub fn pick_global_kind(&mut self, index: i32) {
        let Some((code, _)) = self.kind_codes().get(index as usize).copied() else {
            return;
        };
        self.global_kind = index;
        self.global_option = -1;
        self.global_targets.clear();
        self.refresh_global_existing();
        self.list_targets(code);
    }

    /// The kind picked in Settings › Global sources.
    fn global_source_kind(&self) -> Option<SourceKind> {
        self.kind_list.get(self.global_kind as usize).copied()
    }

    /// The collection's sources of the picked kind that are not global.
    fn refresh_global_existing(&mut self) {
        let kind = self.global_source_kind();
        self.global_existing = match (&self.scene_list, kind) {
            (Some(list), Some(kind)) => list
                .sources
                .iter()
                .filter(|s| s.kind == Some(kind) && !s.global)
                .map(|s| s.id)
                .collect(),
            _ => Vec::new(),
        };
        if self.global_option >= self.global_options().len() as i32 {
            self.global_option = -1;
        }
    }

    /// The Source field's options: devices, then sources the scenes have.
    fn global_options(&self) -> Vec<String> {
        let names = self.scene_list.as_ref();
        self.global_targets
            .iter()
            .map(|t| t.name.clone())
            .chain(self.global_existing.iter().map(|id| {
                let name = names
                    .and_then(|l| l.sources.iter().find(|s| s.id == *id))
                    .map_or_else(String::new, |s| s.name.clone());
                format!("{name} (in scenes)")
            }))
            .collect()
    }

    /// Settings › Global sources' Add: a device becomes a new global source, a source
    /// the scenes have becomes global (it leaves them).
    pub fn add_global(&mut self, option: i32) {
        let Ok(i) = usize::try_from(option) else {
            return;
        };
        self.deleted.clear();
        if let Some(target) = self.global_targets.get(i).cloned() {
            if let Some(kind) = self.global_source_kind() {
                self.add_target(kind, target, false, true);
            }
        } else if let Some(id) = self.global_existing.get(i - self.global_targets.len()) {
            self.call(rbs_api::Command::GlobalAdd(rbs_api::request::AddGlobal {
                source: id.get(),
            }));
        }
        self.global_option = -1;
    }

    /// Lock or unlock a source on the picture panel (the Sources row's lock button).
    /// Mark a source to record as files of its own, or clear the marks (Properties'
    /// Record separately, ADR-0086): a sound source's sound, a picture source's
    /// picture, and both feeds of a media file.
    pub fn set_source_record_separately(&mut self, id: i32, enabled: bool) {
        let id = SourceId::from_raw(id as u32);
        let media = self
            .rows
            .iter()
            .any(|r| r.id == id && r.kind == Some(SourceKind::Media));
        let patch = if media {
            RecordPatch {
                video: Some(enabled),
                audio: Some(enabled),
                ..RecordPatch::default()
            }
        } else {
            RecordPatch::enabled(enabled)
        };
        self.call(patch.call(id));
    }

    /// The form of a marked source (Properties' Recording dropdown, ADR-0117): for a
    /// still source 0 automatic, 1 images, 2 a video file; for a media file 0 picture
    /// and sound, 1 picture, 2 sound.
    pub fn set_source_record_form(&mut self, id: i32, form: i32) {
        let id = SourceId::from_raw(id as u32);
        let Some(kind) = self.rows.iter().find(|r| r.id == id).and_then(|r| r.kind) else {
            return;
        };
        let patch = match kind {
            SourceKind::Media => RecordPatch {
                video: Some(form != 2),
                audio: Some(form != 1),
                ..RecordPatch::default()
            },
            SourceKind::Image | SourceKind::Color => RecordPatch {
                video_as: Some(match form {
                    1 => VideoAs::Image,
                    2 => VideoAs::Video,
                    _ => VideoAs::Auto,
                }),
                ..RecordPatch::default()
            },
            _ => return,
        };
        self.call(patch.call(id));
    }

    /// Mute or unmute a source's sound (the Mixer row's speaker, Properties' Mute).
    pub fn set_source_muted(&mut self, id: i32, muted: bool) {
        self.send(Command::SetSourceMuted {
            id: SourceId::from_raw(id as u32),
            muted,
        });
    }

    /// How many heard sources the Mixer shows, how many of those are muted, and how
    /// many it hides (ADR-0080), for its menu.
    pub fn mixer_counts(&self) -> (usize, usize, usize) {
        let hidden = self.heard.iter().filter(|h| h.hidden).count();
        let muted = self.heard.iter().filter(|h| !h.hidden && h.muted).count();
        (self.heard.len() - hidden, muted, hidden)
    }

    /// Hide every shown source (`only_muted`: the muted ones) from the Mixer, or show
    /// every hidden one (`hide` false). One command each; they stay audible.
    pub fn hide_in_mixer(&mut self, hide: bool, only_muted: bool) {
        let ids: Vec<u32> = self
            .heard
            .iter()
            .filter(|h| h.hidden != hide && (!hide || !only_muted || h.muted))
            .map(|h| h.id)
            .collect();
        for id in ids {
            self.set_source_mixer_hidden(id as i32, hide);
        }
    }

    /// Hide a source from the Mixer or show it again (ADR-0080); it stays audible.
    pub fn set_source_mixer_hidden(&mut self, id: i32, hidden: bool) {
        self.send(Command::SetSourceMixerHidden {
            id: SourceId::from_raw(id as u32),
            hidden,
        });
    }

    /// Turns a scene's Own levels on or puts it back in Shared levels (ADR-0091).
    pub fn set_scene_own_levels(&mut self, scene: i32, own: bool) {
        self.shared_levels_toast(false);
        self.send(Command::SetSceneOwnLevels {
            scene: SceneId::from_raw(scene as u32),
            own,
        });
    }

    /// Removes the scene's own level for `source`: its own level is heard there again.
    pub fn reset_scene_level(&mut self, scene: i32, source: i32) {
        self.send(Command::ResetSceneLevel {
            scene: SceneId::from_raw(scene as u32),
            source: SourceId::from_raw(source as u32),
        });
    }

    /// The program scene's id while it keeps its own levels (ADR-0091), else `None`.
    pub fn levels_scene(&self) -> Option<i32> {
        self.scene_levels()?;
        self.scene_list.as_ref().map(|l| l.program.get() as i32)
    }

    /// Whether the scene is active (`scene.active.toggle`, ADR-0195).
    pub fn scene_active(&self, scene: i32) -> bool {
        self.scene_list.as_ref().is_some_and(|l| {
            l.scenes
                .iter()
                .any(|s| s.id.get() as i32 == scene && s.active)
        })
    }

    /// Whether the scene keeps its own levels (`scene.audio.own_levels.toggle`).
    pub fn scene_own_levels(&self, scene: i32) -> bool {
        self.scene_list.as_ref().is_some_and(|l| {
            l.scenes
                .iter()
                .any(|s| s.id.get() as i32 == scene && s.own_audio)
        })
    }

    /// Whether `scene` is the program scene and has its own level for `source`
    /// (`scene.audio.reset_source` has something to remove).
    pub fn has_scene_level(&self, scene: i32, source: i32) -> bool {
        self.levels_scene() == Some(scene)
            && self
                .heard
                .iter()
                .any(|h| h.id as i32 == source && h.scene_level)
    }

    /// A source's volume from the fader position (0 to 1, ADR-0059 fader law). Each
    /// pointer move sends one change; the host sends it on to the mixer at once.
    pub fn set_source_volume(&mut self, id: i32, position: f32) {
        self.send(Command::SetSourceVolume {
            id: SourceId::from_raw(id as u32),
            volume: fader::volume_at(position),
        });
    }

    /// The transition kind from the rail (ADR-0128): `0` Cut, `1` Fade, `2` Move,
    /// `3` Swipe, `4` Slide, `5` Stinger (ADR-0140).
    pub fn set_transition_kind(&mut self, index: i32) {
        let mut t = self.transition;
        t.kind = TRANSITION_KINDS.at_or(index, rbs_scene::TransitionKind::Move);
        if t != self.transition {
            self.send_transition(t);
        }
    }

    /// The kind a scene switch uses outside studio mode (Scene menu, ADR-0153).
    pub fn set_direct_transition(&mut self, kind: rbs_scene::TransitionKind) {
        let mut t = self.transition;
        t.direct = kind;
        if t != self.transition {
            self.send_transition(t);
        }
    }

    /// The duration of the rail's kind: Fade's, Swipe's and Slide's own, Move's is
    /// the collection glide. Cut has none.
    pub fn set_transition_duration(&mut self, duration_ms: i32) {
        let ms = duration_ms.clamp(0, 5_000) as u32;
        let mut t = self.transition;
        match self.transition.kind {
            rbs_scene::TransitionKind::Fade => {
                t.fade.duration_ms = ms;
                self.send_transition(t);
            }
            rbs_scene::TransitionKind::Swipe => {
                t.swipe.duration_ms = ms;
                self.send_transition(t);
            }
            rbs_scene::TransitionKind::Slide => {
                t.slide.duration_ms = ms;
                self.send_transition(t);
            }
            rbs_scene::TransitionKind::Cut => {}
            _ => self.send_glide(ms, self.glide.easing != rbs_scene::GlideEasing::Linear),
        }
    }

    /// The stinger's cut point in ms from the start of its play range; `-1` uses the
    /// found point (ADR-0140 decision 3).
    pub fn set_stinger_cut(&mut self, ms: i32) {
        let mut t = self.transition;
        t.stinger.cut_ms = u32::try_from(ms).ok();
        if t != self.transition {
            self.send_transition(t);
        }
    }

    /// Fade's options: easing (`0` linear, `1` ease-in-out) and an opaque colour to
    /// fade through (`"#rrggbb"`; empty keeps the colour, black when there is none).
    pub fn set_fade_options(&mut self, easing: i32, via: bool, color: &str) {
        let mut t = self.transition;
        t.fade.easing = EASING.at_or(easing, rbs_scene::GlideEasing::EaseInOut);
        let keep = self.transition.fade.via.unwrap_or([0, 0, 0]);
        t.fade.via = via.then(|| rgb_hex(color).unwrap_or(keep));
        if t != self.transition {
            self.send_transition(t);
        }
    }

    /// Swipe's options, or Slide's when `slide`: easing (`0` linear, `1`
    /// ease-in-out) and direction (`0` left, `1` right, `2` up, `3` down).
    pub fn set_swipe_options(&mut self, slide: bool, easing: i32, direction: i32) {
        let mut t = self.transition;
        let s = if slide { &mut t.slide } else { &mut t.swipe };
        s.easing = EASING.at_or(easing, rbs_scene::GlideEasing::EaseInOut);
        s.direction = SWIPE_DIRECTIONS.at_or(direction, rbs_scene::SwipeDirection::Left);
        if t != self.transition {
            self.send_transition(t);
        }
    }

    /// Puts a scene on air (a click in the Scenes panel); in studio mode, in preview.
    pub fn switch_scene(&mut self, id: i32) {
        self.send(Command::SwitchScene(SceneId::from_raw(id as u32)));
    }

    /// Turns studio mode on or off (ADR-0061).
    pub fn set_studio_mode(&mut self, on: bool) {
        self.send(Command::SetStudioMode(on));
    }

    /// The sources Add source can place again: those of the collection the scene on
    /// air does not have yet.
    fn refresh_existing(&mut self) {
        let Some(list) = &self.scene_list else {
            return;
        };
        self.existing = list
            .sources
            .iter()
            .filter(|s| !s.global && !self.rows.iter().any(|r| r.id == s.id))
            .map(|s| (s.id, s.name.clone(), s.kind))
            .collect();
    }

    /// A video source's box on the canvas, in canvas pixels (the Properties fields;
    /// the picture panel's drags go through [`PreviewEdit`], numbered).
    /// Boxes that share a non-zero `gesture` (one drag of a field) are one undo step.
    pub fn set_source_box(&mut self, id: i32, x: f32, y: f32, w: f32, h: f32, gesture: i32) {
        self.deleted.clear();
        self.send_box(
            0,
            id,
            SourceBox::new([x, y], [w, h]),
            ui_gesture(gesture),
            self.props_target(id),
        );
    }

    /// Source pixels cut from each edge of a video source's picture (the Properties
    /// fields, ADR-0058); the box changes so the picture keeps its scale.
    /// Crops that share a non-zero `gesture` (one drag of a field) are one undo step.
    pub fn set_source_crop(&mut self, id: i32, crop: [i32; 4], gesture: i32) {
        if self.host.is_none() {
            return;
        }
        self.deleted.clear();
        let canvas = self.props_target(id);
        self.send_crop(
            0,
            id,
            crop.map(|v| v.max(0) as u32),
            ui_gesture(gesture),
            canvas,
        );
    }

    /// The scroll of a video source's picture (Properties, Scroll; ADR-0150 decision
    /// 12). `direction`: 0 left, 1 right, 2 up, 3 down; `repeat`: 0 loop, 1 once;
    /// `start`: 0 inside, 1 outside. Off keeps the values for the next on. Out of range
    /// values are clamped.
    #[allow(clippy::too_many_arguments)] // One argument per field of the section, and its drag.
    pub fn set_source_scroll(
        &mut self,
        id: i32,
        on: bool,
        direction: i32,
        speed: f32,
        gap: f32,
        repeat: i32,
        start: i32,
        fade: f32,
        gesture: i32,
    ) {
        let now = self.rows_scroll(id);
        let scroll = if on {
            let kept = now.or_else(|| self.scroll_kept.get(&id).copied());
            let ramp = kept.map_or(rbs_scene::model::DEFAULT_SCROLL_RAMP_MS, |s| s.ramp_ms);
            let s = Scroll::new(
                SCROLL_DIRECTIONS.at_or(direction, ScrollDirection::Left),
                speed,
            )
            .with_gap(gap)
            .with_repeat(SCROLL_REPEATS.at_or(repeat, ScrollRepeat::Loop))
            .with_start(SCROLL_STARTS.at_or(start, ScrollStart::Inside))
            .with_fade(fade)
            .with_ramp_ms(ramp)
            .with_on_return(kept.map_or(OnReturn::Restart, |s| s.on_return));
            Some(s.clamped())
        } else {
            if let Some(s) = now {
                self.scroll_kept.insert(id, s);
            }
            None
        };
        self.deleted.clear();
        self.send_scroll(id, scroll.as_ref(), ui_gesture(gesture));
    }

    fn rows_scroll(&self, id: i32) -> Option<Scroll> {
        self.rows
            .iter()
            .find(|r| r.id.get() as i32 == id)
            .and_then(|r| self.props_layout(r).and_then(|l| l.scroll))
    }

    /// The canvas Properties edits for row `r`: the vertical one only while it is
    /// chosen and the row can be placed there.
    fn props_canvas(&self, r: &SourceRow) -> OutputCanvas {
        if self.props_on == OutputCanvas::Vertical && r.vertical_layout.is_some() {
            OutputCanvas::Vertical
        } else {
            OutputCanvas::Main
        }
    }

    /// The layout Properties shows for row `r`.
    fn props_layout(&self, r: &SourceRow) -> Option<Layout> {
        match self.props_canvas(r) {
            OutputCanvas::Main => r.layout,
            OutputCanvas::Vertical => r.vertical_layout,
        }
    }

    /// The canvas Properties edits for source `id`.
    pub(super) fn props_target(&self, id: i32) -> OutputCanvas {
        self.rows
            .iter()
            .find(|r| r.id.get() as i32 == id)
            .map_or(OutputCanvas::Main, |r| self.props_canvas(r))
    }

    /// A press on a picture: Properties then edits that picture's canvas.
    fn pick_props(&mut self, on: OutputCanvas) {
        if on != self.props_on {
            self.props_on = on;
            self.refresh_rows();
            // The selection's marks follow to the picture now edited.
            self.refresh_marks();
        }
    }

    /// The selection as a press on picture `on` sees it: none when the other picture
    /// shows its marks, so a handle never answers where it is not drawn.
    fn marked_selection(&self, on: OutputCanvas) -> i32 {
        if self.marks_on() == on {
            self.selected
        } else {
            -1
        }
    }

    /// The one picture that shows the selection's marks: the one whose canvas
    /// Properties edits for the selected source, so a press on one picture never marks
    /// the other. The main one in studio mode (the vertical picture is not edited
    /// there) and while the vertical picture does not show.
    fn marks_on(&self) -> OutputCanvas {
        marks_picture(
            self.studio_mode,
            self.vertical_shown,
            self.props_target(self.selected),
        )
    }

    /// Properties' Horizontal / Vertical switch (ADR-0093 decision 4).
    pub fn set_props_vertical(&mut self, vertical: bool) {
        let on = if vertical {
            OutputCanvas::Vertical
        } else {
            OutputCanvas::Main
        };
        self.pick_props(on);
    }

    /// Whether Properties edits the vertical canvas for the selected source, and
    /// whether it could.
    pub fn props_vertical(&self) -> (bool, bool) {
        let row = self
            .rows
            .iter()
            .find(|r| r.id.get() as i32 == self.selected);
        let can = row.is_some_and(|r| r.vertical_layout.is_some());
        (can && self.props_on == OutputCanvas::Vertical, can)
    }

    fn rows_style(&self, id: i32) -> Option<ItemStyle> {
        self.rows
            .iter()
            .find(|r| r.id.get() as i32 == id)
            .and_then(|r| self.props_layout(r).map(|l| l.style))
    }

    fn send_box(&mut self, seq: u64, id: i32, b: SourceBox, gesture: u64, canvas: OutputCanvas) {
        if self.host.is_none() {
            // Nothing will answer: forget what the picture panel has on its way.
            self.edit.reset();
            self.vedit.reset();
            return;
        }
        let (position, size) = (b.position, b.size);
        // The two pictures count requests and drags from 1 each: the vertical one's
        // are marked, so answers find it and its drags never join a main one's undo
        // step (gesture 0, a step of its own, stays 0).
        let (seq, gesture) = match canvas {
            OutputCanvas::Main => (seq, gesture),
            OutputCanvas::Vertical if gesture == 0 => (seq | VERTICAL_SEQ, 0),
            OutputCanvas::Vertical => (seq | VERTICAL_SEQ, gesture | VERTICAL_SEQ),
        };
        let call = rbs_api::request::SetItemBox {
            source: id as u32,
            position,
            size,
            gesture,
            seq,
            canvas,
        };
        self.call_box(call);
    }

    /// The video sources as the picture panel places them, bottom first.
    fn placed(&self) -> Vec<Placed> {
        self.placed_where(|d| !d.locked)
    }

    /// The source whose picture is under `at` on the picture panel of size `size`,
    /// locked ones included (a right-click there offers Unlock); it becomes the
    /// selection. `None` (and no selection) where no picture is.
    pub fn preview_source_at(&mut self, at: [f32; 2], size: [f32; 2]) -> Option<i32> {
        self.edit.set_panel(size[0], size[1]);
        let placed = self.placed_where(|_| true);
        let hit = self.edit.source_at(at, self.canvas_px(), &placed);
        self.select_on_picture(hit.unwrap_or(-1));
        self.pick_props(OutputCanvas::Main);
        self.refresh_marks();
        hit
    }

    fn placed_where(&self, keep: impl Fn(&SourceData) -> bool) -> Vec<Placed> {
        let mut v: Vec<Placed> = self
            .sources
            .iter()
            // Locked sources are not picked or moved on the picture panel (ADR-0059).
            .filter(|d| d.picture && keep(d))
            .map(|d| Placed {
                id: d.id,
                at: SourceBox::new([d.x, d.y], [d.w, d.h]).with_rotation(d.rotation),
                crop: [d.crop_l, d.crop_t, d.crop_r, d.crop_b].map(|v| v.max(0) as u32),
                region: if d.cap_has {
                    [d.cap_l, d.cap_t, d.cap_r, d.cap_b].map(|v| v.max(0) as u32)
                } else {
                    [0; 4]
                },
                picture: (d.pic_w > 0 && d.pic_h > 0).then_some((d.pic_w as u32, d.pic_h as u32)),
            })
            .collect();
        v.reverse();
        v
    }

    fn canvas_px(&self) -> [f32; 2] {
        [self.canvas.width as f32, self.canvas.height as f32]
    }

    fn run(&mut self, effect: Effect) {
        match effect {
            Effect::None => {}
            Effect::Select(id) => self.select_on_picture(id),
            Effect::Send(seq, id, b, gesture) => {
                self.deleted.clear();
                self.send_box(seq, id, b, gesture, OutputCanvas::Main);
            }
            Effect::SendCrop(seq, id, crop, gesture) => {
                self.deleted.clear();
                if self.host.is_none() {
                    self.edit.reset();
                } else {
                    self.send_crop(seq, id, crop, gesture, OutputCanvas::Main);
                }
            }
        }
        self.refresh_marks();
    }

    /// What an edit on the vertical picture asks of the studio. It has no crop.
    fn run_vertical(&mut self, effect: Effect) {
        match effect {
            Effect::None => {}
            Effect::Select(id) => self.select_on_picture(id),
            Effect::Send(seq, id, b, gesture) => {
                self.deleted.clear();
                self.send_box(seq, id, b, gesture, OutputCanvas::Vertical);
            }
            Effect::SendCrop(seq, id, crop, gesture) => {
                self.deleted.clear();
                if self.host.is_none() {
                    self.vedit.reset();
                } else {
                    let gesture = if gesture == 0 {
                        0
                    } else {
                        gesture | VERTICAL_SEQ
                    };
                    self.send_crop(
                        seq | VERTICAL_SEQ,
                        id,
                        crop,
                        gesture,
                        OutputCanvas::Vertical,
                    );
                }
            }
        }
        self.refresh_marks();
    }

    /// The vertical canvas's size in pixels, while it exists.
    fn vertical_px(&self) -> Option<[f32; 2]> {
        self.vertical
            .map(|v| [v.size.width as f32, v.size.height as f32])
    }

    /// The video sources as the vertical picture places them, bottom first; locked
    /// ones only with `locked`.
    fn placed_vertical(&self, locked: bool) -> Vec<Placed> {
        let mut v: Vec<Placed> = self
            .rows
            .iter()
            .filter(|r| locked || !r.locked)
            .filter_map(|r| {
                let l = r.vertical_layout?;
                Some(Placed {
                    id: r.id.get() as i32,
                    at: SourceBox::new(l.position, l.size).with_rotation(l.rotation),
                    crop: [l.crop.left, l.crop.top, l.crop.right, l.crop.bottom],
                    region: if r.cap_has {
                        [r.cap_l, r.cap_t, r.cap_r, r.cap_b]
                    } else {
                        [0; 4]
                    },
                    picture: r.picture,
                })
            })
            .collect();
        v.reverse();
        v
    }

    /// A press on the vertical picture (its coordinates, its size `size`).
    pub fn vertical_press(
        &mut self,
        at: [f32; 2],
        size: [f32; 2],
        shift: bool,
        no_snap: bool,
        crop: bool,
    ) {
        let Some(canvas) = self.vertical_px() else {
            return;
        };
        self.vedit.set_panel(size[0], size[1]);
        let keys = DragKeys {
            free: shift,
            no_snap,
            crop,
        };
        let placed = self.placed_vertical(false);
        let selected = self.marked_selection(OutputCanvas::Vertical);
        let e = self.vedit.press(at, canvas, &placed, selected, keys);
        self.pick_props(OutputCanvas::Vertical);
        self.run_vertical(e);
    }

    /// The source whose picture is under `at` on the vertical picture of size `size`,
    /// locked ones included, as [`Self::preview_source_at`]; it becomes the selection
    /// and Properties then edits the vertical canvas.
    pub fn vertical_source_at(&mut self, at: [f32; 2], size: [f32; 2]) -> Option<i32> {
        let canvas = self.vertical_px()?;
        self.vedit.set_panel(size[0], size[1]);
        let placed = self.placed_vertical(true);
        let hit = self.vedit.source_at(at, canvas, &placed);
        self.select_on_picture(hit.unwrap_or(-1));
        self.pick_props(OutputCanvas::Vertical);
        self.refresh_marks();
        hit
    }

    pub fn vertical_drag(&mut self, at: [f32; 2]) {
        let Some(canvas) = self.vertical_px() else {
            return;
        };
        let e = self.vedit.drag_to(at, canvas);
        self.run_vertical(e);
    }

    pub fn vertical_release(&mut self) {
        self.vedit.release();
        self.refresh_marks();
    }

    pub fn vertical_nudge(&mut self, dx: f32, dy: f32) {
        let placed = self.placed_vertical(false);
        let e = self.vedit.nudge(&placed, self.selected, dx, dy);
        self.run_vertical(e);
    }

    /// The vertical picture's size in the main window, from the layout; `None` while
    /// it does not show there (its marks are then not worked out, P13).
    pub fn set_vertical_picture_size(&mut self, size: Option<[f32; 2]>) {
        let shown = size.is_some();
        let changed =
            shown != self.vertical_shown || size.is_some_and(|[w, h]| self.vedit.panel() != [w, h]);
        self.vertical_shown = shown;
        if let Some([w, h]) = size {
            self.vedit.set_panel(w, h);
        }
        if changed {
            self.refresh_marks();
        }
    }

    /// The selection as marks on the vertical picture.
    #[cfg_attr(
        not(any(target_os = "macos", windows)),
        allow(
            dead_code,
            reason = "no preview layer here; the toolkit draws the marks"
        )
    )]
    pub fn vertical_marks(&self) -> &[Mark] {
        &self.vmark_buf
    }

    /// A press on the picture panel (panel coordinates, its size `size`).
    pub fn preview_press(
        &mut self,
        at: [f32; 2],
        size: [f32; 2],
        shift: bool,
        no_snap: bool,
        crop: bool,
    ) {
        self.edit.set_panel(size[0], size[1]);
        let keys = DragKeys {
            free: shift,
            no_snap,
            crop,
        };
        let placed = self.placed();
        // The selection's handles answer only on the picture that shows them.
        let selected = self.marked_selection(OutputCanvas::Main);
        let e = self.press_edit(at, &placed, selected, keys);
        self.pick_props(OutputCanvas::Main);
        self.run(e);
    }

    pub fn preview_drag(&mut self, at: [f32; 2]) {
        let e = self.edit.drag_to(at, self.canvas_px());
        self.run(e);
    }

    pub fn preview_release(&mut self) {
        self.edit.release();
        self.refresh_marks();
    }

    pub fn preview_nudge(&mut self, dx: f32, dy: f32) {
        let placed = self.placed();
        let e = self.nudge_edit(&placed, dx, dy);
        self.run(e);
    }

    /// The picture panel's size in the main window, from the layout.
    pub fn set_picture_size(&mut self, w: f32, h: f32) {
        self.edit.set_panel(w, h);
        self.refresh_marks();
    }

    /// The selection as marks in the picture panel's coordinates.
    #[cfg_attr(
        not(any(target_os = "macos", windows)),
        allow(
            dead_code,
            reason = "no preview layer here; the toolkit draws the marks"
        )
    )]
    pub fn marks(&self) -> &[Mark] {
        &self.mark_buf
    }

    /// Works out the selection's marks again (selection, rows, drag or panel changed).
    pub fn refresh_marks(&mut self) {
        self.refresh_canvas_sizes();
        let on = self.marks_on();
        let mut buf = std::mem::take(&mut self.mark_buf);
        if on == OutputCanvas::Main {
            let placed = self.placed();
            self.marks_edit(&placed, &mut buf);
            // A web page with no address draws nothing: outline where it sits (ADR-0149).
            let empty = |id: i32| self.draws_nothing(id);
            self.edit
                .placeholders(self.canvas_px(), &placed, empty, self.selected, &mut buf);
            // The view guides, only while one is on (nothing is built otherwise).
            self.guide_marks(&mut buf);
        } else {
            buf.clear();
        }
        set_rows(&self.marks, view_state::mark_data(&buf));
        self.mark_buf = buf;
        // The vertical picture marks the selection only when it is the one edited.
        let mut buf = std::mem::take(&mut self.vmark_buf);
        match self
            .vertical_px()
            .filter(|_| self.vertical_shown && on == OutputCanvas::Vertical)
        {
            Some(canvas) => {
                let placed = self.placed_vertical(false);
                self.vedit.marks(canvas, &placed, self.selected, &mut buf);
                let empty = |id: i32| self.draws_nothing(id);
                self.vedit
                    .placeholders(canvas, &placed, empty, self.selected, &mut buf);
            }
            None => buf.clear(),
        }
        set_rows(&self.vertical_marks, view_state::mark_data(&buf));
        self.vmark_buf = buf;
    }

    /// Pause every running recording, or resume them all when none runs unpaused
    /// (`record.pause_toggle`, Ctrl+Shift+P, the frame's Stop button and the Outputs
    /// card; ADR-0124).
    pub fn pause_recording(&mut self) {
        self.send(Command::PauseRecording);
    }

    /// Hold every live stream, or resume them all when every one is held
    /// (`stream.hold_toggle`, Ctrl+Shift+H, the frame's End stream button and the
    /// Outputs card; ADR-0124).
    pub fn hold_stream(&mut self) {
        self.send(Command::HoldStream);
    }

    /// Break (`output.break_toggle`, Ctrl+Shift+B; ADR-0124 decision 15).
    pub fn take_break(&mut self) {
        self.send(Command::Break);
    }

    /// Which canvases stream now (main, vertical).
    fn streams_live(&self) -> [bool; 2] {
        [
            self.st_state == st_state::LIVE,
            self.vertical_st == VerticalOut::On,
        ]
    }

    /// Every live stream is on hold: Hold reads Resume. False while none is live.
    pub fn stream_held(&self) -> bool {
        let live = self.streams_live();
        live.iter().any(|l| *l)
            && live
                .iter()
                .zip(&self.st_hold)
                .all(|(l, h)| !l || h.is_some_and(|(h, _)| h.held))
    }

    /// How long the main stream's hold has lasted, while it is held.
    pub fn held_for(&self) -> Option<Duration> {
        self.st_hold[0]
            .filter(|(h, _)| h.held)
            .map(|(_, at)| at.elapsed())
    }

    /// [`Update::StreamHold`]: a hold that goes on keeps when it began.
    fn stream_hold(&mut self, states: [Option<StreamHold>; 2]) {
        for (slot, state) in self.st_hold.iter_mut().zip(states) {
            let kept = slot.filter(|(h, _)| state.is_some_and(|s| s.held && h.held));
            *slot = match (state, kept) {
                (Some(s), Some((_, at))) => Some((s, at)),
                (Some(s), None) => Some((s, Instant::now())),
                (None, _) => None,
            };
        }
    }

    /// Every running recording is paused: Pause reads Resume. False while none runs.
    pub fn record_paused(&self) -> bool {
        let running = [
            self.rec_state == rec_state::RECORDING,
            self.vertical_rec == VerticalOut::On,
        ];
        running.iter().any(|r| *r)
            && running
                .iter()
                .zip(&self.rec_pause)
                .all(|(r, p)| !r || p.is_some_and(|(p, _)| p.paused))
    }

    /// How long the main recording's pause has lasted, while it is paused.
    pub fn paused_for(&self) -> Option<Duration> {
        self.rec_pause[0]
            .filter(|(p, _)| p.paused)
            .map(|(_, at)| at.elapsed())
    }

    /// [`Update::RecordPause`]: a pause that goes on keeps when it began.
    fn record_pause(&mut self, states: [Option<RecordPause>; 2]) {
        for (slot, state) in self.rec_pause.iter_mut().zip(states) {
            let kept = slot.filter(|(p, _)| state.is_some_and(|s| s.paused && p.paused));
            *slot = match (state, kept) {
                (Some(s), Some((_, at))) => Some((s, at)),
                (Some(s), None) => Some((s, Instant::now())),
                (None, _) => None,
            };
        }
    }

    /// Add a manual marker to every running recording (`marker.add`, Ctrl+Shift+M,
    /// the Outputs card and the status bar).
    pub fn add_marker(&mut self) {
        self.send(Command::AddMarker);
    }

    /// The marker notice's Undo: removes the marker it named from each recording.
    pub fn undo_marker(&mut self) {
        self.marker_note.clear();
        let placed = std::mem::take(&mut self.marker_undo);
        if !placed.is_empty() {
            self.send(Command::RemoveMarkers(placed));
        }
    }

    /// The marker notice closed (its time ran out, or Dismiss).
    pub fn dismiss_marker(&mut self) {
        self.marker_note.clear();
        self.marker_undo.clear();
    }

    /// [`Update::Markers`]: the counts, and a notice for a marker just added
    /// ("Marker 3 at 0:12:31").
    fn markers(
        &mut self,
        counts: [Option<u32>; 2],
        placed: Option<rbs_app::studio_host::MarkerNote>,
    ) {
        let main = counts[0].or(counts[1]);
        self.rec_markers = main.unwrap_or(0);
        if self.rec_markers > 0 {
            self.rec_markers_shown = true;
        }
        if let Some(note) = placed {
            let s = note.t_ns / 1_000_000_000;
            self.marker_note = format!(
                "{} at {}:{:02}:{:02}",
                note.label,
                s / 3600,
                (s / 60) % 60,
                s % 60
            );
            self.marker_undo = note.placed;
            self.marker_serial = self.marker_serial.wrapping_add(1);
        }
    }

    /// The encoder settings of an [`output`].
    fn encoding_of(&self, out: i32) -> Encoding {
        if out == output::DESTINATION
            && let Some(e) = self.dest_encoding()
        {
            return e;
        }
        if out == output::STREAM || out == output::DESTINATION {
            self.stream_form().encoding.clone()
        } else {
            self.record_form().encoding()
        }
    }

    /// The recording settings the Recording section shows: those of the picked canvas
    /// (the vertical one uses the main ones until its first change).
    fn record_form(&self) -> &RecordProfile {
        match self.settings_canvas {
            OutputCanvas::Main => &self.profile,
            OutputCanvas::Vertical => self.vertical_profile.as_ref().unwrap_or(&self.profile),
        }
    }

    /// The recording settings `c` records with.
    fn record_form_for(&self, c: OutputCanvas) -> &RecordProfile {
        match c {
            OutputCanvas::Main => &self.profile,
            OutputCanvas::Vertical => self.vertical_profile.as_ref().unwrap_or(&self.profile),
        }
    }

    /// The recording settings the Recording section changes; the vertical canvas's
    /// first change starts from a copy of the main ones.
    fn record_form_mut(&mut self) -> &mut RecordProfile {
        match self.settings_canvas {
            OutputCanvas::Main => &mut self.profile,
            OutputCanvas::Vertical => self
                .vertical_profile
                .get_or_insert_with(|| vertical_recording_from_main(&self.profile)),
        }
    }

    /// The stream settings the Stream section shows: those of the picked canvas.
    fn stream_form(&self) -> &StreamProfile {
        match self.settings_canvas {
            OutputCanvas::Main => &self.stream,
            OutputCanvas::Vertical => self.vertical_stream.as_ref().unwrap_or(&self.no_stream),
        }
    }

    /// The stream settings the Stream section changes.
    fn stream_form_mut(&mut self) -> &mut StreamProfile {
        match self.settings_canvas {
            OutputCanvas::Main => &mut self.stream,
            OutputCanvas::Vertical => self.vertical_stream.get_or_insert_with(StreamProfile::new),
        }
    }

    /// The Settings sections show the canvas picked in their selector (0: main,
    /// 1: vertical); the vertical one only while it exists.
    pub fn set_settings_canvas(&mut self, i: i32) {
        self.commit_server();
        self.settings_canvas = match i {
            1 if self.vertical.is_some() => OutputCanvas::Vertical,
            _ => OutputCanvas::Main,
        };
        // The editor belongs to the canvas it was opened on.
        self.dest_editor = None;
        self.folder_serial += 1;
        self.server_serial += 1;
        self.key_serial += 1;
    }

    /// The picked encoder's place in the list (0: automatic, also when the saved one is
    /// not on this system).
    fn encoder_index(&self, e: &Encoding) -> usize {
        e.encoder
            .as_ref()
            .and_then(|id| self.encoders.iter().position(|x| x.id == *id))
            .map_or(0, |i| i + 1)
    }

    /// The encoder's name in summaries.
    fn encoder_name(&self, e: &Encoding) -> String {
        match self.encoder_index(e) {
            0 => "best encoder".to_owned(),
            i => self
                .encoders
                .get(i - 1)
                .map_or_else(String::new, |x| x.name.clone()),
        }
    }

    /// The picked encoder's adapter id, `None` for automatic.
    fn encoder_id(&self, e: &Encoding) -> Option<String> {
        match self.encoder_index(e) {
            0 => None,
            i => self.encoders.get(i - 1).map(|x| x.id.clone()),
        }
    }

    /// What the picked encoder can do; with automatic choice, what any encoder can do.
    fn options(&self, e: &Encoding) -> EncoderOptions {
        match self.encoder_index(e) {
            0 => EncoderOptions::union(self.encoders.iter().map(|e| &e.options)),
            i => self
                .encoders
                .get(i - 1)
                .map(|e| e.options.clone())
                .unwrap_or_default(),
        }
    }

    /// The encoder fields of an [`output`]'s form, for its settings and encoder.
    fn form(&self, out: i32) -> EncoderForm {
        let e = self.encoding_of(out);
        if out == output::STREAM || out == output::DESTINATION {
            EncoderForm::for_stream(&e, &self.options(&e))
        } else {
            EncoderForm::new(&e, &self.options(&e))
        }
    }

    /// The video bitrates offered: the presets, and the saved one if it is not one.
    fn video_options(e: &Encoding) -> Vec<u32> {
        let mut v = VIDEO_KBPS.to_vec();
        if !v.contains(&e.video_kbps) {
            v.push(e.video_kbps);
            v.sort_unstable();
        }
        v
    }

    /// Video codecs the settings control offers. A stream stays H.264: RTMP and
    /// MPEG-TS do not carry HEVC or AV1. A recording lists HEVC and AV1 when an
    /// encoder on this computer does, and keeps a saved codec visible.
    fn video_codecs(&self, out: i32, e: &Encoding) -> Vec<VideoCodec> {
        if out == output::STREAM || out == output::DESTINATION {
            return vec![VideoCodec::H264];
        }
        let mut list = vec![VideoCodec::H264];
        let have = &self.options(e).codecs;
        if have.iter().any(|c| c == "hevc") {
            list.push(VideoCodec::Hevc);
        }
        if have.iter().any(|c| c == "av1") {
            list.push(VideoCodec::Av1);
        }
        if !list.contains(&e.video_codec) {
            list.push(e.video_codec);
        }
        list
    }

    /// The encoded picture of an [`output`]: its stored output size, or this
    /// settings canvas when the size is the same as the canvas.
    fn resolved_output_size(&self, out: i32) -> (u32, u32) {
        let canvas = self.settings_canvas_size();
        let saved = if out == output::STREAM {
            self.stream_form().output_size
        } else {
            self.recording_output_size()
        };
        saved.map(OutputSize::pair).unwrap_or(canvas)
    }

    /// The recommended video bitrate when the chosen CBR rate or VBR target is
    /// below it, otherwise 0 (no warning, including constant quality).
    fn bitrate_warning_kbps(&self, out: i32, e: &Encoding) -> i32 {
        if e.rate_control == RateMode::ConstantQuality {
            return 0;
        }
        let (w, h) = self.resolved_output_size(out);
        let Some(recommended) = recommended_video_kbps(w, h, self.canvas.fps, e.video_codec) else {
            return 0;
        };
        if e.video_kbps < recommended {
            i32::try_from(recommended).unwrap_or(0)
        } else {
            0
        }
    }

    /// What the `EncoderFields` of an [`output`] show.
    fn encoder_data(&self, out: i32) -> EncoderData {
        let e = self.encoding_of(out);
        let form = self.form(out);
        let mut encoders = vec!["Automatic (best available)".to_owned()];
        encoders.extend(self.encoders.iter().map(|e| e.name.clone()));
        let video = Self::video_options(&e);
        let (rate_modes, rate_mode) = choices(&form.rate_modes);
        let (peaks, peak) = choices(&form.peaks);
        let (qualities, quality) = choices(&form.qualities);
        let (keyframes, keyframe) = choices(&form.keyframes);
        let (presets, preset) = choices(&form.presets);
        let (profiles, profile) = choices(&form.profiles);
        let (b_frames, b_frame) = choices(&form.b_frames);
        let codecs = self.video_codecs(out, &e);
        let codec_index = codecs.iter().position(|c| *c == e.video_codec).unwrap_or(0);
        let (out_w, out_h) = self.resolved_output_size(out);
        let defaults = Self::encoder_defaults(out, &form, &video, &codecs);
        EncoderData {
            defaults,
            codecs: strings(codecs.iter().map(|c| c.label().to_owned())),
            codec: codec_index as i32,
            encoders: strings(encoders),
            encoder: self.encoder_index(&e) as i32,
            video_rates: strings(video.iter().map(|k| kbps(*k))),
            video_rate: video.iter().position(|k| *k == e.video_kbps).unwrap_or(0) as i32,
            audio_rates: strings(AUDIO_KBPS.iter().map(|k| kbps(*k))),
            audio_rate: AUDIO_KBPS
                .iter()
                .position(|k| *k == e.audio_kbps)
                .unwrap_or(0) as i32,
            rate_modes,
            rate_mode,
            rate_kind: match e.rate_control {
                RateMode::Cbr => 0,
                RateMode::Vbr => 1,
                RateMode::ConstantQuality => 2,
            },
            bitrate_label: form.bitrate_label.into(),
            peaks,
            peak,
            qualities,
            quality,
            padding: e.cbr_padding,
            padding_available: form.padding_available,
            keyframes,
            keyframe,
            presets,
            preset,
            profiles,
            profile,
            b_frames,
            b_frame,
            b_frames_note: form.b_frames_note.unwrap_or_default().into(),
            video_kbps: i32::try_from(e.video_kbps).unwrap_or(0),
            recommended_kbps: self.bitrate_warning_kbps(out, &e),
            out_width: i32::try_from(out_w).unwrap_or(0),
            out_height: i32::try_from(out_h).unwrap_or(0),
            out_fps: i32::try_from(self.canvas.fps).unwrap_or(0),
            delivery: match e.delivery {
                Delivery::Video => 0,
                Delivery::Screen => 1,
            },
            open_shadows: e.open_shadows,
        }
    }

    /// The default option of each encoder field of an [`output`], by its
    /// [`enc_field`] code, as an index into the options the window shows now; -1
    /// where that default is not offered or the field is on/off (owner decision
    /// 2026-11-14: a changed value shows a reset button).
    fn encoder_defaults(
        out: i32,
        form: &EncoderForm,
        video: &[u32],
        codecs: &[VideoCodec],
    ) -> ModelRc<i32> {
        let d = if out == output::STREAM {
            StreamProfile::new().encoding
        } else {
            RecordProfile::default().encoding()
        };
        fn at<T: PartialEq>(items: &[(String, T)], v: &T) -> i32 {
            items
                .iter()
                .position(|(_, x)| x == v)
                .map_or(-1, |i| i32::try_from(i).unwrap_or(-1))
        }
        fn pos<T: PartialEq>(items: &[T], v: &T) -> i32 {
            items
                .iter()
                .position(|x| x == v)
                .map_or(-1, |i| i32::try_from(i).unwrap_or(-1))
        }
        let mut v = vec![-1; 14];
        // Automatic is always the first encoder.
        v[enc_field::ENCODER as usize] = if d.encoder.is_none() { 0 } else { -1 };
        v[enc_field::VIDEO_RATE as usize] = pos(video, &d.video_kbps);
        v[enc_field::AUDIO_RATE as usize] = pos(&AUDIO_KBPS, &d.audio_kbps);
        v[enc_field::RATE_MODE as usize] = at(&form.rate_modes.items, &d.rate_control);
        v[enc_field::PEAK as usize] = at(&form.peaks.items, &d.max_video_kbps);
        v[enc_field::QUALITY as usize] = at(&form.qualities.items, &d.quality);
        v[enc_field::KEYFRAME as usize] = at(&form.keyframes.items, &d.keyframe_seconds);
        v[enc_field::PRESET as usize] = at(&form.presets.items, &d.preset);
        v[enc_field::PROFILE as usize] = at(&form.profiles.items, &d.profile);
        v[enc_field::B_FRAMES as usize] = at(&form.b_frames.items, &d.b_frames);
        v[enc_field::VIDEO_CODEC as usize] = pos(codecs, &d.video_codec);
        v[enc_field::DELIVERY as usize] = match d.delivery {
            Delivery::Video => 0,
            Delivery::Screen => 1,
        };
        ModelRc::new(VecModel::from(v))
    }

    /// An encoder field of an [`output`] was picked ([`enc_field`] codes); the
    /// setting is saved at once.
    pub fn set_encoding(&mut self, out: i32, field: i32, value: i32) {
        let mut e = self.encoding_of(out);
        let form = self.form(out);
        let changed = match field {
            enc_field::ENCODER => match value {
                0 => {
                    e.encoder = None;
                    true
                }
                i => match self.encoders.get(i as usize - 1) {
                    Some(x) => {
                        e.encoder = Some(x.id.clone());
                        true
                    }
                    None => false,
                },
            },
            enc_field::VIDEO_RATE => Self::video_options(&e)
                .get(value as usize)
                .copied()
                .map(|k| e.video_kbps = k)
                .is_some(),
            enc_field::AUDIO_RATE => AUDIO_KBPS
                .get(value as usize)
                .map(|k| e.audio_kbps = *k)
                .is_some(),
            enc_field::RATE_MODE => form
                .rate_modes
                .get(value)
                .map(|m| e.rate_control = m)
                .is_some(),
            enc_field::PEAK => form
                .peaks
                .get(value)
                .map(|k| e.max_video_kbps = k)
                .is_some(),
            enc_field::QUALITY => form.qualities.get(value).map(|q| e.quality = q).is_some(),
            enc_field::PADDING => {
                e.cbr_padding = value != 0;
                true
            }
            enc_field::KEYFRAME => form
                .keyframes
                .get(value)
                .map(|s| e.keyframe_seconds = s)
                .is_some(),
            enc_field::PRESET => form.presets.get(value).map(|p| e.preset = p).is_some(),
            enc_field::PROFILE => form.profiles.get(value).map(|p| e.profile = p).is_some(),
            enc_field::B_FRAMES => form.b_frames.get(value).map(|n| e.b_frames = n).is_some(),
            enc_field::DELIVERY => match value {
                0 => {
                    e.delivery = Delivery::Video;
                    true
                }
                1 => {
                    e.delivery = Delivery::Screen;
                    true
                }
                _ => false,
            },
            enc_field::OPEN_SHADOWS => {
                e.open_shadows = value != 0;
                true
            }
            enc_field::VIDEO_CODEC => {
                match self.video_codecs(out, &e).get(value as usize).copied() {
                    Some(codec) => {
                        e.video_codec = codec;
                        if !codec.allows_profile(e.profile.as_deref()) {
                            e.profile = None;
                        }
                        true
                    }
                    None => false,
                }
            }
            _ => false,
        };
        if !changed {
            return;
        }
        if out == output::DESTINATION {
            self.dest_set_encoding(e);
        } else if out == output::STREAM {
            self.stream_form_mut().encoding = e;
            self.save_stream_form();
        } else {
            self.record_form_mut().set_encoding(e);
            self.save_profile_form();
        }
    }

    /// Starts recording with the output settings.
    pub fn record(&mut self) {
        // A running stream does not stop it: both run at once (ADR-0047).
        if self.rec_state != rec_state::OFF {
            return;
        }
        if let Some(why) = self.recording_blocked(false) {
            self.set_note(why, true);
            return;
        }
        let p = &self.profile;
        if let Some(why) = p.problem() {
            self.set_note(host_text(&why), true);
            return;
        }
        self.rec_file_audio = p.format.is_audio_only();
        self.rec_state = rec_state::STARTING;
        self.set_note(String::new(), false);
        self.start_output(true, rbs_api::types::OutputTarget::Main);
    }

    pub fn stop_recording(&mut self) {
        if self.rec_state == rec_state::RECORDING {
            self.rec_state = rec_state::STOPPING;
            self.stop_output(true, rbs_api::types::OutputTarget::Main);
        }
    }

    /// The folder field was confirmed.
    pub fn set_folder(&mut self, text: &str) {
        let folder = PathBuf::from(text.trim());
        if folder.is_absolute() {
            self.record_form_mut().folder = folder;
            self.save_profile_form();
        } else {
            self.profile_note = "The folder must be a full path, for example C:\\Videos.".into();
        }
        // The field shows the folder in use (also after a refused entry).
        self.folder_serial += 1;
    }

    /// Video (0) or Audio (1). The container of that category is restored.
    pub fn set_media(&mut self, i: i32) {
        self.record_form_mut().use_media(i != 0);
        self.save_profile_form();
    }

    /// A container in the current category was picked.
    pub fn set_container(&mut self, i: i32) {
        let format = self.record_form().format;
        if let Some(f) = format.category().get(i as usize) {
            self.record_form_mut().use_format(*f);
            self.save_profile_form();
        }
    }

    /// The sample width of a WAV or FLAC recording was picked (0 is 16-bit).
    pub fn set_bit_depth(&mut self, i: i32) {
        let format = self.record_form().format;
        if let Some(bits) = format.widths().get(i as usize) {
            self.record_form_mut().bit_depth = *bits;
            self.save_profile_form();
        }
    }

    /// The editor project written when the recording stops (ADR-0089 decision 10):
    /// 0 off, 1 FCP7 XML (DaVinci Resolve, Premiere Pro), 2 FCPXML (Final Cut Pro).
    pub fn set_editor_project(&mut self, i: i32) {
        let project = match i {
            1 => Some(EditorProject::Xmeml),
            2 => Some(EditorProject::Fcpxml),
            _ => None,
        };
        self.record_form_mut().editor_project = project;
        self.save_profile_form();
    }

    /// The marker lead in seconds (ADR-0089 decision 4), kept within 0 to 30 s.
    pub fn set_marker_lead(&mut self, seconds: f32) {
        if !seconds.is_finite() {
            return;
        }
        let max = MAX_MARKER_LEAD_MS as f32;
        // In range by the clamp, so the cast cannot wrap.
        let ms = (seconds * 1000.0).round().clamp(0.0, max) as u32;
        self.record_form_mut().markers.lead_ms = ms;
        self.save_profile_form();
    }

    /// An automatic marker switch: 0 scene changes, 1 stream start and end, 2 pauses
    /// in the editor project (ADR-0089 decision 3, ADR-0124 decision 10).
    pub fn set_marker_option(&mut self, which: i32, on: bool) {
        let m = &mut self.record_form_mut().markers;
        match which {
            0 => m.scene_changes = on,
            1 => m.stream_events = on,
            2 => m.pause_markers = on,
            _ => return,
        }
        self.save_profile_form();
    }

    /// Why Record is refused before it asks the host. A WAV or FLAC profile does
    /// not need a video encoder. `vertical` is the vertical canvas's recording.
    pub fn recording_blocked(&self, vertical: bool) -> Option<String> {
        let canvas = if vertical {
            OutputCanvas::Vertical
        } else {
            OutputCanvas::Main
        };
        if self.record_form_for(canvas).format.is_audio_only() {
            None
        } else {
            self.cannot_record.clone()
        }
    }

    /// The canvas whose Recording and Stream sections are showing, in pixels.
    fn settings_canvas_size(&self) -> (u32, u32) {
        match self.settings_canvas {
            OutputCanvas::Vertical => self
                .vertical
                .map(|v| (v.size.width, v.size.height))
                .unwrap_or((self.canvas.width, self.canvas.height)),
            OutputCanvas::Main => (self.canvas.width, self.canvas.height),
        }
    }

    /// The output size the Recording section shows. A vertical canvas with no
    /// section of its own is the vertical canvas, not the main recording's size.
    fn recording_output_size(&self) -> Option<OutputSize> {
        match self.settings_canvas {
            OutputCanvas::Main => self.profile.output_size,
            OutputCanvas::Vertical => self.vertical_profile.as_ref().and_then(|p| p.output_size),
        }
    }

    /// An Output size row was picked. Saved for the next recording or stream; the
    /// studio is not restarted and scene items stay where they are (ADR-0102).
    pub fn set_output_size(&mut self, out: i32, index: i32) {
        let canvas = self.settings_canvas_size();
        let current = if out == output::STREAM {
            self.stream_form().output_size
        } else {
            self.recording_output_size()
        };
        let Some(picked) = output_size_options(canvas, current)
            .get(index as usize)
            .map(|o| o.size)
        else {
            return;
        };
        if picked == current {
            return;
        }
        self.store_output_size(out, picked);
    }

    /// A long side was typed. The short side is the canvas-aspect fit. The canvas's
    /// own long side stores "Same as canvas".
    pub fn set_output_long_side(&mut self, out: i32, long: f32) {
        let canvas = self.settings_canvas_size();
        let Some(long) = whole_side(long) else {
            self.output_size_note(out, "Long side must be a whole number of pixels.".into());
            return;
        };
        if !long.is_multiple_of(2) {
            self.output_size_note(
                out,
                format!("Long side {long} must be even, from 2 to 7680."),
            );
            return;
        }
        let canvas_long = canvas.0.max(canvas.1);
        let picked = if long == canvas_long {
            None
        } else {
            match fit_output_size(long, canvas) {
                Some(size) => Some(size),
                None => {
                    self.output_size_note(
                        out,
                        format!(
                            "Long side {long} does not fit this canvas: both sides must be from 2 to 7680."
                        ),
                    );
                    return;
                }
            }
        };
        let current = if out == output::STREAM {
            self.stream_form().output_size
        } else {
            self.recording_output_size()
        };
        if picked == current {
            self.output_size_note(out, String::new());
            return;
        }
        self.store_output_size(out, picked);
    }

    /// Same as canvas stores no size. Turning it off picks 1080p when that differs
    /// from the canvas, otherwise the next prepared size that does.
    pub fn set_output_same(&mut self, out: i32, on: bool) {
        let canvas = self.settings_canvas_size();
        let current = if out == output::STREAM {
            self.stream_form().output_size
        } else {
            self.recording_output_size()
        };
        if on {
            if current.is_none() {
                return;
            }
            self.store_output_size(out, None);
            return;
        }
        if current.is_some() {
            return;
        }
        for long in [1920, 1280, 3840, 2560] {
            if let Some(size) = fit_output_size(long, canvas)
                && size.pair() != canvas
            {
                self.store_output_size(out, Some(size));
                return;
            }
        }
        self.output_size_note(out, "This canvas has no other prepared size.".into());
    }

    fn store_output_size(&mut self, out: i32, picked: Option<OutputSize>) {
        if out == output::STREAM {
            self.stream_form_mut().output_size = picked;
            self.save_stream_form();
        } else {
            self.record_form_mut().output_size = picked;
            self.save_profile_form();
        }
    }

    fn output_size_note(&mut self, out: i32, text: String) {
        if out == output::STREAM {
            self.stream_note = text;
        } else {
            self.profile_note = text;
        }
    }

    /// Goes live with the stream settings: the host reads the key from the store.
    pub fn go_live(&mut self) {
        if self.st_state != st_state::OFF {
            return;
        }
        self.commit_server();
        let fail = |ui: &mut Self, why: String| {
            ui.st_note = why;
            ui.st_bad = true;
        };
        if self.cannot_record.is_some() {
            // Live controls already say why (the button is disabled).
            return;
        }
        let request = match self.stream_request(OutputCanvas::Main) {
            Ok(r) => r,
            Err((why, setup)) => {
                fail(self, why);
                self.st_setup_note = setup;
                return;
            }
        };
        self.st_setup_note = false;
        let host = stream_profile::parse_server(&request.url)
            .map(|s| s.host)
            .unwrap_or_default();
        self.st_state = st_state::STARTING;
        self.st_live = Some((host, Instant::now()));
        self.st_link = Link::default();
        self.st_note.clear();
        self.st_bad = false;
        self.start_output(false, rbs_api::types::OutputTarget::Main);
    }

    /// Ends the stream (the panel asked first).
    pub fn end_stream(&mut self) {
        if self.st_state == st_state::LIVE || self.st_state == st_state::STARTING {
            self.st_state = st_state::ENDING;
            self.stop_output(false, rbs_api::types::OutputTarget::Main);
        }
    }

    /// Whether Record or Go live also acts on the vertical canvas now: its flag is on
    /// and a vertical canvas exists (ADR-0111 decisions 2 and 5).
    pub fn with_vertical(&self, kind: OutputKind) -> bool {
        let both = match kind {
            OutputKind::Record => true,
            // The with-main choice of streams needs both canvases (ADR-0148 decision 8).
            OutputKind::Stream => {
                self.stream_shows(OutputCanvas::Main) && self.stream_shows(OutputCanvas::Vertical)
            }
        };
        both && vertical_outputs::resolve_toggle(kind, self.vertical_flags, self.vertical.is_some())
            == OutputTarget::All
    }

    /// Record, then the vertical recording when `with_vertical` (ADR-0111). A main
    /// recording that does not start starts nothing else. `Err`: why the vertical
    /// recording cannot start, for the error notice.
    pub fn record_all(&mut self, with_vertical: bool) -> Result<(), String> {
        self.record();
        if !with_vertical || self.rec_state == rec_state::OFF {
            return Ok(());
        }
        self.record_vertical()
    }

    /// Stop recording, and the vertical recording when `with_vertical`.
    pub fn stop_recording_all(&mut self, with_vertical: bool) {
        self.stop_recording();
        if with_vertical {
            self.stop_vertical_recording();
        }
    }

    /// Go live, then the vertical stream when `with_vertical` (ADR-0111). A vertical
    /// stream with no server saved is skipped without a notice (decision 2). `Err`: why
    /// the vertical stream cannot start.
    pub fn go_live_all(&mut self, with_vertical: bool) -> Result<(), String> {
        self.go_live();
        if !with_vertical || self.st_state == st_state::OFF || !self.vertical_stream_set_up() {
            return Ok(());
        }
        self.go_live_vertical()
    }

    /// End the stream, and the vertical stream when `with_vertical`.
    pub fn end_stream_all(&mut self, with_vertical: bool) {
        self.end_stream();
        if with_vertical {
            self.end_vertical_stream();
        }
    }

    /// The chip of the vertical recording beside Record (ADR-0111 decision 6): `None`
    /// while it does not run.
    pub fn vertical_rec_chip(&self) -> Option<VerticalChip> {
        let state = match self.vertical_rec {
            VerticalOut::Off => return None,
            VerticalOut::Starting => ChipState::Starting,
            VerticalOut::On => ChipState::Running,
            VerticalOut::Ending => ChipState::Ending,
        };
        Some(VerticalChip {
            state,
            elapsed: self.vertical_rec_since.map(|t| t.elapsed()),
        })
    }

    /// The chip of the vertical stream beside Go live: connecting until the server
    /// took it.
    pub fn vertical_st_chip(&self) -> Option<VerticalChip> {
        let state = match self.vertical_st {
            VerticalOut::Off => return None,
            VerticalOut::Starting => ChipState::Starting,
            VerticalOut::On if !self.vertical_st_connected => ChipState::Connecting,
            VerticalOut::On => ChipState::Running,
            VerticalOut::Ending => ChipState::Ending,
        };
        Some(VerticalChip {
            state,
            elapsed: self.vertical_st_since.map(|t| t.elapsed()),
        })
    }

    /// The vertical stream can go live: its first slot has a server, or another of
    /// its destinations is on ("Vertical stream not set up" otherwise, ADR-0148
    /// decision 6).
    pub fn vertical_stream_set_up(&self) -> bool {
        self.vertical_stream.as_ref().is_some_and(|p| {
            !p.server.trim().is_empty()
                || self
                    .destinations
                    .available(rbs_app::stream_destinations::Canvas::Vertical, p)
        })
    }

    /// Streaming is available on `c` (ADR-0148 decision 1): one of its existing
    /// destinations is on. A destinations section that did not load counts as
    /// available, so a load error never reads as "streaming is off".
    pub fn stream_available(&self, c: OutputCanvas) -> bool {
        use rbs_app::stream_destinations::Canvas;
        if !self.destinations_note.is_empty() {
            return true;
        }
        match c {
            OutputCanvas::Main => self.destinations.available(Canvas::Main, &self.stream),
            OutputCanvas::Vertical => {
                self.vertical.is_some()
                    && self
                        .vertical_stream
                        .as_ref()
                        .is_some_and(|p| self.destinations.available(Canvas::Vertical, p))
            }
        }
    }

    /// `c` shows its stream items (ADR-0148 decision 8): streaming is available on it,
    /// or its stream is not off (End stream and Hold never leave a running stream).
    pub fn stream_shows(&self, c: OutputCanvas) -> bool {
        self.stream_available(c)
            || match c {
                OutputCanvas::Main => self.st_state != st_state::OFF,
                OutputCanvas::Vertical => self.vertical_st.busy(),
            }
    }

    /// Either canvas shows its stream items: the frame's Go live shows.
    pub fn streaming_shows(&self) -> bool {
        self.stream_shows(OutputCanvas::Main) || self.stream_shows(OutputCanvas::Vertical)
    }

    /// The frame's Go live acts on the vertical canvas alone: only it shows stream
    /// items (ADR-0148 decision 8, "vertical only").
    pub fn go_live_is_vertical(&self) -> bool {
        !self.stream_shows(OutputCanvas::Main) && self.stream_shows(OutputCanvas::Vertical)
    }

    /// The request Go live of `c` sends (ADR-0148 decision 6): from the stream
    /// settings and the first destination's server while it exists and is on, else
    /// from the shared settings alone, the host taking each other destination's server.
    /// `Err((why, setup))`: why not, and whether it is a missing server or key.
    fn stream_request(&self, c: OutputCanvas) -> Result<StreamRequest, (String, bool)> {
        use rbs_app::stream_destinations::{Canvas, first_exists};
        let (p, canvas) = match c {
            OutputCanvas::Main => (&self.stream, Canvas::Main),
            OutputCanvas::Vertical => match &self.vertical_stream {
                Some(p) => (p, Canvas::Vertical),
                None => return Err((VERTICAL_SETUP.to_owned(), true)),
            },
        };
        if let Some(why) = p.problem() {
            return Err((host_text(&why), false));
        }
        let first_on = first_exists(p)
            && self
                .destinations
                .get(canvas.first())
                .is_none_or(|d| d.enabled);
        let encoder = self.encoder_id(&p.encoding);
        if first_on || !self.destinations.available(canvas, p) {
            if !first_exists(p) {
                return Err((rbs_app::host_text::streaming_off(), true));
            }
            if let Some(why) = p.missing() {
                return Err((host_text(&why), true));
            }
            return StreamRequest::from_profile(p, encoder).map_err(|why| (why.into_text(), false));
        }
        StreamRequest::from_settings(p, encoder).map_err(|why| (why.into_text(), false))
    }

    /// "Record vertical": records the vertical canvas with its own recording settings
    /// (the main ones until changed) to a file of its own (ADR-0093 decision 6). `Err`:
    /// why it cannot start, for a toast.
    pub fn record_vertical(&mut self) -> Result<(), String> {
        if self.vertical.is_none() || self.vertical_rec != VerticalOut::Off {
            return Ok(());
        }
        if let Some(why) = self.recording_blocked(true) {
            return Err(vertical_why(&why));
        }
        let p = self.record_form_for(OutputCanvas::Vertical);
        if let Some(why) = p.problem() {
            return Err(vertical_why(&host_text(&why)));
        }
        self.vertical_rec = VerticalOut::Starting;
        self.start_output(true, rbs_api::types::OutputTarget::Vertical);
        Ok(())
    }

    /// "Stop vertical recording".
    pub fn stop_vertical_recording(&mut self) {
        if self.vertical_rec == VerticalOut::On {
            self.vertical_rec = VerticalOut::Ending;
            self.stop_output(true, rbs_api::types::OutputTarget::Vertical);
        }
    }

    /// "Go live vertical": streams the vertical canvas to its own server with its own
    /// key (ADR-0093 decision 6). `Err`: why it cannot start, for a toast.
    pub fn go_live_vertical(&mut self) -> Result<(), String> {
        if self.vertical.is_none() || self.vertical_st != VerticalOut::Off {
            return Ok(());
        }
        if let Some(why) = &self.cannot_record {
            return Err(vertical_why(why));
        }
        match self.stream_request(OutputCanvas::Vertical) {
            Ok(_) => {}
            Err((_, true)) => return Err(vertical_why(VERTICAL_SETUP)),
            Err((why, false)) => return Err(vertical_why(&why)),
        }
        self.vertical_st = VerticalOut::Starting;
        self.start_output(false, rbs_api::types::OutputTarget::Vertical);
        Ok(())
    }

    /// Ends the vertical stream (the frame asked first).
    pub fn end_vertical_stream(&mut self) {
        if matches!(self.vertical_st, VerticalOut::On | VerticalOut::Starting) {
            self.vertical_st = VerticalOut::Ending;
            self.stop_output(false, rbs_api::types::OutputTarget::Vertical);
        }
    }

    /// The server field was confirmed.
    pub fn set_server(&mut self, text: &str) {
        self.server_draft = None;
        let url = text.trim();
        if url == self.stream_form().server {
            return;
        }
        if !url.is_empty()
            && let Err(why) = stream_profile::parse_server(url)
        {
            self.stream_note = why.to_string();
            // The field shows the server in use.
            self.server_serial += 1;
            return;
        }
        self.stream_form_mut().server = url.to_owned();
        self.server_serial += 1;
        self.save_stream_form();
    }

    /// The server field changed without being confirmed (Return, leaving the field).
    pub fn server_edited(&mut self, text: &str) {
        self.server_draft = Some(text.to_owned());
    }

    /// Confirms a server typed but not confirmed: closing Settings or pressing Go live
    /// keeps what the field shows.
    fn commit_server(&mut self) {
        if let Some(text) = self.server_draft.take() {
            self.set_server(&text);
        }
    }

    /// The key field was confirmed: the host saves it in the store.
    pub fn save_key(&mut self, text: &str) {
        let key = text.trim();
        if key.is_empty() || !self.stream_form_idle() {
            return;
        }
        let key = Some(Secret::new(key));
        self.send(match self.settings_canvas {
            OutputCanvas::Main => Command::SaveStreamKey(key),
            OutputCanvas::Vertical => Command::SaveVerticalStreamKey(key),
        });
    }

    /// "Remove key".
    pub fn remove_key(&mut self) {
        if self.stream_form_idle() {
            self.send(match self.settings_canvas {
                OutputCanvas::Main => Command::SaveStreamKey(None),
                OutputCanvas::Vertical => Command::SaveVerticalStreamKey(None),
            });
        }
    }

    /// No recording of the picked canvas runs: its settings can change.
    fn record_form_idle(&self) -> bool {
        match self.settings_canvas {
            OutputCanvas::Main => self.rec_state == rec_state::OFF,
            OutputCanvas::Vertical => !self.vertical_rec.busy(),
        }
    }

    /// No stream of the picked canvas runs: its settings can change.
    fn stream_form_idle(&self) -> bool {
        match self.settings_canvas {
            OutputCanvas::Main => self.st_state == st_state::OFF,
            OutputCanvas::Vertical => !self.vertical_st.busy(),
        }
    }

    /// "Record when the stream starts".
    pub fn set_auto_record(&mut self, on: bool) {
        self.stream_form_mut().auto_record = on;
        self.save_stream_form();
    }

    /// "While on hold": 0 Last frame, 1 Black, 2 A scene. It changes the next hold,
    /// so it is never disabled while live.
    pub fn set_hold_picture(&mut self, i: i32) {
        self.stream_form_mut().hold_picture = match i {
            1 => HoldPicture::Black,
            2 => HoldPicture::Scene,
            _ => HoldPicture::Freeze,
        };
        self.save_stream_form();
    }

    /// "Hold scene": the `i`th scene the settings' canvas may show (ADR-0124 phase
    /// 2b).
    pub fn set_hold_scene(&mut self, i: i32) {
        let c = slot_of(self.settings_canvas);
        let Some((id, _)) = usize::try_from(i)
            .ok()
            .and_then(|i| self.hold_scenes[c].get(i))
        else {
            return;
        };
        let id = id.get();
        self.stream_form_mut().hold_scene = Some(id);
        self.save_stream_form();
    }

    /// "Sound while on hold": 0 Silence, 1 The scene's sound.
    pub fn set_hold_sound(&mut self, i: i32) {
        self.stream_form_mut().hold_sound = if i == 1 {
            HoldSound::Scene
        } else {
            HoldSound::Silence
        };
        self.save_stream_form();
    }

    /// The Stream card's notice while a scene hold of the main stream fell back.
    fn hold_note(&self) -> &'static str {
        hold_note_text(self.st_hold[0].map(|(h, _)| h))
    }

    pub fn set_reconnect(&mut self, on: bool) {
        self.stream_form_mut().reconnect = on;
        self.save_stream_form();
    }

    /// The SRT latencies offered: the default, the presets and a saved other one.
    fn latencies(&self) -> Vec<Option<u16>> {
        let mut v: Vec<Option<u16>> = std::iter::once(None)
            .chain(SRT_LATENCIES_MS.iter().map(|ms| Some(*ms)))
            .collect();
        let saved = self.stream_form().srt_latency_ms;
        if !v.contains(&saved) {
            v.push(saved);
        }
        v
    }

    pub fn set_latency(&mut self, i: i32) {
        if let Some(ms) = self.latencies().get(i as usize).copied() {
            self.stream_form_mut().srt_latency_ms = ms;
            self.save_stream_form();
        }
    }

    /// Saves the stream settings the Stream section changed.
    fn save_stream_form(&mut self) {
        match self.settings_canvas {
            OutputCanvas::Main => self.save_stream(),
            OutputCanvas::Vertical => self.save_vertical_stream(),
        }
    }

    /// Saves the vertical stream settings (`stream-vertical`) and hands them to the
    /// studio.
    fn save_vertical_stream(&mut self) {
        let Some(v) = self.vertical_stream.clone() else {
            return;
        };
        self.stream_note = match self.user.set_section(STREAM_VERTICAL, &v) {
            Ok(()) => String::new(),
            Err(e) => format!("The vertical stream settings could not be saved: {e}"),
        };
        self.send(Command::SetVerticalStreamProfile(Some(v)));
    }

    /// Saves the recording settings the Recording section changed.
    fn save_profile_form(&mut self) {
        match self.settings_canvas {
            OutputCanvas::Main => self.save_profile(),
            OutputCanvas::Vertical => {
                let Some(v) = self.vertical_profile.clone() else {
                    return;
                };
                self.profile_note = match self.user.set_section(RECORDING_VERTICAL, &v) {
                    Ok(()) => String::new(),
                    Err(e) => format!("The vertical recording settings could not be saved: {e}"),
                };
                self.send(Command::SetVerticalProfile(Some(v)));
            }
        }
    }

    /// Saves the stream destinations section (ADR-0127) and hands it to the control
    /// thread.
    fn save_destinations(&mut self) {
        if let Err(e) = self
            .user
            .set_section(rbs_app::stream_destinations::SECTION, &self.destinations)
        {
            self.stream_note = format!("The stream destinations could not be saved: {e}");
        }
        self.send(Command::SetStreamDestinations(
            self.destinations.clone(),
            !self.destinations_note.is_empty(),
        ));
    }

    fn save_stream(&mut self) {
        self.stream_note = match self.user.set_section(STREAM, &self.stream) {
            Ok(()) => String::new(),
            Err(e) => format!("The stream settings could not be saved: {e}"),
        };
        // The control thread keeps a copy for `stream.start` (control API).
        self.send(Command::SetStreamProfile(self.stream.clone()));
    }

    /// The stream's duration so far and its server's host, while one runs.
    pub fn streaming_for(&self) -> Option<(Duration, String, bool)> {
        if self.st_state == st_state::OFF {
            return None;
        }
        self.st_live
            .as_ref()
            .map(|(host, since)| (since.elapsed(), host.clone(), self.st_link.connected))
    }

    /// The stream's state in words for Live controls.
    fn stream_text(&self) -> String {
        let host = self
            .st_live
            .as_ref()
            .map(|(h, _)| h.clone())
            .unwrap_or_default();
        match self.st_state {
            st_state::STARTING => format!("Connecting to {host}…"),
            st_state::LIVE if self.st_link.connected => format!("Live on {host}"),
            st_state::LIVE if self.st_link.reconnect_attempts > 0 => format!(
                "Not connected to {host}, trying again (attempt {})",
                self.st_link.reconnect_attempts
            ),
            st_state::LIVE => format!("Connecting to {host}…"),
            st_state::ENDING => "Ending the stream…".to_owned(),
            // What is still missing, nothing once all is set.
            _ if self.st_setup_note => rbs_app::host_text::or_empty(self.stream.missing()),
            _ => self.st_note.clone(),
        }
    }

    /// The note asked for settings that are all set now (Live controls then show
    /// neither a note nor "Stream settings").
    fn setup_note_stale(&self) -> bool {
        self.st_setup_note && self.stream.missing().is_none()
    }

    fn push_stream(&self, g: &Globals<'_>) {
        let g = &g.outputs;
        // The live controls show the main stream; the section's fields the picked
        // canvas's settings.
        let st = self.stream_form();
        g.set_st_state(self.st_state);
        g.set_st_connected(self.st_state == st_state::LIVE && self.st_link.connected);
        g.set_st_text(self.stream_text().into());
        g.set_st_bad(
            self.st_state == st_state::OFF
                && self.rec_state == rec_state::OFF
                && self.st_bad
                && !self.setup_note_stale(),
        );
        // Only while the main canvas streams and Go live would ask for a server or a
        // key (ADR-0148: an empty first slot beside other destinations needs none).
        g.set_st_needs_setup(
            self.st_state == st_state::OFF
                && self.stream_shows(OutputCanvas::Main)
                && self
                    .stream_request(OutputCanvas::Main)
                    .is_err_and(|(_, setup)| setup),
        );
        // End stream also ends the vertical stream: the question names both (ADR-0111).
        g.set_st_end_both(self.with_vertical(OutputKind::Stream) && self.vertical_st.on());
        if g.get_st_server_serial() != self.server_serial as i32 {
            g.set_st_server(st.server.as_str().into());
            g.set_st_server_serial(self.server_serial as i32);
        }
        g.set_st_key_saved(st.key_saved);
        g.set_st_key_place(self.key_hint.as_str().into());
        g.set_st_key_serial(self.key_serial as i32);
        g.set_st_reconnect(st.reconnect);
        g.set_st_auto_record(st.auto_record);
        g.set_st_hold_picture(match st.hold_picture {
            HoldPicture::Black => 1,
            HoldPicture::Scene => 2,
            _ => 0,
        });
        let scenes = &self.hold_scenes[slot_of(self.settings_canvas)];
        g.set_st_hold_scenes(strings(scenes.iter().map(|(_, n)| n.clone())));
        g.set_st_hold_scene(
            st.hold_scene
                .and_then(|id| scenes.iter().position(|(s, _)| s.get() == id))
                .map_or(-1, |i| i as i32),
        );
        g.set_st_hold_sound_scene(st.hold_sound == HoldSound::Scene);
        let record = self.record_form_for(self.settings_canvas).encoding();
        let same_encoder = self.encoder_id(&record) == self.encoder_id(&st.encoding);
        g.set_st_auto_record_note(
            stream_profile::auto_record_note(&record, &st.encoding, same_encoder).into(),
        );
        let parsed = st.parsed();
        g.set_st_srt(
            parsed
                .as_ref()
                .is_some_and(|s| s.protocol == stream_profile::Protocol::Srt),
        );
        let latencies = self.latencies();
        g.set_st_latencies(strings(latencies.iter().map(|ms| match ms {
            None => format!("Default ({SRT_DEFAULT_LATENCY_MS} ms)"),
            Some(ms) => format!("{ms} ms"),
        })));
        g.set_st_latency(
            latencies
                .iter()
                .position(|ms| *ms == st.srt_latency_ms)
                .unwrap_or(0) as i32,
        );
        g.set_st_enc(self.encoder_data(output::STREAM));
        let st_canvas = self.settings_canvas_size();
        let st_sizes = output_size_options(st_canvas, st.output_size);
        let st_nest = output_nest(&st_sizes, st.output_size, st_canvas);
        g.set_st_same(st_nest.same);
        g.set_st_bands(choice_model(&st_nest.bands));
        g.set_st_extras(choice_model(&st_nest.extras));
        g.set_st_choice(st_nest.index);
        g.set_st_value(st_nest.value.into());
        g.set_st_long(output_long_side(st.output_size, st_canvas) as i32);
        g.set_st_note(self.stream_note.as_str().into());
        let summary = match &parsed {
            None => "No server yet".to_owned(),
            Some(server) => format!(
                "{} · {} · {} · {} · audio {} kbit/s",
                server.protocol.label(),
                st.server,
                self.encoder_name(&st.encoding),
                st.encoding.video_summary(),
                st.encoding.audio_kbps
            ),
        };
        g.set_st_summary(summary.into());
        match &parsed {
            None => {
                g.set_st_kind("No server yet".into());
                g.set_st_where(String::new().into());
                g.set_st_encoder_name(String::new().into());
                g.set_st_video_line(String::new().into());
                g.set_st_audio_line(String::new().into());
            }
            Some(server) => {
                g.set_st_kind(server.protocol.label().into());
                g.set_st_where(st.server.clone().into());
                g.set_st_encoder_name(self.encoder_name(&st.encoding).into());
                g.set_st_video_line(st.encoding.video_summary().into());
                g.set_st_audio_line(format!("{} kbit/s", st.encoding.audio_kbps).into());
            }
        }
    }

    fn stream_update(&mut self, u: StreamUpdate, out: &mut Applied) {
        match u {
            StreamUpdate::Started {
                url,
                video_encoder,
                audio_encoder,
            } => {
                rbs_core::info!(
                    Area::Stream,
                    "streaming to {url} (video: {video_encoder}, audio: {})",
                    audio_encoder.as_deref().unwrap_or("none")
                );
                if self.st_state == st_state::OFF {
                    // A control API client went live: show it as if Go live was pressed.
                    let host = stream_profile::parse_server(&url)
                        .map(|s| s.host)
                        .unwrap_or_default();
                    self.st_live = Some((host, Instant::now()));
                    self.st_link = Link::default();
                    self.st_note.clear();
                    self.st_bad = false;
                    self.st_setup_note = false;
                }
                self.st_state = st_state::LIVE;
                if let Some((_, since)) = &mut self.st_live {
                    *since = Instant::now();
                }
                self.silent_start(1, out);
            }
            // A control API client went live first while Go live was on its way: the
            // stream that runs is shown already.
            StreamUpdate::NotStarted(why) if self.st_state != st_state::STARTING => {
                rbs_core::warn!(Area::Stream, "go live refused: {why}");
            }
            StreamUpdate::NotStarted(why) => {
                rbs_core::error!(Area::Stream, "the stream did not start: {why}");
                self.silence_checked = [false; 2];
                self.st_state = st_state::OFF;
                self.st_live = None;
                self.st_note = format!("The stream did not start: {why}");
                self.st_bad = true;
            }
            StreamUpdate::NoKey => {
                rbs_core::error!(Area::Stream, "the stream did not start: no stream key");
                self.silence_checked = [false; 2];
                self.st_state = st_state::OFF;
                self.st_live = None;
                // The store has none (removed outside RBS): the settings say so too.
                self.stream.key_saved = false;
                self.save_stream();
                self.st_note =
                    "The stream did not start: no stream key is saved. Enter it in Settings, Stream."
                        .into();
                self.st_bad = true;
                self.st_setup_note = true;
            }
            StreamUpdate::Link(link) => {
                if link.connected != self.st_link.connected {
                    rbs_core::info!(
                        Area::Stream,
                        "stream {} (connected {} times, {} reconnect attempts)",
                        if link.connected {
                            "connected"
                        } else {
                            "not connected"
                        },
                        link.connects,
                        link.reconnect_attempts
                    );
                }
                self.st_link = link;
            }
            StreamUpdate::Ended {
                failure,
                frames,
                dropped,
                connects,
            } => {
                self.st_hold[0] = None;
                let duration = self
                    .st_live
                    .take()
                    .map(|(_, since)| since.elapsed())
                    .unwrap_or_default();
                // The user, or a control API client (`stream.stop`), ended it: only a
                // stream asked to end has no failure.
                let asked = self.st_state == st_state::ENDING || failure.is_none();
                self.st_state = st_state::OFF;
                self.st_link = Link::default();
                destinations::log_stream_ended(frames, dropped, connects, failure.as_ref());
                let secs = duration.as_secs();
                let time = if secs >= 3600 {
                    format!("{}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60)
                } else {
                    format!("{}:{:02}", secs / 60, secs % 60)
                };
                match failure {
                    None if connects == 0 && asked => {
                        self.st_note = "The stream ended before it reached the server.".into();
                        self.st_bad = false;
                    }
                    None if connects == 0 => {
                        self.st_note = "The stream ended without ever reaching the server.".into();
                        self.st_bad = true;
                    }
                    None => {
                        let mut note = format!("The stream ended after {time}.");
                        if dropped > 0 {
                            note.push_str(&format!(" {dropped} frames or packets were dropped."));
                        }
                        self.st_note = note;
                        self.st_bad = false;
                    }
                    Some(why) => {
                        let text = if connects == 0 {
                            format!("The stream never reached the server: {why}")
                        } else {
                            format!("The stream stopped after {time}: {why}")
                        };
                        out.error = Some(text.clone());
                        self.st_note = text;
                        self.st_bad = true;
                    }
                }
            }
        }
    }

    fn save_profile(&mut self) {
        self.profile_note = match self.user.set_section(RECORDING, &self.profile) {
            Ok(()) => String::new(),
            Err(e) => format!("The recording settings could not be saved: {e}"),
        };
        // The control thread keeps a copy for control API clients (ADR-0044).
        self.send(Command::SetProfile(self.profile.clone()));
    }

    /// The canvas tiles for the current orientation: the broadcast sizes, and the
    /// main display when it is not already one of them. A custom size is only the
    /// fields, so it is absent here.
    fn canvas_tiles(&self) -> Vec<CanvasTile> {
        let portrait = self.canvas.height > self.canvas.width;
        let display = self.display.and_then(|main| {
            let size = canvas_profile::canvas_for_display(main.size.0, main.size.1)?;
            let percent = rbs_capture::choose_framebuffer(rbs_capture::DisplayReading {
                monitor: None,
                mode: Some(size),
                scale: main.scale,
            })
            .and_then(|c| c.percent);
            Some((size, percent))
        });
        let mut tiles: Vec<_> = canvas_profile::SIZES
            .iter()
            .map(|&(w, h)| {
                let (width, height) = if portrait { (h, w) } else { (w, h) };
                let title = canvas_profile::broadcast_name(width, height).unwrap_or("Custom");
                let detail = match display {
                    Some((size, percent)) if size == (width, height) => match percent {
                        Some(percent) => {
                            format!("{width} × {height} · this display, {percent}%")
                        }
                        None => format!("{width} × {height} · this display"),
                    },
                    _ => format!("{width} × {height}"),
                };
                CanvasTile {
                    title,
                    detail,
                    width,
                    height,
                }
            })
            .collect();
        if let Some(((width, height), percent)) = display
            && !tiles.iter().any(|t| (t.width, t.height) == (width, height))
        {
            let detail = match percent {
                Some(percent) => format!("{width} × {height} · {percent}%"),
                None => format!("{width} × {height}"),
            };
            tiles.push(CanvasTile {
                title: "This display",
                detail,
                width,
                height,
            });
        }
        tiles
    }

    /// Width and height were typed or a tile was picked. `close_preview` runs before
    /// the studio restarts: the old studio's preview ends with it.
    pub fn set_canvas_sides(&mut self, width: f32, height: f32, close_preview: impl FnOnce()) {
        let Some(width) = whole_side(width) else {
            self.canvas_note = "Canvas width must be a whole number of pixels.".into();
            return;
        };
        let Some(height) = whole_side(height) else {
            self.canvas_note = "Canvas height must be a whole number of pixels.".into();
            return;
        };
        let next = CanvasProfile {
            width,
            height,
            ..self.canvas
        };
        self.change_canvas(next, close_preview);
    }

    /// Portrait swaps the sides. Turning it on while the canvas is already portrait,
    /// or off while it is landscape, changes nothing.
    pub fn set_canvas_portrait(&mut self, on: bool, close_preview: impl FnOnce()) {
        let (width, height) = (self.canvas.width, self.canvas.height);
        if on == (height > width) {
            return;
        }
        self.set_canvas_sides(height as f32, width as f32, close_preview);
    }

    /// A frame rate was picked.
    pub fn set_canvas_rate(&mut self, i: i32, close_preview: impl FnOnce()) {
        if let Some(fps) = RATES.get(i as usize) {
            let next = CanvasProfile {
                fps: *fps,
                ..self.canvas
            };
            self.change_canvas(next, close_preview);
        }
    }

    fn change_canvas(&mut self, next: CanvasProfile, close_preview: impl FnOnce()) {
        if next == self.canvas || self.canvas_restarting {
            return;
        }
        if self.rec_state != rec_state::OFF {
            self.canvas_note = "Stop the recording before changing the canvas.".into();
            return;
        }
        if self.st_state != st_state::OFF {
            self.canvas_note = "End the stream before changing the canvas.".into();
            return;
        }
        if let Some(why) = next.problem() {
            self.canvas_note = host_text(&why);
            return;
        }
        if self.state != 1 || self.host.is_none() {
            // The canvas is part of the scene collection, which the studio keeps.
            self.canvas_note = "The canvas can be changed once the studio runs.".into();
            return;
        }
        self.canvas = next;
        self.canvas_note.clear();
        close_preview();
        self.preview_ready = false;
        self.preview_failed = false;
        self.scene_preview_ready = false;
        self.scene_preview_failed = false;
        self.vertical_preview_ready = false;
        self.vertical_preview_failed = false;
        self.canvas_restarting = true;
        self.send_canvas(next.size(), next.frame_rate());
    }

    /// Reads the output profiles and scene collections for the menus again.
    /// The Library panel shows: makes the sample thumbnails at `picture_px`, the
    /// physical pixel height a row shows them at, the first time and whenever that
    /// height changes (another spacing or screen scale).
    pub fn library_shown(&mut self, picture_px: i32) {
        let height = u32::try_from(picture_px).unwrap_or(0).clamp(1, 1024);
        if self.library.samples.row_count() == 0 || self.library.thumb_height != height {
            self.library.thumb_height = height;
            self.library.samples.set_vec(library_samples(height));
        }
    }

    /// Applies a built-in look to the selected source (ADR-0075).
    pub fn apply_look(&mut self, look: &str) {
        if self.selected < 0 {
            return;
        }
        self.deleted.clear();
        self.send(Command::ApplyLook {
            source: SourceId::from_raw(self.selected as u32),
            look: look.to_owned(),
        });
    }

    /// Adds the look at `index` in the Library's list.
    pub fn apply_look_at(&mut self, index: i32) {
        let looks = rbs_scene::look::built_in();
        let Some(look) = looks.get(index as usize) else {
            return;
        };
        self.apply_look(look.id);
    }

    /// The Page tab's data for the browser source `id`; off for any other source.
    fn browser_data(&self, id: i32) -> crate::ui::BrowserData {
        let Some((settings, run)) = self.browser_rows.get(&id) else {
            return Default::default();
        };
        let (w, h) = (self.canvas.width, self.canvas.height);
        let mut data = browser_props::browser_data(
            id,
            settings,
            run,
            crate::studio_host::attributes_browser_size(w, h),
        );
        let row = self.rows.iter().find(|r| r.id.get() as i32 == id);
        data.run = activity_choice::run_index(
            Some(crate::studio_host::SourceKind::Browser),
            row.and_then(|r| r.activity),
        );
        data.on_return = activity_choice::return_index(
            Some(crate::studio_host::SourceKind::Browser),
            row.and_then(|r| r.activity),
        );
        data.linger = activity_choice::linger_index(row.and_then(|r| r.activity));
        if self.browser_web == Some(id) && data.file {
            data.file = false;
            data.url = Default::default();
            data.file_name = Default::default();
        }
        data
    }

    /// The Page fields of the Source settings window's source (a browser source),
    /// for that window's `Studio` global.
    pub fn push_source_settings(&self, g: &Globals<'_>) {
        let id = self.source_settings.row_data(0).map_or(-1, |s| s.id);
        g.sources.set_browser_props(self.browser_data(id));
    }

    fn patch_browser(&mut self, id: i32, patch: text_props::Patch) {
        if patch.is_empty() || !self.browser_rows.contains_key(&id) {
            return;
        }
        self.deleted.clear();
        self.send_settings(id, patch, ui_gesture(0));
    }

    /// A text setting of the Page tab (`url`, `css`, `script`).
    pub fn set_browser_value(&mut self, id: i32, key: &str, value: &str) {
        let patch = browser_props::value_patch(key, value);
        if key == rbs_sources::types::keys::SCRIPT {
            self.script_sent = Some((id, value.to_owned()));
        }
        if key == rbs_sources::types::keys::URL && !patch.is_empty() {
            self.browser_web = None;
        }
        self.patch_browser(id, patch);
    }

    /// A number of the Page tab.
    pub fn set_browser_number(&mut self, id: i32, key: &str, value: f32) {
        if value.is_finite() {
            self.patch_browser(id, browser_props::number_patch(key, f64::from(value)));
        }
    }

    /// A switch of the Page tab.
    pub fn set_browser_flag(&mut self, id: i32, key: &str, on: bool) {
        self.patch_browser(id, browser_props::flag_patch(key, on));
    }

    /// Web address (false) or local file (true). A web page keeps its address until a
    /// file is picked; a file page shows an empty address until one is typed.
    pub fn set_browser_local(&mut self, id: i32, local: bool) {
        if local {
            self.browser_web = None;
        } else {
            self.browser_web = Some(id);
        }
    }

    /// The page file picked for the browser source `id`.
    pub fn set_browser_file(&mut self, id: i32, path: &std::path::Path) {
        self.browser_web = None;
        let mut patch = text_props::Patch::new();
        patch.insert(
            rbs_sources::types::keys::URL.to_owned(),
            serde_json::Value::from(browser_props::file_url(path)),
        );
        self.patch_browser(id, patch);
    }

    /// Reload or Reload without cache on the Page tab (ADR-0132 decision 5). Until
    /// the runner takes messages, a reload opens the page again.
    pub fn browser_reload(&mut self, id: i32, bypass_cache: bool) {
        if self.browser_rows.contains_key(&id) {
            self.send(Command::BrowserControl {
                id: SourceId::from_raw(id as u32),
                message: Control::Reload { bypass_cache },
            });
        }
    }

    /// Run now on the Page tab (ADR-0149 decision 3): the script as typed, saved
    /// first when it changed (a live setting, so the page does not restart), then run
    /// once. The field may have saved it already as it lost focus to the button.
    pub fn browser_run_script(&mut self, id: i32, script: &str) {
        let Some((settings, _)) = self.browser_rows.get(&id) else {
            return;
        };
        if script.trim().is_empty() {
            return;
        }
        let stored = matches!(
            settings.get(rbs_sources::types::keys::SCRIPT),
            Some(rbs_scene::model::SettingValue::Text(t)) if t == script
        );
        let sent = self
            .script_sent
            .as_ref()
            .is_some_and(|(at, s)| *at == id && s == script);
        if !stored && !sent {
            self.set_browser_value(id, rbs_sources::types::keys::SCRIPT, script);
        }
        {
            self.send(Command::BrowserControl {
                id: SourceId::from_raw(id as u32),
                message: Control::RunScript(Some(script.to_owned())),
            });
        }
    }

    /// Interact… on the Page tab (ADR-0132 decision 6).
    /// Opens the page's Interact window, or brings it to the front when it is open;
    /// the window opens once the studio answers.
    pub fn browser_interact(&mut self, id: i32) {
        if !self.browser_rows.contains_key(&id) {
            return;
        }
        let source = SourceId::from_raw(id as u32);
        if crate::interact::is_open(source) {
            crate::interact::raise(source);
        } else {
            self.send(Command::OpenInteract(source));
        }
    }

    /// What the Interact window of `source` shows: its name, page size and why the
    /// page does not run. `None` once it is no browser source.
    pub fn interact_view(&self, source: SourceId) -> Option<crate::interact::View> {
        let id = source.get() as i32;
        if !self.browser_rows.contains_key(&id) {
            return None;
        }
        let name = self.rows.iter().find(|r| r.id == source)?.name.clone();
        let data = self.browser_data(id);
        Some(crate::interact::View {
            title: format!("Interact – {name}"),
            page: (
                u32::try_from(data.width).unwrap_or(1),
                u32::try_from(data.height).unwrap_or(1),
            ),
            state: data.state,
            status: data.status.to_string(),
        })
    }

    /// Adds a text source showing `text` (Add source › Text, ADR-0129 decision 13);
    /// it is selected and Properties opens on its Text tab.
    pub fn add_text(&mut self, text: &str) {
        self.deleted.clear();
        self.adding = true;
        self.reveal_shape = false;
        self.call(rbs_api::Command::SourceAdd(text_calls::add_text_call(text)));
    }

    fn patch_text(&mut self, id: i32, patch: text_props::Patch) {
        self.patch_text_in(id, patch, 0);
    }

    /// [`Self::patch_text`] as part of a field's drag (`gesture` from the UI, 0 for
    /// none): the patches of one drag are one undo step.
    fn patch_text_in(&mut self, id: i32, patch: text_props::Patch, gesture: i32) {
        if patch.is_empty() || !self.text_settings.contains_key(&id) {
            return;
        }
        self.deleted.clear();
        self.send_settings(id, patch, ui_gesture(gesture));
    }

    /// The Text tab's Kind (an index of `text_props::KINDS`).
    pub fn set_text_kind(&mut self, id: i32, kind: i32) {
        let Some(patch) = self
            .text_settings
            .get(&id)
            .and_then(|s| text_props::kind_patch(s, kind))
        else {
            return;
        };
        self.patch_text(id, patch);
    }

    /// A text setting of the Text tab; an empty value removes the key (but `text`).
    pub fn set_text_value(&mut self, id: i32, key: &str, value: &str) {
        self.patch_text(id, text_props::value_patch(key, value));
    }

    /// A number of the Text tab; edits that share a non-zero `gesture` (one drag of
    /// the field) are one undo step.
    pub fn set_text_number(&mut self, id: i32, key: &str, value: f32, gesture: i32) {
        if value.is_finite() {
            self.patch_text_in(id, text_props::number_patch(key, f64::from(value)), gesture);
        }
    }

    pub fn set_text_flag(&mut self, id: i32, key: &str, value: bool) {
        self.patch_text(id, text_props::flag_patch(key, value));
    }

    /// Outline (0), Shadow (1) or Background (2) on or off.
    pub fn set_text_effect(&mut self, id: i32, effect: i32, on: bool) {
        let Some(patch) = self
            .text_settings
            .get(&id)
            .map(|s| text_props::effect_patch(s, effect, on))
        else {
            return;
        };
        self.patch_text(id, patch);
    }

    /// A countdown's end; edits that share a non-zero `gesture` (one drag of a field)
    /// are one undo step.
    pub fn set_text_countdown(
        &mut self,
        id: i32,
        until: bool,
        target: &str,
        seconds: i32,
        gesture: i32,
    ) {
        self.patch_text_in(
            id,
            text_props::countdown_patch(until, target, seconds),
            gesture,
        );
    }

    /// Adds a sample picture to the scene being edited (ADR-0075). The new source
    /// is selected. A plain frame also asks Properties to open on its border.
    pub fn add_sample(&mut self, sample: &str) {
        self.deleted.clear();
        self.adding = true;
        self.reveal_shape = rbs_sources::still::plain_frame(sample).is_some();
        self.send(Command::AddSample {
            sample: sample.to_owned(),
        });
    }

    /// Where the Library gear sends the selected source: the Properties tab
    /// (0 Transform, 1 Filters) and the filter of the look's type, when the source
    /// already has one.
    pub fn look_target(&self, id: &str) -> Option<(i32, i32, Option<i32>)> {
        let look = rbs_scene::look::find(id)?;
        if self.selected < 0 {
            return None;
        }
        let tab = match look.group {
            rbs_scene::look::LookGroup::Shape => 0,
            _ => 1,
        };
        let filter = look.filters.first().and_then(|wanted| {
            self.rows
                .iter()
                .find(|r| r.id.get() as i32 == self.selected)
                .and_then(|r| {
                    r.filters
                        .iter()
                        .find(|f| f.type_id == wanted.type_id)
                        .map(|f| f.id.get() as i32)
                })
        });
        Some((self.selected, tab, filter))
    }

    pub fn refresh_library(&mut self) {
        let rows = |list: Vec<(EntryId, String)>, current: &EntryId| -> Vec<EntryRow> {
            list.into_iter()
                .map(|(id, name)| EntryRow {
                    current: &id == current,
                    id: id.as_str().into(),
                    name: name.into(),
                })
                .collect()
        };
        let profiles = self.user.profiles();
        let collections = self.user.collections();
        // A control API switch is answered once nothing of it is left to do.
        let answered = if self.switching.is_none() && !self.wait.loading {
            self.wait.api.take()
        } else {
            None
        };
        self.send(Command::SetLibrary {
            profiles: api_library(&profiles, &self.user.profile_id),
            collections: api_library(&collections, &self.user.collection_id),
            answered,
        });
        self.profile_rows
            .set_vec(rows(profiles, &self.user.profile_id));
        self.collection_rows
            .set_vec(rows(collections, &self.user.collection_id));
    }

    /// The collection's transition and the glide's duration in ms (Move's), for the
    /// Scene menu's choice outside studio mode (ADR-0153).
    pub fn direct_transition(&self) -> (rbs_scene::CollectionTransition, u32) {
        (self.transition, self.glide.duration_ms)
    }

    /// The output profiles (`collection` false) or scene collections as last read,
    /// for the File menu's pickers: `(name, id, in use)`, by name.
    pub fn library_choices(&self, collection: bool) -> Vec<(String, String, bool)> {
        let rows = if collection {
            &self.collection_rows
        } else {
            &self.profile_rows
        };
        rows.iter()
            .map(|r| (r.name.to_string(), r.id.to_string(), r.current))
            .collect()
    }

    /// The id of the scene collection in use, if known.
    pub fn current_collection(&self) -> Option<String> {
        self.collection_rows
            .iter()
            .find(|r| r.current)
            .map(|r| r.id.to_string())
    }

    /// The canvas's scenes as picker choices `(name, id, on air)`, in panel order.
    pub fn scene_choices(&self) -> Vec<(String, String, bool)> {
        self.scene_list.as_ref().map_or_else(Vec::new, |l| {
            l.scenes
                .iter()
                .map(|s| (s.name.clone(), s.id.get().to_string(), s.id == l.program))
                .collect()
        })
    }

    /// The scene `scene` names if the canvas has it, else (`None`) the scene being
    /// worked on: the one on air, or in studio mode the preview scene.
    pub fn scene_target(&self, scene: Option<&str>) -> Option<i32> {
        let l = self.scene_list.as_ref()?;
        let id = match scene {
            Some(text) => {
                let raw: u32 = text.parse().ok()?;
                l.scenes.iter().find(|s| s.id.get() == raw)?.id
            }
            None => l.preview.unwrap_or(l.program),
        };
        Some(id.get() as i32)
    }

    /// How many scenes the canvas has.
    pub fn scene_count(&self) -> usize {
        self.scene_list.as_ref().map_or(0, |l| l.scenes.len())
    }

    /// A source of the scene being edited, by its source id, by its item's id (both
    /// as id parameter text), or (both `None`) the selected source.
    pub fn source_facts(&self, source: Option<&str>, item: Option<&str>) -> Option<SourceFacts> {
        let layers: Vec<(u32, bool, bool)> = self
            .rows
            .iter()
            .map(|r| (r.id.get(), r.global, r.layout.is_some()))
            .collect();
        let room = |id: u32| -> (bool, bool) {
            let Some(index) = layers.iter().position(|r| r.0 == id) else {
                return (false, false);
            };
            if !layers[index].2 {
                return (false, false);
            }
            let global = layers[index].1;
            let pics: Vec<usize> = layers
                .iter()
                .enumerate()
                .filter(|(_, r)| r.1 == global && r.2)
                .map(|(i, _)| i)
                .collect();
            let pos = pics.iter().position(|i| *i == index);
            (
                pos.is_some_and(|p| p > 0),
                pos.is_some_and(|p| p + 1 < pics.len()),
            )
        };
        let row = match (source, item) {
            (Some(text), _) => {
                let raw: u32 = text.parse().ok()?;
                match self.rows.iter().find(|r| r.id.get() == raw) {
                    Some(row) => row,
                    // Not in the scene being edited, but heard in the Mixer (studio
                    // mode, global sources): only its sound can be asked about.
                    None => {
                        let h = self.heard.iter().find(|h| h.id == raw)?;
                        return Some(SourceFacts {
                            id: raw as i32,
                            item: 0,
                            visible: true,
                            active: true,
                            locked: false,
                            muted: h.muted,
                            mixer_hidden: h.hidden,
                            monitor: h.monitor,
                            soloed: self.is_soloed(raw),
                            picture: false,
                            audio: true,
                            reloadable: true,
                            has_settings: false,
                            sized: false,
                            flip: rbs_scene::FlipState::default(),
                            can_up: false,
                            can_down: false,
                        });
                    }
                }
            }
            (None, Some(text)) => {
                let raw: u32 = text.parse().ok()?;
                self.rows.iter().find(|r| r.item.get() == raw)?
            }
            (None, None) => self
                .rows
                .iter()
                .find(|r| r.id.get() as i32 == self.selected)?,
        };
        let (can_up, can_down) = room(row.id.get());
        Some(SourceFacts {
            id: row.id.get() as i32,
            item: row.item.get(),
            visible: row.visible,
            active: row.active,
            locked: row.locked,
            muted: row.heard.unwrap_or(row.audio).muted,
            mixer_hidden: row.audio.mixer_hidden,
            monitor: row.audio.monitor,
            soloed: self.is_soloed(row.id.get()),
            picture: row.layout.is_some(),
            audio: mixer_audio::has_mixer_audio(row.kind, row.meter.is_some()),
            reloadable: row.kind.is_some(),
            has_settings: row.kind.is_some_and(|k| {
                pictured(k) || matches!(k, SourceKind::Camera | SourceKind::Browser)
            }),
            sized: row.picture.is_some(),
            flip: row.layout.map(|l| l.flip_state()).unwrap_or_default(),
            can_up,
            can_down,
        })
    }

    /// Whether the scene can move up and down in the list.
    pub fn scene_ends(&self, id: i32) -> Option<(bool, bool)> {
        let n = self.scenes.row_count();
        let i = (0..n).find(|&i| self.scenes.row_data(i).is_some_and(|s| s.id == id))?;
        Some((i > 0, i + 1 < n))
    }

    /// Refused, in words, while a recording or stream runs: `doing` is what would
    /// change ("switching output profiles").
    fn idle_for(&self, doing: &str) -> Result<(), String> {
        if self.rec_state != rec_state::OFF {
            return Err(format!("Stop the recording before {doing}."));
        }
        if self.st_state != st_state::OFF {
            return Err(format!("End the stream before {doing}."));
        }
        if self.vertical_rec.busy() {
            return Err(format!("Stop the vertical recording before {doing}."));
        }
        if self.vertical_st.busy() {
            return Err(format!("End the vertical stream before {doing}."));
        }
        Ok(())
    }

    /// Shows the output profile in use and hands its settings and stream key account
    /// to the studio.
    /// Reads the profile's sections beside the recording and stream ones: the
    /// vertical canvas's (ADR-0093 decision 6), Separate files and the extra stream
    /// destinations (ADR-0127). At start and on every profile switch, so a restart
    /// never streams to the first destination alone or saves an empty list over the
    /// saved one.
    fn load_canvas_sections(&mut self) {
        // The vertical canvas's sections (ADR-0093 decision 6): one that does not load
        // counts as not saved; one that loads with a problem is kept, so a start says
        // it cannot be used.
        self.vertical_profile = self
            .user
            .section::<RecordProfile>(RECORDING_VERTICAL)
            .ok()
            .flatten();
        self.vertical_flags = VerticalFlags::from_section(
            self.user
                .section::<VerticalFlags>(vertical_outputs::SECTION),
        );
        self.separate_files =
            SeparateFiles::from_section(self.user.section::<SeparateFiles>(SEPARATE_FILES_SECTION));
        self.vertical_stream = self
            .user
            .section::<StreamProfile>(STREAM_VERTICAL)
            .ok()
            .flatten()
            .map(|mut v| {
                v.key_saved &= self.keys_persistent;
                v
            });
        (self.destinations, self.destinations_note) =
            match rbs_app::stream_destinations::Destinations::from_section(
                self.user
                    .section::<rbs_app::stream_destinations::Destinations>(
                        rbs_app::stream_destinations::SECTION,
                    ),
            ) {
                Ok(mut d) => {
                    for e in &mut d.entries {
                        e.key_saved &= self.keys_persistent;
                    }
                    (d, String::new())
                }
                Err(e) => (Default::default(), e.to_string()),
            };
    }

    /// A destinations section that did not load is said under the stream settings,
    /// unless they have a problem of their own.
    fn note_destinations(&mut self) {
        if self.stream_note.is_empty() && !self.destinations_note.is_empty() {
            self.stream_note = format!("{}.", self.destinations_note);
        }
    }

    pub(super) fn profile_loaded(&mut self) {
        let (profile, why) = section(
            &self.user,
            RECORDING,
            RecordProfile::new,
            RecordProfile::problem,
        );
        let (mut stream, stream_why) = section(
            &self.user,
            STREAM,
            StreamProfile::new,
            StreamProfile::problem,
        );
        stream.key_saved &= self.keys_persistent;
        self.load_canvas_sections();
        self.profile = profile;
        self.profile_note = why
            .map(|w| format!("The saved recording settings were not used: {w}"))
            .unwrap_or_default();
        self.folder_serial += 1;
        self.stream = stream;
        self.stream_note = stream_why
            .map(|w| format!("The saved stream settings were not used: {w}"))
            .unwrap_or_default();
        self.note_destinations();
        self.server_draft = None;
        self.server_serial += 1;
        self.key_serial += 1;
        self.send(Command::SetKeyAccount(stream_key::account(
            self.user.profile_id.as_str(),
        )));
        self.send(Command::SetProfile(self.profile.clone()));
        self.send(Command::SetStreamProfile(self.stream.clone()));
        self.send_vertical_profiles();
    }

    /// Hands the vertical canvas's saved recording and stream settings to the studio
    /// (ADR-0093 decision 6). A section that does not load counts as not saved; one
    /// that loads with a problem is sent as it is, so a start says it cannot be used.
    /// Keeps and saves the Separate files switch (Settings › Recording), and tells
    /// the host.
    pub fn set_separate_files(&mut self, on: bool) {
        self.separate_files.enabled = on;
        if let Err(why) = self
            .user
            .set_section(SEPARATE_FILES_SECTION, &self.separate_files)
        {
            self.profile_note = format!("The Separate files choice was not saved: {why}");
        }
        self.send(Command::SetSeparateFiles(self.separate_files.clone()));
    }

    fn send_vertical_profiles(&self) {
        self.send(Command::SetSeparateFiles(self.separate_files.clone()));
        self.send_vertical_flags();
        self.send(Command::SetVerticalProfile(self.vertical_profile.clone()));
        self.send(Command::SetVerticalStreamProfile(
            self.vertical_stream.clone(),
        ));
        self.send(Command::SetStreamDestinations(
            self.destinations.clone(),
            !self.destinations_note.is_empty(),
        ));
    }

    pub(super) fn can_switch_collection(&self) -> Result<(), String> {
        self.idle_for("switching scene collections")?;
        if self.state != 1 || self.host.is_none() {
            return Err("Scene collections can be switched once the studio runs.".into());
        }
        if self.switching.is_some() || self.canvas_restarting || self.wait.loading {
            return Err("The studio is still restarting.".into());
        }
        Ok(())
    }

    /// Reads the list filters of the collection in use, once per collection.
    fn load_filters_once(&mut self) {
        let id = &self.user.collection_id;
        if self.filters_for.as_ref() == Some(id) {
            return;
        }
        let (filters, _) = self.user.data().view_state(id);
        self.filters = filters;
        self.filters_for = Some(id.clone());
    }

    /// Shows or hides the inactive scenes in the list and keeps the choice.
    pub fn set_show_inactive_scenes(&mut self, show: bool) {
        if self.filters.show_inactive_scenes == show {
            return;
        }
        self.filters.show_inactive_scenes = show;
        self.save_filters();
        if let Some(list) = self.scene_list.take() {
            let rows = self.scene_rows(&list);
            set_rows(&self.scenes, rows);
            self.scene_list = Some(list);
        }
    }

    /// Shows or hides one source category (an index of `SOURCE_CATEGORIES`).
    pub fn set_source_category(&mut self, index: i32, shown: bool) {
        let Some(id) = usize::try_from(index)
            .ok()
            .and_then(|i| rbs_sources::SOURCE_CATEGORIES.get(i))
        else {
            return;
        };
        let hidden = &mut self.filters.hidden_source_categories;
        hidden.retain(|c| c != id);
        if !shown {
            hidden.push((*id).to_owned());
        }
        self.source_filter_changed();
    }

    /// The All and None shortcuts of the category list.
    pub fn set_all_source_categories(&mut self, shown: bool) {
        self.filters.hidden_source_categories = if shown {
            Vec::new()
        } else {
            rbs_sources::SOURCE_CATEGORIES
                .iter()
                .map(|c| (*c).to_owned())
                .collect()
        };
        self.source_filter_changed();
    }

    /// Shows or hides the hidden sources in the list.
    pub fn set_show_hidden_sources(&mut self, show: bool) {
        self.filters.show_hidden_sources = show;
        self.source_filter_changed();
    }

    /// Which categories the list shows, in `SOURCE_CATEGORIES` order.
    pub fn source_category_shown(&self) -> Vec<bool> {
        rbs_sources::SOURCE_CATEGORIES
            .iter()
            .map(|c| !self.filters.hidden_source_categories.iter().any(|h| h == c))
            .collect()
    }

    fn source_filter_changed(&mut self) {
        self.save_filters();
        let out =
            list_filter::filtered_out(&self.rows, &self.filters, &self.picked.ids(self.selected));
        let mut data: Vec<SourceData> = self.sources.iter().collect();
        for (d, out) in data.iter_mut().zip(out) {
            d.filtered_out = out;
        }
        set_rows(&self.sources, data);
    }

    fn save_filters(&self) {
        // Written on the writer thread; a lost write only forgets the choice.
        drop(self.user.set_view_state(&self.filters));
    }

    /// The Scenes list: the whole list, less the inactive scenes while they are
    /// hidden. The program and preview scenes stay listed. A scene's number is its
    /// place in the whole list (`scene.position`).
    fn scene_rows(&self, list: &SceneList) -> Vec<SceneData> {
        let shown = |s: &rbs_app::studio_host::SceneRow| {
            self.filters.show_inactive_scenes
                || s.active
                || s.id == list.program
                || Some(s.id) == list.preview
        };
        list.scenes
            .iter()
            .enumerate()
            .filter(|(_, s)| shown(s))
            .map(|(i, s)| SceneData {
                id: s.id.get() as i32,
                name: s.name.as_str().into(),
                live: s.id == list.program,
                preview: Some(s.id) == list.preview,
                number: i as i32 + 1,
                own_levels: s.own_audio,
                active: s.active,
                transition_kind: s
                    .transition_in
                    .and_then(|t| t.kind)
                    .map_or(-1, |k| TRANSITION_KINDS.index(k)),
                transition_ms: s
                    .transition_in
                    .and_then(|t| t.duration_ms)
                    .map_or(-1, |ms| ms as i32),
            })
            .collect()
    }

    /// Drops the Scenes, Sources and Mixer lists at once so a collection switch or
    /// delete never leaves the previous collection's rows on screen.
    fn clear_collection_view(&mut self) {
        self.selected = -1;
        self.props_target.inspected.set(-1);
        self.rows.clear();
        self.heard.clear();
        self.heard_names.clear();
        self.slots.clear();
        self.strips.clear();
        self.scene_list = None;
        self.source_settings_view = None;
        self.sources.set_vec(Vec::new());
        self.scenes.set_vec(Vec::new());
        self.meters.set_vec(Vec::new());
        self.meter_values.clear();
        self.hidden_meters.set_vec(Vec::new());
        self.source_settings.set_vec(Vec::new());
        self.source_targets.set_vec(Vec::new());
        self.marks.set_vec(Vec::new());
        self.send(Command::CloseSourceSettings);
        self.sync_measure.set_vec(Vec::new());
        self.send(Command::CloseSyncMeasure);
        self.refresh_existing();
        self.refresh_global_existing();
        self.refresh_marks();
    }

    fn ask_switch(
        &mut self,
        id: EntryId,
        name: String,
        collection: rbs_scene::SceneCollection,
        delete_after: Option<EntryId>,
        prefer_default_name: bool,
        close_preview: impl FnOnce(),
    ) {
        self.switch_seq += 1;
        let autosave = self.user.saver_for(&id, &name);
        close_preview();
        self.clear_collection_view();
        self.preview_ready = false;
        self.preview_failed = false;
        self.scene_preview_ready = false;
        self.scene_preview_failed = false;
        self.vertical_preview_ready = false;
        self.vertical_preview_failed = false;
        self.canvas_restarting = true;
        self.switching = Some(Switching {
            seq: self.switch_seq,
            id,
            name,
            delete_after,
            prefer_default_name,
        });
        self.send(Command::SwitchCollection {
            seq: self.switch_seq,
            collection: Box::new(collection),
            autosave,
        });
    }

    /// Why an Output profile or Scene collection command cannot run now (the menus
    /// disable it with this reason): live, restarting, or (for output profiles) the
    /// only entry. `op` is `new`, `duplicate`, `rename`, `delete`, `import` or `export`.
    pub fn entry_blocked(&self, collection: bool, op: &str) -> Result<(), String> {
        let restarting = self.switching.is_some() || self.canvas_restarting;
        match (collection, op) {
            (_, "import" | "export") => Ok(()),
            (true, "rename") if restarting => Err("The studio is still restarting.".into()),
            (_, "rename") => Ok(()),
            (false, "delete") => {
                if self.user.profiles().len() < 2 {
                    return Err(
                        "The only output profile cannot be deleted. Make another first.".into(),
                    );
                }
                self.idle_for("deleting the output profile in use")
            }
            // The only scene collection can be deleted: a "Default" one with one empty
            // scene replaces it.
            (true, "delete") => self.can_switch_collection(),
            (true, _) => self.can_switch_collection(),
            (false, _) => self.idle_for("switching output profiles"),
        }
    }

    /// The recording's duration so far, while one runs.
    /// The main recording's time recorded (pauses left out, ADR-0124) and its file.
    pub fn recording_for(&self) -> Option<(Duration, String)> {
        self.rec_file.as_ref().map(|(p, since)| {
            let recorded = match self.rec_pause[0] {
                Some((s, _)) if s.paused => Duration::from_nanos(s.recorded_ns),
                Some((s, at)) => Duration::from_nanos(s.recorded_ns) + at.elapsed(),
                None => since.elapsed(),
            };
            (recorded, file_name(p))
        })
    }

    /// Clears one source's clip latch. `id` is the source id: the Mixer list also holds
    /// audio sources that are not running, and those have no meter slot.
    pub fn reset_clip(&mut self, id: i32) {
        if let Some(s) = self.slots.iter_mut().find(|s| s.source.get() as i32 == id) {
            s.ballistics.reset_clip();
        }
    }

    /// Takes an update from the control thread. Returns an error text for the error bar,
    /// and the preview endpoint when it arrives.
    pub fn apply(&mut self, u: Update) -> Applied {
        let mut out = Applied::default();
        self.forget_edits_on_restart(&u);
        if self.monitor_update(&u) || self.loudness_update(&u) || self.mirror_update(&u) {
            return out;
        }
        match u {
            Update::Monitor(_)
            | Update::Loudness(_)
            | Update::VoiceCheck(_)
            | Update::DeviceSends(_)
            | Update::Profile(_)
            | Update::StreamProfile(_)
            | Update::SeparateFiles(_)
            | Update::VerticalProfile(_)
            | Update::VerticalStreamProfile(_) => {}
            Update::ApiAnswer { ticket, result } => self.api_answer(ticket, result, &mut out),
            Update::TBarReset => self.tbar_resets = self.tbar_resets.wrapping_add(1),
            Update::OpenAddOn(id) => self.open_add_on = Some(id),
            Update::AddOnChanged(changed) => {
                if let Some(row) = self.add_ons.iter_mut().find(|a| a.id == changed.id) {
                    row.status = changed.status;
                }
            }
            Update::Thumbnail {
                adapter,
                target,
                picture,
            } => self.source_picture(adapter, target, picture),
            #[cfg(feature = "fault-injection")]
            Update::Recovered { .. } => {}
            Update::Encoders {
                encoders,
                cannot_record,
            } => {
                self.encoders = encoders;
                self.cannot_record = cannot_record.map(|m| host_text(&m));
                self.encoders_ready = true;
            }
            Update::Started {
                preview,
                kinds,
                notes,
                encoders,
                cannot_record,
                display,
                ..
            } => self.apply_started(
                preview,
                kinds,
                notes,
                encoders,
                cannot_record,
                display,
                &mut out,
            ),
            Update::Canvas { preview, size, fps } => self.apply_canvas(preview, size, fps, &mut out),
            Update::Preview { endpoint, failed } => self.preview_replaced(endpoint, failed, &mut out),
            Update::Failed(why) => self.studio_failed(host_text(&why), &mut out),
            Update::Heard(rows) => self.take_heard(rows),
            Update::ScenePreview(endpoint) => {
                self.scene_preview_ready = false;
                self.scene_preview_failed = false;
                out.scene_preview = Some(endpoint);
            }
            Update::VerticalPreview(endpoint) => {
                self.vertical_preview_ready = false;
                self.vertical_preview_failed = false;
                out.vertical_preview = Some(endpoint);
            }
            Update::VerticalPictureFailed => self.vertical_picture_failed = true,
            Update::Projector { id, picture, state } => {
                out.projectors.push((id, picture, state));
            }
            Update::Interact {
                source,
                picture,
                state,
            } => out.interacts.push((source, picture, state)),
            Update::Media(ticks) => self.set_media_ticks(ticks),
            Update::Cues(cues) => self.set_cues(cues),
            Update::Sources(rows) => self.take_rows(rows, &mut out),
            Update::SourceAudio(patches) => self.patch_audio(&patches, &mut out),
            Update::Master(master) => self.patch_master(master),
            Update::Vertical(v) => self.vertical_changed(v, &mut out),
            Update::MasterMeter(level) => self.set_master_meter(level),
            Update::Tracks(tracks) => self.set_tracks(tracks),
            Update::Scenes(list) => self.scenes_changed(list, &mut out),
            Update::AttributesClipboard(view) => self.attributes_clipboard = view,
            Update::Attributes(view) => {
                let d = attributes::Dialog::new(view, self.attributes_remembered.as_deref());
                self.attributes.set_vec(vec![d.data()]);
                self.attributes_dialog = Some(d);
            }
            Update::SyncMeasure(view) => self.sync_measure.set_vec(sync_measure_rows(view)),
            Update::Permissions { rows, waiting } => {
                self.permissions = (rows, waiting);
                self.permissions_serial += 1;
                // A refused source's fix action follows the status (Allow or Fix
                // permission).
                if self.rows.iter().any(|r| refused(r).is_some()) {
                    self.set_rows(self.rows.clone());
                }
            }
            Update::TextFonts(families) => {
                if let Some(p) = &mut self.add_picker
                    && p.answer_fonts(&families, &self.font.0)
                {
                    self.picker_dirty = true;
                }
            }
            Update::SourceSettings(view) => self.source_settings_changed(view),
            Update::TargetListed { id, hidden, size } => self.target_listed(id, hidden, size),
            Update::WindowAreas { id, result } => self.window_areas(id, result),
            Update::RegionPreview {
                id,
                generation: _,
                picture,
            } => self.region_preview(id, picture),
            Update::Deleted { name, from_scene } => {
                self.deleted = name;
                self.deleted_from_scene = from_scene;
                self.levels_undo.serial += 1;
            }
            Update::Error(e) => {
                self.adding = false;
                out.error = Some(host_text(&e));
            }
            Update::History { undo, redo } => self.history(undo, redo),
            Update::Recording(r) => self.recording(r, &mut out),
            Update::Markers { counts, placed } => self.markers(counts, placed),
            Update::RecordPause(states) => self.record_pause(states),
            Update::StreamHold(states) => self.stream_hold(states),
            Update::DiskLeft(minutes) => self.view.disk_left = minutes,
            Update::Stream(u) => self.stream_update(u, &mut out),
            // The vertical canvas's outputs start from the frame's Record and Go live
            // menus or through the control API (protocol 1.29): what went wrong is a
            // toast, and whether they run drives the menus, the 9:16 badge and the
            // profile switch.
            Update::VerticalRecording(r) => self.vertical_recording(r, &mut out),
            Update::VerticalStream(u) => self.vertical_stream(u, &mut out),
            Update::CollectionSwitched { seq, result } => {
                self.collection_switched(seq, result, &mut out)
            }
            Update::VerticalStreamKey(r) => self.apply_stream_key(true, r),
            Update::DestinationKey(id, r) => self.dest_key_saved(id, r.map_err(|e| host_text(&e))),
            Update::LiveDestinations(c, rows) => self.live_destinations_changed(c, rows),
            Update::StreamKey(r) => self.apply_stream_key(false, r),
            Update::VerticalFlags(flags) => {
                // A control API client changed the choice: show and save it.
                self.set_vertical_flags(flags);
            }
            Update::StreamDestinations(d) => self.stream_destinations(d),
            // `rbs-cli token` over local IPC made or revoked a token; the control
            // thread gave it to the server already. Only the list shown changes here.
            Update::TokensChanged => {
                self.read_tokens(false);
                // `tokens.revoke` of the AI tools token changes ai-tools.toml.
                self.read_ai();
            }
            // `profile.switch` or `collection.switch`: the caller switches, since a
            // collection switch needs the window's preview.
            Update::SwitchRequested {
                seq,
                collection,
                id,
            } => {
                self.wait.api = Some(seq);
                out.switch = Some((collection, id));
            }
            Update::ObsImported { shortcuts } => {
                self.refresh_library();
                out.obs_imported = Some(shortcuts);
            }
            Update::VirtualCamera(status) => out.camera = Some(status),
            Update::Replay(_) // The shell's pages take these (ADR-0088, ADR-0200).
            | Update::Automation(_)
            | Update::ReplaySaved(_)
            | Update::ScreenshotSaved(_)
            | Update::ReplaySetup(_)
            | Update::SwapAfterTransition(_) => out.shell.push(u),
            Update::Stats(stats) => self.show_stats(stats),
            Update::Problems(problems) => self.problems.list = problems,
        }
        out
    }

    fn recording(&mut self, r: RecordingUpdate, out: &mut Applied) {
        match r {
            RecordingUpdate::Started {
                path,
                video_encoder,
                audio_encoder,
                separate,
            } => {
                rbs_core::info!(
                    Area::Record,
                    "recording to {} (video: {video_encoder}, audio: {})",
                    path.display(),
                    audio_encoder.as_deref().unwrap_or("none")
                );
                self.rec_state = rec_state::RECORDING;
                self.rec_file = Some((path, Instant::now()));
                self.rec_separate = separate;
                self.rec_file_audio = self.profile.format.is_audio_only();
                self.rec_markers = 0;
                self.rec_markers_shown = self.profile.editor_project.is_some();
                self.rec_pause[0] = None;
                if !self.rec_file_audio {
                    self.set_note(format!("Video encoder: {video_encoder}"), false);
                }
                self.silent_start(0, out);
            }
            // A recording started with the stream (or by a control API client) runs
            // while Record was on its way: the recording that runs is shown already.
            RecordingUpdate::NotStarted(why) if self.rec_state != rec_state::STARTING => {
                rbs_core::warn!(Area::Record, "record refused: {why}");
            }
            RecordingUpdate::NotStarted(why) => {
                rbs_core::error!(Area::Record, "the recording did not start: {why}");
                self.silence_checked[0] = false;
                self.rec_state = rec_state::OFF;
                self.rec_file = None;
                self.rec_file_audio = false;
                self.rec_separate.clear();
                self.set_note(format!("The recording did not start: {why}"), true);
            }
            RecordingUpdate::Stopped {
                path,
                failure,
                frames,
                dropped,
                flush_lost,
            } => {
                self.rec_pause[0] = None;
                self.rec_state = rec_state::OFF;
                self.rec_file = None;
                self.rec_file_audio = false;
                self.rec_separate.clear();
                destinations::log_rec_stopped(frames, dropped, flush_lost, failure.as_ref());
                match failure {
                    None => {
                        let mut note = format!("Saved {}", path.display());
                        if dropped > 0 {
                            note.push_str(&format!(
                                " ({dropped} of {} frames dropped)",
                                frames + dropped
                            ));
                        }
                        self.set_note(note, false);
                    }
                    Some(why) => {
                        let text = format!(
                            "The recording stopped: {why}. What was recorded is in {}.",
                            path.display()
                        );
                        out.error = Some(text.clone());
                        self.set_note(text, true);
                    }
                }
            }
        }
    }

    /// Shows the rows again (a selection inside them changed).
    fn refresh_rows(&mut self) {
        let rows = self.rows.clone();
        self.set_rows(rows);
    }

    /// The program scene's name while it keeps its own levels (ADR-0091): the Mixer's
    /// faders and Properties › Sound edit its levels then.
    fn scene_levels(&self) -> Option<String> {
        let l = self.scene_list.as_ref()?;
        l.scenes
            .iter()
            .find(|s| s.id == l.program && s.own_audio)
            .map(|s| s.name.clone())
    }

    /// Whether Properties › Sound edits the program scene's level for `r` (ADR-0091):
    /// that scene keeps its own levels and makes the source heard.
    fn levels_edit(&self, r: &SourceRow) -> bool {
        self.scene_levels().is_some()
            && (!self.studio_mode
                || r.heard.is_some()
                || self.heard.iter().any(|h| h.id == r.id.get()))
    }

    /// The scene marks after the program scene went to or from Own levels: the Mixer
    /// strips and Properties › Sound follow without waiting for their own updates.
    fn mark_scene_levels(&mut self) {
        let own = self.scene_levels().is_some();
        for i in 0..self.meters.row_count() {
            if let Some(mut m) = self.meters.row_data(i)
                && m.scene_level != own
            {
                m.scene_level = own;
                self.meters.set_row_data(i, m);
            }
        }
        let marks: Vec<bool> = self.rows.iter().map(|r| self.levels_edit(r)).collect();
        for (i, mark) in marks.into_iter().enumerate() {
            if let Some(mut d) = self.sources.row_data(i)
                && d.scene_level != mark
            {
                d.scene_level = mark;
                self.sources.set_row_data(i, d);
            }
        }
    }

    fn set_rows(&mut self, rows: Vec<SourceRow>) {
        self.load_filters_once();
        let rows = sound_nest::order(rows, sound_nest::key);
        // Layers move within their group: the global sources, then the scene's.
        let pictures = |global: bool| -> Vec<usize> {
            (0..rows.len())
                .filter(|i| rows[*i].layout.is_some() && rows[*i].global == global)
                .collect()
        };
        let (global_pictures, scene_pictures) = (pictures(true), pictures(false));
        self.filter_ui.retain(&rows);
        let sounds = filters::sound_sources(&rows);
        source_look::note_guest_sources(&rows);
        let mut data: Vec<SourceData> = rows
            .iter()
            .enumerate()
            .map(|(i, r)| {
                let pictures = if r.global {
                    &global_pictures
                } else {
                    &scene_pictures
                };
                self.build_source_row(i, r, pictures, &sounds)
            })
            .collect();
        // A source just added is selected, as the add-source flow ends (ui-design-system
        // spec, "Add source"); a selected source that is gone is not.
        let old: Vec<i32> = self.sources.iter().map(|d| d.id).collect();
        let mut new = data.iter().filter(|d| !old.contains(&d.id));
        if let (true, Some(added), None) = (self.adding, new.next(), new.next()) {
            self.selected = added.id;
            self.adding = false;
            if self.reveal_shape {
                self.focus_shape = Some(added.id);
                self.reveal_shape = false;
            }
            if rows
                .iter()
                .any(|r| r.id.get() as i32 == added.id && r.kind == Some(SourceKind::Text))
            {
                self.focus_text = Some(added.id);
            }
            if rows
                .iter()
                .any(|r| r.id.get() as i32 == added.id && r.kind == Some(SourceKind::Browser))
            {
                self.focus_browser = Some(added.id);
            }
        } else if !data.iter().any(|d| d.id == self.selected) {
            self.selected = -1;
        }
        let keys: Vec<sound_nest::Key> = rows.iter().map(sound_nest::key).collect();
        self.mark_rows(&mut data, &keys, &rows);
        let out = list_filter::filtered_out(&rows, &self.filters, &self.picked.ids(self.selected));
        for (d, out) in data.iter_mut().zip(out) {
            d.filtered_out = out;
        }
        set_rows(&self.sources, data);
        self.text_settings = rows
            .iter()
            .filter_map(|r| Some((r.id.get() as i32, r.text.clone()?)))
            .collect();
        self.browser_rows = browser_props::rows(&rows);
        self.rows = rows;
        // The Source tab marks the source's own target: it may have changed.
        self.refresh_source_targets();
    }

    /// A source refused access: its permission kind's page number and its fix action
    /// (`permission_text::source_action`); `(-1, 0)` for any other source.
    fn permission_fix(&self, r: &SourceRow) -> (i32, i32) {
        let Some(kind) = refused(r) else {
            return (-1, 0);
        };
        let (rows, waiting) = &self.permissions;
        let info = rows.iter().find(|(k, _)| *k == kind).map(|(_, i)| *i);
        (
            permission_text::kind_code(kind),
            permission_text::source_action(info, *waiting == Some(kind)),
        )
    }

    /// The Mixer: what is heard, the program scene's audio (ADR-0061; the edited scene's
    /// outside studio mode).
    fn set_heard(&mut self, rows: &[SourceRow]) {
        // Meters: one per playing audio source, in list order; ballistics survive for
        // sources that stay.
        self.heard = rows
            .iter()
            .filter(|r| r.meter.is_some())
            .map(|r| HeardFact {
                id: r.id.get(),
                muted: r.heard.unwrap_or(r.audio).muted,
                scene_level: r.heard.is_some(),
                hidden: r.audio.mixer_hidden,
                monitor: r.audio.monitor,
            })
            .collect();
        self.heard_names = rows
            .iter()
            .filter(|r| r.meter.is_some())
            .map(|r| (r.id.get(), r.name.as_str().to_owned()))
            .collect();
        self.mics = silence::mics(rows);
        let mut old: Vec<MeterSlot> = std::mem::take(&mut self.slots);
        for r in rows.iter().filter(|r| r.visible && !r.audio.mixer_hidden) {
            let Some(level) = &r.meter else { continue };
            let slot = match old.iter().position(|s| s.source == r.id) {
                Some(i) if Arc::ptr_eq(&old[i].level, level) => old.swap_remove(i),
                _ => MeterSlot {
                    source: r.id,
                    level: Arc::clone(level),
                    ballistics: Meter::new(),
                    shown: None,
                    readout: None,
                },
            };
            self.slots.push(slot);
        }
        let own = self.scene_levels().is_some();
        let meters: Vec<MeterRow> = rows
            .iter()
            .filter(|r| !r.audio.mixer_hidden && mixer_source(r))
            .map(|r| {
                let live = r.meter.is_some();
                // What is heard: the program scene's own level over the source's
                // (ADR-0091 decision 3); the fader edits that.
                let heard = r.heard.unwrap_or(r.audio);
                let id = r.id.get() as i32;
                let mut row = MeterRow {
                    id,
                    muted: heard.muted,
                    volume: fader::position_of(heard.volume),
                    volume_text: if live {
                        fader::volume_text(heard.volume).into()
                    } else {
                        "Not running".into()
                    },
                    name: r.name.as_str().into(),
                    icon: source_icon(r.kind).into(),
                    global: r.global,
                    monitor: monitor::mode_code(r.audio.monitor),
                    solo: self.is_soloed(r.id.get()),
                    live,
                    scene_level: own,
                    ..MeterRow::default()
                };
                // A fader or name change must not clear the bar the meter tick paints.
                if live && let Some(old) = self.meter_row(id) {
                    row.lo_from = old.lo_from;
                    row.lo_to = old.lo_to;
                    row.mi_from = old.mi_from;
                    row.mi_to = old.mi_to;
                    row.hi_from = old.hi_from;
                    row.hi_to = old.hi_to;
                    row.peak = old.peak;
                    row.peak_zone = old.peak_zone;
                    row.clipped = old.clipped;
                }
                row
            })
            .collect();
        let values = self.meter_values.carried(&meters);
        reindex_meters(&mut self.meter_values.index, &mut self.slots, &meters);
        meter_helpers::set_strips(&self.meters, meters);
        self.meter_values.set_rows(values);
        // Hidden sources are heard but not metered: names only (ADR-0080).
        let hidden: Vec<MeterRow> = rows
            .iter()
            .filter(|r| r.audio.mixer_hidden && mixer_source(r))
            .map(|r| MeterRow {
                id: r.id.get() as i32,
                muted: r.heard.unwrap_or(r.audio).muted,
                name: r.name.as_str().into(),
                icon: source_icon(r.kind).into(),
                global: r.global,
                ..MeterRow::default()
            })
            .collect();
        set_rows(&self.hidden_meters, hidden);
    }

    /// The Mixer row already showing `id`, so a later `Heard` can keep its bar.
    fn meter_row(&self, id: i32) -> Option<MeterRow> {
        (0..self.meters.row_count())
            .find_map(|i| self.meters.row_data(i).filter(|row| row.id == id))
    }

    /// Why a recording or stream started now would carry no voice; `None` while a
    /// sound source of the program scene is heard.
    pub fn silence(&self) -> Option<String> {
        silence::reason(&self.mics, self.strips.master_audio)
    }

    /// True when a press of Record (`stream` false) or Go live would start an output
    /// now: it is off and nothing it already says blocks it. The silent output
    /// question is asked only then, never before a start that would be refused.
    pub fn would_start(&self, stream: bool, main: bool) -> bool {
        if self.cannot_record.is_some() {
            return false;
        }
        match (stream, main) {
            (false, true) => self.rec_state == rec_state::OFF,
            (true, true) => {
                self.st_state == st_state::OFF && self.stream_request(OutputCanvas::Main).is_ok()
            }
            (false, false) => self.vertical.is_some() && self.vertical_rec == VerticalOut::Off,
            (true, false) => {
                self.vertical.is_some()
                    && self.vertical_st == VerticalOut::Off
                    && self.vertical_stream_set_up()
            }
        }
    }

    /// An output of `which` (0 recording, 1 stream) started: the notice when its
    /// press did not check for silence and no microphone is heard.
    fn silent_start(&mut self, which: usize, out: &mut Applied) {
        let checked = std::mem::take(&mut self.silence_checked[which]);
        if checked || !self.warn_silent {
            return;
        }
        if let Some(why) = self.silence() {
            out.notice = Some(if which == 0 {
                format!("Recording without sound: {why}")
            } else {
                format!("Live without sound: {why}")
            });
        }
    }

    /// True while meters need refreshing.
    pub fn has_meters(&self) -> bool {
        !self.slots.is_empty() || self.strips.metered()
    }

    /// The live levels of a filter's meter, as bar positions (see `FilterUi::levels`).
    pub fn filter_levels(&self, filter: i32) -> (f32, f32) {
        self.filter_ui.levels(filter)
    }
}

/// What [`StudioUi::apply`] asks of the shell.
#[derive(Default)]
pub struct Applied {
    pub error: Option<String>,
    /// Writer-thread work the answer started (the collection a switch left is deleted):
    /// await it and show its error.
    pub written: Option<library_ops::EntryWrite>,
    /// A notice for the error bar that is not a failure (a start without a heard
    /// microphone).
    pub notice: Option<String>,
    pub preview: Option<Option<rbs_gpu::share::PreviewEndpoint>>,
    /// The preview scene's picture endpoint changed (studio mode, ADR-0061): connect to
    /// it, or close that picture for `None`.
    pub scene_preview: Option<Option<rbs_gpu::share::PreviewEndpoint>>,
    /// The vertical canvas's picture endpoint changed (ADR-0093): connect to it, or
    /// close that picture for `None`.
    pub vertical_preview: Option<Option<rbs_gpu::share::PreviewEndpoint>>,
    /// A vertical canvas was just added: a closed Vertical panel opens.
    pub vertical_added: bool,
    /// Studio mode just started: a closed Preview panel opens (UI spec, Studio mode).
    pub studio_mode_started: bool,
    /// A plain frame was just added and selected: open Properties on its border.
    pub focus_shape: Option<i32>,
    /// A text source was just added and selected: open Properties on its Text tab.
    pub focus_text: Option<i32>,
    /// A browser page was just added and selected: open Properties on its Page tab.
    pub focus_browser: Option<i32>,
    /// A control API client asked to switch: scene collections (`true`) or output
    /// profiles to the entry with this id. The caller switches as the File menu
    /// does and then calls [`StudioUi::refresh_library`], which answers the host.
    pub switch: Option<(bool, String)>,
    /// `import.obs.run` wrote a new collection and profile; `true`: it added hotkeys,
    /// so the shell reloads its shortcuts.
    pub obs_imported: Option<bool>,
    /// The virtual camera started or stopped sending (`Some(None)`: it does not send).
    pub camera: Option<Option<rbs_app::studio_host::CameraStatus>>,
    /// Updates of settings the shell keeps: the replay buffer (ADR-0088) and Swap
    /// after transition.
    pub shell: Vec<Update>,
    /// Projector news (ADR-0125): a host id, its picture and its state, for the
    /// shell's projector windows.
    pub projectors: Vec<(
        u32,
        Option<rbs_gpu::share::PreviewEndpoint>,
        rbs_app::studio_host::ProjectorState,
    )>,
    /// Interact window news (ADR-0132 decision 6): a source, its picture and its
    /// state, for the shell's Interact windows.
    pub interacts: Vec<(
        SourceId,
        Option<rbs_gpu::share::PreviewEndpoint>,
        rbs_app::studio_host::InteractState,
    )>,
}

/// media source `id`, as the rows show them.
#[cfg(test)]
#[allow(clippy::unwrap_used)] // Tests fail by panicking.
pub(crate) mod tests;
