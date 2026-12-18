//! The capture source node: a capture session's frames on a video link, on the render
//! partition (spec `docs/specs/io-nodes.md`, "Capture source node").

use std::sync::Arc;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use rbs_capture::{
    CaptureError, CaptureFactory, CaptureRequest, CaptureSession, GpuDeviceId, GpuImportTarget,
    MappingCell, MappingSwitch, SyncKind,
};
use rbs_core::capability::CapabilityValue;
use rbs_core::fault::SourceFault;
use rbs_core::media::{FramePayload, MemoryKind, PixelFormat, Size};
use rbs_core::time::Timestamp;
use rbs_gpu::context::CAP_P010;
use rbs_gpu::node::GpuRuntime;
use rbs_gpu::upload::{SourceUpload, UPLOAD_FORMATS};
use rbs_gpu::{GpuContext, GpuError};
use rbs_graph::node::{LinkKind, NodeDescriptor, NodeKind, NodeTypeId, Pin};
use rbs_graph::runtime::{Node, NodeError, PrepareCtx, ProcessCtx, WarmCtx};

/// Node type id of capture sources (displays, windows and cameras).
pub const CAPTURE_NODE_TYPE: &str = "org.rbs.capture";
/// Index of the "video" output pin.
pub const VIDEO_PIN: usize = 0;
/// How long an open and start on the opening thread may take before the source fails
/// with a recoverable error and [`SourceFault::Other`] (ADR-0152 decision 5's start
/// limit, `start_timeout`). Counted on the master clock from `prepare`.
pub const START_LIMIT: Duration = Duration::from_secs(15);

/// The capture source's descriptor: kind `Source`, output "video".
pub fn capture_descriptor() -> NodeDescriptor {
    NodeDescriptor::new(
        NodeTypeId::new_static(CAPTURE_NODE_TYPE),
        NodeKind::Source,
        Vec::new(),
        vec![Pin::one("video", LinkKind::Video)],
    )
}

/// Counters of a capture source node, readable from any thread. Made by the node only
/// (`non_exhaustive`, so fields can be added).
#[non_exhaustive]
#[derive(Debug, Default)]
pub struct CaptureNodeStats {
    /// Frames put on the video output.
    pub frames: AtomicU64,
    /// Native frames imported zero-copy.
    pub imported: AtomicU64,
    /// System-memory frames uploaded.
    pub uploaded: AtomicU64,
    /// Frames lost to an import or upload error.
    pub gpu_errors: AtomicU64,
    /// Size of the picture put on the output: width in the high 32 bits, height in the
    /// low 32 bits, 0 while unknown (ADR-0058). Read it with [`Self::picture_size`].
    pub picture_size: AtomicU64,
    /// The cause of the node's last failure, as [`SourceFault::code`]; 0 while it runs
    /// (ADR-0077). Read it with [`Self::fault`].
    pub fault: AtomicU8,
    /// Microseconds from the last `prepare` to the capture time of the first frame
    /// after it (ADR-0152 `warm_up_ms`), 0 while unknown. Kept after `release`, so it
    /// is the last warm-up. Read it with [`Self::warm_up`].
    pub warm_up_us: AtomicU64,
}

impl CaptureNodeStats {
    /// Why the node last failed, until it runs again.
    pub fn fault(&self) -> Option<SourceFault> {
        SourceFault::from_code(self.fault.load(Ordering::Relaxed))
    }

    /// Width and height in pixels of the picture the node delivers: the session's
    /// format once it is open, then the size of the newest frame. `None` before the
    /// session opened.
    pub fn picture_size(&self) -> Option<(u32, u32)> {
        let packed = self.picture_size.load(Ordering::Relaxed);
        let (w, h) = ((packed >> 32) as u32, packed as u32);
        (w > 0 && h > 0).then_some((w, h))
    }

    /// The last time from Active to first picture (ADR-0152 decision 10's
    /// `warm_up_ms`); `None` before a first frame.
    pub fn warm_up(&self) -> Option<Duration> {
        match self.warm_up_us.load(Ordering::Relaxed) {
            0 => None,
            us => Some(Duration::from_micros(us)),
        }
    }
}

/// `size` packed as [`CaptureNodeStats::picture_size`] stores it.
fn pack(size: Size) -> u64 {
    (u64::from(size.width) << 32) | u64::from(size.height)
}

fn add(counter: &AtomicU64) {
    counter.fetch_add(1, Ordering::Relaxed);
}

