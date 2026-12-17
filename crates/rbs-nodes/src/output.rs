//! The output node: packets in, delivered through an optional muxer and a transport, on
//! its own partition (spec `docs/specs/io-nodes.md`, "Output node").

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use crate::feedback::EncoderFeedback;
use crate::output_cut::{CutGate, Gated, NoCut, OutputCut, PacketGate};
use crate::output_delay::{DelayPolicy, NoDelay, PacketDelay};
use crate::replay::RingEntry;
use rbs_core::media::{
    ContainerId, EncodedPacket, MuxChunk, StreamDescriptor, StreamIndex, StreamParams,
};
use rbs_core::time::{Clock, MonotonicClock, Timestamp};
use rbs_graph::node::{LinkKind, NodeDescriptor, NodeKind, NodeTypeId, Pin};
use rbs_graph::runtime::{Node, NodeError, PrepareCtx, ProcessCtx, Runtime};
use rbs_mux::{MuxError, Muxer, MuxerConfig, MuxerFactory};
use rbs_transport::{
    SendOutcome, Transport, TransportConfig, TransportError, TransportEvent, TransportFactory,
    TransportInput, TransportItem,
};

/// Node type id of the output.
pub const OUTPUT_NODE_TYPE: &str = "org.rbs.output";
/// Items kept by default when the transport's queue is full (`QueueFull`), before the
/// output stops with an error.
pub const DEFAULT_BACKLOG: usize = 4096;
/// Bytes kept by default in that backlog before the output stops with an error. The
/// backlog rides out a short stall past the transport's own queue (8 MiB or 3 s by
/// default); counted in items alone, a container output (one item a muxed fragment of
/// up to about a second) could hold an hour of media in memory before stopping.
/// 256 MiB is about 40 s at 50 Mbit/s: longer than a sleeping disk takes to spin up, far
/// less than the item bound alone would hold.
pub const DEFAULT_BACKLOG_BYTES: usize = 256 * 1024 * 1024;
/// Default time `release` waits to deliver the tail and close the transport.
pub const DEFAULT_FINISH_TIMEOUT: Duration = Duration::from_secs(5);
/// Packets of each other stream an output with video keeps while it waits for the
/// first video packet (aligned start); past it the oldest are dropped (`start_drops`).
/// About 5 s of AAC at 48 kHz. One hold per stream (ADR-0170 decision 5).
pub const START_HOLD: usize = 256;
/// How often `release` retries a full queue while it delivers the tail.
const FINISH_RETRY: Duration = Duration::from_millis(5);

/// The output node's descriptor for `streams` packet inputs: kind `Output`, inputs
/// `"s0"`, `"s1"`, ... (one single-link packet pin per stream, in stream order).
pub fn output_descriptor(streams: usize) -> NodeDescriptor {
    NodeDescriptor::new(
        NodeTypeId::new_static(OUTPUT_NODE_TYPE),
        NodeKind::Output,
        (0..streams)
            .map(|i| Pin::named(format!("s{i}"), LinkKind::Packets, false))
            .collect(),
        Vec::new(),
    )
}

/// Counters of an output node, readable from any thread.
#[derive(Debug)]
pub struct OutputNodeStats {
    /// Packets taken from the inputs.
    pub packets: AtomicU64,
    /// Items (packets or chunks) the transport queued.
    pub sent: AtomicU64,
    /// Items the transport dropped by its drop policy.
    pub transport_drops: AtomicU64,
    /// Packets the muxer dropped as out of order (`MuxError::NonMonotonic`).
    pub mux_drops: AtomicU64,
    /// Largest backlog seen.
    pub backlog_peak: AtomicU64,
    /// Bytes in the backlog now; stored only when the backlog changes.
    pub backlog_bytes: AtomicU64,
    /// `KeyframeRequested` events from the transport.
    pub keyframe_requests: AtomicU64,
    /// Keyframe requests forwarded to the encoder (an output that owns its encoder
    /// chain, at most one per second; ADR-0139 decision 8).
    pub keyframes_forwarded: AtomicU64,
    /// `BitrateHint` events from the transport.
    pub bitrate_hints: AtomicU64,
    /// Bitrate changes the output's limiter sent to the encoder (ADR-0139 decision 9).
    pub bitrate_steps: AtomicU64,
    /// `Connected` events: the transport reached its destination (a file opened, a
    /// stream published), counting every reconnection.
    pub connects: AtomicU64,
    /// `Reconnecting` events: connection attempts after a failure or a lost connection.
    pub reconnect_attempts: AtomicU64,
    /// Connected now: set by `Connected`, cleared by `Reconnecting` and `Disconnected`.
    pub connected: AtomicBool,
    /// Items still undelivered when `release` gave up.
    pub finish_lost: AtomicU64,
    /// Packets of the first stream after the video dropped because they end before
    /// the first video packet (aligned start), or because a hold before it was full.
    /// With one audio stream, every start drop.
    pub start_drops: AtomicU64,
    /// The same, per stream in pin order (ADR-0170 decision 5: equal on every audio
    /// track of a recording); empty until `prepare`'s output was built with streams.
    pub stream_start_drops: Box<[AtomicU64]>,
    /// Why the output stopped for good, set once at the first permanent failure.
    pub failure: OnceLock<String>,
    /// The earliest `pts` delivered (muxed, or forwarded without a muxer), in
    /// nanoseconds on the master clock; `u64::MAX` before the first packet. A muxer
    /// starts its media time at this sample (recording spec, "Recording manifest").
    pub first_pts_ns: AtomicU64,
    /// The latest end delivered: `pts` plus the packet's duration (or its stream's
    /// nominal one: a video frame, an audio packet's samples), in nanoseconds on the
    /// master clock; 0 before the first packet.
    pub end_ns: AtomicU64,
}

