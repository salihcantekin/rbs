//! The studio: the program scene of one canvas running on the engine, shown in a
//! preview and metered, with recordings started and stopped while it runs (spec
//! `docs/specs/recording.md`, "Studio", ADR-0041).

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

pub use group_scroll::{
    GroupFailure, GroupFailureReason, GroupIds, GroupOccurrence, GroupRunKey, GroupRunState,
    GroupRuns, GroupScrollFinished,
};
use rbs_audio::{
    AudioGraphConfig, InputParams, InputStats, LevelMeter, LevelTapNode, MeterSinkNode, MixSender,
    MixerNode, MixerParams, MixerStats, Strip,
};
use rbs_audio_filters::{AudioFilterNode, AudioFilterType, DspSetup, FilterMeter};
use rbs_codec::{EncoderTuning, VideoEncoderConfig};
use rbs_core::lifecycle::Lifecycle;
use rbs_core::media::{ContainerId, GpuDeviceId, MemoryKind, Size, StreamDescriptor};
use rbs_core::pause::{HoldSwitch, PauseWindow};
use rbs_core::time::Timestamp;
use rbs_core::timing::{Cadence, FrameRate};
use rbs_engine::{Applied, DEFAULT_DOORBELL_TIMER, Engine, Pacing, Serviced, WorkerStats};
use rbs_filters::{FilterNode, FilterStats, FilterType, Normalise, Values};
use rbs_gpu::download::DownloadShare;
use rbs_gpu::node::{CompositorNode, GpuRuntime, RenderLocal};
use rbs_gpu::share::{PreviewDesc, PreviewEndpoint};
use rbs_gpu::{CanvasDesc, GpuContext};
use rbs_graph::description::{GraphDescription, NodeId, PartitionId};
use rbs_graph::runtime::param::ParamSender;
use rbs_graph::runtime::queue::QueueStats;
use rbs_graph::runtime::{ControlWake, FaultCause, JoinError, Node, NodeHealth, RuntimeEvent};
use rbs_nodes::capture::CaptureNodeStats;
use rbs_nodes::encode::EncoderNodeStats;
use rbs_nodes::encode::KeyframeAt;
use rbs_nodes::export::{ExportEnd, ExportHold, ExportNodeStats, LeaseOwners, NativeExport};
use rbs_nodes::output::OutputNodeStats;
use rbs_nodes::output_cut::OutputCut;
use rbs_nodes::output_delay::{DelayHandle, PacketDelay};
use rbs_nodes::{
    MediaStats, OutputNode, PreviewNode, PreviewNodeStats, TextNodeStats, VideoEncoderNode,
    VideoExportNode,
};
use rbs_scene::SceneCollection;
use rbs_scene::activity::{Level, OnReturn};
use rbs_scene::binder::{
    BindProblem, BindReport, BoundCompositor, BoundLayer, BoundMixer, Role, SceneBinder,
};
use rbs_scene::model::{
    CanvasId, FilterId, ItemId, MasterAudio, SceneId, SourceAudio, SourceId, SourceMonitor,
};
use rbs_sources::scroll::ScrollRuns;
use rbs_sources::text::TextKind;
use rbs_sources::text_file::{FileProbe, RealFileProbe};
use rbs_sources::text_live::{Language, LiveInputs, RunTime};
use rbs_sources::text_worker::{ProblemSlot, TextClock, TextProblem, TextWorker};
use rbs_sources::{
    BrowserBudget, BrowserClaim, BrowserControlSidecar, BrowserTree, InstanceContext, ShowClass,
    SourceInstance, SourceTypes, filter_values_lenient,
};
use rbs_transport::{ReconnectPolicy, Secret, TransportConfig, TransportInput};
use scroll::CompositorPort;
pub use scroll::{ScrollControl, ScrollFinished, ScrollHandover, ScrollRefused};
use start::{
    add_partitions, attach_extra_canvases, check_extra_canvases, start_mixer, start_preview,
};

use crate::timed_show::ShowCues;

use crate::recording::{
    AudioSettings, FinishReport, Partitions, Progress, RENDER, RecordAdapters, RecordError,
    SourceProgress, SourceState, StartFailure, StartReport, VideoSettings, add_active, is_fatal,
    peak_db, sum,
};
use crate::select::{self, Chosen};
use audio_chain::{AudioChain, AudioPlan};
use buses::{MixBuses, master_of, mixer_params};

mod adaptive;
pub use adaptive::{AdaptState, AdaptUnavailable};
mod adopt;
mod audio_chain;
mod bootstrap;
mod browser_page;
mod chain_plan;
mod helpers;
pub(crate) use chain_plan::{ChainPlans, NoShare};
use helpers::*;
pub(crate) use helpers::{native_encode_of, source_fault_message};
pub mod buses;
mod cues;
mod cursor_override;
mod cursor_track;
pub use cues::HeldShowCues;
mod estimate_plan;
mod output_size;
pub(crate) use output_size::resolve_output_size;
mod outputs;
mod own_chain;
pub use own_chain::{OwnChain, SlotReservation};
mod group_scroll;
mod group_support;
mod health;
use group_support::{program_scene, with_followers};
mod vcam;
use adopt::{adopt_slideshow, adopt_with_sound, render_instance, text_worker};
pub use estimate_plan::{PlannedOutput, StartPlanRequest};
use vcam::{CameraDownload, CameraRun, download_share};
pub use vcam::{VirtualCameraSettings, VirtualCameraState};
mod bus_chains;
mod device_send;
mod glide;
mod guest;
mod held_media;
mod hold;
mod iso_audio;
mod iso_video;
mod keys;
mod latency;
mod linger;
mod loudness;
mod meters;
mod monitor;
mod node_pictures;
mod pause;
mod stream_delay;
pub use stream_delay::DelayRefused;
mod picture_views;
mod pictures;
mod pointer;
mod reconcile;
mod show_motion;
use pointer::FilterInstance;
mod rehearse;
mod replay;
mod resting;
mod scroll;
mod service;
mod settings;
mod source_entry;
mod source_pictures;
mod start;
mod state;
mod stinger;
mod studio_mode;
mod sync_measure;
mod taps;
mod text;
mod transition;
mod voice_check;
use glide::{Glide, paint_layers};
pub use hold::{HOLD_SCENE_TIMEOUT, HoldFallback, HoldRefused, HoldSound, HoldState};
pub use iso_audio::{IsoAudioStart, IsoAudioStarted};
pub use iso_video::{
    DEFAULT_GIVE_WAY_SHARE, IsoImageTrack, IsoSkip, IsoSkipped, IsoVideoStart, IsoVideoStarted,
    IsoVideoTrack,
};
pub use latency::{AudioLatency, compensate as compensate_filter_latency};
pub use monitor::MonitorState;
pub use pause::{PauseRefused, PauseState, SharedPause};
pub use replay::ReplaySettings;
pub use settings::{ExtraCanvas, OutputSettings, StreamDelay, StudioSettings};
use show_motion::with_show_motions;
pub use stinger::{STINGER_WAIT, StingerFacts};
pub use sync_measure::{
    MEASURE_CLAPS, MEASURE_WINDOW, SyncMeasureFailure, SyncMeasureRefused, SyncMeasureResult,
    SyncMeasureSignals, SyncMeasureState, SyncMeasureStatus,
};
pub use transition::{
    ManualStep, READY_WAIT, TransitionEvent, TransitionOnce, TransitionPhase, TransitionState,
};
pub use voice_check::{
    VOICE_CHECK_SILENCE_LIMIT, VoiceCheckFailure, VoiceCheckRefused, VoiceCheckState,
    VoiceCheckStatus,
};

/// Why a scheduled source has no instance yet: the one it replaces did not close.
const WAITING: &str = "waiting for the source it replaces to close";
/// Audio ticks a late audio worker still runs in order (ADR-0037).
const AUDIO_CATCH_UP: u32 = 4;
/// Packets the audio encoder node holds while its output queue is full.
const AUDIO_ENCODER_PACKETS: usize = 64;
/// Layers and strips the compositor and the mixer hold without allocating. Scenes edited
/// while the studio runs may grow up to this; more layers are not drawn.
pub const MAX_LAYERS: usize = 64;
/// Longest wait, on the master clock, for a recording's video tail after
/// [`Studio::end_output`]; afterwards [`Studio::output_tail_done`] is true anyway
/// (a stalled readback must not hold the stop up, ADR-0045).
pub const END_TAIL_LIMIT: Duration = Duration::from_millis(500);

/// Whether the binder retired the program compositor or mixer. `update` checks the
/// canvas first, so the binder should never do this; the graph then no longer matches
/// the engine, so the studio cannot go on.
fn program_retired(report: &BindReport, compositor: NodeId, mixer: Option<NodeId>) -> bool {
    report.retired_compositors.contains(&compositor)
        || mixer.is_some_and(|m| report.retired_mixers.contains(&m))
}

/// Canvases a studio serves at once, the main one included (ADR-0093 decision 1).
pub const MAX_CANVASES: usize = 2;

/// The running output's connection, for a UI that shows whether a stream is live.
/// Read from the output's counters only: no meter peaks are taken.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Link {
    /// The transport is connected now.
    pub connected: bool,
    /// Connections that reached the point of delivering, reconnections included.
    pub connects: u64,
    /// Connection attempts after a failure or a lost connection.
    pub reconnect_attempts: u64,
    /// Items the transport dropped (its queue filled while slow or down).
    pub transport_drops: u64,
}

/// What [`Studio::update`] did.
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Updated {
    /// Binder problems: parts of the collection that are not shown or played.
    pub problems: Vec<BindProblem>,
    /// Nodes that did not join, and engine errors.
    pub failed: Vec<StartFailure>,
}

