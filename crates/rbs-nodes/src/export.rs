//! The video export node: canvas frames to encoder-ready frames, on the render partition
//! (spec `docs/specs/io-nodes.md`, "Video export node").

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use rbs_core::media::{
    ColorRange, ColorSpace, LeaseOwner, PictureId, PixelFormat, PlaneLayout, Size, SystemFrame,
    VideoFormat, VideoFrame, next_generation,
};
use rbs_core::pause::{HoldPicture, HoldSwitch, PauseWindow, Place, Window};
use rbs_core::time::Timestamp;
use rbs_gpu::download::{DownloadShare, DownloadStats, YuvDownload};
use rbs_gpu::node::GpuRuntime;
use rbs_gpu::{ScaleKernel, YuvFormat};
use rbs_graph::node::{LinkKind, NodeDescriptor, NodeKind, NodeTypeId, Pin};
use rbs_graph::runtime::{Node, NodeError, PrepareCtx, ProcessCtx};

/// Node type id of the video export.
pub const VIDEO_EXPORT_NODE_TYPE: &str = "org.rbs.video-export";
/// Index of the "canvas" input pin.
pub const CANVAS_PIN: usize = 0;
/// Index of the "video" output pin.
pub const VIDEO_PIN: usize = 0;
/// Index of the host-only "hold" input pin of an export that can be held
/// ([`video_export_hold_descriptor`]): the hold scene's canvas (ADR-0124 phase 2b).
pub const HOLD_PIN: usize = 1;

/// The video export's descriptor: kind `VideoFilter`, input "canvas", output "video".
pub fn video_export_descriptor() -> NodeDescriptor {
    NodeDescriptor::new(
        NodeTypeId::new_static(VIDEO_EXPORT_NODE_TYPE),
        NodeKind::VideoFilter,
        vec![Pin::one("canvas", LinkKind::Video)],
        vec![Pin::one("video", LinkKind::Video)],
    )
}

/// The descriptor of an export a stream's hold can take over
/// ([`VideoExportNode::with_hold`]): [`video_export_descriptor`] plus the host-only
/// input "hold", which carries the hold scene's canvas while one is bound (ADR-0124
/// phase 2b, media graph spec "Host-only inputs").
pub fn video_export_hold_descriptor() -> NodeDescriptor {
    NodeDescriptor::new(
        NodeTypeId::new_static(VIDEO_EXPORT_NODE_TYPE),
        NodeKind::VideoFilter,
        vec![
            Pin::one("canvas", LinkKind::Video),
            Pin::host_only("hold", LinkKind::Video),
        ],
        vec![Pin::one("video", LinkKind::Video)],
    )
}

/// Lease owners of the native exporters a chain's export node made, one per `prepare`
/// (restarts included). The composition root keeps this handle and drops the owners on
/// the control thread only after the chain's export and encoder nodes are released and
/// collected, so the last reference to an exporter's surfaces never falls on a
/// real-time thread (ADR-0147 decision 8).
#[derive(Default)]
pub struct LeaseOwners {
    owners: Mutex<Vec<Arc<dyn LeaseOwner>>>,
}

impl std::fmt::Debug for LeaseOwners {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LeaseOwners")
            .field("kept", &self.kept())
            .finish()
    }
}

impl LeaseOwners {
    /// Keeps `owner` until [`Self::take_all`]. Called from `prepare` (may allocate).
    pub fn keep(&self, owner: Arc<dyn LeaseOwner>) {
        if let Ok(mut owners) = self.owners.lock() {
            owners.push(owner);
        }
    }

    /// Owners kept now.
    pub fn kept(&self) -> usize {
        self.owners.lock().map(|o| o.len()).unwrap_or(0)
    }

    /// Hands every owner kept so far to the caller, who drops them off the real-time
    /// threads.
    pub fn take_all(&self) -> Vec<Arc<dyn LeaseOwner>> {
        self.owners
            .lock()
            .map(|mut o| std::mem::take(&mut *o))
            .unwrap_or_default()
    }
}

/// The native mode of an export (ADR-0147): the encoder reads exported GPU surfaces in
/// place, with no readback. The composition root chooses it when the encoder lists the
/// render device's native memory kind and opens that device (decision 1).
#[derive(Debug, Clone)]
pub struct NativeExport {
    /// Frames the encoder keeps after `submit` (`VideoEncoder::max_frames_held`).
    pub encoder_frames: usize,
    /// Where each `prepare` leaves its exporter's lease owner (decision 8).
    pub owners: Arc<LeaseOwners>,
}

/// Exported surfaces other holders keep at once besides the encoder: conversions in
/// flight (2), the export's output slot, the queue writer's held frame, the mailbox and
/// the queue reader's output slot (ADR-0147 decision 4).
pub const NATIVE_HOLDERS: usize = 6;

/// What turns canvases into encoder input: the readback (system memory, ADR-0038) or,
/// in native mode, an exporter whose surfaces the encoder reads in place (ADR-0147).
// One per export, built in `prepare` and never moved on the hot path: the size
// difference costs nothing, and a box would add an indirection per call.
#[allow(clippy::large_enum_variant)]
enum Conversion {
    Readback(YuvDownload),
    #[cfg(any(target_vendor = "apple", windows))]
    Native(rbs_gpu::native_export::NativeDownload),
}

macro_rules! each {
    ($conv:expr, $d:ident => $body:expr) => {
        match $conv {
            Conversion::Readback($d) => $body,
            #[cfg(any(target_vendor = "apple", windows))]
            Conversion::Native($d) => $body,
        }
    };
}

impl Conversion {
    fn kernel(&self) -> ScaleKernel {
        each!(self, d => d.kernel())
    }
    fn stats(&self) -> DownloadStats {
        each!(self, d => d.stats())
    }
    fn in_flight(&self) -> usize {
        each!(self, d => d.in_flight())
    }
    fn submit(
        &mut self,
        ctx: &rbs_gpu::GpuContext,
        pool: &rbs_gpu::TexturePool,
        canvas: &VideoFrame,
    ) -> Result<bool, rbs_gpu::GpuError> {
        each!(self, d => d.submit(ctx, pool, canvas))
    }
    fn submit_at(
        &mut self,
        ctx: &rbs_gpu::GpuContext,
        pool: &rbs_gpu::TexturePool,
        canvas: &VideoFrame,
        timestamp: Timestamp,
        sequence: u64,
    ) -> Result<bool, rbs_gpu::GpuError> {
        each!(self, d => d.submit_at(ctx, pool, canvas, timestamp, sequence))
    }
    fn submit_repeat(&mut self, timestamp: Timestamp, sequence: u64) -> bool {
        each!(self, d => d.submit_repeat(timestamp, sequence))
    }
    fn take_ready(
        &mut self,
        ctx: &rbs_gpu::GpuContext,
    ) -> Result<Option<VideoFrame>, rbs_gpu::GpuError> {
        each!(self, d => d.take_ready(ctx))
    }
    fn take_oldest(
        &mut self,
        ctx: &rbs_gpu::GpuContext,
    ) -> Result<Option<VideoFrame>, rbs_gpu::GpuError> {
        each!(self, d => d.take_oldest(ctx))
    }
}

