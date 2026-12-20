//! The source type registry: adapters in, node descriptors and node instances out.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use crate::SourceMapping;
use rbs_audio::{AudioGraphConfig, InputNode};
use rbs_audio_io::caps as audio_caps;
use rbs_audio_io::{
    AudioBackend, AudioIoError, AudioOutput, EndpointId, EndpointKind, InputRequest, OutputRequest,
};
use rbs_capture::caps as capture_caps;
use rbs_capture::{CaptureError, CaptureFactory, CaptureRequest, TargetId, TargetKind};
use rbs_core::capability::{CapabilitySet, CapabilityValue, Constraint, Requirement};
use rbs_core::media::{ColorRange, MatrixCoefficients, Size};
use rbs_core::registry::{AdapterFactory, AdapterId, DuplicateAdapter, Registry};
use rbs_core::time::Clock;
use rbs_core::timing::FrameRate;
use rbs_graph::node::{NodeDescriptor, NodeTypeId};
use rbs_nodes::{CaptureSourceNode, StillSourceNode};
use rbs_scene::activity::ActivityTraits;
use rbs_scene::binder::{COMPOSITOR_TYPE, MIXER_TYPE, NodeTypes};
use rbs_scene::model::{SettingValue, Settings, Source};

pub use crate::instance::{
    AudioSource, BrowserSource, MediaSource, SourceInstance, StillSource, TextSource, VideoSource,
};
pub use crate::media_settings::apply_media_live;
use crate::media_settings::{media_range, validate_media};
use crate::permissions::{self, AdapterAnswer, PermissionInfo, PermissionKind};
use crate::types::{self, SourceClass, class_of, keys};

/// Largest sync offset an audio source may ask for, unless the context says otherwise.
pub const DEFAULT_MAX_AUDIO_OFFSET: Duration = Duration::from_millis(200);

/// Why a source could not be instantiated or listed.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceError {
    /// The type is not a built-in source type.
    UnknownType(NodeTypeId),
    /// No probed adapter can capture this kind.
    NoAdapter(NodeTypeId),
    /// The `adapter` setting names an adapter that is not registered, not probed, or
    /// cannot capture this kind.
    AdapterUnavailable(AdapterId),
    /// No `target` setting, and no default target exists (windows have no default;
    /// no display, camera or endpoint is present).
    NoTarget(NodeTypeId),
    /// A setting has the wrong type or an impossible value.
    InvalidSetting {
        /// The key.
        key: &'static str,
        /// What it must be.
        expected: &'static str,
    },
    /// The capture adapter refused.
    Capture(CaptureError),
    /// The audio adapter refused.
    Audio(AudioIoError),
    /// A still source's picture could not be read or made (ADR-0074).
    Image(String),
    /// A media file could not be opened or decoded (ADR-0108). Same role as `Image`.
    Media(String),
}

impl SourceError {
    /// The cause this error stands for, for the typed unavailable state (ADR-0077):
    /// a capture target or audio endpoint that is gone, refused or busy, else `Other`.
    pub fn fault(&self) -> rbs_core::fault::SourceFault {
        use rbs_core::fault::SourceFault;
        match self {
            SourceError::Capture(e) => rbs_nodes::capture_fault(e),
            SourceError::Audio(AudioIoError::EndpointNotFound | AudioIoError::EndpointLost) => {
                SourceFault::TargetGone
            }
            SourceError::Audio(
                AudioIoError::PermissionDenied | AudioIoError::PermissionNotDetermined,
            ) => SourceFault::PermissionDenied,
            SourceError::Audio(AudioIoError::DeviceBusy) => SourceFault::Busy,
            _ => SourceFault::Other,
        }
    }
}

impl fmt::Display for SourceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SourceError::UnknownType(t) => write!(f, "unknown source type {t}"),
            SourceError::NoAdapter(t) => write!(f, "no adapter can capture {t}"),
            SourceError::AdapterUnavailable(a) => write!(f, "adapter {a} is not available"),
            SourceError::NoTarget(t) => write!(f, "no target chosen and no default for {t}"),
            SourceError::InvalidSetting { key, expected } => {
                write!(f, "setting {key:?} must be {expected}")
            }
            SourceError::Capture(e) => write!(f, "capture: {e}"),
            SourceError::Audio(e) => write!(f, "audio: {e}"),
            SourceError::Image(e) => write!(f, "picture: {e}"),
            SourceError::Media(e) => write!(f, "media: {e}"),
        }
    }
}

impl std::error::Error for SourceError {}

/// A target a source of some type can capture, for pickers and for headless defaults.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceTarget {
    /// The adapter that listed it; store it as the `adapter` setting.
    pub adapter: AdapterId,
    /// The target or endpoint id; store it as the `target` setting.
    pub target: String,
    /// Human readable name from the OS.
    pub name: String,
    /// The OS default of its kind (audio endpoints only; capture has no default).
    pub is_default: bool,
    /// Native size in pixels when the adapter knows it (displays and windows), so a
    /// picker can place the source with its aspect ratio. A display's size is the
    /// framebuffer in physical pixels.
    pub size: Option<(u32, u32)>,
    /// OS pixels per logical point of a display, when the adapter read it (ADR-0102).
    /// The canvas uses [`Self::size`] and is not multiplied by this.
    pub scale: Option<rbs_capture::DisplayScale>,
    /// The application that owns a window, when the OS tells it (grouping only).
    pub app: Option<String>,
    /// What a camera offers, empty for everything else: the modes the Source settings
    /// window lists.
    pub modes: Vec<SourceMode>,
    /// The opaque id of the audio input that belongs with a camera (its microphone),
    /// when the capture adapter knows it; the audio adapter resolves it (ADR-0096).
    pub related_audio: Option<String>,
    /// A display's work area in the same pixels as [`Self::size`] (ADR-0104).
    /// `None` when the adapter did not report one.
    pub work_rect: Option<rbs_capture::WorkRect>,
    /// Where a window or application is now, when the adapter can tell (ADR-0212).
    pub presence: Option<rbs_capture::Presence>,
    /// The display target id an application's picture is from (ADR-0212).
    pub display: Option<String>,
}

/// A playback device a monitor can use ([`SourceTypes::monitor_devices`]).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonitorDevice {
    /// The adapter that listed it.
    pub adapter: AdapterId,
    /// The endpoint id; store it as the monitor device.
    pub target: String,
    /// Human readable name from the OS.
    pub name: String,
    /// The OS default output.
    pub is_default: bool,
    /// The physical device, shared with a loopback endpoint of the same device.
    pub device_key: Option<String>,
}

/// One mode of a camera: a picture size and the frame rates it runs at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SourceMode {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Lowest whole frame rate.
    pub min_fps: u32,
    /// Highest whole frame rate.
    pub max_fps: u32,
}

fn source_modes(modes: &[rbs_capture::CameraMode]) -> Vec<SourceMode> {
    let whole = |r: rbs_core::timing::FrameRate| {
        let r = r.per_second();
        u32::try_from((u64::from(r.num()) + u64::from(r.den()) / 2) / u64::from(r.den().max(1)))
            .unwrap_or(u32::MAX)
    };
    modes
        .iter()
        .map(|m| SourceMode {
            width: m.width,
            height: m.height,
            min_fps: whole(m.min_frame_rate),
            max_fps: whole(m.max_frame_rate),
        })
        .collect()
}

/// One adapter's OS picker for a capture kind, from [`SourceTypes::pickers`]. It holds
/// the adapter's factory only (no resources), so a host can move it to a thread of its
/// own while the dialog is up.
#[derive(Clone)]
pub struct SourcePicker {
    factory: Arc<dyn CaptureFactory>,
    kind: TargetKind,
}

impl fmt::Debug for SourcePicker {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SourcePicker")
            .field("adapter", &self.factory.id())
            .field("kind", &self.kind)
            .finish()
    }
}

impl SourcePicker {
    /// The adapter that shows the picker.
    pub fn adapter(&self) -> AdapterId {
        self.factory.id()
    }

    /// Its display name, for a "choose with ..." entry.
    pub fn adapter_name(&self) -> &str {
        self.factory.display_name()
    }

    /// Shows the OS picker and blocks until the user chooses or closes it (capture port
    /// `pick`): never call it on a real-time thread, and expect it to block for as long
    /// as the dialog is up. A closed picker is `Capture(CaptureError::Cancelled)`, not a
    /// denial. The returned target is stored like a listed one (`adapter` and `target`
    /// settings); its id carries the OS restore token. Not a default target
    /// (`is_default` is false).
    pub fn pick(&self) -> Result<SourceTarget, SourceError> {
        let t = self.factory.pick(self.kind).map_err(SourceError::Capture)?;
        Ok(SourceTarget {
            adapter: self.factory.id(),
            target: t.id.as_str().to_owned(),
            name: t.name,
            is_default: false,
            size: t.size,
            scale: t.scale,
            app: t.app,
            modes: Vec::new(),
            related_audio: None,
            work_rect: t.work_rect,
            presence: t.presence,
            display: t.display.map(|d| d.as_str().to_owned()),
        })
    }
}

