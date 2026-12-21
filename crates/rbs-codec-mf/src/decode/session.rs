//! One live H.264 decoder session over the Media Foundation MFT.
//!
//! Low-level module (principle P11): every `unsafe` block states its invariant.

use std::mem::ManuallyDrop;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use bytes::BytesMut;

use rbs_codec::h264::{self, NAL_IDR, NAL_PPS, NAL_SPS, Sps, SpsError};
use rbs_codec::{
    CreateError, DecoderStats, ErrorGate, VideoDecodeError, VideoDecoder, VideoDecoderConfig,
};
use rbs_core::log::Area;
use rbs_core::media::{
    BitstreamFormat, Bytes, CodecId, EncodedPacket, MemoryKind, PixelFormat, PlaneLayout, Size,
    SystemFrame, VideoFormat, VideoFrame,
};
use windows::Win32::Media::MediaFoundation::{
    IMFSample, IMFTransform, MF_E_NOTACCEPTING, MF_E_TRANSFORM_NEED_MORE_INPUT,
    MF_E_TRANSFORM_STREAM_CHANGE, MF_E_TRANSFORM_TYPE_NOT_SET, MFT_MESSAGE_COMMAND_DRAIN,
    MFT_MESSAGE_NOTIFY_END_OF_STREAM, MFT_MESSAGE_NOTIFY_END_STREAMING,
    MFT_MESSAGE_NOTIFY_START_OF_STREAM, MFT_OUTPUT_DATA_BUFFER,
};

use super::mft::{self, Layout, failed};
use super::pool::{Gpu, GpuPicture};
use super::stamps::PendingStamps;
use super::{MAX_DECODE_SIZE, Placement};
use crate::win::Runtime;

/// Packets in the MFT whose pictures have not come out yet. A full queue is `Busy`.
const QUEUE: usize = 16;

/// Pending packets kept once the MFT asks for more input, and how far (in submissions)
/// an entry may lag the picture that comes out before it is stale. The MFT may still
/// hold some of their pictures (a decoder that waits for reordering), so a picture
/// takes exactly its own entry and earlier ones stay ([`PendingStamps::take`],
/// ADR-0275 decision 7); this bound only keeps entries of pictures the MFT dropped
/// (corrupt input) from filling the queue. Before 2026-11-29 it was 1, so a held
/// picture took the stamp of the newest packet: guest video from a Mac came out about
/// 200 ms behind its sound.
const KEPT_AFTER_PULL: usize = QUEUE - 1;

/// Media Foundation time of one submission step. Sample times carry the submission
/// index only; the stamps themselves stay in [`PendingStamps`], bit-exact.
const TICK: i64 = 10_000;

/// Output calls in one pull before the session gives up (a misbehaving MFT never
/// keeps the worker in a loop).
const MAX_OUTPUTS_PER_PULL: usize = 64;

/// Largest slot count (the port's limit, backend-ports.md invariant 9).
pub(crate) const MAX_SLOTS: usize = 8;

/// Recycled system-memory buffers kept on the CPU fallback path.
const SYSTEM_BUFFER_SLOTS: usize = 4;

/// Reusable `Bytes` buffer ring for the system-memory decode fallback.
///
/// Starts empty (zero cost when DXVA native decode is active) and grows up to
/// [`SYSTEM_BUFFER_SLOTS`]. Once downstream drops a `VideoFrame`,
/// `Bytes::try_into_mut` reclaims its allocation without reallocating per picture.
#[derive(Default)]
struct SystemBufferRing {
    slots: Vec<Bytes>,
}

impl SystemBufferRing {
    fn claim(&mut self, len: usize) -> (Option<usize>, BytesMut) {
        for (i, slot) in self.slots.iter_mut().enumerate() {
            if slot.is_unique() {
                match std::mem::take(slot).try_into_mut() {
                    Ok(mut buf) => {
                        if buf.len() < len {
                            buf.resize(len, 0);
                        } else {
                            buf.truncate(len);
                        }
                        return (Some(i), buf);
                    }
                    Err(shared) => *slot = shared,
                }
            }
        }
        (None, BytesMut::zeroed(len))
    }