/// The native memory kind and device this render device can export to encoders, if
/// any (ADR-0147 decision 1): decided by the device's graphics API, never by vendor.
/// Metal: IOSurfaces (macOS). D3D12: shared linear buffers (`d3d12_buffer`) on the
/// render adapter, named by its LUID. Vulkan has no exporter yet (ADR-0147 order of
/// work), so its chains read back.
pub fn export_preference(
    ctx: &rbs_gpu::GpuContext,
) -> Option<(rbs_core::media::MemoryKind, rbs_core::media::GpuDeviceId)> {
    match ctx.adapter().get_info().backend {
        #[cfg(target_vendor = "apple")]
        wgpu::Backend::Metal => Some((
            rbs_core::media::MemoryKind::Metal,
            rbs_core::media::GpuDeviceId::MetalRegistryId(0),
        )),
        #[cfg(windows)]
        wgpu::Backend::Dx12 => ctx.adapter_luid().map(|luid| {
            (
                rbs_core::media::MemoryKind::D3d12Buffer,
                rbs_core::media::GpuDeviceId::Luid(luid.to_le_bytes()),
            )
        }),
        _ => None,
    }
}

/// Counters of a video export node, readable from any thread.
#[derive(Debug, Default)]
pub struct ExportNodeStats {
    /// Frames put on the video output.
    pub frames: AtomicU64,
    /// Canvas frames not converted because every readback was in flight.
    pub busy: AtomicU64,
    /// Converted frames lost before delivery (stale, no free buffer or map failure).
    pub lost: AtomicU64,
    /// Readbacks still in flight when the node was released (a stop without
    /// `ExportEnd`). The stop cut them; they are not a drop while running, so
    /// the stream and recording summaries leave them out.
    pub released: AtomicU64,
    /// Timestamp in nanoseconds plus one of the last frame put on "video"; 0 before
    /// the first (ADR-0045: the studio compares it with the encoder's).
    pub last_frame: AtomicU64,
    /// Canvas frames not converted because the previous render tick ran longer than
    /// the export's budget ([`VideoExportNode::give_way_after`], ADR-0086 decision 9).
    /// Each is a gap in the file, never a shifted timestamp.
    pub gave_way: AtomicU64,
    /// Frames that repeated the picture before them because the canvas did not change
    /// (render on change, R-03): no conversion and no readback. Included in `frames`.
    pub repeated: AtomicU64,
    /// Canvas frames queued without a conversion of their own: another export of the
    /// same [`DownloadShare`] converted and read that picture back (R-01).
    pub joined: AtomicU64,
}

/// Ends a video export's input at a master-clock time (ADR-0045); shared between the
/// node and the control thread.
///
/// Until [`ExportEnd::end_at`] is called the export takes every canvas. Afterwards it
/// takes only canvases up to that time, keeps passing on the readbacks still in flight,
/// and reports [`ExportEnd::ended`] once every canvas it took is on its output. The
/// encoder then gets the last one on its own next tick, or on its final tick.
///
/// It also carries the export's one run-path value, `next` (ADR-0124 decision 3): the
/// earliest of the end time and the next pause instant, `u64::MAX` when neither is
/// set. The run path loads only `next`; at or past it the export reads the end and its
/// pause window. Only the end sets [`ExportEnd::ended`] and [`ExportEnd::requested`],
/// so a paused export never looks ended.
#[derive(Debug)]
pub struct ExportEnd {
    /// Nanoseconds of the last canvas time taken; `u64::MAX` while not ending.
    at: AtomicU64,
    /// The earliest of `at` and the next pause instant; `u64::MAX` for neither.
    next: AtomicU64,
    ended: AtomicBool,
}

impl Default for ExportEnd {
    fn default() -> Self {
        Self {
            at: AtomicU64::new(u64::MAX),
            next: AtomicU64::new(u64::MAX),
            ended: AtomicBool::new(false),
        }
    }
}

impl ExportEnd {
    /// Takes no canvas later than `at`. An earlier call with an earlier time wins.
    pub fn end_at(&self, at: Timestamp) {
        // `u64::MAX` means "open", so the latest representable end is one below it.
        let at = at.as_nanos().min(u64::MAX - 1);
        self.at.fetch_min(at, Ordering::SeqCst);
        self.next.fetch_min(at, Ordering::SeqCst);
    }

    /// Makes the export read its pause window from `at` on (ADR-0124): called by the
    /// control thread after it wrote a window whose pause begins at `at`. Lowers the
    /// run-path value with a compare-and-swap, never above an end.
    pub fn wake_at(&self, at: Timestamp) {
        self.next
            .fetch_min(at.as_nanos().min(u64::MAX - 1), Ordering::SeqCst);
    }

    /// Raises the run-path value from `seen` to the end (or "open") once the export
    /// has left a pause window behind. A failed swap means the end or a new window
    /// lowered it meanwhile: the lower value stays.
    fn settle(&self, seen: u64) {
        let end = self.at.load(Ordering::SeqCst);
        if end > seen {
            let _ = self
                .next
                .compare_exchange(seen, end, Ordering::SeqCst, Ordering::SeqCst);
        }
    }

    /// The time asked for by [`ExportEnd::end_at`], if any.
    pub fn requested(&self) -> Option<Timestamp> {
        match self.at.load(Ordering::Relaxed) {
            u64::MAX => None,
            at => Some(Timestamp::from_nanos(at)),
        }
    }

    /// True once the export, asked to end, has put every canvas it took on its output.
    pub fn ended(&self) -> bool {
        self.ended.load(Ordering::Acquire)
    }
}

/// A stream's hold as its export sees it (ADR-0124 decisions 12 and 13), shared with
/// the control thread.
///
/// While the switch is on, the export reads nothing back and sends a pinned picture
/// on each tick, stamped with the tick's time and a new sequence: the last frame it
/// sent ([`HoldPicture::Freeze`]) or the black frame the control thread put here
/// ([`HoldPicture::Black`]). The control thread turns the switch, then calls
/// [`ExportEnd::wake_at`] with [`Timestamp::ZERO`] so the export looks at it on its
/// next tick; the export goes back to its run path once the hold is over.
#[derive(Debug, Default)]
pub struct ExportHold {
    switch: Arc<HoldSwitch>,
    black: Mutex<Option<VideoFrame>>,
    /// Scene frames read back on the hold path so far (phase 2b): the control thread
    /// compares it to tell whether a hold scene's canvas arrives.
    scene_frames: AtomicU64,
}

impl ExportHold {
    /// A hold following `switch` (the same switch the stream's audio encoder follows).
    pub fn new(switch: Arc<HoldSwitch>) -> Self {
        Self {
            switch,
            black: Mutex::new(None),
            scene_frames: AtomicU64::new(0),
        }
    }

    /// Scene frames read back on the hold path so far (only grows).
    pub fn scene_frames(&self) -> u64 {
        self.scene_frames.load(Ordering::Relaxed)
    }

    /// The switch.
    pub fn switch(&self) -> &Arc<HoldSwitch> {
        &self.switch
    }

    /// Whether a black picture is ready for [`HoldPicture::Black`].
    pub fn has_black(&self) -> bool {
        self.black.lock().is_ok_and(|b| b.is_some())
    }

    /// Keeps `frame` as the black picture (made once by the control thread with
    /// [`black_frame`], never on the render thread).
    pub fn set_black(&self, frame: VideoFrame) {
        if let Ok(mut black) = self.black.lock() {
            *black = Some(frame);
        }
    }

    /// The black picture, without waiting: `None` when it is not there or the control
    /// thread holds the lock this instant.
    fn black(&self) -> Option<VideoFrame> {
        self.black.try_lock().ok()?.as_ref()?.share()
    }
}

