//! The recording: graph assembly, start, progress and finish.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use rbs_audio::{AudioGraphConfig, LevelMeter};
use rbs_codec::{
    AudioEncoderConfig, AudioEncoderFactory, EncoderPreset, KeyframeInterval, RateControl,
    VideoEncoderFactory,
};
use rbs_core::lifecycle::Lifecycle;
use rbs_core::media::{AudioFormat, CodecId, ColorSpace, ContainerId};
use rbs_core::registry::{AdapterId, Registry};
use rbs_engine::{Engine, EngineError, Serviced};
use rbs_gpu::{GpuContext, YuvFormat};
use rbs_graph::description::{GraphDescription, GraphError, NodeId, PartitionId};
use rbs_graph::node::NodeDescriptor;
use rbs_graph::runtime::RuntimeEvent;
use rbs_mux::MuxerFactory;
use rbs_scene::SceneCollection;
use rbs_scene::binder::{BindError, BindProblem};
use rbs_scene::model::{CanvasId, SourceId};
use rbs_sources::{SourceError, SourceTypes};
use rbs_transport::{ReconnectPolicy, Secret, TransportFactory, TransportInput};

use crate::select::Chosen;
use crate::studio::{
    Chains, OutputId, OutputSettings, Prepared, Strictness, Studio, StudioSettings,
    VirtualCameraSettings, VirtualCameraState,
};

/// The render partition: capture sources, the compositor and the video export. The
/// scene binder places video sources here, so it is not configurable.
pub const RENDER: PartitionId = PartitionId::RENDER;
/// Default audio partition: audio inputs and the mixer, at block cadence.
pub const AUDIO: PartitionId = PartitionId(1);
/// Default video encoder partition, a quarter frame after the render tick.
pub const VIDEO_ENCODER: PartitionId = PartitionId(2);
/// Default audio encoder partition, one tick per queued block.
pub const AUDIO_ENCODER: PartitionId = PartitionId(3);
/// Default output partition (muxer and transport).
pub const OUTPUT: PartitionId = PartitionId(4);
/// Default video encoder partition of a studio's second output slot (ADR-0047).
pub const VIDEO_ENCODER_2: PartitionId = PartitionId(5);
/// Default audio encoder partition of a studio's second output slot.
pub const AUDIO_ENCODER_2: PartitionId = PartitionId(6);
/// Default output partition of a studio's second output slot.
pub const OUTPUT_2: PartitionId = PartitionId(7);
/// Former video encoder partition of the replay buffer (ADR-0088); unused since the
/// buffer's encoders are encoder chains (decision 2), kept so numbers do not move.
pub const REPLAY_VIDEO_ENCODER: PartitionId = PartitionId(8);
/// Former audio encoder partition of the replay buffer; unused, as above.
pub const REPLAY_AUDIO_ENCODER: PartitionId = PartitionId(9);
/// Default partition of the replay buffer's ring node.
pub const REPLAY_RING: PartitionId = PartitionId(10);

/// Default video encoder partition of a studio's third output slot (a second canvas,
/// ADR-0093 decision 6).
pub const VIDEO_ENCODER_3: PartitionId = PartitionId(11);
/// Default audio encoder partition of the third output slot.
pub const AUDIO_ENCODER_3: PartitionId = PartitionId(12);
/// Default output partition of the third output slot.
pub const OUTPUT_3: PartitionId = PartitionId(13);
/// Default video encoder partition of the fourth output slot.
pub const VIDEO_ENCODER_4: PartitionId = PartitionId(14);
/// Default audio encoder partition of the fourth output slot.
pub const AUDIO_ENCODER_4: PartitionId = PartitionId(15);
/// Default output partition of the fourth output slot.
pub const OUTPUT_4: PartitionId = PartitionId(16);
/// Audio encoders of separate source files (ADR-0086). One worker runs every audio
/// file of the set, so a slow encoder delays those files and not the master.
pub const ISO_AUDIO_ENCODER: PartitionId = PartitionId(17);
/// Mux and transport of separate source files. One worker runs every file of the set.
pub const ISO_OUTPUT: PartitionId = PartitionId(18);
/// The video encoder partitions of separate source files (ADR-0086 decision 9,
/// ADR-0119 decision 5), partitions 19 to 34, never the master's. Files encoded on
/// the master's engine take turns on the first two; the rest are for encoders that do
/// not share that engine (ADR-0119 steps (c) and (d)). A partition has a worker only
/// while a file on it is open.
pub const ISO_VIDEO_ENCODERS: [PartitionId; crate::iso::MAX_ISO_VIDEO] = iso_video_encoders();

/// Output partitions of output slots 4 and up (ADR-0127 decision 2): partitions 35
/// to 44. Slots 0 to 3 use [`OUTPUT`], [`OUTPUT_2`], [`OUTPUT_3`] and [`OUTPUT_4`]. A
/// partition has a worker only while an output on it runs.
pub const OUTPUT_POOL: [PartitionId; crate::MAX_OUTPUTS - 4] =
    pool::<{ crate::MAX_OUTPUTS - 4 }>(35);
/// Video encoder partitions of encoder chains 4 and up (ADR-0127 decision 2):
/// partitions 45 to 48. Chains 0 to 3 use [`VIDEO_ENCODER`] to [`VIDEO_ENCODER_4`].
pub const VIDEO_ENCODER_POOL: [PartitionId; crate::MAX_CHAINS - 4] =
    pool::<{ crate::MAX_CHAINS - 4 }>(35 + (crate::MAX_OUTPUTS - 4) as u32);
/// Audio encoder partitions of encoder chains 4 and up (ADR-0127 decision 2):
/// partitions 49 to 52. Chains 0 to 3 use [`AUDIO_ENCODER`] to [`AUDIO_ENCODER_4`].
pub const AUDIO_ENCODER_POOL: [PartitionId; crate::MAX_CHAINS - 4] =
    pool::<{ crate::MAX_CHAINS - 4 }>(
        35 + (crate::MAX_OUTPUTS - 4) as u32 + (crate::MAX_CHAINS - 4) as u32,
    );

const fn pool<const N: usize>(first: u32) -> [PartitionId; N] {
    let mut parts = [PartitionId(0); N];
    let mut i = 0;
    while i < N {
        parts[i] = PartitionId(first + i as u32);
        i += 1;
    }
    parts
}

const fn iso_video_encoders() -> [PartitionId; crate::iso::MAX_ISO_VIDEO] {
    let mut parts = [PartitionId(0); crate::iso::MAX_ISO_VIDEO];
    let mut i = 0;
    while i < parts.len() {
        parts[i] = PartitionId(19 + i as u32);
        i += 1;
    }
    parts
}