/// What [`SourceTypes::instantiate`] needs besides the source.
#[non_exhaustive]
#[derive(Clone)]
pub struct InstanceContext {
    /// The master clock (ADR-0004); capture frames and audio samples are stamped
    /// with it.
    pub clock: Arc<dyn Clock>,
    /// The audio partition's format, block size and latency.
    pub audio: AudioGraphConfig,
    /// Largest sync offset an audio source may ask for (sizes its FIFO).
    pub max_audio_offset: Duration,
    /// Shared cap of two browser helpers (ADR-0109). The composition root passes one
    /// budget into every instantiate.
    pub browser_budget: Arc<crate::browser::BrowserBudget>,
    /// Helper tree the composition root wires. `None` until it sets a path.
    pub browser_tree: Option<Arc<dyn crate::browser::BrowserTree>>,
    /// The main canvas's size and frame rate, when the caller knows them. Captures
    /// never run faster than this rate, and a capture without an `fps` setting runs at
    /// it; a camera without a size setting asks for this size (audit C-02, C-21).
    /// `None`: settings alone decide (the device's largest size and fastest rate).
    pub canvas: Option<(Size, FrameRate)>,
    /// The source entry's picture mapping (ADR-0165 decision 5), for the source being
    /// instantiated; a capture source passes it to its session and node. `None`: no
    /// mapping is ever asked for.
    pub mapping: Option<SourceMapping>,
    /// The cursor track's override of *Show the cursor* (ADR-0249 decision 1):
    /// `Some(false)` while Settings › Recording › *Cursor as a separate track* is on,
    /// `None` otherwise. It wins over the saved `cursor` setting of every type whose
    /// schema has that key ([`crate::schema::has_cursor`]); the saved value is never
    /// written.
    pub cursor_override: Option<bool>,
}

impl InstanceContext {
    /// A context with the default maximum audio offset.
    pub fn new(clock: Arc<dyn Clock>, audio: AudioGraphConfig) -> Self {
        Self {
            clock,
            audio,
            max_audio_offset: DEFAULT_MAX_AUDIO_OFFSET,
            browser_budget: crate::browser::BrowserBudget::shared(),
            browser_tree: None,
            canvas: None,
            mapping: None,
            cursor_override: None,
        }
    }

    /// Sets the cursor track's override (see [`Self::cursor_override`]).
    pub fn with_cursor_override(mut self, cursor: Option<bool>) -> Self {
        self.cursor_override = cursor;
        self
    }

    /// Lends the source entry's picture mapping to the instance (see [`Self::mapping`]).
    pub fn with_mapping(mut self, mapping: SourceMapping) -> Self {
        self.mapping = Some(mapping);
        self
    }

    /// Sets the main canvas's size and frame rate (see [`Self::canvas`]).
    pub fn with_canvas(mut self, size: Size, rate: FrameRate) -> Self {
        self.canvas = Some((size, rate));
        self
    }

    /// Sets the largest sync offset an audio source may ask for.
    pub fn with_max_audio_offset(mut self, offset: Duration) -> Self {
        self.max_audio_offset = offset;
        self
    }

    /// Shares the browser cap and the helper tree across sources.
    pub fn with_browser(
        mut self,
        budget: Arc<crate::browser::BrowserBudget>,
        tree: Option<Arc<dyn crate::browser::BrowserTree>>,
    ) -> Self {
        self.browser_budget = budget;
        self.browser_tree = tree;
        self
    }
}

/// Node descriptors by type id, for the scene binder. A snapshot: build a new one with
/// [`SourceTypes::node_types`] after registering or probing adapters.
#[derive(Debug, Clone, Default)]
pub struct NodeTypeTable {
    types: BTreeMap<NodeTypeId, Arc<NodeDescriptor>>,
    /// The sound node type of each picture-and-sound source type (ADR-0106).
    sounds: BTreeMap<NodeTypeId, NodeTypeId>,
}

impl NodeTypeTable {
    /// Adds or replaces a type (for example a plugin's node type).
    pub fn insert(&mut self, type_id: NodeTypeId, descriptor: NodeDescriptor) {
        self.types.insert(type_id, Arc::new(descriptor));
    }

    /// Names `sound` as the sound node type of the source type `picture` (ADR-0106
    /// decision 2). `sound` must be in the table too.
    pub fn insert_sound(&mut self, picture: NodeTypeId, sound: NodeTypeId) {
        self.sounds.insert(picture, sound);
    }

    /// The type ids in the table.
    pub fn ids(&self) -> impl Iterator<Item = &NodeTypeId> {
        self.types.keys()
    }
}

impl NodeTypes for NodeTypeTable {
    fn descriptor(&self, type_id: &NodeTypeId) -> Option<Arc<NodeDescriptor>> {
        self.types.get(type_id).cloned()
    }

    fn sound_type(&self, picture: &NodeTypeId) -> Option<NodeTypeId> {
        self.sounds.get(picture).cloned()
    }

    /// From the type's registry record (ADR-0221): a text takes every settings
    /// change in place (ADR-0129 decision 5).
    fn live_settings(&self, type_id: &NodeTypeId) -> bool {
        crate::source_type(type_id).is_some_and(|t| t.live_settings)
    }

    /// From the type's registry record: a media file's play keys, a page's live
    /// options, a slide show's schema keys (ADR-0108 decision 12, ADR-0132, ADR-0171).
    fn is_live_key(&self, type_id: &NodeTypeId, key: &str) -> bool {
        crate::source_type(type_id).is_some_and(|t| t.live_keys.contains(key))
    }

    /// From the type's registry record (ADR-0152 decisions 4 and 5); a type nobody
    /// registered runs while placed.
    fn activity(&self, type_id: &NodeTypeId) -> ActivityTraits {
        activity_traits(type_id)
    }
}

pub use crate::activity::activity_traits;

/// The capture and audio input adapters, and the source types they provide.
///
/// Control thread only. Registering an adapter costs nothing: adapters hold no
/// resources until a session or stream starts (P13).
pub struct SourceTypes {
    capture: Registry<dyn CaptureFactory>,
    audio: Registry<dyn AudioBackend>,
    media: Registry<dyn rbs_media_decode::MediaDecoderFactory>,
    /// Text renderers, in registration order (ADR-0129 decision 2).
    text: Vec<Arc<dyn rbs_text::TextRenderer>>,
    /// Local wall time for live texts, from the composition root (ADR-0129 decision 11).
    text_clock: Option<Arc<dyn crate::text_worker::TextClock>>,
    /// How `keys` texts write shortcuts: the host OS's convention (ADR-0266).
    shortcut_style: crate::text_live::ShortcutStyle,
    /// The process's input monitor, lent to pointer filters (ADR-0165; `input.rs`).
    pub(crate) input: Option<rbs_input::InputMonitor>,
    /// Host services the composition root adds to filters, such as a person mask
    /// backend (ADR-0179 decision 7; `input.rs`).
    pub(crate) served: rbs_filters::Needs,
    /// Live decoders for guest sources (ADR-0139); the type is installed once complete.
    guest: crate::guest::GuestDecoding,
    /// Composition-root NDI helper supervisor (ADR-0229); installed when runtime exists.
    ndi: Option<Arc<dyn crate::ndi::NdiTree>>,
    /// The SRT source's ingest adapters and AAC decoder (ADR-0275); its video decoders
    /// are the guest's.
    srt: crate::srt::SrtDecoding,
}

impl Default for SourceTypes {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for SourceTypes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SourceTypes")
            .field("capture", &self.capture.ids().collect::<Vec<_>>())
            .field("audio", &self.audio.ids().collect::<Vec<_>>())
            .finish()
    }
}

/// The OS prompts for one permission kind, taken out of the registry so a host can
/// show them on a worker thread (ADR-0141 decision 4).
pub struct PermissionRequest {
    kind: PermissionKind,
    capture: Vec<(Arc<dyn CaptureFactory>, TargetKind)>,
    audio: Vec<(Arc<dyn AudioBackend>, EndpointKind)>,
    input: Option<rbs_input::InputMonitor>,
}

impl PermissionRequest {
    /// The kind asked for.
    pub fn kind(&self) -> PermissionKind {
        self.kind
    }

    /// True when no adapter would prompt.
    pub fn is_empty(&self) -> bool {
        self.capture.is_empty() && self.audio.is_empty() && self.input.is_none()
    }

    /// Shows the prompts, one after another; blocks until each is answered.
    pub fn run(self) {
        for (f, t) in self.capture {
            let _ = f.request_permission(t);
        }
        for (b, e) in self.audio {
            let _ = b.request_permission(e);
        }
        if let Some(monitor) = self.input {
            let _ = monitor.request_permission();
        }
    }
}

fn cap_flag(caps: &CapabilitySet, key: &rbs_core::capability::CapabilityKey) -> bool {
    matches!(caps.get(key), Some(CapabilityValue::Flag(true)))
}

fn capture_requirement(kind: TargetKind) -> Requirement {
    Requirement::new().with(
        capture_caps::TARGET_KINDS,
        Constraint::Includes(kind.as_str().to_owned()),
    )
}

fn audio_requirement(kind: EndpointKind) -> Requirement {
    Requirement::new().with(
        audio_caps::INPUT_KINDS,
        Constraint::Includes(kind.as_str().to_owned()),
    )
}

/// The option keys of a source type (ADR-0133 decision 2): the settings Reset source and
/// Paste attributes may change. Every other key a type uses is an identity key (which
/// device, window, file, URL or picture), never pasted or reset. Empty for a type without
/// options and for any type that is not built in (plugin types, until their manifest
/// declares option keys). The host never resets or pastes `exclude_own_process` on a
/// companion source (decision 2, companion rule).
pub fn option_keys(type_id: &NodeTypeId) -> Vec<&'static str> {
    // Every built-in type's schema flags its option fields (ADR-0213 decision 1).
    crate::schema::option_keys_of(type_id).unwrap_or_default()
}

/// Checks `settings` for a source of `type_id` without touching any device: only keys the
/// type uses, each of the right kind, a size given as both sides, a sane size and rate.
/// What the OS offers (does the target exist, does the camera have this mode) is only
/// known when the source opens and shows in its status then.
pub fn validate_settings(type_id: &NodeTypeId, settings: &Settings) -> Result<(), SourceError> {
    if let Some(checked) = crate::schema::check_whole(type_id, settings) {
        return checked;
    }
    // Every built-in type has a schema (ADR-0213).
    Err(SourceError::UnknownType(type_id.clone()))
}