pub(crate) enum Watch {
    Video(Arc<CaptureNodeStats>),
    Audio(Arc<InputStats>, Arc<LevelMeter>),
    /// Media-file counters (ADR-0108). The picture size is known after a frame.
    Media(Arc<MediaStats>),
    /// A size from settings: a browser page (ADR-0109) or a slide show (ADR-0171).
    /// Render partition.
    Sized {
        size: (u32, u32),
    },
    /// Text node counters (ADR-0129). Render partition.
    Text(Arc<TextNodeStats>),
    Sound(Arc<LevelMeter>), // A sound file's level only (ADR-0277), audio partition.
}

/// A source's running instance.
struct Instance {
    partition: PartitionId,
    gpu: bool,
    watch: Watch,
    // The audio input's sync offset channel.
    offset: Option<ParamSender<InputParams>>,
    /// The offset last sent on `offset` (stored minus the filter latency, ADR-0130).
    sent_offset_ns: i64,
    /// The sound half of a picture-and-sound source (ADR-0106).
    sound: SoundHalf,
}

/// The sound node of a picture-and-sound source (a media file, a browser page): held
/// until the plan schedules the binder's sound node, then adopted into the audio
/// partition.
enum SoundHalf {
    None,
    Held(Box<dyn Node<()>>),
    Adopted(NodeId, PartitionId),
}

/// One bound source.
struct Entry {
    source: SourceId,
    state: SourceState,
    instance: Option<Instance>,
    /// In the running plan.
    scheduled: bool,
    /// Lent to every instance; off until a pointer filter is scheduled (ADR-0165).
    mapping: rbs_sources::SourceMapping,
}

/// One bound filter (ADR-0062 decision 8).
struct FilterEntry {
    filter: FilterId,
    source: SourceId,
    node: NodeId,
    /// Its running instance.
    instance: Option<FilterInstance>,
    /// In the running plan (enabled and not Standby); only those count latency.
    scheduled: bool,
    /// Its instance was lent the pointer (ADR-0165), so its source's mapping is wanted.
    fed: bool,
}

/// The built-in type of a filter: video or audio (ADR-0082 decision 8).
#[derive(Clone, Copy)]
enum FilterKind {
    Video(&'static dyn FilterType),
    Audio(&'static dyn AudioFilterType),
}

impl FilterKind {
    /// The stored settings as values, and the keys that had to be adjusted.
    fn values_lenient(self, settings: &rbs_scene::model::Settings) -> (Values, Vec<String>) {
        match self {
            FilterKind::Video(ty) => filter_values_lenient(ty, settings),
            FilterKind::Audio(ty) => filter_values_lenient(ty, settings),
        }
    }
}

/// The key of a [`FilterSettingsAdjusted`] that means the filter as a whole could not
/// be made, so its source plays unfiltered.
pub const FILTER_UNAVAILABLE: &str = "*";

/// A filter's stored settings that were adjusted to run it (ADR-0062 decision 8): the
/// key was unknown, out of range or of the wrong kind. The document keeps them until
/// the user edits that filter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilterSettingsAdjusted {
    /// The filter.
    pub filter: FilterId,
    /// The setting's key.
    pub key: String,
}

/// A source's stored settings that were adjusted to run it (ADR-0129 decisions 1
/// and 3, as ADR-0062 decision 8 for filters): the key was out of range, of the wrong
/// kind or not known, or `video_as` is `image` on a text that is not still (it runs as
/// `auto`). The document keeps them until the user edits that source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceSettingsAdjusted {
    /// The source.
    pub source: SourceId,
    /// The setting's key (`video_as` for the mark).
    pub key: String,
}

/// A node the studio added to the graph, so it can be taken back.
#[derive(Debug, Clone, Copy)]
struct Added {
    node: NodeId,
    partition: PartitionId,
    gpu: bool,
}

/// Outputs a studio runs at once: for each of two canvases (ADR-0093 decision 6), a
/// recording and up to six stream destinations (ADR-0047, ADR-0127 decision 2).
pub const MAX_OUTPUTS: usize = MAX_CANVASES * MAX_OUTPUTS_PER_CANVAS;

/// Outputs one canvas feeds at once (ADR-0127 decision 2).
pub const MAX_OUTPUTS_PER_CANVAS: usize = 7;

/// Video encoder chains one canvas runs at once (ADR-0127 decision 2): the recording's,
/// the stream's shared one and two own encodings. Outputs whose settings match share a
/// chain (ADR-0047), so this is lower than [`MAX_OUTPUTS_PER_CANVAS`].
pub const MAX_CHAINS_PER_CANVAS: usize = 4;

/// Encoder chains a studio runs at once, of each kind (video and audio).
pub const MAX_CHAINS: usize = MAX_CANVASES * MAX_CHAINS_PER_CANVAS;
const _: () = assert!(MAX_OUTPUTS >= 4 && MAX_CHAINS >= 4);

/// One of a studio's running outputs, from [`Studio::start_output`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct OutputId(u64);

/// A picture added to a running canvas with [`Studio::add_picture`], for example a
/// projector's (ADR-0125 decision 2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PictureId(u64);

/// A picture of [`Studio::add_picture`]: its canvas, node and counters, and why it
/// stopped for good, if it did. Not essential: the studio runs on without it.
struct AddedPicture {
    id: PictureId,
    /// The canvas it shows; `None` for a picture of one source.
    canvas: Option<CanvasId>,
    /// The source it shows ([`Studio::add_source_picture`]), linked from the
    /// source's own node, before its filters.
    source: Option<SourceId>,
    node: NodeId,
    /// A source picture's normalisation pass: the source node's picture (8-bit RGB
    /// of the source's own size) drawn into the canvas format the preview node takes
    /// (as for separate video files, ADR-0086 decision 9).
    normalise: Option<NodeId>,
    /// The node a picture of a free node shows ([`Studio::add_node_picture`]); it
    /// leaves with the picture.
    producer: Option<NodeId>,
    /// It holds its source at Shown (an Interact picture; a Region grab does not).
    holds: bool,
    stats: Arc<PreviewNodeStats>,
    failure: Option<String>,
}

#[cfg(test)]
impl OutputId {
    /// An id for unit tests of code that only compares ids.
    pub(crate) const fn test(n: u64) -> Self {
        Self(n)
    }
}

/// The video half of a prepared output: a new export and encoder, or a running
/// encoder chain shared with another output.
// Built once per output start on the control thread, never on a hot path.
#[allow(clippy::large_enum_variant)]
enum VideoPlan {
    /// Audio only: no export and no video encoder.
    None,
    New {
        export: Box<VideoExportNode>,
        encoder: Box<VideoEncoderNode>,
        /// The encoder's keyframe requests and whether its adapter honours them
        /// (ADR-0124 decision 7).
        keyframes: Arc<KeyframeAt>,
        keyframe_capable: bool,
        /// The chain's own pause window, for a pausable recording's new chain.
        chain_pause: Option<Arc<PauseWindow>>,
        /// The chain's hold, for a holdable stream's or a pausable recording's new
        /// chain (ADR-0124 decision 13), and the format its frames are.
        chain_hold: Option<(Arc<ExportHold>, rbs_core::media::VideoFormat)>,
        chosen: Chosen,
        settings: VideoSettings,
        /// Resolved output size the encoder is opened with.
        size: (u32, u32),
        /// The readback share its export uses (R-01).
        share: Arc<DownloadShare>,
        /// The lease owners of a native export (ADR-0147 decision 8); `None` for the
        /// readback.
        owners: Option<Arc<LeaseOwners>>,
        /// The bitrate channel of a stream that adapts (ADR-0090 decision 5).
        bitrate: Option<adaptive::ChainBitrate>,
    },
    Shared(usize),
}

/// One canvas frame in how many an output encodes, and the encoder's rate: a chain of
/// its own may take one in `frame_step` at the divided rate (ADR-0205 decision 2);
/// every other output takes every frame at `fps`.
fn frame_step(out: &OutputSettings, fps: FrameRate) -> (u32, FrameRate) {
    let step = out.own_chain.map_or(1, |o| o.frame_step.max(1));
    if step == 1 {
        return (1, fps);
    }
    let r = fps.per_second();
    let rate = r
        .den()
        .checked_mul(step)
        .and_then(|den| FrameRate::new(r.num(), den))
        .unwrap_or(fps);
    (step, rate)
}

/// The encoder configuration of `video` for frames of `format` at `fps`.
fn video_encoder_config(
    video: &VideoSettings,
    format: rbs_core::media::VideoFormat,
    fps: FrameRate,
) -> VideoEncoderConfig {
    let config = VideoEncoderConfig::new(
        video.codec,
        format,
        fps,
        MemoryKind::System,
        video.rate_control,
    )
    .with_keyframe_interval(video.keyframe_interval)
    .with_max_b_frames(video.max_b_frames)
    .with_tuning({
        let mut tuning = EncoderTuning::default();
        tuning.preset = video.preset;
        tuning
    });
    match &video.profile {
        Some(profile) => config.with_profile(profile.clone()),
        None => config,
    }
}

/// An output node as built for its settings: one that keeps the span of what it
/// writes only when asked (P13).
/// A prepared output node, boxed with what the studio keeps of it.
struct OutputNodePlan {
    node: Box<dyn Node<()>>,
    stats: Arc<OutputNodeStats>,
    abandon: Arc<AtomicBool>,
    streams: Vec<rbs_core::media::StreamDescriptor>,
}

impl OutputNodePlan {
    fn of<
        S: rbs_nodes::output::SpanPolicy,
        G: rbs_nodes::output_cut::PacketGate,
        D: rbs_nodes::output_delay::DelayPolicy,
    >(
        node: OutputNode<S, G, D>,
    ) -> Self {
        Self {
            stats: node.stats(),
            abandon: node.abandon_switch(),
            streams: node.streams().to_vec(),
            node: Box::new(node),
        }
    }

