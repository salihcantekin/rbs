//! NDI source graph nodes and control handle (ADR-0229 decisions 2, 6, 8; spec `ndi-source.md`).
//!
//! An NDI source is a picture node ([`NdiSourceNode`], render partition) and a sound node
//! (the shared [`BrowserSoundNode`] under [`NDI_SOUND_NODE_TYPE`], audio partition), fed
//! by one worker thread (`rbs-ndi-<n>`). Standby holds no thread or receiver (P13).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use rbs_core::media::{ColorSpace, FramePayload, PixelFormat, Size, VideoFormat, VideoFrame};
use rbs_core::time::{Clock, Timestamp};
use rbs_gpu::node::GpuRuntime;
use rbs_gpu::upload::SourceUpload;
use rbs_graph::node::{LinkKind, NodeDescriptor, NodeKind, NodeTypeId, Pin};
use rbs_graph::runtime::{Node, NodeError, PrepareCtx, ProcessCtx, WarmCtx};
use rbs_nodes::capture::CaptureNodeStats;

use super::feed::{NdiFeed, NdiTree};
use super::settings::NdiSettings;
use super::worker::{MAX_WAIT, NdiSink, NdiWorker, NdiWorkerFlags, NdiWorkerStatus};
use crate::browser_sound::{BrowserSound, BrowserSoundFeed, BrowserSoundNode};
use crate::guest::handoff::{Due, GuestPictures, SOUND_ARRIVAL};

/// Type id of the NDI source and its picture node (ADR-0229 decision 4).
pub const NDI_SOURCE_TYPE: &str = crate::types::NDI_SOURCE;
/// Type id of its sound node (ADR-0106).
pub const NDI_SOUND_NODE_TYPE: &str = "org.rbs.source.ndi.sound";
/// The picture node's video output pin.
pub const NDI_VIDEO_PIN: usize = 0;

/// Descriptor of the NDI picture node (one video output; audio lives on its sound node).
pub fn ndi_descriptor() -> NodeDescriptor {
    NodeDescriptor::new(
        NodeTypeId::new_static(NDI_SOURCE_TYPE),
        NodeKind::Source,
        Vec::new(),
        vec![Pin::one("video", LinkKind::Video)],
    )
}

struct Running {
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

/// Host handle for one NDI source: starts/stops its worker, sets whether it is shown,
/// applies live settings (`latency`, `sound`), and reads its status.
pub struct NdiControl {
    n: u32,
    pictures: Arc<GuestPictures>,
    sound: Arc<BrowserSound>,
    clock: Arc<dyn Clock>,
    flags: Arc<NdiWorkerFlags>,
    running: Mutex<Option<Running>>,
    status: Arc<Mutex<NdiWorkerStatus>>,
    tree: Arc<dyn NdiTree>,
    settings: NdiSettings,
}

impl NdiControl {
    /// Starts the worker thread with a receiver opened from the registered [`NdiTree`].
    pub fn start(&self) -> Result<(), String> {
        let mut guard = self
            .running
            .lock()
            .map_err(|_| "ndi control lock poisoned".to_owned())?;
        if guard.is_some() {
            return Ok(());
        }
        let feed = self.tree.open(&self.settings)?;
        let sink = NdiNodeSink::new(Arc::clone(&self.pictures), Arc::clone(&self.sound));
        let worker = NdiWorker::new(BoxedFeed(feed), sink, Arc::clone(&self.flags));
        let stop = Arc::new(AtomicBool::new(false));
        let stop_c = Arc::clone(&stop);
        let clock = Arc::clone(&self.clock);
        let status = Arc::clone(&self.status);
        let n = self.n;
        let join = std::thread::Builder::new()
            .name(format!("rbs-ndi-{n}"))
            .spawn(move || run_worker_thread(worker, clock, stop_c, status, n))
            .map_err(|e| format!("ndi worker thread: {e}"))?;
        *guard = Some(Running {
            stop,
            join: Some(join),
        });
        Ok(())
    }

    /// Stops the worker thread cleanly, blanking the picture and silencing sound.
    pub fn stop(&self) {
        let taken = self.running.lock().ok().and_then(|mut g| g.take());
        if let Some(mut r) = taken {
            r.stop.store(true, Ordering::Release);
            if let Some(j) = r.join.take() {
                let _ = j.join();
            }
        }
        self.pictures.blank();
    }

