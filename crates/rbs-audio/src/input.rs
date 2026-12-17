//! The input node: one audio input stream aligned to master time, drift-corrected and
//! converted to the graph format (ADR-0037 decision 5, audio graph spec "Input node").

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use rbs_audio_io::{AudioInputStream, AudioIoError};
use rbs_core::media::{AudioFormat, ChannelLayout, MAX_CHANNELS};
use rbs_core::time::Timestamp;
use rbs_graph::node::{LinkKind, NodeDescriptor, NodeKind, NodeTypeId, Pin};
use rbs_graph::runtime::param::{ParamReceiver, ParamSender, channel};
use rbs_graph::runtime::{Node, NodeError, PrepareCtx, ProcessCtx, Runtime};

use crate::config::AudioGraphConfig;
use crate::resample::{AFTER, BEFORE, Kernel, TAPS, apply};

/// Node type id of [`InputNode`].
pub const INPUT_NODE_TYPE: &str = "org.rbs.audio.input";

/// A read whose timestamp is within this of where the time map expects it continues
/// the map (and nudges it); further off, it is a gap or an overlap. The audio I/O port
/// promises timestamps within 2 ms of the truth.
pub const MAP_TOLERANCE: Duration = Duration::from_millis(2);

/// Errors between the resampler's position and the wanted time beyond this make it
/// jump (a resync, audible) instead of slewing.
pub const RESYNC_THRESHOLD: Duration = Duration::from_millis(5);

/// Proportional gain of the steering loop, per second of error per second.
pub const STEER_GAIN: f64 = 0.5;

/// Largest rate correction of the steering loop (2000 ppm, inaudible as pitch).
pub const MAX_CORRECTION: f64 = 0.002;

/// Longest OS packet the FIFO makes room for beyond the latency and offset.
pub const MAX_PACKET: Duration = Duration::from_millis(100);

/// Margin kept between an advanced source and real time (audio of that age must have
/// arrived).
const ADVANCE_MARGIN: Duration = Duration::from_millis(5);

/// A run further back than this from the map's end restarts the map instead of being
/// dropped as an overlap.
const RESTART_OVERLAP: Duration = Duration::from_secs(1);

/// The map moves this fraction of the mean timestamp error per block.
const MAP_GAIN: f64 = 1.0 / 16.0;

/// A matched input in copy mode does not correct while its steering error stays
/// within this (ADR-0220 decision 3).
pub const COPY_BAND: Duration = Duration::from_micros(250);

/// Output frames of one slew: the position moves one whole frame against copy mode
/// in that many frames (ADR-0220 decision 4).
pub const SLEW_FRAMES: u32 = 500;

/// The rate correction of a slew: one frame per [`SLEW_FRAMES`] frames (2000 ppm, the
/// same as [`MAX_CORRECTION`]).
pub const SLEW: f64 = 1.0 / SLEW_FRAMES as f64;

/// Copy mode and slews of a matched node (ADR-0220): the node copies whole FIFO frames
/// while its error stays inside a band and moves one whole frame by a short sinc slew
/// when it leaves it. Shared by the input and output nodes.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct CopyMode {
    /// The node may copy: copy mode is on and the rates are equal.
    pub(crate) matched: bool,
    /// Frames of the running slew still to produce; 0 is copy mode.
    pub(crate) slew_left: u32,
    /// Step of the running slew: `1 + SLEW` or `1 - SLEW`.
    pub(crate) slew_step: f64,
}

impl CopyMode {
    /// Starts a slew of step `step` unless one runs. True when a slew started.
    pub(crate) fn begin_slew(&mut self, step: f64) -> bool {
        if self.slew_left > 0 {
            return false;
        }
        self.slew_left = SLEW_FRAMES;
        self.slew_step = step;
        true
    }

    /// Ends any running slew (lock, resync, map restart, prime).
    pub(crate) fn cancel(&mut self) {
        self.slew_left = 0;
    }

    /// Counts one frame of the running slew; at its last frame the position `p` has
    /// moved one whole frame and is rounded onto it. True while the slew runs on.
    pub(crate) fn slewed(&mut self, p: &mut f64) -> bool {
        self.slew_left -= 1;
        if self.slew_left == 0 {
            *p = p.round();
            return false;
        }
        true
    }
}

/// Parameters of a running input node (ADR-0023 channel).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct InputParams {
    /// Sync offset in ns: positive delays the source (its audio of time `t - offset`
    /// plays at `t`), negative advances it.
    pub offset_ns: i64,
}

impl InputParams {
    /// No offset.
    pub const NONE: Self = Self { offset_ns: 0 };

    /// Delays the source by `d` (for audio that is earlier than its video).
    pub fn delayed(d: Duration) -> Self {
        Self {
            offset_ns: i64::try_from(d.as_nanos()).unwrap_or(i64::MAX),
        }
    }

    /// Advances the source by `d` (for audio that is later than its video, such as a
    /// Bluetooth microphone).
    pub fn advanced(d: Duration) -> Self {
        Self {
            offset_ns: -i64::try_from(d.as_nanos()).unwrap_or(i64::MAX),
        }
    }
}