pub(crate) fn text<'a>(
    settings: &'a Settings,
    key: &'static str,
) -> Result<Option<&'a str>, SourceError> {
    match settings.get(key) {
        None => Ok(None),
        Some(SettingValue::Text(t)) => Ok(Some(t.as_str())),
        Some(_) => Err(SourceError::InvalidSetting {
            key,
            expected: "text",
        }),
    }
}

pub(crate) fn flag(settings: &Settings, key: &'static str) -> Result<Option<bool>, SourceError> {
    match settings.get(key) {
        None => Ok(None),
        Some(SettingValue::Bool(b)) => Ok(Some(*b)),
        Some(_) => Err(SourceError::InvalidSetting {
            key,
            expected: "a bool",
        }),
    }
}

/// Picks the adapter: the named one if it is a candidate, else the best candidate.
fn choose<F: ?Sized + AdapterFactory>(
    candidates: &[Arc<F>],
    named: Option<&str>,
    type_id: &NodeTypeId,
) -> Result<Vec<Arc<F>>, SourceError> {
    match named {
        Some(name) => candidates
            .iter()
            .find(|c| c.id().as_str() == name)
            .map(|c| vec![Arc::clone(c)])
            .ok_or_else(|| SourceError::AdapterUnavailable(AdapterId::new(name))),
        None if candidates.is_empty() => Err(SourceError::NoAdapter(type_id.clone())),
        None => Ok(candidates.to_vec()),
    }
}

impl SourceTypes {
    /// An empty registry: only the compositor and mixer types are installed.
    pub fn new() -> Self {
        Self {
            capture: Registry::new(),
            audio: Registry::new(),
            media: Registry::new(),
            text: Vec::new(),
            text_clock: None,
            shortcut_style: crate::text_live::ShortcutStyle::Words,
            input: None,
            served: rbs_filters::Needs::NONE,
            guest: crate::guest::GuestDecoding::default(),
            ndi: None,
            srt: crate::srt::SrtDecoding::default(),
        }
    }

    /// Registers the composition root's NDI helper supervisor (ADR-0229). The NDI source
    /// type counts as installed while its runtime is found on this computer.
    pub fn register_ndi(&mut self, tree: Arc<dyn crate::ndi::NdiTree>) {
        self.ndi = Some(tree);
    }

    /// Registered NDI helper supervisor, if any.
    pub fn ndi_tree(&self) -> Option<Arc<dyn crate::ndi::NdiTree>> {
        self.ndi.clone()
    }

    /// Registers a text renderer; the text source type is installed while one is
    /// registered. A renderer holds no font memory until it first draws (P13).
    pub fn register_text(&mut self, renderer: Arc<dyn rbs_text::TextRenderer>) {
        self.text.push(renderer);
    }

    /// The renderer for `block` (ADR-0129 decision 2): the first registered one that
    /// draws colour glyphs when the text has emoji, else the first registered.
    pub fn text_renderer(
        &self,
        block: &rbs_text::TextBlock,
    ) -> Option<Arc<dyn rbs_text::TextRenderer>> {
        crate::text::pick_renderer(&self.text, block)
    }

    /// Sets the local wall clock live texts read (the composition root's, with the
    /// time zone). Without one, clocks read UTC.
    pub fn set_text_clock(&mut self, clock: Arc<dyn crate::text_worker::TextClock>) {
        self.text_clock = Some(clock);
    }

    /// How `keys` text sources write shortcuts (ADR-0266 decision 5): the host OS's
    /// convention, chosen by the composition root. Default `Words`.
    pub fn set_shortcut_style(&mut self, style: crate::text_live::ShortcutStyle) {
        self.shortcut_style = style;
    }

    /// The style set with [`Self::set_shortcut_style`].
    pub fn shortcut_style(&self) -> crate::text_live::ShortcutStyle {
        self.shortcut_style
    }

    /// The local wall clock set with [`Self::set_text_clock`].
    pub fn text_clock(&self) -> Option<Arc<dyn crate::text_worker::TextClock>> {
        self.text_clock.clone()
    }

    /// The registered text renderers, for the text worker.
    pub fn text_renderers(&self) -> Vec<Arc<dyn rbs_text::TextRenderer>> {
        self.text.clone()
    }

    /// Registers a capture adapter. Call [`probe`](Self::probe) afterwards.
    pub fn register_capture(
        &mut self,
        factory: Arc<dyn CaptureFactory>,
    ) -> Result<(), DuplicateAdapter> {
        self.capture.register(factory)
    }

    /// Registers an audio input adapter. Call [`probe`](Self::probe) afterwards.
    pub fn register_audio(
        &mut self,
        backend: Arc<dyn AudioBackend>,
    ) -> Result<(), DuplicateAdapter> {
        self.audio.register(backend)
    }

    /// Registers a media-file decoder. Call [`probe`](Self::probe) afterwards.
    /// The scene type id stays `org.rbs.source.media`; this id is only the adapter.
    pub fn register_media(
        &mut self,
        factory: Arc<dyn rbs_media_decode::MediaDecoderFactory>,
    ) -> Result<(), DuplicateAdapter> {
        self.media.register(factory)
    }

    /// The live decoders guest sources use (ADR-0139): the composition root adds the
    /// platform's video decoder factories and the Opus decoder, and the studio sets
    /// where pictures should live. The guest type is installed once both are there.
    pub fn guest_decoding(&mut self) -> &mut crate::guest::GuestDecoding {
        &mut self.guest
    }

    /// The SRT source's ingest adapters and AAC decoder (ADR-0275): the composition
    /// root adds them; the live video decoders and the worker thread policy are the
    /// guest's ([`Self::guest_decoding`]). The type is installed once all are there.
    pub fn srt_decoding(&mut self) -> &mut crate::srt::SrtDecoding {
        &mut self.srt
    }

    /// The class policy for guest threads (ADR-0243 decision 2), when the composition
    /// root set one.
    pub fn guest_thread_policy(&self) -> Option<Arc<dyn rbs_core::thread::ThreadPolicy>> {
        self.guest.thread_policy()
    }

    /// A new Opus decoder for the guest return's playback (ADR-0206 decision 9).
    pub fn guest_audio_decoder(
        &self,
    ) -> Result<Box<dyn rbs_codec::AudioDecoder>, rbs_codec::CreateError> {
        self.guest.audio_decoder()
    }

    /// A guest picture node and its control for the guest's Host view (ADR-0206
    /// decision 9): the host's return picture, decoded with the guest decoders, in no
    /// scene. `NoAdapter` until the guest decoders are complete.
    pub fn guest_picture(
        &self,
        clock: Arc<dyn Clock>,
    ) -> Result<crate::guest::GuestSource, SourceError> {
        if !self.guest.is_complete() {
            return Err(SourceError::NoAdapter(NodeTypeId::new_static(
                crate::guest::GUEST_SOURCE_TYPE,
            )));
        }
        Ok(crate::guest::guest_source(
            crate::guest::next_worker_number(),
            clock,
            AudioGraphConfig::default(),
            self.guest.clone(),
            crate::guest::settings::read_settings(&Settings::new()),
        ))
    }

    /// The capture adapters, to set a preference order or the user's choice.
    pub fn capture_adapters(&mut self) -> &mut Registry<dyn CaptureFactory> {
        &mut self.capture
    }

    /// Whether the capture adapter `adapter` honours a camera's colour choice
    /// (`capture.color.override`, ADR-0175), so a window can offer it.
    pub fn camera_color_choice(&self, adapter: &AdapterId) -> bool {
        self.capture.capabilities(adapter).is_some_and(|c| {
            c.get(&rbs_capture::caps::COLOR_OVERRIDE) == Some(&CapabilityValue::Flag(true))
        })
    }

    /// Whether the capture adapter `adapter` lists the windows of a display
    /// (`capture.window_areas`, ADR-0210).
    pub fn window_areas_supported(&self, adapter: &AdapterId) -> bool {
        self.capture.capabilities(adapter).is_some_and(|c| {
            c.get(&rbs_capture::caps::WINDOW_AREAS) == Some(&CapabilityValue::Flag(true))
        })
    }

    /// Whether the capture adapter `adapter` honours the capture option `option`
    /// (`caps::OPTION_MENU_BAR`, `caps::OPTION_WINDOW_SHADOWS`, ADR-0212) for targets of
    /// `kind`, so a window can offer it.
    pub fn capture_option(
        &self,
        adapter: &AdapterId,
        option: &rbs_core::capability::CapabilityKey,
        kind: rbs_capture::TargetKind,
    ) -> bool {
        self.capture.capabilities(adapter).is_some_and(|c| {
            matches!(c.get(option), Some(CapabilityValue::Set(kinds)) if kinds.iter().any(|k| k == kind.as_str()))
        })
    }

    /// [`Self::capture_option`] for a source with no `adapter` setting, which runs on
    /// whichever adapter lists its target: true when any registered capture adapter
    /// declares `option` for `kind`.
    pub fn any_capture_option(
        &self,
        option: &rbs_core::capability::CapabilityKey,
        kind: rbs_capture::TargetKind,
    ) -> bool {
        self.capture
            .ids()
            .any(|id| self.capture_option(id, option, kind))
    }

    /// The audio input adapters, to set a preference order or the user's choice.
    pub fn audio_adapters(&mut self) -> &mut Registry<dyn AudioBackend> {
        &mut self.audio
    }

    /// The status of an OS permission kind across every installed adapter that
    /// serves it (ADR-0141). Fast: calls `permission` only, never prompts.
    pub fn permission(&self, kind: PermissionKind) -> PermissionInfo {
        permissions::fold(&self.permission_answers(kind))
    }

    /// Asks the OS for `kind` where an adapter says "not asked" and can prompt, then
    /// reads the status again. Blocks while a prompt is shown: call it from a thread
    /// that is neither the UI thread nor a real-time thread (ADR-0141 decision 4).
    pub fn request_permission(&self, kind: PermissionKind) -> PermissionInfo {
        self.permission_request(kind).run();
        self.permission(kind)
    }

