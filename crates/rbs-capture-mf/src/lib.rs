//! Media Foundation adapter for the RBS capture port (`docs/specs/capture-port.md`):
//! Windows cameras, delivered in their native uncompressed formats in system memory.
//!
//! # How frames travel
//!
//! - `enumerate` lists video capture devices and reads each one's native media types
//!   through a short-lived media source; nothing stays open.
//! - `open` reads the device's types again, picks one with
//!   [`rbs_capture::camera::choose_mode`] and releases the device (Standby, P13: the
//!   camera light stays off).
//! - `start` creates the media source and an asynchronous source reader with format
//!   converters disabled, sets the chosen native type and requests samples. Media
//!   Foundation calls the reader callback on its work queue threads.
//! - The callback, for NV12 when the request names a D3D adapter, copies the locked
//!   picture into an NT shared texture and publishes the handle. Every other picture
//!   is copied into the slot's system buffer. Either way the Media Foundation buffer
//!   is unlocked before the callback returns, and the copy is counted in `cpu_copied`.
//! - `latest_frame` on the render thread takes the newest slot. A texture slot is a
//!   native frame; a system slot shares the slot's buffer. It does not allocate, lock
//!   or call into the OS.
//!
//! On other platforms the factory compiles and probes as unavailable, so the engine can
//! register it unconditionally.

// The platform-neutral half is only called by the Windows backend and the tests.
#![cfg_attr(not(windows), allow(dead_code))]

use std::cell::UnsafeCell;
use std::sync::Arc;

use bytes::BytesMut;
use rbs_capture::handoff::{FrameMeta, FramePacing, PACED_PENDING_LIMIT, Ring};
use rbs_core::media::{
    Bytes, ColorPrimaries, ColorRange, ColorSpace, D3dApi, Lease, LeaseOwner, MatrixCoefficients,
    NativeSurface, PixelFormat, PlaneLayout, Size, SurfaceSync, SystemFrame, TransferFunction,
    VideoFormat, VideoFrame,
};
use rbs_core::time::Timestamp;

/// Planes a frame can have (`rbs_core`'s limit for system frames).
const MAX_PLANES: usize = 3;

#[cfg(windows)]
mod gpu_nv12;

/// The camera callback's NV12 copy into a shared texture, for the `gpu_nv12`
/// benchmark only (hot-path measurement, `measure-performance` skill).
#[cfg(windows)]
#[doc(hidden)]
pub mod bench {
    use rbs_core::media::Size;

    /// A shared NV12 texture ring on the first adapter.
    pub struct Nv12Ring(crate::gpu_nv12::GpuRing);

    impl Nv12Ring {
        /// `None` when the first adapter cannot share NV12 textures.
        pub fn open(width: u32, height: u32, slots: usize) -> Option<Self> {
            let luid = crate::gpu_nv12::first_adapter_luid()?;
            crate::gpu_nv12::GpuRing::open(luid, Size::new(width, height), slots).map(Self)
        }

        /// What the callback does with one locked picture: copy, signal, flush.
        /// `picture` holds `height` luma rows and `height / 2` chroma rows of `pitch`
        /// bytes. `false` when the copy failed.
        pub fn write(&self, slot: usize, picture: &[u8], pitch: u32, height: u32) -> bool {
            let rows = height as usize + height as usize / 2;
            if picture.len() < pitch as usize * rows {
                return false;
            }
            self.0
                .write(slot, picture.as_ptr(), pitch, height)
                .is_some()
        }
    }
}
/// Camera return watches (ADR-0264), the platform-neutral half.
mod arrival;
/// Camera to microphone pairing by container id (ADR-0096 decision 5).
mod pairing;
#[cfg(windows)]
mod win;

/// Adapter id.
pub const ADAPTER_ID: &str = "org.rbs.capture.mf";

/// Frames the consumer may hold at once without stopping delivery.
pub const FRAMES_IN_FLIGHT: usize = 3;

/// Slots of the hand-off ring per session: the consumer may hold [`FRAMES_IN_FLIGHT`],
/// up to `PACED_PENDING_LIMIT` frames wait for their tick (ADR-0265) and one is filled
/// by the reader callback.
pub const RING_SLOTS: usize = rbs_capture::handoff::paced_ring_slots(FRAMES_IN_FLIGHT);

/// The pixel formats this adapter delivers, in the order it lists them.
pub const PIXEL_FORMATS: [PixelFormat; 4] = [
    PixelFormat::Nv12,
    PixelFormat::Yuy2,
    PixelFormat::I420,
    PixelFormat::Bgra8,
];

pub use platform::MfCaptureFactory;

#[cfg(windows)]
mod platform {
    pub use crate::win::MfCaptureFactory;
}