    fn finish(&mut self, slot: Option<usize>, buf: BytesMut) -> Bytes {
        let bytes = buf.freeze();
        match slot {
            Some(i) => self.slots[i] = bytes.clone(),
            None if self.slots.len() < SYSTEM_BUFFER_SLOTS => self.slots.push(bytes.clone()),
            None => {}
        }
        bytes
    }

    fn release(&mut self, slot: Option<usize>, buf: BytesMut) {
        let bytes = buf.freeze();
        match slot {
            Some(i) => self.slots[i] = bytes,
            None if self.slots.len() < SYSTEM_BUFFER_SLOTS => self.slots.push(bytes),
            None => {}
        }
    }
}

/// NAL types refused outright: unspecified (0), SPS extension (13), prefix (14),
/// subset SPS (15) and coded slice extension (20), i.e. SVC and MVC streams.
const REFUSED_NAL_TYPES: [u8; 5] = [0, 13, 14, 15, 20];

/// NAL type of a non-IDR slice.
const NAL_SLICE: u8 = 1;

/// What one packet carries, after its SPS passed the checks.
#[derive(Debug, Clone, Copy, Default)]
struct Seen {
    vcl: bool,
    idr: bool,
    pps: bool,
    sps: Option<Sps>,
}

#[derive(Default)]
struct Counters {
    pictures: AtomicU64,
    dropped_no_surface: AtomicU64,
    cpu_copies: AtomicU64,
    need_keyframe: AtomicBool,
}

/// One H.264 decoder session over Media Foundation. Field order is drop order: the
/// pictures and the MFT go before the device, the runtime shuts down last.
pub struct MfH264Decoder {
    ready: Vec<VideoFrame>,
    mft: IMFTransform,
    /// The DXVA device and native pool; `None` for system-memory output.
    gpu: Option<Gpu>,
    /// The MFT gave a picture that is not a texture of our device: every picture is
    /// copied to system memory from then on (and `max_surfaces` is 0).
    native_failed: bool,
    /// Recycled buffers for the CPU fallback path (empty while native DXVA is used).
    system_buffers: SystemBufferRing,
    /// Our output sample when the MFT does not provide its own.
    out_sample: Option<IMFSample>,
    provides: bool,
    layout: Option<Layout>,
    max_size: Size,
    /// The last SPS submitted (the stream's current parameters).
    sps: Option<Sps>,
    gated: bool,
    /// Whether a platform decode error gates (ADR-0276).
    errors: ErrorGate,
    /// Set when the last failure came from the MFT decoding a packet (`ProcessInput`
    /// or `ProcessOutput`), not from the adapter itself; taken by `after_failure`.
    platform_failure: bool,
    next_index: u64,
    /// Where and with which stamp each submitted packet's picture goes, by submission
    /// index, until its picture comes out.
    pending: PendingStamps<Placement>,
    stats: Counters,
    _runtime: Runtime,
}

// SAFETY: the H.264 decoder MFT, Media Foundation samples and the D3D11 objects (made
// multithread protected) are free-threaded in-process objects without thread affinity;
// the session is used by one thread at a time (port rule) and the leases it hands out
// touch only the pool's atomics.
unsafe impl Send for MfH264Decoder {}

fn invalid(what: &str) -> VideoDecodeError {
    VideoDecodeError::InvalidInput(what.into())
}

fn unsupported(what: &str) -> VideoDecodeError {
    VideoDecodeError::Unsupported(what.into())
}

/// Not decoded, but the session continues (keyframe gating follows).
fn skipped(what: &str) -> VideoDecodeError {
    VideoDecodeError::Failed {
        reason: what.into(),
        recoverable: true,
    }
}