/// The ports a recording chooses adapters for.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Port {
    /// Video encoder.
    VideoEncoder,
    /// Audio encoder.
    AudioEncoder,
    /// Muxer.
    Muxer,
    /// Transport.
    Transport,
}

impl fmt::Display for Port {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Port::VideoEncoder => "video encoder",
            Port::AudioEncoder => "audio encoder",
            Port::Muxer => "muxer",
            Port::Transport => "transport",
        })
    }
}

/// The adapters a recording may use, each port's registry probed by the caller.
pub struct RecordAdapters {
    /// Capture and audio input adapters (source types).
    pub sources: SourceTypes,
    /// Video encoders.
    pub video_encoders: Registry<dyn VideoEncoderFactory>,
    /// Audio encoders.
    pub audio_encoders: Registry<dyn AudioEncoderFactory>,
    /// Muxers.
    pub muxers: Registry<dyn MuxerFactory>,
    /// Transports.
    pub transports: Registry<dyn TransportFactory>,
}

impl RecordAdapters {
    /// Empty registries; register adapters and probe each before
    /// [`Recording::start`].
    pub fn new() -> Self {
        Self {
            sources: SourceTypes::new(),
            video_encoders: Registry::new(),
            audio_encoders: Registry::new(),
            muxers: Registry::new(),
            transports: Registry::new(),
        }
    }

    /// Probes every registry. The desktop studio probes encoders later
    /// ([`RecordAdapters::probe_encoders`]).
    pub fn probe(&mut self) {
        self.probe_io();
        self.probe_encoders();
    }

    /// Probes sources, muxers and transports. Video and audio encoders stay unprobed.
    pub fn probe_io(&mut self) {
        self.sources.probe();
        self.muxers.probe_all();
        self.transports.probe_all();
    }

    /// Probes video and audio encoders and caches the result. A second call probes again.
    pub fn probe_encoders(&mut self) {
        self.video_encoders.probe_all();
        self.audio_encoders.probe_all();
    }

    /// The best muxer that writes `container` and lists `codec` (a `mux.codecs`
    /// pair such as `mov.png`), for a file the studio writes outside a recording
    /// (the cursor layer, ADR-0247 decision 9).
    pub fn muxer_with(&self, container: ContainerId, codec: &str) -> Option<Arc<dyn MuxerFactory>> {
        use rbs_core::capability::{Constraint, Requirement};
        let requirement = Requirement::new()
            .with(
                rbs_mux::caps::CONTAINER,
                Constraint::Includes(container.as_str().to_owned()),
            )
            .with(
                rbs_mux::caps::CODECS,
                Constraint::Includes(codec.to_owned()),
            );
        self.muxers.select(&requirement).best().map(Arc::clone)
    }
}

impl Default for RecordAdapters {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for RecordAdapters {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RecordAdapters")
            .field("sources", &self.sources)
            .finish_non_exhaustive()
    }
}

/// Video encoding of the recording: every encoder setting that changes the
/// recording's quality ([`rbs_codec::VideoEncoderConfig`]).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct VideoSettings {
    /// Codec.
    pub codec: CodecId,
    /// Rate control: CBR (padded with filler data or not), VBR or constant quality,
    /// with its bitrates or level.
    pub rate_control: RateControl,
    /// Keyframe interval.
    pub keyframe_interval: KeyframeInterval,
    /// Most B-frames between references; encoders that declare a lower
    /// `codec.video.b_frames.max` use fewer.
    pub max_b_frames: u32,
    /// Codec profile name (`high`, `main`, `main10`); `None` lets the encoder pick.
    pub profile: Option<String>,
    /// Speed versus quality.
    pub preset: EncoderPreset,
    /// The export's pixel format (NV12, or P010 for 10-bit).
    pub format: YuvFormat,
    /// Colour encoding of the export. [`ColorSpace::BT709_LIMITED`] is the default.
    pub color: ColorSpace,
    /// Raises only the darkest tones before a Rec. 709 encode. The tag stays `color`.
    /// Ignored unless `color` is [`ColorSpace::BT709_LIMITED`]. Off by default.
    pub open_shadows: bool,
}

impl Default for VideoSettings {
    /// H.264, CBR 12 Mbit/s (not padded), a keyframe every 2 s, no B-frames, the
    /// encoder's default profile, the balanced preset, NV12.
    fn default() -> Self {
        Self {
            codec: CodecId::H264,
            rate_control: RateControl::Cbr {
                bitrate_bps: 12_000_000,
            },
            keyframe_interval: KeyframeInterval::Duration(Duration::from_secs(2)),
            max_b_frames: 0,
            profile: None,
            preset: EncoderPreset::Balanced,
            format: YuvFormat::Nv12,
            color: ColorSpace::BT709_LIMITED,
            open_shadows: false,
        }
    }
}

/// Audio encoding of the recording.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioSettings {
    /// Codec.
    pub codec: CodecId,
    /// Bitrate in bit/s. PCM ignores it.
    pub bitrate_bps: u64,
    /// Sample width when `codec` is PCM (16, 24 or 32, and 32 is float) or FLAC
    /// (16 or 24). `None` is 16-bit. Other codecs are not given the option.
    pub bit_depth: Option<u16>,
}

impl AudioSettings {
    /// The encoder session for this mix. PCM and FLAC pass `bit_depth` when it is
    /// set. Other codecs are not given the option.
    pub(crate) fn encoder_config(&self, format: AudioFormat) -> AudioEncoderConfig {
        let mut config = AudioEncoderConfig::new(self.codec, format, self.bitrate_bps);
        if matches!(self.codec, CodecId::Pcm | CodecId::Flac)
            && let Some(bits) = self.bit_depth
        {
            config = config.with_adapter_option("bit_depth", bits.to_string());
        }
        config
    }
}

impl Default for AudioSettings {
    /// AAC at 160 kbit/s.
    fn default() -> Self {
        Self {
            codec: CodecId::Aac,
            bitrate_bps: 160_000,
            bit_depth: None,
        }
    }
}

/// The partitions a recording adds to the engine (render is always
/// [`PartitionId::RENDER`]). Each must be new to the engine.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Partitions {
    /// Audio inputs and the mixer.
    pub audio: PartitionId,
    /// The video encoder.
    pub video_encoder: PartitionId,
    /// The audio encoder.
    pub audio_encoder: PartitionId,
    /// The output.
    pub output: PartitionId,
    /// The second output slot of a studio (ADR-0047): its encoders, when they are not
    /// shared with the first output, and its output. The fields above are the first.
    pub second: OutputPartitions,
    /// The third and fourth output slots (ADR-0093 decision 6: two outputs per canvas,
    /// four in all). They get a worker only while something is scheduled on them.
    pub more: [OutputPartitions; 2],
    /// The replay buffer (ADR-0088): its ring node, on `output`. Its encoders are
    /// encoder chains, shared or its own (decision 2), so `video_encoder` and
    /// `audio_encoder` are unused. Workers start only while the buffer is armed
    /// (ADR-0013).
    pub replay: OutputPartitions,
    /// Output and encoder partitions past the four slots above (ADR-0127 decision 2):
    /// outputs and encoder chains are two pools, so several outputs that share one
    /// encoder do not each hold encoder partitions.
    pub pool: PartitionPool,
}

