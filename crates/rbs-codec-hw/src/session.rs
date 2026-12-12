//! The encoder session logic, over a small [`Engine`] trait that each hardware
//! adapter implements. Everything here is plain Rust, so the port contract
//! (ordering, keyframes, `Busy`, refusals, errors) is tested with a fake engine on
//! machines without the hardware.
//!
//! Each submitted frame takes the next of [`Engine::slots`] slots (for example one
//! input buffer and one bitstream buffer). Slots are taken and their bitstreams read
//! strictly in submission order. Without B-frames each bitstream holds its own slot's
//! picture. An engine with a [`Engine::reorder_depth`] may put another in-flight frame's
//! picture into a bitstream (ADR-0211): the session then labels each packet by the
//! token the engine reports, derives its `dts`, and frees a slot only once its
//! bitstream was read and its own frame's picture came out.

use rbs_codec::{EncodeError, EncoderChange, RateControl, VideoEncoder};
use rbs_core::media::{
    Bytes, CodecId, EncodedPacket, FramePayload, MemoryKind, PictureId, StreamDescriptor,
    StreamParams, SystemFrame, VideoFormat, VideoFrame,
};
use rbs_core::time::Timestamp;

use crate::SessionStats;
use crate::plan::{self, Rc};

/// A failure inside the engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineError {
    /// The encoder cannot take more work now. From `encode` the frame is not
    /// consumed; from `output` without waiting it means "not finished yet".
    Busy,
    /// The device is gone.
    DeviceLost,
    /// The device refused a parameter (for example a rate-control change).
    Unsupported,
    /// Any other failure: the API call and its status.
    Failed(&'static str, i64),
    /// The engine produced something the session cannot use (for example a reordered
    /// frame); the session cannot continue.
    Broken(&'static str),
}

impl EngineError {
    fn into_encode(self) -> EncodeError {
        match self {
            EngineError::Busy => EncodeError::Busy,
            EngineError::DeviceLost => EncodeError::DeviceLost,
            EngineError::Unsupported => EncodeError::Unsupported,
            EngineError::Failed(call, status) => EncodeError::Failed {
                reason: format!("{call} failed with status {status}"),
                recoverable: false,
            },
            EngineError::Broken(what) => EncodeError::Failed {
                reason: what.into(),
                recoverable: false,
            },
        }
    }
}

/// One finished picture.
#[derive(Debug)]
pub struct Output {
    /// Encoded picture (exact size; the one payload allocation per packet).
    pub data: Vec<u8>,
    /// IDR picture.
    pub keyframe: bool,
    /// The token passed to [`Engine::encode`].
    pub token: u64,
}

/// What the session needs from an encoder device. Slots are `0..slots()`.
///
/// The session calls `upload` then `encode` for slot `n`, and `output` for slots in
/// the same order, never touching a slot again before its output was taken. An
/// engine whose driver holds its own queue (AMF `SubmitInput`/`QueryOutput`, QSV
/// sync points) may use the slot only for its input buffer and return the next
/// picture of its queue from `output`: the session checks the token, so a picture
/// out of order ends the session instead of being mislabelled. `encode` returning
/// [`EngineError::Busy`] while slots are free leaves the frame unconsumed; the
/// caller drains (which polls, it waits only when every slot is in flight) and
/// submits again.
pub trait Engine: Send {
    /// Frames in flight before `submit` returns `Busy`, at least 1. Read once when
    /// the session is created, so an engine may pick it at run time (for example
    /// the queue depth the driver accepted).
    fn slots(&self) -> usize;

    /// How many places after its submission place a picture may come out (ADR-0211):
    /// 0 when pictures come out in submission order (no B-frames, or AV1, whose
    /// temporal units are in display order), else the B-frame count. Read once when
    /// the session is created. At most [`max_b_frames_for_slots`] of [`Engine::slots`].
    /// With a depth, the picture in a slot's bitstream may be another in-flight frame's
    /// (named by its token), and `output` must never block on a picture the engine
    /// still holds back for reordering.
    fn reorder_depth(&self) -> u32 {
        0
    }

    /// Whether a slot's input buffer still holds the uploaded pixels after its picture
    /// was encoded and read, so the session may encode the same picture from it again
    /// without `upload` (ADR-0146). Read once when the session is created. `true` only
    /// after the bit-exact hardware test of ADR-0146 decision 4 passed for the engine.
    fn keeps_input(&self) -> bool {
        false
    }

    /// Checks that `slot`'s input buffer may be written or encoded now. Called first
    /// for every frame: before `upload` when the frame is copied, before `encode` when
    /// the slot already holds its picture. `Busy` leaves the frame unconsumed and
    /// the slot unchanged. Not called for a slot that is in flight.
    fn prepare(&mut self, _slot: usize) -> Result<(), EngineError> {
        Ok(())
    }

    /// Copies `frame` into the input buffer of `slot`. Not called for a slot that is
    /// in flight.
    fn upload(&mut self, slot: usize, frame: &SystemFrame) -> Result<(), EngineError>;

    /// Makes `slot` read the exported native `frame` in place (ADR-0147 decision 7): the
    /// engine imports the surface once and caches it, and waits on the frame's sync on
    /// the GPU before the encoder reads. Called instead of [`Engine::upload`] for a
    /// session opened with a native memory kind. The session keeps a share of `frame`
    /// until the slot's output was taken, so the engine must be done reading the surface
    /// when `output` returns it (and when `encode` fails). Not called for a slot that is
    /// in flight. The default refuses: system memory only.
    fn attach_native(&mut self, _slot: usize, _frame: &VideoFrame) -> Result<(), EngineError> {
        Err(EngineError::Unsupported)
    }

    /// Queues `slot` for encoding; `token` comes back in its [`Output`]. `idr` forces
    /// an IDR picture with parameter sets.
    fn encode(&mut self, slot: usize, token: u64, idr: bool) -> Result<(), EngineError>;

    /// The output of `slot`, which is in flight. With `wait == false`, `Ok(None)` when
    /// the picture is not finished yet; with `wait == true`, blocks until it is. An
    /// engine without a reliable non-blocking read may, with `wait == false`, block
    /// briefly on a picture that a newer one follows (NVENC) and return `Ok(None)`
    /// for the newest.
    fn output(&mut self, slot: usize, wait: bool) -> Result<Option<Output>, EngineError>;

    /// Tells the encoder no more input follows for now, so every queued picture
    /// finishes.
    fn end_of_stream(&mut self) -> Result<(), EngineError>;

    /// Applies a new rate control of the same mode.
    fn set_rate_control(&mut self, rc: Rc) -> Result<(), EngineError>;
}

/// The most B-frames a session with `slots` slots supports (ADR-0211 decision 6): with
/// at most this many, a frame's picture is ready `depth + 1` submissions later while
/// slots remain free, so `drain` never waits on a held-back picture.
pub const fn max_b_frames_for_slots(slots: usize) -> u32 {
    let n = slots.saturating_sub(2) / 2;
    if n > u32::MAX as usize {
        u32::MAX
    } else {
        n as u32
    }
}

#[derive(Debug, Default)]
struct Slot {
    pts: Timestamp,
    token: u64,
    /// The slot's bitstream was read (ADR-0211 decision 4).
    read: bool,
    /// The picture of the slot's own frame came out.
    out: bool,
    /// The picture the slot's input buffer holds (ADR-0146): `NONE` before an upload
    /// starts, the frame's id once it returned `Ok`, whatever `encode` does next.
    picture: PictureId,
    /// The native frame the encoder reads in place, held until the slot's output was
    /// taken (ADR-0147 decision 7). Dropping it only hands a ring slot back.
    held: Option<VideoFrame>,
}

/// Set to a non-empty value other than `0`, every frame is copied even where the
/// engine could reuse its input (ADR-0146 A/B measurements). Read once per session.
pub const ENCODER_COPY_ALWAYS_ENV: &str = "RBS_ENCODER_COPY_ALWAYS";

fn copy_always() -> bool {
    std::env::var_os(ENCODER_COPY_ALWAYS_ENV).is_some_and(|v| !v.is_empty() && v != "0")
}

/// A session over an engine. Implements the encoder port.
pub struct Session<E: Engine> {
    engine: E,
    stream: StreamDescriptor,
    codec: CodecId,
    format: VideoFormat,
    rate_control: RateControl,
    dynamic_bitrate: bool,
    slots: Box<[Slot]>,
    /// Where input frames live: system memory, or the native kind the engine reads in
    /// place (ADR-0147).
    memory: MemoryKind,
    /// The engine keeps its input and copies are not forced (ADR-0146).
    reuse: bool,
    /// [`Engine::reorder_depth`], read once.
    depth: u32,
    /// One frame interval at the configured rate, for the `dts` of the first `depth`
    /// packets.
    interval: std::time::Duration,
    /// Timestamp of the first frame submitted.
    first_pts: Option<Timestamp>,
    /// Timestamps of the latest submitted frames, frame `t` at `t mod len`, twice the
    /// slots long: a packet's dts names a frame up to `slots + depth` frames before
    /// the newest, whose slot may already be reused (ADR-0211 decision 3).
    times: Box<[Timestamp]>,
    /// Oldest slot in flight (not yet free).
    head: usize,
    /// Slots in flight (submitted, not yet free).
    in_flight: usize,
    /// Next slot whose bitstream is read.
    read_head: usize,
    /// Bitstreams read so far: the index of the next packet.
    reads: u64,
    next_token: u64,
    last_pts: Option<Timestamp>,
    keyframe_pending: bool,
    /// Set once the session cannot continue; every later call returns it.
    broken: Option<EncodeError>,
    stats: SessionStats,
}

impl<E: Engine> Session<E> {
    /// A session over `engine`, which was opened for `format` and `rate_control`.
    pub fn new(
        engine: E,
        codec: CodecId,
        format: VideoFormat,
        rate_control: RateControl,
        dynamic_bitrate: bool,
        stream: StreamDescriptor,
    ) -> Self {
        let slots = (0..engine.slots().max(1))
            .map(|_| Slot::default())
            .collect::<Vec<_>>()
            .into_boxed_slice();
        let reuse = engine.keeps_input() && !copy_always();
        let depth = engine.reorder_depth();
        let times = vec![Timestamp::ZERO; 2 * slots.len()].into_boxed_slice();
        let interval = match stream.params {
            StreamParams::Video { frame_rate, .. } => frame_rate.frame_duration(),
            _ => std::time::Duration::ZERO,
        };
        Self {
            engine,
            stream,
            codec,
            format,
            rate_control,
            dynamic_bitrate,
            slots,
            memory: MemoryKind::System,
            reuse,
            depth,
            interval,
            first_pts: None,
            times,
            head: 0,
            in_flight: 0,
            read_head: 0,
            reads: 0,
            next_token: 0,
            last_pts: None,
            keyframe_pending: true,
            broken: None,
            stats: SessionStats::default(),
        }
    }

    /// The session takes exported native frames of `memory` instead of system memory
    /// (ADR-0147): the engine was opened for that kind and reads each frame in place
    /// through [`Engine::attach_native`].
    #[must_use]
    pub fn with_memory(mut self, memory: MemoryKind) -> Self {
        self.memory = memory;
        self
    }

    /// Counters of this session.
    pub fn stats(&self) -> SessionStats {
        self.stats
    }

    /// The engine.
    pub fn engine(&self) -> &E {
        &self.engine
    }

    /// `index` (below twice the slot count) wrapped into the ring, without a division.
    fn wrap(&self, index: usize) -> usize {
        if index >= self.slots.len() {
            index - self.slots.len()
        } else {
            index
        }
    }

    fn check(&self) -> Result<(), EncodeError> {
        match &self.broken {
            Some(e) => Err(e.clone()),
            None => Ok(()),
        }
    }

    /// Converts an engine error, remembering it when the session cannot continue.
    fn fail(&mut self, e: EngineError) -> EncodeError {
        let e = e.into_encode();
        if !e.is_recoverable() {
            self.broken = Some(e.clone());
            self.forget_pictures();
        }
        e
    }

    /// No slot is trusted to hold a picture any more (ADR-0146).
    fn forget_pictures(&mut self) {
        for slot in &mut self.slots {
            slot.picture = PictureId::NONE;
        }
    }

    /// The slot that holds frame `token`, if that frame is still in flight.
    fn slot_of(&self, token: u64) -> Option<usize> {
        let n = self.slots.len() as u64;
        // Frames `next_token - in_flight .. next_token` hold the slots in flight.
        if token >= self.next_token || token.saturating_add(self.in_flight as u64) < self.next_token
        {
            return None;
        }
        // Slots are taken in ring order, one per submitted frame: frame `t` is in slot
        // `t mod slots`. The slot count is fixed, so this division is cheap and constant.
        let slot = usize::try_from(token % n).ok()?;
        (self.slots[slot].token == token).then_some(slot)
    }

    /// The decode time of the next packet (ADR-0211 decision 3): the timestamp of the
    /// frame submitted `depth` frames before it, or before the first frame by whole
    /// frame intervals.
    fn next_dts(&self) -> Option<Timestamp> {
        let depth = u64::from(self.depth);
        if self.reads >= depth {
            let token = self.reads - depth;
            let len = self.times.len() as u64;
            if token.saturating_add(len) < self.next_token {
                return None;
            }
            return usize::try_from(token % len).ok().map(|i| self.times[i]);
        }
        let first = self.first_pts?;
        let before = u32::try_from(depth - self.reads).ok()?;
        Some(first - self.interval * before)
    }

    /// Takes the picture in the next bitstream to read. `Ok(false)` when it is not
    /// ready.
    fn take_one(&mut self, out: &mut Vec<EncodedPacket>, wait: bool) -> Result<bool, EncodeError> {
        let slot = self.read_head;
        let output = match self.engine.output(slot, wait) {
            Ok(Some(o)) => o,
            Ok(None) if !wait => return Ok(false),
            Ok(None) => return Err(self.fail(EngineError::Broken("encoder returned no picture"))),
            Err(EngineError::Busy) if !wait => return Ok(false),
            // A lock that fails leaves the picture unread; retrying it would repeat
            // the failure forever, so the session ends (only device loss keeps its
            // own error).
            Err(EngineError::DeviceLost) => return Err(self.fail(EngineError::DeviceLost)),
            Err(EngineError::Failed(call, status)) => {
                return Err(self.fail(EngineError::Failed(call, status)));
            }
            Err(_) => return Err(self.fail(EngineError::Broken("reading a picture failed"))),
        };
        // Without reordering the picture must be the slot's own frame; with it, any
        // in-flight frame whose picture has not come out yet (ADR-0211 decision 2).
        let own = match self.slot_of(output.token) {
            Some(own) if self.depth > 0 || own == slot => own,
            _ => return Err(self.fail(EngineError::Broken("encoder output out of order"))),
        };
        if self.slots[own].out {
            return Err(self.fail(EngineError::Broken("encoder output out of order")));
        }
        let pts = self.slots[own].pts;
        let dts = if self.depth == 0 {
            Some(pts)
        } else {
            self.next_dts()
        };
        let Some(dts) = dts else {
            return Err(self.fail(EngineError::Broken("encoder output out of order")));
        };
        // A dts above the pts means the picture came out later than the depth allows:
        // the packet would be mislabelled, so the session ends (`DtsAfterPts`).
        let packet = EncodedPacket::new(
            self.codec,
            self.stream.bitstream,
            pts,
            dts,
            output.keyframe,
            Bytes::from(output.data),
        )
        .map_err(|_| self.fail(EngineError::Broken("encoder output out of order")))?;
        self.slots[slot].read = true;
        self.read_head = self.wrap(self.read_head + 1);
        self.reads += 1;
        // The encoder is done with this frame's input: hand its native surface back.
        self.slots[own].out = true;
        drop(self.slots[own].held.take());
        // A slot is free once its bitstream was read and its own picture came out.
        while self.in_flight > 0 && self.slots[self.head].read && self.slots[self.head].out {
            self.slots[self.head].read = false;
            self.slots[self.head].out = false;
            self.head = self.wrap(self.head + 1);
            self.in_flight -= 1;
        }
        out.push(packet);
        self.stats.packets += 1;
        Ok(true)
    }

    /// Keeps the timestamp of the frame being submitted (token `next_token`).
    fn record_time(&mut self, pts: Timestamp) {
        let len = self.times.len() as u64;
        if let Ok(i) = usize::try_from(self.next_token % len) {
            self.times[i] = pts;
        }
    }

    /// Bitstreams submitted and not read yet.
    fn unread(&self) -> u64 {
        self.next_token - self.reads
    }
}

impl<E: Engine> VideoEncoder for Session<E> {
    fn stream(&self) -> &StreamDescriptor {
        &self.stream
    }

    fn max_frames_held(&self) -> usize {
        // System frames are copied in `submit`; native frames are held until their slot's
        // output was taken, so every slot may hold one (ADR-0147 decision 4).
        if self.memory == MemoryKind::System {
            0
        } else {
            self.slots.len()
        }
    }

    fn submit(&mut self, frame: &VideoFrame) -> Result<(), EncodeError> {
        self.check()?;
        let system = match frame.payload() {
            FramePayload::System(system) if self.memory == MemoryKind::System => {
                if *system.format() != self.format {
                    return Err(EncodeError::InvalidInput(
                        "frame format differs from the session format".into(),
                    ));
                }
                Some(system)
            }
            FramePayload::Native { .. }
                if self.memory != MemoryKind::System
                    && frame.is_exported()
                    && frame.memory_kind() == self.memory =>
            {
                None
            }
            _ => {
                return Err(EncodeError::InvalidInput(format!(
                    "the session takes {} frames",
                    self.memory
                )));
            }
        };
        if *frame.format() != self.format {
            return Err(EncodeError::InvalidInput(
                "frame format differs from the session format".into(),
            ));
        }
        let pts = frame.timestamp();
        if self.last_pts.is_some_and(|last| pts <= last) {
            return Err(EncodeError::InvalidInput(
                "frame timestamp is not after the previous frame".into(),
            ));
        }
        if self.in_flight == self.slots.len() {
            return Err(EncodeError::Busy);
        }
        let slot = self.wrap(self.head + self.in_flight);
        if let Err(e) = self.engine.prepare(slot) {
            return Err(self.fail(e));
        }
        // ADR-0146: a slot that holds this frame's picture is encoded again as it is.
        let picture = frame.picture();
        let Some(system) = system else {
            // ADR-0147: the encoder reads the exported surface in place; no copy.
            let Some(held) = frame.share() else {
                return Err(EncodeError::InvalidInput(
                    "native frame is not shared".into(),
                ));
            };
            self.slots[slot].picture = PictureId::NONE;
            if let Err(e) = self.engine.attach_native(slot, frame) {
                return Err(self.fail(e));
            }
            let token = self.next_token;
            if let Err(e) = self.engine.encode(slot, token, self.keyframe_pending) {
                return Err(self.fail(e));
            }
            self.slots[slot].held = Some(held);
            self.first_pts.get_or_insert(pts);
            self.record_time(pts);
            self.slots[slot].pts = pts;
            self.slots[slot].token = token;
            self.next_token += 1;
            self.in_flight += 1;
            self.last_pts = Some(pts);
            self.keyframe_pending = false;
            self.stats.submitted += 1;
            self.stats.native += 1;
            return Ok(());
        };
        if self.reuse && !picture.is_none() && self.slots[slot].picture == picture {
            self.stats.reused += 1;
        } else {
            self.slots[slot].picture = PictureId::NONE;
            if let Err(e) = self.engine.upload(slot, system) {
                return Err(self.fail(e));
            }
            self.slots[slot].picture = picture;
            self.stats.copied += 1;
        }
        let token = self.next_token;
        if let Err(e) = self.engine.encode(slot, token, self.keyframe_pending) {
            return Err(self.fail(e));
        }
        self.first_pts.get_or_insert(pts);
        self.record_time(pts);
        self.slots[slot].pts = pts;
        self.slots[slot].token = token;
        self.next_token += 1;
        self.in_flight += 1;
        self.last_pts = Some(pts);
        self.keyframe_pending = false;
        self.stats.submitted += 1;
        Ok(())
    }

    fn drain(&mut self, out: &mut Vec<EncodedPacket>) -> Result<(), EncodeError> {
        self.check()?;
        // With every slot in flight, wait for the next picture so that `submit` has
        // room again (the `Busy` contract). Its bitstream was queued at least
        // `SLOTS - depth` frames ago, more than the `depth + 1` a held-back picture
        // needs (`max_b_frames_for_slots`), so it is ready and on real hardware long
        // finished: the wait is a formality. With reordering one read may not free
        // the oldest slot yet, so read until one is free.
        while self.in_flight == self.slots.len() && self.unread() > 0 {
            self.take_one(out, true)?;
        }
        while self.unread() > 0 {
            if !self.take_one(out, false)? {
                break;
            }
        }
        Ok(())
    }

    fn reconfigure(&mut self, change: &EncoderChange) -> Result<(), EncodeError> {
        self.check()?;
        match change {
            EncoderChange::RequestKeyframe => {
                self.keyframe_pending = true;
                Ok(())
            }
            EncoderChange::Bitrate(rc) => {
                let same_mode = rc.name() == self.rate_control.name();
                if !self.dynamic_bitrate
                    || !same_mode
                    || matches!(rc, RateControl::ConstantQuality { .. })
                {
                    return Err(EncodeError::Unsupported);
                }
                let mapped = plan::rate_control(rc).map_err(EncodeError::InvalidInput)?;
                match self.engine.set_rate_control(mapped) {
                    Ok(()) => {
                        self.rate_control = *rc;
                        Ok(())
                    }
                    Err(EngineError::Unsupported) => Err(EncodeError::Unsupported),
                    Err(e) => Err(self.fail(e)),
                }
            }
            _ => Err(EncodeError::Unsupported),
        }
    }

    fn flush(&mut self, out: &mut Vec<EncodedPacket>) -> Result<(), EncodeError> {
        self.check()?;
        // The stream may go on after a flush; start it again with an IDR so it is
        // decodable from there.
        self.keyframe_pending = true;
        self.forget_pictures();
        if self.unread() == 0 {
            return Ok(());
        }
        if let Err(e) = self.engine.end_of_stream() {
            return Err(self.fail(e));
        }
        while self.unread() > 0 {
            self.take_one(out, true)?;
        }
        if self.in_flight > 0 {
            // Every bitstream was read, so every picture came out: a slot still in
            // flight means the engine returned a picture twice or lost one.
            return Err(self.fail(EngineError::Broken("encoder lost a picture")));
        }
        Ok(())
    }
}

#[cfg(test)]
mod fake {
    //! A fake engine: pictures finish after a configurable number of `output` polls,
    //! keyframes follow the GOP and IDR requests like a hardware encoder with picture
    //! type decision. With `b_frames` it holds frames back and codes them like NVENC
    //! in synchronous mode (ADR-0211): each bitstream queued gets the next picture in
    //! coding order, which may be another slot's frame.

    use std::collections::VecDeque;

    use super::*;

    /// Scripted behaviour of a fake engine.
    #[derive(Debug, Clone, Default)]
    pub(crate) struct Script {
        /// Polls with `wait == false` a picture needs before it is finished.
        pub latency: u32,
        /// `encode` calls (by token) that fail with this error once.
        pub encode_errors: Vec<(u64, EngineError)>,
        /// Fail every `output` call with this error.
        pub output_error: Option<EngineError>,
        /// Return outputs with swapped tokens (as if frames were reordered).
        pub reorder: bool,
        /// `set_rate_control` fails with this error.
        pub rate_error: Option<EngineError>,
        /// The engine keeps its input after encoding (ADR-0146). Without it, an
        /// encode from a slot with no fresh upload panics.
        pub keeps_input: bool,
        /// `prepare` calls (counted from 0) that return `Busy`.
        pub prepare_busy: Vec<u64>,
        /// B-frames between reference frames: frames are held back and coded as
        /// `P B B ..` (H.264 and HEVC order).
        pub b_frames: u32,
        /// With `b_frames`, held-back frames still come out in display order (AV1
        /// temporal units); the engine then declares no reordering.
        pub display_order: bool,
        /// Code held-back B-frames last first, the worst order for `b_frames` (a
        /// picture comes out up to `b_frames` places late, as with B-frame pyramids).
        pub reverse_b: bool,
        /// Declare this reorder depth instead of `b_frames`.
        pub declared_depth: Option<u32>,
    }

    #[derive(Debug, Clone, Copy, Default)]
    struct Pending {
        /// The slot's bitstream is queued and not read yet.
        busy: bool,
        /// A picture was coded into the bitstream.
        ready: bool,
        polls: u32,
        /// Token, keyframe, input slot and first luma byte of the coded picture.
        token: u64,
        keyframe: bool,
        source: usize,
        picture: u8,
        /// First luma byte of the picture in the input buffer, if it holds one.
        held: Option<u8>,
        /// The input was encoded and its picture has not come out yet.
        input_busy: bool,
        /// Token of the slot's last encode.
        input_token: u64,
        input_keyframe: bool,
    }

    /// The fake engine.
    #[derive(Debug)]
    pub(crate) struct FakeEngine {
        script: Script,
        gop: u32,
        since_idr: u32,
        slots: [Pending; FAKE_SLOTS],
        /// Bitstreams waiting for a picture, in queue order.
        queue: VecDeque<usize>,
        /// Input slots held back as B-frames, in display order.
        waiting: Vec<usize>,
        /// Calls of `end_of_stream`.
        pub eos: u32,
        /// Last rate control applied.
        pub rc: Option<Rc>,
        /// Calls of `prepare`.
        pub prepares: u64,
    }

    impl FakeEngine {
        pub fn new(gop: u32, script: Script) -> Self {
            Self {
                script,
                gop,
                since_idr: 0,
                slots: [Pending::default(); FAKE_SLOTS],
                queue: VecDeque::new(),
                waiting: Vec::new(),
                eos: 0,
                rc: None,
                prepares: 0,
            }
        }

        /// Codes the frame in input slot `source` into the oldest queued bitstream.
        fn code(&mut self, source: usize) {
            let bits = self.queue.pop_front().expect("a bitstream for every frame");
            let input = self.slots[source];
            let s = &mut self.slots[bits];
            s.ready = true;
            s.token = input.input_token;
            s.keyframe = input.input_keyframe;
            s.source = source;
            s.picture = input.held.unwrap_or_default();
        }

        fn code_waiting(&mut self) {
            let mut waiting = std::mem::take(&mut self.waiting);
            if self.script.reverse_b {
                waiting.reverse();
            }
            for source in waiting {
                self.code(source);
            }
        }
    }

    /// Slots of the fake engine.
    pub(crate) const FAKE_SLOTS: usize = 8;

    impl Engine for FakeEngine {
        fn slots(&self) -> usize {
            FAKE_SLOTS
        }

        fn reorder_depth(&self) -> u32 {
            match self.script.declared_depth {
                Some(d) => d,
                None if self.script.display_order => 0,
                None => self.script.b_frames,
            }
        }

        fn keeps_input(&self) -> bool {
            self.script.keeps_input
        }

        fn prepare(&mut self, slot: usize) -> Result<(), EngineError> {
            let s = &self.slots[slot];
            assert!(!s.busy && !s.input_busy, "prepare of a slot in flight");
            let call = self.prepares;
            self.prepares += 1;
            if self.script.prepare_busy.contains(&call) {
                return Err(EngineError::Busy);
            }
            Ok(())
        }

        fn upload(&mut self, slot: usize, frame: &SystemFrame) -> Result<(), EngineError> {
            let s = &self.slots[slot];
            assert!(!s.busy && !s.input_busy, "upload into a slot in flight");
            let (luma, _) = frame.plane(0).ok_or(EngineError::Broken("no luma"))?;
            self.slots[slot].held = luma.first().copied();
            Ok(())
        }

        fn attach_native(&mut self, slot: usize, frame: &VideoFrame) -> Result<(), EngineError> {
            let s = &self.slots[slot];
            assert!(!s.busy && !s.input_busy, "attach to a slot in flight");
            assert!(frame.is_exported(), "attach of a frame no exporter built");
            self.slots[slot].held = Some(0xAA);
            Ok(())
        }

        fn encode(&mut self, slot: usize, token: u64, idr: bool) -> Result<(), EngineError> {
            if let Some(i) = self
                .script
                .encode_errors
                .iter()
                .position(|(t, _)| *t == token)
            {
                return Err(self.script.encode_errors.remove(i).1);
            }
            let s = &mut self.slots[slot];
            assert!(
                s.held.is_some() && !s.busy && !s.input_busy,
                "encode without a picture"
            );
            let keyframe = idr || self.since_idr + 1 >= self.gop;
            self.since_idr = if keyframe { 0 } else { self.since_idr + 1 };
            s.busy = true;
            s.ready = false;
            s.polls = 0;
            s.input_busy = true;
            s.input_token = token;
            s.input_keyframe = keyframe;
            self.queue.push_back(slot);
            let b = self.script.b_frames as usize;
            if keyframe || b == 0 {
                // An IDR closes the mini-GOP: frames held back are coded first.
                self.code_waiting();
                self.code(slot);
            } else if self.waiting.len() < b {
                self.waiting.push(slot);
            } else if self.script.display_order {
                self.code_waiting();
                self.code(slot);
            } else {
                // The reference frame first, then the B-frames before it.
                self.code(slot);
                self.code_waiting();
            }
            Ok(())
        }

        fn output(&mut self, slot: usize, wait: bool) -> Result<Option<Output>, EngineError> {
            if let Some(e) = &self.script.output_error {
                return Err(e.clone());
            }
            let latency = self.script.latency;
            let s = &mut self.slots[slot];
            assert!(s.busy, "output of a slot not in flight");
            if !s.ready {
                if wait {
                    return Err(EngineError::Broken("waited on a held-back picture"));
                }
                return Ok(None);
            }
            if !wait && s.polls < latency {
                s.polls += 1;
                return Ok(None);
            }
            s.busy = false;
            s.ready = false;
            let (token, keyframe, picture, source) = (s.token, s.keyframe, s.picture, s.source);
            let input = &mut self.slots[source];
            assert!(input.input_busy, "a picture came out twice");
            input.input_busy = false;
            if !self.script.keeps_input {
                // An engine that does not keep its input: the next encode needs an upload.
                input.held = None;
            }
            let token = if self.script.reorder {
                token + 1
            } else {
                token
            };
            Ok(Some(Output {
                data: vec![0, 0, 0, 1, if keyframe { 0x65 } else { 0x41 }, picture],
                keyframe,
                token,
            }))
        }

        fn end_of_stream(&mut self) -> Result<(), EngineError> {
            self.eos += 1;
            self.code_waiting();
            Ok(())
        }

        fn set_rate_control(&mut self, rc: Rc) -> Result<(), EngineError> {
            if let Some(e) = self.script.rate_error.clone() {
                return Err(e);
            }
            self.rc = Some(rc);
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::fake::FAKE_SLOTS as FRAMES_IN_FLIGHT;
    use super::fake::{FakeEngine, Script};
    use super::*;
    use crate::device::{DeviceCaps, capability_set};
    use crate::testing::discrete_gpu as geforce;
    use rbs_codec::conformance::{self, SystemFrameSource};
    use rbs_codec::{CreateError, VideoEncoderConfig, VideoEncoderFactory};
    use rbs_core::capability::CapabilitySet;
    use rbs_core::media::{
        BitstreamFormat, ColorSpace, MemoryKind, PixelFormat, Size, StreamParams,
    };
    use rbs_core::registry::{AdapterFactory, AdapterId, ProbeError};
    use rbs_core::timing::{Cadence, FrameRate};

    use rbs_codec::conformance::FrameSource;

    struct FakeFactory {
        device: DeviceCaps,
        script: Script,
    }

    impl AdapterFactory for FakeFactory {
        fn id(&self) -> AdapterId {
            AdapterId::new("org.rbs.codec.hw-fake")
        }
        fn display_name(&self) -> &str {
            "Hardware encoder session over a fake engine"
        }
        fn probe(&self) -> Result<CapabilitySet, ProbeError> {
            Ok(capability_set(&self.device))
        }
    }

    impl VideoEncoderFactory for FakeFactory {
        fn create(
            &self,
            config: &VideoEncoderConfig,
        ) -> Result<Box<dyn VideoEncoder>, CreateError> {
            Ok(Box::new(session(
                config,
                &self.device,
                self.script.clone(),
            )?))
        }
    }

    fn session(
        config: &VideoEncoderConfig,
        device: &DeviceCaps,
        script: Script,
    ) -> Result<Session<FakeEngine>, CreateError> {
        let plan = plan::plan(config, device)?;
        let mut script = script;
        if script.b_frames == FOLLOW_PLAN {
            script.b_frames = plan.b_frames;
        }
        let stream = StreamDescriptor::new(
            config.codec,
            BitstreamFormat::AnnexB,
            Bytes::from(vec![0, 0, 0, 1, 0x67, 0, 0, 0, 1, 0x68]),
            StreamParams::video(config.format, config.frame_rate),
        );
        Ok(Session::new(
            FakeEngine::new(plan.gop, script),
            config.codec,
            config.format,
            config.rate_control,
            device
                .codec(config.codec)
                .is_some_and(|c| c.dynamic_bitrate),
            stream,
        ))
    }

    fn config() -> VideoEncoderConfig {
        VideoEncoderConfig::new(
            CodecId::H264,
            VideoFormat::new(
                Size::new(320, 240),
                PixelFormat::Nv12,
                ColorSpace::BT709_LIMITED,
            ),
            FrameRate::FPS_30,
            MemoryKind::System,
            RateControl::Cbr {
                bitrate_bps: 1_000_000,
            },
        )
    }

    #[test]
    fn conformance_with_immediate_output() {
        let factory = FakeFactory {
            device: geforce(),
            script: Script::default(),
        };
        let report = conformance::video_encoder(&factory, &mut SystemFrameSource::new());
        eprintln!("{report}");
        report.assert_passed();
    }

    /// `Script::b_frames` that takes the plan's B-frame count.
    const FOLLOW_PLAN: u32 = u32::MAX;

    #[test]
    fn conformance_with_b_frames() {
        // ADR-0211: H.264/HEVC order (P before its B-frames) and AV1 order (held back,
        // shown in display order), with immediate and late output.
        for (display_order, reverse_b) in [(false, false), (false, true), (true, false)] {
            for latency in [0, 20] {
                let factory = FakeFactory {
                    device: geforce(),
                    script: Script {
                        b_frames: FOLLOW_PLAN,
                        display_order,
                        reverse_b,
                        latency,
                        ..Script::default()
                    },
                };
                let report = conformance::video_encoder(&factory, &mut SystemFrameSource::new());
                eprintln!("{report}");
                report.assert_passed();
            }
        }
    }

    #[test]
    fn conformance_with_late_output() {
        // Pictures finish only after several polls: drain returns partial results and
        // submit hits Busy once every slot is in flight.
        let factory = FakeFactory {
            device: geforce(),
            script: Script {
                latency: 20,
                ..Script::default()
            },
        };
        let report = conformance::video_encoder(&factory, &mut SystemFrameSource::new());
        eprintln!("{report}");
        report.assert_passed();
    }

    struct Run {
        session: Session<FakeEngine>,
        frames: SystemFrameSource,
        cadence: Cadence,
        index: u64,
        packets: Vec<EncodedPacket>,
    }

    impl Run {
        fn new(script: Script) -> Self {
            Self::with_config(&config(), script)
        }

        fn with_config(config: &VideoEncoderConfig, script: Script) -> Self {
            let config = config.clone();
            Self {
                session: session(&config, &geforce(), script).unwrap(),
                frames: SystemFrameSource::new(),
                cadence: Cadence::frames(Timestamp::from_nanos(1_000_000_000), config.frame_rate),
                index: 0,
                packets: Vec::with_capacity(64),
            }
        }

        fn frame(&mut self) -> VideoFrame {
            let ts = self.cadence.time_of(self.index);
            let f = self.frames.frame(&config().format, self.index, ts).unwrap();
            self.index += 1;
            f
        }

        fn submit(&mut self) -> Result<(), EncodeError> {
            let f = self.frame();
            self.session.submit(&f)
        }
    }

    #[test]
    fn busy_when_every_slot_is_in_flight_then_recovers() {
        let mut run = Run::new(Script {
            latency: u32::MAX,
            ..Script::default()
        });
        for _ in 0..FRAMES_IN_FLIGHT {
            run.submit().unwrap();
        }
        let f = run.frame();
        assert_eq!(run.session.submit(&f), Err(EncodeError::Busy));
        // A full ring makes drain wait for the oldest picture, freeing one slot.
        run.session.drain(&mut run.packets).unwrap();
        assert_eq!(run.packets.len(), 1);
        run.session.submit(&f).unwrap();
        run.session.flush(&mut run.packets).unwrap();
        assert_eq!(run.packets.len(), FRAMES_IN_FLIGHT + 1);
        assert_eq!(run.session.engine().eos, 1);
        assert_eq!(run.session.stats().submitted, FRAMES_IN_FLIGHT as u64 + 1);
        // The session goes on after a flush.
        run.submit().unwrap();
    }

    #[test]
    fn flush_without_pending_frames_does_not_signal_end_of_stream() {
        let mut run = Run::new(Script::default());
        run.session.flush(&mut run.packets).unwrap();
        assert_eq!(run.session.engine().eos, 0);
    }

    #[test]
    fn refused_frame_keeps_the_keyframe_pending() {
        let mut run = Run::new(Script {
            encode_errors: vec![(0, EngineError::Busy)],
            ..Script::default()
        });
        assert_eq!(run.submit(), Err(EncodeError::Busy));
        run.submit().unwrap();
        run.session.flush(&mut run.packets).unwrap();
        assert!(run.packets[0].keyframe());
        assert_eq!(run.session.stats().submitted, 1);
    }

    #[test]
    fn device_loss_ends_the_session() {
        let mut run = Run::new(Script {
            encode_errors: vec![(1, EngineError::DeviceLost)],
            ..Script::default()
        });
        run.submit().unwrap();
        assert_eq!(run.submit(), Err(EncodeError::DeviceLost));
        assert_eq!(run.submit(), Err(EncodeError::DeviceLost));
        assert_eq!(
            run.session.drain(&mut run.packets),
            Err(EncodeError::DeviceLost)
        );
    }

    #[test]
    fn output_failure_is_unrecoverable() {
        let mut run = Run::new(Script {
            output_error: Some(EngineError::Failed("LockBitstream", 20)),
            ..Script::default()
        });
        run.submit().unwrap();
        let e = run.session.drain(&mut run.packets).unwrap_err();
        assert!(!e.is_recoverable());
        assert!(run.submit().is_err());
    }

    #[test]
    fn a_refused_lock_ends_the_session_instead_of_retrying() {
        for error in [EngineError::Unsupported, EngineError::Busy] {
            let mut run = Run::new(Script {
                output_error: Some(error),
                ..Script::default()
            });
            run.submit().unwrap();
            // Without waiting, Busy means "not finished yet".
            let drained = run.session.drain(&mut run.packets);
            if drained.is_ok() {
                assert!(run.packets.is_empty());
            }
            let e = run.session.flush(&mut run.packets).unwrap_err();
            assert!(!e.is_recoverable(), "{e:?}");
            assert!(run.submit().is_err());
        }
    }

    #[test]
    fn the_first_frame_after_a_flush_is_a_keyframe() {
        let mut run = Run::new(Script::default());
        for _ in 0..3 {
            run.submit().unwrap();
        }
        run.session.flush(&mut run.packets).unwrap();
        run.submit().unwrap();
        run.submit().unwrap();
        run.session.flush(&mut run.packets).unwrap();
        let keyframes: Vec<bool> = run.packets.iter().map(EncodedPacket::keyframe).collect();
        assert_eq!(keyframes, [true, false, false, true, false]);
    }

    #[test]
    fn reordered_output_is_refused() {
        let mut run = Run::new(Script {
            reorder: true,
            ..Script::default()
        });
        run.submit().unwrap();
        assert!(
            !run.session
                .drain(&mut run.packets)
                .unwrap_err()
                .is_recoverable()
        );
        assert!(run.packets.is_empty());
    }

    // ADR-0211: frames held back and coded out of order.

    fn b_frames(n: u32, display_order: bool) -> Run {
        Run::with_config(
            &config().with_max_b_frames(n),
            Script {
                b_frames: n,
                display_order,
                ..Script::default()
            },
        )
    }

    /// Every packet has `dts <= pts`, dts never decreases, and the pts are the frame
    /// times, each once.
    fn assert_timestamps(run: &Run, frames: u64) {
        let mut last = Timestamp::ZERO;
        for (i, p) in run.packets.iter().enumerate() {
            assert!(p.dts() <= p.pts(), "packet {i}: dts after pts");
            assert!(p.dts() >= last, "packet {i}: dts goes backwards");
            last = p.dts();
        }
        let mut pts: Vec<Timestamp> = run.packets.iter().map(EncodedPacket::pts).collect();
        pts.sort();
        let expected: Vec<Timestamp> = (0..frames).map(|i| run.cadence.time_of(i)).collect();
        assert_eq!(pts, expected);
    }

    #[test]
    fn b_frames_come_out_in_coding_order_with_earlier_dts() {
        for n in 1..=3 {
            let mut run = b_frames(n, false);
            for _ in 0..40 {
                run.submit().unwrap();
                run.session.drain(&mut run.packets).unwrap();
            }
            run.session.flush(&mut run.packets).unwrap();
            assert_timestamps(&run, 40);
            let t = |i| run.cadence.time_of(i);
            let pts: Vec<Timestamp> = run.packets.iter().map(EncodedPacket::pts).collect();
            // I0, then P(n+1) before the B-frames 1..=n.
            assert_eq!(pts[0], t(0));
            assert_eq!(pts[1], t(u64::from(n) + 1));
            assert_eq!(pts[2], t(1));
            // The first packet's dts is n frame intervals before its pts; later ones
            // are the time of the frame submitted n frames earlier.
            let interval = FrameRate::FPS_30.frame_duration();
            assert_eq!(run.packets[0].dts(), t(0) - interval * n);
            assert_eq!(run.packets[10].dts(), t(10 - u64::from(n)));
            assert!(run.packets[0].keyframe());
        }
    }

    #[test]
    fn av1_order_holds_frames_back_but_keeps_dts_equal_to_pts() {
        let mut run = b_frames(3, true);
        run.submit().unwrap();
        run.session.drain(&mut run.packets).unwrap();
        // The keyframe comes out at once; the next frames wait for their reference.
        assert_eq!(run.packets.len(), 1);
        for _ in 0..3 {
            run.submit().unwrap();
            run.session.drain(&mut run.packets).unwrap();
        }
        assert_eq!(run.packets.len(), 1);
        for _ in 0..20 {
            run.submit().unwrap();
            run.session.drain(&mut run.packets).unwrap();
        }
        run.session.flush(&mut run.packets).unwrap();
        assert_timestamps(&run, 24);
        assert!(run.packets.iter().all(|p| p.dts() == p.pts()));
    }

    #[test]
    fn drain_never_waits_on_a_held_back_picture() {
        // The fake fails a wait on a held-back picture: a full ring must only ever
        // wait on a ready one, at every latency and depth.
        for n in 1..=3 {
            for latency in [0, 1, u32::MAX] {
                let mut run = Run::with_config(
                    &config().with_max_b_frames(n),
                    Script {
                        b_frames: n,
                        reverse_b: latency == 1,
                        latency,
                        ..Script::default()
                    },
                );
                for _ in 0..50 {
                    loop {
                        let f = run.frame();
                        match run.session.submit(&f) {
                            Ok(()) => break,
                            Err(EncodeError::Busy) => {
                                run.index -= 1;
                                run.session.drain(&mut run.packets).unwrap();
                            }
                            Err(e) => panic!("{e:?}"),
                        }
                    }
                }
                run.session.flush(&mut run.packets).unwrap();
                assert_timestamps(&run, 50);
            }
        }
    }

    #[test]
    fn flush_in_the_middle_of_a_group_codes_the_held_frames() {
        let mut run = b_frames(3, false);
        for _ in 0..6 {
            run.submit().unwrap();
        }
        run.session.flush(&mut run.packets).unwrap();
        assert_eq!(run.packets.len(), 6);
        // The stream goes on with an IDR.
        for _ in 0..9 {
            run.submit().unwrap();
            run.session.drain(&mut run.packets).unwrap();
        }
        run.session.flush(&mut run.packets).unwrap();
        assert_timestamps(&run, 15);
        assert!(run.packets[6].keyframe());
    }

    #[test]
    fn a_requested_keyframe_comes_within_the_b_frames() {
        let mut run = b_frames(3, false);
        for i in 0..30 {
            if i == 10 {
                run.session
                    .reconfigure(&EncoderChange::RequestKeyframe)
                    .unwrap();
            }
            run.submit().unwrap();
            run.session.drain(&mut run.packets).unwrap();
        }
        run.session.flush(&mut run.packets).unwrap();
        let key = run.cadence.time_of(10);
        assert!(run.packets.iter().any(|p| p.keyframe() && p.pts() == key));
    }

    #[test]
    fn a_depth_below_the_real_reordering_ends_the_session() {
        // The engine reorders by up to 3 but declares 1: a packet would get dts > pts,
        // so the session ends instead of mislabelling it.
        let mut run = Run::with_config(
            &config().with_max_b_frames(3),
            Script {
                b_frames: 3,
                reverse_b: true,
                declared_depth: Some(1),
                ..Script::default()
            },
        );
        let mut failed = None;
        for _ in 0..20 {
            if let Err(e) = run
                .submit()
                .and_then(|()| run.session.drain(&mut run.packets))
            {
                failed = Some(e);
                break;
            }
        }
        assert!(!failed.expect("the session must end").is_recoverable());
        assert!(run.packets.iter().all(|p| p.dts() <= p.pts()));
    }

    #[test]
    fn h264_baseline_gets_no_b_frames() {
        let config = config().with_max_b_frames(3).with_profile("baseline");
        assert_eq!(plan::plan(&config, &geforce()).unwrap().b_frames, 0);
        let config = config.with_profile("high");
        assert_eq!(plan::plan(&config, &geforce()).unwrap().b_frames, 3);
        let config = config.with_max_b_frames(9);
        assert_eq!(plan::plan(&config, &geforce()).unwrap().b_frames, 3);
    }

    #[test]
    fn the_slot_bound_keeps_held_pictures_reachable() {
        assert_eq!(max_b_frames_for_slots(8), 3);
        assert_eq!(max_b_frames_for_slots(4), 1);
        assert_eq!(max_b_frames_for_slots(2), 0);
        assert_eq!(max_b_frames_for_slots(0), 0);
    }

    #[test]
    fn timestamps_must_increase() {
        let mut run = Run::new(Script::default());
        let f = run.frame();
        run.session.submit(&f).unwrap();
        assert!(matches!(
            run.session.submit(&f),
            Err(EncodeError::InvalidInput(_))
        ));
    }

    #[test]
    fn bitrate_changes() {
        let mut run = Run::new(Script::default());
        let half = RateControl::Cbr {
            bitrate_bps: 500_000,
        };
        run.session
            .reconfigure(&EncoderChange::Bitrate(half))
            .unwrap();
        assert_eq!(run.session.engine().rc, Some(Rc::Cbr { bitrate: 500_000 }));
        let vbr = RateControl::Vbr {
            target_bps: 1,
            max_bps: 2,
        };
        assert_eq!(
            run.session.reconfigure(&EncoderChange::Bitrate(vbr)),
            Err(EncodeError::Unsupported)
        );
        assert!(matches!(
            run.session
                .reconfigure(&EncoderChange::Bitrate(RateControl::Cbr { bitrate_bps: 0 })),
            Err(EncodeError::InvalidInput(_))
        ));

        let mut refused = Run::new(Script {
            rate_error: Some(EngineError::Unsupported),
            ..Script::default()
        });
        assert_eq!(
            refused.session.reconfigure(&EncoderChange::Bitrate(half)),
            Err(EncodeError::Unsupported)
        );
        assert!(refused.submit().is_ok());
    }

    #[test]
    fn static_bitrate_device_refuses_changes() {
        let mut device = geforce();
        for c in &mut device.codecs {
            c.dynamic_bitrate = false;
        }
        let mut s = session(&config(), &device, Script::default()).unwrap();
        assert_eq!(
            s.reconfigure(&EncoderChange::Bitrate(RateControl::Cbr {
                bitrate_bps: 500_000
            })),
            Err(EncodeError::Unsupported)
        );
    }

    // ADR-0146: picture identity lets a slot that holds a picture encode it again.

    impl Run {
        /// Frame `content` (its picture varies with it) with picture id `picture`, at
        /// the next tick.
        fn picture(&mut self, content: u64, picture: PictureId) -> VideoFrame {
            let ts = self.cadence.time_of(self.index);
            self.index += 1;
            self.frames
                .frame(&config().format, content, ts)
                .unwrap()
                .with_picture(picture)
        }

        fn send(&mut self, content: u64, picture: PictureId) -> Result<(), EncodeError> {
            let f = self.picture(content, picture);
            self.session.submit(&f)
        }

        /// Last byte of each packet: the first luma byte of the picture encoded.
        fn pictures(&self) -> Vec<u8> {
            self.packets
                .iter()
                .map(|p| *p.data().last().unwrap())
                .collect()
        }
    }

    fn keeping() -> Script {
        Script {
            keeps_input: true,
            ..Script::default()
        }
    }

    #[test]
    fn a_static_picture_is_copied_once_per_slot_then_reused() {
        let mut run = Run::new(keeping());
        let id = PictureId::next();
        let total = 3 * FRAMES_IN_FLIGHT;
        for _ in 0..total {
            run.send(5, id).unwrap();
            run.session.drain(&mut run.packets).unwrap();
        }
        run.session.flush(&mut run.packets).unwrap();
        let stats = run.session.stats();
        assert_eq!(stats.copied, FRAMES_IN_FLIGHT as u64);
        assert_eq!(stats.reused, (total - FRAMES_IN_FLIGHT) as u64);
        assert_eq!(stats.submitted, total as u64);
        assert_eq!(run.pictures(), vec![20; total]);
    }

    #[test]
    fn reuse_encodes_exactly_what_copying_encodes() {
        // Static, a change, static again, a new picture with the old content, and
        // frames without an id: the bitstream must not depend on reuse.
        let (a, b, c) = (PictureId::next(), PictureId::next(), PictureId::next());
        let mut plan = Vec::new();
        plan.extend(std::iter::repeat_n((1, a), 20));
        plan.extend(std::iter::repeat_n((2, b), 3));
        plan.extend(std::iter::repeat_n((1, a), 11));
        plan.extend(std::iter::repeat_n((1, c), 9));
        plan.extend((0..5).map(|i| (10 + i, PictureId::NONE)));
        plan.extend(std::iter::repeat_n((2, b), 17));
        let encode = |script: Script| {
            let mut run = Run::new(script);
            for &(content, id) in &plan {
                run.send(content, id).unwrap();
                run.session.drain(&mut run.packets).unwrap();
            }
            run.session.flush(&mut run.packets).unwrap();
            let data: Vec<Bytes> = run.packets.iter().map(|p| p.data().clone()).collect();
            (data, run.session.stats())
        };
        let (copied, copy_stats) = encode(Script::default());
        let (reused, reuse_stats) = encode(keeping());
        assert_eq!(copied, reused);
        assert_eq!(copy_stats.reused, 0);
        assert_eq!(copy_stats.copied, plan.len() as u64);
        assert!(reuse_stats.reused > 0);
        assert_eq!(reuse_stats.copied + reuse_stats.reused, plan.len() as u64);
    }

    #[test]
    fn a_frame_refused_after_its_upload_leaves_its_own_picture_in_the_slot() {
        // Every slot holds X; then Y is uploaded into slot 0 but its encode is refused
        // and Y is dropped. X must be copied into slot 0 again, not encoded from Y.
        let mut run = Run::new(Script {
            encode_errors: vec![(FRAMES_IN_FLIGHT as u64, EngineError::Busy)],
            ..keeping()
        });
        let (x, y) = (PictureId::next(), PictureId::next());
        for _ in 0..FRAMES_IN_FLIGHT {
            run.send(1, x).unwrap();
        }
        // Drained, not flushed: a flush would forget every picture.
        run.session.drain(&mut run.packets).unwrap();
        assert_eq!(run.session.stats().packets, FRAMES_IN_FLIGHT as u64);
        assert_eq!(run.send(2, y), Err(EncodeError::Busy));
        run.send(1, x).unwrap();
        run.session.flush(&mut run.packets).unwrap();
        assert_eq!(*run.pictures().last().unwrap(), 4);
        assert_eq!(run.session.stats().copied, FRAMES_IN_FLIGHT as u64 + 2);
    }

    #[test]
    fn a_frame_refused_after_its_upload_is_not_copied_again() {
        let mut run = Run::new(Script {
            encode_errors: vec![(0, EngineError::Busy)],
            ..keeping()
        });
        let x = run.picture(1, PictureId::next());
        assert_eq!(run.session.submit(&x), Err(EncodeError::Busy));
        run.session.submit(&x).unwrap();
        let stats = run.session.stats();
        assert_eq!((stats.copied, stats.reused, stats.submitted), (1, 1, 1));
    }

    #[test]
    fn a_busy_prepare_consumes_nothing() {
        let mut run = Run::new(Script {
            prepare_busy: vec![1],
            ..keeping()
        });
        let id = PictureId::next();
        run.send(1, id).unwrap();
        assert_eq!(run.send(1, id), Err(EncodeError::Busy));
        run.send(1, id).unwrap();
        run.session.flush(&mut run.packets).unwrap();
        let stats = run.session.stats();
        assert_eq!((stats.copied, stats.submitted), (2, 2));
        assert_eq!(run.session.engine().prepares, 3);
    }

    #[test]
    fn prepare_runs_for_reused_frames_too() {
        let mut run = Run::new(keeping());
        let id = PictureId::next();
        for _ in 0..2 * FRAMES_IN_FLIGHT {
            run.send(1, id).unwrap();
            run.session.drain(&mut run.packets).unwrap();
        }
        assert_eq!(run.session.engine().prepares, 2 * FRAMES_IN_FLIGHT as u64);
    }

    #[test]
    fn flush_forgets_the_pictures() {
        let mut run = Run::new(keeping());
        let id = PictureId::next();
        for _ in 0..FRAMES_IN_FLIGHT {
            run.send(1, id).unwrap();
        }
        run.session.flush(&mut run.packets).unwrap();
        run.send(1, id).unwrap();
        assert_eq!(run.session.stats().copied, FRAMES_IN_FLIGHT as u64 + 1);
        assert_eq!(run.session.stats().reused, 0);
    }

    #[test]
    fn frames_without_a_picture_id_are_always_copied() {
        let mut run = Run::new(keeping());
        for _ in 0..2 * FRAMES_IN_FLIGHT {
            run.send(1, PictureId::NONE).unwrap();
            run.session.drain(&mut run.packets).unwrap();
        }
        assert_eq!(run.session.stats().reused, 0);
        assert_eq!(run.session.stats().copied, 2 * FRAMES_IN_FLIGHT as u64);
    }

    #[test]
    fn an_engine_that_does_not_keep_its_input_is_always_copied() {
        let mut run = Run::new(Script::default());
        let id = PictureId::next();
        for _ in 0..2 * FRAMES_IN_FLIGHT {
            run.send(1, id).unwrap();
            run.session.drain(&mut run.packets).unwrap();
        }
        assert_eq!(run.session.stats().reused, 0);
    }

    mod native {
        //! Exported native frames (ADR-0147 decision 7): read in place, held until their
        //! output was taken.
        use super::*;
        use rbs_core::media::{Lease, LeaseOwner, NativeSurface, PlaneLayout, SurfaceSync};
        use std::sync::Arc;
        use std::sync::atomic::{AtomicU32, Ordering};

        #[derive(Default)]
        struct Owner(AtomicU32);

        // SAFETY: test owner; it only counts.
        unsafe impl LeaseOwner for Owner {
            fn retain(&self, _: u64) {
                self.0.fetch_add(1, Ordering::Relaxed);
            }
            fn release(&self, _: u64) {
                self.0.fetch_sub(1, Ordering::Release);
            }
        }

        fn native_session(script: Script) -> Session<FakeEngine> {
            let mut config = config();
            config.memory = MemoryKind::D3d12Buffer;
            let config = config.with_device(rbs_core::media::GpuDeviceId::Luid([1; 8]));
            let mut device = geforce();
            device.native_memory = vec![MemoryKind::D3d12Buffer];
            session(&config, &device, script)
                .unwrap()
                .with_memory(MemoryKind::D3d12Buffer)
        }

        fn exported(owner: &Arc<Owner>, t: u64) -> VideoFrame {
            owner.retain(0);
            let lease_owner: Arc<dyn LeaseOwner> = owner.clone();
            // SAFETY: one reference was counted just above and is handed over.
            let lease = unsafe { Lease::adopt(lease_owner, 0) };
            let planes = [
                PlaneLayout {
                    offset: 0,
                    stride: 512,
                },
                PlaneLayout {
                    offset: 512 * 240,
                    stride: 512,
                },
            ];
            // SAFETY: test only; the handle is never opened.
            unsafe {
                VideoFrame::exported(
                    config().format,
                    Timestamp::from_nanos(t * 33_333_333 + 1),
                    NativeSurface::d3d_shared_buffer(0x40, 1 << 20, 1, planes),
                    SurfaceSync::timeline_fence(0x44, t + 1),
                    lease,
                )
            }
        }

        #[test]
        fn native_frames_are_held_until_their_output_is_taken() {
            let mut s = native_session(Script {
                latency: 1000,
                ..Script::default()
            });
            assert_eq!(s.max_frames_held(), FRAMES_IN_FLIGHT);
            let owner = Arc::new(Owner::default());
            for t in 0..3 {
                let frame = exported(&owner, t);
                s.submit(&frame).unwrap();
                // The caller's frame goes; the session keeps its own share.
            }
            assert_eq!(owner.0.load(Ordering::Acquire), 3);
            let mut out = Vec::new();
            s.flush(&mut out).unwrap();
            assert_eq!(out.len(), 3);
            assert_eq!(owner.0.load(Ordering::Acquire), 0);
            let stats = s.stats();
            assert_eq!((stats.native, stats.copied), (3, 0));
        }

        #[test]
        fn a_b_frame_is_held_until_its_own_picture_comes_out() {
            // ADR-0211 decision 4: frame 1 is a B-frame; the bitstream of its slot
            // carries frame 2's P picture, so reading that must not release frame 1.
            let mut config = config().with_max_b_frames(1);
            config.memory = MemoryKind::D3d12Buffer;
            let config = config.with_device(rbs_core::media::GpuDeviceId::Luid([1; 8]));
            let mut device = geforce();
            device.native_memory = vec![MemoryKind::D3d12Buffer];
            let mut s = session(
                &config,
                &device,
                Script {
                    b_frames: 1,
                    // Each picture needs one poll: every drain reads one more.
                    latency: 1,
                    ..Script::default()
                },
            )
            .unwrap()
            .with_memory(MemoryKind::D3d12Buffer);
            let owners: Vec<Arc<Owner>> = (0..3).map(|_| Arc::new(Owner::default())).collect();
            for (t, owner) in owners.iter().enumerate() {
                s.submit(&exported(owner, t as u64)).unwrap();
            }
            let held = |i: usize| owners[i].0.load(Ordering::Acquire);
            let mut out = Vec::new();
            s.drain(&mut out).unwrap();
            s.drain(&mut out).unwrap();
            // Frame 0 (I) came out.
            assert_eq!(out.len(), 1);
            assert_eq!((held(0), held(1), held(2)), (0, 1, 1));
            s.drain(&mut out).unwrap();
            // Slot 1's bitstream held frame 2's picture: frame 2 goes, frame 1 stays.
            assert_eq!(out.len(), 2);
            assert_eq!(out[1].pts(), exported(&owners[2], 2).timestamp());
            assert_eq!((held(0), held(1), held(2)), (0, 1, 0));
            s.flush(&mut out).unwrap();
            assert_eq!(out.len(), 3);
            assert_eq!((held(0), held(1), held(2)), (0, 0, 0));
        }

        #[test]
        fn a_native_session_refuses_other_memory() {
            let mut s = native_session(Script::default());
            let mut source = SystemFrameSource::new();
            let system = source
                .frame(&config().format, 0, Timestamp::from_nanos(1))
                .unwrap();
            assert!(matches!(
                s.submit(&system),
                Err(EncodeError::InvalidInput(_))
            ));
            // A system session refuses exported frames.
            let mut sys = session(&config(), &geforce(), Script::default()).unwrap();
            assert_eq!(sys.max_frames_held(), 0);
            let owner = Arc::new(Owner::default());
            assert!(matches!(
                sys.submit(&exported(&owner, 0)),
                Err(EncodeError::InvalidInput(_))
            ));
            assert_eq!(owner.0.load(Ordering::Acquire), 0);
        }

        #[test]
        fn a_failed_encode_does_not_keep_the_frame() {
            let mut s = native_session(Script {
                encode_errors: vec![(0, EngineError::Busy)],
                ..Script::default()
            });
            let owner = Arc::new(Owner::default());
            assert!(s.submit(&exported(&owner, 0)).is_err());
            assert_eq!(owner.0.load(Ordering::Acquire), 0);
        }
    }
}