impl MfH264Decoder {
    /// Opens a session. With a native target on a known adapter, decodes with DXVA
    /// there and hands out pool textures; otherwise decodes in software to system
    /// memory.
    pub(crate) fn open(config: &VideoDecoderConfig) -> Result<Self, CreateError> {
        if config.codec != CodecId::H264 {
            return Err(CreateError::Unsupported {
                what: format!("codec {}", config.codec),
            });
        }
        if config.bitstream != BitstreamFormat::AnnexB {
            return Err(CreateError::Unsupported {
                what: "only Annex B input (the live case)".into(),
            });
        }
        if config.max_size.is_empty() {
            return Err(CreateError::InvalidConfig("max_size is empty".into()));
        }
        let native = config
            .target
            .adapter_luid
            .filter(|_| config.target.accepts(MemoryKind::D3d11));
        if native.is_some() && config.min_surfaces > MAX_SLOTS {
            return Err(CreateError::Unsupported {
                what: format!("{} surfaces (at most {MAX_SLOTS})", config.min_surfaces),
            });
        }
        let runtime = Runtime::start()?;
        let mft = mft::create().map_err(|e| CreateError::Device(format!("H.264 MFT: {e}")))?;
        let mut gpu = match native {
            Some(luid) => match Gpu::new(luid, config.min_surfaces.max(1)) {
                Ok(gpu) => Some(gpu),
                Err(e) => {
                    rbs_core::warn!(Area::Encode, "H.264 live decode in software: {e}");
                    None
                }
            },
            None => None,
        };
        let hardware = mft::configure(&mft, gpu.as_ref().map(Gpu::manager))
            .map_err(|e| CreateError::Device(format!("H.264 MFT setup: {e}")))?;
        if gpu.is_some() && !hardware {
            rbs_core::warn!(
                Area::Encode,
                "H.264 live decoder refused the D3D11 device; decoding to system memory"
            );
            gpu = None;
        }
        let stats = Counters::default();
        stats.need_keyframe.store(true, Ordering::Relaxed);
        let mut session = Self {
            ready: Vec::with_capacity(QUEUE),
            mft,
            gpu,
            native_failed: false,
            system_buffers: SystemBufferRing::default(),
            out_sample: None,
            provides: false,
            layout: None,
            max_size: config.max_size,
            sps: None,
            gated: true,
            errors: ErrorGate::new(config.after_error),
            platform_failure: false,
            next_index: 0,
            pending: PendingStamps::new(QUEUE, KEPT_AFTER_PULL),
            stats,
            _runtime: runtime,
        };
        // An output type set during setup is used as it is; otherwise the first
        // stream change sets it.
        let _ = session.adopt_output();
        Ok(session)
    }

    /// Pending stamps dropped as stale since `create`: packets whose picture the MFT
    /// never gave back (corrupt input). Read on a cold thread or in tests.
    pub fn stale_stamps(&self) -> u64 {
        self.pending.stale()
    }

    /// True when pictures are decoded with DXVA into the native pool.
    pub fn is_native(&self) -> bool {
        self.gpu.is_some() && !self.native_failed
    }

    fn gate(&mut self) {
        self.gated = true;
        self.stats.need_keyframe.store(true, Ordering::Relaxed);
    }

    /// After a platform error: drops what the MFT holds and gates on the next
    /// keyframe. Pictures already decoded stay drainable.
    fn fail_stream(&mut self) {
        self.gate();
        let _ = mft::flush(&self.mft);
        self.pending.clear();
    }

    /// After a failure while decoding: [`Self::fail_stream`], unless the session keeps
    /// decoding after a platform error on a packet (ADR-0276 decisions 2 to 4). Then the
    /// MFT, the pending stamps and the ready pictures are kept.
    fn after_failure(&mut self, e: &VideoDecodeError, keyframe: bool) {
        let platform = std::mem::take(&mut self.platform_failure);
        let keeps = platform
            && matches!(
                e,
                VideoDecodeError::Failed {
                    recoverable: true,
                    ..
                }
            )
            && !self.errors.must_gate(keyframe);
        if !keeps {
            self.fail_stream();
        }
    }

    /// Reads the current output type and makes the output sample for it.
    fn adopt_output(&mut self) -> windows::core::Result<()> {
        let (layout, provides, bytes) = mft::output_layout(&self.mft)?;
        self.layout = Some(layout);
        self.provides = provides;
        self.out_sample = if provides {
            None
        } else {
            Some(mft::empty_sample(bytes)?)
        };
        Ok(())
    }