/// What this render device can take from capture adapters: the memory kinds the
/// importer reads natively, best first, then `System` (uploaded), and the import target
/// those native kinds need. Decided by the device's graphics API, never by vendor.
///
/// - D3D12: shared D3D11/D3D12 handles on the render adapter (`adapter_luid`), with
///   a shared timeline fence or `Ready`.
/// - Metal: IOSurfaces (`Ready`).
/// - Vulkan: system memory only until DMA-BUF import is verified on hardware.
pub fn import_preferences(ctx: &GpuContext) -> (Vec<MemoryKind>, Option<GpuImportTarget>) {
    match ctx.adapter().get_info().backend {
        wgpu::Backend::Dx12 => match ctx.adapter_luid() {
            Some(luid) => (
                vec![MemoryKind::D3d11, MemoryKind::D3d12, MemoryKind::System],
                Some(GpuImportTarget::new(
                    GpuDeviceId::Luid(luid.to_le_bytes()),
                    &[SyncKind::TimelineFence, SyncKind::Ready],
                )),
            ),
            None => (vec![MemoryKind::System], None),
        },
        wgpu::Backend::Metal => (
            vec![MemoryKind::Metal, MemoryKind::System],
            Some(GpuImportTarget::new(
                GpuDeviceId::MetalRegistryId(0),
                &[SyncKind::Ready],
            )),
        ),
        _ => (vec![MemoryKind::System], None),
    }
}

/// Fills what `request` leaves open from what `ctx` can take: memory kinds, the GPU
/// import target, and the pixel formats the upload path reads (the importer accepts
/// the same ones). Values the request already has are kept.
pub fn complete_request(ctx: &GpuContext, mut request: CaptureRequest) -> CaptureRequest {
    let (memory, gpu) = import_preferences(ctx);
    if request.memory.is_empty() {
        request = request.with_memory(&memory);
    }
    if request.gpu.is_none()
        && let Some(gpu) = gpu
    {
        request = request.with_gpu(gpu);
    }
    if request.pixel_formats.is_empty() {
        // P010 planes are 16-bit normalized textures (`gpu.p010`).
        let p010 = ctx.capabilities().get(&CAP_P010) == Some(&CapabilityValue::Flag(true));
        let formats: Vec<PixelFormat> = UPLOAD_FORMATS
            .iter()
            .copied()
            .filter(|f| p010 || *f != PixelFormat::P010)
            .collect();
        request = request.with_pixel_formats(&formats);
    }
    request
}

/// What the opening thread hands to the node: a started session, or why it failed.
type Opened = Result<Box<dyn CaptureSession>, CaptureError>;

/// Opens and starts a session (may block: never on the render thread), with its
/// `capture` line (ADR-0158): Info, Error when it failed; the target only at Debug,
/// since it can name a window.
fn open_and_start(factory: &dyn CaptureFactory, request: &CaptureRequest) -> Opened {
    use rbs_core::log::Area;
    let opened = factory.open(request).and_then(|mut session| {
        session.start()?;
        Ok(session)
    });
    let adapter = factory.id();
    match &opened {
        Ok(session) => {
            let f = session.format();
            rbs_core::info!(
                Area::Capture,
                "capture opened ({adapter}, {}x{} {:?})",
                f.size.width,
                f.size.height,
                f.pixel_format
            );
        }
        Err(e) => rbs_core::error!(Area::Capture, "capture did not open ({adapter}): {e}"),
    }
    rbs_core::debug!(Area::Capture, "capture target {}", request.target.as_str());
    opened
}

/// Puts the capture session's frame for each render tick on the "video" output (the
/// one due by timestamp, ADR-0265, or the newest for adapters that do not pace):
/// native surfaces through the render runtime's importer (zero copy), system-memory
/// frames through a [`SourceUpload`].
///
/// `prepare` starts the open and returns without waiting (ADR-0152 decision 5): a
/// thread of the node opens and starts the session and hands it over through a
/// one-slot lock-free ring, and `process` takes it on the first tick after it
/// arrived. Until then the output stays empty. An adapter that declares
/// `capture.start.instant` is opened in `prepare` itself ([`Self::open_inline`]).
pub struct CaptureSourceNode {
    descriptor: NodeDescriptor,
    factory: Arc<dyn CaptureFactory>,
    request: CaptureRequest,
    session: Option<Box<dyn CaptureSession>>,
    /// Open in `prepare` instead of on the opening thread.
    inline: bool,
    /// The opening thread's hand-off while an open is pending, kept until `release`
    /// so the ring is never freed on the render thread.
    opening: Option<rtrb::Consumer<Opened>>,
    /// The newest opening thread and the master time it started, joined by the next
    /// one so one device is never opened twice at once.
    worker: Option<(JoinHandle<()>, Timestamp)>,
    /// The failure of the last open, returned on every tick until the executor
    /// bypasses the node (ADR-0024 restarts it).
    failed: Option<NodeError>,
    /// Master time of the last `prepare`: the start of the warm-up and the start
    /// limit.
    opened_at: Timestamp,
    /// True until the first frame after `prepare` (its warm-up is stored).
    first_frame: bool,
    upload: SourceUpload,
    stats: Arc<CaptureNodeStats>,
    /// The size last stored in `stats.picture_size`, packed.
    shown_size: u64,
    /// The request's mapping switch and the source entry's cell the newest frame's
    /// mapping goes to (ADR-0165 decision 5); `None` when the host lends no cell.
    mapping: Option<(MappingSwitch, MappingCell)>,
    /// The frame time of the last mapping this node published, until it cleared the
    /// cell.
    mapped: Option<Timestamp>,
}