/// Counters of one input node, readable from any thread.
#[derive(Debug, Default)]
pub struct InputStats {
    frames_in: AtomicU64,
    resyncs: AtomicU64,
    late_frames: AtomicU64,
    discarded_frames: AtomicU64,
    gaps_filled: AtomicU64,
    overlaps_dropped: AtomicU64,
    read_errors: AtomicU64,
    error_ppm: AtomicU64,
    copy_frames: AtomicU64,
    slews: AtomicU64,
    error_us: AtomicU64,
}

/// A snapshot of [`InputStats`]. All counts only grow.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct InputCounters {
    /// Frames read from the stream.
    pub frames_in: u64,
    /// Times the resampler's position jumped instead of slewing, in either direction,
    /// including the new lock after a map restart (the first lock is excluded).
    pub resyncs: u64,
    /// Output frames that were silence because the source's audio had not arrived (or
    /// never will: it is older than what the FIFO holds).
    pub late_frames: u64,
    /// Source frames thrown away: skipped by a resync, or pushed out of a full FIFO.
    pub discarded_frames: u64,
    /// Silent frames inserted where a run had a gap.
    pub gaps_filled: u64,
    /// Source frames dropped because a run overlapped audio already in the FIFO, or
    /// arrived after the position had passed their time (late audio).
    pub overlaps_dropped: u64,
    /// Failed reads.
    pub read_errors: u64,
    /// The last block's rate correction in ppm, as two's complement bits of an `i64`.
    /// 0 in copy mode, the slew's correction during a slew (ADR-0220).
    pub correction_ppm: i64,
    /// Output frames copied without the resampler (ADR-0220 copy mode).
    pub copy_frames: u64,
    /// One-frame slews of copy mode (ADR-0220 decision 4).
    pub slews: u64,
    /// The last block's steering error in µs (master time of the position minus the
    /// wanted time), in every mode.
    pub error_us: i64,
}

impl InputStats {
    /// The counters now.
    pub fn read(&self) -> InputCounters {
        let l = |a: &AtomicU64| a.load(Ordering::Relaxed);
        InputCounters {
            frames_in: l(&self.frames_in),
            resyncs: l(&self.resyncs),
            late_frames: l(&self.late_frames),
            discarded_frames: l(&self.discarded_frames),
            gaps_filled: l(&self.gaps_filled),
            overlaps_dropped: l(&self.overlaps_dropped),
            read_errors: l(&self.read_errors),
            correction_ppm: l(&self.error_ppm) as i64,
            copy_frames: l(&self.copy_frames),
            slews: l(&self.slews),
            error_us: l(&self.error_us) as i64,
        }
    }

    fn add(counter: &AtomicU64, n: u64) {
        if n > 0 {
            counter.fetch_add(n, Ordering::Relaxed);
        }
    }
}

/// The channel matrix from a source layout to the graph layout (spec "Channels").
pub(crate) fn matrix(
    from: ChannelLayout,
    to: ChannelLayout,
) -> [[f32; MAX_CHANNELS]; MAX_CHANNELS] {
    let mut m = [[0.0f32; MAX_CHANNELS]; MAX_CHANNELS];
    let (n_in, n_out) = (from.channels(), to.channels());
    const H: f32 = std::f32::consts::FRAC_1_SQRT_2;
    if from == to {
        for (i, row) in m.iter_mut().enumerate().take(n_out) {
            row[i] = 1.0;
        }
        return m;
    }
    match (from, to) {
        (ChannelLayout::Mono, _) => {
            // Mono feeds the front left and right channels; the centre stays silent so
            // a mono source is not louder in surround layouts than in stereo.
            m[0][0] = 1.0;
            if n_out >= 2 {
                m[1][0] = 1.0;
            }
        }
        (_, ChannelLayout::Mono) => {
            for x in m[0].iter_mut().take(n_in) {
                *x = 1.0 / n_in as f32;
            }
        }
        (
            ChannelLayout::Surround3_1 | ChannelLayout::Surround5_1 | ChannelLayout::Surround7_1,
            ChannelLayout::Stereo,
        ) => {
            // L, R, C, LFE, Ls, Rs, Lb, Rb: centre and surrounds at -3 dB, LFE dropped,
            // normalised so full scale on every channel stays at full scale.
            let (mut l, mut r) = ([0.0f32; MAX_CHANNELS], [0.0f32; MAX_CHANNELS]);
            l[0] = 1.0;
            r[1] = 1.0;
            l[2] = H;
            r[2] = H;
            for (left, right) in [(4, 5), (6, 7)] {
                if right < n_in {
                    l[left] = H;
                    r[right] = H;
                }
            }
            let norm: f32 = l.iter().sum();
            for c in 0..MAX_CHANNELS {
                m[0][c] = l[c] / norm;
                m[1][c] = r[c] / norm;
            }
        }
        _ => {
            for (i, row) in m.iter_mut().enumerate().take(n_in.min(n_out)) {
                row[i] = 1.0;
            }
        }
    }
    m
}

/// A channel matrix whose every row is one `1.0` or all zeros, as output channel
/// to source channel (`None` is silence). Identity, mono to stereo and the dropped
/// extra channels of the copy-through case are routes (audit F-24): a route copies
/// the sample instead of dotting a row of mostly zeros. The result equals the dot for
/// every finite sample (the dot only turns `-0.0` into `0.0`).
pub(crate) type Route = [Option<u8>; MAX_CHANNELS];

