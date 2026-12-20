//! The SRT source's nodes and its control handle (spec `srt-source.md`, "Type and
//! record"; ADR-0275 decision 4).
//!
//! An SRT source is a picture node ([`SrtSourceNode`], render partition, its own type
//! id) and a sound node (the browser sound node under [`SRT_SOUND_NODE_TYPE`], audio
//! partition), fed by one worker through [`GuestPictures`] and the sound feed. The
//! guest's node cannot be reused: its constructor builds a `GuestControl` around a
//! peer receiver (ADR-0162 decision 8). The host holds the [`SrtControl`]: it starts
//! the worker with the secrets it read from its credential store, tells it whether the
//! source is shown or capped, and reads its status. Standby holds no socket, thread,
//! decoder or credential (P13).

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use rbs_codec::DecodeOutput;
use rbs_core::media::{ColorSpace, FramePayload, PixelFormat, Size, VideoFormat, VideoFrame};
use rbs_core::time::{Clock, Timestamp};
use rbs_gpu::node::GpuRuntime;
use rbs_gpu::upload::SourceUpload;
use rbs_graph::node::{LinkKind, NodeDescriptor, NodeKind, NodeTypeId, Pin};
use rbs_graph::runtime::{Node, NodeError, PrepareCtx, ProcessCtx, WarmCtx};
use rbs_ingest::{IngestConfig, IngestMode, Secret};
use rbs_nodes::capture::CaptureNodeStats;

use super::decoding::SrtDecoding;
use super::reasons;
use super::settings::SrtSettings;
use super::worker::{
    self, Doorbell, SrtSink, SrtState, SrtStatus, SrtWorker, WorkerConfig, WorkerFlags,
};
use crate::browser_sound::{BrowserSound, BrowserSoundFeed, BrowserSoundNode};
use crate::guest::GuestDecoding;
use crate::guest::handoff::{Due, GuestPictures, SOUND_ARRIVAL};

/// Type id of the SRT source and of its picture node.
pub const SRT_SOURCE_TYPE: &str = crate::types::SRT_SOURCE;
/// Type id of its sound node (ADR-0106).
pub const SRT_SOUND_NODE_TYPE: &str = "org.rbs.source.srt.sound";
/// The picture node's video output.
pub const SRT_VIDEO_PIN: usize = 0;

/// The picture node's descriptor: one video output; the sound node has the audio.
pub fn srt_descriptor() -> NodeDescriptor {
    NodeDescriptor::new(
        NodeTypeId::new_static(SRT_SOURCE_TYPE),
        NodeKind::Source,
        Vec::new(),
        vec![Pin::one("video", LinkKind::Video)],
    )
}

/// The secret values the host read from its credential store for one start (ADR-0275
/// decision 5). Passed by value; `Debug` shows only whether each is set.
#[derive(Default, Clone)]
pub struct SrtSecrets {
    /// The stream id, if one is saved.
    pub stream_id: Option<Secret>,
    /// The passphrase, if one is saved.
    pub passphrase: Option<Secret>,
}

impl std::fmt::Debug for SrtSecrets {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SrtSecrets")
            .field("stream_id", &self.stream_id.as_ref().map(|_| "<set>"))
            .field("passphrase", &self.passphrase.as_ref().map(|_| "<set>"))
            .finish()
    }
}

/// Why [`SrtControl::start`] could not start the worker. Never carries an address or
/// a secret.
#[derive(Debug)]
pub enum SrtStartError {
    /// No ingest adapter serves `srt`.
    NoIngest,
    /// The adapter refused the configuration.
    Ingest(rbs_ingest::CreateError),
    /// The worker thread could not be spawned.
    Thread(std::io::Error),
}

impl std::fmt::Display for SrtStartError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoIngest => f.write_str("no SRT ingest adapter"),
            Self::Ingest(e) => write!(f, "SRT ingest: {e:?}"),
            Self::Thread(e) => write!(f, "SRT worker thread: {e}"),
        }
    }
}

impl std::error::Error for SrtStartError {}

struct Running {
    bell: Arc<Doorbell>,
    join: Option<JoinHandle<()>>,
}

/// One start's place in line ([`SrtControl::start_ticket`]): a start whose ticket is
/// older than the newest one drawn does nothing, so a slow secrets read that finishes
/// after a newer one cannot win.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StartTicket(u64);