/// A black picture in `format` (NV12 or P010, either range), in system memory as the
/// export's frames are. Allocates: for the control thread, before a black hold.
pub fn black_frame(format: VideoFormat) -> Option<VideoFrame> {
    let (w, h) = (format.size.width as usize, format.size.height as usize);
    let full = format.color.range == ColorRange::Full;
    let (luma, chroma): (u16, u16) = if full { (0, 512) } else { (64, 512) };
    let data = match format.pixel_format {
        PixelFormat::Nv12 => {
            let y = (luma >> 2) as u8;
            let c = (chroma >> 2) as u8;
            let mut d = vec![y; w * h];
            d.resize(w * h + w * h.div_ceil(2), c);
            d
        }
        PixelFormat::P010 => {
            let mut d = Vec::with_capacity((w * h + w * h.div_ceil(2)) * 2);
            for _ in 0..w * h {
                d.extend_from_slice(&(luma << 6).to_le_bytes());
            }
            for _ in 0..w * h.div_ceil(2) {
                d.extend_from_slice(&(chroma << 6).to_le_bytes());
            }
            d
        }
        _ => return None,
    };
    let sample = if format.pixel_format == PixelFormat::P010 {
        2
    } else {
        1
    };
    let stride = w * sample;
    let planes = [
        PlaneLayout { offset: 0, stride },
        PlaneLayout {
            offset: w * h * sample,
            stride,
        },
    ];
    let frame = SystemFrame::new(format, data.into(), &planes).ok()?;
    // Made once and shared for the whole hold: one picture id, so an encoder copies a
    // black hold at most once per input buffer (ADR-0146).
    Some(VideoFrame::system(Timestamp::ZERO, frame, None).with_picture(PictureId::next()))
}

/// A hold under way, as the export keeps it.
struct Held {
    picture: HoldPicture,
    /// The picture held, pinned (taken out of the ring, no copy): the program's last
    /// frame when the hold began, then the newest scene frame once one is read back
    /// (the program's buffer is released then). What `freeze` and `scene` send, kept
    /// while `black` is sent so a change back has it.
    frozen: Option<VideoFrame>,
    /// Program readbacks still in flight ahead of the first scene readback: the ring
    /// completes in submission order, so the next `ahead` slots taken are the
    /// program's and are dropped. The export tracks which pin a slot came from by
    /// this count, with no change to `rbs-gpu` (ADR-0124 phase 2b).
    ahead: usize,
    /// The last hold canvas submitted, so a canvas is read back once.
    last_scene: Option<(Timestamp, u64)>,
    /// The previous tick's time. On the run path a canvas leaves the export one tick
    /// after it was drawn, so a held frame carries the previous tick's time and the
    /// timestamps run on without a gap or a repeat on both edges of the hold.
    last_tick: Timestamp,
}

impl Held {
    /// The picture to send now, shared (no copy).
    fn picture(
        &self,
        hold: Option<&ExportHold>,
        native_black: Option<&VideoFrame>,
    ) -> Option<VideoFrame> {
        let black = || match native_black {
            Some(black) => black.share(),
            None => hold?.black(),
        };
        match self.picture {
            HoldPicture::Black | HoldPicture::SafeBlack => black(),
            // A safe scene: its first frame once read back, black until then; never
            // a program frame (ADR-0250 decision 8).
            HoldPicture::SafeScene => match self.frozen.as_ref() {
                Some(frame) => frame.share(),
                None => black(),
            },
            // Freeze, and Scene: the newest scene frame, or the frozen program frame
            // until the first one is read back.
            _ => self.frozen.as_ref()?.share(),
        }
    }
}

/// Converts the canvas on its input to NV12 or P010 for an encoder and puts the result
/// on "video", one or two ticks later.
///
/// Today the result is a system-memory frame read back without blocking
/// ([`YuvDownload`]): the encoders on Windows (NVENC, AMF) take only system memory.
/// Native GPU export (ADR-0025) replaces it per encoder once the encoder and the queue
/// between partitions can carry native frames (ADR-0038).
pub struct VideoExportNode {
    descriptor: NodeDescriptor,
    format: YuvFormat,
    /// Colour the planes are encoded with and the frames are tagged with.
    color: ColorSpace,
    /// Raises only the darkest tones before the Rec. 709 encode. The tag stays `color`.
    open_shadows: bool,
    /// Canvas the input frames are.
    canvas_width: u32,
    canvas_height: u32,
    /// Encoded picture. Equal to the canvas: the 1:1 download. Otherwise one scale.
    width: u32,
    height: u32,
    download: Option<Conversion>,
    /// Native mode (ADR-0147); `None` for the readback.
    native: Option<NativeExport>,
    /// The black hold picture in native mode: one exporter surface cleared at `prepare`
    /// and kept while the export lives; made only for an export with a hold (P13).
    native_black: Option<VideoFrame>,
    /// Shares the conversion and readback with the other exports of this share that
    /// have the same shape (R-01); `None` for an export with a readback of its own.
    share: Option<Arc<DownloadShare>>,
    last: Option<(Timestamp, u64)>,
    seen: DownloadStats,
    stats: Arc<ExportNodeStats>,
    end: Arc<ExportEnd>,
    /// An ISO track's rules (ADR-0086); `None` for the master's export, which then
    /// pays one branch per tick for them.
    track: Option<Box<Track>>,
    /// The recording's pause window (ADR-0124); `None` for an export that is never
    /// paused (a stream, the replay buffer, the virtual camera).
    pause: Option<Arc<PauseWindow>>,
    /// The last window read; kept when a read finds a write in progress.
    window: Window,
    /// Nanoseconds every frame is stamped earlier by: the time left out by the pauses
    /// already behind the export. 0 for an export never paused.
    shift: u64,
    /// A stream's hold (ADR-0124 decision 13); `None` for an export never held.
    hold: Option<Arc<ExportHold>>,
    /// The hold under way, from its first held tick to the first tick after it.
    held: Option<Held>,
    /// Readbacks submitted on the hold path still in flight after a release: the
    /// next `releasing` slots taken are dropped, and the export stays on its slow path
    /// until they are gone (ADR-0124 phase 2b). 0 on the run path.
    releasing: usize,
}

/// How an ISO track's export differs from the master's (ADR-0086 decisions 3 and 9).
/// How far a track's hold grows when the master keeps dropping frames.
const MAX_HOLD_FACTOR: u64 = 8;

/// Reads how many frames the master's encoders dropped so far.
pub type MasterDrops = Arc<dyn Fn() -> u64 + Send + Sync>;

#[derive(Default)]
struct Track {
    /// Nanoseconds of render tick time after which a canvas is skipped; `u64::MAX`
    /// never skips.
    give_way_ns: u64,
    /// Takes the canvas on every tick, stamped with the tick.
    every_tick: bool,
    /// The frames the master's encoders dropped so far (an only-growing count): when
    /// it grows, this track skips canvases for `hold_ticks` ticks.
    master_drops: Option<MasterDrops>,
    hold_ticks: u64,
    /// The hold now: `hold_ticks`, doubled (up to `MAX_HOLD_FACTOR` times) each time
    /// the master drops again within `hold_ticks` of the last hold's end, so a track
    /// that keeps pushing shared hardware past its limit backs off further.
    hold: u64,
    /// The masters' drops seen so far, and the first tick index converted again.
    seen_drops: u64,
    hold_until: u64,
    /// Converts one tick in `step` (tick indices that are multiples of it); 0 and 1
    /// take every tick (a guest share of a canvas above 60 fps, ADR-0205 decision 2).
    step: u64,
}