/// The route of `m`, or `None` when any row mixes channels or scales them.
pub(crate) fn route(m: &[[f32; MAX_CHANNELS]; MAX_CHANNELS]) -> Option<Route> {
    let mut r = [None; MAX_CHANNELS];
    for (o, row) in m.iter().enumerate() {
        let mut picked = None;
        for (c, &w) in row.iter().enumerate() {
            if w == 0.0 {
                continue;
            }
            if w != 1.0 || picked.is_some() {
                return None;
            }
            picked = u8::try_from(c).ok();
        }
        r[o] = picked;
    }
    Some(r)
}

/// Everything `prepare` allocates.
struct State {
    src_channels: usize,
    /// Frames per channel the FIFO holds.
    cap: usize,
    /// Planar FIFO: channel `c` is `fifo[c * cap..(c + 1) * cap]`. The live frames
    /// are `origin..origin + len`, frame 0 the oldest. `origin` advances instead of
    /// sliding the tail every block, and the live span is copied back to 0 only when
    /// the next write would pass `cap`.
    fifo: Box<[f32]>,
    /// First live frame in each channel.
    origin: usize,
    len: usize,
    /// Time map: master ns of the anchor, and the time of FIFO frame 0 relative to it.
    base: u64,
    head: f64,
    /// Master ns per source frame (nominal).
    dt: f64,
    /// The map has an anchor (some audio arrived since `prepare` or a restart).
    mapped: bool,
    /// Sum and count of in-tolerance timestamp errors this block (ns).
    map_err: f64,
    map_n: u32,
    /// Resampler position in FIFO frames, and whether it is locked to the wanted time.
    p: f64,
    locked: bool,
    /// The position ran past the FIFO and `head` was moved to it: the next run may be
    /// older than the map's end, and is then dropped up to the head, not mapped.
    ahead: bool,
    /// The map restarted while locked: the next lock is counted as a resync.
    relock: bool,
    /// Source frames per graph frame, nominal.
    nominal: f64,
    /// Shared with every node of the same rate pair (read-only).
    kernel: std::sync::Arc<Kernel>,
    matrix: [[f32; MAX_CHANNELS]; MAX_CHANNELS],
    /// `matrix` as a copy, when it is one ([`route`]).
    route: Option<Route>,
    /// Copy mode at equal rates (ADR-0220).
    copy: CopyMode,
}

impl State {
    fn new(
        src: AudioFormat,
        config: &AudioGraphConfig,
        max_offset: Duration,
        copy_mode: bool,
    ) -> Self {
        let rate = f64::from(src.sample_rate.hz());
        let span = config.latency + max_offset + MAX_PACKET + config.period() * 2;
        let cap = (span.as_secs_f64() * rate).ceil() as usize + 2 * TAPS + 1024;
        let src_channels = src.channels.channels().clamp(1, MAX_CHANNELS);
        let m = matrix(src.channels, config.format.channels);
        Self {
            src_channels,
            cap,
            fifo: vec![0.0; cap * src_channels].into_boxed_slice(),
            origin: 0,
            len: 0,
            base: 0,
            head: 0.0,
            dt: 1e9 / rate,
            mapped: false,
            map_err: 0.0,
            map_n: 0,
            p: 0.0,
            locked: false,
            ahead: false,
            relock: false,
            nominal: rate / f64::from(config.format.sample_rate.hz()),
            kernel: Kernel::shared(src.sample_rate, config.format.sample_rate),
            matrix: m,
            route: route(&m),
            copy: CopyMode {
                matched: copy_mode && src.sample_rate == config.format.sample_rate,
                ..CopyMode::default()
            },
        }
    }

    /// Writes the source frame `v` as output frame `f`, through the route or matrix.
    fn write_frame(&self, v: &[f32; MAX_CHANNELS], chans: &mut [&mut [f32]], f: usize) {
        if let Some(route) = &self.route {
            for (o, ch) in chans.iter_mut().enumerate() {
                ch[f] = route[o].map_or(0.0, |c| v[usize::from(c)]);
            }
        } else {
            for (o, ch) in chans.iter_mut().enumerate() {
                let row = &self.matrix[o];
                let mut acc = 0.0;
                for c in 0..self.src_channels {
                    acc += row[c] * v[c];
                }
                ch[f] = acc;
            }
        }
    }

    /// Frames `f..frames` with the sinc at `step`; stops early when a slew ends.
    /// Returns the next frame. Counts late frames into `late`.
    fn sinc_run(
        &mut self,
        chans: &mut [&mut [f32]],
        mut f: usize,
        frames: usize,
        step: f64,
        late: &mut u64,
    ) -> usize {
        let slewing = self.copy.slew_left > 0;
        let mut weights = [0.0f32; TAPS];
        while f < frames {
            let i = self.p.floor();
            let ok = i >= BEFORE as f64 && (i as usize) + AFTER < self.len;
            if ok {
                let i = i as usize;
                self.kernel.coefficients(self.p - i as f64, &mut weights);
                let mut v = [0.0f32; MAX_CHANNELS];
                for (c, v) in v.iter_mut().enumerate().take(self.src_channels) {
                    let at = c * self.cap + self.origin + i - BEFORE;
                    *v = apply(&weights, &self.fifo[at..at + TAPS]);
                }
                self.write_frame(&v, chans, f);
            } else {
                for ch in chans.iter_mut() {
                    ch[f] = 0.0;
                }
                *late += 1;
            }
            self.p += step;
            f += 1;
            // Only produced frames count toward a slew (ADR-0220 decision 4).
            if slewing && ok && !self.copy.slewed(&mut self.p) {
                break;
            }
        }
        f
    }