/// The partitions of outputs 4 and up and of encoder chains 4 and up (ADR-0127
/// decision 2). Each gets a worker only while something is scheduled on it.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PartitionPool {
    /// Output partitions (muxer and transport) of output slots 4 and up.
    pub outputs: [PartitionId; crate::MAX_OUTPUTS - 4],
    /// Video encoder partitions of encoder chains 4 and up.
    pub video_encoders: [PartitionId; crate::MAX_CHAINS - 4],
    /// Audio encoder partitions of encoder chains 4 and up.
    pub audio_encoders: [PartitionId; crate::MAX_CHAINS - 4],
}

impl Default for PartitionPool {
    /// [`OUTPUT_POOL`], [`VIDEO_ENCODER_POOL`] and [`AUDIO_ENCODER_POOL`].
    fn default() -> Self {
        Self {
            outputs: OUTPUT_POOL,
            video_encoders: VIDEO_ENCODER_POOL,
            audio_encoders: AUDIO_ENCODER_POOL,
        }
    }
}

impl Partitions {
    /// The partitions of output slot `slot` (0 to 3; the last for anything above).
    pub(crate) fn slot(&self, slot: usize) -> OutputPartitions {
        match slot {
            0 => OutputPartitions {
                video_encoder: self.video_encoder,
                audio_encoder: self.audio_encoder,
                output: self.output,
            },
            1 => self.second,
            2 => self.more[0],
            _ => self.more[1],
        }
    }

    /// The output partition of output slot `slot` (0 to [`MAX_OUTPUTS`](crate::MAX_OUTPUTS)
    /// - 1; the last for anything above).
    pub(crate) fn output_of(&self, slot: usize) -> PartitionId {
        match slot {
            0..4 => self.slot(slot).output,
            _ => self.pool.outputs[(slot - 4).min(self.pool.outputs.len() - 1)],
        }
    }

    /// The video encoder partition of encoder chain `chain` (0 to
    /// [`MAX_CHAINS`](crate::MAX_CHAINS) - 1; the last for anything above).
    pub(crate) fn video_encoder_of(&self, chain: usize) -> PartitionId {
        match chain {
            0..4 => self.slot(chain).video_encoder,
            _ => self.pool.video_encoders[(chain - 4).min(self.pool.video_encoders.len() - 1)],
        }
    }

    /// The audio encoder partition of encoder chain `chain`, as for the video one.
    pub(crate) fn audio_encoder_of(&self, chain: usize) -> PartitionId {
        match chain {
            0..4 => self.slot(chain).audio_encoder,
            _ => self.pool.audio_encoders[(chain - 4).min(self.pool.audio_encoders.len() - 1)],
        }
    }
}

impl Default for Partitions {
    fn default() -> Self {
        Self {
            audio: AUDIO,
            video_encoder: VIDEO_ENCODER,
            audio_encoder: AUDIO_ENCODER,
            output: OUTPUT,
            second: OutputPartitions::default(),
            more: [
                OutputPartitions {
                    video_encoder: VIDEO_ENCODER_3,
                    audio_encoder: AUDIO_ENCODER_3,
                    output: OUTPUT_3,
                },
                OutputPartitions {
                    video_encoder: VIDEO_ENCODER_4,
                    audio_encoder: AUDIO_ENCODER_4,
                    output: OUTPUT_4,
                },
            ],
            replay: OutputPartitions {
                video_encoder: REPLAY_VIDEO_ENCODER,
                audio_encoder: REPLAY_AUDIO_ENCODER,
                output: REPLAY_RING,
            },
            pool: PartitionPool::default(),
        }
    }
}

/// The partitions of one output slot: a video encoder, an audio encoder and an output.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutputPartitions {
    /// The video encoder (cadence, a quarter frame after render).
    pub video_encoder: PartitionId,
    /// The audio encoder (doorbell).
    pub audio_encoder: PartitionId,
    /// The output (muxer and transport).
    pub output: PartitionId,
}

impl Default for OutputPartitions {
    /// The second slot's defaults: [`VIDEO_ENCODER_2`], [`AUDIO_ENCODER_2`], [`OUTPUT_2`].
    fn default() -> Self {
        Self {
            video_encoder: VIDEO_ENCODER_2,
            audio_encoder: AUDIO_ENCODER_2,
            output: OUTPUT_2,
        }
    }
}

/// What to record or stream and where.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct RecordSettings {
    /// The canvas recorded (its program scene).
    pub canvas: CanvasId,
    /// Destination URL, for example `file:///C:/Videos/rec.mkv` or `rtmp://host/app`.
    /// Never holds the secret.
    pub url: String,
    /// What the transport takes: a container's chunks, or packets
    /// ([`OutputSettings::input`]).
    pub input: TransportInput,
    /// Stream key or stream id ([`OutputSettings::secret`]).
    pub secret: Option<Secret>,
    /// What the transport does when the connection drops.
    pub reconnect: ReconnectPolicy,
    /// Opaque transport options ([`OutputSettings::transport_options`]).
    pub transport_options: Vec<(String, String)>,
    /// Video encoding. `None` records audio only.
    pub video: Option<VideoSettings>,
    /// Audio encoding; `None` records video only.
    pub audio: Option<AudioSettings>,
    /// The audio graph's format, block size and latency.
    pub audio_graph: AudioGraphConfig,
    /// Partition ids.
    pub partitions: Partitions,
    /// Sync offset in ns of each audio source: positive delays it, negative advances
    /// it ([`StudioSettings::audio_offsets`]).
    pub audio_offsets: BTreeMap<SourceId, i64>,
}

impl RecordSettings {
    /// `canvas` to `url` in `container` with the default video and audio settings, no
    /// secret, no reconnect.
    pub fn new(canvas: CanvasId, url: impl Into<String>, container: ContainerId) -> Self {
        Self::from_output(canvas, OutputSettings::new(url, container))
    }

    /// `canvas` as encoded packets to `url` (RTMP), with the default video and audio
    /// settings, no secret, no reconnect.
    pub fn packets(canvas: CanvasId, url: impl Into<String>) -> Self {
        Self::from_output(canvas, OutputSettings::packets(url))
    }

    /// `canvas` written as `out` says.
    pub fn from_output(canvas: CanvasId, out: OutputSettings) -> Self {
        Self {
            canvas,
            url: out.url,
            input: out.input,
            secret: out.secret,
            reconnect: out.reconnect,
            transport_options: out.transport_options,
            video: out.video,
            audio: out.audio,
            audio_graph: AudioGraphConfig::default(),
            partitions: Partitions::default(),
            audio_offsets: BTreeMap::new(),
        }
    }