    fn stats(&self) -> Arc<OutputNodeStats> {
        Arc::clone(&self.stats)
    }

    fn streams(&self) -> &[rbs_core::media::StreamDescriptor] {
        &self.streams
    }

    fn descriptor(&self) -> &rbs_graph::node::NodeDescriptor {
        self.node.descriptor()
    }

    fn into_node(self) -> Box<dyn Node<()>> {
        self.node
    }
}

/// Adapters chosen for an output, nothing in the graph yet.
pub(crate) struct Prepared {
    /// The canvas the video comes from.
    canvas: CanvasId,
    video: VideoPlan,
    audio: AudioPlan,
    output: OutputNodePlan,
    muxer: Option<Chosen>,
    transport: Chosen,
    /// The recording's pause window (ADR-0124), when `pausable`; followed by its new
    /// export and audio encoder.
    pause: Option<Arc<PauseWindow>>,
    /// Its cut at the output node, for the streams it shares (ADR-0124).
    cut: Option<Arc<OutputCut>>,
    /// A stream that can be held (ADR-0124 decision 12).
    holdable: bool,
    /// Its delay stage's handle, for a delayed stream (ADR-0250).
    delay: Option<Arc<DelayHandle>>,
    /// This output's container wants the filtered length-prefixed sample (fMP4, MOV,
    /// Matroska). A second such output of one encoder turns packet sharing on.
    filtered_share: bool,
    /// The output owns its chain: no later output shares it.
    own: bool,
    /// What its start planned for following the network (ADR-0090 decision 5).
    adaptive: adaptive::Adaptive,
}

impl Prepared {
    /// Chooses every adapter of an output of a canvas at `fps`; opens only the encoder
    /// sessions it does not share (their stream descriptors make the output). A running
    /// encoder in `running` is shared when the output's video settings and resolved
    /// output size equal the ones it was opened with and its adapter is a candidate of
    /// this output's selection (ADR-0047, ADR-0102). `canvas_size` is that output's canvas.
    // Each argument is distinct; the internal callers pass the studio's state.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn choose(
        adapters: &RecordAdapters,
        out: &OutputSettings,
        canvas: CanvasId,
        canvas_size: (u32, u32),
        fps: FrameRate,
        audio_graph: AudioGraphConfig,
        tracks: &[Option<usize>],
        running: &Chains,
        native: Option<(MemoryKind, GpuDeviceId)>,
        camera: Option<&CameraDownload>,
        no_share: &NoShare,
    ) -> Result<Self, RecordError> {
        let ChainPlans {
            video,
            audio,
            streams,
            feedback,
            pause,
            adaptive,
        } = ChainPlans::choose(
            adapters,
            out,
            (canvas, canvas_size),
            fps,
            audio_graph,
            tracks,
            running,
            native,
            camera,
            no_share,
        )?;
        let muxer = match out.container() {
            Some(container) => Some((select::muxer(&adapters.muxers, container)?, container)),
            None => None,
        };
        let (transport_factory, transport) =
            select::transport(&adapters.transports, &out.url, out.input)?;
        let mut output = OutputNode::new(streams, transport_factory, out.transport_config());
        if let Some(feedback) = feedback {
            output = output.with_encoder_feedback(feedback);
        }
        let muxer = match muxer {
            Some(((factory, chosen), container)) => {
                output = output.with_muxer(factory, container, None);
                Some(chosen)
            }
            None => None,
        };
        // A pausable recording cuts at its output the streams it shares (ADR-0124).
        let cut = out.pausable.then(|| Arc::new(OutputCut::default()));
        // A delayed stream (ADR-0250): never a recording, never with a span or a cut.
        let delay = out
            .delay
            .filter(|_| !out.pausable && !out.track_span && out.video.is_some());
        let mut delay_handle = None;
        let output = match (out.track_span, &cut, delay) {
            (true, Some(c), _) => OutputNodePlan::of(output.track_span().with_cut(Arc::clone(c))),
            (true, None, _) => OutputNodePlan::of(output.track_span()),
            (false, Some(c), _) => OutputNodePlan::of(output.with_cut(Arc::clone(c))),
            (false, None, Some(d)) => {
                let stage = PacketDelay::new(stream_delay::limits(&d, fps, output.streams().len()));
                delay_handle = Some(stage.handle());
                OutputNodePlan::of(output.with_delay(stage))
            }
            (false, None, None) => OutputNodePlan::of(output),
        };
        Ok(Self {
            canvas,
            video,
            audio,
            output,
            muxer,
            transport,
            pause,
            cut,
            holdable: out.holdable,
            delay: delay_handle,
            filtered_share: matches!(
                out.container(),
                Some(ContainerId::Mp4Fragmented | ContainerId::Mov | ContainerId::Matroska)
            ),
            own: out.own_chain.is_some(),
            adaptive,
        })
    }
}

/// The running chain an output of `video` at `size` on `canvas` may share (ADR-0047,
/// ADR-0102): never a chain one output owns, nor for an output that owns its own.
fn shared_video(
    running: &Chains,
    adapters: &RecordAdapters,
    out: &OutputSettings,
    (canvas, width, height): (CanvasId, u32, u32),
    video_config: &VideoEncoderConfig,
    no_share: &[bool; MAX_CHAINS],
) -> Option<usize> {
    let video = out.video.as_ref()?;
    running.video.iter().enumerate().position(|(i, c)| {
        c.as_ref().is_some_and(|c| {
            !no_share[i]
                && c.canvas == canvas
                && !c.exclusive
                && out.own_chain.is_none()
                && c.settings == *video
                && c.size == (width, height)
                // An export asked to end takes no later canvas (ADR-0045).
                && c.end.requested().is_none()
                // Nor is a chain that was ever paused (ADR-0124).
                && never_paused(c.pause.as_ref())
                && select::is_video_candidate(
                    &adapters.video_encoders,
                    video_config,
                    &c.chosen.adapter,
                )
        })
    })
}

/// True when a running chain was never paused, so a later output may share it
/// (ADR-0124: a chain with an open window or time left out is never shared).
fn never_paused(pause: Option<&Arc<PauseWindow>>) -> bool {
    pause.is_none_or(|p| p.version() == 0)
}

/// A running video export and encoder, used by one or more outputs.
struct VideoChain {
    /// The canvas it exports; an encoder is shared only between outputs of one canvas.
    canvas: CanvasId,
    settings: VideoSettings,
    /// Resolved output size the encoder was opened with (ADR-0102).
    size: (u32, u32),
    chosen: Chosen,
    stream: StreamDescriptor,
    export: Added,
    encoder: Added,
    export_stats: Arc<ExportNodeStats>,
    /// Ends the export (ADR-0045); used only while one output takes the chain.
    end: Arc<ExportEnd>,
    encoder_stats: Arc<EncoderNodeStats>,
    /// The queue into the encoder's partition, found after the apply that scheduled it.
    queue: Option<Arc<QueueStats>>,
    /// The pause window its export follows, for a pausable recording's new chain
    /// (ADR-0124); written only while that recording is its only user.
    pause: Option<Arc<PauseWindow>>,
    /// The encoder's keyframe requests, and whether its adapter honours them.
    keyframes: Arc<KeyframeAt>,
    keyframe_capable: bool,
    /// Its hold and the format its frames are, for a holdable stream's or a pausable
    /// recording's new chain (ADR-0124 decision 13).
    hold: Option<(Arc<ExportHold>, rbs_core::media::VideoFormat)>,
    /// The readback share of its export: a new chain of the same canvas, output size,
    /// pixel format, colour and grade uses it too, so the canvas is converted and read
    /// back once for both (perf audit R-01).
    share: Arc<DownloadShare>,
    /// Set while two or more fMP4, MOV or Matroska outputs take this encoder's packets.
    share_packets: Arc<AtomicBool>,
    /// How many of those outputs are attached. The flag follows `>= 2`.
    filtered_users: u8,
    /// The lease owners of a native export, dropped only after the chain's nodes are
    /// taken back (ADR-0147 decision 8); `None` for the readback.
    owners: Option<Arc<LeaseOwners>>,
    /// Owned by one output (ADR-0139 decision 9): never shared.
    exclusive: bool,
    /// The bitrate channel of a stream that adapts (ADR-0090 decision 5).
    bitrate: Option<adaptive::ChainBitrate>,
}

/// The encoder chains running, by slot (the slot picks their partitions).
#[derive(Default)]
pub(crate) struct Chains {
    video: [Option<VideoChain>; MAX_CHAINS],
    audio: [Option<AudioChain>; MAX_CHAINS],
    /// Slots kept for outputs that start later (ADR-0139 decision 9).
    reserved: own_chain::Reserved,
}

/// Encoder counters when an output joined a running chain; its progress counts from
/// there (ADR-0047 decision 7).
#[derive(Debug, Clone, Copy, Default)]
struct Base {
    frames_exported: u64,
    frames_joined: u64,
    export_drops: u64,
    frames_encoded: u64,
    encoder_drops: u64,
    encoder_skipped: u64,
    audio_queue_drops: u64,
    audio_packet_drops: u64,
    audio_flushes: u64,
    audio_tail_lost: u64,
}

/// A separate file's output, kept so its span can be read once it is closed.
pub(crate) struct IsoFileOut {
    pub(crate) file_name: String,
    pub(crate) stats: Arc<OutputNodeStats>,
    pub(crate) formats: (Option<rbs_manifest::Picture>, Option<rbs_manifest::Sound>),
}