    /// Takes pictures out of the MFT until it needs input. A stream change is handled
    /// here (new output type) and is not an error.
    fn pull(&mut self) -> Result<(), VideoDecodeError> {
        for _ in 0..MAX_OUTPUTS_PER_PULL {
            let ours = if self.provides {
                None
            } else {
                self.out_sample.clone()
            };
            if let Some(sample) = &ours {
                mft::rewind(sample);
            }
            let mut buffers = [MFT_OUTPUT_DATA_BUFFER {
                dwStreamID: 0,
                pSample: ManuallyDrop::new(ours),
                dwStatus: 0,
                pEvents: ManuallyDrop::new(None),
            }];
            let mut status = 0u32;
            // SAFETY: a live MFT and one output buffer that lives across the call.
            let result = unsafe { self.mft.ProcessOutput(0, &mut buffers, &mut status) };
            let [buffer] = buffers;
            let sample = ManuallyDrop::into_inner(buffer.pSample);
            drop(ManuallyDrop::into_inner(buffer.pEvents));
            match result {
                Ok(()) => {
                    if let Some(sample) = sample {
                        self.picture(&sample)?;
                    }
                }
                Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => {
                    self.pending.trim(KEPT_AFTER_PULL);
                    return Ok(());
                }
                Err(e)
                    if e.code() == MF_E_TRANSFORM_STREAM_CHANGE
                        || e.code() == MF_E_TRANSFORM_TYPE_NOT_SET =>
                {
                    mft::set_nv12_output(&self.mft).map_err(|e| mft::decode_failed(&e))?;
                    self.adopt_output().map_err(|e| failed("output type", &e))?;
                }
                Err(e) => {
                    self.platform_failure = true;
                    return Err(mft::decode_failed(&e));
                }
            }
        }
        Err(skipped("the MFT kept producing output"))
    }

    fn picture(&mut self, sample: &IMFSample) -> Result<(), VideoDecodeError> {
        // SAFETY: a plain read on a live sample.
        let time = unsafe { sample.GetSampleTime() }.ok();
        // The exact entry of the sample's submission index (ADR-0275 decision 7).
        let index = time.and_then(|t| u64::try_from(t / TICK).ok());
        let Some(at) = self.pending.take(index) else {
            return Ok(()); // a picture of a packet dropped by reset or an error
        };
        let gpu = self.gpu.as_mut().filter(|_| !self.native_failed);
        let frame = match gpu {
            Some(gpu) => match gpu.picture(sample, at)? {
                GpuPicture::Native(frame) => frame,
                GpuPicture::NoSlot => {
                    self.stats
                        .dropped_no_surface
                        .fetch_add(1, Ordering::Relaxed);
                    return Ok(());
                }
                GpuPicture::NotGpu => {
                    self.native_failed = true;
                    rbs_core::warn!(
                        Area::Encode,
                        "H.264 live decoder gave a picture outside the D3D11 pool; copying to system memory"
                    );
                    self.system_copy(sample, at)?
                }
            },
            None => self.system_copy(sample, at)?,
        };
        self.ready.push(frame);
        self.stats.pictures.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }

