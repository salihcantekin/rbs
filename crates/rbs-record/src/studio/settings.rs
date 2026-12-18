//! The studio's configuration values: further canvases, studio and output settings.

use super::*;

/// A further canvas the studio runs beside the main one (ADR-0093): its own compositor
/// and picture; sources and their filter chains are shared with the main canvas.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExtraCanvas {
    /// The canvas. It needs a program scene and the main canvas's frame rate.
    pub canvas: CanvasId,
    /// Its picture for a UI. `None`: no picture, and the canvas is only composed while
    /// an output of it runs (P13): a closed panel costs nothing.
    pub preview: Option<PreviewDesc>,
}

impl ExtraCanvas {
    /// `canvas` without a picture; outputs can still take it.
    pub fn new(canvas: CanvasId) -> Self {
        Self {
            canvas,
            preview: None,
        }
    }

    /// The same canvas with a picture described by `preview`.
    pub fn with_preview(mut self, preview: PreviewDesc) -> Self {
        self.preview = Some(preview);
        self
    }
}

/// How the studio runs its canvas.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct StudioSettings {
    /// The canvas run (its program scene).
    pub canvas: CanvasId,
    /// Audio: the canvas's mixer, its inputs and a meter sink run, so meters move and a
    /// recording can take audio. `false`: audio sources are not opened.
    pub audio: bool,
    /// The audio branch is awake at start (ADR-0169): `false` leaves the meter sink out
    /// of the engine's graph until [`Studio::set_audio_awake`]. `true` by default.
    pub audio_awake: bool,
    /// The UI pictures are awake at start (ADR-0223): `false` leaves the main and
    /// preview-scene pictures out of the engine's graph until
    /// [`Studio::set_picture_awake`]. `true` by default.
    pub picture_awake: bool,
    /// The audio graph's format, block size and latency.
    pub audio_graph: AudioGraphConfig,
    /// Partition ids.
    pub partitions: Partitions,
    /// A preview of the canvas for a UI (macOS and Windows). `None`: the canvas is only
    /// rendered while something records it.
    pub preview: Option<PreviewDesc>,
    /// In studio mode, a second picture of `preview`'s size for the preview scene
    /// (ADR-0061). Off: the preview scene is not rendered (the plan leaves its
    /// compositor out). Only a UI that can show two pictures sets it.
    pub scene_preview: bool,
    /// Sync offset in ns of each audio source (ADR-0037): positive delays the source,
    /// negative advances it. Sources not listed have none. The audio input clamps it to
    /// its range (`rbs_sources::DEFAULT_MAX_AUDIO_OFFSET` at most).
    pub audio_offsets: BTreeMap<SourceId, i64>,
    /// Further canvases run beside `canvas` (ADR-0093), at most
    /// [`MAX_CANVASES`]` - 1`, each at the main canvas's frame rate. Empty: one canvas,
    /// nothing of the others runs.
    pub extra_canvases: Vec<ExtraCanvas>,
    /// How long a paused or cued media source keeps its decoder (ADR-0108 decision 10,
    /// the `pause_release_s` app setting); 30 s by default.
    pub media_pause_release: Duration,
    /// The scroll runs of the studio this one replaces, so tickers go on where they
    /// were (ADR-0150 decision 5). `None`: every run starts at its start.
    pub scroll_runs: Option<ScrollHandover>,
    /// Held-copy cues on this engine's clock, applied before the first graph bind.
    /// `None` for an ordinary start.
    pub held_cues: Option<HeldShowCues>,
    /// The scene each held copy stands for (ADR-0185 decision 4), set before the first
    /// bind so a held Program shares its original's group runs from the first frame.
    pub scene_origins: BTreeMap<SceneId, SceneId>,
    /// The host's group generation and run-id allocators (ADR-0187); a new one by default.
    pub group_ids: GroupIds,
    /// Filter types that rest from the first bind (ADR-0207 decision 2,
    /// [`Studio::set_resting_filter_types`]). Empty by default: every filter runs.
    pub resting_filter_types: BTreeSet<rbs_graph::node::NodeTypeId>,
}