impl IsoFileOut {
    pub(crate) fn of<S: rbs_nodes::output::SpanPolicy>(
        file_name: &str,
        output: &rbs_nodes::OutputNode<S>,
    ) -> Self {
        Self {
            file_name: file_name.to_owned(),
            stats: output.stats(),
            formats: crate::media_span::formats(output.streams()),
        }
    }
}

/// A running output, its encoder chains and counters.
struct Attached {
    id: OutputId,
    /// The canvas it records or streams.
    canvas: CanvasId,
    /// Its output slot (the partition of its output node).
    slot: usize,
    report: StartReport,
    output: Added,
    output_stats: Arc<OutputNodeStats>,
    /// Set by [`Studio::abort_output`] before the node is removed.
    abandon: Arc<AtomicBool>,
    /// The picture and sound of its streams, for the manifest at stop.
    formats: (Option<rbs_manifest::Picture>, Option<rbs_manifest::Sound>),
    /// Slots of the chains it takes packets from. `video` is `None` for audio only.
    video: Option<usize>,
    audio: Option<usize>,
    failure: Option<String>,
    export: Option<Arc<ExportNodeStats>>,
    encoder: Option<Arc<EncoderNodeStats>>,
    audio_dropped: Option<Arc<AtomicU64>>,
    /// The audio encoder's flushes and tail losses (ADR-0045).
    audio_tail: Option<(Arc<AtomicU64>, Arc<AtomicU64>)>,
    /// When [`Studio::end_output`] ended it, and whether it ended the export too (the
    /// chain was its alone) or only waits for the shared encoder to pass that time.
    ended: Option<(Timestamp, bool)>,
    /// The queues into the video and audio encoders' partitions, kept so the final
    /// counters survive the draining apply that removes them.
    queues: Queues,
    /// Each track's counters of a multi-track recording; empty for one track.
    tracks: Vec<audio_chain::TrackCounters>,
    base: Base,
    /// When it started, on the master clock.
    started: Timestamp,
    /// Its pause window, when it was started `pausable` (ADR-0124): every pause of
    /// the recording, followed by its separate files.
    pause: Option<Arc<PauseWindow>>,
    /// Its cut at the output node, for the streams it shares.
    cut: Option<Arc<OutputCut>>,
    /// Where the open (or last) pause was written: its own video chain, its own
    /// audio chain, the output cut.
    paused_at: pause::Targets,
    /// Its holds (ADR-0124 decision 13).
    hold: hold::Holds,
    /// Counted in its video chain's filtered-sample users.
    filtered_share: bool,
    /// Its delay stage, for a delayed stream (ADR-0250).
    delay: Option<Arc<DelayHandle>>,
    /// Whether it asked to follow the network, and what its start gave it (ADR-0090
    /// decision 5).
    adaptive: adaptive::Adaptive,
}

/// The cross-partition queues feeding an output's encoders.
#[derive(Default, Clone)]
struct Queues {
    video: Option<Arc<QueueStats>>,
    audio: Option<Arc<QueueStats>>,
}

/// The mixer of the canvas and what the studio keeps of it.
struct Mixer {
    node: NodeId,
    /// The bus out of every mix and the bus filter chains before them.
    outs: bus_chains::Outs,
    /// The meter sinks on `main` and the buses, left out of the engine's graph while resting.
    sinks: meters::Sinks,
    /// Counts what it sends, so a cut to the safe scene knows when its mix is heard
    /// (ADR-0250 decision 8).
    params: MixSender,
    stats: Arc<MixerStats>,
    master: Arc<LevelMeter>,
}

/// The program scene of one canvas, running.
///
/// [`Studio::start`] binds the collection, builds the canvas's compositor and mixer and,
/// as asked, a preview for a UI and a meter sink, adds the partitions and starts the
/// engine. [`Studio::update`] applies scene edits while it runs.
/// [`Studio::start_output`] attaches an output (a recording or a live stream) to the
/// running graph, with a video export and encoders of its own or shared with a running
/// output whose settings match; up to [`MAX_OUTPUTS`] run at once (ADR-0047).
/// [`Studio::stop_output`] drains and removes what only that output used while the
/// preview, the meters and the other output keep running (`Engine::apply_draining`).
/// Control thread only; calls may block while devices open or workers swap.
pub struct Studio {
    engine: Engine,
    settings: StudioSettings,
    size: (u32, u32),
    fps: FrameRate,
    binder: SceneBinder,
    graph: GraphDescription,
    /// The collection last bound (sources are looked up in it when a plan first
    /// schedules them).
    collection: SceneCollection,
    /// The cursor track's override of *Show the cursor*, put into every
    /// `InstanceContext` (ADR-0249 decision 1).
    cursor_override: Option<bool>,
    /// Timed-show cues (ADR-0105). Session only: not saved, empty after a restart.
    cues: ShowCues,
    /// Captured deadlines for the held program's remapped item ids.
    held_cues: Option<HeldShowCues>,
    compositor: NodeId,
    layers: CompositorPort,
    bound: BoundCompositor,
    /// The render device, for scroll bindings (ADR-0150 decision 7).
    gpu: Arc<GpuContext>,
    /// The scroll run of every key a list draws (ADR-0150 decision 5). Empty while
    /// nothing scrolls.
    scroll_runs: ScrollRuns,
    group_runs: GroupRuns,
    /// Ends of `Once` runs not taken yet ([`Studio::take_scroll_finished`]).
    scroll_finished: Vec<ScrollFinished>,
    mixer: Option<Mixer>,
    bound_mixer: Option<BoundMixer>,
    meters: BTreeMap<SourceId, Arc<LevelMeter>>,
    /// The sources sound-level rules listen to and the level taps measuring them
    /// while they are not heard (ADR-0231). Both empty unless a rule needs them.
    listened: BTreeSet<SourceId>,
    taps: BTreeMap<SourceId, taps::LevelTap>,
    /// The main canvas's preview node and its counters; not essential (ADR-0223).
    preview: Option<(NodeId, Arc<PreviewNodeStats>)>,
    /// The preview scene's compositor and picture while the canvas is in studio mode
    /// (ADR-0061); `None` otherwise, so nothing of it runs.
    scene_preview: Option<ScenePreview>,
    /// A rehearsal on the Preview picture (ADR-0135 decision 12); `None` otherwise.
    rehearsal: Option<rehearse::Rehearsal>,
    /// Hold scenes by canvas while a stream holds with one (ADR-0124 phase 2b).
    hold_scenes: BTreeMap<CanvasId, hold::HoldRun>,
    /// A hold scene fell back in [`Studio::service`] since the host last asked.
    hold_fell_back: bool,
    /// Text and scroll deadlines from the last [`Studio::service`], without the
    /// engine's own wait. The host arms these, then collects the engine again.
    control_extra: Option<Duration>,
    /// The further canvases, following canvases and added pictures (ADR-0093,
    /// ADR-0125).
    canvases: state::Canvases,
    /// Sources an open Interact window holds at Shown (ADR-0132 decision 6, ADR-0152
    /// decision 2): the binder runs them, and their page takes a preview slot. Empty
    /// while no Interact window is open.
    shown_by: BTreeSet<SourceId>,
    /// Browser sources that are background pages after the last sync: placed, drawn by
    /// no shown scene, with `run: placed` (ADR-0149 decision 5, ADR-0152 decision 4).
    /// Empty while no source asks for it, so nothing is scanned for it (P13).
    browser_background: BTreeSet<SourceId>,
    /// The sources at level `OnAir` after the last sync, for the on-air edge of
    /// browser `on_return: restart` (ADR-0152 decision 6). Control side only.
    on_air_levels: BTreeSet<SourceId>,
    /// Boxes on screen before the latest program-scene change, so a source that is in
    /// both scenes moves instead of jumping. Empty once `max_duration` has passed.
    glide: Option<Glide>,
    /// Running Appear and Disappear motions (ADR-0252). Empty while nothing moves.
    motions: show_motion::ShowMotions,
    /// Disappears whose layer list may not be taken yet (ADR-0252 decision 7).
    exit_lists: show_motion::ExitLists,
    /// The update now running shows the same picture under another program scene id
    /// ([`Studio::update_same_picture`]): no program change is noted.
    same_picture: bool,
    /// Transitions running, by canvas (ADR-0128). Empty while none runs (P13).
    transitions: BTreeMap<CanvasId, transition::CanvasTransition>,
    /// A transition is done since the host last asked: it calls
    /// [`Studio::settle_transitions`].
    transition_done: bool,
    /// The next program change's one-off kind and duration (ADR-0128 decision 13).
    transition_once: Option<TransitionOnce>,
    /// The next program change is a manual transition's end (ADR-0135 decision 5): it
    /// starts no timed transition, and followers cut.
    manual_take: bool,
    /// Starts and ends to report, oldest first ([`Studio::take_transition_events`]).
    transition_events: Vec<TransitionEvent>,
    /// Ends of transitions without an incoming picture (Move), due at their time.
    transition_ends: Vec<TransitionEvent>,
    /// What the host knows of the stinger's file (ADR-0140 decision 3).
    stinger_facts: Option<StingerFacts>,
    /// A Stinger change's source to arm before the next apply (decision 4).
    stinger_arm: Option<SourceId>,
    /// The source armed as the stinger now.
    stinger_armed: Option<SourceId>,
    /// Stinger changes that ran as a Cut because the stinger was late.
    stinger_late_cuts: u64,
    entries: Vec<Entry>,
    problems: Vec<BindProblem>,
    /// Studio nodes without which it cannot run (compositor, mixer, preview, sink).
    essential: BTreeMap<NodeId, &'static str>,
    failure: Option<String>,
    /// The running outputs (ADR-0047).
    outputs: state::Outputs,
    /// The replay buffer while armed (ADR-0088).
    replay: Option<replay::ReplayRun>,
    /// The encoder chains they use and the native export state (ADR-0147).
    encoders: state::Encoders,
    /// Nodes the last apply reported as failed to join, with their role and reason.
    failed_nodes: BTreeMap<NodeId, StartFailure>,
    render_worker: Option<Arc<WorkerStats>>,
    audio_worker: Option<Arc<WorkerStats>>,
    /// Retired instances whose take failed (their partition's swap was still in
    /// flight), with the source they belonged to; [`Studio::service`] retries them.
    pending_takes: Vec<(Added, Option<SourceId>)>,
    /// The mixer's strips last sent.
    strips: Vec<MixStrip>,
    /// Meters are in the mixer's parameters. Off while the Mixer is hidden and no
    /// control client samples `audio.levels` (ADR-0143 R2).
    meters_on: bool,
    /// The meter sink is in the engine's graph (ADR-0169).
    audio_awake: bool,
    /// The UI pictures are in the engine's graph (ADR-0223).
    picture_awake: bool,
    /// Why the main picture stopped for good while running or on a wake (ADR-0223).
    picture_failure: Option<String>,
    /// Volume and mute per source, from the last [`Studio::update`] or
    /// [`Studio::set_mix`].
    mix: BTreeMap<SourceId, SourceAudio>,
    /// The canvas's master volume and mute (ADR-0081) and its buses and sends
    /// (ADR-0170), from the same calls.
    buses: MixBuses,
    /// Bound filters, with an instance once scheduled.
    filters: Vec<FilterEntry>,
    /// Stored filter settings adjusted on load.
    filter_problems: Vec<FilterSettingsAdjusted>,
    /// Text sources' settings adjusted when read (ADR-0129).
    source_adjusted: Vec<SourceSettingsAdjusted>,
    /// The virtual camera while it sends (ADR-0066 decision 6); `None` otherwise, so
    /// nothing of it runs.
    camera: Option<CameraRun>,
    /// The monitor output while it plays (ADR-0097 F1); `None` otherwise, so no device,
    /// ring or node of it exists.
    monitor: Option<monitor::MonitorRun>,
    /// The device sends while they play (ADR-0246), by tap; `None` otherwise, so no
    /// device, ring or node of a send exists.
    device_sends: [Option<device_send::DeviceSendRun>; rbs_audio::MAX_SEND_TAPS],
    /// The loudness tap while loudness is measured (ADR-0092 stage 1); `None`
    /// otherwise, so nothing of the meter runs.
    loudness: Option<loudness::LoudnessRun>,
    /// The sync offset measurement while it runs (ADR-0126).
    sync_measure: Option<sync_measure::SyncMeasureRun>,
    sync_measure_next_id: u64,
    /// The voice check while it runs (ADR-0236); `None` otherwise.
    voice_check: Option<voice_check::VoiceCheckRun>,
    voice_check_next_id: u64,
    /// Separate audio files while they are open (ADR-0086). `None` adds no node and
    /// no worker. Not one of [`MAX_OUTPUTS`].
    iso_audio: Option<iso_audio::IsoAudioRun>,
    iso_video: Option<iso_video::IsoVideoRun>,
    /// The main recording's cursor track while it records (ADR-0247).
    cursor: Option<cursor_track::CursorRun>,
    /// The separate files closed since the last [`Studio::take_iso_media`] (ADR-0089).
    iso_ended: Vec<IsoFileOut>,
    /// Soloed sources (session state, never saved; ADR-0097 decision 5).
    solo: BTreeSet<SourceId>,
    /// One cap of two browser helpers for every source this studio instantiates
    /// (ADR-0109).
    browser_budget: Arc<BrowserBudget>,
    /// Helper tree wired by the composition root (`rbs-app`).
    browser_tree: Option<Arc<dyn BrowserTree>>,
    /// Control-thread handles that poll helper processes (ADR-0109).
    browser_controls: BTreeMap<SourceId, Arc<BrowserControlSidecar>>,
    /// Control handles for Active NDI sources (ADR-0229).
    ndi_controls: BTreeMap<SourceId, Arc<rbs_sources::ndi::NdiControl>>,
    /// The control handle of every guest source instance (spec `guest-source.md`).
    guests: guest::Guests,
    /// The playback handle of every media instance (ADR-0108 decision 10). Empty without media
    /// sources: `service` then does nothing for them.
    media_controls: BTreeMap<SourceId, rbs_nodes::MediaControl>,
    /// Media files added while running: their first instance waits for Play.
    held_media: BTreeSet<SourceId>,
    /// Draws text sources (ADR-0129); made on the first text instance.
    text: Option<TextWorker>,
    /// Feeds slide shows (ADR-0171); its thread runs only while one is warm.
    slideshows: rbs_sources::slideshow::SlideshowHub,
    /// File access and wall clock of the text worker (real unless a host or test
    /// sets them before the first text source).
    text_io: (Arc<dyn FileProbe>, Option<Arc<dyn TextClock>>),
    /// Text problems by source and slot (ADR-0129 decision 7).
    text_problems: BTreeMap<(SourceId, ProblemSlot), TextProblem>,
    /// Text sources whose settings window is open: kept up to date off air.
    text_watched: BTreeSet<SourceId>,
    /// Text sources fed by the worker.
    text_attached: BTreeSet<SourceId>,
    /// Timers, elapsed times and scene name for live texts (ADR-0129 decision 11).
    text_live: LiveInputs,
    /// The on-air set the worker was last given.
    text_on_air: BTreeSet<SourceId>,
    /// Requests of texts that entered the on-air set, not yet uploaded.
    text_entering: Vec<(SourceId, u64)>,
    /// Render ticks run when a host started waiting for entering texts.
    text_wait: Option<u64>,
    /// Scene changes that went ahead with a text not yet uploaded (`text_late`).
    text_late: u64,
    /// Pressed shortcuts for `keys` text sources (ADR-0266).
    keys: keys::KeysFeed,
}