    /// Copies the cropped NV12 picture of `sample` to system memory (P4, counted),
    /// recycling buffers through [`SystemBufferRing`] via `Bytes::try_into_mut`.
    fn system_copy(
        &mut self,
        sample: &IMFSample,
        at: Placement,
    ) -> Result<VideoFrame, VideoDecodeError> {
        let layout = self.layout.ok_or_else(|| skipped("no output type"))?;
        if !at.fits(layout.width, layout.height) || layout.stride < layout.width {
            return Err(skipped("picture outside the output type"));
        }
        let (w, h) = (at.size.width as usize, at.size.height as usize);
        let (left, top) = (at.left as usize, at.top as usize);
        let stride = layout.stride as usize;
        let uv_base = stride * layout.height as usize;
        let (ring_slot, mut bytes) = self.system_buffers.claim(w * h * 3 / 2);
        // SAFETY: plain calls on a live sample; `Lock` gives `len` readable bytes until
        // `Unlock`, and the slice made of them is dropped before `Unlock`. Rows are
        // read with checked `get`.
        let copied = unsafe {
            let buffer = match sample.ConvertToContiguousBuffer() {
                Ok(b) => b,
                Err(e) => {
                    self.system_buffers.release(ring_slot, bytes);
                    return Err(failed("output buffer", &e));
                }
            };
            let mut ptr = std::ptr::null_mut();
            let mut len = 0u32;
            if let Err(e) = buffer.Lock(&mut ptr, None, Some(&mut len)) {
                self.system_buffers.release(ring_slot, bytes);
                return Err(failed("output buffer", &e));
            }
            let copied = if ptr.is_null() {
                false
            } else {
                let src = std::slice::from_raw_parts(ptr, len as usize);
                let rows = (0..h).map(|r| ((top + r) * stride + left, r * w)).chain(
                    (0..h / 2).map(|r| (uv_base + (top / 2 + r) * stride + left, w * h + r * w)),
                );
                let mut ok = true;
                for (from, to) in rows {
                    match (src.get(from..from + w), bytes.get_mut(to..to + w)) {
                        (Some(s), Some(d)) => d.copy_from_slice(s),
                        _ => {
                            ok = false;
                            break;
                        }
                    }
                }
                ok
            };
            let _ = buffer.Unlock();
            copied
        };
        if !copied {
            self.system_buffers.release(ring_slot, bytes);
            return Err(skipped("output buffer smaller than its type"));
        }
        let format = VideoFormat::new(at.size, PixelFormat::Nv12, at.color);
        let planes = [
            PlaneLayout {
                offset: 0,
                stride: w,
            },
            PlaneLayout {
                offset: w * h,
                stride: w,
            },
        ];
        let payload = self.system_buffers.finish(ring_slot, bytes);
        let frame = SystemFrame::new(format, payload, &planes)
            .map_err(|e| skipped(&format!("picture layout: {e}")))?;
        self.stats.cpu_copies.fetch_add(1, Ordering::Relaxed);
        Ok(VideoFrame::system(at.pts, frame, None))
    }

    /// Checks the packet's NAL units and its SPS (backend-ports.md invariant 2).
    fn inspect(&self, data: &[u8]) -> Result<Seen, VideoDecodeError> {
        let mut seen = Seen::default();
        let mut any = false;
        for nal in h264::nal_units(data) {
            any = true;
            let header = nal.first().copied().unwrap_or(0x80);
            if header & 0x80 != 0 {
                return Err(invalid("forbidden_zero_bit set"));
            }
            match header & 0x1f {
                t if REFUSED_NAL_TYPES.contains(&t) => {
                    return Err(invalid(&format!("NAL type {t}")));
                }
                NAL_SPS => seen.sps = Some(self.check_sps(nal)?),
                NAL_PPS => seen.pps = true,
                NAL_IDR => {
                    seen.idr = true;
                    seen.vcl = true;
                }
                NAL_SLICE => seen.vcl = true,
                _ => {}
            }
        }
        if !any {
            return Err(invalid("no Annex B start code"));
        }
        Ok(seen)
    }

    fn check_sps(&self, nal: &[u8]) -> Result<Sps, VideoDecodeError> {
        let sps = match h264::parse_sps(nal) {
            Ok(sps) => sps,
            Err(SpsError::Unsupported(what)) => return Err(unsupported(what)),
            Err(e) => return Err(invalid(&format!("SPS: {e:?}"))),
        };
        if sps.size.width > self.max_size.width || sps.size.height > self.max_size.height {
            return Err(invalid("picture above max_size"));
        }
        if !sps.is_allowed_profile() {
            return Err(unsupported("profile, level, chroma format or bit depth"));
        }
        if sps.size.width > MAX_DECODE_SIZE.width || sps.size.height > MAX_DECODE_SIZE.height {
            return Err(unsupported("picture above 4096 x 2304"));
        }
        Ok(sps)
    }