    /// Frames `f..frames` copied from whole FIFO frames (ADR-0220 copy mode). The
    /// position is a whole frame and steps by exactly 1.
    fn copy_run(
        &mut self,
        chans: &mut [&mut [f32]],
        f: usize,
        frames: usize,
        late: &mut u64,
    ) -> u64 {
        let mut copied = 0;
        for f in f..frames {
            let i = self.p;
            if i >= BEFORE as f64 && (i as usize) + AFTER < self.len {
                let i = i as usize;
                let mut v = [0.0f32; MAX_CHANNELS];
                for (c, v) in v.iter_mut().enumerate().take(self.src_channels) {
                    *v = self.fifo[c * self.cap + self.origin + i];
                }
                self.write_frame(&v, chans, f);
                copied += 1;
            } else {
                for ch in chans.iter_mut() {
                    ch[f] = 0.0;
                }
                *late += 1;
            }
            self.p += 1.0;
        }
        copied
    }

    /// Moves FIFO frames `from..from + n` to `to` in every channel. Indexes are
    /// logical (frame 0 is the oldest).
    fn shift(&mut self, from: usize, n: usize, to: usize) {
        if n == 0 || from == to {
            return;
        }
        let from = self.origin + from;
        let to = self.origin + to;
        for c in 0..self.src_channels {
            let base = c * self.cap;
            self.fifo
                .copy_within(base + from..base + from + n, base + to);
        }
    }

    /// Copies the live frames back to the start of each channel.
    fn compact(&mut self) {
        self.compact_with(0);
    }

    /// Copies the live frames and the `extra` frames just read after them (not yet
    /// counted in `len`) back to the start of each channel, so a run being placed
    /// moves with the frames before it.
    fn compact_with(&mut self, extra: usize) {
        if self.origin == 0 {
            return;
        }
        let end = self.origin + self.len + extra;
        for c in 0..self.src_channels {
            let base = c * self.cap;
            self.fifo.copy_within(base + self.origin..base + end, base);
        }
        self.origin = 0;
    }

    /// Drops the oldest `n` frames (`n <= len`), keeping the map and position.
    fn drop_front(&mut self, n: usize) {
        let n = n.min(self.len);
        if n == 0 {
            return;
        }
        self.origin += n;
        self.len -= n;
        self.head += n as f64 * self.dt;
        self.p -= n as f64;
    }

    /// Master time of `t` relative to the anchor, in ns.
    fn rel(&self, t: Timestamp) -> f64 {
        (i128::from(t.as_nanos()) - i128::from(self.base)) as f64
    }

    /// Places a run of `n` frames just read at FIFO frames `len..len + n`, with master
    /// time `ts` of its first frame.
    fn place(&mut self, n: usize, ts: Timestamp, discontinuity: bool, stats: &InputStats) {
        if !self.mapped {
            self.shift(self.len, n, 0);
            self.len = n;
            self.base = ts.as_nanos();
            self.head = 0.0;
            self.mapped = true;
            self.locked = false;
            self.map_err = 0.0;
            self.map_n = 0;
            return;
        }
        let expected = self.head + self.len as f64 * self.dt;
        let diff = self.rel(ts) - expected;
        let tol = MAP_TOLERANCE.as_nanos() as f64;
        let ahead = std::mem::replace(&mut self.ahead, false);
        // In tolerance: continuous, and the error steers the map. Not for a flagged
        // discontinuity a frame or more off (placed by its timestamp), nor for a run
        // behind a head the position moved (late audio: what the position passed is
        // dropped below, not mapped).
        let behind = ahead && diff <= -0.5 * self.dt;
        if diff.abs() <= tol && !behind && (!discontinuity || diff.abs() < self.dt) {
            self.map_err += diff;
            self.map_n += 1;
            self.len += n;
            return;
        }
        if diff > 0.0 {
            let gap = (diff / self.dt).round() as usize;
            if self.len + gap + n <= self.cap {
                if self.origin + self.len + gap + n > self.cap {
                    // The run just read sits at `len..len + n`: it moves too.
                    self.compact_with(n);
                }
                self.shift(self.len, n, self.len + gap);
                for c in 0..self.src_channels {
                    let at = c * self.cap + self.origin + self.len;
                    self.fifo[at..at + gap].fill(0.0);
                }
                self.len += gap + n;
                InputStats::add(&stats.gaps_filled, gap as u64);
                return;
            }
        } else if -diff <= RESTART_OVERLAP.as_nanos() as f64 {
            // Audio older than the map's end (late audio the position already passed,
            // or a run that repeats some): keep only what is new.
            let overlap = (-diff / self.dt).round() as usize;
            let keep = n.saturating_sub(overlap);
            self.shift(self.len + n - keep, keep, self.len);
            self.len += keep;
            InputStats::add(&stats.overlaps_dropped, (n - keep) as u64);
            if keep == 0 {
                // Wholly behind the head: the next run may be too, so stay on guard.
                self.ahead = ahead;
            }
            return;
        }
        // Too far off to bridge: start the map again at this run.
        InputStats::add(&stats.discarded_frames, self.len as u64);
        self.shift(self.len, n, 0);
        self.len = n;
        self.base = ts.as_nanos();
        self.head = 0.0;
        self.relock |= self.locked;
        self.locked = false;
        self.copy.cancel();
        self.map_err = 0.0;
        self.map_n = 0;
    }
}