    /// Updates whether this NDI source is currently shown (drives `PICTURE_REST_AFTER`).
    pub fn set_shown(&self, shown: bool) {
        self.flags.shown.store(shown, Ordering::Release);
    }

    /// Applies live `latency` (ms) and `sound` settings in place without restarting the receiver.
    pub fn apply_live(&self, latency_ms: u32, sound_enabled: bool) {
        self.flags.latency_ms.store(latency_ms, Ordering::Release);
        self.flags
            .sound_enabled
            .store(sound_enabled, Ordering::Release);
    }

    /// Latest worker status snapshot.
    pub fn status(&self) -> NdiWorkerStatus {
        self.status.lock().map(|s| s.clone()).unwrap_or_default()
    }
}

impl Drop for NdiControl {
    fn drop(&mut self) {
        self.stop();
    }
}

struct BoxedFeed(Box<dyn NdiFeed>);

impl NdiFeed for BoxedFeed {
    fn poll_picture(&mut self) -> Option<super::feed::NdiPictureFrame> {
        self.0.poll_picture()
    }
    fn poll_sound(&mut self) -> Option<super::feed::NdiSoundBlock> {
        self.0.poll_sound()
    }
    fn set_video_enabled(&mut self, video: bool) {
        self.0.set_video_enabled(video);
    }
    fn request_restart(&mut self) {
        self.0.request_restart();
    }
    fn is_lost(&self) -> bool {
        self.0.is_lost()
    }
    fn link_status(&self) -> super::feed::NdiLinkStatus {
        self.0.link_status()
    }
}

struct NdiNodeSink {
    pictures: Arc<GuestPictures>,
    feed: BrowserSoundFeed,
}

impl NdiNodeSink {
    fn new(pictures: Arc<GuestPictures>, sound: Arc<BrowserSound>) -> Self {
        let feed = BrowserSoundFeed::new(sound).master_stamped(SOUND_ARRIVAL);
        Self { pictures, feed }
    }
}

impl NdiSink for NdiNodeSink {
    fn picture(&mut self, frame: VideoFrame) {
        self.pictures.publish(frame);
    }

    fn blank(&mut self) {
        self.pictures.blank();
    }

    fn sound(&mut self, at: Timestamp, samples: &[f32], sample_rate: u32, channels: u16) {
        self.feed
            .packet(at.as_nanos(), sample_rate, channels, samples);
    }

    fn sound_restart(&mut self) {}

    fn turned(&mut self) {
        self.feed.pump();
    }
}

fn run_worker_thread(
    mut worker: NdiWorker<BoxedFeed, NdiNodeSink>,
    clock: Arc<dyn Clock>,
    stop: Arc<AtomicBool>,
    status: Arc<Mutex<NdiWorkerStatus>>,
    worker_num: u32,
) {
    while !stop.load(Ordering::Acquire) {
        let now = clock.now();
        if let Some(summary) = worker.turn(now) {
            rbs_core::info!(
                rbs_core::log::Area::Capture,
                "ndi worker {worker_num}: {summary}"
            );
        }
        if let Ok(mut s) = status.lock() {
            *s = worker.status();
        }
        std::thread::sleep(MAX_WAIT);
    }
}

/// Picture graph node for one NDI source (render partition, hot path).
pub struct NdiSourceNode {
    descriptor: NodeDescriptor,
    control: Arc<NdiControl>,
    upload: SourceUpload,
    held: Option<VideoFrame>,
    stats: Arc<CaptureNodeStats>,
}

impl NdiSourceNode {
    /// Control handle for this node.
    pub fn control(&self) -> Arc<NdiControl> {
        Arc::clone(&self.control)
    }

    /// Statistics shared with the studio host.
    pub fn stats(&self) -> Arc<CaptureNodeStats> {
        Arc::clone(&self.stats)
    }
}

impl Node<GpuRuntime> for NdiSourceNode {
    fn descriptor(&self) -> &NodeDescriptor {
        &self.descriptor
    }

    fn prepare(&mut self, _ctx: &mut PrepareCtx<'_, GpuRuntime>) -> Result<(), NodeError> {
        Ok(())
    }