    /// The prompts [`request_permission`](Self::request_permission) would show, as a
    /// value a host can run on its own worker thread without holding the registry.
    pub fn permission_request(&self, kind: PermissionKind) -> PermissionRequest {
        let mut request = PermissionRequest {
            kind,
            capture: Vec::new(),
            audio: Vec::new(),
            input: self.input_request(kind),
        };
        for &t in kind.target_kinds() {
            let prompt_key = capture_caps::permission_keys(t).2;
            for f in self.capture_candidates(t) {
                let prompt = self
                    .capture
                    .capabilities(&f.id())
                    .is_some_and(|c| cap_flag(c, &prompt_key));
                if prompt && f.permission(t) == rbs_capture::Permission::NotDetermined {
                    request.capture.push((f, t));
                }
            }
        }
        for &e in kind.endpoint_kinds() {
            let Some((_, prompt_key)) = audio_caps::permission_keys(e) else {
                continue;
            };
            for b in self.audio_candidates(e) {
                let prompt = self
                    .audio
                    .capabilities(&b.id())
                    .is_some_and(|c| cap_flag(c, &prompt_key));
                if prompt && b.permission(e) == rbs_audio_io::Permission::NotDetermined {
                    request.audio.push((b, e));
                }
            }
        }
        request
    }

    fn permission_answers(&self, kind: PermissionKind) -> Vec<AdapterAnswer> {
        let mut answers: Vec<AdapterAnswer> = self.input_answer(kind).into_iter().collect();
        for &t in kind.target_kinds() {
            let (has, restart, prompt) = capture_caps::permission_keys(t);
            for f in self.capture_candidates(t) {
                let Some(caps) = self.capture.capabilities(&f.id()) else {
                    continue;
                };
                let picked = matches!(
                    caps.get(&capture_caps::TARGET_PICKER),
                    Some(CapabilityValue::Set(s)) if s.iter().any(|k| k == t.as_str())
                );
                answers.push(AdapterAnswer {
                    answer: f.permission(t).into(),
                    has_permission: cap_flag(caps, &has),
                    can_prompt: cap_flag(caps, &prompt),
                    restart: cap_flag(caps, &restart),
                    consent_per_pick: picked && cap_flag(caps, &capture_caps::PICK_CONSENT),
                });
            }
        }
        for &e in kind.endpoint_kinds() {
            let Some((has, prompt)) = audio_caps::permission_keys(e) else {
                continue;
            };
            for b in self.audio_candidates(e) {
                let Some(caps) = self.audio.capabilities(&b.id()) else {
                    continue;
                };
                answers.push(AdapterAnswer {
                    answer: b.permission(e).into(),
                    has_permission: cap_flag(caps, &has),
                    can_prompt: cap_flag(caps, &prompt),
                    ..AdapterAnswer::NONE
                });
            }
        }
        answers
    }

    /// Probes every adapter (each under 50 ms, adapter registry contract).
    pub fn probe(&mut self) {
        self.capture.probe_all();
        self.audio.probe_all();
        self.media.probe_all();
    }

    /// The capture adapter `adapter` of the capture type `type_id`, if it is one of
    /// its candidates. Hosts use it to grab a thumbnail on a worker thread
    /// (`CaptureFactory::thumbnail`, ADR-0077) without holding the registry. `None`
    /// for audio and still types, and for an adapter that is not a candidate.
    pub fn capture_factory(
        &self,
        type_id: &NodeTypeId,
        adapter: &AdapterId,
    ) -> Option<Arc<dyn CaptureFactory>> {
        let SourceClass::Capture(kind) = class_of(type_id)? else {
            return None;
        };
        self.capture_candidates(kind)
            .into_iter()
            .find(|f| &f.id() == adapter)
    }

    pub(crate) fn capture_capabilities(&self, id: &AdapterId) -> Option<&CapabilitySet> {
        self.capture.capabilities(id)
    }

    pub(crate) fn capture_candidates(&self, kind: TargetKind) -> Vec<Arc<dyn CaptureFactory>> {
        self.capture.select(&capture_requirement(kind)).candidates
    }

    fn audio_candidates(&self, kind: EndpointKind) -> Vec<Arc<dyn AudioBackend>> {
        self.audio.select(&audio_requirement(kind)).candidates
    }

    /// Probed audio adapters that open outputs (`audio.output`), best first.
    fn output_candidates(&self) -> Vec<Arc<dyn AudioBackend>> {
        let requirement = Requirement::new().with(audio_caps::OUTPUT, Constraint::Flag(true));
        self.audio.select(&requirement).candidates
    }

    /// True when some audio adapter can play to a device (monitoring, ADR-0097).
    pub fn can_monitor(&self) -> bool {
        !self.output_candidates().is_empty()
    }

    /// The playback devices a monitor can use, best adapter first, for the Settings
    /// picker (ADR-0097 decision 4). Enumerates: call it only while the picker is open.
    /// `target` is what [`SourceTypes::open_monitor`] takes; `device_key` lets a host
    /// warn when a loopback source captures the same device (decision 8).
    pub fn monitor_devices(&self) -> Vec<MonitorDevice> {
        let mut out = Vec::new();
        for b in self.output_candidates() {
            for e in b.enumerate(EndpointKind::Output).unwrap_or_default() {
                out.push(MonitorDevice {
                    adapter: b.id(),
                    target: e.id.as_str().to_owned(),
                    name: e.name,
                    is_default: e.is_default,
                    device_key: e.device_key,
                });
            }
        }
        out
    }

    /// The capture endpoints (audio inputs and output loopbacks) that name the
    /// device they belong to (`device_key`, ADR-0248 for virtual cables on Windows), as `(adapter, target, device_key)`: a host
    /// compares the key with a device send's to leave a source that captures the
    /// send's own device out of it (ADR-0246 decision 8). Enumerates: call it only
    /// when a send opens its device.
    pub fn capture_device_keys(&self) -> Vec<(AdapterId, String, String)> {
        let mut out = Vec::new();
        for kind in [EndpointKind::Input, EndpointKind::OutputLoopback] {
            for b in self.audio.select(&audio_requirement(kind)).candidates {
                for e in b.enumerate(kind).unwrap_or_default() {
                    if let Some(key) = e.device_key {
                        out.push((b.id(), e.id.as_str().to_owned(), key));
                    }
                }
            }
        }
        out
    }

    /// Opens a monitor output (in Standby) on the control thread: on `target`, a
    /// playback endpoint id from [`SourceTypes::monitor_devices`], from the first
    /// adapter, best first, that lists it; `None` (System default) takes the OS default
    /// output of the best adapter that lists one. `NoAdapter` when no adapter plays
    /// (`type_id` names the request in the error), `NoTarget` when no device is present.
    pub fn open_monitor(
        &self,
        target: Option<&str>,
    ) -> Result<(Box<dyn AudioOutput>, AdapterId, EndpointId), SourceError> {
        self.monitor_opener().open(target)
    }

    /// The playback adapters as they are now, owned: opens a monitor output later on
    /// another thread (the guest return's playback opens its device when the first
    /// sound arrives, ADR-0206).
    pub fn monitor_opener(&self) -> MonitorOpener {
        MonitorOpener {
            candidates: self.output_candidates(),
        }
    }

    /// True when some audio adapter can leave RBS's own sound out of a system loopback
    /// capture (`audio.loopback.exclude_self`, ADR-0096). Without it a display sound
    /// companion would echo, so hosts do not offer one.
    pub fn can_exclude_own_sound(&self) -> bool {
        let requirement = audio_requirement(EndpointKind::OutputLoopback)
            .with(audio_caps::LOOPBACK_EXCLUDE_SELF, Constraint::Flag(true));
        !self.audio.select(&requirement).candidates.is_empty()
    }

    /// The OS pickers for `type_id`, best adapter first: probed capture adapters that
    /// declare its kind in `capture.target.picker`. Empty for audio types and kinds no
    /// adapter picks. Some systems offer displays and windows only this way (the
    /// PipeWire screen-cast portal); hosts show a "choose" entry for each picker next
    /// to the listed targets. Never prompts.
    pub fn pickers(&self, type_id: &NodeTypeId) -> Result<Vec<SourcePicker>, SourceError> {
        match class_of(type_id).ok_or_else(|| SourceError::UnknownType(type_id.clone()))? {
            SourceClass::Capture(kind) => {
                let requirement = capture_requirement(kind).with(
                    capture_caps::TARGET_PICKER,
                    Constraint::Includes(kind.as_str().to_owned()),
                );
                Ok(self
                    .capture
                    .select(&requirement)
                    .candidates
                    .into_iter()
                    .map(|factory| SourcePicker { factory, kind })
                    .collect())
            }
            _ => Ok(Vec::new()),
        }
    }

    /// Whether some probed adapter provides `type_id`.
    pub fn is_installed(&self, type_id: &NodeTypeId) -> bool {
        match class_of(type_id) {
            Some(SourceClass::Capture(kind)) => !self.capture_candidates(kind).is_empty(),
            Some(SourceClass::Audio(kind)) => !self.audio_candidates(kind).is_empty(),
            Some(SourceClass::Still | SourceClass::Browser | SourceClass::Slideshow) => true,
            Some(SourceClass::Media) => !self.media_candidates(None).is_empty(),
            Some(SourceClass::Text) => !self.text.is_empty(),
            Some(SourceClass::Guest) => self.guest.is_complete(),
            Some(SourceClass::Ndi) => self.ndi.as_ref().is_some_and(|t| t.runtime_available()),
            Some(SourceClass::Srt) => self.srt.is_complete(&self.guest),
            _ => false,
        }
    }

    /// The installed source types, in registry order (ADR-0221).
    pub fn installed(&self) -> Vec<NodeTypeId> {
        crate::type_registry::registry()
            .types()
            .map(|t| t.id.clone())
            .filter(|t| self.is_installed(t))
            .collect()
    }