impl CaptureSourceNode {
    /// A source for `request` from `factory`. Holds nothing until `prepare`; memory kinds,
    /// GPU target and pixel formats the request leaves empty are filled from the render
    /// device in `prepare` ([`complete_request`]).
    pub fn new(factory: Arc<dyn CaptureFactory>, request: CaptureRequest) -> Self {
        Self {
            descriptor: capture_descriptor(),
            factory,
            request,
            session: None,
            inline: false,
            opening: None,
            worker: None,
            failed: None,
            opened_at: Timestamp::ZERO,
            first_frame: false,
            upload: SourceUpload::new(),
            stats: Arc::default(),
            shown_size: 0,
            mapping: None,
            mapped: None,
        }
    }

    /// The request the session opens with (read on the control thread when the node
    /// is built, for example to check the cursor setting it got, ADR-0249).
    pub fn request(&self) -> &CaptureRequest {
        &self.request
    }

    /// Publishes the newest frame's mapping into `cell` while the request's mapping
    /// switch is on, and clears the cell when it goes off or the node is released
    /// (ADR-0165 decision 5). Without a switch in the request the cell is never
    /// written.
    #[must_use]
    pub fn with_mapping_cell(mut self, cell: MappingCell) -> Self {
        self.mapping = self.request.mapping.clone().map(|switch| (switch, cell));
        self
    }

    /// Opens and starts the session in `prepare` on the calling thread, as for an
    /// adapter whose `open` and `start` return at once (`capture.start.instant`,
    /// capture port spec). The default opens on a thread of the node.
    #[must_use]
    pub fn open_inline(mut self, inline: bool) -> Self {
        self.inline = inline;
        self
    }

    /// The node's counters.
    pub fn stats(&self) -> Arc<CaptureNodeStats> {
        Arc::clone(&self.stats)
    }

    /// Records why an open failed.
    fn record_fault(&self, e: &CaptureError) {
        self.stats
            .fault
            .store(capture_fault(e).code(), Ordering::Relaxed);
    }

    /// Takes a started session: its format is the picture size until a frame says
    /// otherwise.
    fn adopt(&mut self, session: Box<dyn CaptureSession>) {
        self.shown_size = pack(session.format().size);
        self.stats
            .picture_size
            .store(self.shown_size, Ordering::Relaxed);
        self.session = Some(session);
    }

    /// Starts the opening thread. It first joins the previous one (a source shown again
    /// while its last open still runs), so the device is never opened twice at once.
    /// A previous open older than [`START_LIMIT`] that has still not returned is
    /// waited for by no new thread: `prepare` fails and is retried with back-off
    /// (ADR-0024), so a hung device costs one thread, not one per retry.
    fn spawn_open(&mut self, request: CaptureRequest) -> Result<(), NodeError> {
        if let Some((handle, since)) = &self.worker
            && !handle.is_finished()
            && self.opened_at.saturating_since(*since) >= START_LIMIT
        {
            self.stats
                .fault
                .store(SourceFault::Other.code(), Ordering::Relaxed);
            return Err(NodeError::Failed(
                "capture open: the previous open has not returned".into(),
            ));
        }
        let (mut tx, rx) = rtrb::RingBuffer::<Opened>::new(1);
        let factory = Arc::clone(&self.factory);
        let previous = self.worker.take().map(|(handle, _)| handle);
        let spawned = thread::Builder::new()
            .name("rbs-capture-open".into())
            .spawn(move || {
                if let Some(previous) = previous {
                    let _ = previous.join();
                }
                if tx.is_abandoned() {
                    return;
                }
                let opened = open_and_start(&*factory, &request);
                // The node let go while this open ran (`release`): stop the session
                // here. A ring dropped later drops the session with it, which
                // releases everything too (capture port).
                if tx.is_abandoned() {
                    if let Ok(mut session) = opened {
                        session.stop();
                    }
                    return;
                }
                // One slot, one push: never full.
                let _ = tx.push(opened);
            });
        match spawned {
            Ok(handle) => {
                self.worker = Some((handle, self.opened_at));
                self.opening = Some(rx);
                Ok(())
            }
            Err(e) => Err(NodeError::Failed(format!("capture open thread: {e}"))),
        }
    }