impl Default for OutputNodeStats {
    fn default() -> Self {
        Self {
            packets: AtomicU64::new(0),
            sent: AtomicU64::new(0),
            transport_drops: AtomicU64::new(0),
            mux_drops: AtomicU64::new(0),
            backlog_peak: AtomicU64::new(0),
            backlog_bytes: AtomicU64::new(0),
            keyframe_requests: AtomicU64::new(0),
            keyframes_forwarded: AtomicU64::new(0),
            bitrate_hints: AtomicU64::new(0),
            bitrate_steps: AtomicU64::new(0),
            connects: AtomicU64::new(0),
            reconnect_attempts: AtomicU64::new(0),
            connected: AtomicBool::new(false),
            finish_lost: AtomicU64::new(0),
            start_drops: AtomicU64::new(0),
            stream_start_drops: Box::default(),
            failure: OnceLock::new(),
            first_pts_ns: AtomicU64::new(u64::MAX),
            end_ns: AtomicU64::new(0),
        }
    }
}

impl OutputNodeStats {
    /// Counters for an output of `streams` streams.
    pub fn with_streams(streams: usize) -> Self {
        Self {
            stream_start_drops: (0..streams).map(|_| AtomicU64::new(0)).collect(),
            ..Self::default()
        }
    }

    /// Packets of stream `stream` dropped at the aligned start (0 for an unknown
    /// stream).
    pub fn start_drops_of(&self, stream: usize) -> u64 {
        self.stream_start_drops
            .get(stream)
            .map_or(0, |c| c.load(Ordering::Relaxed))
    }

    /// The media delivered so far, `(first pts, end)` in nanoseconds on the master
    /// clock; `None` before the first packet.
    pub fn span(&self) -> Option<(u64, u64)> {
        let first = self.first_pts_ns.load(Ordering::Relaxed);
        let end = self.end_ns.load(Ordering::Relaxed);
        (first != u64::MAX).then_some((first, end.max(first)))
    }
}

/// A stream's nominal packet length in nanoseconds, for packets without a duration:
/// one frame of video, `frame_size` samples of audio (0 when unknown).
fn nominal_duration_ns(stream: &StreamDescriptor) -> u64 {
    match stream.params {
        StreamParams::Video { frame_rate, .. } => {
            u64::try_from(frame_rate.frame_duration().as_nanos()).unwrap_or(0)
        }
        StreamParams::Audio {
            format, frame_size, ..
        } => (u64::from(frame_size) * 1_000_000_000)
            .checked_div(u64::from(format.sample_rate.hz()))
            .unwrap_or(0),
        _ => 0,
    }
}

/// The time source of an output's blocking waits in `prepare` and `release` (control
/// thread): when to give up, and how to wait before trying again. Injected so tests
/// never sleep (ADR-0032).
pub trait WaitClock: Send + Sync {
    /// The current time.
    fn now(&self) -> Timestamp;
    /// Waits about `duration` before the next try.
    fn pause(&self, duration: Duration);
}

/// The production [`WaitClock`]: the monotonic clock and a thread sleep.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemWaitClock(MonotonicClock);

impl WaitClock for SystemWaitClock {
    fn now(&self) -> Timestamp {
        self.0.now()
    }

    fn pause(&self, duration: Duration) {
        std::thread::sleep(duration);
    }
}

fn add(counter: &AtomicU64, n: u64) {
    counter.fetch_add(n, Ordering::Relaxed);
}

/// Counts a start drop of `stream`; `first` is the stream `start_drops` counts.
fn start_drop(stats: &OutputNodeStats, stream: usize, first: Option<usize>) {
    if let Some(c) = stats.stream_start_drops.get(stream) {
        add(c, 1);
    }
    if first == Some(stream) {
        add(&stats.start_drops, 1);
    }
}

/// Something waiting for room in the transport's queue.
enum Item {
    Packet(StreamIndex, EncodedPacket),
    Chunk(MuxChunk),
}

impl Item {
    fn as_transport(&self) -> TransportItem<'_> {
        match self {
            Item::Packet(stream, packet) => TransportItem::Packet {
                stream: *stream,
                packet,
            },
            Item::Chunk(chunk) => TransportItem::Chunk(chunk),
        }
    }

    /// The payload bytes it holds (what the backlog's byte bound counts).
    fn bytes(&self) -> usize {
        match self {
            Item::Packet(_, packet) => packet.data().len(),
            Item::Chunk(chunk) => chunk.data.len(),
        }
    }
}