impl Track {
    /// Whether this tick gives way: after a long tick, or while the master's encoder
    /// lately dropped a frame. Atomics only; no allocation.
    fn gives_way(&mut self, tick: &rbs_graph::runtime::Tick) -> bool {
        let previous_ns = u64::try_from(tick.previous_busy.as_nanos()).unwrap_or(u64::MAX);
        if let Some(master_drops) = &self.master_drops {
            let drops = master_drops();
            if drops > self.seen_drops {
                self.seen_drops = drops;
                let soon = tick.index < self.hold_until.saturating_add(self.hold_ticks);
                self.hold = if soon && self.hold_until > 0 {
                    (self.hold * 2).min(self.hold_ticks * MAX_HOLD_FACTOR)
                } else {
                    self.hold_ticks
                };
                self.hold_until = tick.index.saturating_add(self.hold);
            }
        }
        previous_ns > self.give_way_ns || tick.index < self.hold_until
    }

    /// Whether this tick falls between the steps of [`VideoExportNode::every_nth`].
    fn steps_over(&self, tick: &rbs_graph::runtime::Tick) -> bool {
        self.step > 1 && !tick.index.is_multiple_of(self.step)
    }
}

impl VideoExportNode {
    /// An export of `canvas_width x canvas_height` canvases to `width x height`
    /// pictures (all even) in `format`, Rec. 709 limited range.
    ///
    /// Equal sizes are the 1:1 download. A different size scales once from the canvas
    /// (ADR-0102).
    pub fn new(
        format: YuvFormat,
        canvas_width: u32,
        canvas_height: u32,
        width: u32,
        height: u32,
    ) -> Self {
        Self::with_color(
            format,
            canvas_width,
            canvas_height,
            width,
            height,
            ColorSpace::BT709_LIMITED,
        )
    }

    /// An export that encodes and tags frames as `color`.
    ///
    /// `YuvDownload` accepts [`ColorSpace::BT709_LIMITED`] (the default) and
    /// [`ColorSpace::SRGB_VIDEO`] (sRGB, full range). Anything else fails in `prepare`.
    /// `width x height` is the encoded picture. Equal to the canvas: 1:1.
    pub fn with_color(
        format: YuvFormat,
        canvas_width: u32,
        canvas_height: u32,
        width: u32,
        height: u32,
        color: ColorSpace,
    ) -> Self {
        Self::with_tone(
            format,
            canvas_width,
            canvas_height,
            width,
            height,
            color,
            false,
        )
    }

    /// [`Self::with_color`] with the open-shadows grade. The frames stay tagged `color`.
    /// The grade applies only to Rec. 709 limited range and fails in `prepare` otherwise.
    #[allow(clippy::too_many_arguments)]
    pub fn with_tone(
        format: YuvFormat,
        canvas_width: u32,
        canvas_height: u32,
        width: u32,
        height: u32,
        color: ColorSpace,
        open_shadows: bool,
    ) -> Self {
        Self {
            descriptor: video_export_descriptor(),
            format,
            color,
            open_shadows,
            canvas_width,
            canvas_height,
            width,
            height,
            download: None,
            native: None,
            native_black: None,
            share: None,
            last: None,
            seen: DownloadStats::default(),
            stats: Arc::default(),
            end: Arc::default(),
            track: None,
            pause: None,
            window: Window::NONE,
            shift: 0,
            hold: None,
            held: None,
            releasing: 0,
        }
    }

    /// An export that reads canvases back through `share` (perf audit R-01, ADR-0143
    /// R4): exports of one share with the same canvas, size, format, colour and grade
    /// convert and read each canvas picture back once, and each passes it on with its
    /// own stamps, gates (pause, hold, end) and counters. Exports of one share must run
    /// in one partition.
    #[must_use]
    pub fn with_share(mut self, share: Arc<DownloadShare>) -> Self {
        // A native export has its own exporter (ADR-0147 decision 11).
        if self.native.is_none() {
            self.share = Some(share);
        }
        self
    }

    /// An export that a stream's hold can take over (ADR-0124 decision 13). Nothing
    /// on the run path: the export looks at the hold only after
    /// [`ExportEnd::wake_at`].
    #[must_use]
    ///
    /// Its descriptor gains the host-only input "hold" ([`HOLD_PIN`]): while the
    /// switch says [`HoldPicture::Scene`], the canvas there is read back in place of
    /// the program's.
    pub fn with_hold(mut self, hold: Arc<ExportHold>) -> Self {
        self.descriptor = video_export_hold_descriptor();
        self.hold = Some(hold);
        self.mark_exclusive();
        self
    }

    /// An export in native mode (ADR-0147): `prepare` builds an exporter whose surfaces
    /// the encoder reads in place instead of a readback, and the "video" output becomes
    /// exclusive (one link, to the encoder only). Not combined with a share: native
    /// chains each have their own exporter (decision 11). Failures in this mode are
    /// permanent, so the studio rebuilds the chain with system memory (decision 9).
    /// Available where the platform has an exporter (macOS); elsewhere `prepare` fails
    /// permanently.
    #[must_use]
    pub fn native(mut self, native: NativeExport) -> Self {
        self.native = Some(native);
        self.share = None;
        self.mark_exclusive();
        self
    }

    /// Whether the export is in native mode.
    pub fn is_native(&self) -> bool {
        self.native.is_some()
    }

    fn mark_exclusive(&mut self) {
        if self.native.is_some()
            && let Some(pin) = self.descriptor.outputs.get_mut(VIDEO_PIN)
        {
            *pin = Pin::exclusive("video", LinkKind::Video);
        }
    }

    /// An export that follows `pause` (ADR-0124 decision 4): it takes no canvas inside
    /// a window and stamps later frames earlier by the time left out. The control
    /// thread writes the window, then calls [`ExportEnd::wake_at`] with its start.
    #[must_use]
    pub fn with_pause(mut self, pause: Arc<PauseWindow>) -> Self {
        self.pause = Some(pause);
        self
    }

    fn track(&mut self) -> &mut Track {
        self.track.get_or_insert_with(|| {
            Box::new(Track {
                give_way_ns: u64::MAX,
                ..Track::default()
            })
        })
    }

    /// An export that converts one tick in `step` (tick indices that are multiples of
    /// `step`) and lets the others pass, for an encoder at the canvas's rate divided by
    /// `step` (a guest share of a canvas above 60 fps, ADR-0205 decision 2). 0 and 1
    /// take every tick and build nothing. The other ticks are not counted.
    #[must_use]
    pub fn every_nth(mut self, step: u32) -> Self {
        if step > 1 {
            self.track().step = u64::from(step);
        }
        self
    }

    /// An export that gives way to the master (ADR-0086 decision 9): when the render
    /// partition's previous tick ran longer than `budget`, this tick's canvas is not
    /// converted and [`ExportNodeStats::gave_way`] counts it. Frames already read back
    /// are still passed on. For ISO tracks only; the master never gives way.
    #[must_use]
    pub fn give_way_after(mut self, budget: std::time::Duration) -> Self {
        self.track().give_way_ns = u64::try_from(budget.as_nanos()).unwrap_or(u64::MAX);
        self
    }