/// One audio input in the graph: reads its stream, aligns it to the block's master
/// time with the sync offset, corrects drift and converts to the graph format.
pub struct InputNode {
    desc: NodeDescriptor,
    aligner: InputAligner,
    params: ParamReceiver<InputParams>,
}

/// The time map, steering and conversion of one audio input stream, apart from the
/// graph (audio graph spec, "Input node"). [`InputNode`] runs it on the audio thread;
/// a producer whose sound arrives on its own clock (a browser page, ADR-0106 decision
/// 3) runs it on its own thread and pushes the blocks it renders.
///
/// [`ingest`](Self::ingest) and [`render`](Self::render) never allocate: everything is
/// allocated by [`start`](Self::start).
pub struct InputAligner {
    stream: Box<dyn AudioInputStream>,
    config: AudioGraphConfig,
    max_offset: Duration,
    stats: Arc<InputStats>,
    state: Option<State>,
    /// Copy mode at equal rates (ADR-0220); only device input nodes turn it on.
    copy_mode: bool,
}

impl InputAligner {
    /// An aligner for `stream` (opened, not started) in a graph of `config`.
    /// `max_offset` is the largest delay the sync offset may ask for; the FIFO is
    /// sized for it.
    pub fn new(
        stream: Box<dyn AudioInputStream>,
        config: AudioGraphConfig,
        max_offset: Duration,
    ) -> (Self, Arc<InputStats>) {
        let stats = Arc::new(InputStats::default());
        (
            Self {
                stream,
                config,
                max_offset,
                stats: Arc::clone(&stats),
                state: None,
                copy_mode: false,
            },
            stats,
        )
    }

    /// Copies instead of resampling while the source runs at the graph rate and the
    /// steering error stays in [`COPY_BAND`] (ADR-0220). Device input nodes turn it on;
    /// producer-driven aligners (browser, guest) keep the sinc for sample-accurate
    /// alignment. Takes effect at the next [`start`](Self::start).
    pub fn set_copy_mode(&mut self, on: bool) {
        self.copy_mode = on;
    }

    /// The graph format and block size this aligner renders.
    pub fn config(&self) -> &AudioGraphConfig {
        &self.config
    }

    /// The offset in ns for `offset_ns`, clamped to what the FIFO and the latency
    /// allow.
    pub fn clamp_offset(&self, offset_ns: i64) -> f64 {
        let max = i64::try_from(self.max_offset.as_nanos()).unwrap_or(i64::MAX);
        let advance = self
            .config
            .latency
            .saturating_sub(self.config.period() + ADVANCE_MARGIN);
        let min = -i64::try_from(advance.as_nanos()).unwrap_or(i64::MAX);
        offset_ns.clamp(min, max) as f64
    }

    /// Allocates the FIFO and starts the stream. Control path.
    pub fn start(&mut self) -> Result<(), NodeError> {
        self.state = Some(State::new(
            self.stream.format(),
            &self.config,
            self.max_offset,
            self.copy_mode,
        ));
        self.stream.start().map_err(start_error)
    }

    /// Stops the stream and frees the FIFO. Control path.
    pub fn stop(&mut self) {
        self.stream.stop();
        self.state = None;
    }

    /// True between [`start`](Self::start) and [`stop`](Self::stop).
    pub fn started(&self) -> bool {
        self.state.is_some()
    }

    /// Reads everything the stream has into the FIFO and updates the time map.
    pub fn ingest(&mut self) -> Result<(), NodeError> {
        let Some(st) = self.state.as_mut() else {
            return Err(NodeError::NotReady);
        };
        let stats = &*self.stats;
        // 1. Everything the stream has, into the FIFO.
        st.map_err = 0.0;
        st.map_n = 0;
        loop {
            const MIN_ROOM: usize = 256;
            if st.cap - st.len < MIN_ROOM {
                let n = st.len.min(st.cap / 4);
                InputStats::add(&stats.discarded_frames, n as u64);
                st.drop_front(n);
            }
            let (cap, n_ch) = (st.cap, st.src_channels);
            if st.origin + st.len + MIN_ROOM > st.cap {
                st.compact();
            }
            let physical = st.origin + st.len;
            let mut views: [&mut [f32]; MAX_CHANNELS] = Default::default();
            for (view, chunk) in views.iter_mut().zip(st.fifo.chunks_exact_mut(cap)) {
                *view = &mut chunk[physical..];
            }
            let read = match self.stream.read(&mut views[..n_ch]) {
                Ok(r) => r,
                Err(e) => {
                    let e = match e {
                        AudioIoError::EndpointLost => {
                            NodeError::Permanent("audio input endpoint lost")
                        }
                        AudioIoError::FormatChanged => {
                            NodeError::Permanent("audio input format changed")
                        }
                        AudioIoError::PermissionDenied => {
                            NodeError::Permanent("audio input permission denied")
                        }
                        _ => NodeError::Backend("audio input read failed"),
                    };
                    stats.read_errors.fetch_add(1, Ordering::Relaxed);
                    return Err(e);
                }
            };
            if read.frames == 0 {
                break;
            }
            InputStats::add(&stats.frames_in, read.frames as u64);
            st.place(read.frames, read.timestamp, read.discontinuity, stats);
        }
        if st.map_n > 0 {
            st.head += MAP_GAIN * st.map_err / f64::from(st.map_n);
        }

        Ok(())
    }