    /// Feeds `data`, the packet's bytes with each SPS stating no picture reordering
    /// (`h264::annex_b_without_reordering`, the live case), so the MFT never waits for
    /// a DPB of pictures before output.
    fn feed(&mut self, data: &[u8], keyframe: bool) -> Result<u64, VideoDecodeError> {
        let index = self.next_index;
        let time = i64::try_from(index)
            .unwrap_or(i64::MAX)
            .saturating_mul(TICK);
        let rewritten = h264::annex_b_without_reordering(data);
        let data = rewritten.as_deref().unwrap_or(data);
        let sample = mft::input_sample(data, time, keyframe).map_err(|e| failed("input", &e))?;
        for attempt in 0..2 {
            // SAFETY: a live MFT and sample.
            match unsafe { self.mft.ProcessInput(0, &sample, 0) } {
                Ok(()) => {
                    self.next_index += 1;
                    return Ok(index);
                }
                Err(e) if e.code() == MF_E_NOTACCEPTING && attempt == 0 => self.pull()?,
                Err(e) if e.code() == MF_E_NOTACCEPTING => return Err(VideoDecodeError::Busy),
                Err(e) => {
                    self.platform_failure = true;
                    return Err(mft::decode_failed(&e));
                }
            }
        }
        Err(VideoDecodeError::Busy)
    }

    /// Feeds a packet; an error other than `Busy` gates on the next keyframe, unless
    /// the session keeps decoding after it (`after_failure`).
    fn feed_or_gate(&mut self, data: &[u8], keyframe: bool) -> Result<u64, VideoDecodeError> {
        let index = match self.feed(data, keyframe) {
            Ok(index) => index,
            Err(VideoDecodeError::Busy) => return Err(VideoDecodeError::Busy),
            Err(e) => {
                self.after_failure(&e, keyframe);
                return Err(e);
            }
        };
        Ok(index)
    }
}

impl VideoDecoder for MfH264Decoder {
    fn output_format(&self) -> Option<VideoFormat> {
        self.sps
            .map(|s| VideoFormat::new(s.size, PixelFormat::Nv12, super::color_of(s.color)))
    }

    fn submit(&mut self, packet: &EncodedPacket) -> Result<(), VideoDecodeError> {
        if packet.codec() != CodecId::H264 || packet.bitstream() != BitstreamFormat::AnnexB {
            return Err(invalid("not an H.264 Annex B packet"));
        }
        let data = packet.data();
        self.platform_failure = false;
        let seen = match self.inspect(data) {
            Ok(seen) => seen,
            Err(e) => {
                // A refused SPS or slice leaves the decoder without a valid reference.
                let carries = h264::nal_units(data)
                    .any(|n| matches!(h264::nal_type(n), Some(NAL_SLICE | NAL_IDR | NAL_SPS)));
                if carries || matches!(e, VideoDecodeError::Unsupported(_)) {
                    self.gate();
                }
                return Err(e);
            }
        };
        if !seen.vcl {
            // No picture: parameter sets are fed (also while gated, so a later IDR
            // without them decodes); SEI, AUD and the like are dropped.
            if seen.sps.is_none() && !seen.pps {
                return Ok(());
            }
            self.feed_or_gate(data, false)?;
            if seen.sps.is_some() {
                self.sps = seen.sps;
            }
            return self.pull().inspect_err(|e| self.after_failure(e, false));
        }
        let sps = seen.sps.or(self.sps);
        let Some(sps) =
            sps.filter(|_| !self.gated || (seen.idr && (seen.pps || self.sps.is_some())))
        else {
            return Err(VideoDecodeError::NeedKeyframe);
        };
        if self.pending.len() >= QUEUE {
            return Err(VideoDecodeError::Busy);
        }
        let index = self.feed_or_gate(data, seen.idr)?;
        self.pending.push(index, Placement::of(&sps, packet.pts()));
        if seen.sps.is_some() {
            self.sps = seen.sps;
        }
        match self.pull() {
            Ok(()) => {
                // The gate lifts only once the keyframe decoded (ADR-0276 decision 4).
                if seen.idr {
                    self.gated = false;
                    self.stats.need_keyframe.store(false, Ordering::Relaxed);
                }
                self.errors.decoded();
                Ok(())
            }
            Err(e) => {
                self.after_failure(&e, seen.idr);
                Err(e)
            }
        }
    }