    /// An export that also gives way while the master's encoders fall behind (ADR-0086
    /// decision 9): when `master_drops` (frames dropped on the way into the master's
    /// video encoders so far, for example the sum of their queues'
    /// `QueueStats::video_drops`) grows, this export skips its canvases for the next
    /// `hold_ticks` ticks, counted in [`ExportNodeStats::gave_way`]. A drop within
    /// `hold_ticks` after a hold ended doubles the next hold, up to eight times
    /// `hold_ticks`; a drop later starts again from `hold_ticks`. Encoders that
    /// share hardware (one media engine for every session) then lose frames on the
    /// ISO tracks first. Drops before this call do not count. Called once per tick on
    /// the render thread: it must only read atomics.
    #[must_use]
    pub fn yield_to(mut self, master_drops: MasterDrops, hold_ticks: u64) -> Self {
        let track = self.track();
        track.seen_drops = master_drops();
        track.master_drops = Some(master_drops);
        track.hold_ticks = hold_ticks;
        track.hold = hold_ticks;
        self
    }

    /// An export that converts its input on every tick and stamps the frame with the
    /// tick's time and index, so a picture that does not change (a still, a paused
    /// source, a 30 fps camera on a 60 fps canvas) still gives one frame per tick
    /// (ADR-0086: a separate file at the canvas frame rate). For ISO tracks only: the
    /// master's canvas is new on every tick anyway.
    #[must_use]
    pub fn every_tick(mut self) -> Self {
        self.track().every_tick = true;
        self
    }

    /// The format of the frames on "video": the encoder's input format (the output size).
    pub fn frame_format(&self) -> VideoFormat {
        VideoFormat::new(
            Size::new(self.width, self.height),
            self.format.pixel_format(),
            self.color,
        )
    }

    /// The kernel [`Self::prepare`] builds.
    ///
    /// Before prepare this is [`rbs_gpu::yuv::scale_kernel`] of the canvas and the
    /// output. After, it is the download's converter (`YuvConverter::kernel`).
    pub fn kernel(&self) -> ScaleKernel {
        match &self.download {
            Some(download) => download.kernel(),
            None => rbs_gpu::yuv::scale_kernel(
                self.canvas_width,
                self.canvas_height,
                self.width,
                self.height,
            ),
        }
    }

    /// The node's counters.
    pub fn stats(&self) -> Arc<ExportNodeStats> {
        Arc::clone(&self.stats)
    }

    /// The handle that ends the export's input (ADR-0045).
    pub fn end(&self) -> Arc<ExportEnd> {
        Arc::clone(&self.end)
    }
}

/// `t` stamped earlier by a kept place's shift.
fn shifted(t: Timestamp, place: Place) -> Timestamp {
    match place {
        Place::Kept(shift) => Timestamp::from_nanos(t.as_nanos().saturating_sub(shift)),
        Place::Cut => t,
    }
}

impl VideoExportNode {
    /// Reads the pause window on the slow path. Returns the window to place this
    /// tick's canvas with, and, once the export has left the window behind, takes its
    /// shift and raises `next` again (ADR-0124 decision 3).
    fn read_window(&mut self, ctx_time: u64, seen_next: u64) -> Option<Window> {
        let pause = self.pause.as_ref()?;
        if let Some(w) = pause.read() {
            self.window = w;
        }
        let w = self.window;
        if w.is_over_at(ctx_time) {
            self.shift = w.total();
            self.end.settle(seen_next);
            // A window written after this read lowers `next` itself (`wake_at`); one
            // written between the read and the swap is caught here.
            if let Some(again) = pause.read()
                && again.epoch != w.epoch
                && !again.is_over_at(ctx_time)
            {
                self.end.wake_at(Timestamp::from_nanos(again.pause_at));
            }
        }
        Some(w)
    }
}

impl VideoExportNode {
    /// The take of a tick after a hold (slow path only, ADR-0124 phase 2b). Every
    /// readback in flight when the hold ended came from the hold path (the program was
    /// not submitted while held), so the next that many slots taken are dropped; the
    /// export keeps its slow path until they are gone. A frame submitted from the
    /// release tick on goes out as on the run path.
    fn drain_take(
        &mut self,
        gpu: &rbs_gpu::GpuContext,
        released: bool,
        end: u64,
    ) -> Result<Result<Option<VideoFrame>, rbs_gpu::GpuError>, NodeError> {
        let download = self.download.as_mut().ok_or(NodeError::NotReady)?;
        let before = download.in_flight();
        if released {
            self.releasing = before;
        }
        let ready = if end == u64::MAX {
            download.take_ready(gpu)
        } else {
            download.take_oldest(gpu)
        };
        // Slots complete in order: the newest one taken is from the hold path when no
        // more were taken than hold-path slots were ahead.
        let taken = before.saturating_sub(download.in_flight());
        let stale = taken <= self.releasing;
        self.releasing -= taken.min(self.releasing);
        if self.releasing > 0 {
            self.end.wake_at(Timestamp::ZERO);
        }
        Ok(match ready {
            Ok(Some(_)) if stale => Ok(None),
            other => other,
        })
    }