/// Where the output's media starts (aligned start, spec `io-nodes.md`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Start {
    /// No video stream, or video only: every packet goes out.
    Open,
    /// Waiting for the first packet of the video stream; others are held.
    Waiting,
    /// From the first video packet's pts: earlier packets of other streams are dropped.
    From(Timestamp),
}

/// Whether `packet` ends at or before `start` (its pts when it has no duration).
fn ends_before(packet: &EncodedPacket, start: Timestamp) -> bool {
    match packet.duration() {
        Some(d) => packet.pts() + d <= start,
        None => packet.pts() < start,
    }
}

struct MuxerSetup {
    factory: Arc<dyn MuxerFactory>,
    container: ContainerId,
    fragment_duration: Option<Duration>,
}

/// How an output follows the span of the media it delivers (recording spec, "Recording
/// manifest"; ADR-0089 decision 6). Chosen when the output is built, never checked per
/// packet (P13): [`NoSpan`] compiles to nothing, [`TrackSpan`] keeps the span.
pub trait SpanPolicy: Send + 'static {
    /// Widens the span by one delivered packet of stream `stream`.
    fn extend(&mut self, stream: usize, packet: &EncodedPacket, stats: &OutputNodeStats);
    /// The same policy, for a node rebuilt with another gate.
    fn clone_policy(&self) -> Self
    where
        Self: Sized;
}

/// The default: no span is kept and [`OutputNodeStats::span`] stays `None`. No code
/// runs per packet.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoSpan;

impl SpanPolicy for NoSpan {
    #[inline(always)]
    fn extend(&mut self, _: usize, _: &EncodedPacket, _: &OutputNodeStats) {}
    fn clone_policy(&self) -> Self {
        NoSpan
    }
}

/// Keeps the earliest `pts` and the latest end delivered, mirrored into
/// [`OutputNodeStats::first_pts_ns`] and [`OutputNodeStats::end_ns`].
#[derive(Debug, Clone)]
pub struct TrackSpan {
    /// Each stream's nominal packet length in nanoseconds, for packets without a
    /// duration.
    nominal_ns: Vec<u64>,
    first_ns: u64,
    end_ns: u64,
}

impl TrackSpan {
    fn new(streams: &[StreamDescriptor]) -> Self {
        Self {
            nominal_ns: streams.iter().map(nominal_duration_ns).collect(),
            first_ns: u64::MAX,
            end_ns: 0,
        }
    }
}

impl SpanPolicy for TrackSpan {
    /// Two compares, and a relaxed store only when an edge moves (no
    /// read-modify-write, no lock, no allocation).
    #[inline]
    fn extend(&mut self, stream: usize, packet: &EncodedPacket, stats: &OutputNodeStats) {
        let pts = packet.pts().as_nanos();
        if pts < self.first_ns {
            self.first_ns = pts;
            stats.first_pts_ns.store(pts, Ordering::Relaxed);
        }
        let length = match packet.duration() {
            Some(d) => u64::try_from(d.as_nanos()).unwrap_or(u64::MAX),
            None => self.nominal_ns.get(stream).copied().unwrap_or(0),
        };
        let end = pts.saturating_add(length);
        if end > self.end_ns {
            self.end_ns = end;
            stats.end_ns.store(end, Ordering::Relaxed);
        }
    }
    fn clone_policy(&self) -> Self {
        self.clone()
    }
}

/// Delivers the packets of its inputs through a muxer (for container transports such
/// as files) and a transport. `S` decides whether it keeps the span of what it
/// delivered ([`OutputNode::track_span`]); `G` which packets it writes; `D` whether it
/// delays them (ADR-0250, [`OutputNode::with_delay`]).
pub struct OutputNode<S: SpanPolicy = NoSpan, G: PacketGate = NoCut, D: DelayPolicy = NoDelay> {
    descriptor: NodeDescriptor,
    streams: Vec<StreamDescriptor>,
    transport_factory: Arc<dyn TransportFactory>,
    transport_config: TransportConfig,
    muxer_setup: Option<MuxerSetup>,
    backlog_limit: usize,
    /// Most bytes the backlog holds (besides its first item).
    backlog_byte_limit: usize,
    /// Bytes in the backlog now.
    backlog_bytes: usize,
    finish_timeout: Duration,
    clock: Arc<dyn WaitClock>,
    /// Media reached the transport: a new session would truncate the destination.
    wrote_media: bool,
    transport: Option<Box<dyn Transport>>,
    muxer: Option<Box<dyn Muxer>>,
    backlog: VecDeque<Item>,
    chunks: Vec<MuxChunk>,
    events: Vec<TransportEvent>,
    /// The video stream's index, if the output has one and other streams too.
    video: Option<usize>,
    /// The first stream that is not the video, whose drops `start_drops` counts.
    first_held: Option<usize>,
    start: Start,
    /// While waiting, the latest time an overflow dropped up to: a packet of any
    /// stream at or before it is dropped on arrival, so a track that arrives late
    /// loses the same span as the others (ADR-0170 decision 5).
    dropped_to: Option<Timestamp>,
    /// One hold per stream while waiting for video (none for the video stream), each
    /// of [`START_HOLD`] packets, built in `prepare`.
    holds: Vec<VecDeque<EncodedPacket>>,
    span: S,
    /// Which packets are written (ADR-0124: a recording that shares an encoder).
    gate: G,
    stats: Arc<OutputNodeStats>,
    /// Set by the owner before it removes the node without a drain (ADR-0127
    /// decision 5); read once, in `release`.
    abandon: Arc<AtomicBool>,
    /// Feedback to the encoder this output owns; read only when the transport sends a
    /// `KeyframeRequested` or `BitrateHint` event, never per packet.
    feedback: Option<Box<EncoderFeedback>>,
    /// The stream delay stage (ADR-0250); `NoDelay` compiles to nothing.
    delay: D,
    /// Packets the delay stage released this tick; reserved in `prepare`, empty and
    /// unused without a delay.
    delayed: Vec<RingEntry>,
}