/// The host's handle on one SRT source. Control thread.
pub struct SrtControl {
    n: u32,
    pictures: Arc<GuestPictures>,
    sound: Arc<BrowserSound>,
    clock: Arc<dyn Clock>,
    flags: Arc<WorkerFlags>,
    running: Mutex<Option<Running>>,
    /// Held from stopping the old worker until the new one is in `running`, so two
    /// starts never both spawn (one worker and one session per source). `running`
    /// itself is held only briefly, so `set_shown` and `status` never wait on a join.
    starting: Mutex<()>,
    /// The newest [`StartTicket`] drawn.
    generation: AtomicU64,
    status: Arc<Mutex<SrtStatus>>,
    decoding: SrtDecoding,
    video: GuestDecoding,
    settings: SrtSettings,
    /// Where new video decoder sessions put their pictures, set by the picture node
    /// from the render device at prepare.
    output: Arc<Mutex<DecodeOutput>>,
}

impl SrtControl {
    fn new(
        n: u32,
        sound: Arc<BrowserSound>,
        clock: Arc<dyn Clock>,
        decoding: SrtDecoding,
        video: GuestDecoding,
        settings: SrtSettings,
    ) -> Self {
        let flags = WorkerFlags::default();
        flags.sound.store(settings.sound, Ordering::Relaxed);
        Self {
            n,
            pictures: GuestPictures::new(),
            sound,
            clock,
            flags: Arc::new(flags),
            running: Mutex::new(None),
            starting: Mutex::new(()),
            generation: AtomicU64::new(0),
            status: Arc::new(Mutex::new(SrtStatus::default())),
            decoding,
            video,
            settings,
            output: Arc::new(Mutex::new(DecodeOutput::system())),
        }
    }

    /// Sets where new video decoder sessions put their pictures. Prepare time.
    pub fn set_output(&self, output: DecodeOutput) {
        if let Ok(mut o) = self.output.lock() {
            *o = output;
        }
    }

    /// The source's settings, as read when it was made.
    pub fn settings(&self) -> &SrtSettings {
        &self.settings
    }

    /// The ingest configuration for these settings and secrets, ringing `bell`.
    fn ingest_config(&self, secrets: SrtSecrets, bell: Arc<Doorbell>) -> IngestConfig {
        let s = &self.settings;
        let mut config = IngestConfig::new(
            s.mode,
            s.address.clone(),
            s.port,
            Arc::clone(&self.clock),
            bell,
        )
        .with_latency(Duration::from_millis(u64::from(s.latency_ms)))
        .with_key_length(s.key_length);
        if let Some(id) = secrets.stream_id.filter(|v| !v.expose().is_empty()) {
            config = config.with_stream_id(id);
        }
        if let Some(p) = secrets.passphrase.filter(|v| !v.expose().is_empty()) {
            config = config.with_passphrase(p);
        }
        config
    }

    /// Draws the ticket of a new start: every earlier ticket is stale from now on.
    /// Draw it on the control thread when the start is decided, before the secrets
    /// are read, and pass it to [`Self::start_with`] or [`Self::passphrase_needed_with`].
    pub fn start_ticket(&self) -> StartTicket {
        StartTicket(self.generation.fetch_add(1, Ordering::AcqRel) + 1)
    }

    fn current(&self, ticket: StartTicket) -> bool {
        self.generation.load(Ordering::Acquire) == ticket.0
    }

    /// Active: makes the ingest session and the worker thread with `secrets`. A
    /// running worker is stopped first. Until this is called the status is
    /// *Connecting* with no reason.
    pub fn start(&self, secrets: SrtSecrets) -> Result<(), SrtStartError> {
        self.start_with(self.start_ticket(), secrets)
    }

    /// [`Self::start`] for `ticket`: nothing (and `Ok`) when a newer ticket was drawn
    /// meanwhile. Two calls never both leave a worker running: the old worker is
    /// stopped and joined and the new one stored under one lock.
    pub fn start_with(
        &self,
        ticket: StartTicket,
        secrets: SrtSecrets,
    ) -> Result<(), SrtStartError> {
        let _starting = self.starting.lock().unwrap_or_else(|p| p.into_inner());
        if !self.current(ticket) {
            return Ok(());
        }
        self.stop_running();
        let ingest = self.decoding.ingest().ok_or(SrtStartError::NoIngest)?;
        let bell = Arc::new(Doorbell::default());
        let config = self.ingest_config(secrets, Arc::clone(&bell) as _);
        let open_listener = config.mode == IngestMode::Listener && config.passphrase().is_none();
        let session = ingest.create(config).map_err(SrtStartError::Ingest)?;
        let mut wc = WorkerConfig::new(
            self.settings.mode,
            Duration::from_millis(u64::from(self.settings.latency_ms)),
        );
        wc.sound = self.flags.sound.load(Ordering::Relaxed);
        wc.open_listener = open_listener;
        let sink = NodeSink::new(Arc::clone(&self.pictures), Arc::clone(&self.sound));
        let worker = SrtWorker::new(
            session,
            Box::new(sink),
            self.video.video_maker(Arc::clone(&self.output)),
            self.decoding.aac(),
            wc,
        );
        if let Ok(mut s) = self.status.lock() {
            *s = worker.status();
        }
        let join = worker::spawn(
            self.n,
            worker,
            Arc::clone(&self.clock),
            Arc::clone(&bell),
            Arc::clone(&self.flags),
            Arc::clone(&self.status),
            self.video.thread_policy(),
        )
        .map_err(SrtStartError::Thread)?;
        let mut r = self.running.lock().unwrap_or_else(|p| p.into_inner());
        *r = Some(Running {
            bell,
            join: Some(join),
        });
        Ok(())
    }