#[cfg(not(windows))]
mod platform {
    use rbs_capture::{CaptureError, CaptureFactory, CaptureRequest, CaptureSession};
    use rbs_capture::{CaptureTarget, TargetKind};
    use rbs_core::capability::CapabilitySet;
    use rbs_core::registry::{AdapterFactory, AdapterId, ProbeError};

    /// Factory of the Media Foundation camera adapter. Unavailable on this platform.
    #[derive(Debug, Default)]
    pub struct MfCaptureFactory;

    impl MfCaptureFactory {
        /// Creates the factory. Does nothing until used.
        pub fn new() -> Self {
            Self
        }
    }

    impl AdapterFactory for MfCaptureFactory {
        fn id(&self) -> AdapterId {
            AdapterId::new(crate::ADAPTER_ID)
        }

        fn display_name(&self) -> &str {
            "Media Foundation cameras"
        }

        fn probe(&self) -> Result<CapabilitySet, ProbeError> {
            Err(ProbeError::new("Media Foundation needs Windows"))
        }
    }

    impl CaptureFactory for MfCaptureFactory {
        fn enumerate(&self, _kind: TargetKind) -> Result<Vec<CaptureTarget>, CaptureError> {
            Err(CaptureError::Unsupported("Media Foundation needs Windows"))
        }

        fn open(&self, _request: &CaptureRequest) -> Result<Box<dyn CaptureSession>, CaptureError> {
            Err(CaptureError::Unsupported("Media Foundation needs Windows"))
        }
    }
}

/// `D3DFMT_X8R8G8B8`, the first field of `MFVideoFormat_RGB32`: B, G, R, X bytes.
const SUBTYPE_RGB32: u32 = 22;

/// The pixel format of a Media Foundation video subtype, from the subtype GUID's first
/// field (`MFVideoFormat_*` GUIDs are a FOURCC or `D3DFORMAT` plus a fixed base).
/// Compressed and other formats are `None`.
pub(crate) fn pixel_format_of_subtype(data1: u32) -> Option<PixelFormat> {
    const fn fourcc(code: &[u8; 4]) -> u32 {
        u32::from_le_bytes(*code)
    }
    match data1 {
        x if x == fourcc(b"NV12") => Some(PixelFormat::Nv12),
        x if x == fourcc(b"YUY2") => Some(PixelFormat::Yuy2),
        x if x == fourcc(b"I420") || x == fourcc(b"IYUV") => Some(PixelFormat::I420),
        SUBTYPE_RGB32 => Some(PixelFormat::Bgra8),
        _ => None,
    }
}

/// `MFVideoTransferMatrix_BT709`.
pub(crate) const MATRIX_BT709: u32 = 1;
/// `MFVideoTransferMatrix_BT601`.
pub(crate) const MATRIX_BT601: u32 = 2;
/// `MFNominalRange_0_255`.
pub(crate) const RANGE_FULL: u32 = 1;
/// `MFNominalRange_16_235`.
pub(crate) const RANGE_LIMITED: u32 = 2;

/// The colour of frames of `pf` from a media type's `MF_MT_YUV_MATRIX` and
/// `MF_MT_VIDEO_NOMINAL_RANGE`. Without them Media Foundation's defaults apply: BT.601
/// below 720 lines, BT.709 from 720 lines, limited range. RGB is sRGB.
pub(crate) fn color_of(
    pf: PixelFormat,
    matrix: Option<u32>,
    range: Option<u32>,
    height: u32,
) -> ColorSpace {
    if pf == PixelFormat::Bgra8 {
        return ColorSpace::SRGB;
    }
    let matrix = match matrix {
        Some(MATRIX_BT601) => MatrixCoefficients::Bt601,
        Some(MATRIX_BT709) => MatrixCoefficients::Bt709,
        _ if height < 720 => MatrixCoefficients::Bt601,
        _ => MatrixCoefficients::Bt709,
    };
    let range = match range {
        Some(RANGE_FULL) => ColorRange::Full,
        Some(RANGE_LIMITED) | Some(_) | None => ColorRange::Limited,
    };
    ColorSpace::new(
        ColorPrimaries::Bt709,
        TransferFunction::Bt709,
        matrix,
        range,
    )
}

/// Where the picture of a locked Media Foundation buffer lies: `bytes` is the whole
/// buffer, `scan0` the offset of the first row of the top line in it, `pitch` the
/// bytes from one row to the next (negative for bottom-up RGB). Planes after the first
/// follow the first after `height` rows, with the chroma pitch of the format.
#[derive(Debug, Clone, Copy)]
pub(crate) struct SourceLayout {
    pub(crate) scan0: usize,
    pub(crate) pitch: isize,
}