impl OutputNode {
    /// An output of `streams` (stream `i` arrives on input pin `"s{i}"`) delivered by a
    /// transport from `factory`. Nothing is created until `prepare`.
    pub fn new(
        streams: Vec<StreamDescriptor>,
        factory: Arc<dyn TransportFactory>,
        config: TransportConfig,
    ) -> Self {
        let video = streams
            .iter()
            .position(|s| matches!(s.params, StreamParams::Video { .. }))
            .filter(|_| streams.len() > 1);
        let first_held = video.and_then(|v| (0..streams.len()).find(|&i| i != v));
        Self {
            descriptor: output_descriptor(streams.len()),
            span: NoSpan,
            gate: NoCut,
            video,
            first_held,
            start: Start::Open,
            dropped_to: None,
            holds: Vec::new(),
            stats: Arc::new(OutputNodeStats::with_streams(streams.len())),
            streams,
            transport_factory: factory,
            transport_config: config,
            muxer_setup: None,
            backlog_limit: DEFAULT_BACKLOG,
            backlog_byte_limit: DEFAULT_BACKLOG_BYTES,
            backlog_bytes: 0,
            finish_timeout: DEFAULT_FINISH_TIMEOUT,
            clock: Arc::new(SystemWaitClock::default()),
            wrote_media: false,
            transport: None,
            muxer: None,
            backlog: VecDeque::new(),
            chunks: Vec::new(),
            events: Vec::new(),
            abandon: Arc::default(),
            feedback: None,
            delay: NoDelay,
            delayed: Vec::new(),
        }
    }

    /// The same output keeping the span of what it delivers, for the recording
    /// manifest (ADR-0089 decision 6). Built this way only for recordings that need
    /// it; the default output runs no span code (P13).
    pub fn track_span(self) -> OutputNode<TrackSpan> {
        let span = TrackSpan::new(&self.streams);
        self.with_policies(span, NoCut, NoDelay)
    }
}

impl<S: SpanPolicy> OutputNode<S> {
    /// The same output cutting the streams `cut` names in its pause windows
    /// (ADR-0124, a recording that shares an encoder). Built only for a pausable
    /// recording; other outputs run no cut code.
    pub fn with_cut(self, cut: Arc<OutputCut>) -> OutputNode<S, CutGate> {
        let gate = CutGate::new(cut, &self.streams);
        let span = self.span.clone_policy();
        self.with_policies(span, gate, NoDelay)
    }
}

impl<S: SpanPolicy, G: PacketGate> OutputNode<S, G> {
    /// The same output delaying its packets (ADR-0250): a stream with the delay
    /// setting on. Keep `delay.handle()` before passing it. Must not be combined with
    /// [`Self::with_encoder_feedback`] (decision 7). Other outputs run no delay code.
    pub fn with_delay(self, delay: PacketDelay) -> OutputNode<S, G, PacketDelay> {
        OutputNode {
            descriptor: self.descriptor,
            streams: self.streams,
            transport_factory: self.transport_factory,
            transport_config: self.transport_config,
            muxer_setup: self.muxer_setup,
            backlog_limit: self.backlog_limit,
            backlog_byte_limit: self.backlog_byte_limit,
            backlog_bytes: self.backlog_bytes,
            finish_timeout: self.finish_timeout,
            clock: self.clock,
            wrote_media: self.wrote_media,
            transport: self.transport,
            muxer: self.muxer,
            backlog: self.backlog,
            chunks: self.chunks,
            events: self.events,
            video: self.video,
            first_held: self.first_held,
            start: self.start,
            dropped_to: self.dropped_to,
            holds: self.holds,
            span: self.span,
            gate: self.gate,
            stats: self.stats,
            abandon: self.abandon,
            // Decision 7: no encoder feedback while delayed.
            feedback: None,
            delay,
            delayed: self.delayed,
        }
    }
}