    /// The studio part: canvas, audio (when audio is recorded), graph, partitions and
    /// audio offsets, no preview.
    pub fn studio(&self) -> StudioSettings {
        let mut s = StudioSettings::new(self.canvas);
        s.audio = self.audio.is_some();
        s.audio_graph = self.audio_graph;
        s.partitions = self.partitions;
        s.audio_offsets = self.audio_offsets.clone();
        s
    }

    /// The output part: URL, transport input, secret, reconnect, options, video and
    /// audio encoding.
    pub fn output(&self) -> OutputSettings {
        OutputSettings {
            url: self.url.clone(),
            input: self.input,
            secret: self.secret.clone(),
            reconnect: self.reconnect,
            transport_options: self.transport_options.clone(),
            video: self.video.clone(),
            audio: self.audio.clone(),
            canvas: None,
            // RecordSettings does not store an output size. A recording started this
            // way encodes at its canvas. Studio outputs carry the size themselves.
            size: None,
            track_span: false,
            pausable: false,
            shared_pause: None,
            holdable: false,
            audio_bus: None,
            more_tracks: Vec::new(),
            own_chain: None,
            delay: None,
            adaptive_bitrate: false,
            reserved: None,
        }
    }
}

/// A node of the recording that did not start, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartFailure {
    /// The node's role (`"video encoder"`), or `"engine"` / a link.
    pub node: String,
    /// Why.
    pub reason: String,
}

/// Why a recording could not start.
#[non_exhaustive]
#[derive(Debug)]
pub enum RecordError {
    /// The collection has no canvas with this id.
    UnknownCanvas(CanvasId),
    /// The canvas has no program scene.
    NoProgram(CanvasId),
    /// A further canvas of the studio does not run at the main canvas's frame rate
    /// (ADR-0093 decision 2).
    CanvasRate(CanvasId),
    /// More canvases than [`MAX_CANVASES`](crate::MAX_CANVASES).
    TooManyCanvases,
    /// A further canvas listed twice, equal to the main canvas, or already running.
    DuplicateCanvas(CanvasId),
    /// An output still takes the canvas that was to stop running.
    CanvasBusy(CanvasId),
    /// The URL has no scheme.
    InvalidUrl(String),
    /// The binder refused the collection.
    Bind(BindError),
    /// The binder could not represent sources the recorded scene shows.
    Problems(Vec<BindProblem>),
    /// The canvas has no program compositor or mixer.
    NotBound(&'static str),
    /// A source could not be instantiated.
    Source {
        /// The source's name.
        name: String,
        /// Why.
        error: SourceError,
    },
    /// A source instance of a kind this crate does not know.
    UnsupportedSource(String),
    /// No adapter of a port could serve the recording: each one tried, and why not.
    NoAdapter {
        /// The port.
        port: Port,
        /// Adapters tried or rejected, with the reason.
        tried: Vec<(AdapterId, String)>,
    },
    /// The graph refused an edit (a bug in this crate).
    Graph(GraphError),
    /// The engine refused an edit (for example a partition id already in use).
    Engine(EngineError),
    /// Nodes the recording needs did not start; the engine was shut down. Shutdown
    /// errors are listed with node `"shutdown"`. ([`Studio::start_output`]: the
    /// output's nodes were removed and the studio runs on; errors of that removal are
    /// listed with node `"rollback"`.)
    Start(Vec<StartFailure>),
    /// The canvas feeds [`MAX_OUTPUTS_PER_CANVAS`](crate::MAX_OUTPUTS_PER_CANVAS) outputs
    /// already, or the studio runs [`MAX_OUTPUTS`](crate::MAX_OUTPUTS)
    /// ([`Studio::start_output`]).
    TooManyOutputs,
    /// The output needs an encoder chain of its own and the canvas runs
    /// [`MAX_CHAINS_PER_CANVAS`](crate::MAX_CHAINS_PER_CANVAS) video chains already, or
    /// the studio runs [`MAX_CHAINS`](crate::MAX_CHAINS) chains of that kind (ADR-0127
    /// decision 2). An output whose settings match a running chain shares it instead.
    NoEncoderSlot,
    /// A partition the new output needs still finishes a stopped output (its swap or
    /// drain is in flight); [`Studio::service`] completes it, then a start works.
    OutputFinishing,
    /// The replay buffer is armed already ([`Studio::arm_replay`]).
    ReplayArmed,
    /// The monitor output plays already ([`Studio::start_monitor`]).
    MonitorPlaying,
    /// This device send plays already ([`Studio::start_device_send`], ADR-0246).
    DeviceSendPlaying,
    /// An explicit output size is odd or outside 2..=7680 (ADR-0102). Nothing was
    /// started. An absent size is the canvas, including a side above 7680.
    OutputSize {
        /// The refused width.
        width: u32,
        /// The refused height.
        height: u32,
    },
    /// The output's `audio_bus` names no bus of the main canvas (ADR-0170 decision 9).
    /// Nothing was started; the output never falls back to `main`.
    UnknownBus(String),
    /// The output names the same bus for two of its tracks (ADR-0170 decision 3).
    RepeatedTrack(String),
    /// The output has more audio tracks than its destination carries (its muxer's
    /// `mux.audio_streams`, 1 for a transport that takes packets; ADR-0170 decision
    /// 7). Nothing was started.
    TracksUnsupported {
        /// Audio streams the destination carries.
        allowed: usize,
    },
    /// The output asked for neither video nor audio. Nothing was chosen.
    EmptyOutput,
    /// Separate audio files are already open ([`crate::Studio::start_iso_audio`]).
    IsoRunning,
    /// The separate-file plan refused the collection, or a marked source is not in
    /// the program mix (ADR-0086).
    Iso(crate::iso::IsoError),
    /// The output has a stream delay and its video encoder cannot make a keyframe on
    /// request, so a safe cut could not start cleanly (ADR-0250 decision 8). Nothing
    /// was started.
    DelayNeedsKeyframes,
    /// A sync offset measurement could not start (ADR-0126,
    /// [`crate::Studio::start_sync_measure`]).
    SyncMeasure(crate::SyncMeasureRefused),
}

impl fmt::Display for RecordError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RecordError::UnknownCanvas(id) => write!(f, "no canvas {id:?}"),
            RecordError::NoProgram(id) => write!(f, "canvas {id:?} has no program scene"),
            RecordError::CanvasRate(id) => {
                write!(
                    f,
                    "canvas {id:?} does not run at the main canvas's frame rate"
                )
            }
            RecordError::TooManyCanvases => write!(f, "too many canvases in the studio"),
            RecordError::DuplicateCanvas(id) => write!(f, "canvas {id:?} is already in the studio"),
            RecordError::CanvasBusy(id) => write!(f, "an output still takes canvas {id:?}"),
            RecordError::InvalidUrl(url) => write!(f, "not a URL: {url}"),
            RecordError::Bind(e) => write!(f, "binding the scene failed: {e}"),
            RecordError::Problems(p) => write!(f, "the scene cannot be bound: {p:?}"),
            RecordError::NotBound(what) => write!(f, "the canvas has no {what}"),
            RecordError::Source { name, error } => write!(f, "source {name}: {error}"),
            RecordError::UnsupportedSource(name) => {
                write!(f, "source {name}: unsupported instance kind")
            }
            RecordError::NoAdapter { port, tried } => {
                write!(f, "no {port} can serve the recording")?;
                for (id, why) in tried {
                    write!(f, "; {id}: {why}")?;
                }
                Ok(())
            }
            RecordError::Graph(e) => write!(f, "graph: {e}"),
            RecordError::Engine(e) => write!(f, "engine: {e}"),
            RecordError::OutputFinishing => {
                f.write_str("an output stopped just now is still finishing; try again")
            }
            RecordError::ReplayArmed => f.write_str("the replay buffer is armed already"),
            RecordError::MonitorPlaying => f.write_str("the monitor output plays already"),
            RecordError::DeviceSendPlaying => f.write_str("this device send plays already"),
            RecordError::OutputSize { width, height } => {
                write!(
                    f,
                    "output size {width}x{height} is not an even size from 2 to 7680"
                )
            }
            RecordError::UnknownBus(name) => write!(f, "no audio bus named {name:?}"),
            RecordError::RepeatedTrack(name) => {
                write!(f, "the audio bus {name:?} is named for two tracks")
            }
            RecordError::TracksUnsupported { allowed } => {
                let tracks = if *allowed == 1 { "track" } else { "tracks" };
                write!(f, "this format takes at most {allowed} audio {tracks}")
            }
            RecordError::EmptyOutput => f.write_str("the output has neither video nor audio"),
            RecordError::DelayNeedsKeyframes => f.write_str(
                "the stream delay needs a video encoder that makes a keyframe on request",
            ),
            RecordError::IsoRunning => f.write_str("separate audio files are already open"),
            RecordError::Iso(e) => write!(f, "separate files: {e}"),
            RecordError::SyncMeasure(e) => write!(f, "sync measurement: {e}"),
            RecordError::TooManyOutputs => write!(
                f,
                "this canvas already feeds the most outputs at once ({}); a studio runs at most {}",
                crate::MAX_OUTPUTS_PER_CANVAS,
                crate::MAX_OUTPUTS
            ),
            RecordError::NoEncoderSlot => write!(
                f,
                "no encoder is free for an output with its own encoding: a canvas runs at most \
                 {} encodings at once, a studio {}",
                crate::MAX_CHAINS_PER_CANVAS,
                crate::MAX_CHAINS
            ),
            RecordError::Start(nodes) => {
                write!(f, "the recording did not start")?;
                for n in nodes {
                    write!(f, "; {}: {}", n.node, n.reason)?;
                }
                Ok(())
            }
        }
    }
}