    /// Writes the block of `block_time` into `chans` (the graph's channels, at least
    /// `block_frames` each), `offset` ns (from [`clamp_offset`](Self::clamp_offset))
    /// later than the stream's own time. Call [`ingest`](Self::ingest) first.
    pub fn render(&mut self, block_time: Timestamp, offset: f64, chans: &mut [&mut [f32]]) {
        let Some(st) = self.state.as_mut() else {
            for ch in chans.iter_mut() {
                ch.fill(0.0);
            }
            return;
        };
        let stats = &*self.stats;
        let frames = self.config.block_frames as usize;
        let n_out = self.config.format.channels.channels().min(chans.len());
        if !st.mapped {
            for ch in chans.iter_mut().take(n_out) {
                ch[..frames].fill(0.0);
            }
            InputStats::add(&stats.late_frames, frames as u64);
            return;
        }

        // 3. Steering: where the resampler is against where the block wants it.
        let want = st.rel(block_time) - offset;
        let wanted_p = (want - st.head) / st.dt;
        // A matched node locks and resyncs onto a whole frame and copies (ADR-0220
        // decision 5): at most half a frame of move, inside the band.
        let lock_p = if st.copy.matched {
            wanted_p.round()
        } else {
            wanted_p
        };
        if !st.locked {
            st.p = lock_p;
            st.locked = true;
            st.copy.cancel();
            if std::mem::replace(&mut st.relock, false) {
                stats.resyncs.fetch_add(1, Ordering::Relaxed);
            }
        } else {
            let err = st.head + st.p * st.dt - want;
            if err.abs() > RESYNC_THRESHOLD.as_nanos() as f64 {
                if wanted_p > st.p {
                    let skipped = (wanted_p.floor() - st.p.floor()).max(0.0) as u64;
                    InputStats::add(&stats.discarded_frames, skipped);
                }
                st.p = lock_p;
                st.copy.cancel();
                stats.resyncs.fetch_add(1, Ordering::Relaxed);
            }
        }
        let err_ns = st.head + st.p * st.dt - want;
        stats
            .error_us
            .store((err_ns / 1000.0).round() as i64 as u64, Ordering::Relaxed);
        let correction = if st.copy.matched {
            // Copy mode: no correction inside the band; outside it a one-frame slew in
            // the direction that reduces the error (decision 4). The step is
            // `1 - correction`, as for the sinc's law.
            if err_ns.abs() > COPY_BAND.as_nanos() as f64 {
                let c = SLEW.copysign(err_ns);
                if st.copy.begin_slew(1.0 - c) {
                    stats.slews.fetch_add(1, Ordering::Relaxed);
                }
            }
            if st.copy.slew_left > 0 {
                1.0 - st.copy.slew_step
            } else {
                0.0
            }
        } else {
            (err_ns * 1e-9 * STEER_GAIN).clamp(-MAX_CORRECTION, MAX_CORRECTION)
        };
        stats
            .error_ppm
            .store((correction * 1e6).round() as i64 as u64, Ordering::Relaxed);

        // 4. Resample (or copy) and map channels.
        let chans = &mut chans[..n_out];
        let mut late = 0u64;
        if st.copy.matched {
            let mut f = 0;
            if st.copy.slew_left > 0 {
                let step = st.copy.slew_step;
                f = st.sinc_run(chans, 0, frames, step, &mut late);
            }
            let copied = st.copy_run(chans, f, frames, &mut late);
            InputStats::add(&stats.copy_frames, copied);
        } else {
            let step = st.nominal * (1.0 - correction);
            st.sinc_run(chans, 0, frames, step, &mut late);
        }
        InputStats::add(&stats.late_frames, late);

        // 5. Forget what no later output frame can reach.
        let keep_from = st.p.floor() - BEFORE as f64;
        if keep_from > 0.0 {
            let n = (keep_from as usize).min(st.len);
            st.drop_front(n);
            if (keep_from as usize) > n {
                // The position ran past the FIFO (late audio): keep the map and move the
                // position with the time it stands for.
                let extra = keep_from as usize - n;
                st.head += extra as f64 * st.dt;
                st.p -= extra as f64;
                st.ahead = true;
            }
        }
    }
}
/// The descriptor of input nodes.
pub fn input_descriptor() -> NodeDescriptor {
    NodeDescriptor::new(
        NodeTypeId::new(INPUT_NODE_TYPE),
        NodeKind::Source,
        vec![],
        vec![Pin::one("out", LinkKind::Audio)],
    )
}