impl<S: SpanPolicy, G: PacketGate, D: DelayPolicy> OutputNode<S, G, D> {
    fn with_policies<S2: SpanPolicy, G2: PacketGate, D2: DelayPolicy>(
        self,
        span: S2,
        gate: G2,
        delay: D2,
    ) -> OutputNode<S2, G2, D2> {
        OutputNode {
            descriptor: self.descriptor,
            streams: self.streams,
            transport_factory: self.transport_factory,
            transport_config: self.transport_config,
            muxer_setup: self.muxer_setup,
            backlog_limit: self.backlog_limit,
            backlog_byte_limit: self.backlog_byte_limit,
            backlog_bytes: self.backlog_bytes,
            finish_timeout: self.finish_timeout,
            clock: self.clock,
            wrote_media: self.wrote_media,
            transport: self.transport,
            muxer: self.muxer,
            backlog: self.backlog,
            chunks: self.chunks,
            events: self.events,
            video: self.video,
            first_held: self.first_held,
            start: self.start,
            dropped_to: self.dropped_to,
            holds: self.holds,
            span,
            gate,
            stats: self.stats,
            abandon: self.abandon,
            feedback: self.feedback,
            delay,
            delayed: self.delayed,
        }
    }
}

impl<S: SpanPolicy, G: PacketGate, D: DelayPolicy> OutputNode<S, G, D> {
    /// Muxes into `container` before the transport. Required when the transport's input
    /// is `TransportInput::Container`, and the container must match.
    pub fn with_muxer(
        mut self,
        factory: Arc<dyn MuxerFactory>,
        container: ContainerId,
        fragment_duration: Option<Duration>,
    ) -> Self {
        self.muxer_setup = Some(MuxerSetup {
            factory,
            container,
            fragment_duration,
        });
        self
    }

    /// Items kept while the transport's queue is full; past it the output stops with an
    /// error rather than write a file with holes (output ports spec).
    pub fn with_backlog(mut self, items: usize) -> Self {
        self.backlog_limit = items.max(1);
        self
    }

    /// Bytes kept while the transport's queue is full (default
    /// [`DEFAULT_BACKLOG_BYTES`]); past it the output stops like [`Self::with_backlog`].
    /// The first backlogged item is always kept, however large.
    pub fn with_backlog_bytes(mut self, bytes: usize) -> Self {
        self.backlog_byte_limit = bytes.max(1);
        self
    }

    /// How long `release` may block delivering the tail and closing the transport.
    pub fn with_finish_timeout(mut self, timeout: Duration) -> Self {
        self.finish_timeout = timeout;
        self
    }

    /// Sends the transport's keyframe requests and bitrate hints to the encoder this
    /// output owns (ADR-0139 decisions 8 and 9). Only for an output whose encoder chain
    /// no other output shares (ADR-0047 decision 6, ADR-0127 decision 4).
    /// Ignored for a delayed output (ADR-0250 decision 7).
    pub fn with_encoder_feedback(mut self, feedback: EncoderFeedback) -> Self {
        if !D::DELAYS {
            self.feedback = Some(Box::new(feedback));
        }
        self
    }

    /// The time source of the waits in `prepare` and `release` (tests).
    pub fn with_wait_clock(mut self, clock: Arc<dyn WaitClock>) -> Self {
        self.clock = clock;
        self
    }

    /// The streams it delivers, in pin order.
    pub fn streams(&self) -> &[StreamDescriptor] {
        &self.streams
    }

    /// The node's counters.
    pub fn stats(&self) -> Arc<OutputNodeStats> {
        Arc::clone(&self.stats)
    }