impl std::error::Error for RecordError {}

impl From<GraphError> for RecordError {
    fn from(e: GraphError) -> Self {
        RecordError::Graph(e)
    }
}

impl From<EngineError> for RecordError {
    fn from(e: EngineError) -> Self {
        RecordError::Engine(e)
    }
}

/// A recorded source as started.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceState {
    /// The collection source this node belongs to.
    pub source: SourceId,
    /// Its node in the graph.
    pub node: NodeId,
    /// The source's name.
    pub name: String,
    /// The adapter capturing it.
    pub adapter: AdapterId,
    /// The capture target or audio endpoint id.
    pub target: String,
    /// Why it is not running, while it is not (did not start, or failed and waits for
    /// a restart); cleared when it runs again.
    pub failed: Option<String>,
    /// The cause of that failure, when the adapter tells it (ADR-0077); `None` while the
    /// source runs or when the cause is unknown.
    pub fault: Option<rbs_core::fault::SourceFault>,
    /// While it is failed: the ADR-0024 back-off will prepare its node again by itself
    /// (the engine's fault record has a `retry_at`). False while it runs, and once it
    /// waits for the user (a permanent error), so a host may wait for its target to
    /// come back instead (ADR-0264 decision 5).
    pub retrying: bool,
    /// The control-API reason of a browser source that is not running
    /// (`browser_runtime_missing`, `browser_runtime_mismatch`, `browser_cap`); `None`
    /// otherwise.
    pub reason: Option<&'static str>,
}

/// Why a scheduled source is not running, borrowed from the studio
/// ([`crate::Studio::source_health`]): the fields of [`SourceState`] that change while
/// the studio runs, without its name, adapter and target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceHealth<'a> {
    /// The collection source.
    pub source: SourceId,
    /// Why it is not running, as [`SourceState::failed`].
    pub failed: Option<std::borrow::Cow<'a, str>>,
    /// The cause, as [`SourceState::fault`].
    pub fault: Option<rbs_core::fault::SourceFault>,
    /// Restarted by the back-off, as [`SourceState::retrying`].
    pub retrying: bool,
    /// The control-API reason, as [`SourceState::reason`].
    pub reason: Option<&'static str>,
}

/// What [`Recording::start`] chose and started.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartReport {
    /// The video encoder. `None` when the output records audio only.
    pub video_encoder: Option<Chosen>,
    /// The audio encoder, when audio is recorded.
    pub audio_encoder: Option<Chosen>,
    /// The muxer; `None` when the transport takes packets.
    pub muxer: Option<Chosen>,
    /// The transport.
    pub transport: Chosen,
    /// The recorded sources (those the output's plan schedules), in binder order.
    pub sources: Vec<SourceState>,
    /// Binder problems that do not stop the recording: elsewhere in the collection,
    /// or not fatal (a skipped filter, the video of a source with audio).
    pub problems: Vec<BindProblem>,
    /// The video encoder (and its export) was already running for another output and is
    /// shared (ADR-0047); the output started at its next keyframe.
    pub video_shared: bool,
    /// The audio encoder was already running for another output and is shared.
    pub audio_shared: bool,
    /// Every audio track of a multi-track recording, track 1 first (ADR-0170 decision
    /// 11); empty for one track, which `audio_encoder` describes.
    pub tracks: Vec<TrackReport>,
}

/// One audio track of a multi-track recording, as started.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackReport {
    /// The bus it records, which is also its stream's name.
    pub bus: String,
    /// Its audio encoder.
    pub encoder: Chosen,
}

impl TrackReport {
    pub(crate) fn new(bus: String, encoder: Chosen) -> Self {
        Self { bus, encoder }
    }
}