/// Copies a `pf` picture of `size` from `bytes` (laid out as `layout` says) into `out`,
/// tightly packed, and returns the plane layouts. BGRX pixels get an opaque alpha.
/// Returns `None`, leaving `out` cleared, when the layout does not fit in `bytes`.
/// Reuses `out`'s capacity: allocates only when the picture grows.
pub(crate) fn copy_picture(
    pf: PixelFormat,
    size: Size,
    bytes: &[u8],
    layout: SourceLayout,
    out: &mut BytesMut,
) -> Option<([PlaneLayout; MAX_PLANES], usize)> {
    out.clear();
    let count = pf.plane_count();
    if count == 0 || count > MAX_PLANES || size.is_empty() {
        return None;
    }
    // Planar formats are never stored bottom-up.
    if count > 1 && layout.pitch <= 0 {
        return None;
    }
    let mut planes = [PlaneLayout::default(); MAX_PLANES];
    let mut total = 0usize;
    for (plane, entry) in planes.iter_mut().enumerate().take(count) {
        let row = usize::try_from(pf.min_row_bytes(plane, size.width)?).ok()?;
        let rows = pf.plane_rows(plane, size.height)? as usize;
        *entry = PlaneLayout {
            offset: total,
            stride: row,
        };
        total = total.checked_add(row.checked_mul(rows)?)?;
    }
    out.resize(total, 0);

    // Source pitch and start of each plane, relative to `scan0`.
    let luma_pitch = layout.pitch;
    let mut start = 0isize;
    for (plane, entry) in planes.iter().copied().enumerate().take(count) {
        let pitch = match (pf, plane) {
            (PixelFormat::I420, 1 | 2) => luma_pitch / 2,
            _ => luma_pitch,
        };
        // Rows of one plane must not overlap (an odd I420 width with a tight pitch).
        if pitch.unsigned_abs() < entry.stride {
            out.clear();
            return None;
        }
        let rows = pf.plane_rows(plane, size.height)? as usize;
        let dst = out.get_mut(entry.offset..entry.offset + entry.stride * rows)?;
        for (index, dst_row) in dst.chunks_exact_mut(entry.stride).enumerate() {
            let from = (layout.scan0 as isize)
                .checked_add(start)?
                .checked_add(pitch.checked_mul(index as isize)?)?;
            let from = usize::try_from(from).ok()?;
            let Some(src_row) = bytes.get(from..from + entry.stride) else {
                out.clear();
                return None;
            };
            dst_row.copy_from_slice(src_row);
            if pf == PixelFormat::Bgra8 {
                for pixel in dst_row.chunks_exact_mut(4) {
                    pixel[3] = 0xff;
                }
            }
        }
        start = start.checked_add(pitch.checked_mul(rows as isize)?)?;
    }
    Some((planes, count))
}

/// A slot published as an NT shared texture instead of system bytes.
#[derive(Clone, Copy)]
pub(crate) struct NativeSlot {
    /// NT handle of the slot's texture. Stays open while this `Shared` lives.
    pub texture: u64,
    /// NT handle of the session fence.
    pub fence: u64,
    /// Value signalled after this picture was written.
    pub value: u64,
    /// Adapter the texture was created on.
    pub luid: u64,
}

/// One slot's picture.
pub(crate) struct Slot {
    pub(crate) data: Bytes,
    pub(crate) planes: [PlaneLayout; MAX_PLANES],
    pub(crate) plane_count: usize,
    /// Set when the picture is an NT texture. `data` is then empty.
    pub(crate) native: Option<NativeSlot>,
}

/// The ring and the pictures its slots hold. Frames hold an `Arc` of it.
pub(crate) struct Shared {
    pub(crate) ring: Ring,
    slots: Box<[UnsafeCell<Slot>]>,
    /// NV12 textures the native slots name. Kept here so a lease keeps the handles open.
    #[cfg(windows)]
    gpu: Option<gpu_nv12::GpuRing>,
}

// SAFETY: a slot's cell is written only by the producer while it holds the slot's claim
// (reference count 1, not yet published), and read only by the consumer after `take`
// handed it a reference. The ring's protocol makes these exclusive: a claimed,
// unpublished slot is never taken, and a slot is claimed again only once every
// reference is released. The ring's AcqRel publish and take order the write before the
// read; the lease's Release decrement and the claim's Acquire order the read before the
// next write. The contents (`Bytes`, plain data) are `Send`.
unsafe impl Sync for Shared {}

impl Shared {
    pub(crate) fn new() -> Self {
        #[cfg(windows)]
        {
            Self::with_ring(None)
        }
        #[cfg(not(windows))]
        {
            Self::with_ring()
        }
    }