impl StudioSettings {
    /// `canvas` with audio, the default audio graph and partitions, and no preview.
    pub fn new(canvas: CanvasId) -> Self {
        Self {
            canvas,
            audio: true,
            audio_awake: true,
            picture_awake: true,
            audio_graph: AudioGraphConfig::default(),
            partitions: Partitions::default(),
            preview: None,
            scene_preview: false,
            audio_offsets: BTreeMap::new(),
            extra_canvases: Vec::new(),
            media_pause_release: rbs_nodes::MEDIA_PAUSE_RELEASE,
            scroll_runs: None,
            held_cues: None,
            scene_origins: BTreeMap::new(),
            group_ids: GroupIds::default(),
            resting_filter_types: BTreeSet::new(),
        }
    }
}

/// Where and how a recording or a live stream is written.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct OutputSettings {
    /// Destination URL, for example `file:///C:/Videos/rec.mkv`, `rtmp://host/app` or
    /// `srt://host:port`. Never holds the secret.
    pub url: String,
    /// What the transport takes: the chunks of a muxer writing a container (files,
    /// SRT with MPEG-TS), or encoded packets it frames itself (RTMP); no muxer is
    /// chosen for packets.
    pub input: TransportInput,
    /// Stream key or stream id, passed to the transport only (never in the URL, logs
    /// or reports).
    pub secret: Option<Secret>,
    /// What the transport does when the connection drops.
    pub reconnect: ReconnectPolicy,
    /// Opaque transport options (`latency_ms` for SRT), passed through unread.
    pub transport_options: Vec<(String, String)>,
    /// Video encoding. `None` records audio only: no export and no video encoder.
    pub video: Option<VideoSettings>,
    /// Audio encoding. `None` records video only.
    pub audio: Option<AudioSettings>,
    /// The canvas this output takes (ADR-0093): the main canvas or one of
    /// [`StudioSettings::extra_canvases`]. `None`: the main canvas.
    pub canvas: Option<CanvasId>,
    /// Encoded picture size (ADR-0102). `None`: this output's canvas, including a
    /// side above 7680. An explicit size is even on both sides, from 2 to 7680.
    /// Not a [`VideoSettings`] field: two outputs share an encoder only when this
    /// resolves to the same size as well.
    pub size: Option<(u32, u32)>,
    /// Keep the span of what the output writes ([`FinishReport::media`]), for the
    /// recording manifest's stop rewrite (ADR-0089 decision 6). Off: the output node
    /// runs no span code (P13) and `media` is `None`.
    pub track_span: bool,
    /// A recording that can be paused (ADR-0124): its new export and audio encoder
    /// follow a pause window and its video encoder takes keyframe requests. Off (a
    /// stream, the replay buffer): none of that is built and
    /// [`Studio::pause_output`] refuses with [`PauseRefused::NotPausable`].
    pub pausable: bool,
    /// With `pausable`: the window to follow, made before the recording so separate
    /// audio files opened first follow it too ([`IsoAudioStart::pause`]). `None`: a
    /// new window. Ignored when not `pausable`.
    pub shared_pause: Option<SharedPause>,
    /// A stream that can be held (ADR-0124 decisions 12 and 13): its new export and
    /// audio encoder follow a hold switch, so [`Studio::hold_output`] can send a hold
    /// picture with silence while the connection stays up. A `pausable` recording's
    /// new chains follow one too, so a stream sharing them can hold (decision 14).
    /// Off (and not `pausable`): none of that is built and [`Studio::hold_output`]
    /// refuses with [`HoldRefused::NotHoldable`].
    pub holdable: bool,
    /// The bus of the main canvas whose mix this output encodes (ADR-0170 decision 3),
    /// by name. `None` is `main`. A name the canvas has no bus for refuses the start
    /// with [`RecordError::UnknownBus`]. Two outputs share an audio encoder only when
    /// they take the same bus.
    pub audio_bus: Option<String>,
    /// Tracks 2 and later of a multi-track recording (ADR-0170 decisions 3 to 8), by
    /// bus name; `audio_bus` is track 1. Empty: one track, today's chain. Every name
    /// is a different bus of the main canvas; one chain then holds an encoder per
    /// track, never shared, and a destination that carries fewer audio streams
    /// refuses the start with [`RecordError::TracksUnsupported`].
    pub more_tracks: Vec<String>,
    /// The output owns its video encoder chain (ADR-0139 decisions 8 and 9, a guest
    /// share): it shares no running encoder and none shares its, the encoder is tuned
    /// for low latency, and the transport's keyframe requests and bitrate hints reach it.
    pub own_chain: Option<OwnChain>,
    /// A live stream delayed by this much (ADR-0250): its output node keeps a delay
    /// queue and a [`Studio::safe_cut`] can drop what viewers have not seen. `None`
    /// (every recording, and a stream with the setting off): no delay code is built.
    /// Ignored for a `pausable` output, one with `track_span`, and audio only.
    pub delay: Option<StreamDelay>,
    /// A stream whose video bitrate may follow the network (ADR-0090 decision 5): a
    /// new chain of a CBR session whose adapter lists `bitrate` in
    /// `codec.reconfigure` gets the encoder's bitrate channel, and
    /// [`Studio::set_adaptive_bitrate`] changes it while no other output shares the
    /// encoder. Off (every recording, and a stream with the switch off): the encoder
    /// reads no bitrate target (P13). [`Studio::adaptive_bitrate`] says why it cannot
    /// adapt.
    pub adaptive_bitrate: bool,
    /// The slots [`Studio::reserve_slot`] kept for this output; taken on success.
    /// Only [`Studio::start_output`] reads it.
    pub reserved: Option<SlotReservation>,
}