impl InputNode {
    /// A node for `stream` (opened, Standby) in a graph of `config`. `max_offset` is
    /// the largest delay the sync offset may ask for; the FIFO is sized for it.
    pub fn new(
        stream: Box<dyn AudioInputStream>,
        config: AudioGraphConfig,
        max_offset: Duration,
    ) -> (Self, ParamSender<InputParams>, Arc<InputStats>) {
        let (tx, rx) = channel(InputParams::NONE);
        let (mut aligner, stats) = InputAligner::new(stream, config, max_offset);
        // A device input copies at the graph rate (ADR-0220).
        aligner.set_copy_mode(true);
        (
            Self {
                desc: input_descriptor(),
                aligner,
                params: rx,
            },
            tx,
            stats,
        )
    }
}

/// The offset an input of `config` with `max_offset` applies for `offset_ns`: a delay
/// at most `max_offset`, an advance at most `latency - period - 5 ms` (audio graph
/// spec, "Offset"). The studio reports it with a sync offset measurement (ADR-0126).
/// It is the same clamp as [`InputAligner::clamp_offset`]; both use `ADVANCE_MARGIN`.
pub fn effective_offset_ns(config: &AudioGraphConfig, max_offset: Duration, offset_ns: i64) -> i64 {
    let max = i64::try_from(max_offset.as_nanos()).unwrap_or(i64::MAX);
    let advance = config
        .latency
        .saturating_sub(config.period() + ADVANCE_MARGIN);
    let min = -i64::try_from(advance.as_nanos()).unwrap_or(i64::MAX);
    offset_ns.clamp(min, max)
}

fn start_error(e: AudioIoError) -> NodeError {
    match e {
        AudioIoError::EndpointLost
        | AudioIoError::EndpointNotFound
        | AudioIoError::PermissionDenied
        | AudioIoError::FormatChanged
        | AudioIoError::FormatUnsupported => NodeError::Permanent("audio input cannot start"),
        other => NodeError::Failed(format!("audio input start failed: {other}")),
    }
}

impl<X: Runtime> Node<X> for InputNode {
    fn descriptor(&self) -> &NodeDescriptor {
        &self.desc
    }

    fn prepare(&mut self, _: &mut PrepareCtx<'_, X>) -> Result<(), NodeError> {
        self.aligner.start()
    }

    fn release(&mut self, _: &mut PrepareCtx<'_, X>) {
        self.aligner.stop();
    }