    /// A secret is marked saved but the store had none or refused: nothing starts and
    /// the status says `srt_passphrase_needed` until the next start.
    pub fn passphrase_needed(&self) {
        self.passphrase_needed_with(self.start_ticket());
    }

    /// [`Self::passphrase_needed`] for `ticket`: nothing when a newer ticket was drawn.
    pub fn passphrase_needed_with(&self, ticket: StartTicket) {
        let _starting = self.starting.lock().unwrap_or_else(|p| p.into_inner());
        if !self.current(ticket) {
            return;
        }
        self.stop_running();
        if let Ok(mut s) = self.status.lock() {
            *s = SrtStatus {
                state: SrtState::Refused,
                reason: Some(reasons::PASSPHRASE_NEEDED),
                ..SrtStatus::default()
            };
        }
    }

    /// Standby: stops the worker and its session (bounded by the port's `STOP_BOUND`).
    /// A start whose secrets are still being read is dropped. The last picture stays;
    /// [`Self::blank`] clears it.
    pub fn stop(&self) {
        self.start_ticket();
        let _starting = self.starting.lock().unwrap_or_else(|p| p.into_inner());
        self.stop_running();
    }

    /// Stops and joins the running worker. The caller holds `starting`.
    fn stop_running(&self) {
        let running = self.running.lock().ok().and_then(|mut r| r.take());
        if let Some(mut r) = running {
            self.flags.stop.store(true, Ordering::Relaxed);
            r.bell.ring();
            if let Some(join) = r.join.take() {
                let _ = join.join();
            }
            self.flags.stop.store(false, Ordering::Relaxed);
        }
    }

    /// The node draws nothing until the next picture.
    pub fn blank(&self) {
        self.pictures.blank();
    }

    /// True while the worker thread runs.
    pub fn running(&self) -> bool {
        self.running
            .lock()
            .ok()
            .and_then(|r| {
                r.as_ref()
                    .and_then(|r| r.join.as_ref())
                    .map(|j| !j.is_finished())
            })
            .unwrap_or(false)
    }

    fn ring(&self) {
        if let Ok(r) = self.running.lock()
            && let Some(r) = r.as_ref()
        {
            r.bell.ring();
        }
    }

    /// Whether a shown scene draws the source (the binder's shown set).
    pub fn set_shown(&self, shown: bool) {
        self.flags.shown.store(shown, Ordering::Relaxed);
        self.ring();
    }

    /// The decode cap leaves this source without a decoder: the worker closes it and
    /// waits for a keyframe once uncapped; a shown source keeps its last picture.
    pub fn set_capped(&self, capped: bool) {
        self.flags.capped.store(capped, Ordering::Relaxed);
        self.ring();
    }

    /// True while the decode cap leaves it without a decoder.
    pub fn capped(&self) -> bool {
        self.flags.capped.load(Ordering::Relaxed)
    }

    /// True while the worker runs a video decoder session.
    pub fn decoding(&self) -> bool {
        self.running() && self.flags.decoding.load(Ordering::Relaxed)
    }

    /// The video decoders' declared session capacity.
    pub fn sessions_max(&self) -> Option<u32> {
        self.video.sessions_max()
    }

    /// The live key `sound`.
    pub fn apply_live(&self, sound: bool) {
        self.flags.sound.store(sound, Ordering::Relaxed);
        self.ring();
    }

    /// The status line's state, reason and counters. Cheap; about once a second.
    pub fn status(&self) -> SrtStatus {
        self.status.lock().map(|s| *s).unwrap_or_default()
    }
}

impl Drop for SrtControl {
    fn drop(&mut self) {
        self.stop();
    }
}

/// The worker's sink: pictures into [`GuestPictures`], sound into the sound feed.
struct NodeSink {
    pictures: Arc<GuestPictures>,
    feed: BrowserSoundFeed,
}