/// Whether a scene change a host holds back for its texts may go ahead
/// ([`Studio::text_due`], ADR-0129 decision 7).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextDue {
    /// Every entering text has its picture uploaded.
    Ready,
    /// Two render ticks passed first: the change goes ahead, counted in `text_late`.
    Late,
    /// Wait for the next service.
    Wait,
}

/// What `text.timer` does to a countdown or stopwatch (ADR-0129 decision 11).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimerAction {
    /// Runs it from its value; a countdown that reached zero starts over.
    Start,
    /// Stops it at its value.
    Pause,
    /// Back to zero, stopped.
    Reset,
}

/// Why [`Studio::text_timer`] refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimerRefused {
    /// No such source.
    NotFound,
    /// The source is not a countdown by duration or a stopwatch.
    NotATimer,
}

/// A countdown's or stopwatch's run state, as saved and carried across a restart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextTimer {
    /// The text source.
    pub source: SourceId,
    /// `Countdown` or `Stopwatch`.
    pub kind: TextKind,
    /// It runs.
    pub running: bool,
    /// Its value: time counted (a countdown's is the time gone, not the time left).
    pub value: Duration,
}

/// The answer of [`Studio::text_fonts`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TextFonts {
    /// The installed families, sorted.
    Ready(Arc<Vec<String>>),
    /// The first list is being read; ask again shortly.
    NotReady,
    /// No text renderer is registered.
    Unavailable,
}

/// Render ticks a scene change waits for its texts at most.
pub const TEXT_WAIT_TICKS: u64 = 2;

impl fmt::Debug for Studio {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Studio")
            .field("settings", &self.settings)
            .field("sources", &self.sources())
            .field("outputs", &self.outputs())
            .field("failure", &self.failure)
            .finish_non_exhaustive()
    }
}

/// Whether a start-time problem stops the studio: `strict` (a recording that must show
/// every source of its scene) or never.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Strictness {
    /// Problems and instantiation errors are reported; the studio runs without them.
    Lenient,
    /// A problem that leaves out a source of the program scene, or a source that cannot
    /// be instantiated, fails the start before anything opens.
    Strict,
}

impl Studio {
    /// Applies an edited collection while the studio runs: new sources are opened and
    /// shown, removed ones closed, layout and order changes reach the compositor, and the
    /// mixer gets a strip per audio input. A source whose settings changed is closed
    /// before its replacement opens (an exclusive camera). The canvas's size and rate
    /// cannot change (`NotBound`).
    pub fn update(
        &mut self,
        collection: &SceneCollection,
        sources: &SourceTypes,
    ) -> Result<Updated, RecordError> {
        self.update_with(collection, sources, None)
    }

    /// [`Studio::update`] for a collection whose program scenes show the same picture
    /// under other scene ids (ADR-0151 follow-up): the desktop app's held program copy
    /// (ADR-0063) taken or given back. A program scene that changes in this update
    /// starts no transition and no glide, as if it had not changed; everything else
    /// is updated as usual.
    pub fn update_same_picture(
        &mut self,
        collection: &SceneCollection,
        sources: &SourceTypes,
    ) -> Result<Updated, RecordError> {
        self.same_picture = true;
        let updated = self.update_with(collection, sources, None);
        self.same_picture = false;
        updated
    }

    /// Starts running a further canvas while the studio runs (ADR-0093 decision 1,
    /// Standby to Active): the same checks as [`Studio::start`], then an
    /// [`Studio::update`] that adds its compositor and, with a preview description, its
    /// picture. Sources the canvas shows open as in any update; sources already open are
    /// shared. Fails with `TooManyCanvases`, `UnknownCanvas`, `NoProgram` or
    /// `CanvasRate` before anything changes.
    pub fn activate_canvas(
        &mut self,
        collection: &SceneCollection,
        sources: &SourceTypes,
        extra: ExtraCanvas,
    ) -> Result<Updated, RecordError> {
        if extra.canvas == self.settings.canvas
            || self
                .canvases
                .extras
                .iter()
                .any(|e| e.canvas == extra.canvas)
        {
            return Err(RecordError::DuplicateCanvas(extra.canvas));
        }
        if self.canvases.extras.len() + 2 > MAX_CANVASES {
            return Err(RecordError::TooManyCanvases);
        }
        self.update_with(collection, sources, Some(extra))
    }