/// Counters of one audio track of a multi-track recording (ADR-0170 decision 11).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TrackProgress {
    /// The bus it records.
    pub bus: String,
    /// Packets its encoder node lost (as [`Progress::audio_packet_drops`]).
    pub packet_drops: u64,
    /// Blocks lost at the queue into its encoder.
    pub queue_drops: u64,
    /// End-of-stream flushes of its encoder.
    pub flushes: u64,
    /// Packets or blocks lost at the end of the stream.
    pub tail_lost: u64,
    /// Its packets the output dropped for the aligned start; equal on every track.
    pub start_drops: u64,
}

/// Counters of one source.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct SourceProgress {
    /// The source's name.
    pub name: String,
    /// Frames delivered: video frames, or audio sample frames read from the device.
    pub frames: u64,
    /// Peak level in dBFS since the last [`Recording::progress`] (audio only).
    pub peak_db: Option<f32>,
    /// Audio timeline restarts (audio only).
    pub resyncs: u64,
    /// GPU import/upload errors (video) or device read errors (audio).
    pub errors: u64,
}

/// Counters of a running recording, read on the control thread.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Progress {
    /// Per source, in [`StartReport::sources`] order.
    pub sources: Vec<SourceProgress>,
    /// Canvas frames handed to the video encoder.
    pub frames_exported: u64,
    /// Canvas frames the export queued without a conversion and readback of its own:
    /// another output of the same canvas, size, pixel format and colour read that
    /// picture back for both (perf audit R-01). 0 while no such output runs.
    pub frames_joined: u64,
    /// Canvas frames the export dropped (readback ring full) or lost.
    pub export_drops: u64,
    /// Frames the video encoder took.
    pub frames_encoded: u64,
    /// Exported frames that never reached the video encoder: a newer frame replaced
    /// them in the queue into the encoder's partition before the encoder took them
    /// (the encoder fell behind or had not started yet), or they were still queued at
    /// stop.
    pub encoder_skipped: u64,
    /// Video frames dropped or refused at the encoder, and packets lost in its carry-over.
    pub encoder_drops: u64,
    /// Audio packets the audio encoder node lost (its carry-over was full).
    pub audio_packet_drops: u64,
    /// End-of-stream flushes of the audio encoder: 1 after a drained stop (ADR-0045).
    pub audio_flushes: u64,
    /// Audio packets or blocks lost at the end of the stream (ADR-0045): packets the
    /// output's queue refused on the last final tick, blocks after the flush.
    pub audio_tail_lost: u64,
    /// Audio blocks lost at the queue between the mixer and the audio encoder.
    pub audio_queue_drops: u64,
    /// Packets the output took, all streams, including those the muxer dropped.
    pub packets_taken: u64,
    /// Packets the muxer dropped as out of order.
    pub mux_drops: u64,
    /// Packets of other streams the output dropped because they end before the first
    /// video packet (aligned start).
    pub start_drops: u64,
    /// Largest output backlog (transport queue full).
    pub backlog_peak: u64,
    /// Items the transport dropped by its drop policy (a network transport whose
    /// queue filled while the connection was slow or down).
    pub transport_drops: u64,
    /// Times the transport reached its destination (a file opened, a stream
    /// published), reconnections included; 0 means nothing was ever delivered.
    pub connects: u64,
    /// Connection attempts after a failure or a lost connection.
    pub reconnect_attempts: u64,
    /// The transport is connected now.
    pub connected: bool,
    /// Render ticks skipped by a late render worker.
    pub late_render_ticks: u64,
    /// Audio ticks skipped by a late audio worker.
    pub late_audio_ticks: u64,
    /// Master peak in dBFS since the last [`Recording::progress`], when audio is recorded.
    pub master_peak_db: Option<f32>,
    /// The output is paused now, or a pause was asked for and begins within two
    /// render periods (ADR-0124). Always false for an output that is not pausable.
    pub paused: bool,
    /// Time left out by its pauses so far, an open pause counted up to now.
    pub paused_ns: u64,
    /// Media time it has recorded: time since its start minus `paused_ns`.
    pub recorded_ns: u64,
    /// The stream is on hold now (ADR-0124 decision 12). Always false for an output
    /// that is not holdable.
    pub held: bool,
    /// Time it has been on hold so far, an open hold counted up to now.
    pub held_ns: u64,
    /// Each audio track of a multi-track recording, track 1 first (ADR-0170 decision
    /// 11); empty for one track, which the `audio_*` fields count. The single fields
    /// keep counting track 1.
    pub tracks: Vec<TrackProgress>,
}

impl Progress {
    /// Packets muxed into the destination: taken minus dropped.
    pub fn packets_muxed(&self) -> u64 {
        self.packets_taken.saturating_sub(self.mux_drops)
    }
}

/// The result of [`Recording::finish`].
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct FinishReport {
    /// The counters at the end.
    pub progress: Progress,
    /// Why the recording failed while it ran, if it did.
    pub failure: Option<String>,
    /// Errors while the engine drained.
    pub shutdown_errors: Vec<String>,
    /// Packets the video encoder still held when it left without a final tick (a drain
    /// that timed out), lost. Frames still read back at the export when the recording
    /// stopped without [`Recording::end`] (or past [`crate::END_TAIL_LIMIT`]) are lost
    /// too and counted in [`Progress::export_drops`].
    pub flush_lost: u64,
    /// Output items not delivered when the output finished.
    pub finish_lost: u64,
    /// What the file holds, for the manifest's stop rewrite (ADR-0089 decision 6);
    /// `None` when no packet went out.
    pub media: Option<crate::MediaSpan>,
}

/// Adds `desc` to `graph`, Active, in `partition`.
pub(crate) fn add_active(
    graph: &mut GraphDescription,
    desc: &NodeDescriptor,
    partition: PartitionId,
) -> Result<NodeId, GraphError> {
    let id = graph.add_node(Arc::new(desc.clone()))?;
    graph.set_partition(id, partition)?;
    graph.set_state(id, Lifecycle::Standby)?;
    graph.set_state(id, Lifecycle::Active)?;
    Ok(id)
}

pub(crate) fn sum(counters: &[&AtomicU64]) -> u64 {
    counters.iter().map(|c| c.load(Ordering::Relaxed)).sum()
}

pub(crate) fn peak_db(meter: &LevelMeter) -> f32 {
    let levels = meter.take();
    (0..levels.channels())
        .map(|ch| levels.peak_db(ch))
        .fold(f32::NEG_INFINITY, f32::max)
}