    /// A switch the owner sets before it removes the node without a drain (ADR-0127
    /// decision 5: a destination that failed or stalls). `release` then delivers
    /// nothing more: held and backlogged items count in `finish_lost`, the muxer gets
    /// no `finish` and the transport is dropped without `finish` (its `Drop` is bounded,
    /// output ports spec). Read only in `release`.
    pub fn abandon_switch(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.abandon)
    }

    /// Records why the output stopped (first cause only) and returns the node error.
    /// Runs once per output at most: the string is built only on this path.
    fn fail(&self, error: NodeError, cause: impl FnOnce() -> String) -> NodeError {
        let _ = self.stats.failure.set(cause());
        error
    }

    /// Hands `item` to the transport, or appends it to the backlog when the queue is
    /// full. Real-time: never waits; the backlog is preallocated.
    fn send(&mut self, item: Item) -> Result<(), NodeError> {
        if self.backlog.is_empty() {
            let transport = self.transport.as_mut().ok_or(NodeError::NotReady)?;
            match transport.send(item.as_transport()) {
                Ok(outcome) => {
                    self.count(outcome);
                    return Ok(());
                }
                Err(TransportError::QueueFull) => {}
                Err(e) => {
                    return Err(self.fail(NodeError::Permanent("transport failed"), || {
                        format!("transport: {e}")
                    }));
                }
            }
        }
        let bytes = item.bytes();
        let held = self.backlog_bytes.saturating_add(bytes);
        if self.backlog.len() >= self.backlog_limit
            || (held > self.backlog_byte_limit && !self.backlog.is_empty())
        {
            return Err(self.fail(
                NodeError::Permanent("output backlog full: the destination is too slow"),
                || "output backlog full: the destination is too slow".into(),
            ));
        }
        self.backlog.push_back(item);
        self.backlog_bytes = held;
        let len = self.backlog.len() as u64;
        self.stats.backlog_peak.fetch_max(len, Ordering::Relaxed);
        self.stats
            .backlog_bytes
            .store(held as u64, Ordering::Relaxed);
        Ok(())
    }

    /// Sends backlog items while the transport takes them. Returns whether it is empty.
    fn drain_backlog(&mut self) -> Result<bool, NodeError> {
        let transport = self.transport.as_mut().ok_or(NodeError::NotReady)?;
        while let Some(item) = self.backlog.front() {
            let bytes = item.bytes();
            match transport.send(item.as_transport()) {
                Ok(outcome) => {
                    count(&self.stats, outcome);
                    self.backlog.pop_front();
                    self.backlog_bytes = self.backlog_bytes.saturating_sub(bytes);
                    let held = self.backlog_bytes as u64;
                    self.stats.backlog_bytes.store(held, Ordering::Relaxed);
                }
                Err(TransportError::QueueFull) => return Ok(false),
                Err(e) => {
                    return Err(self.fail(NodeError::Permanent("transport failed"), || {
                        format!("transport: {e}")
                    }));
                }
            }
        }
        Ok(true)
    }

    /// A start error: retried with back-off when the transport says it may
    /// recover (a network connection), permanent otherwise (a denied path).
    fn transport_error(&self, what: &'static str, e: TransportError) -> NodeError {
        if e.is_recoverable() {
            NodeError::Failed(format!("{what}: {e}"))
        } else {
            self.fail(NodeError::Permanent("the transport cannot start"), || {
                format!("{what}: {e}")
            })
        }
    }

    fn count(&self, outcome: SendOutcome) {
        count(&self.stats, outcome);
    }

    /// Takes one packet of stream `stream` in: the output starts at the first video
    /// packet, so packets of other streams that end before it are dropped and packets
    /// that come first are held until it arrives, one hold per stream. Real-time: the
    /// holds are preallocated and a packet clone shares its payload.
    fn accept(&mut self, stream: usize, packet: &EncodedPacket) -> Result<(), NodeError> {
        match self.start {
            Start::Open => self.write(stream, packet),
            Start::From(start) => {
                if Some(stream) != self.video && ends_before(packet, start) {
                    start_drop(&self.stats, stream, self.first_held);
                    return Ok(());
                }
                self.write(stream, packet)
            }
            Start::Waiting if Some(stream) == self.video => {
                let start = packet.pts();
                self.start = Start::From(start);
                self.drain_holds(Some(start))?;
                self.write(stream, packet)
            }
            Start::Waiting => {
                let Some(hold) = self.holds.get(stream) else {
                    return Ok(());
                };
                if self.dropped_to.is_some_and(|t| packet.pts() <= t) {
                    start_drop(&self.stats, stream, self.first_held);
                    return Ok(());
                }
                if hold.len() >= START_HOLD {
                    self.overflow(stream);
                }
                if let Some(hold) = self.holds.get_mut(stream) {
                    hold.push_back(packet.clone());
                }
                Ok(())
            }
        }
    }

    /// A full hold: every hold drops its packets at or before the oldest of
    /// `stream`'s, and later packets at or before it are dropped on arrival, so the
    /// streams' drops stay equal by rule (ADR-0170 decision 5).
    fn overflow(&mut self, stream: usize) {
        let Some(oldest) = self
            .holds
            .get(stream)
            .and_then(|h| h.front())
            .map(|p| p.pts())
        else {
            return;
        };
        self.dropped_to = Some(self.dropped_to.map_or(oldest, |t| t.max(oldest)));
        for (s, hold) in self.holds.iter_mut().enumerate() {
            while hold.front().is_some_and(|p| p.pts() <= oldest) {
                hold.pop_front();
                start_drop(&self.stats, s, self.first_held);
            }
        }
    }

    /// Writes the held packets merged by dts, ties by stream index; with `start`,
    /// those that end before it are dropped. Stops at the first write error.
    fn drain_holds(&mut self, start: Option<Timestamp>) -> Result<(), NodeError> {
        loop {
            let next = self
                .holds
                .iter()
                .enumerate()
                .filter_map(|(s, h)| h.front().map(|p| (p.dts(), s)))
                .min();
            let Some((_, s)) = next else {
                return Ok(());
            };
            let Some(packet) = self.holds.get_mut(s).and_then(VecDeque::pop_front) else {
                return Ok(());
            };
            match start {
                Some(start) if ends_before(&packet, start) => {
                    start_drop(&self.stats, s, self.first_held);
                }
                _ => self.write(s, &packet)?,
            }
        }
    }

    /// Takes one packet past the gate: into the delay stage when there is one,
    /// straight in otherwise (compiled away for `NoDelay`).
    #[inline]
    fn offer(&mut self, stream: usize, packet: &EncodedPacket) -> Result<(), NodeError> {
        if D::DELAYS {
            self.delay.push(stream, packet, &mut self.delayed);
            Ok(())
        } else {
            self.accept(stream, packet)
        }
    }

    /// Writes what the delay stage releases at `now` (ADR-0250 decision 4). Real-time:
    /// the vector is reserved in `prepare` and put back after use.
    fn flush_delayed(&mut self, now: Timestamp) -> Result<(), NodeError> {
        self.delay.tick(now, &mut self.delayed);
        let mut out = std::mem::take(&mut self.delayed);
        let mut result = Ok(());
        for entry in out.drain(..) {
            if result.is_ok() {
                result = self.accept(usize::from(entry.stream.0), &entry.packet);
            }
        }
        self.delayed = out;
        result
    }

    /// Muxes or forwards one packet of stream `stream`.
    fn write(&mut self, stream: usize, packet: &EncodedPacket) -> Result<(), NodeError> {
        add(&self.stats.packets, 1);
        let index = StreamIndex(stream as u16);
        let Some(muxer) = self.muxer.as_mut() else {
            // Shares the payload; no copy.
            self.wrote_media = true;
            self.span.extend(stream, packet, &self.stats);
            return self.send(Item::Packet(index, packet.clone()));
        };
        match muxer.write(index, packet, &mut self.chunks) {
            Ok(()) => {}
            Err(MuxError::NonMonotonic { .. }) => {
                add(&self.stats.mux_drops, 1);
                return Ok(());
            }
            Err(e) => {
                return Err(self.fail(NodeError::Permanent("muxer failed"), || {
                    format!("muxer: {e}")
                }));
            }
        }
        self.wrote_media = true;
        self.span.extend(stream, packet, &self.stats);
        let mut chunks = std::mem::take(&mut self.chunks);
        let mut result = Ok(());
        for chunk in chunks.drain(..) {
            if result.is_ok() {
                result = self.send(Item::Chunk(chunk));
            }
        }
        self.chunks = chunks;
        result
    }

    /// Frees the backlog and zeroes its byte count (control thread, `release`).
    fn clear_backlog(&mut self) {
        self.backlog = VecDeque::new();
        self.backlog_bytes = 0;
        self.stats.backlog_bytes.store(0, Ordering::Relaxed);
    }

    /// Blocks up to `deadline` until the backlog is delivered (control thread only).
    fn drain_until(&mut self, deadline: Timestamp) -> bool {
        loop {
            match self.drain_backlog() {
                Ok(true) => return true,
                Ok(false) if self.clock.now() < deadline => self.clock.pause(FINISH_RETRY),
                _ => return false,
            }
        }
    }

    /// Sends `chunks` from `prepare` or `release` (control thread), waiting for room.
    fn send_blocking(&mut self, chunks: Vec<MuxChunk>, deadline: Timestamp) -> bool {
        for chunk in chunks {
            if self.send(Item::Chunk(chunk)).is_err() || !self.drain_until(deadline) {
                return false;
            }
        }
        true
    }
}