    fn process(&mut self, ctx: &mut ProcessCtx<'_, X>) -> Result<(), NodeError> {
        self.params.update();
        let offset = self.aligner.clamp_offset(self.params.get().offset_ns);
        self.aligner.ingest()?;
        // The block's time; ticks before the latency produce nothing.
        let Some(block_time) = self.aligner.config.block_time(ctx.tick()) else {
            return Ok(());
        };
        let frames = self.aligner.config.block_frames as usize;
        let format = self.aligner.config.format;
        let n_out = format.channels.channels();
        let mut out = ctx.outputs().audio(0)?;
        let mut chans: [&mut [f32]; MAX_CHANNELS] = Default::default();
        for (slot, ch) in chans.iter_mut().zip(out.channels_mut(n_out)) {
            *slot = ch;
        }
        self.aligner.render(block_time, offset, &mut chans[..n_out]);
        out.commit(format, block_time, frames)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_effective_offset_clamps_a_delay_and_an_advance() {
        // Default graph: 50 ms latency, 10 ms blocks, so at most 35 ms of advance.
        let config = AudioGraphConfig::default();
        let max = Duration::from_millis(200);
        let ms = 1_000_000;
        assert_eq!(effective_offset_ns(&config, max, 120 * ms), 120 * ms);
        assert_eq!(effective_offset_ns(&config, max, 300 * ms), 200 * ms);
        assert_eq!(effective_offset_ns(&config, max, -20 * ms), -20 * ms);
        assert_eq!(effective_offset_ns(&config, max, -100 * ms), -35 * ms);
    }

    const LAYOUTS: [ChannelLayout; 7] = [
        ChannelLayout::Mono,
        ChannelLayout::Stereo,
        ChannelLayout::Surround3_1,
        ChannelLayout::Surround5_1,
        ChannelLayout::Surround7_1,
        ChannelLayout::Discrete(3),
        ChannelLayout::Discrete(8),
    ];

    /// The dot that a route replaces, for one frame of `v`.
    fn dot(
        m: &[[f32; MAX_CHANNELS]; MAX_CHANNELS],
        v: &[f32; MAX_CHANNELS],
    ) -> [f32; MAX_CHANNELS] {
        let mut out = [0.0; MAX_CHANNELS];
        for (o, row) in m.iter().enumerate() {
            let mut acc = 0.0;
            for c in 0..MAX_CHANNELS {
                acc += row[c] * v[c];
            }
            out[o] = acc;
        }
        out
    }

    #[test]
    fn copies_mixes_and_scales_get_the_right_route() {
        use ChannelLayout::*;
        let r = |a, b| route(&matrix(a, b));
        assert!(r(Stereo, Stereo).is_some());
        assert!(r(Mono, Stereo).is_some());
        assert!(r(Mono, Surround5_1).is_some());
        assert!(r(Discrete(3), Stereo).is_some());
        assert!(r(Stereo, Mono).is_none(), "a downmix scales by 1/2");
        assert!(
            r(Surround5_1, Stereo).is_none(),
            "a fold-down mixes channels"
        );
        let mono = r(Mono, Stereo).unwrap_or_default();
        assert_eq!(&mono[..3], &[Some(0), Some(0), None]);
    }

    #[test]
    fn a_route_equals_the_dot_for_finite_samples() {
        // A fixed pseudo-random walk over finite values, small and large, both signs.
        let mut x: u32 = 0x9e37_79b9;
        let mut next = || {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            let v = f32::from_bits((x & 0x807f_ffff) | 0x3f00_0000) * 4.0;
            if v == 0.0 { 1.0 } else { v }
        };
        for from in LAYOUTS {
            for to in LAYOUTS {
                let m = matrix(from, to);
                let Some(route) = route(&m) else { continue };
                for _ in 0..64 {
                    let mut v = [0.0f32; MAX_CHANNELS];
                    for s in v.iter_mut().take(from.channels().min(MAX_CHANNELS)) {
                        *s = next();
                    }
                    let want = dot(&m, &v);
                    for o in 0..MAX_CHANNELS {
                        let got = route[o].map_or(0.0, |c| v[usize::from(c)]);
                        assert_eq!(
                            got.to_bits(),
                            want[o].to_bits(),
                            "{from:?} -> {to:?} row {o}"
                        );
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod copy_mode_tests {
    use super::*;

    #[test]
    fn a_slew_moves_one_whole_frame_and_ends_on_it() {
        for (dir, end) in [(1.0, 101.0), (-1.0, 99.0)] {
            let mut copy = CopyMode {
                matched: true,
                ..CopyMode::default()
            };
            assert!(copy.begin_slew(1.0 + dir * SLEW));
            assert!(!copy.begin_slew(1.0), "a running slew is not restarted");
            let mut p = 100.0 - SLEW_FRAMES as f64;
            let mut frames = 0;
            loop {
                p += copy.slew_step;
                frames += 1;
                if !copy.slewed(&mut p) {
                    break;
                }
            }
            assert_eq!(frames, SLEW_FRAMES);
            assert_eq!(p, end);
            assert_eq!(p.fract(), 0.0);
            assert_eq!(copy.slew_left, 0);
        }
    }
}

#[cfg(test)]
mod fifo_tests {
    use super::*;

    /// Writes `n` frames of `value(channel, frame)` where a read puts them (after the
    /// live frames) and places them as a run at master time `ts`, as `ingest` does.
    fn deliver(
        st: &mut State,
        n: usize,
        value: impl Fn(usize, usize) -> f32,
        ts: u64,
        stats: &InputStats,
    ) {
        for c in 0..st.src_channels {
            let at = c * st.cap + st.origin + st.len;
            for (i, s) in st.fifo[at..at + n].iter_mut().enumerate() {
                *s = value(c, i);
            }
        }
        st.place(n, Timestamp::from_nanos(ts), false, stats);
    }

    /// Logical FIFO frame `k` of channel `c`.
    fn frame(st: &State, c: usize, k: usize) -> f32 {
        st.fifo[c * st.cap + st.origin + k]
    }

    #[test]
    fn a_gap_past_the_fifo_end_keeps_the_run_just_read() {
        let config = AudioGraphConfig::default();
        let stats = InputStats::default();
        let mut st = State::new(AudioFormat::STEREO_48K, &config, Duration::ZERO, false);
        let cap = st.cap;
        let base = 1_000_000_000u64;
        // Run A fills most of the FIFO; the position consumes all but its last 100
        // frames, so the live span starts near the end.
        let a = cap - 2_000;
        let old = |c: usize| -1.0 - c as f32;
        deliver(&mut st, a, |c, _| old(c), base, &stats);
        st.drop_front(a - 100);
        assert_eq!((st.origin, st.len), (a - 100, 100));
        // `ingest` does not compact before this read: 256 frames of room remain.
        assert!(st.origin + st.len + 256 <= cap);

        // Run B: distinct values, 1500 frames (31.25 ms) after A's end, so the gap
        // pushes the run past `cap` and the FIFO is compacted while placing it.
        let (gap, n) = (1_500, 1_000);
        assert!(st.origin + st.len + gap + n > cap);
        let ts = base + ((a + gap) as f64 * st.dt).round() as u64;
        let new = |c: usize, i: usize| (c * 10_000 + i + 1) as f32;
        deliver(&mut st, n, new, ts, &stats);

        assert_eq!(st.origin, 0);
        assert_eq!(st.len, 100 + gap + n);
        assert_eq!(stats.read().gaps_filled, gap as u64);
        for c in 0..st.src_channels {
            for k in 0..100 {
                assert_eq!(frame(&st, c, k), old(c), "channel {c} frame {k}");
            }
            for k in 100..100 + gap {
                assert_eq!(frame(&st, c, k), 0.0, "channel {c} gap frame {k}");
            }
            for i in 0..n {
                let k = 100 + gap + i;
                assert_eq!(frame(&st, c, k), new(c, i), "channel {c} run frame {i}");
            }
        }
    }
}