/// A stream delay (ADR-0250 decisions 2 and 4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamDelay {
    /// The delay, 1 to 120 seconds in the settings.
    pub delay: Duration,
    /// Most payload bytes the queue may hold; past it the oldest packets leave early.
    pub memory_limit: usize,
}

impl OutputSettings {
    /// `url` in `container` with the default video and audio settings, no secret, no
    /// reconnect.
    pub fn new(url: impl Into<String>, container: ContainerId) -> Self {
        Self::with_input(url, TransportInput::Container(container))
    }

    /// Encoded packets to `url` (a transport that frames them itself, such as RTMP),
    /// with the default video and audio settings, no secret, no reconnect.
    pub fn packets(url: impl Into<String>) -> Self {
        Self::with_input(url, TransportInput::Packets)
    }

    fn with_input(url: impl Into<String>, input: TransportInput) -> Self {
        Self {
            url: url.into(),
            input,
            secret: None,
            reconnect: ReconnectPolicy::Off,
            transport_options: Vec::new(),
            video: Some(VideoSettings::default()),
            audio: Some(AudioSettings::default()),
            canvas: None,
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

    /// The container the muxer writes, `None` for packet input.
    pub fn container(&self) -> Option<ContainerId> {
        match self.input {
            TransportInput::Container(c) => Some(c),
            _ => None,
        }
    }

    /// The transport configuration: URL, input, secret, reconnect and options, default
    /// queue limits.
    pub(crate) fn transport_config(&self) -> TransportConfig {
        let mut config =
            TransportConfig::new(self.url.clone(), self.input).with_reconnect(self.reconnect);
        if let Some(secret) = &self.secret {
            config = config.with_secret(secret.clone());
        }
        for (key, value) in &self.transport_options {
            config = config.with_adapter_option(key.clone(), value.clone());
        }
        config
    }
}