    /// The descriptors the scene binder needs: every installed source type (capture
    /// types share [`rbs_nodes::capture_descriptor`], audio types
    /// [`rbs_audio::input_descriptor`]), the compositor and the mixer. A source type
    /// with no adapter is missing, so the binder reports it as unknown.
    pub fn node_types(&self) -> NodeTypeTable {
        let mut table = NodeTypeTable::default();
        table.insert(
            NodeTypeId::new_static(COMPOSITOR_TYPE),
            rbs_gpu::node::compositor_descriptor(),
        );
        table.insert(
            NodeTypeId::new_static(MIXER_TYPE),
            rbs_audio::mixer_descriptor(),
        );
        // Read from the session's registries on every rebuild, so a type registered
        // there (another engine crate, later a plugin) is never lost (ADR-0162).
        for ty in rbs_filters::registry().types() {
            table.insert(ty.type_id(), rbs_filters::descriptor(ty));
        }
        for ty in rbs_audio_filters::registry().types() {
            table.insert(ty.type_id(), rbs_audio_filters::descriptor(ty));
        }
        for t in self.installed() {
            let descriptor = match class_of(&t) {
                Some(SourceClass::Capture(_)) => rbs_nodes::capture_descriptor(),
                Some(SourceClass::Still) => rbs_nodes::still_descriptor(),
                Some(SourceClass::Media) => {
                    // A media source is a picture node and a sound node (ADR-0108
                    // decision 1).
                    let sound = NodeTypeId::new_static(rbs_nodes::MEDIA_SOUND_NODE_TYPE);
                    table.insert(sound.clone(), rbs_nodes::media_sound_descriptor());
                    table.insert_sound(t.clone(), sound);
                    rbs_nodes::media_descriptor()
                }
                Some(SourceClass::Browser) => {
                    // A page is a picture node and a sound node (ADR-0109 decision 6).
                    let sound = NodeTypeId::new_static(crate::BROWSER_SOUND_NODE_TYPE);
                    table.insert(sound.clone(), crate::browser_sound_descriptor());
                    table.insert_sound(t.clone(), sound);
                    crate::browser::browser_descriptor()
                }
                Some(SourceClass::Text) => rbs_nodes::text_descriptor(),
                Some(SourceClass::Slideshow) => rbs_nodes::slideshow_descriptor(),
                Some(SourceClass::Guest) => {
                    // A guest is a picture node and a sound node (spec `guest-source.md`).
                    let sound = NodeTypeId::new_static(crate::guest::GUEST_SOUND_NODE_TYPE);
                    let descriptor = crate::browser_sound::sound_descriptor_of(
                        crate::guest::GUEST_SOUND_NODE_TYPE,
                    );
                    table.insert(sound.clone(), descriptor);
                    table.insert_sound(t.clone(), sound);
                    crate::guest::guest_descriptor()
                }
                Some(SourceClass::Ndi) => {
                    // An NDI source is a picture node and a sound node (spec `ndi-source.md`).
                    let sound = NodeTypeId::new_static(crate::ndi::NDI_SOUND_NODE_TYPE);
                    let descriptor =
                        crate::browser_sound::sound_descriptor_of(crate::ndi::NDI_SOUND_NODE_TYPE);
                    table.insert(sound.clone(), descriptor);
                    table.insert_sound(t.clone(), sound);
                    crate::ndi::ndi_descriptor()
                }
                Some(SourceClass::Srt) => {
                    // Picture and sound nodes (spec `srt-source.md`).
                    let sound = NodeTypeId::new_static(crate::srt::SRT_SOUND_NODE_TYPE);
                    let descriptor =
                        crate::browser_sound::sound_descriptor_of(crate::srt::SRT_SOUND_NODE_TYPE);
                    table.insert(sound.clone(), descriptor);
                    table.insert_sound(t.clone(), sound);
                    crate::srt::srt_descriptor()
                }
                _ => rbs_audio::input_descriptor(),
            };
            table.insert(t, descriptor);
        }
        table
    }

    /// Lists what a source of `type_id` can capture, from every adapter that provides
    /// it, best adapter first. Not real-time (up to 100 ms per adapter); never
    /// prompts. Adapters that cannot list (picker-only, no permission) are skipped.
    pub fn targets(&self, type_id: &NodeTypeId) -> Result<Vec<SourceTarget>, SourceError> {
        let mut out = Vec::new();
        match class_of(type_id).ok_or_else(|| SourceError::UnknownType(type_id.clone()))? {
            SourceClass::Capture(kind) => {
                for f in self.capture_candidates(kind) {
                    for t in f.enumerate(kind).unwrap_or_default() {
                        out.push(SourceTarget {
                            adapter: f.id(),
                            target: t.id.as_str().to_owned(),
                            name: t.name,
                            is_default: false,
                            size: t.size,
                            scale: t.scale,
                            modes: source_modes(&t.modes),
                            related_audio: t.related.and_then(|r| {
                                (r.kind == rbs_capture::RelatedKind::Audio).then_some(r.id)
                            }),
                            app: t.app,
                            work_rect: t.work_rect,
                            presence: t.presence,
                            display: t.display.map(|d| d.as_str().to_owned()),
                        });
                    }
                }
            }
            SourceClass::Audio(kind) => {
                for b in self.audio_candidates(kind) {
                    for e in b.enumerate(kind).unwrap_or_default() {
                        out.push(SourceTarget {
                            adapter: b.id(),
                            target: e.id.as_str().to_owned(),
                            name: e.name,
                            is_default: e.is_default,
                            size: None,
                            scale: None,
                            app: None,
                            modes: Vec::new(),
                            related_audio: None,
                            work_rect: None,
                            presence: None,
                            display: None,
                        });
                    }
                }
            }
            SourceClass::Ndi => {
                if let Some(tree) = &self.ndi
                    && tree.runtime_available()
                {
                    for s in tree.targets() {
                        out.push(SourceTarget {
                            adapter: AdapterId::new("ndi"),
                            target: s.ndi_name.clone(),
                            name: s.ndi_name,
                            is_default: false,
                            size: None,
                            scale: None,
                            app: (!s.url_address.is_empty()).then_some(s.url_address),
                            modes: Vec::new(),
                            related_audio: None,
                            work_rect: None,
                            presence: None,
                            display: None,
                        });
                    }
                }
            }
            _ => {}
        }
        Ok(out)
    }