    /// One tick while held: the program is not converted; readbacks still in flight
    /// finish. On the hold's first tick the newest frame goes out as on the run path
    /// and is pinned as the frozen picture; from then on the hold picture goes out
    /// each tick with the previous tick's time and a new sequence (ADR-0124 decision
    /// 13). With [`HoldPicture::Scene`] the canvas on "hold" is read back in place of
    /// the program's, and each scene frame read back becomes the picture; program
    /// readbacks still in flight are dropped (phase 2b).
    fn hold_tick(
        &mut self,
        ctx: &mut ProcessCtx<'_, GpuRuntime>,
        picture: HoldPicture,
        end: u64,
    ) -> Result<(), NodeError> {
        let tick = ctx.tick();
        let gpu = ctx.shared();
        let native = self.native.is_some();
        // The download's last frame is the hold's from here on: the program's canvas is
        // converted again after the hold, never repeated from it.
        self.last = None;
        let (inputs, outputs, local) = ctx.parts();
        let download = self.download.as_mut().ok_or(NodeError::NotReady)?;
        let mut result = Ok(());
        // Which pin a slot came from matters only while the scene is read back or a
        // safe cut must drop the program's readbacks: the ring is counted then and only
        // then, so a freeze or black hold pays nothing.
        let scene = matches!(picture, HoldPicture::Scene | HoldPicture::SafeScene);
        // A safe still that pins the program (Restore delay) takes the freeze path.
        let safe = picture.drops_program();
        let counted = scene || safe;
        let before = if counted { download.in_flight() } else { 0 };
        let ready = match download.take_ready(gpu) {
            Ok(frame) => frame,
            Err(_) => {
                result = Err(failure(native, "video export readback failed"));
                None
            }
        };
        let after = if counted { download.in_flight() } else { 0 };
        let send = match self.held.as_mut() {
            Some(held) => {
                if safe && !held.picture.drops_program() {
                    // Into a safe cut from a user's hold: its frozen picture may be the
                    // program, so it goes; every slot in flight is counted as program.
                    held.frozen = None;
                    held.ahead = before;
                } else if scene
                    && !matches!(held.picture, HoldPicture::Scene | HoldPicture::SafeScene)
                {
                    // Into the scene from freeze or black: nothing was submitted since
                    // the hold began, so every slot in flight is the program's.
                    held.ahead = before;
                }
                held.picture = picture;
                // Slots complete in order: the newest one taken is the program's when
                // no more were taken than program slots were ahead.
                let taken = before.saturating_sub(after);
                let program = taken <= held.ahead;
                held.ahead -= taken.min(held.ahead);
                // A safe scene is a still: its first frame stays.
                let pinned = picture == HoldPicture::SafeScene && held.frozen.is_some();
                match ready {
                    Some(frame) if scene && !program && !pinned => {
                        // The newest scene frame; the previous picture's buffer goes back.
                        held.frozen = Some(frame);
                        if let Some(hold) = &self.hold {
                            hold.scene_frames.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                    // A late program readback, or a scene frame no longer wanted.
                    other => drop(other),
                }
                let frame = held.picture(self.hold.as_deref(), self.native_black.as_ref());
                let at = held.last_tick;
                held.last_tick = tick.time;
                frame.map(|f| f.with_timestamp(at).with_sequence(next_generation()))
            }
            None if safe => {
                // A safe cut never sends program: the newest readback is dropped, every
                // slot still in flight is the program's, and black goes out at once with
                // the time the program frame would have carried (the previous tick's),
                // so timestamps run on; with no readback this tick, the next tick sends.
                let at = ready.as_ref().map(VideoFrame::timestamp);
                drop(ready);
                let held = Held {
                    picture,
                    frozen: None,
                    ahead: after,
                    last_scene: None,
                    last_tick: tick.time,
                };
                let frame = held.picture(self.hold.as_deref(), self.native_black.as_ref());
                self.held = Some(held);
                frame
                    .zip(at)
                    .map(|(f, at)| f.with_timestamp(at).with_sequence(next_generation()))
            }
            None => {
                // The newest frame of the program, else the one sent last.
                let frozen = match ready.as_ref() {
                    Some(f) => f.share(),
                    None => outputs.set_video(VIDEO_PIN, None)?,
                };
                self.held = Some(Held {
                    picture,
                    frozen,
                    // Every slot still in flight is the program's (counted only for a
                    // scene; a later change to the scene counts them then).
                    ahead: after,
                    last_scene: None,
                    last_tick: tick.time,
                });
                ready
            }
        };
        if let Some(frame) = send {
            send_frame(outputs, frame, &self.stats)?;
        }
        // The hold scene's canvas, read back in place of the program's.
        if scene
            && let Some(held) = self.held.as_mut()
            && !(picture == HoldPicture::SafeScene && held.frozen.is_some())
            && let Some(canvas) = inputs.video(HOLD_PIN, 0)
        {
            let key = (canvas.timestamp(), canvas.sequence());
            if held.last_scene != Some(key) {
                held.last_scene = Some(key);
                if download.submit(gpu, &local.pool, canvas).is_err() {
                    result = Err(failure(native, "video export conversion failed"));
                }
            }
        }
        if end != u64::MAX
            && tick.time.as_nanos() > end
            && download.in_flight() == 0
            && !self.end.ended()
        {
            self.end.ended.store(true, Ordering::Release);
        }
        result
    }
}

/// The error of a failed conversion or take: permanent in native mode (ADR-0147
/// decision 9), a backend error the controller restarts otherwise.
fn failure(native: bool, what: &'static str) -> NodeError {
    if native {
        NodeError::Permanent(what)
    } else {
        NodeError::Backend(what)
    }
}

/// Puts `frame` on the export's output and counts it.
fn send_frame(
    outputs: &mut rbs_graph::runtime::Outputs<'_>,
    frame: VideoFrame,
    stats: &ExportNodeStats,
) -> Result<(), NodeError> {
    let at = frame.timestamp().as_nanos().saturating_add(1);
    // Dropping the previous frame hands its buffer back for reuse.
    drop(outputs.set_video(VIDEO_PIN, Some(frame))?);
    stats.frames.fetch_add(1, Ordering::Relaxed);
    stats.last_frame.store(at, Ordering::Relaxed);
    Ok(())
}

impl VideoExportNode {
    /// `prepare` in native mode: builds the exporter, sized from its holders (ADR-0147
    /// decision 4), hands its lease owner to the composition root (decision 8), and
    /// clears the black hold surface when the export has a hold. Every failure is
    /// permanent (decision 9).
    #[cfg(any(target_vendor = "apple", windows))]
    fn prepare_native(
        &mut self,
        ctx: &mut PrepareCtx<'_, GpuRuntime>,
        native: &NativeExport,
    ) -> Result<(), NodeError> {
        use rbs_gpu::native_export::{MAX_EXPORT_SURFACES, NativeDownload, PlatformExporter};
        // The hold's pinned picture and its black surface.
        let hold = if self.hold.is_some() { 2 } else { 0 };
        let surfaces = NATIVE_HOLDERS + native.encoder_frames + hold;
        if surfaces > MAX_EXPORT_SURFACES {
            return Err(NodeError::Permanent("native export ring too large"));
        }
        let mut exporter = PlatformExporter::scaled_tone(
            ctx.shared,
            self.format,
            self.canvas_width,
            self.canvas_height,
            self.width,
            self.height,
            surfaces,
            self.color,
            self.open_shadows,
        )
        .map_err(|_| NodeError::Permanent("native export could not be created"))?;
        native.owners.keep(exporter.lease_owner());
        if self.hold.is_some() {
            let black = exporter
                .black(ctx.shared, Timestamp::ZERO)
                .map_err(|_| NodeError::Permanent("native export black surface failed"))?;
            self.native_black = Some(black);
        }
        // Repeats take no surface, so the entries may run ahead of the ring a little.
        let download = NativeDownload::new(exporter, surfaces + 4);
        self.seen = download.stats();
        self.download = Some(Conversion::Native(download));
        self.last = None;
        self.end.ended.store(false, Ordering::Release);
        Ok(())
    }

    /// Native mode has no exporter on this platform yet (ADR-0147 order of work).
    #[cfg(not(any(target_vendor = "apple", windows)))]
    fn prepare_native(
        &mut self,
        _ctx: &mut PrepareCtx<'_, GpuRuntime>,
        _native: &NativeExport,
    ) -> Result<(), NodeError> {
        Err(NodeError::Permanent(
            "native export is not available on this platform",
        ))
    }
}

impl Node<GpuRuntime> for VideoExportNode {
    fn descriptor(&self) -> &NodeDescriptor {
        &self.descriptor
    }

    fn prepare(&mut self, ctx: &mut PrepareCtx<'_, GpuRuntime>) -> Result<(), NodeError> {
        // Equal size: the 1:1 `textureLoad` path. A different size: one scaled
        // download from this canvas (ADR-0102). The two outputs of one canvas each
        // read that canvas; neither reads the other's planes.
        let same = self.canvas_width == self.width && self.canvas_height == self.height;
        // A restart: the old download hands its slots back to a shared readback first.
        self.download = None;
        self.native_black = None;
        if let Some(native) = self.native.clone() {
            return self.prepare_native(ctx, &native);
        }
        let download = match self.share.as_deref() {
            // A shared readback; equal sizes still take the 1:1 path in it.
            Some(share) => YuvDownload::scaled_tone_shared(
                ctx.shared,
                share,
                self.format,
                self.canvas_width,
                self.canvas_height,
                self.width,
                self.height,
                rbs_gpu::download::DOWNLOAD_BUFFERS,
                self.color,
                self.open_shadows,
            ),
            None if same => YuvDownload::with_tone(
                ctx.shared,
                self.format,
                self.width,
                self.height,
                self.color,
                self.open_shadows,
            ),
            None => YuvDownload::scaled_tone(
                ctx.shared,
                self.format,
                self.canvas_width,
                self.canvas_height,
                self.width,
                self.height,
                rbs_gpu::download::DOWNLOAD_BUFFERS,
                self.color,
                self.open_shadows,
            ),
        }
        .map_err(|e| NodeError::Failed(format!("video export: {e}")))?;
        self.seen = download.stats();
        self.download = Some(Conversion::Readback(download));
        self.last = None;
        // A restarted export has nothing in flight; it reports the end again once it
        // has passed on what it takes from now on.
        self.end.ended.store(false, Ordering::Release);
        Ok(())
    }

    fn process(&mut self, ctx: &mut ProcessCtx<'_, GpuRuntime>) -> Result<(), NodeError> {
        let tick = ctx.tick();
        let ctx_time = tick.time.as_nanos();
        // The master's export: one branch, then neither rule applies.
        let (give_way, every_tick, stepped) = match self.track.as_deref_mut() {
            None => (false, false, false),
            Some(track) => (
                track.gives_way(&tick),
                track.every_tick,
                track.steps_over(&tick),
            ),
        };
        // `u64::MAX` (the run path) takes every canvas: one load and one compare. Set,
        // the end and the pause window are read (ADR-0124 decision 3).
        let next = self.end.next.load(Ordering::Acquire);
        let mut released = None;
        let gpu = ctx.shared();
        // A take done on the slow path while the hold path's readbacks drain.
        let mut drained = None;
        let (end, window) = if next == u64::MAX {
            (u64::MAX, None)
        } else {
            let end = self.end.at.load(Ordering::SeqCst);
            // A stream's hold (ADR-0124 decision 13) comes before everything else.
            if let Some(picture) = self.hold.as_ref().and_then(|h| h.switch.held()) {
                return self.hold_tick(ctx, picture, end);
            }
            released = self.held.take();
            if (released.is_some() || self.releasing > 0) && self.pause.is_none() {
                // The hold is over: back to the run path (a pause window settles in
                // `read_window` once it is over).
                self.end.settle(next);
                // A hold taken again between the read above and the swap keeps the
                // slow path (its `wake_at` found `next` already lowered).
                if self.hold.as_ref().is_some_and(|h| h.switch.is_held()) {
                    self.end.wake_at(Timestamp::ZERO);
                }
            }
            if released.is_some() || self.releasing > 0 {
                drained = Some(self.drain_take(gpu, released.is_some(), end)?);
            }
            (end, self.read_window(ctx_time, next))
        };
        let native = self.native.is_some();
        let (inputs, outputs, local) = ctx.parts();
        let download = self.download.as_mut().ok_or(NodeError::NotReady)?;

        // Frames submitted on earlier ticks first, so their staging buffers are free.
        // Ending, every frame is passed on in order (ADR-0045); otherwise the newest.
        let ready = match drained {
            None if end == u64::MAX => download.take_ready(gpu),
            None => download.take_oldest(gpu),
            Some(taken) => taken,
        };
        let mut result = Ok(());
        match ready {
            Ok(Some(frame)) => send_frame(outputs, frame, &self.stats)?,
            Ok(None) => {
                // The first tick after a hold: nothing is read back yet, so the hold
                // picture goes out once more, with the previous tick's time.
                if let Some(frame) = released.and_then(|h| {
                    let at = h.last_tick;
                    h.picture(self.hold.as_deref(), self.native_black.as_ref())
                        .map(|f| f.with_timestamp(at))
                }) {
                    send_frame(outputs, frame.with_sequence(next_generation()), &self.stats)?;
                }
            }
            Err(_) => result = Err(failure(native, "video export readback failed")),
        }

        if let Some(canvas) = inputs.video(CANVAS_PIN, 0) {
            let picture = (canvas.timestamp(), canvas.sequence());
            // A picture this export has not converted yet. One it has (a canvas left
            // unchanged by render on change, or an ISO track's unchanged source) goes out
            // again as a repeat entry: stamped with the tick, no conversion, no readback
            // (R-03, E-02; ADR-0143 R5).
            let fresh = self.last != Some(picture);
            // An ISO track stamps the tick, so it takes every tick. A canvas drawn this
            // tick keeps its own key. Any other frame (a repeat, or an older canvas
            // converted again after a hold or a lost readback) takes the tick's time and
            // a new sequence, so stamps never go back.
            let key = if every_tick {
                (tick.time, tick.index)
            } else if fresh && picture.0 >= tick.time {
                picture
            } else {
                (tick.time, next_generation())
            };
            let place = match window {
                Some(w) => w.place(key.0.as_nanos()),
                None => Place::Kept(self.shift),
            };
            if key.0.as_nanos() <= end {
                if place == Place::Cut || stepped {
                    // Inside a pause window: nothing is converted (ADR-0124). Between
                    // the steps of `every_nth` neither (ADR-0205 decision 2).
                } else if give_way {
                    self.stats.gave_way.fetch_add(1, Ordering::Relaxed);
                } else if fresh {
                    match download.submit_at(gpu, &local.pool, canvas, shifted(key.0, place), key.1)
                    {
                        // Only a picture on its way to the encoder is repeated later.
                        Ok(true) => self.last = Some(picture),
                        // A full ring (counted in `busy`): converted on the next tick.
                        Ok(false) => {}
                        Err(_) => {
                            result = Err(failure(native, "video export conversion failed"));
                        }
                    }
                } else {
                    // A new frame of the same picture. A full ring drops it (counted in
                    // `busy`); the picture before it is still the one to repeat.
                    download.submit_repeat(shifted(key.0, place), key.1);
                }
            }
        }
        // Ending (ADR-0045): done on a tick past the end once nothing taken is still
        // being read back (a tick at or before the end may still bring a canvas).
        // Readbacks that fail, are busy or find no buffer are counted as on the run path.
        if end != u64::MAX && ctx_time > end && download.in_flight() == 0 && !self.end.ended() {
            self.end.ended.store(true, Ordering::Release);
        }

        let now = download.stats();
        let lost = (now.stale - self.seen.stale)
            + (now.no_buffer - self.seen.no_buffer)
            + (now.failed - self.seen.failed);
        let busy = now.busy - self.seen.busy;
        if busy != 0 {
            self.stats.busy.fetch_add(busy, Ordering::Relaxed);
        }
        if lost != 0 {
            self.stats.lost.fetch_add(lost, Ordering::Relaxed);
        }
        let repeated = now.repeated - self.seen.repeated;
        if repeated != 0 {
            self.stats.repeated.fetch_add(repeated, Ordering::Relaxed);
        }
        if now.joined != self.seen.joined {
            self.stats
                .joined
                .fetch_add(now.joined - self.seen.joined, Ordering::Relaxed);
        }
        if now.no_buffer != self.seen.no_buffer || now.failed != self.seen.failed {
            // A readback that never reached the encoder: the next tick converts the
            // canvas again instead of repeating a picture before it.
            self.last = None;
        }
        self.seen = now;
        result
    }

    fn release(&mut self, _ctx: &mut PrepareCtx<'_, GpuRuntime>) {
        self.held = None;
        // Gives the black surface back to the ring; the ring itself lives on in the
        // owners the composition root keeps (ADR-0147 decision 8).
        self.native_black = None;
        self.releasing = 0;
        // Readbacks still in flight never reach the encoder (a stop without
        // `ExportEnd`, or past the studio's tail limit): counted, never silent.
        if let Some(download) = self.download.take() {
            self.stats
                .released
                .fetch_add(download.in_flight() as u64, Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rbs_core::media::FramePayload;
    use rbs_graph::runtime::Tick;
    use std::time::Duration;

    #[test]
    #[allow(clippy::expect_used)] // Tests fail by panicking.
    fn the_black_hold_picture_is_black_in_either_range_and_depth() {
        let system = |f: &VideoFrame| match f.payload() {
            FramePayload::System(s) => s.data().to_vec(),
            _ => panic!("a system frame"),
        };
        for (yuv, range, luma, chroma) in [
            (YuvFormat::Nv12, ColorRange::Limited, 16u16, 128u16),
            (YuvFormat::Nv12, ColorRange::Full, 0, 128),
            (YuvFormat::P010, ColorRange::Limited, 64 << 6, 512 << 6),
            (YuvFormat::P010, ColorRange::Full, 0, 512 << 6),
        ] {
            let mut format = VideoExportNode::new(yuv, 6, 4, 6, 4).frame_format();
            format.color.range = range;
            let frame = black_frame(format).expect("a black frame");
            // One picture id for the whole hold (ADR-0146).
            assert!(!frame.picture().is_none());
            let data = system(&frame);
            let wide = yuv == YuvFormat::P010;
            let at = |i: usize| {
                if wide {
                    u16::from_le_bytes([data[2 * i], data[2 * i + 1]])
                } else {
                    u16::from(data[i])
                }
            };
            let (y, c) = (6 * 4, 6 * 2);
            assert_eq!(data.len(), (y + c) * if wide { 2 } else { 1 });
            assert!((0..y).all(|i| at(i) == luma), "{yuv:?} {range:?}");
            assert!((y..y + c).all(|i| at(i) == chroma), "{yuv:?} {range:?}");
        }
        let mut rgba = VideoExportNode::new(YuvFormat::Nv12, 6, 4, 6, 4).frame_format();
        rgba.pixel_format = PixelFormat::Rgba8;
        assert!(black_frame(rgba).is_none());
    }

    #[test]
    #[allow(clippy::expect_used)] // Tests fail by panicking.
    fn a_track_gives_way_after_a_long_tick_and_while_the_master_drops() {
        let drops = Arc::new(AtomicU64::new(5));
        let read = Arc::clone(&drops);
        let export = VideoExportNode::new(YuvFormat::Nv12, 16, 8, 16, 8)
            .give_way_after(Duration::from_millis(8))
            .yield_to(Arc::new(move || read.load(Ordering::Relaxed)), 3);
        let mut track = export.track.expect("an ISO track");
        let at = |index: u64, busy_ms: u64| {
            Tick::new(index, Timestamp::from_nanos(index * 1_000))
                .after(Duration::from_millis(busy_ms))
        };
        // Drops before `yield_to` do not count; a tick at the budget converts.
        assert!(!track.gives_way(&at(0, 8)));
        assert!(track.gives_way(&at(1, 9)), "after a long tick");
        assert!(!track.gives_way(&at(2, 0)));
        drops.fetch_add(1, Ordering::Relaxed);
        // A master drop seen on tick 3 holds ticks 3, 4 and 5.
        assert!(track.gives_way(&at(3, 0)));
        assert!(track.gives_way(&at(4, 0)));
        assert!(track.gives_way(&at(5, 0)));
        assert!(!track.gives_way(&at(6, 0)));
        // Dropping again soon after (within 3 ticks of the end) doubles the hold.
        drops.fetch_add(1, Ordering::Relaxed);
        assert!(track.gives_way(&at(7, 0)));
        assert!(track.gives_way(&at(12, 0)));
        assert!(!track.gives_way(&at(13, 0)), "held 6 ticks: 7 to 12");
        // A drop long after starts again from 3.
        drops.fetch_add(1, Ordering::Relaxed);
        assert!(track.gives_way(&at(100, 0)));
        assert!(track.gives_way(&at(102, 0)));
        assert!(!track.gives_way(&at(103, 0)));
        assert!(
            VideoExportNode::new(YuvFormat::Nv12, 16, 8, 16, 8)
                .track
                .is_none()
        );
    }

    #[test]
    #[allow(clippy::expect_used)] // Tests fail by panicking.
    fn every_nth_converts_one_tick_in_step_and_builds_nothing_for_one() {
        let at = |index: u64| Tick::new(index, Timestamp::from_nanos(index * 1_000));
        let track = VideoExportNode::new(YuvFormat::Nv12, 16, 8, 16, 8)
            .every_nth(3)
            .track
            .expect("a stepped export");
        let taken: Vec<u64> = (0..9).filter(|i| !track.steps_over(&at(*i))).collect();
        assert_eq!(taken, [0, 3, 6]);
        for step in [0, 1] {
            assert!(
                VideoExportNode::new(YuvFormat::Nv12, 16, 8, 16, 8)
                    .every_nth(step)
                    .track
                    .is_none(),
                "every tick: no track, the master's path"
            );
        }
    }

    #[test]
    fn the_default_tag_is_bt709_and_screen_is_srgb_video() {
        let video = VideoExportNode::new(YuvFormat::Nv12, 16, 8, 16, 8);
        assert_eq!(video.frame_format().color, ColorSpace::BT709_LIMITED);
        assert_eq!(video.frame_format().size, Size::new(16, 8));
        assert_eq!(video.kernel(), ScaleKernel::OneToOne);
        let screen =
            VideoExportNode::with_color(YuvFormat::Nv12, 16, 8, 16, 8, ColorSpace::SRGB_VIDEO);
        assert_eq!(screen.frame_format().color, ColorSpace::SRGB_VIDEO);
        assert_eq!(
            screen.frame_format().color.range,
            rbs_core::media::ColorRange::Full
        );
        let opened = VideoExportNode::with_tone(
            YuvFormat::Nv12,
            16,
            8,
            16,
            8,
            ColorSpace::BT709_LIMITED,
            true,
        );
        assert_eq!(opened.frame_format().color, ColorSpace::BT709_LIMITED);
        assert!(opened.open_shadows);
    }

    #[test]
    fn the_kernel_follows_the_canvas_and_the_output() {
        let one = VideoExportNode::new(YuvFormat::Nv12, 64, 36, 64, 36);
        assert_eq!(one.kernel(), ScaleKernel::OneToOne);
        assert_eq!(one.frame_format().size, Size::new(64, 36));

        // Integer 2× downscale: box. A non-integer downscale, including 1080p to 720p,
        // is the widened cubic (ADR-0257). An upscale is Catmull-Rom. A different aspect is not refused
        // here; the scaled download letterboxes it.
        let half = VideoExportNode::new(YuvFormat::Nv12, 64, 36, 32, 18);
        assert_eq!(half.kernel(), ScaleKernel::Box(2));
        assert_eq!(half.frame_format().size, Size::new(32, 18));
        let hd = VideoExportNode::new(YuvFormat::Nv12, 1920, 1080, 1280, 720);
        assert_eq!(hd.kernel(), ScaleKernel::Cubic);
        let up = VideoExportNode::new(YuvFormat::Nv12, 1280, 720, 1920, 1080);
        assert_eq!(up.kernel(), ScaleKernel::CatmullRom);
        let bars = VideoExportNode::new(YuvFormat::Nv12, 64, 36, 64, 64);
        assert_eq!(bars.kernel(), ScaleKernel::Cubic);
    }
}