    /// While no session runs: takes the session the opening thread handed over, or
    /// returns the open's failure. No allocation and no wait; the ring stays with the
    /// node until `release`.
    fn take_opened(&mut self, now: Timestamp) -> Result<(), NodeError> {
        if let Some(e) = &self.failed {
            return Err(e.clone());
        }
        let Some(opening) = self.opening.as_mut() else {
            return Err(NodeError::NotReady);
        };
        let failure = match opening.pop() {
            Ok(Ok(session)) => {
                self.adopt(session);
                return Ok(());
            }
            // An error path, once per failed open: the error's text is dropped here.
            Ok(Err(e)) => {
                self.record_fault(&e);
                capture_error(&e)
            }
            Err(rtrb::PopError::Empty) if now.saturating_since(self.opened_at) < START_LIMIT => {
                return Ok(());
            }
            Err(rtrb::PopError::Empty) => {
                self.stats
                    .fault
                    .store(SourceFault::Other.code(), Ordering::Relaxed);
                NodeError::Backend("capture start timed out")
            }
        };
        self.failed = Some(failure.clone());
        Err(failure)
    }
}

/// The fault a capture error stands for (ADR-0077; capture port spec).
pub fn capture_fault(e: &CaptureError) -> SourceFault {
    match e {
        CaptureError::TargetNotFound | CaptureError::TargetLost => SourceFault::TargetGone,
        CaptureError::PermissionDenied | CaptureError::PermissionNotDetermined => {
            SourceFault::PermissionDenied
        }
        CaptureError::DeviceBusy => SourceFault::Busy,
        _ => SourceFault::Other,
    }
}

fn capture_error(e: &CaptureError) -> NodeError {
    match e {
        CaptureError::PermissionDenied => NodeError::Permanent("capture permission denied"),
        CaptureError::PermissionNotDetermined => {
            NodeError::Permanent("capture permission not granted yet")
        }
        CaptureError::FormatUnsupported => NodeError::Permanent("capture format unsupported"),
        CaptureError::TargetNotFound => NodeError::Permanent("capture target not found"),
        CaptureError::TargetLost => NodeError::Backend("capture target lost"),
        CaptureError::DeviceBusy => NodeError::Backend("capture device busy"),
        e if e.is_recoverable() => NodeError::Backend("capture failed"),
        _ => NodeError::Permanent("capture failed"),
    }
}

impl Node<GpuRuntime> for CaptureSourceNode {
    fn descriptor(&self) -> &NodeDescriptor {
        &self.descriptor
    }

    fn prepare(&mut self, ctx: &mut PrepareCtx<'_, GpuRuntime>) -> Result<(), NodeError> {
        let request = complete_request(ctx.shared, self.request.clone());
        self.stats.fault.store(0, Ordering::Relaxed);
        self.failed = None;
        self.opened_at = request.clock.now();
        self.first_frame = true;
        if !self.inline {
            return self.spawn_open(request);
        }
        let session = open_and_start(&*self.factory, &request)
            .inspect_err(|e| self.record_fault(e))
            .map_err(|e| match e {
                e if !e.is_recoverable() => capture_error(&e),
                e => NodeError::Failed(format!("capture open: {e}")),
            })?;
        self.adopt(session);
        Ok(())
    }