    fn drain(&mut self, out: &mut Vec<VideoFrame>) -> Result<(), VideoDecodeError> {
        self.platform_failure = false;
        let pulled = self.pull();
        out.append(&mut self.ready);
        if let Err(e) = &pulled {
            self.after_failure(e, false);
        }
        pulled
    }

    fn reset(&mut self) -> Result<(), VideoDecodeError> {
        self.gate();
        self.pending.clear();
        self.ready.clear();
        mft::flush(&self.mft).map_err(|e| failed("flush", &e))
    }

    fn flush(&mut self, out: &mut Vec<VideoFrame>) -> Result<(), VideoDecodeError> {
        // SAFETY: plain messages to the live MFT.
        let drained = unsafe {
            self.mft
                .ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0)
                .and_then(|()| self.mft.ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0))
        };
        let pulled = drained
            .map_err(|e| failed("drain", &e))
            .and_then(|()| self.pull());
        out.append(&mut self.ready);
        self.gate();
        // The MFT starts a new stream after the drain; pictures still missing are gone.
        self.pending.clear();
        // SAFETY: a plain message to the live MFT.
        let _ = unsafe {
            self.mft
                .ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)
        };
        pulled
    }

    fn max_surfaces(&self) -> usize {
        if self.native_failed {
            return 0;
        }
        self.gpu.as_ref().map_or(0, Gpu::slots)
    }

    fn stats(&self) -> DecoderStats {
        let mut s = DecoderStats::default();
        s.pictures = self.stats.pictures.load(Ordering::Relaxed);
        s.dropped_no_surface = self.stats.dropped_no_surface.load(Ordering::Relaxed);
        s.cpu_copies = self.stats.cpu_copies.load(Ordering::Relaxed);
        s.need_keyframe = self.stats.need_keyframe.load(Ordering::Relaxed);
        s
    }
}

impl Drop for MfH264Decoder {
    fn drop(&mut self) {
        self.ready.clear();
        // SAFETY: a plain message to the live MFT before it is released.
        let _ = unsafe { self.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING, 0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_buffer_ring_reuses_dropped_allocation() {
        let mut ring = SystemBufferRing::default();
        assert!(ring.slots.is_empty(), "zero cost before first CPU copy");

        let (slot1, mut buf1) = ring.claim(64);
        assert_eq!(slot1, None);
        buf1.fill(0xAA);
        let first = ring.finish(slot1, buf1);
        let first_ptr = first.as_ptr();
        assert_eq!(ring.slots.len(), 1);

        // While `first` is held downstream, a second claim allocates a new slot
        // and leaves `first` intact.
        let (slot2, mut buf2) = ring.claim(64);
        assert_eq!(slot2, None);
        buf2.fill(0xBB);
        let second = ring.finish(slot2, buf2);
        assert_ne!(second.as_ptr(), first_ptr);
        assert!(first.iter().all(|&b| b == 0xAA));
        assert_eq!(ring.slots.len(), 2);

        // Dropping `first` makes slot 0 unique; the next claim reuses its buffer.
        drop(first);
        let (slot3, mut buf3) = ring.claim(64);
        assert_eq!(slot3, Some(0));
        buf3.fill(0xCC);
        let third = ring.finish(slot3, buf3);
        assert_eq!(third.as_ptr(), first_ptr);
        assert!(second.iter().all(|&b| b == 0xBB));
    }

    #[test]
    fn system_buffer_ring_handles_size_change_and_release() {
        let mut ring = SystemBufferRing::default();
        let (slot, buf) = ring.claim(128);
        let first = ring.finish(slot, buf);
        let ptr = first.as_ptr();
        drop(first);

        // Shrinking keeps the existing allocation.
        let (slot, buf) = ring.claim(64);
        assert_eq!(slot, Some(0));
        assert_eq!(buf.len(), 64);
        // Releasing after a failed copy keeps the slot reusable.
        ring.release(slot, buf);

        let (slot, buf) = ring.claim(128);
        assert_eq!(slot, Some(0));
        assert_eq!(buf.len(), 128);
        let reused = ring.finish(slot, buf);
        assert_eq!(reused.as_ptr(), ptr);
    }
}