/// The source a problem names, if any (a filter problem names the filter's source).
fn problem_source(collection: &SceneCollection, p: &BindProblem) -> Option<SourceId> {
    let filter_owner = |id| {
        collection
            .sources()
            .find(|s| s.filters.iter().any(|f| f.id == id))
            .map(|s| s.id)
    };
    match p {
        BindProblem::UnknownSourceType(s, _)
        | BindProblem::NoVideoOutput(s)
        | BindProblem::AudioOnVideoSource(s) => Some(*s),
        BindProblem::UnknownFilterType(f, _)
        | BindProblem::NoVideoPins(f)
        | BindProblem::NoAudioPins(f)
        | BindProblem::KeyUnavailable(f) => filter_owner(*f),
        _ => None,
    }
}

/// Whether `p` stops a recording that shows `recorded`: a recorded source left out of
/// the graph. Without audio, audio-only sources are meant to be left out.
pub(crate) fn is_fatal(
    collection: &SceneCollection,
    recorded: &BTreeSet<SourceId>,
    audio: bool,
    p: &BindProblem,
) -> bool {
    let Some(source) = problem_source(collection, p) else {
        return false;
    };
    if !recorded.contains(&source) {
        return false;
    }
    match p {
        BindProblem::UnknownSourceType(..) => true,
        BindProblem::NoVideoOutput(_) => {
            let audio_only = collection
                .source(source)
                .and_then(|s| rbs_sources::source_type(&s.type_id))
                .is_some_and(|t| t.tracks == rbs_sources::Tracks::SOUND);
            audio || !audio_only
        }
        _ => false,
    }
}

/// A running recording: a [`Studio`] without a preview and one recording started on
/// it. It owns the engine; [`Recording::finish`] stops it.
pub struct Recording {
    studio: Studio,
    output: OutputId,
    started: StartReport,
}

impl fmt::Debug for Recording {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Recording")
            .field("started", &self.started)
            .field("failure", &self.failure())
            .finish_non_exhaustive()
    }
}

impl Recording {
    /// Binds `collection`, attaches the encoders and the output to the canvas of
    /// `settings`, and starts `engine` on `gpu`. The recording adds
    /// [`PartitionId::RENDER`] and the partitions of `settings.partitions` (the audio
    /// ones only when audio is recorded); none of them may exist yet. Control thread;
    /// may block while devices open.
    ///
    /// Only what the canvas's program scene shows and plays is instantiated and run.
    /// A source that does not start is reported in [`StartReport::sources`] and the
    /// recording goes on without it; a compositor, mixer, export, encoder or output that
    /// does not start fails the call after the engine was shut down. The output may
    /// have opened (and, for a file, created or truncated) the destination by then.
    pub fn start(
        engine: Engine,
        gpu: Arc<GpuContext>,
        collection: &SceneCollection,
        adapters: &RecordAdapters,
        settings: &RecordSettings,
    ) -> Result<Self, RecordError> {
        let canvas = collection
            .canvas(settings.canvas)
            .ok_or(RecordError::UnknownCanvas(settings.canvas))?;
        if canvas.program.is_none() {
            return Err(RecordError::NoProgram(settings.canvas));
        }
        // Adapters first: nothing opens before every port has one.
        let prepared = Prepared::choose(
            adapters,
            &settings.output(),
            settings.canvas,
            (canvas.size.width, canvas.size.height),
            canvas.frame_rate,
            settings.audio_graph,
            &[None],
            &Chains::default(),
            crate::studio::native_encode_of(&gpu),
            None,
            &crate::studio::NoShare::default(),
        )?;
        let mut studio = Studio::start_with(
            engine,
            gpu,
            collection,
            &adapters.sources,
            &settings.studio(),
            Strictness::Strict,
            Some(prepared),
            None,
        )?;
        let started = studio
            .finish_first_attach()
            .and_then(|id| Some((id, studio.output(id)?.clone())));
        let Some((output, started)) = started else {
            let _ = studio.shutdown();
            return Err(RecordError::NotBound("recording"));
        };
        Ok(Self {
            studio,
            output,
            started,
        })
    }

    /// What was chosen and started, with each source's current state.
    pub fn started(&self) -> &StartReport {
        &self.started
    }

    /// The engine (its clock is the master clock of every timestamp in the file).
    pub fn engine(&self) -> &Engine {
        self.studio.engine()
    }

    /// The studio the recording runs on.
    pub fn studio(&self) -> &Studio {
        &self.studio
    }

    /// Starts sending the program to a virtual camera next to the recording
    /// ([`Studio::start_virtual_camera`]; `rbs-cli record --vcam`).
    ///
    /// # Errors
    ///
    /// As [`Studio::start_virtual_camera`]: the adapter's refusal (`NotInstalled`, ...),
    /// `InvalidConfig` while it already sends, an engine refusal as `Os`.
    pub fn start_virtual_camera(
        &mut self,
        factory: &dyn rbs_vcam::VirtualCameraFactory,
        settings: VirtualCameraSettings,
    ) -> Result<(), rbs_vcam::VcamError> {
        self.studio.start_virtual_camera(factory, settings)
    }

    /// Stops sending to the virtual camera ([`Studio::stop_virtual_camera`]); false when
    /// it was not sending. [`Recording::finish`] stops it too.
    pub fn stop_virtual_camera(&mut self) -> bool {
        self.studio.stop_virtual_camera()
    }

    /// The virtual camera while it sends ([`Studio::virtual_camera`]).
    pub fn virtual_camera(&self) -> Option<VirtualCameraState> {
        self.studio.virtual_camera()
    }

    /// The name of a node of the recording (a source name or a role such as
    /// `"video encoder"`), for messages about engine events.
    pub fn node_name(&self, node: NodeId) -> Option<&str> {
        self.studio.node_name(node)
    }

    /// Runs the engine's control loop once (restarts, swaps) and notes failures: a
    /// source that fails is marked in [`StartReport::sources`] until it runs again; an
    /// essential node that fails for good, or an output failure, ends the recording
    /// ([`Recording::failure`]). Call it again after `wait` (at most about 100 ms).
    ///
    /// Source failures come from this call's events, matched by [`SourceState::node`].
    /// `Failed` sets that source's `failed`, and `retrying` from its `retry_at`;
    /// `Restarted` or `Recovered` clears both.
    pub fn service(&mut self) -> Serviced {
        let serviced = self.studio.service();
        note_source_failures(&mut self.started.sources, &serviced.events);
        serviced
    }

    /// Why the recording cannot go on, if it cannot: the output's first permanent
    /// failure, or an essential node that failed for good.
    pub fn failure(&self) -> Option<String> {
        self.studio
            .output_failure(self.output)
            .or_else(|| self.studio.failure())
    }

    /// The counters now. Peak levels are those since the previous call.
    pub fn progress(&self) -> Progress {
        self.studio
            .output_progress(self.output)
            .unwrap_or_else(|| self.studio.progress())
    }