    fn process(&mut self, ctx: &mut ProcessCtx<'_, GpuRuntime>) -> Result<(), NodeError> {
        if self.session.is_none() {
            self.take_opened(ctx.tick().time)?;
        }
        let Some(session) = self.session.as_mut() else {
            // The open is still running: the output stays empty.
            return Ok(());
        };
        // The frame due at this tick by timestamp (ADR-0265); adapters that do not
        // pace return their newest frame.
        let frame = match session.frame_for_tick(ctx.tick().time) {
            // No new frame: the slot keeps the last one. While mapped, the mapping is
            // published again: a window whose content stands still sends no frames,
            // but its covered test still follows the pointer (capture-port.md rule 4).
            // Two atomic loads and a publish per tick, only with a pointer filter.
            Ok(None) => {
                if let Some((switch, cell)) = &self.mapping
                    && self.mapped.is_some()
                    && switch.is_on()
                {
                    cell.publish(session.latest_mapping());
                }
                return Ok(());
            }
            Ok(Some(frame)) => frame,
            Err(e) => {
                // An error path, not a frame: one store.
                self.stats
                    .fault
                    .store(capture_fault(&e).code(), Ordering::Relaxed);
                return Err(capture_error(&e));
            }
        };
        if let Some((switch, cell)) = &self.mapping {
            // One atomic load per new frame while the switch is off.
            if switch.is_on() {
                let mapping = session.latest_mapping();
                cell.publish(mapping);
                self.mapped = mapping.map(|m| m.frame_time);
            } else if self.mapped.take().is_some() {
                cell.publish(None);
            }
        }
        // A resized target: one comparison per new frame, one store per resize.
        let size = pack(frame.format().size);
        if self.first_frame {
            // Once per `prepare`: the warm-up, from the frame's capture time.
            self.first_frame = false;
            let us = frame
                .timestamp()
                .saturating_since(self.opened_at)
                .as_micros();
            let us = u64::try_from(us).unwrap_or(u64::MAX).max(1);
            self.stats.warm_up_us.store(us, Ordering::Relaxed);
        }
        if size != self.shown_size {
            self.shown_size = size;
            self.stats.picture_size.store(size, Ordering::Relaxed);
        }
        let gpu = ctx.shared();
        let (_, outputs, local) = ctx.parts();
        let texture = match frame.payload() {
            FramePayload::Native { .. } => {
                let imported = local.importer.import(gpu, &mut local.pool, frame);
                if imported.is_ok() {
                    add(&self.stats.imported);
                }
                imported
            }
            FramePayload::System(_) => {
                let uploaded = self.upload.upload(gpu, &mut local.pool, frame);
                if uploaded.is_ok() {
                    add(&self.stats.uploaded);
                }
                uploaded
            }
            _ => Ok(frame),
        };
        let texture = match texture {
            Ok(t) => t,
            Err(e) => {
                // The frame (and the producer's lease) is dropped; the last frame stays.
                add(&self.stats.gpu_errors);
                return Err(match e {
                    // The source sends what this device cannot take; a restart would
                    // get the same frames.
                    GpuError::Unsupported(_) | GpuError::InvalidSize { .. } => {
                        NodeError::Permanent("capture frame format unsupported by the GPU")
                    }
                    _ => NodeError::Backend("capture frame import failed"),
                });
            }
        };
        // Dropping the previous frame only releases its lease.
        drop(outputs.set_video(VIDEO_PIN, Some(texture))?);
        add(&self.stats.frames);
        Ok(())
    }

    fn cool(&mut self, ctx: &mut WarmCtx<'_, GpuRuntime>) {
        self.upload.release(&mut ctx.local.pool);
    }

    fn release(&mut self, _ctx: &mut PrepareCtx<'_, GpuRuntime>) {
        if let Some(mut session) = self.session.take() {
            session.stop();
        }
        // Clears only its own mapping: a replacement node may already have published.
        if let (Some((_, cell)), Some(time)) = (&self.mapping, self.mapped.take())
            && cell.get().is_some_and(|m| m.frame_time == time)
        {
            cell.publish(None);
        }
        // An open still running sees the ring abandoned and stops its own session.
        self.opening = None;
        self.failed = None;
        self.shown_size = 0;
        self.stats.picture_size.store(0, Ordering::Relaxed);
        // The decoder's pipelines and bind groups go too: nothing GPU-side in Standby
        // (P13). `cool` already returned the plane textures.
        self.upload = SourceUpload::new();
    }
}

#[cfg(test)]
mod fault_tests {
    use super::*;

    #[test]
    fn capture_errors_map_to_faults() {
        assert_eq!(
            capture_fault(&CaptureError::TargetNotFound),
            SourceFault::TargetGone
        );
        assert_eq!(
            capture_fault(&CaptureError::TargetLost),
            SourceFault::TargetGone
        );
        assert_eq!(
            capture_fault(&CaptureError::PermissionDenied),
            SourceFault::PermissionDenied
        );
        assert_eq!(
            capture_fault(&CaptureError::PermissionNotDetermined),
            SourceFault::PermissionDenied
        );
        assert_eq!(capture_fault(&CaptureError::DeviceBusy), SourceFault::Busy);
        assert_eq!(
            capture_fault(&CaptureError::FormatUnsupported),
            SourceFault::Other
        );
        let stats = CaptureNodeStats::default();
        assert_eq!(stats.fault(), None);
        stats
            .fault
            .store(SourceFault::Busy.code(), Ordering::Relaxed);
        assert_eq!(stats.fault(), Some(SourceFault::Busy));
    }
}