impl NodeSink {
    fn new(pictures: Arc<GuestPictures>, sound: Arc<BrowserSound>) -> Self {
        Self {
            pictures,
            feed: BrowserSoundFeed::new(sound).master_stamped(SOUND_ARRIVAL),
        }
    }
}

impl SrtSink for NodeSink {
    fn picture(&mut self, frame: VideoFrame) {
        self.pictures.publish(frame);
    }

    fn sound(&mut self, at: Timestamp, rate: u32, channels: u16, samples: &[f32]) {
        self.feed.packet(at.as_nanos(), rate, channels, samples);
    }

    fn blank(&mut self) {
        self.pictures.blank();
    }

    fn turned(&mut self) {
        self.feed.pump();
        self.pictures.drop_returned();
    }
}

/// The picture node: takes the newest due picture from the worker and draws it; keeps
/// the last one until the next.
pub struct SrtSourceNode {
    descriptor: NodeDescriptor,
    control: Arc<SrtControl>,
    upload: SourceUpload,
    /// A picture whose bytes were uploaded and that found no return slot yet.
    held: Option<VideoFrame>,
    stats: Arc<CaptureNodeStats>,
}

impl SrtSourceNode {
    /// The control handle.
    pub fn control(&self) -> Arc<SrtControl> {
        Arc::clone(&self.control)
    }
}

/// An SRT source's two nodes and its control handle.
pub struct SrtSource {
    /// The picture node (render partition).
    pub node: SrtSourceNode,
    /// The sound node (audio partition).
    pub sound: BrowserSoundNode,
    /// The host's handle.
    pub control: Arc<SrtControl>,
    /// The picture node's counters and picture size, as a capture's.
    pub stats: Arc<CaptureNodeStats>,
}

/// Makes an SRT source's nodes (Standby: no worker, socket or decoder). `n` names its
/// worker thread.
pub fn srt_source(
    n: u32,
    clock: Arc<dyn Clock>,
    audio: rbs_audio::AudioGraphConfig,
    decoding: SrtDecoding,
    video: GuestDecoding,
    settings: SrtSettings,
) -> SrtSource {
    let sound = BrowserSound::new(audio, Arc::clone(&clock));
    let control = Arc::new(SrtControl::new(
        n,
        Arc::clone(&sound),
        clock,
        decoding,
        video,
        settings,
    ));
    let stats = Arc::new(CaptureNodeStats::default());
    SrtSource {
        node: SrtSourceNode {
            descriptor: srt_descriptor(),
            control: Arc::clone(&control),
            upload: SourceUpload::new(),
            held: None,
            stats: Arc::clone(&stats),
        },
        stats,
        sound: BrowserSoundNode::new(sound).with_type(SRT_SOUND_NODE_TYPE),
        control,
    }
}

impl Node<GpuRuntime> for SrtSourceNode {
    fn descriptor(&self) -> &NodeDescriptor {
        &self.descriptor
    }

    fn prepare(&mut self, ctx: &mut PrepareCtx<'_, GpuRuntime>) -> Result<(), NodeError> {
        // Decoder sessions open in the worker; they hand out what this render device
        // imports natively (port invariant 11).
        let (kinds, _) = rbs_nodes::capture::import_preferences(ctx.shared);
        self.control.set_output(crate::guest::node::native_output(
            ctx.shared.adapter_luid(),
            &kinds,
        ));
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
            .map_err(|_| NodeError::Backend("srt picture upload failed"))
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
                // The sender is gone: *Waiting for the sender* shows no frozen picture.
                drop(ctx.parts().1.set_video(SRT_VIDEO_PIN, None)?);
                return Ok(());
            }
        };
        let gpu = ctx.shared();
        let (_, outputs, local) = ctx.parts();
        let size = frame.format().size;
        let stats = &self.stats;
        let texture = match frame.payload() {
            FramePayload::Native { .. } => {
                stats.imported.fetch_add(1, Ordering::Relaxed);
                local.importer.import(gpu, &mut local.pool, frame)
            }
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
        drop(outputs.set_video(SRT_VIDEO_PIN, Some(texture))?);
        stats.frames.fetch_add(1, Ordering::Relaxed);
        stats.picture_size.store(
            (u64::from(size.width) << 32) | u64::from(size.height),
            Ordering::Relaxed,
        );
        Ok(())
    }

    fn cool(&mut self, ctx: &mut WarmCtx<'_, GpuRuntime>) {
        self.upload.release(&mut ctx.local.pool);
    }

    fn release(&mut self, _ctx: &mut PrepareCtx<'_, GpuRuntime>) {
        self.held = None;
    }
}