    /// Stops running a further canvas (Active to Standby): its compositor and picture
    /// leave the engine after the apply, and nothing of it is scheduled any more. The
    /// canvas stays in the collection. Fails with `CanvasBusy` while an output takes
    /// it (stop that first) and `UnknownCanvas` when it does not run.
    pub fn deactivate_canvas(
        &mut self,
        collection: &SceneCollection,
        sources: &SourceTypes,
        canvas: CanvasId,
    ) -> Result<Updated, RecordError> {
        let Some(at) = self.canvases.extras.iter().position(|e| e.canvas == canvas) else {
            return Err(RecordError::UnknownCanvas(canvas));
        };
        if self
            .encoders
            .chains
            .video
            .iter()
            .flatten()
            .any(|c| c.canvas == canvas)
        {
            return Err(RecordError::CanvasBusy(canvas));
        }
        // The checks of an update run before anything changes.
        let followed = with_followers(collection, &mut self.canvases.last_follow.clone());
        self.check_collection_shape(&followed)?;
        let run = self.canvases.extras.remove(at);
        self.settings.extra_canvases.retain(|e| e.canvas != canvas);
        self.canvases.last_follow.remove(&canvas);
        let mut leaving = vec![Added {
            node: run.view.compositor,
            partition: RENDER,
            gpu: true,
        }];
        self.essential.remove(&run.view.compositor);
        // Pictures added on the canvas leave with it (ADR-0125 decision 3: the owner
        // suspends what showed them).
        let added: Vec<NodeId> = self
            .canvases
            .pictures
            .iter()
            .filter(|p| p.canvas == Some(canvas))
            .map(|p| p.node)
            .collect();
        self.canvases.pictures.retain(|p| p.canvas != Some(canvas));
        for node in added {
            if self.graph.node(node).is_some() {
                let _ = self.graph.set_state(node, Lifecycle::Standby);
                let _ = self.graph.remove_node(node);
            }
            leaving.push(Added {
                node,
                partition: RENDER,
                gpu: true,
            });
        }
        if let Some((picture, _)) = run.view.picture {
            if self.graph.node(picture).is_some() {
                let _ = self.graph.set_state(picture, Lifecycle::Standby);
                let _ = self.graph.remove_node(picture);
            }
            self.essential.remove(&picture);
            leaving.push(Added {
                node: picture,
                partition: RENDER,
                gpu: true,
            });
        }
        let updated = self.update_with(collection, sources, None);
        for a in leaving {
            if !take(&mut self.engine, a) {
                self.pending_takes.push((a, None));
            }
        }
        updated
    }

    /// The program compositor of a running canvas.
    fn program_compositor(&self, canvas: CanvasId) -> Result<NodeId, RecordError> {
        if canvas == self.settings.canvas {
            return Ok(self.compositor);
        }
        self.canvases
            .extras
            .iter()
            .find(|e| e.canvas == canvas)
            .map(|e| e.view.compositor)
            .ok_or(RecordError::UnknownCanvas(canvas))
    }

    /// What an update needs of `collection` before anything changes: the main canvas and
    /// the running further canvases keep size and rate and have a program scene (without
    /// one the binder would retire the compositor that runs).
    fn check_collection_shape(&self, collection: &SceneCollection) -> Result<(), RecordError> {
        let canvas = collection
            .canvas(self.settings.canvas)
            .ok_or(RecordError::UnknownCanvas(self.settings.canvas))?;
        if (canvas.size.width, canvas.size.height) != self.size || canvas.frame_rate != self.fps {
            return Err(RecordError::NotBound("canvas of the same size and rate"));
        }
        if canvas.program.is_none() {
            return Err(RecordError::NoProgram(self.settings.canvas));
        }
        for extra in &self.canvases.extras {
            let other = collection
                .canvas(extra.canvas)
                .ok_or(RecordError::UnknownCanvas(extra.canvas))?;
            if (other.size.width, other.size.height) != extra.size || other.frame_rate != self.fps {
                return Err(RecordError::NotBound("canvas of the same size and rate"));
            }
            if other.program.is_none() {
                return Err(RecordError::NoProgram(extra.canvas));
            }
        }
        Ok(())
    }

    fn layer_snapshot(&self) -> BTreeMap<CanvasId, Vec<BoundLayer>> {
        let mut layers = BTreeMap::new();
        layers.insert(self.settings.canvas, self.bound.layers.clone());
        for extra in &self.canvases.extras {
            layers.insert(extra.canvas, extra.view.bound.layers.clone());
        }
        layers
    }

    /// The run key of every scrolling layer a list draws, and of every item a shown
    /// program or preview scene fades to 0 (ADR-0150 decision 5).
    fn scroll_keys(&self) -> BTreeSet<rbs_scene::ScrollKey> {
        let mut keys = BTreeSet::new();
        scroll::keys_of(&self.bound.layers, &mut keys);
        for extra in &self.canvases.extras {
            scroll::keys_of(&extra.view.bound.layers, &mut keys);
        }
        if let Some(sp) = &self.scene_preview {
            scroll::keys_of(&sp.bound.layers, &mut keys);
        }
        for run in self.hold_scenes.values() {
            run.scroll_keys_into(&mut keys);
        }
        self.transition_scroll_keys(&mut keys);
        // Items at opacity 0 are not in the lists; their runs go on (decision 5).
        let cued = self.cued_items();
        let canvases = std::iter::once(self.settings.canvas)
            .chain(self.canvases.extras.iter().map(|e| e.canvas));
        for canvas in canvases {
            let Some(c) = self.collection.canvas(canvas) else {
                continue;
            };
            let preview = if canvas == self.settings.canvas && self.scene_preview.is_some() {
                c.preview
            } else {
                None
            };
            for scene in [c.program, preview].into_iter().flatten() {
                if let Ok(found) = self.collection.scroll_keys_cued(canvas, scene, &cued) {
                    keys.extend(found);
                }
            }
        }
        keys
    }

    /// Sends each program compositor's layers, gliding a scene change that is still
    /// moving. The preview picture is not glided.
    fn send_program_layers(&mut self, plan: &rbs_graph::description::SchedulePlan) {
        self.keep_scroll_runs();
        let now = self.engine.clock().now();
        self.retire_show_motions(now);
        let program = self.bound.clone();
        let main_size = self.motion_canvas(self.settings.canvas);
        let main_groups = self.motion_group_boxes(self.settings.canvas);
        let main = match self.transition_layers(self.settings.canvas, plan, &program) {
            Some(layers) => layers,
            None => with_show_motions(
                paint_layers(
                    &self.bound,
                    plan,
                    self.glide.as_ref(),
                    now,
                    self.settings.canvas,
                    (&self.scroll_runs, &self.group_runs),
                ),
                &self.bound,
                (&self.motions, &main_groups),
                main_size,
                now,
            ),
        };
        let views: Vec<(CanvasId, BoundCompositor)> = self
            .canvases
            .extras
            .iter()
            .map(|extra| (extra.canvas, extra.view.bound.clone()))
            .collect();
        let mut extras = Vec::with_capacity(views.len());
        for (canvas, bound) in views {
            let groups = self.motion_group_boxes(canvas);
            let layers = match self.transition_layers(canvas, plan, &bound) {
                Some(layers) => layers,
                None => with_show_motions(
                    paint_layers(
                        &bound,
                        plan,
                        self.glide.as_ref(),
                        now,
                        canvas,
                        (&self.scroll_runs, &self.group_runs),
                    ),
                    &bound,
                    (&self.motions, &groups),
                    self.motion_canvas(canvas),
                    now,
                ),
            };
            extras.push((canvas, layers));
        }
        self.layers.send_list(main, &self.gpu);
        let runs = (&self.scroll_runs, &self.group_runs);
        let motions = (&self.motions, &main_groups);
        let list = |b: &BoundCompositor| {
            let list = group_scroll::node_list(b, plan, runs.0, runs.1);
            with_show_motions(list, b, motions, main_size, now)
        };
        if let Some(preview) = &mut self.scene_preview {
            preview.layers.send_list(list(&preview.bound), &self.gpu);
        }
        for run in self.hold_scenes.values_mut() {
            if let Some(view) = run.view_mut() {
                view.layers.send_list(list(&view.bound), &self.gpu);
            }
        }
        for (canvas, layers) in extras {
            if let Some(extra) = self
                .canvases
                .extras
                .iter_mut()
                .find(|extra| extra.canvas == canvas)
            {
                extra.view.layers.send_list(layers, &self.gpu);
            }
        }
    }