    #[cfg(windows)]
    fn with_ring(gpu: Option<gpu_nv12::GpuRing>) -> Self {
        Self::build(gpu)
    }

    #[cfg(not(windows))]
    fn with_ring() -> Self {
        Self::build()
    }

    fn build(#[cfg(windows)] gpu: Option<gpu_nv12::GpuRing>) -> Self {
        Self {
            ring: Ring::new(&[0; RING_SLOTS]).with_pending_limit(PACED_PENDING_LIMIT),
            slots: (0..RING_SLOTS)
                .map(|_| {
                    UnsafeCell::new(Slot {
                        data: Bytes::new(),
                        planes: [PlaneLayout::default(); MAX_PLANES],
                        plane_count: 0,
                        native: None,
                    })
                })
                .collect(),
            #[cfg(windows)]
            gpu,
        }
    }

    /// A ring whose NV12 slots are NT shared textures on `luid`. `None` when the
    /// device cannot create them; the caller keeps the system-memory copy.
    #[cfg(windows)]
    pub(crate) fn with_nv12(luid: u64, size: Size) -> Option<Self> {
        let gpu = gpu_nv12::GpuRing::open(luid, size, RING_SLOTS)?;
        Some(Self::with_ring(Some(gpu)))
    }

    /// Copies a packed NV12 picture into this slot's shared texture and records the
    /// handle. `None` when this ring has no textures or the copy fails; the caller
    /// then keeps the system-memory picture.
    ///
    /// # Safety
    ///
    /// The caller holds `slot`'s claim. `src` addresses `pitch` bytes per luma row
    /// for `height` rows, then the chroma rows, and stays readable until this returns.
    #[cfg(windows)]
    pub(crate) unsafe fn upload_nv12(
        &self,
        slot: usize,
        src: *const u8,
        pitch: u32,
        height: u32,
    ) -> Option<()> {
        let native = self.gpu.as_ref()?.write(slot, src, pitch, height)?;
        // SAFETY: the caller holds the claim.
        let contents = unsafe { self.slot_mut(slot) }?;
        contents.native = Some(native);
        contents.data = Bytes::new();
        contents.plane_count = 0;
        Some(())
    }

    /// The slot's contents, for the producer.
    ///
    /// # Safety
    ///
    /// The caller holds `slot`'s claim (returned by `Ring::claim`, not yet published or
    /// abandoned), or the producer has ended and no frame refers to the slot.
    #[allow(
        clippy::mut_from_ref,
        reason = "interior mutability through UnsafeCell"
    )]
    pub(crate) unsafe fn slot_mut(&self, slot: usize) -> Option<&mut Slot> {
        // SAFETY: exclusive by the caller's contract and the ring protocol (see the
        // `Sync` impl).
        self.slots.get(slot).map(|cell| unsafe { &mut *cell.get() })
    }

    /// Bytes held by the slots.
    ///
    /// # Safety
    ///
    /// No slot is being written: the producer has ended.
    pub(crate) unsafe fn held_bytes(&self) -> u64 {
        self.slots
            .iter()
            // SAFETY: no writer by the caller's contract; readers only read.
            .map(|cell| unsafe { (*cell.get()).data.len() as u64 })
            .sum()
    }
}

// SAFETY: delegates to `Ring`, whose counting is exact when its calling protocol is
// followed (`rbs_capture::handoff::Ring`): the producer publishes, abandons and
// replaces only slots it claimed, and every lease releases exactly the reference it
// adopted or retained. A slot's buffer is only replaced while the slot is claimed, so
// it stays unchanged while any lease (which holds an `Arc<Shared>`) refers to it.
// Neither method locks.
unsafe impl LeaseOwner for Shared {
    fn retain(&self, token: u64) {
        self.ring.retain(token);
    }

    fn release(&self, token: u64) {
        self.ring.release(token);
    }
}

/// Fills a claimed slot with a copy of a picture. On `None` the slot is unchanged
/// except that its buffer may be emptied.
///
/// # Safety
///
/// The caller holds `slot`'s claim (see [`Shared::slot_mut`]).
pub(crate) unsafe fn fill_slot(
    shared: &Shared,
    slot: usize,
    pf: PixelFormat,
    size: Size,
    bytes: &[u8],
    layout: SourceLayout,
) -> Option<()> {
    // SAFETY: the caller holds the claim.
    let contents = unsafe { shared.slot_mut(slot) }?;
    let previous = std::mem::take(&mut contents.data);
    // The slot is free, so no frame shares its buffer and it converts back without a
    // copy; a buffer still shared somewhere (never, by the ring protocol) is replaced.
    let mut out = previous.try_into_mut().unwrap_or_default();
    let (planes, count) = copy_picture(pf, size, bytes, layout, &mut out)?;
    let data = out.freeze();
    // Promote to shared storage here, so the render thread's clone only bumps a
    // reference count. This allocates the small shared header of `bytes`, never the
    // pixel buffer, whose capacity is reused.
    drop(data.clone());
    contents.data = data;
    contents.planes = planes;
    contents.plane_count = count;
    contents.native = None;
    Some(())
}