    fn warm(&mut self, ctx: &mut WarmCtx<'_, GpuRuntime>) -> Result<(), NodeError> {
        let format = VideoFormat::new(
            Size::new(1920, 1080),
            PixelFormat::Nv12,
            ColorSpace::BT709_LIMITED,
        );
        self.upload
            .prepare_for(ctx.shared, &mut ctx.local.pool, &format)
            .map_err(|_| NodeError::Backend("ndi picture upload failed"))
    }

    fn process(&mut self, ctx: &mut ProcessCtx<'_, GpuRuntime>) -> Result<(), NodeError> {
        let pictures = &self.control.pictures;
        if let Some(f) = self.held.take()
            && let Err(f) = pictures.give_back(f)
        {
            self.held = Some(f);
        }
        let frame = match pictures.take(ctx.tick().time) {
            Due::Picture(frame) => frame,
            Due::Nothing => return Ok(()),
            Due::Blank => {
                drop(ctx.parts().1.set_video(NDI_VIDEO_PIN, None)?);
                return Ok(());
            }
        };
        let gpu = ctx.shared();
        let (_, outputs, local) = ctx.parts();
        let size = frame.format().size;
        let stats = &self.stats;
        let texture = match frame.payload() {
            FramePayload::System(_) => {
                let Some(copy) = frame.share() else {
                    return Ok(());
                };
                stats.uploaded.fetch_add(1, Ordering::Relaxed);
                let uploaded = self.upload.upload(gpu, &mut local.pool, copy);
                if let Err(f) = pictures.give_back(frame) {
                    self.held = Some(f);
                }
                uploaded
            }
            _ => return Ok(()),
        };
        let Ok(texture) = texture else {
            stats.gpu_errors.fetch_add(1, Ordering::Relaxed);
            return Ok(());
        };
        drop(outputs.set_video(NDI_VIDEO_PIN, Some(texture))?);
        let packed = (u64::from(size.width) << 32) | u64::from(size.height);
        if stats.picture_size.load(Ordering::Relaxed) != packed {
            stats.picture_size.store(packed, Ordering::Relaxed);
        }
        Ok(())
    }

    fn release(&mut self, _ctx: &mut PrepareCtx<'_, GpuRuntime>) {
        if let Some(f) = self.held.take() {
            let _ = self.control.pictures.give_back(f);
        }
    }
}

/// The picture node, sound node and control handle of one NDI source.
pub struct NdiSource {
    /// Render-partition picture node.
    pub node: NdiSourceNode,
    /// Audio-partition sound node.
    pub sound: BrowserSoundNode,
    /// Picture node statistics.
    pub stats: Arc<CaptureNodeStats>,
    /// Control handle held by the studio host.
    pub control: Arc<NdiControl>,
}

/// Builds the picture node, sound node and control handle of one NDI source (Standby;
/// no thread or receiver until [`NdiControl::start`] is called).
pub fn ndi_source(
    n: u32,
    clock: Arc<dyn Clock>,
    audio: rbs_audio::AudioGraphConfig,
    tree: Arc<dyn NdiTree>,
    settings: NdiSettings,
) -> NdiSource {
    let pictures = GuestPictures::new();
    let sound = BrowserSound::new(audio, Arc::clone(&clock));
    let latency_ms = settings.latency.as_millis().min(u128::from(u32::MAX)) as u32;
    let flags = Arc::new(NdiWorkerFlags::new(true, latency_ms, settings.sound));
    let control = Arc::new(NdiControl {
        n,
        pictures,
        sound: Arc::clone(&sound),
        clock,
        flags,
        running: Mutex::new(None),
        status: Arc::new(Mutex::new(NdiWorkerStatus::default())),
        tree,
        settings,
    });
    let stats = Arc::new(CaptureNodeStats::default());
    let node = NdiSourceNode {
        descriptor: ndi_descriptor(),
        control: Arc::clone(&control),
        upload: SourceUpload::new(),
        held: None,
        stats: Arc::clone(&stats),
    };
    NdiSource {
        node,
        sound: BrowserSoundNode::new(sound).with_type(NDI_SOUND_NODE_TYPE),
        stats,
        control,
    }
}