fn count(stats: &OutputNodeStats, outcome: SendOutcome) {
    match outcome {
        SendOutcome::Queued => add(&stats.sent, 1),
        SendOutcome::QueuedAfterDrops { dropped, .. } => {
            add(&stats.sent, 1);
            add(&stats.transport_drops, u64::from(dropped));
        }
        SendOutcome::Dropped { .. } => add(&stats.transport_drops, 1),
        _ => add(&stats.sent, 1),
    }
}

impl<S: SpanPolicy, G: PacketGate, D: DelayPolicy, X: Runtime> Node<X> for OutputNode<S, G, D> {
    fn descriptor(&self) -> &NodeDescriptor {
        &self.descriptor
    }

    fn prepare(&mut self, _ctx: &mut PrepareCtx<'_, X>) -> Result<(), NodeError> {
        if self.wrote_media {
            // A restart (after a panic in an adapter, ADR-0024) would open the destination
            // again and truncate a file; an output is single-use once media went out.
            return Err(self.fail(
                NodeError::Permanent("an output that wrote media cannot restart"),
                || "an output that wrote media cannot restart".into(),
            ));
        }
        let wants_muxer = match &self.transport_config.input {
            TransportInput::Container(c) => Some(*c),
            _ => None,
        };
        let muxer = match (&self.muxer_setup, wants_muxer) {
            (None, None) => None,
            (Some(setup), Some(container)) if setup.container == container => {
                let mut config = MuxerConfig::new(container, self.streams.clone());
                if let Some(d) = setup.fragment_duration {
                    config = config.with_fragment_duration(d);
                }
                Some(setup.factory.create(&config).map_err(|e| {
                    self.fail(NodeError::Permanent("the muxer cannot be created"), || {
                        format!("muxer: {e}")
                    })
                })?)
            }
            _ => {
                return Err(NodeError::Permanent(
                    "the muxer does not match the transport's input",
                ));
            }
        };
        let mut transport = self
            .transport_factory
            .create(&self.transport_config)
            .map_err(|e| {
                // Never fixed by retrying (transport port).
                self.fail(
                    NodeError::Permanent("the transport cannot be created"),
                    || format!("transport: {e}"),
                )
            })?;
        transport
            .start(&self.streams)
            .map_err(|e| self.transport_error("transport start", e))?;
        self.transport = Some(transport);
        self.backlog = VecDeque::with_capacity(self.backlog_limit);
        self.backlog_bytes = 0;
        if let Some(video) = self.video {
            self.start = Start::Waiting;
            self.dropped_to = None;
            self.holds = (0..self.streams.len())
                .map(|s| {
                    if s == video {
                        VecDeque::new()
                    } else {
                        VecDeque::with_capacity(START_HOLD)
                    }
                })
                .collect();
        }
        self.chunks = Vec::with_capacity(16);
        self.events = Vec::with_capacity(16);
        if D::DELAYS {
            self.delay.prepare(&self.streams)?;
            self.delayed = Vec::with_capacity(self.delay.out_capacity());
        }
        if let Some(mut muxer) = muxer {
            let mut header = Vec::new();
            let begun = muxer.begin(&mut header);
            self.muxer = Some(muxer);
            if let Err(e) = begun {
                return Err(self.fail(NodeError::Permanent("muxer begin failed"), || {
                    format!("muxer begin: {e}")
                }));
            }
            let deadline = self.clock.now() + self.finish_timeout;
            if !self.send_blocking(header, deadline) {
                // A transport that refused the header (a full disk, say) recorded why;
                // that reason is what the user needs, not the timeout.
                let why = match self.stats.failure.get() {
                    Some(cause) => format!("could not write the header: {cause}"),
                    None => "could not write the header in time".into(),
                };
                return Err(NodeError::Failed(why));
            }
        }
        Ok(())
    }