/// Builds frames from published slots on the render thread.
pub(crate) struct Consumer {
    shared: Arc<Shared>,
    owner: Arc<dyn LeaseOwner>,
    format: VideoFormat,
    delivered: u64,
    pacing: FramePacing,
}

impl Consumer {
    /// A consumer of `shared`'s ring delivering frames of `format` (its size follows
    /// the published frames).
    pub(crate) fn new(shared: Arc<Shared>, format: VideoFormat) -> Self {
        let owner: Arc<dyn LeaseOwner> = Arc::clone(&shared) as Arc<dyn LeaseOwner>;
        Self {
            shared,
            owner,
            format,
            delivered: 0,
            pacing: FramePacing::new(),
        }
    }

    /// The format of the last delivered frame (the open format before the first).
    pub(crate) fn format(&self) -> VideoFormat {
        self.format
    }

    /// Frames returned by [`Consumer::next`].
    pub(crate) fn delivered(&self) -> u64 {
        self.delivered
    }

    /// The pacing state, for the stop report (ADR-0265).
    #[cfg_attr(not(windows), allow(dead_code))]
    pub(crate) fn pacing(&self) -> &FramePacing {
        &self.pacing
    }

    /// The newest published frame, if one arrived since the last call. Does not
    /// allocate, free, lock or block.
    pub(crate) fn next(&mut self) -> Option<VideoFrame> {
        let taken = self.shared.ring.take()?;
        self.deliver(taken)
    }

    /// The frame due at render tick `tick` (ADR-0265, `Ring::take_due`), if any. Does
    /// not allocate, free, lock or block.
    pub(crate) fn next_due(&mut self, tick: Timestamp) -> Option<VideoFrame> {
        let taken = self.shared.ring.take_due(&mut self.pacing, tick)?;
        self.deliver(taken)
    }

    fn deliver(&mut self, (slot, meta): (usize, FrameMeta)) -> Option<VideoFrame> {
        // SAFETY: `take` and `take_due` move exactly one reference of `slot` to this call; the lease
        // adopts it and releases it when the frame and its clones are dropped.
        let lease = unsafe { Lease::adopt(Arc::clone(&self.owner), slot as u64) };
        let cell = self.shared.slots.get(slot)?;
        // SAFETY: the slot is read-only while referenced (see the `Sync` impl).
        let contents = unsafe { &*cell.get() };
        let size = Size::new(meta.width, meta.height);
        let format = VideoFormat::new(size, self.format.pixel_format, self.format.color);
        if let Some(native) = contents.native {
            // SAFETY: `texture` and `fence` are NT handles owned by `shared.gpu`, which
            // this lease keeps alive. The producer signalled `value` after writing the
            // texture and does not write it again until the lease is released.
            let frame = unsafe {
                VideoFrame::native(
                    format,
                    Timestamp::from_nanos(meta.timestamp),
                    NativeSurface::d3d_shared_handle(
                        native.texture,
                        true,
                        D3dApi::D3d11,
                        native.luid,
                    ),
                    SurfaceSync::timeline_fence(native.fence, native.value),
                    lease,
                )
            };
            self.format = format;
            self.delivered += 1;
            return Some(
                frame
                    .with_sequence(meta.sequence)
                    .with_source_time(meta.source_time),
            );
        }
        let planes = contents.planes.get(..contents.plane_count)?;
        // A reference count clone: the producer promoted the buffer to shared storage.
        let system = SystemFrame::new(format, contents.data.clone(), planes).ok()?;
        let frame = VideoFrame::system(Timestamp::from_nanos(meta.timestamp), system, Some(lease));
        self.format = format;
        self.delivered += 1;
        Some(
            frame
                .with_sequence(meta.sequence)
                .with_source_time(meta.source_time),
        )
    }
}

/// Shortest camera run whose rate is judged at stop: a shorter one (a quick scene
/// switch) has too few frames to say anything.
pub(crate) const RATE_JUDGED_AFTER: std::time::Duration = std::time::Duration::from_secs(5);

/// Share of the requested rate below which a run is reported as short of it.
const RATE_SHORT_BELOW: f64 = 0.9;