    /// Builds the node instance for `source` (control thread; may enumerate targets,
    /// up to 100 ms per adapter).
    ///
    /// - Adapter: the `adapter` setting, else the best probed adapter for the kind.
    /// - Target: the `target` setting (without an `adapter` setting, from the first
    ///   adapter, best first, that lists it, else the best adapter); else the first display or camera the adapter
    ///   lists, or the OS default audio endpoint (the first one if none is marked).
    ///   Windows have no default ([`SourceError::NoTarget`]). Without an `adapter`
    ///   setting, adapters are tried best first until one lists a default.
    /// - Capture nodes open their session in `prepare`; audio nodes open the stream
    ///   here, in Standby (no device activity, audio input port contract).
    pub fn instantiate(
        &self,
        source: &Source,
        ctx: &InstanceContext,
    ) -> Result<SourceInstance, SourceError> {
        let type_id = &source.type_id;
        let settings = &source.settings;
        let named = text(settings, keys::ADAPTER)?;
        let target = text(settings, keys::TARGET)?;
        match class_of(type_id).ok_or_else(|| SourceError::UnknownType(type_id.clone()))? {
            SourceClass::Capture(kind) => {
                // Read leniently (ADR-0213 decision 4): a saved value out of range or
                // of an unknown form runs as clamped or Automatic, and stays stored.
                let v = crate::schema::read_logged(type_id, settings, rbs_core::log::Area::Capture);
                let side = |key| v.int(key).and_then(|n| u32::try_from(n).ok());
                let cursor = match ctx.cursor_override {
                    Some(on) if crate::schema::has_cursor(type_id) => on,
                    _ => v.toggle(keys::CURSOR).unwrap_or(true),
                };
                let size = side(keys::WIDTH)
                    .zip(side(keys::HEIGHT))
                    .map(|(w, h)| Size::new(w, h));
                let fps = side(keys::FPS).and_then(|n| FrameRate::new(n, 1));
                let candidates = choose(&self.capture_candidates(kind), named, type_id)?;
                let (factory, target) = match target {
                    Some(t) => {
                        // Ids are adapter-defined: the adapter that lists the target,
                        // else the best one (picker-only targets are never listed).
                        let owner = candidates
                            .iter()
                            .find(|f| {
                                f.enumerate(kind)
                                    .is_ok_and(|l| l.iter().any(|x| x.id.as_str() == t))
                            })
                            .unwrap_or(&candidates[0]);
                        (Arc::clone(owner), TargetId::new(t))
                    }
                    None => default_capture_target(&candidates, kind)
                        .ok_or_else(|| SourceError::NoTarget(type_id.clone()))?,
                };
                let (size, fps) = capture_shape(kind, size, fps, ctx.canvas);
                // A value this version does not know (a newer file) means Automatic.
                let matrix = match v.text(keys::COLOR_MATRIX) {
                    Some("bt709") => Some(MatrixCoefficients::Bt709),
                    Some("bt601") => Some(MatrixCoefficients::Bt601),
                    _ => None,
                };
                let range = match v.text(keys::COLOR_RANGE) {
                    Some("limited") => Some(ColorRange::Limited),
                    Some("full") => Some(ColorRange::Full),
                    _ => None,
                };
                // Options the adapter does not declare are ignored by `open` (ADR-0212).
                // Only an application's schema has them; for other kinds they are
                // absent, as before.
                let options = rbs_capture::CaptureOptions::new(
                    v.toggle(keys::MENU_BAR)
                        .filter(|_| settings.contains_key(keys::MENU_BAR)),
                    v.toggle(keys::WINDOW_SHADOWS)
                        .filter(|_| settings.contains_key(keys::WINDOW_SHADOWS)),
                );
                let mut request = CaptureRequest::new(target.clone(), Arc::clone(&ctx.clock))
                    .with_cursor(cursor)
                    .with_color(matrix, range)
                    .with_options(options);
                if let Some(size) = size {
                    request = request.with_size(size);
                }
                if let Some(fps) = fps {
                    request = request.with_frame_rate(fps);
                }
                if let Some(mapping) = &ctx.mapping {
                    request = request.with_mapping(mapping.switch.clone());
                }
                let adapter = factory.id();
                // Opened on the control thread only when the adapter says nothing
                // waits (`capture.start.instant`); otherwise on the node's own thread.
                let inline = self.capture.capabilities(&adapter).is_some_and(|c| {
                    c.get(&capture_caps::START_INSTANT) == Some(&CapabilityValue::Flag(true))
                });
                let mut node = CaptureSourceNode::new(factory, request).open_inline(inline);
                if let Some(mapping) = &ctx.mapping {
                    node = node.with_mapping_cell(mapping.cell.clone());
                }
                let stats = node.stats();
                Ok(SourceInstance::Video(VideoSource {
                    node,
                    stats,
                    adapter,
                    target,
                }))
            }
            SourceClass::Still => {
                let (w, h, rgba) = still_pixels(type_id.as_str(), settings)?;
                let node = StillSourceNode::new(w, h, rgba)
                    .map_err(|e| SourceError::Image(e.to_string()))?;
                let stats = node.stats();
                Ok(SourceInstance::Still(StillSource { node, stats }))
            }
            SourceClass::Media => self.instantiate_media(source, ctx),
            SourceClass::Browser => self.instantiate_browser(source, ctx),
            SourceClass::Guest => {
                if !self.guest.is_complete() {
                    return Err(SourceError::NoAdapter(type_id.clone()));
                }
                Ok(SourceInstance::Guest(Box::new(crate::guest::guest_source(
                    crate::guest::next_worker_number(),
                    Arc::clone(&ctx.clock),
                    ctx.audio,
                    self.guest.clone(),
                    crate::guest::settings::read_settings(settings),
                ))))
            }
            SourceClass::Ndi => {
                let Some(tree) = self.ndi.clone().filter(|t| t.runtime_available()) else {
                    return Err(SourceError::NoAdapter(type_id.clone()));
                };
                Ok(SourceInstance::Ndi(Box::new(crate::ndi::ndi_source(
                    crate::ndi::next_worker_number(),
                    Arc::clone(&ctx.clock),
                    ctx.audio,
                    tree,
                    crate::ndi::read_settings(settings),
                ))))
            }
            SourceClass::Srt => self.srt_instance(type_id, settings, ctx),
            SourceClass::Text => {
                if self.text.is_empty() {
                    return Err(SourceError::NoAdapter(type_id.clone()));
                }
                // A document's settings were adjusted when it was read; what is left
                // to clamp here is reported there, not again.
                let (settings, _) = crate::text::read_text_lenient(settings);
                let (node, frames) = rbs_nodes::TextSourceNode::new(None);
                let stats = node.stats();
                Ok(SourceInstance::Text(Box::new(TextSource {
                    node,
                    frames,
                    stats,
                    settings,
                })))
            }
            SourceClass::Slideshow => Ok(SourceInstance::Slideshow(Box::new(
                crate::slideshow::instantiate(
                    settings,
                    ctx.canvas.map(|(s, _)| (s.width, s.height)),
                ),
            ))),
            SourceClass::Audio(kind) => {
                let candidates = choose(&self.audio_candidates(kind), named, type_id)?;
                let (backend, endpoint) = match target {
                    Some(t) => {
                        let owner = candidates
                            .iter()
                            .find(|b| {
                                b.enumerate(kind)
                                    .is_ok_and(|l| l.iter().any(|x| x.id.as_str() == t))
                            })
                            .unwrap_or(&candidates[0]);
                        (Arc::clone(owner), EndpointId::new(t))
                    }
                    None => default_endpoint(&candidates, kind)
                        .ok_or_else(|| SourceError::NoTarget(type_id.clone()))?,
                };
                let exclude =
                    crate::schema::read_logged(type_id, settings, rbs_core::log::Area::Audio)
                        .toggle(keys::EXCLUDE_OWN_PROCESS)
                        .unwrap_or(false);
                let request = InputRequest::new(endpoint.clone(), Arc::clone(&ctx.clock))
                    .with_sample_rates(&[ctx.audio.format.sample_rate])
                    .with_exclude_own_process(exclude);
                let stream = backend.open_input(&request);
                log_audio_open(
                    "audio input",
                    &backend.id(),
                    &endpoint,
                    stream.as_ref().err(),
                );
                let stream = stream.map_err(SourceError::Audio)?;
                let (node, offset, stats) = InputNode::new(stream, ctx.audio, ctx.max_audio_offset);
                Ok(SourceInstance::Audio(Box::new(AudioSource {
                    node,
                    offset,
                    stats,
                    adapter: backend.id(),
                    endpoint,
                })))
            }
        }
    }

    /// What the stinger search needs of a media-file source (ADR-0140 decision 3): its
    /// accepted path, its play range and the adapters to try, in the order a source
    /// would try them. Reads no file contents.
    #[allow(clippy::type_complexity)]
    pub fn stinger_file(
        &self,
        source: &Source,
    ) -> Result<
        (
            std::path::PathBuf,
            (Duration, Option<Duration>),
            Vec<Arc<dyn rbs_media_decode::MediaDecoderFactory>>,
        ),
        SourceError,
    > {
        validate_media(&source.settings)?;
        let path_text = text(&source.settings, keys::PATH)?.ok_or(SourceError::InvalidSetting {
            key: keys::PATH,
            expected: "a local absolute path",
        })?;
        let path =
            rbs_media_decode::accept_local_media_path(path_text).map_err(|error| match error {
                rbs_media_decode::PathError::Invalid(expected) => SourceError::InvalidSetting {
                    key: keys::PATH,
                    expected,
                },
                rbs_media_decode::PathError::Media(text) => SourceError::Media(text),
            })?;
        let range = media_range(&source.settings)?;
        let factories = self.media_candidates(text(&source.settings, keys::ADAPTER)?);
        Ok((path, range, factories))
    }

    fn media_candidates(
        &self,
        named: Option<&str>,
    ) -> Vec<Arc<dyn rbs_media_decode::MediaDecoderFactory>> {
        let mut all = self.media.select(&Requirement::new()).candidates;
        let order: Vec<_> = self.media.ids().cloned().collect();
        all.sort_by_key(|factory| {
            let id = factory.id();
            let rank = self.media.capabilities(&id).map(pixel_rank).unwrap_or(2);
            let index = order
                .iter()
                .position(|item| item == &id)
                .unwrap_or(usize::MAX);
            (rank, index)
        });
        if let Some(name) = named {
            all.retain(|factory| factory.id().as_str() == name);
        }
        all
    }

    /// An SRT source in Standby: no socket and no thread until its control starts one.
    fn srt_instance(
        &self,
        type_id: &NodeTypeId,
        settings: &Settings,
        ctx: &InstanceContext,
    ) -> Result<SourceInstance, SourceError> {
        if !self.srt.is_complete(&self.guest) {
            return Err(SourceError::NoAdapter(type_id.clone()));
        }
        Ok(SourceInstance::Srt(Box::new(crate::srt::srt_source(
            crate::srt::next_worker_number(),
            Arc::clone(&ctx.clock),
            ctx.audio,
            self.srt.clone(),
            self.guest.clone(),
            crate::srt::read_settings(settings),
        ))))
    }

    fn instantiate_media(
        &self,
        source: &Source,
        ctx: &InstanceContext,
    ) -> Result<SourceInstance, SourceError> {
        // The file is its identity and checked; the rest is read leniently
        // (ADR-0213 decision 4).
        crate::media_settings::check_media_path(&source.settings)?;
        text(&source.settings, keys::ADAPTER)?;
        let path_text = text(&source.settings, keys::PATH)?.ok_or(SourceError::InvalidSetting {
            key: keys::PATH,
            expected: "a local absolute path",
        })?;
        let v = crate::schema::read_logged(
            &source.type_id,
            &source.settings,
            rbs_core::log::Area::Engine,
        );
        let path =
            rbs_media_decode::accept_local_media_path(path_text).map_err(|error| match error {
                rbs_media_decode::PathError::Invalid(expected) => SourceError::InvalidSetting {
                    key: keys::PATH,
                    expected,
                },
                rbs_media_decode::PathError::Media(text) => SourceError::Media(text),
            })?;
        let named = text(&source.settings, keys::ADAPTER)?;
        let candidates = self.media_candidates(named);
        if candidates.is_empty() {
            return Err(match named {
                Some(name) => SourceError::AdapterUnavailable(AdapterId::new(name)),
                None => SourceError::NoAdapter(source.type_id.clone()),
            });
        }
        let loop_playback = v.toggle(keys::LOOP).unwrap_or(true);
        // The return edge comes from the activity policy (ADR-0152 decision 6); the
        // old `restart_when_shown` key is mapped into it by the document upgrade and
        // the host.
        let restart = activity_traits(&source.type_id)
            .effective(Some(&source.activity))
            .on_return
            == Some(rbs_scene::activity::OnReturn::Restart);
        // An end at or before the start plays the whole file.
        let start = v
            .int(keys::START_MS)
            .and_then(|ms| u64::try_from(ms).ok())
            .map_or(Duration::ZERO, Duration::from_millis);
        let end = v
            .int(keys::END_MS)
            .and_then(|ms| u64::try_from(ms).ok())
            .map(Duration::from_millis)
            .filter(|end| *end > start);
        // An adapter that reads the file may take seconds to open it (a cloud
        // placeholder, a sleeping disk, a network drive): the probe and every open then
        // run on the source's worker thread and the control path never waits
        // (ADR-0108 decisions 3 and 7). Only when every candidate opens at once
        // (`media.open.instant`) does the probe run here and refuse the file now.
        let instant = candidates.iter().all(|factory| {
            self.media.capabilities(&factory.id()).is_some_and(|caps| {
                caps.get(&rbs_media_decode::caps::OPEN_INSTANT)
                    == Some(&CapabilityValue::Flag(true))
            })
        });
        let (pair, adapter) = if instant {
            self.media_pair_probed(source, ctx, &candidates, path, loop_playback, restart)?
        } else {
            // Until the first run's probe chose one, the source names the adapter it
            // tries first; the studio shows the chosen one once it opened.
            let adapter = candidates
                .first()
                .map(|factory| factory.id())
                .ok_or_else(|| SourceError::NoAdapter(source.type_id.clone()))?;
            let pair = rbs_nodes::media_pair_probing(
                candidates,
                path,
                loop_playback,
                restart,
                Arc::clone(&ctx.clock),
                ctx.audio,
            );
            (pair, adapter)
        };
        // Plays when shown. A file the user adds while the studio runs stays stopped
        // until Play (owner, 2026-11-20): the studio holds that one, not every load.
        pair.control
            .set_range(start, end)
            .map_err(|_| SourceError::InvalidSetting {
                key: keys::END_MS,
                expected: "greater than start_ms",
            })?;
        let stats = pair.picture.stats();
        Ok(SourceInstance::Media(Box::new(MediaSource {
            picture: pair.picture,
            sound: pair.sound,
            control: pair.control,
            stats,
            adapter,
        })))
    }