    /// Mixer inputs that had no strip or an invalid block (both should stay 0).
    pub fn mixer_anomalies(&self) -> u64 {
        self.studio.mixer_anomalies()
    }

    /// Ends the video at the master clock's now and keeps the frames still read back
    /// (ADR-0045, [`Studio::end_output`]). Keep calling [`Recording::service`] until
    /// [`Recording::tail_done`], then [`Recording::finish`].
    pub fn end(&mut self) {
        self.studio.end_output(self.output);
    }

    /// True once [`Recording::finish`] loses no video frame up to the end
    /// ([`Studio::output_tail_done`]): false before [`Recording::end`].
    pub fn tail_done(&self) -> bool {
        self.studio.output_tail_done(self.output)
    }

    /// Stops the recording: drains its encoders and output (the output writes the
    /// container's trailer), then shuts the engine down, and reports. Without
    /// [`Recording::end`] first, frames still read back for the video are lost.
    pub fn finish(mut self) -> FinishReport {
        let studio_failure = self.studio.failure();
        let (reports, errors) = self.studio.shutdown();
        let report = reports.into_iter().next().map(|(_, r)| r);
        let mut report = report.unwrap_or_else(|| FinishReport {
            progress: Progress::default(),
            failure: None,
            shutdown_errors: Vec::new(),
            flush_lost: 0,
            finish_lost: 0,
            media: None,
        });
        report.shutdown_errors.extend(errors);
        report.failure = report.failure.or(studio_failure);
        report
    }
}

/// Marks the take's sources from engine events, by node id (recording spec, running).
///
/// A source node that fails is recorded on that source only. A node that restarts or
/// recovers is healthy again. Events for any other node leave the take as it is.
fn note_source_failures(sources: &mut [SourceState], events: &[(PartitionId, RuntimeEvent)]) {
    for (_, event) in events {
        match event {
            RuntimeEvent::Failed {
                node,
                cause,
                retry_at,
                ..
            } => {
                for source in sources.iter_mut().filter(|s| s.node == *node) {
                    source.failed = Some(crate::studio::source_fault_message(cause));
                    source.retrying = retry_at.is_some();
                }
            }
            RuntimeEvent::Restarted { node, .. } | RuntimeEvent::Recovered { node } => {
                for source in sources.iter_mut().filter(|s| s.node == *node) {
                    source.failed = None;
                    source.retrying = false;
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use rbs_core::registry::AdapterId;
    use rbs_core::time::Timestamp;
    use rbs_graph::description::GraphDescription;
    use rbs_graph::node::{LinkKind, NodeDescriptor, NodeKind, NodeTypeId, Pin};
    use rbs_graph::runtime::{FaultCause, JoinError, NodeError, NodeHealth, RuntimeEvent};
    use rbs_scene::model::SourceId;

    use super::{PartitionId, SourceState, note_source_failures};

    fn node_ids() -> (
        rbs_graph::description::NodeId,
        rbs_graph::description::NodeId,
        rbs_graph::description::NodeId,
    ) {
        let mut graph = GraphDescription::new();
        let desc = Arc::new(NodeDescriptor::new(
            NodeTypeId::new_static("org.rbs.test.source"),
            NodeKind::Source,
            Vec::new(),
            vec![Pin::one("out", LinkKind::Video)],
        ));
        let mut next = || match graph.add_node(Arc::clone(&desc)) {
            Ok(id) => id,
            Err(e) => panic!("test graph: {e}"),
        };
        (next(), next(), next())
    }

    fn source(node: rbs_graph::description::NodeId, name: &str) -> SourceState {
        SourceState {
            source: SourceId::from_raw(1),
            node,
            name: name.to_owned(),
            adapter: AdapterId::new("org.rbs.test"),
            target: "desk".to_owned(),
            failed: None,
            fault: None,
            retrying: false,
            reason: None,
        }
    }

    fn failed(node: rbs_graph::description::NodeId, cause: FaultCause) -> RuntimeEvent {
        RuntimeEvent::Failed {
            node,
            attempt: 1,
            cause,
            retry_at: Some(Timestamp::from_nanos(1)),
        }
    }

    #[test]
    fn source_failures_follow_events_for_that_node() {
        let (camera, display, other) = node_ids();
        let mut sources = vec![source(camera, "Camera"), source(display, "Display")];

        note_source_failures(
            &mut sources,
            &[(
                PartitionId::RENDER,
                failed(camera, FaultCause::Bypassed(NodeHealth::default())),
            )],
        );
        assert_eq!(sources[0].failed.as_deref(), Some("Stopped. Press Reload."));
        assert!(sources[0].retrying, "the back-off prepares it again");
        assert_eq!(sources[0].name, "Camera");
        assert_eq!(sources[1].failed, None);
        assert_eq!(sources[1].name, "Display");

        note_source_failures(
            &mut sources,
            &[(
                PartitionId::RENDER,
                failed(
                    other,
                    FaultCause::Join(JoinError::Prepare(NodeError::NotReady)),
                ),
            )],
        );
        assert_eq!(sources[0].failed.as_deref(), Some("Stopped. Press Reload."));
        assert_eq!(sources[1].failed, None);

        note_source_failures(
            &mut sources,
            &[
                (
                    PartitionId::RENDER,
                    failed(
                        display,
                        FaultCause::Join(JoinError::Prepare(NodeError::Permanent(
                            "permission denied",
                        ))),
                    ),
                ),
                (
                    PartitionId::RENDER,
                    RuntimeEvent::Restarted {
                        node: camera,
                        attempt: 1,
                    },
                ),
            ],
        );
        assert_eq!(sources[0].failed, None);
        assert!(!sources[0].retrying, "it runs again");
        assert_eq!(sources[0].name, "Camera");
        assert_eq!(
            sources[1].failed.as_deref(),
            Some("Could not start: permanent failure: permission denied")
        );
        assert_eq!(sources[1].name, "Display");
        assert_eq!(sources[1].target, "desk");

        note_source_failures(
            &mut sources,
            &[(
                PartitionId::RENDER,
                RuntimeEvent::Recovered { node: display },
            )],
        );
        assert_eq!(sources[0].failed, None);
        assert_eq!(sources[1].failed, None);

        note_source_failures(
            &mut sources,
            &[(
                PartitionId::RENDER,
                failed(
                    camera,
                    FaultCause::Join(JoinError::BackingOff {
                        retry_at: Some(Timestamp::from_nanos(1)),
                    }),
                ),
            )],
        );
        assert_eq!(sources[0].failed.as_deref(), Some("Waiting to restart…"));
        note_source_failures(
            &mut sources,
            &[(PartitionId::RENDER, RuntimeEvent::Cleared { node: camera })],
        );
        assert_eq!(sources[0].failed.as_deref(), Some("Waiting to restart…"));
        assert_eq!(sources[1].failed, None);
    }
}