    fn update_with(
        &mut self,
        collection: &SceneCollection,
        sources: &SourceTypes,
        add: Option<ExtraCanvas>,
    ) -> Result<Updated, RecordError> {
        let mut next_follow = self.canvases.last_follow.clone();
        let followed = with_followers(collection, &mut next_follow);
        let collection = &followed;
        // A new program or preview scene ends a rehearsal at once (ADR-0135 decision 13).
        let mut old_layers = self.layer_snapshot();
        // The same picture under another id: the "old" program is the new one, so no
        // change is noted (`update_same_picture`).
        let was = if self.same_picture {
            collection
        } else {
            &self.collection
        };
        let old_main = program_scene(was, self.settings.canvas);
        let old_extra: BTreeMap<CanvasId, Option<SceneId>> = self
            .canvases
            .extras
            .iter()
            .map(|extra| (extra.canvas, program_scene(was, extra.canvas)))
            .collect();
        self.check_collection_shape(collection)?;
        let fps = self.fps;
        let new = match add {
            Some(extra) => {
                let other = collection
                    .canvas(extra.canvas)
                    .ok_or(RecordError::UnknownCanvas(extra.canvas))?;
                if other.program.is_none() {
                    return Err(RecordError::NoProgram(extra.canvas));
                }
                if other.frame_rate != fps {
                    return Err(RecordError::CanvasRate(extra.canvas));
                }
                Some((extra, (other.size.width, other.size.height)))
            }
            None => None,
        };
        self.canvases.last_follow = next_follow;
        self.end_rehearsal_for(collection);
        self.check_hold_scenes_in(collection);
        self.end_show_motions_on_scene_change(collection, old_main, &old_extra, &mut old_layers);
        let effective = self.effective_transition(collection);
        self.note_transitions(collection, &effective, old_main, &old_extra, &old_layers);
        self.drop_gone_stinger(collection);
        self.manual_take = false;
        self.note_eye_changes(collection);
        let report = self.sync_cued(collection).map_err(RecordError::Bind)?;
        // A canvas that cannot be attached leaves the studio as it was, but the sync
        // already ran: the update goes on so the sources it created get their entries,
        // and the error is returned after it.
        let mut attach_error = None;
        if let Some((extra, size)) = new {
            let attached = report
                .compositors
                .get(&(extra.canvas, Role::Program))
                .cloned()
                .ok_or(RecordError::NotBound("program compositor"))
                .and_then(|bound| {
                    attach_compositor(
                        &mut self.engine,
                        &mut self.graph,
                        bound,
                        size,
                        extra.preview,
                    )
                });
            match attached {
                Ok(view) => {
                    self.essential
                        .insert(view.compositor, "compositor of a further canvas");
                    if let Some((picture, _)) = &view.picture {
                        self.essential
                            .insert(*picture, "preview of a further canvas");
                    }
                    self.settings.extra_canvases.push(extra);
                    self.canvases.extras.push(ExtraRun {
                        canvas: extra.canvas,
                        size,
                        view,
                    });
                }
                Err(e) => attach_error = Some(e),
            }
        }
        self.note_added_media(collection);
        self.collection = Cow::clone(collection).into_owned();
        self.note_scene_change(collection, &effective, old_main, &old_extra, old_layers);
        self.mix = mix_of(collection, self.settings.canvas);
        self.refresh_buses(collection);
        // Separate tracks and source pictures follow a source whose node the sync
        // replaced.
        self.relink_iso_video();
        self.relink_source_pictures();
        let (failed, problems) = self.reconcile(sources, Some(report), Strictness::Lenient)?;
        self.refresh_regions();
        self.refresh_cursor_placement();
        self.refresh_glide_duration();
        if let Some(e) = attach_error {
            return Err(e);
        }
        Ok(Updated { problems, failed })
    }

    /// Starts or ends the preview scene's compositor and picture as the binder bound
    /// or retired the canvas's preview compositor (studio mode, ADR-0061). With a
    /// preview description, a new one is adopted on [`RENDER`] with a [`PreviewNode`] of
    /// its own; a retired one's nodes leave the graph and go to `leaving`, to be taken
    /// back after the apply. Neither is essential.
    fn sync_scene_preview(
        &mut self,
        report: &BindReport,
        leaving: &mut Vec<Added>,
    ) -> Result<(), RecordError> {
        let gpu = |node| Added {
            node,
            partition: RENDER,
            gpu: true,
        };
        if let Some(sp) = &self.scene_preview
            && report.retired_compositors.contains(&sp.compositor)
        {
            if let Some(sp) = self.scene_preview.take() {
                leaving.push(gpu(sp.compositor));
                let (picture, _) = sp.picture;
                if self.graph.node(picture).is_some() {
                    let _ = self.graph.set_state(picture, Lifecycle::Standby);
                    let _ = self.graph.remove_node(picture);
                }
                leaving.push(gpu(picture));
            }
        }
        // Only for a UI: without a picture the compositor has no consumer and the
        // plan leaves it and the preview-only sources out (ADR-0061 decision 2).
        let Some(desc) = self
            .settings
            .preview
            .filter(|_| self.settings.scene_preview)
        else {
            return Ok(());
        };
        let Some(bound) = report
            .compositors
            .get(&(self.settings.canvas, Role::Preview))
        else {
            return Ok(());
        };
        if let Some(sp) = &mut self.scene_preview {
            sp.bound = bound.clone();
            return Ok(());
        }
        let (width, height) = self.size;
        let (compositor, layers) = CompositorPort::of_new(CompositorNode::new(
            CanvasDesc { width, height },
            MAX_LAYERS as u32,
            Vec::new(),
        ));
        self.engine
            .adopt::<GpuRuntime>(RENDER, bound.node, compositor.into_node())?;
        let node = PreviewNode::new(desc);
        let stats = node.stats();
        let id = add_active(
            &mut self.graph,
            Node::<GpuRuntime>::descriptor(&node),
            RENDER,
        )?;
        self.graph.connect(bound.node, "canvas", id, "canvas")?;
        self.engine
            .adopt::<GpuRuntime>(RENDER, id, Box::new(node))?;
        self.scene_preview = Some(ScenePreview {
            compositor: bound.node,
            layers,
            bound: bound.clone(),
            picture: (id, stats),
        });
        Ok(())
    }

    /// Volume and mute only (ADR-0059, ADR-0081): takes the sources' `audio` (with the
    /// program scene's own levels over them, ADR-0091) and the canvas's master from
    /// `collection` and sends the mixer the strips it already has
    /// at the new levels and the new master gain, without binding
    /// or applying the graph, so a fader drag stays cheap. The mixer ramps to them.
    /// Every other change goes through [`Studio::update`], which also sends the levels.
    /// Returns false if the studio has no mixer.
    pub fn set_mix(&mut self, collection: &SceneCollection) -> bool {
        self.mix = mix_of(collection, self.settings.canvas);
        self.refresh_buses(collection);
        self.set_hold_mix(collection);
        self.apply_bus_sinks();
        self.send_mix()
    }

    /// Sends the mixer the strips it has at the levels of `self.mix`, shaped by a
    /// running transition (ADR-0128 decision 10). False without a mixer.
    fn send_mix(&mut self) -> bool {
        for strip in &mut self.strips {
            if let Some(audio) = self.mix.get(&strip.source) {
                strip.audio = *audio;
            }
            strip.ramp = None;
        }
        if let Some(shape) = self.transition_mix() {
            shape.apply(&mut self.strips);
        }
        let Some(mixer) = &mut self.mixer else {
            return false;
        };
        let _ = mixer.params.send(mixer_params(
            &self.strips,
            &mixer.master,
            &self.buses,
            &self.solo,
            self.meters_on,
        ));
        let meters = self.buses.out_meters(&mixer.master, self.meters_on);
        mixer.outs.send_meters(meters);
        true
    }

    /// True while a source waits for the instance it replaces to close (its partition's
    /// swap was still in flight). [`Studio::service`] takes such instances back; once
    /// this is false, an `update` with the same collection opens the waiting sources.
    pub fn waiting(&self) -> bool {
        self.pending_takes.iter().any(|(_, s)| s.is_some())
    }

    /// Binder problems of the last start or update.
    pub fn problems(&self) -> &[BindProblem] {
        &self.problems
    }

    /// The settings the studio runs with.
    pub fn settings(&self) -> &StudioSettings {
        &self.settings
    }

    /// The engine (its clock is the master clock).
    pub fn engine(&self) -> &Engine {
        &self.engine
    }

    /// Sets the sync offset of an audio source in ns: positive delays it, negative
    /// advances it, 0 removes it (ADR-0037). It is kept per source, so it also applies
    /// when the source opens later or is rebound after a settings change. A running
    /// input takes it on its next block: a change below 5 ms slews, a larger one
    /// resyncs once. Returns true if a running input of that source got it.
    pub fn set_audio_offset(&mut self, source: SourceId, offset_ns: i64) -> bool {
        self.sync_measure_offset_set(source, offset_ns);
        if offset_ns == 0 {
            self.settings.audio_offsets.remove(&source);
        } else {
            self.settings.audio_offsets.insert(source, offset_ns);
        }
        // The input gets the stored offset minus its filters' latency (ADR-0130).
        let scheduled: BTreeSet<NodeId> = self
            .filters
            .iter()
            .filter(|f| f.scheduled)
            .map(|f| f.node)
            .collect();
        self.apply_input_offsets(&scheduled);
        self.entries
            .iter()
            .filter(|e| e.source == source)
            .any(|e| e.instance.as_ref().is_some_and(|i| i.offset.is_some()))
    }

    /// Sends `values` to a running filter without changing the collection (a slider
    /// drag; ADR-0062 decision 3). The next [`Studio::update`] sends the collection's
    /// values again. Returns true if a running instance got them.
    pub fn preview_filter(&mut self, filter: FilterId, values: Values) -> bool {
        match self
            .filters
            .iter_mut()
            .find(|f| f.filter == filter)
            .and_then(|f| f.instance.as_mut())
        {
            Some(instance) => {
                instance.sender().send(values);
                true
            }
            None => self.preview_bus_filter(filter, values),
        }
    }

    /// The user's "reload" of a source (ADR-0077): forgets its failure record so the
    /// engine prepares its node again at its next service, for a window that opened
    /// again or a device that came back. Returns whether the source had a failure
    /// record; a healthy source is left running. A forgotten record leaves no
    /// `Restarted` event, so the source's failure is cleared here, as for a browser
    /// page; a failed prepare sets it again (ADR-0264).
    pub fn reload_source(&mut self, source: SourceId) -> bool {
        let Some(e) = self.entries.iter_mut().find(|e| e.source == source) else {
            return false;
        };
        let retried = self.engine.retry(e.state.node);
        if retried {
            e.state.failed = None;
            e.state.fault = None;
        }
        retried
    }