    /// The probe on the calling thread, for candidates that all open at once
    /// (`media.open.instant`, ADR-0108 decision 3): the first adapter that opens the
    /// file and yields a picture wins; when all refuse, the most specific error is
    /// returned. Its decoder is kept for the first run when the adapter allows it
    /// (ADR-0218 decision 3), else dropped here.
    fn media_pair_probed(
        &self,
        source: &Source,
        ctx: &InstanceContext,
        candidates: &[Arc<dyn rbs_media_decode::MediaDecoderFactory>],
        path: std::path::PathBuf,
        loop_playback: bool,
        restart: bool,
    ) -> Result<(rbs_nodes::MediaPair, AdapterId), SourceError> {
        let mut refusal: Option<(u8, SourceError)> = None;
        let mut chosen = None;
        let mut probed = None;
        for factory in candidates {
            match probe_media(factory.as_ref(), &path) {
                Ok(decoder) => {
                    chosen = Some(Arc::clone(factory));
                    probed = factory.reusable_after_probe().then_some(decoder);
                    break;
                }
                Err((rank, error)) => {
                    if refusal.as_ref().is_none_or(|(best, _)| rank < *best) {
                        refusal = Some((rank, error));
                    }
                }
            }
        }
        let Some(factory) = chosen else {
            return Err(refusal
                .map(|(_, error)| error)
                .unwrap_or_else(|| SourceError::NoAdapter(source.type_id.clone())));
        };
        let pair = rbs_nodes::media_pair(
            factory.clone(),
            path,
            loop_playback,
            restart,
            Arc::clone(&ctx.clock),
            ctx.audio,
        );
        if let Some(decoder) = probed {
            // At most a few are kept process-wide; past that it is dropped here.
            if !pair.control.keep_probe_decoder(decoder) {
                rbs_core::debug!(
                    rbs_core::log::Area::Engine,
                    "media probe decoder not kept: {} already kept",
                    rbs_nodes::MEDIA_MAX_SPARES
                );
            }
        }
        // The candidates after the chosen one, tried in order when it cannot keep
        // the file's alpha as the stinger (ADR-0140 decision 2).
        let after: Vec<Arc<dyn rbs_media_decode::MediaDecoderFactory>> = candidates
            .iter()
            .skip_while(|f| !Arc::ptr_eq(f, &factory))
            .skip(1)
            .cloned()
            .collect();
        if !after.is_empty() {
            pair.control.set_alpha_alternates(after);
        }
        Ok((pair, factory.id()))
    }

    fn instantiate_browser(
        &self,
        source: &Source,
        ctx: &InstanceContext,
    ) -> Result<SourceInstance, SourceError> {
        let settings = crate::browser::browser_settings(&source.settings)
            .map_err(|(key, expected)| SourceError::InvalidSetting { key, expected })?;
        let sound = crate::BrowserSound::new(ctx.audio, Arc::clone(&ctx.clock));
        let node = crate::browser::BrowserSourceNode::new(
            settings,
            Arc::clone(&ctx.browser_budget),
            source.id,
            ctx.browser_tree.clone(),
        )
        .with_sound(Arc::clone(&sound));
        Ok(SourceInstance::Browser(BrowserSource {
            node,
            sound_stats: sound.stats(),
            sound: crate::BrowserSoundNode::new(sound),
        }))
    }
}

fn pixel_rank(caps: &rbs_core::capability::CapabilitySet) -> u8 {
    match caps.get(&rbs_media_decode::caps::PIXEL) {
        Some(rbs_core::capability::CapabilityValue::Set(values))
            if values
                .iter()
                .any(|value| value == rbs_media_decode::pixel::ZERO_COPY) =>
        {
            0
        }
        Some(rbs_core::capability::CapabilityValue::Set(values))
            if values
                .iter()
                .any(|value| value == rbs_media_decode::pixel::CPU_UPLOAD) =>
        {
            1
        }
        _ => 2,
    }
}

/// The pixels of an image or colour source from its settings (ADR-0074).
fn still_pixels(type_id: &str, settings: &Settings) -> Result<crate::still::Picture, SourceError> {
    use crate::still;
    if type_id == types::IMAGE_SOURCE {
        if let Some(path) = text(settings, keys::PATH)? {
            return still::decode_picture(std::path::Path::new(path)).map_err(SourceError::Image);
        }
        let id = text(settings, keys::SAMPLE)?.ok_or(SourceError::InvalidSetting {
            key: keys::PATH,
            expected: "set (or choose a sample)",
        })?;
        let (w, h) = still::DEFAULT_SIZE;
        let rgba = still::sample_picture(id, w, h).ok_or(SourceError::InvalidSetting {
            key: keys::SAMPLE,
            expected: "the id of a built-in sample",
        })?;
        return Ok((w, h, rgba));
    }
    // Read leniently (ADR-0213 decision 4): a refused stored value runs as its
    // default and stays stored.
    let v = crate::schema::read_logged(
        &NodeTypeId::new(type_id),
        settings,
        rbs_core::log::Area::Engine,
    );
    let colour = |key| match v.get(key) {
        Some(rbs_params::doc::DocValue::Color(c)) => Some(*c),
        _ => None,
    };
    let mut first = colour(keys::COLOR).unwrap_or([0, 0, 0, 255]);
    let mut second = colour(keys::COLOR2);
    // Absent means filled, so an older document stays a solid colour.
    if v.toggle(keys::FILLED).is_some_and(|on| !on) {
        first[3] = 0;
        if let Some(end) = second.as_mut() {
            end[3] = 0;
        }
    }
    let angle = v.int(keys::ANGLE).unwrap_or(0) as f32;
    let side = |key| v.int(key).and_then(|n| u32::try_from(n).ok());
    let (w, h) = side(keys::WIDTH)
        .zip(side(keys::HEIGHT))
        .unwrap_or(still::DEFAULT_SIZE);
    if w > still::MAX_SIDE || h > still::MAX_SIDE {
        return Err(SourceError::InvalidSetting {
            key: keys::WIDTH,
            expected: "at most 8192 pixels on a side",
        });
    }
    Ok((w, h, still::color_picture(w, h, first, second, angle)))
}

/// The size and rate a capture asks for, from its settings and the canvas: it never
/// runs faster than the canvas draws it, runs at the canvas rate without an `fps`
/// setting, and a camera without a size setting takes the mode nearest the canvas
/// instead of the largest (audit C-02, C-21). Displays and windows without a size keep
/// their own size (OS-side scaling is a separate decision).
fn capture_shape(
    kind: TargetKind,
    size: Option<Size>,
    fps: Option<FrameRate>,
    canvas: Option<(Size, FrameRate)>,
) -> (Option<Size>, Option<FrameRate>) {
    let fps = match (fps, canvas.map(|(_, rate)| rate)) {
        (Some(fps), Some(rate)) => Some(slower(fps, rate)),
        (fps, rate) => fps.or(rate),
    };
    let size = match (size, canvas) {
        (None, Some((canvas_size, _))) if kind == TargetKind::Camera => Some(canvas_size),
        (size, _) => size,
    };
    (size, fps)
}

/// The slower of two frame rates (`a` on a tie).
fn slower(a: FrameRate, b: FrameRate) -> FrameRate {
    let (x, y) = (a.per_second(), b.per_second());
    let x_rate = u64::from(x.num()) * u64::from(y.den());
    let y_rate = u64::from(y.num()) * u64::from(x.den());
    if y_rate < x_rate { b } else { a }
}

fn default_capture_target(
    candidates: &[Arc<dyn CaptureFactory>],
    kind: TargetKind,
) -> Option<(Arc<dyn CaptureFactory>, TargetId)> {
    // A window or application is the user's choice; there is no default one.
    if matches!(kind, TargetKind::Window | TargetKind::Application) {
        return None;
    }
    candidates.iter().find_map(|f| {
        let first = f.enumerate(kind).ok()?.into_iter().next()?;
        Some((Arc::clone(f), first.id))
    })
}

/// Opens monitor outputs on the playback adapters it was made with
/// ([`SourceTypes::monitor_opener`]).
pub struct MonitorOpener {
    candidates: Vec<Arc<dyn AudioBackend>>,
}