/// What a camera run delivered, for the stop line of the diagnostics log.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct RunRate {
    /// Frames the device sent per second over the run, dropped ones included.
    pub(crate) fps: f64,
    /// The run lasted [`RATE_JUDGED_AFTER`] or more and stayed under 90 % of the
    /// requested rate.
    pub(crate) short_of_request: bool,
}

/// The rate of a run of `arrived` device frames over `elapsed`, against `requested`.
pub(crate) fn run_rate(
    arrived: u64,
    elapsed: std::time::Duration,
    requested: rbs_core::timing::FrameRate,
) -> RunRate {
    let secs = elapsed.as_secs_f64();
    // Diagnostics only: a frame count far below 2^52 converts exactly.
    #[allow(clippy::cast_precision_loss)]
    let fps = if secs > 0.0 {
        arrived as f64 / secs
    } else {
        0.0
    };
    let wanted = requested.per_second().as_f64();
    RunRate {
        fps,
        short_of_request: elapsed >= RATE_JUDGED_AFTER && fps < wanted * RATE_SHORT_BELOW,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rbs_core::timing::FrameRate;
    use std::time::Duration;

    #[test]
    fn a_full_rate_run_is_not_short() {
        let r = run_rate(1_800, Duration::from_secs(60), FrameRate::FPS_30);
        assert!((r.fps - 30.0).abs() < 1e-9);
        assert!(!r.short_of_request);
    }

    #[test]
    fn a_run_under_ninety_percent_is_short() {
        // 26 frames a second against 30 requested (a camera repeating or holding frames).
        let r = run_rate(1_560, Duration::from_secs(60), FrameRate::FPS_30);
        assert!((r.fps - 26.0).abs() < 1e-9);
        assert!(r.short_of_request);
        // 29.97 from a device against 30 requested is not short.
        let r = run_rate(29_970, Duration::from_secs(1_000), FrameRate::FPS_30);
        assert!(!r.short_of_request);
    }

    #[test]
    fn a_short_or_empty_run_is_not_judged() {
        let r = run_rate(10, Duration::from_secs(4), FrameRate::FPS_30);
        assert!(!r.short_of_request);
        let r = run_rate(0, Duration::ZERO, FrameRate::FPS_30);
        assert_eq!(r.fps, 0.0);
        assert!(!r.short_of_request);
    }
    use rbs_core::media::{FramePayload, MemoryKind};

    #[test]
    fn subtypes_map_to_pixel_formats() {
        let f = |c: &[u8; 4]| pixel_format_of_subtype(u32::from_le_bytes(*c));
        assert_eq!(f(b"NV12"), Some(PixelFormat::Nv12));
        assert_eq!(f(b"YUY2"), Some(PixelFormat::Yuy2));
        assert_eq!(f(b"I420"), Some(PixelFormat::I420));
        assert_eq!(f(b"IYUV"), Some(PixelFormat::I420));
        assert_eq!(f(b"MJPG"), None);
        assert_eq!(pixel_format_of_subtype(22), Some(PixelFormat::Bgra8));
    }

    #[test]
    fn colour_follows_the_media_type_and_its_defaults() {
        let c = color_of(PixelFormat::Nv12, None, None, 480);
        assert_eq!(
            (c.matrix, c.range),
            (MatrixCoefficients::Bt601, ColorRange::Limited)
        );
        let c = color_of(PixelFormat::Nv12, None, None, 720);
        assert_eq!(c.matrix, MatrixCoefficients::Bt709);
        let c = color_of(
            PixelFormat::Yuy2,
            Some(MATRIX_BT601),
            Some(RANGE_FULL),
            1080,
        );
        assert_eq!(
            (c.matrix, c.range),
            (MatrixCoefficients::Bt601, ColorRange::Full)
        );
        assert_eq!(
            color_of(PixelFormat::Bgra8, None, None, 480),
            ColorSpace::SRGB
        );
    }

    #[test]
    fn nv12_planes_are_packed_from_a_padded_pitch() {
        // 4x2 NV12 with pitch 8: Y rows then one UV row, two bytes of padding each.
        let mut src = vec![0u8; 8 * 3];
        for (i, b) in src.iter_mut().enumerate() {
            *b = i as u8;
        }
        let mut out = BytesMut::new();
        let layout = SourceLayout { scan0: 0, pitch: 8 };
        let Some((planes, count)) =
            copy_picture(PixelFormat::Nv12, Size::new(4, 2), &src, layout, &mut out)
        else {
            panic!("fits")
        };
        assert_eq!(count, 2);
        assert_eq!(planes[1].offset, 8);
        assert_eq!(&out[..], &[0, 1, 2, 3, 8, 9, 10, 11, 16, 17, 18, 19]);
    }

    #[test]
    fn i420_chroma_uses_half_the_pitch() {
        // 4x2 I420, pitch 6: Y 2 rows of 6, U 1 row of 3, V 1 row of 3.
        let src: Vec<u8> = (0..18).collect();
        let mut out = BytesMut::new();
        let layout = SourceLayout { scan0: 0, pitch: 6 };
        let r = copy_picture(PixelFormat::I420, Size::new(4, 2), &src, layout, &mut out);
        assert!(r.is_some());
        assert_eq!(&out[..], &[0, 1, 2, 3, 6, 7, 8, 9, 12, 13, 15, 16]);
    }

    #[test]
    fn bottom_up_rgb_is_flipped_and_made_opaque() {
        // 1x2 BGRX stored bottom-up: scan0 points at the last row, pitch is negative.
        let src = [10, 11, 12, 0, 20, 21, 22, 0];
        let mut out = BytesMut::new();
        let layout = SourceLayout {
            scan0: 4,
            pitch: -4,
        };
        let r = copy_picture(PixelFormat::Bgra8, Size::new(1, 2), &src, layout, &mut out);
        assert!(r.is_some());
        assert_eq!(&out[..], &[20, 21, 22, 255, 10, 11, 12, 255]);
    }

    #[test]
    fn overlapping_chroma_rows_are_refused() {
        // 5x2 I420 with pitch 5: chroma rows need 3 bytes but the pitch gives 2.
        let src = [0u8; 64];
        let mut out = BytesMut::new();
        let layout = SourceLayout { scan0: 0, pitch: 5 };
        assert!(copy_picture(PixelFormat::I420, Size::new(5, 2), &src, layout, &mut out).is_none());
    }

    #[test]
    fn layouts_outside_the_buffer_are_refused() {
        let src = [0u8; 10];
        let mut out = BytesMut::new();
        let short = SourceLayout { scan0: 0, pitch: 8 };
        assert!(copy_picture(PixelFormat::Yuy2, Size::new(4, 2), &src, short, &mut out).is_none());
        assert!(out.is_empty());
        let up = SourceLayout {
            scan0: 0,
            pitch: -4,
        };
        assert!(copy_picture(PixelFormat::Bgra8, Size::new(1, 2), &src, up, &mut out).is_none());
        let planar_up = SourceLayout {
            scan0: 8,
            pitch: -4,
        };
        assert!(
            copy_picture(
                PixelFormat::Nv12,
                Size::new(4, 2),
                &src,
                planar_up,
                &mut out
            )
            .is_none()
        );
    }

    fn publish(shared: &Shared, sequence: u64, src: &[u8]) -> bool {
        let Some(slot) = shared.ring.claim() else {
            return false;
        };
        let layout = SourceLayout {
            scan0: 0,
            pitch: 128,
        };
        // SAFETY: the slot was just claimed by this thread.
        let filled = unsafe {
            fill_slot(
                shared,
                slot,
                PixelFormat::Yuy2,
                Size::new(64, 32),
                src,
                layout,
            )
        };
        if filled.is_none() {
            shared.ring.abandon(slot);
            return false;
        }
        shared
            .ring
            .publish(slot, FrameMeta::new(100 + sequence, sequence, 0, 64, 32));
        true
    }

    fn consumer(shared: &Arc<Shared>) -> Consumer {
        let format = VideoFormat::new(
            Size::new(64, 32),
            PixelFormat::Yuy2,
            ColorSpace::BT709_LIMITED,
        );
        Consumer::new(Arc::clone(shared), format)
    }

    #[test]
    fn copies_become_system_frames() {
        let shared = Arc::new(Shared::new());
        let mut consumer = consumer(&shared);
        assert!(consumer.next().is_none());
        let src = vec![7u8; 128 * 32];
        assert!(publish(&shared, 3, &src));
        let Some(frame) = consumer.next() else {
            panic!("a frame")
        };
        assert_eq!(frame.memory_kind(), MemoryKind::System);
        assert_eq!(frame.format().pixel_format, PixelFormat::Yuy2);
        assert_eq!(frame.sequence(), 3);
        assert_eq!(frame.timestamp().as_nanos(), 103);
        let FramePayload::System(system) = frame.payload() else {
            panic!("system payload")
        };
        assert_eq!(system.plane(0).map(|p| (p.0.len(), p.1)), Some((4096, 128)));
        assert!(!shared.ring.is_idle());
        drop(frame);
        assert!(shared.ring.is_idle());
        assert_eq!(consumer.delivered(), 1);
        assert_eq!(shared.ring.misuses(), 0);
    }

    #[test]
    fn paced_reads_show_the_frame_due_at_each_tick() {
        // ADR-0265: three frames wait; each tick shows the one due by timestamp.
        let shared = Arc::new(Shared::new());
        assert_eq!(shared.ring.pending_limit(), PACED_PENDING_LIMIT);
        let mut consumer = consumer(&shared);
        let src = vec![7u8; 128 * 32];
        for sequence in 0..3 {
            assert!(publish(&shared, sequence, &src));
        }
        // Stamps are 100, 101 and 102 ns.
        let first = consumer.next_due(Timestamp::from_nanos(101));
        assert_eq!(first.as_ref().map(VideoFrame::sequence), Some(1));
        assert!(consumer.next_due(Timestamp::from_nanos(101)).is_none());
        drop(first);
        let second = consumer.next_due(Timestamp::from_nanos(150));
        assert_eq!(second.as_ref().map(VideoFrame::sequence), Some(2));
        drop(second);
        assert!(shared.ring.is_idle());
        assert_eq!(shared.ring.dropped(), 1);
        assert_eq!(consumer.delivered(), 2);
        assert_eq!(shared.ring.misuses(), 0);
    }

    #[test]
    fn frames_wait_for_their_tick_while_the_consumer_holds_its_in_flight_frames() {
        // SC-PC, BRIO on the D3D11 path (2026-12-18): the node and the GPU importer
        // hold FRAMES_IN_FLIGHT frames and the reader fills one more. Two frames still
        // wait for their tick: none is taken back, none is shown early.
        let shared = Arc::new(Shared::new());
        let mut consumer = consumer(&shared);
        let src = vec![7u8; 128 * 32];
        let mut held = Vec::new();
        for sequence in 0..FRAMES_IN_FLIGHT as u64 {
            assert!(publish(&shared, sequence, &src));
            let tick = Timestamp::from_nanos(100 + sequence);
            held.push(consumer.next_due(tick).expect("a due frame"));
        }
        // Stamped 110 and 111 ns: not due at a tick of 105 ns.
        assert!(publish(&shared, 10, &src));
        assert!(publish(&shared, 11, &src));
        let filling = shared.ring.claim().expect("a slot for the reader");
        assert!(consumer.next_due(Timestamp::from_nanos(105)).is_none());
        assert_eq!(shared.ring.dropped(), 0);
        shared.ring.abandon(filling);
        let due = consumer.next_due(Timestamp::from_nanos(112));
        assert_eq!(due.as_ref().map(VideoFrame::sequence), Some(11));
        drop(due);
        drop(held);
        assert!(shared.ring.is_idle());
        assert_eq!(shared.ring.misuses(), 0);
    }

    #[test]
    fn a_native_slot_is_a_shared_d3d11_frame() {
        let shared = Arc::new(Shared::new());
        let format = VideoFormat::new(
            Size::new(8, 8),
            PixelFormat::Nv12,
            ColorSpace::BT709_LIMITED,
        );
        let mut consumer = Consumer::new(Arc::clone(&shared), format);
        let Some(slot) = shared.ring.claim() else {
            panic!("slot");
        };
        // SAFETY: this thread holds the claim.
        unsafe {
            let Some(contents) = shared.slot_mut(slot) else {
                panic!("slot contents");
            };
            contents.native = Some(NativeSlot {
                texture: 11,
                fence: 22,
                value: 3,
                luid: 44,
            });
        }
        shared.ring.publish(slot, FrameMeta::new(50, 7, 0, 8, 8));
        let Some(frame) = consumer.next() else {
            panic!("frame");
        };
        assert_eq!(frame.memory_kind(), MemoryKind::D3d11);
        assert_eq!(frame.format().pixel_format, PixelFormat::Nv12);
        assert_eq!(frame.sequence(), 7);
        drop(frame);
        assert!(shared.ring.is_idle());
    }

    #[test]
    fn steady_state_reuses_buffers_and_never_allocates_on_the_render_thread() {
        let shared = Arc::new(Shared::new());
        let mut consumer = consumer(&shared);
        let src = vec![7u8; 128 * 32];
        // Warm every slot's buffer once.
        for seq in 0..RING_SLOTS as u64 * 2 {
            assert!(publish(&shared, seq, &src));
            drop(consumer.next());
        }
        for seq in 100..200 {
            let produced = allocation_counter::measure(|| {
                assert!(publish(&shared, seq, &src));
            });
            // The pixel buffer is reused; only `bytes`' small shared header is made
            // again when a frozen buffer is shared (off the render thread).
            assert!(
                produced.bytes_total < 256,
                "producer allocated {} bytes at {seq}",
                produced.bytes_total
            );
            let info = allocation_counter::measure(|| {
                drop(std::hint::black_box(consumer.next()));
            });
            assert_eq!(info.count_total, 0, "frame {seq} allocated");
        }
        assert!(shared.ring.is_idle());
    }
}