    fn process(&mut self, ctx: &mut ProcessCtx<'_, X>) -> Result<(), NodeError> {
        let now = ctx.tick().time;
        let inputs = ctx.inputs();
        self.drain_backlog()?;
        self.gate.tick();
        for stream in 0..self.streams.len() {
            for packet in inputs.packets(stream) {
                match self.gate.pass(stream, packet) {
                    Gated::Pass => self.offer(stream, packet)?,
                    Gated::Drop => {}
                    Gated::Restamped(packet) => self.offer(stream, &packet)?,
                }
            }
        }
        if D::DELAYS {
            self.flush_delayed(now)?;
        }
        let transport = self.transport.as_mut().ok_or(NodeError::NotReady)?;
        self.events.clear();
        transport.poll_events(&mut self.events);
        // Index of the `Disconnected` event, whose error is the failure's cause.
        let mut disconnected = None;
        for (i, event) in self.events.iter().enumerate() {
            match event {
                TransportEvent::KeyframeRequested => {
                    add(&self.stats.keyframe_requests, 1);
                    if let Some(f) = self.feedback.as_mut()
                        && f.on_event(event, now).keyframe
                    {
                        add(&self.stats.keyframes_forwarded, 1);
                    }
                }
                TransportEvent::BitrateHint { .. } => {
                    add(&self.stats.bitrate_hints, 1);
                    if let Some(f) = self.feedback.as_mut()
                        && f.on_event(event, now).bitrate.is_some()
                    {
                        add(&self.stats.bitrate_steps, 1);
                    }
                }
                TransportEvent::Connected => {
                    add(&self.stats.connects, 1);
                    self.stats.connected.store(true, Ordering::Relaxed);
                }
                TransportEvent::Reconnecting { .. } => {
                    add(&self.stats.reconnect_attempts, 1);
                    self.stats.connected.store(false, Ordering::Relaxed);
                }
                TransportEvent::Disconnected { .. } => {
                    self.stats.connected.store(false, Ordering::Relaxed);
                    disconnected = Some(i);
                }
                _ => {}
            }
        }
        if let Some(i) = disconnected {
            // Built once, on this failure path only.
            let cause = match &self.events[i] {
                TransportEvent::Disconnected { error } => {
                    format!("transport disconnected: {error}")
                }
                _ => "transport disconnected".to_owned(),
            };
            return Err(self.fail(NodeError::Permanent("transport disconnected"), || cause));
        }
        Ok(())
    }

    fn release(&mut self, _ctx: &mut PrepareCtx<'_, X>) {
        if D::DELAYS {
            // Control thread: what is still queued is not delivered (End now, or a
            // removal); the countdown of decision 6 runs before the node is released.
            self.delay.release();
            self.delayed = Vec::new();
        }
        if self.abandon.load(Ordering::Acquire) {
            // Removed without a drain: nothing more is delivered or finished.
            let held: usize = self.holds.iter().map(VecDeque::len).sum();
            let lost = held + self.backlog.len();
            add(&self.stats.finish_lost, lost as u64);
            self.start = Start::Open;
            self.holds = Vec::new();
            self.clear_backlog();
            self.muxer = None;
            self.transport = None;
            self.stats.connected.store(false, Ordering::Relaxed);
            self.chunks = Vec::new();
            self.events = Vec::new();
            return;
        }
        // No video packet ever came: the held packets are all the output has, in the
        // same merged order as when video arrives.
        self.start = Start::Open;
        if self.transport.is_some() {
            let _ = self.drain_holds(None);
        }
        self.holds = Vec::new();
        let deadline = self.clock.now() + self.finish_timeout;
        let mut delivered = self.transport.is_some() && self.drain_until(deadline);
        if let Some(mut muxer) = self.muxer.take() {
            let mut tail = Vec::new();
            if muxer.finish(&mut tail).is_ok() && delivered {
                delivered = self.send_blocking(tail, deadline);
            }
        }
        if !delivered {
            add(&self.stats.finish_lost, self.backlog.len() as u64);
        }
        self.clear_backlog();
        if let Some(mut transport) = self.transport.take() {
            let left = deadline.saturating_since(self.clock.now());
            let _ = transport.finish(left);
        }
        self.stats.connected.store(false, Ordering::Relaxed);
        self.chunks = Vec::new();
        self.events = Vec::new();
    }
}