impl MonitorOpener {
    /// As [`SourceTypes::open_monitor`].
    pub fn open(
        &self,
        target: Option<&str>,
    ) -> Result<(Box<dyn AudioOutput>, AdapterId, EndpointId), SourceError> {
        let type_id = NodeTypeId::new_static(rbs_audio::OUTPUT_NODE_TYPE);
        let candidates = &self.candidates;
        if candidates.is_empty() {
            return Err(SourceError::NoAdapter(type_id));
        }
        let (backend, endpoint) = match target {
            Some(t) => candidates
                .iter()
                .find(|b| {
                    b.enumerate(EndpointKind::Output)
                        .is_ok_and(|l| l.iter().any(|x| x.id.as_str() == t))
                })
                .map(|b| (Arc::clone(b), EndpointId::new(t)))
                .ok_or(SourceError::Audio(AudioIoError::EndpointNotFound))?,
            None => default_endpoint(candidates, EndpointKind::Output)
                .ok_or(SourceError::NoTarget(type_id))?,
        };
        let output = backend.open_output(&OutputRequest::new(endpoint.clone()));
        log_audio_open(
            "monitor output",
            &backend.id(),
            &endpoint,
            output.as_ref().err(),
        );
        Ok((output.map_err(SourceError::Audio)?, backend.id(), endpoint))
    }
}

fn default_endpoint(
    candidates: &[Arc<dyn AudioBackend>],
    kind: EndpointKind,
) -> Option<(Arc<dyn AudioBackend>, EndpointId)> {
    candidates.iter().find_map(|b| {
        let endpoints = b.enumerate(kind).ok()?;
        let chosen = endpoints
            .iter()
            .find(|e| e.is_default)
            .or_else(|| endpoints.first())?;
        Some((Arc::clone(b), chosen.id.clone()))
    })
}

/// Opens `path` with `factory` and reads one picture. Returns the decoder, which the
/// caller keeps for the first run only when the factory allows it (ADR-0218 decision
/// 3) and drops otherwise. On refusal returns a rank (lower is more specific:
/// `InvalidSetting`, then a named missing codec, then any other failure) and the error.
fn probe_media(
    factory: &dyn rbs_media_decode::MediaDecoderFactory,
    path: &std::path::Path,
) -> Result<Box<dyn rbs_media_decode::MediaDecoder>, (u8, SourceError)> {
    use rbs_media_decode::DecodeError;
    let rank = |error: &DecodeError| match error {
        DecodeError::Unsupported(_) => 1,
        _ => 2,
    };
    let mut decoder = factory
        .open(path)
        .map_err(|error| (rank(&error), SourceError::Media(error.to_string())))?;
    let sample = decoder
        .next_picture()
        .map_err(|error| (rank(&error), SourceError::Media(error.to_string())))?;
    let picture = sample.map(|sample| sample.picture).ok_or((
        0,
        SourceError::InvalidSetting {
            key: keys::PATH,
            expected: "a file with a picture stream",
        },
    ))?;
    if let Some(why) =
        rbs_media_decode::refuse_picture(picture.width, picture.height, picture.system_bytes())
    {
        return Err((
            0,
            SourceError::InvalidSetting {
                key: keys::WIDTH,
                expected: why.expected(),
            },
        ));
    }
    Ok(decoder)
}

/// The `audio` line of a device open (ADR-0158 spec, "What is logged"): Info, Error
/// when it failed; the endpoint id only at Debug.
fn log_audio_open(
    what: &str,
    adapter: &AdapterId,
    endpoint: &EndpointId,
    failed: Option<&AudioIoError>,
) {
    use rbs_core::log::Area;
    match failed {
        None => rbs_core::info!(Area::Audio, "{what} opened ({adapter})"),
        Some(e) => rbs_core::error!(Area::Audio, "{what} did not open ({adapter}): {e}"),
    }
    rbs_core::debug!(Area::Audio, "{what} endpoint {}", endpoint.as_str());
}

#[cfg(test)]
mod fill_tests {
    use super::*;

    fn colour_settings(filled: Option<bool>) -> Settings {
        let mut settings = Settings::new();
        settings.insert(keys::COLOR.into(), SettingValue::Text("#ff8000".into()));
        settings.insert(keys::WIDTH.into(), SettingValue::Int(2));
        settings.insert(keys::HEIGHT.into(), SettingValue::Int(1));
        if let Some(on) = filled {
            settings.insert(keys::FILLED.into(), SettingValue::Bool(on));
        }
        settings
    }

    #[test]
    fn a_hollow_colour_keeps_its_rgb_and_clears_the_alpha() {
        let (_, _, px) = still_pixels(types::COLOR_SOURCE, &colour_settings(Some(false))).unwrap();
        assert_eq!(px, [255, 128, 0, 0, 255, 128, 0, 0]);
    }

    #[test]
    fn a_missing_filled_flag_stays_opaque() {
        let (_, _, px) = still_pixels(types::COLOR_SOURCE, &colour_settings(None)).unwrap();
        assert_eq!(px[3], 255);
        assert_eq!(px[7], 255);
    }

    #[test]
    fn filled_must_be_a_bool() {
        let id = NodeTypeId::new(types::COLOR_SOURCE);
        let mut bad = colour_settings(None);
        bad.insert(keys::FILLED.into(), SettingValue::Text("no".into()));
        assert!(validate_settings(&id, &bad).is_err());
        assert!(validate_settings(&id, &colour_settings(Some(false))).is_ok());
    }

    /// A Library shape stores its added box; changing its colour must still validate.
    #[test]
    fn a_shape_with_its_box_validates() {
        let id = NodeTypeId::new(types::COLOR_SOURCE);
        let mut shape = colour_settings(None);
        shape.insert(keys::BOX_WIDTH.into(), SettingValue::Int(645));
        shape.insert(keys::BOX_HEIGHT.into(), SettingValue::Int(403));
        assert!(validate_settings(&id, &shape).is_ok());
        shape.remove(keys::BOX_HEIGHT);
        assert!(validate_settings(&id, &shape).is_err(), "both or neither");
    }

    /// ADR-0212 decision 11: only an application takes the picture options, as bools,
    /// and Reset source and Paste attributes treat them as options.
    #[test]
    fn application_options_are_its_own_bool_keys() {
        let app = NodeTypeId::new(types::APPLICATION_SOURCE);
        let window = NodeTypeId::new(types::WINDOW_SOURCE);
        let mut options = Settings::new();
        options.insert(keys::MENU_BAR.into(), SettingValue::Bool(true));
        options.insert(keys::WINDOW_SHADOWS.into(), SettingValue::Bool(false));
        assert!(validate_settings(&app, &options).is_ok());
        assert!(validate_settings(&window, &options).is_err());
        options.insert(keys::MENU_BAR.into(), SettingValue::Text("yes".into()));
        assert!(validate_settings(&app, &options).is_err());
        let keys = option_keys(&app);
        assert!(keys.contains(&keys::MENU_BAR) && keys.contains(&keys::WINDOW_SHADOWS));
        assert!(!option_keys(&window).contains(&keys::MENU_BAR));
        assert_eq!(types::source_category(types::APPLICATION_SOURCE), "window");
    }
}

#[cfg(test)]
mod option_key_tests {
    use super::*;

    /// Option keys are known keys, and identity keys (the rest) are never empty for a
    /// type that has a device, file, URL or picture (ADR-0133 decision 2).
    #[test]
    fn option_keys_are_known_and_leave_the_identity() {
        for name in types::ALL {
            let ty = NodeTypeId::new(name);
            let known = crate::schema::keys_of(&ty).unwrap();
            let options = option_keys(&ty);
            assert!(options.iter().all(|k| known.contains(k)), "{name}");
            assert!(
                known.iter().any(|k| !options.contains(k)),
                "{name} keeps an identity"
            );
        }
        assert!(option_keys(&NodeTypeId::new("org.example.plugin")).is_empty());
        assert!(option_keys(&NodeTypeId::new(types::IMAGE_SOURCE)).is_empty());
    }
}

#[cfg(test)]
mod capture_shape_tests {
    use super::*;

    const HD: Size = Size::new(1920, 1080);

    fn fps(n: u32) -> FrameRate {
        FrameRate::new(n, 1).unwrap()
    }

    #[test]
    fn a_capture_without_a_rate_runs_at_the_canvas_rate() {
        let (_, rate) = capture_shape(TargetKind::Display, None, None, Some((HD, fps(60))));
        assert_eq!(rate, Some(fps(60)));
    }

    #[test]
    fn a_stored_rate_above_the_canvas_rate_is_capped() {
        let canvas = Some((HD, fps(30)));
        let (_, rate) = capture_shape(TargetKind::Window, None, Some(fps(60)), canvas);
        assert_eq!(rate, Some(fps(30)));
        let (_, rate) = capture_shape(TargetKind::Window, None, Some(fps(24)), canvas);
        assert_eq!(rate, Some(fps(24)));
        // 59.94 is slower than 60, so it stays.
        let (_, rate) = capture_shape(
            TargetKind::Display,
            None,
            Some(FrameRate::FPS_59_94),
            Some((HD, fps(60))),
        );
        assert_eq!(rate, Some(FrameRate::FPS_59_94));
    }

    #[test]
    fn a_camera_without_a_size_asks_for_the_canvas_size() {
        let canvas = Some((HD, fps(30)));
        let (size, _) = capture_shape(TargetKind::Camera, None, None, canvas);
        assert_eq!(size, Some(HD));
        let small = Size::new(1280, 720);
        let (size, _) = capture_shape(TargetKind::Camera, Some(small), None, canvas);
        assert_eq!(size, Some(small));
    }

    #[test]
    fn displays_keep_their_own_size_and_nothing_changes_without_a_canvas() {
        let (size, _) = capture_shape(TargetKind::Display, None, None, Some((HD, fps(30))));
        assert_eq!(size, None);
        assert_eq!(
            capture_shape(TargetKind::Camera, None, None, None),
            (None, None)
        );
    }
}