    /// Runs the background pages after a slot grant, before the apply (ADR-0149
    /// decision 5): each browser control learns whether a shown scene draws its page
    /// and whether it is a background page. A background page with a slot is started
    /// hidden by its control handle; one without a slot is stopped (`browser_cap`); a
    /// page that stopped being one and that nothing shows is stopped. The picture
    /// node of a shown page is prepared by the engine as before. Control path.
    fn drive_background_pages(&self) {
        for (id, control) in &self.browser_controls {
            let level = self.binder.level_of(*id).0;
            let shown = level >= Level::Shown || self.shown_by.contains(id);
            let background = self.browser_background.contains(id);
            let was_background = control.background();
            control.set_background(background);
            control.set_shown(shown);
            if background {
                if self.browser_budget.holds(*id) {
                    // A refusal shows on the source; the next grant tries again.
                    let _ = control.start();
                } else if control.helper_running() {
                    control.stop_background(true);
                }
            } else if was_background && !shown && control.helper_running() {
                control.stop_background(false);
            }
        }
    }

    /// Sends a control message to the running page of browser source `source`
    /// (`browser.reload`, `browser.run_script`, live page options, input; ADR-0132
    /// decision 8, ADR-0149). False when the source has no running page. Control path,
    /// never waits on the page.
    pub fn browser_control(&self, source: SourceId, message: &rbs_sources::BrowserMessage) -> bool {
        self.browser_controls
            .get(&source)
            .is_some_and(|control| control.send(message))
    }

    /// Latest worker status of an Active NDI source (ADR-0229 decision 12).
    pub fn ndi_status(&self, source: SourceId) -> Option<rbs_sources::ndi::NdiWorkerStatus> {
        self.ndi_controls.get(&source).map(|c| c.status())
    }

    /// Updates whether an Active NDI source is shown (drives `PICTURE_REST_AFTER`, ADR-0229 decision 8).
    pub fn set_ndi_shown(&self, source: SourceId, shown: bool) {
        if let Some(control) = self.ndi_controls.get(&source) {
            control.set_shown(shown);
        }
    }

    /// Applies live NDI `latency` (ms) and `sound` settings in place (ADR-0229 decision 4).
    pub fn apply_ndi_live(&self, source: SourceId, latency_ms: u32, sound: bool) {
        if let Some(control) = self.ndi_controls.get(&source) {
            control.apply_live(latency_ms, sound);
        }
    }

    /// The browser engine add-on was installed or removed (ADR-0145 decision 8):
    /// slots are granted again and every browser source that stopped for want of the
    /// engine is prepared again at the next apply, with no restart. Returns how many
    /// were. The caller applies.
    pub fn browser_engine_changed(&mut self) -> usize {
        self.browser_budget.grant(&browser_claims(
            &self.collection,
            &self.shown_by,
            &self.browser_background,
        ));
        self.drive_background_pages();
        // Every browser source that is not running: one that waited for the engine
        // failed for good, and retrying a node without a failure does nothing.
        let waiting: Vec<NodeId> = self
            .entries
            .iter()
            .filter(|e| {
                e.state.failed.is_some()
                    && self
                        .browser_controls
                        .get(&e.source)
                        .is_some_and(|c| !c.helper_running())
            })
            .map(|e| e.state.node)
            .collect();
        let mut retried = 0;
        for node in waiting {
            if self.engine.retry(node) {
                retried += 1;
                // A failed prepare at the next apply sets it again; a start leaves no
                // event to clear it by.
                if let Some(e) = self.entries.iter_mut().find(|e| e.state.node == node) {
                    e.state.failed = None;
                    e.state.fault = None;
                }
            }
        }
        retried
    }

    /// Sends the collection's values to a running filter again (a cancelled drag).
    pub fn restore_filter(&mut self, filter: FilterId) -> bool {
        let Some(values) =
            filter_of(&self.collection, filter).map(|(kind, s)| kind.values_lenient(&s).0)
        else {
            return false;
        };
        self.preview_filter(filter, values)
    }

    /// Stored filter settings adjusted to run them, from the last start or update.
    pub fn filter_problems(&self) -> &[FilterSettingsAdjusted] {
        &self.filter_problems
    }

    /// Statistics of a running filter (its warm size and resizes).
    pub fn filter_stats(&self, filter: FilterId) -> Option<&Arc<FilterStats>> {
        let f = self.filters.iter().find(|f| f.filter == filter)?;
        match f.instance.as_ref()? {
            FilterInstance::Video(_, stats, _) => Some(stats),
            FilterInstance::Audio { .. } => None,
        }
    }

    /// The live meter of a running audio filter that has one (a noise gate's input
    /// level and gain reduction, ADR-0082); read it only while an editor shows it.
    pub fn audio_filter_meter(&self, filter: FilterId) -> Option<&Arc<FilterMeter>> {
        let Some(f) = self.filters.iter().find(|f| f.filter == filter) else {
            return self.bus_filter_meter(filter);
        };
        match f.instance.as_ref()? {
            FilterInstance::Audio { meter, .. } => meter.as_ref(),
            FilterInstance::Video(..) => None,
        }
    }

    /// Text sources' stored settings that were adjusted to run them, as of the last
    /// start or update.
    pub fn source_adjusted(&self) -> &[SourceSettingsAdjusted] {
        &self.source_adjusted
    }

    /// Blocks an audio filter dropped because they were not in the graph's format.
    pub fn audio_filter_invalid_inputs(&self, filter: FilterId) -> Option<u64> {
        let Some(f) = self.filters.iter().find(|f| f.filter == filter) else {
            return self.bus_filter_invalid_inputs(filter);
        };
        match f.instance.as_ref()? {
            FilterInstance::Audio { stats, .. } => Some(stats.invalid_inputs()),
            FilterInstance::Video(..) => None,
        }
    }

    /// Width and height in pixels of the picture a video source delivers now (its
    /// capture node's report, ADR-0058); `None` for an audio source, a source that is
    /// not running, or before its capture opened.
    pub fn picture_size(&self, source: SourceId) -> Option<(u32, u32)> {
        let entry = self.entries.iter().find(|e| e.source == source)?;
        match &entry.instance.as_ref()?.watch {
            Watch::Video(stats) => stats.picture_size(),
            Watch::Text(stats) => stats.picture_size(),
            Watch::Sized { size } => Some(*size),
            Watch::Media(stats) => stats.picture_size(),
            Watch::Audio(_, _) | Watch::Sound(_) => None,
        }
    }

    /// The level meter of a source's mixer strip.
    pub fn meter(&self, source: SourceId) -> Option<&Arc<LevelMeter>> {
        self.meters.get(&source)
    }

    /// The mixer's master meter.
    pub fn master_meter(&self) -> Option<&Arc<LevelMeter>> {
        self.mixer.as_ref().map(|m| &m.master)
    }

    /// Mixer inputs that had no strip or an invalid block (both should stay 0), the
    /// program mixer's and those of the hold mixers now running.
    pub fn mixer_anomalies(&self) -> u64 {
        self.mixer
            .as_ref()
            .map_or(0, |m| m.stats.invalid_inputs() + m.stats.unknown_inputs())
            + self.hold_mixer_anomalies()
    }

    /// The name of a node: a source name or a role such as `"video encoder"`.
    pub fn node_name(&self, node: NodeId) -> Option<&str> {
        self.essential
            .get(&node)
            .copied()
            .or_else(|| self.output_role(node))
            .or_else(|| {
                self.entries
                    .iter()
                    .find(|e| e.state.node == node)
                    .map(|e| e.state.name.as_str())
            })
    }

    /// Binds `collection`, dropping cues whose item is gone or whose eye is open, and
    /// passing the remaining cue into flatten and the temporal Active set (ADR-0105).
    /// An empty map calls [`SceneBinder::sync`] with the empty default.
    fn sync_cued(
        &mut self,
        collection: &SceneCollection,
    ) -> Result<BindReport, rbs_scene::binder::BindError> {
        self.cues
            .retain(|id| collection.item(id).is_some_and(|(_, item)| !item.visible));
        self.sync_show_motions();
        let hold = self.hold_requests();
        let outgoing = self.outgoing_scenes();
        if self.cues.is_empty()
            && self.held_cues.as_ref().is_none_or(HeldShowCues::is_empty)
            && hold.is_empty()
            && outgoing.is_empty()
            && self.shown_by.is_empty()
        {
            return self.binder.sync(collection, &mut self.graph);
        }
        let items = self.cued_items();
        let mut sources = if outgoing.values().any(|scene| scene.program_cues.is_some()) {
            BTreeSet::new()
        } else {
            collection.cued_drawn_sources(&items)
        };
        // An open Interact window raises its page to Shown (ADR-0152 decision 2).
        sources.extend(
            self.shown_by
                .iter()
                .filter(|id| collection.source(**id).is_some())
                .copied(),
        );
        self.binder.sync_transition(
            collection,
            &mut self.graph,
            &items,
            &sources,
            &hold,
            &outgoing,
        )
    }

    /// The playback handle of a media source that has an instance: play, pause,
    /// seek and restart (ADR-0108 decision 10).
    pub fn media_control(&self, source: SourceId) -> Option<&crate::MediaControl> {
        self.media_controls.get(&source)
    }

    /// Every media instance's playback handle, by source id.
    pub fn media_controls(&self) -> impl Iterator<Item = (SourceId, &crate::MediaControl)> {
        self.media_controls.iter().map(|(id, c)| (*id, c))
    }
}
