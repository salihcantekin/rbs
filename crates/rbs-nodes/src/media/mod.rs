//! Media-file source nodes (ADR-0106, ADR-0108).
//!
//! One media source is two nodes fed by one decode worker:
//!
//! - the picture node [`MediaPictureNode`] (`org.rbs.media`, render partition, one
//!   video output). It holds the picture rings while it is prepared;
//! - the sound node [`MediaSoundNode`] (`org.rbs.media.sound`, audio partition, one
//!   audio output). It owns the sound ring while it is prepared.
//!
//! Playback (the worker and its decoder) runs while either node is prepared, so a
//! source that is heard but not seen still plays.
//!
//! The worker stamps every picture and every sound block with master time (ADR-0106
//! decision 4). It paces each stream by master time. A picture waits for a free ring
//! slot instead of being decoded and dropped; a sound block that does not fit is
//! dropped and counted. It resamples and remaps sound to the audio graph's format and
//! cuts it on the audio block grid (ADR-0106 decision 3). Both `process` methods only
//! dequeue, copy, and hand buffers back on return rings: they do not allocate, free,
//! block, resample, or read the file.
//!
//! Playback is controlled through [`MediaControl`] (ADR-0108 decision 10): play,
//! pause, seek, and restart write records that every item's generation is checked
//! against.
//!
//! The host writes whether a program or hold scene draws the source
//! ([`MediaControl::set_on_air`]); a source only a preview scene draws is cued. The
//! host calls [`MediaControl::service`] on the control path: it releases the worker
//! and the decoder of a source paused or cued for `pause_release_s`.
//!
//! A released worker is signalled to stop and joined on `rbs-media-reaper`, not on
//! the control path (ADR-0108 decision 7). The next worker waits for that join on its
//! own thread before it opens, so two decoders of one source are never open together.
//!
//! A pair built by [`media_pair_probing`], or one whose control was set to
//! [`MediaControl::set_open_in_background`], opens on the worker thread: the probe
//! (ADR-0108 decision 3), the open, the seek and the first picture never block the
//! control path. [`MediaControl::service`] takes the result.
//!
//! Not in this step (ADR-0108 decision 5): NV12/P010 upload.

mod control;
mod pcm;
mod picture;
mod player;
mod return_edge;
mod sound;
mod worker;

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use rbs_core::time::Timestamp;
use rbs_graph::node::{LinkKind, NodeDescriptor, NodeKind, NodeTypeId, Pin};

pub use control::{MediaControl, PlayState, RECORDS as MEDIA_CONTROL_RECORDS};
pub use picture::{
    MediaNodeError, MediaPhase, MediaPictureNode, NEEDS_DECODER, NEEDS_PICTURE, NEEDS_SOUND,
};
pub use player::PAUSE_RELEASE;
pub use return_edge::ReturnEdge;
pub use sound::MediaSoundNode;

/// Type id of the picture node.
pub const MEDIA_NODE_TYPE: &str = "org.rbs.media";
/// Type id of the sound node (ADR-0106 decision 5).
pub const MEDIA_SOUND_NODE_TYPE: &str = "org.rbs.media.sound";
/// The picture node's video output.
pub const VIDEO_PIN: usize = 0;
/// The sound node's audio output.
pub const SOUND_PIN: usize = 0;
/// How far ahead of master time the worker decodes, and how long after the first
/// picture motion and sound start (ADR-0108 decision 5).
pub const LEAD: Duration = Duration::from_millis(150);
/// Most picture items in flight (ADR-0108 decision 5). The byte cap and the lead can
/// stop the worker earlier.
pub const PICTURE_SLOTS: usize = 16;

/// Native pictures a source may hold, decoded and not yet imported, in `unseen` and on
/// the ring. With the one the worker has just decoded and two the importer holds (the
/// shown and the held picture, while their leases wait for the importer's GPU work to
/// retire), that is the surface budget of ADR-0108 decision 5 (18), counted against the
/// importer's shared `MAX_SURFACES` of 64. An RGB surface is aliased, so the shown and
/// held textures are the surfaces themselves; a 4:2:0 surface is decoded into a pool
/// texture and its lease goes back once that decode retired.
pub const NATIVE_WAITING: u32 = PICTURE_SLOTS as u32 - 1;

/// The descriptor of the picture node: one video output.
pub fn media_descriptor() -> NodeDescriptor {
    NodeDescriptor::new(
        NodeTypeId::new_static(MEDIA_NODE_TYPE),
        NodeKind::Source,
        Vec::new(),
        vec![Pin::one("video", LinkKind::Video)],
    )
}

/// The descriptor of the sound node: one audio output.
pub fn media_sound_descriptor() -> NodeDescriptor {
    NodeDescriptor::new(
        NodeTypeId::new_static(MEDIA_SOUND_NODE_TYPE),
        NodeKind::Source,
        Vec::new(),
        vec![Pin::one("audio", LinkKind::Audio)],
    )
}

/// The picture node and sound node of one media source, sharing one player.
pub struct MediaPair {
    /// Adopt into the render partition.
    pub picture: MediaPictureNode,
    /// Adopt into the audio partition at the binder's sound node, when there is one.
    /// Dropped otherwise: the worker then decodes no sound. Preparing it alone plays
    /// the file too.
    pub sound: MediaSoundNode,
    /// Play, pause, seek, and restart (ADR-0108 decision 10). For the host.
    pub control: MediaControl,
}

/// Counters for one media source. All relaxed.
#[derive(Debug, Default)]
pub struct MediaStats {
    /// Pictures the worker handed to the picture ring.
    pub uploaded: AtomicU64,
    /// Pictures the picture node skipped because a later one was already due.
    pub dropped_video: AtomicU64,
    /// Ticks that showed the same picture again.
    pub repeated_video: AtomicU64,
    /// Pictures the worker dropped because the picture ring was full.
    pub worker_dropped_pictures: AtomicU64,
    /// Sound blocks the worker dropped: the ring was full, no buffer was free, or the
    /// block was already too late for the graph.
    pub worker_dropped_blocks: AtomicU64,
    /// Sound blocks the sound node dropped because they were older than its block.
    pub late_blocks: AtomicU64,
    /// Sound node blocks written as silence while the file was playing sound. A file
    /// with no audio stream, a pause, and the end hold are not underruns.
    pub sound_underruns: AtomicU64,
    /// Reads of the control records that a write tore; the node kept its previous
    /// read for that tick or block (ADR-0108 decision 10).
    pub torn_controls: AtomicU64,
    /// Pictures and sound blocks skipped because a later command ended their
    /// generation before their stamp.
    pub superseded: AtomicU64,
    /// Native pictures (`IoSurface`, `D3dSharedHandle`) the picture node imported
    /// zero-copy.
    pub imported: AtomicU64,
    /// Native pictures the worker or the picture node holds now and has not imported
    /// yet, at most [`NATIVE_WAITING`] (ADR-0108 decision 5).
    pub native_waiting: AtomicU32,
    /// Native pictures dropped because the import failed (the last texture repeats).
    pub import_failures: AtomicU64,
    /// Upright size of the pictures the file decodes, `width << 32 | height`; 0 until
    /// the first picture was opened. Read by the studio for crop (ADR-0058).
    size: AtomicU64,
}

impl MediaStats {
    /// Records the upright size of a decoded picture.
    pub(crate) fn set_picture_size(&self, width: u32, height: u32) {
        self.size.store(
            u64::from(width) << 32 | u64::from(height),
            Ordering::Relaxed,
        );
    }

    /// Width and height of the file's pictures; `None` before the first picture.
    pub fn picture_size(&self) -> Option<(u32, u32)> {
        let v = self.size.load(Ordering::Relaxed);
        (v != 0).then_some(((v >> 32) as u32, v as u32))
    }
}

/// One block of sound at the graph's format, stamped at the master time of its first
/// frame on the block grid.
///
/// `samples` is channel-major: `channels` planes of equal length.
/// The worker writes each plane with one copy, and the sound node copies each plane
/// into the graph block.
pub(crate) struct SoundBlock {
    pub(crate) stamp: Timestamp,
    pub(crate) epoch: u32,
    pub(crate) generation: u32,
    pub(crate) samples: Box<[f32]>,
    pub(crate) channels: usize,
}

/// The worker's end of the sound node's rings.
pub(crate) struct SoundInlet {
    pub(crate) blocks: rtrb::Producer<SoundBlock>,
    pub(crate) returns: rtrb::Consumer<Box<[f32]>>,
}

/// State the picture node, the sound node, and the worker share.
pub(crate) struct Shared {
    pub(crate) stats: Arc<MediaStats>,
    /// The sound ring's producer side while the sound node is prepared and no worker
    /// holds it. Locked on the control path and by the worker, never in `process`.
    pub(crate) inlet: Mutex<Option<SoundInlet>>,
    /// The sound node is prepared: the worker decodes sound.
    pub(crate) sound_attached: AtomicBool,
    /// The picture node is prepared: the worker queues pictures. Without it, pictures
    /// are decoded for the pass timing only, not copied or queued.
    pub(crate) picture_attached: AtomicBool,
    /// The worker thread, set when it starts and cleared when it returns. The
    /// picture node uses it to wake a worker that is waiting for a free picture
    /// slot. `process` only `try_lock`s, so it never waits.
    pub(crate) worker_thread: Mutex<Option<std::thread::Thread>>,
    /// The worker is parked until a picture slot is free or the next sound block is due.
    pub(crate) picture_waiting: AtomicBool,
    /// A block time the sound node has seen, in nanoseconds plus one; 0 before its
    /// first block. Every block time is on the same grid.
    pub(crate) grid: AtomicU64,
    /// The epoch of the worker that may write sound now; older blocks are skipped.
    pub(crate) epoch: AtomicU32,
    /// Master time, in nanoseconds plus one, from which the sound node counts a block
    /// of silence as an underrun; 0 while no worker plays sound.
    pub(crate) sound_from: AtomicU64,
    /// The generation of the blocks `sound_from` belongs to.
    pub(crate) sound_gen: AtomicU32,
    /// The file has an audio stream (known after the first open).
    pub(crate) has_audio: AtomicBool,
    /// An audio file source (ADR-0277 decision 4): the worker opens only the sound
    /// (`DecodeTarget::sound_only`), there is no picture node, no picture ring is
    /// offered, the worker writes the cursor and the control path sets the end hold.
    /// Fixed when the source is built.
    pub(crate) sound_only: bool,
    /// The stated duration in nanoseconds plus one; 0 while unknown.
    pub(crate) duration: AtomicU64,
    /// The render adapter's LUID plus one, recorded by the picture node's `prepare` on
    /// Direct3D 12; 0 when unknown. The worker opens with it (port invariant 11).
    pub(crate) import_luid: AtomicU64,
    /// The audio graph's block period.
    pub(crate) block_period: Duration,
    /// The playback control records (ADR-0108 decision 10).
    pub(crate) controls: control::Controls,
    /// The picture rings of a run the picture node does not hold yet, and the rings it
    /// let go of, for the control path to free. The picture node takes them in
    /// `dequeue` with `try_lock` when `handoff_ready` is set; it never blocks.
    pub(crate) handoff: Mutex<Handoff>,
    pub(crate) handoff_ready: AtomicBool,
    /// Media cursor in nanoseconds: the picture last shown, kept across Standby.
    cursor: AtomicU64,
    /// Start of the play range in nanoseconds (ADR-0108 decision 11; 0 by default).
    range_start: AtomicU64,
    /// End of the play range in nanoseconds plus one; 0 for the end of the file.
    range_end: AtomicU64,
    /// Where the worker's pause stopped, in nanoseconds plus one; 0 while playing.
    paused_cursor: AtomicU64,
    /// Armed as the stinger (ADR-0140 decision 4): the alpha must be kept, an open
    /// never falls back to opaque pictures, and the run chooses no adapter.
    pub(crate) armed: AtomicBool,
    /// No adapter kept the file's alpha, so it opened without `keep_alpha` (ADR-0280
    /// decision 2); later runs open opaque at once while not armed. Lives as long as
    /// the instance (a new path or adapter is a new instance).
    pub(crate) opened_opaque: AtomicBool,
    /// The newest generation, plus one, whose first picture the worker queued; 0
    /// before any (ADR-0140 decision 4). Set by the worker, read on the control path.
    pub(crate) queued_generation: AtomicU32,
    /// Further adapters to try, in order, when the source's adapter cannot keep alpha
    /// (ADR-0140 decision 2). Set once by the host after the instance is made.
    pub(crate) alpha_alternates: Mutex<Vec<Arc<dyn rbs_media_decode::MediaDecoderFactory>>>,
    /// The probe's decoder, kept for the first run (ADR-0218 decision 3). Locked on
    /// the control path and once by the worker when it opens, never in `process`.
    pub(crate) spare: Mutex<Option<Spare>>,
    /// Playback. Locked on the control path only.
    player: Mutex<player::Player>,
}

/// Most probe decoders kept at once in the process (ADR-0218 decision 3): a scene
/// collection that loads many media sources keeps at most this many decoders and file
/// handles for the grace, not one per source.
pub const MAX_SPARES: usize = 4;

/// How long a probe's decoder waits for the first run before it is dropped
/// (ADR-0218 decision 3).
pub const SPARE_GRACE: Duration = Duration::from_secs(2);

/// Probe decoders alive now, at most [`MAX_SPARES`].
static LIVE_SPARES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// A probe's decoder waiting for the first run: opened with [`Shared::probe_target`]
/// at `at` (master time).
pub(crate) struct Spare {
    /// Always `Some` until [`Spare::into_decoder`] moves it out.
    decoder: Option<Box<dyn rbs_media_decode::MediaDecoder>>,
    at: rbs_core::time::Timestamp,
}

impl Spare {
    /// Counts a new spare in, or `None` when [`MAX_SPARES`] are alive.
    fn new(
        decoder: Box<dyn rbs_media_decode::MediaDecoder>,
        at: rbs_core::time::Timestamp,
    ) -> Option<Self> {
        LIVE_SPARES
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                (n < MAX_SPARES).then_some(n + 1)
            })
            .ok()?;
        Some(Self {
            decoder: Some(decoder),
            at,
        })
    }

    /// The decoder, for the run that takes it; the spare's count drops with `self`.
    pub(crate) fn into_decoder(mut self) -> Option<Box<dyn rbs_media_decode::MediaDecoder>> {
        self.decoder.take()
    }

    /// Whether it is still within [`SPARE_GRACE`] at `now`.
    pub(crate) fn fresh(&self, now: rbs_core::time::Timestamp) -> bool {
        now.as_nanos()
            <= self
                .at
                .as_nanos()
                .saturating_add(SPARE_GRACE.as_nanos() as u64)
    }
}

impl Drop for Spare {
    fn drop(&mut self) {
        LIVE_SPARES.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Probe decoders alive in the process now (for tests and metrics).
pub fn live_spares() -> usize {
    LIVE_SPARES.load(Ordering::Acquire)
}

/// Picture rings in transit between the player and the picture node.
#[derive(Default)]
pub(crate) struct Handoff {
    /// The current run's rings and progress counters.
    pub(crate) rings: Option<(player::Rings, Arc<worker::Progress>)>,
    /// Rings the picture node replaced; freed on the control path.
    pub(crate) retired: Option<(player::Rings, Arc<worker::Progress>)>,
}

impl Shared {
    fn new(player: player::Player, block_period: Duration, sound_only: bool) -> Arc<Self> {
        Arc::new(Self {
            stats: Arc::new(MediaStats::default()),
            inlet: Mutex::new(None),
            sound_attached: AtomicBool::new(false),
            picture_attached: AtomicBool::new(false),
            worker_thread: Mutex::new(None),
            picture_waiting: AtomicBool::new(false),
            grid: AtomicU64::new(0),
            epoch: AtomicU32::new(0),
            sound_from: AtomicU64::new(0),
            sound_gen: AtomicU32::new(0),
            has_audio: AtomicBool::new(false),
            sound_only,
            duration: AtomicU64::new(0),
            import_luid: AtomicU64::new(0),
            block_period,
            controls: control::Controls::new(),
            handoff: Mutex::new(Handoff::default()),
            handoff_ready: AtomicBool::new(false),
            cursor: AtomicU64::new(0),
            range_start: AtomicU64::new(0),
            range_end: AtomicU64::new(0),
            paused_cursor: AtomicU64::new(0),
            armed: AtomicBool::new(false),
            opened_opaque: AtomicBool::new(false),
            queued_generation: AtomicU32::new(0),
            alpha_alternates: Mutex::new(Vec::new()),
            spare: Mutex::new(None),
            player: Mutex::new(player),
        })
    }

    /// The probe's decoder slot; a poisoned lock is taken over (it holds one value).
    pub(crate) fn spare(&self) -> MutexGuard<'_, Option<Spare>> {
        self.spare
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Keeps a probe's decoder for the first run, within [`MAX_SPARES`].
    pub(crate) fn keep_spare(
        &self,
        decoder: Box<dyn rbs_media_decode::MediaDecoder>,
        at: rbs_core::time::Timestamp,
    ) -> bool {
        match Spare::new(decoder, at) {
            Some(spare) => {
                *self.spare() = Some(spare);
                true
            }
            None => false,
        }
    }

    /// The player. Control path only; a poisoned lock is taken over, since every
    /// field stays valid between statements.
    pub(crate) fn player(&self) -> MutexGuard<'_, player::Player> {
        self.player
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The cursor: where a pause stopped while paused, else the picture shown last.
    pub(crate) fn cursor(&self) -> Duration {
        match self.paused_cursor.load(Ordering::Acquire) {
            0 => Duration::from_nanos(self.cursor.load(Ordering::Relaxed)),
            n => Duration::from_nanos(n - 1),
        }
    }

    /// Records where a pause stopped (`None` when playing again). Worker only.
    pub(crate) fn set_paused_cursor(&self, at: Option<Duration>) {
        let nanos = at.map_or(0, |d| {
            u64::try_from(d.as_nanos())
                .unwrap_or(u64::MAX - 1)
                .saturating_add(1)
        });
        self.paused_cursor.store(nanos, Ordering::Release);
    }

    /// Moves the cursor while no worker follows it (asleep, released, or about to
    /// start): the stored pause point is replaced too. Control path.
    pub(crate) fn move_cursor(&self, cursor: Duration) {
        self.set_paused_cursor(None);
        self.set_cursor(cursor);
    }

    /// Where the play range starts (ADR-0108 decision 11).
    pub(crate) fn range_start(&self) -> Duration {
        Duration::from_nanos(self.range_start.load(Ordering::Acquire))
    }

    /// Where the play range ends; `None` for the end of the file.
    pub(crate) fn range_end(&self) -> Option<Duration> {
        match self.range_end.load(Ordering::Acquire) {
            0 => None,
            end => Some(Duration::from_nanos(end - 1)),
        }
    }

    /// Stores the play range. The caller checked `start < end`.
    pub(crate) fn set_range(&self, start: Duration, end: Option<Duration>) {
        let nanos = |d: Duration| u64::try_from(d.as_nanos()).unwrap_or(u64::MAX - 1);
        self.range_start.store(nanos(start), Ordering::Release);
        self.range_end
            .store(end.map_or(0, |e| nanos(e) + 1), Ordering::Release);
    }

    /// `position` moved into the play range: before the start or at or after the end
    /// it is the start (decision 12).
    pub(crate) fn in_range(&self, position: Duration) -> Duration {
        let start = self.range_start();
        if position < start || self.range_end().is_some_and(|end| position >= end) {
            start
        } else {
            position
        }
    }

    pub(crate) fn set_cursor(&self, cursor: Duration) {
        self.cursor.store(
            u64::try_from(cursor.as_nanos()).unwrap_or(u64::MAX),
            Ordering::Relaxed,
        );
    }

    /// The handoff slot. Control path only (the picture node uses `try_lock`).
    pub(crate) fn handoff(&self) -> MutexGuard<'_, Handoff> {
        self.handoff
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Offers a run's picture rings to the picture node and frees rings it let go of.
    /// Control path.
    pub(crate) fn offer_rings(&self, rings: Option<(player::Rings, Arc<worker::Progress>)>) {
        let mut slot = self.handoff();
        slot.retired = None;
        slot.rings = rings;
        self.handoff_ready
            .store(slot.rings.is_some(), Ordering::Release);
    }

    /// Takes the inlet. The lock is held only to move an `Option`.
    pub(crate) fn take_inlet(&self) -> Option<SoundInlet> {
        self.inlet
            .lock()
            .map(|mut slot| slot.take())
            .unwrap_or(None)
    }

    /// Puts an inlet back unless a newer one is already there or its ring is gone.
    pub(crate) fn return_inlet(&self, inlet: SoundInlet) {
        if inlet.blocks.is_abandoned() {
            return;
        }
        if let Ok(mut slot) = self.inlet.lock() {
            if slot.is_none() {
                *slot = Some(inlet);
            }
        }
    }

    pub(crate) fn grid(&self) -> Option<Timestamp> {
        match self.grid.load(Ordering::Acquire) {
            0 => None,
            n => Some(Timestamp::from_nanos(n - 1)),
        }
    }
}

/// The two nodes of one media source (ADR-0106 decision 1). Nothing is opened and no
/// ring is allocated until a node is prepared.
// Each argument is a distinct source setting; a builder would only move them.
#[allow(clippy::too_many_arguments)]
pub fn media_pair(
    factory: Arc<dyn rbs_media_decode::MediaDecoderFactory>,
    path: std::path::PathBuf,
    loop_playback: bool,
    restart_when_shown: bool,
    clock: Arc<dyn rbs_core::time::Clock>,
    audio: rbs_audio::AudioGraphConfig,
) -> MediaPair {
    let shared = Shared::new(
        player::Player::new(
            factory,
            path,
            loop_playback,
            restart_when_shown,
            clock,
            audio,
        ),
        audio.period(),
        false,
    );
    MediaPair {
        picture: MediaPictureNode::new(Arc::clone(&shared)),
        control: MediaControl::new(Arc::clone(&shared)),
        sound: MediaSoundNode::new(audio, shared),
    }
}

/// The picture node and sound node of one media source whose adapter is not known
/// yet: the first run probes `candidates` in order (zero-copy before cpu-upload, then
/// registration order) on its worker thread, and the first that yields a picture
/// becomes the source's adapter until the source is replaced (ADR-0108 decision 3).
/// Every open runs in the background. Until then [`MediaControl::adapter`] is `None`
/// and the duration unknown; a refusal is [`MediaControl::open_failure`].
pub fn media_pair_probing(
    candidates: Vec<Arc<dyn rbs_media_decode::MediaDecoderFactory>>,
    path: std::path::PathBuf,
    loop_playback: bool,
    restart_when_shown: bool,
    clock: Arc<dyn rbs_core::time::Clock>,
    audio: rbs_audio::AudioGraphConfig,
) -> MediaPair {
    let shared = Shared::new(
        player::Player::probing(
            candidates,
            path,
            loop_playback,
            restart_when_shown,
            clock,
            audio,
        ),
        audio.period(),
        false,
    );
    MediaPair {
        picture: MediaPictureNode::new(Arc::clone(&shared)),
        control: MediaControl::new(Arc::clone(&shared)),
        sound: MediaSoundNode::new(audio, shared),
    }
}

/// The sound node and control of one audio file source (ADR-0277 decision 4): the
/// media worker in its sound-only mode, with no picture node, picture ring or texture.
pub struct MediaSoundOnly {
    /// The sound node: the item's only node, in the audio partition.
    pub sound: MediaSoundNode,
    /// Play, pause, seek, restart, range and loop, as for a media file.
    pub control: MediaControl,
}

/// The nodes of an audio file source (ADR-0277 decision 4). With `probing` the first
/// run tries `candidates` in order on its worker thread and the first that opens the
/// sound becomes the source's adapter; otherwise `candidates` must hold the one
/// adapter, and the open runs inline unless
/// [`MediaControl::set_open_in_background`] is set. Every candidate must declare
/// `media.decode.sound_only`.
pub fn media_sound_only(
    candidates: Vec<Arc<dyn rbs_media_decode::MediaDecoderFactory>>,
    probing: bool,
    path: std::path::PathBuf,
    loop_playback: bool,
    restart_when_shown: bool,
    clock: Arc<dyn rbs_core::time::Clock>,
    audio: rbs_audio::AudioGraphConfig,
) -> Option<MediaSoundOnly> {
    let player = if probing {
        player::Player::probing(
            candidates,
            path,
            loop_playback,
            restart_when_shown,
            clock,
            audio,
        )
    } else {
        let factory = candidates.into_iter().next()?;
        player::Player::new(
            factory,
            path,
            loop_playback,
            restart_when_shown,
            clock,
            audio,
        )
    };
    let shared = Shared::new(player, audio.period(), true);
    Some(MediaSoundOnly {
        control: MediaControl::new(Arc::clone(&shared)),
        sound: MediaSoundNode::new(audio, shared),
    })
}

/// The render adapter's LUID as stored in `Shared::import_luid`: the LUID plus one, or
/// 0 when there is none (not Direct3D 12, or never prepared).
pub(crate) fn luid_slot(luid: Option<u64>) -> u64 {
    luid.map_or(0, |l| l.wrapping_add(1))
}

/// The decode target of a stored `import_luid` value.
fn target_of(slot: u64) -> rbs_media_decode::DecodeTarget {
    match slot {
        0 => rbs_media_decode::DecodeTarget::none(),
        luid => rbs_media_decode::DecodeTarget::adapter(luid.wrapping_sub(1)),
    }
}

impl Shared {
    /// Where the worker's native pictures will be imported (port invariant 11), keeping
    /// the picture's alpha (ADR-0280 decision 2) unless the file had to open opaque.
    pub(crate) fn decode_target(&self) -> rbs_media_decode::DecodeTarget {
        if self.sound_only {
            // No picture is imported (ADR-0277 decision 3).
            return rbs_media_decode::DecodeTarget::none().with_sound_only();
        }
        self.with_alpha(target_of(self.import_luid.load(Ordering::Acquire)))
    }

    /// The target the inline probe opens with, and so the one a run must have to
    /// take the probe's decoder (ADR-0218 decision 3).
    pub(crate) fn probe_target(&self) -> rbs_media_decode::DecodeTarget {
        if self.sound_only {
            return rbs_media_decode::DecodeTarget::none().with_sound_only();
        }
        self.with_alpha(rbs_media_decode::DecodeTarget::none())
    }

    fn with_alpha(&self, target: rbs_media_decode::DecodeTarget) -> rbs_media_decode::DecodeTarget {
        if self.armed.load(Ordering::Acquire) || !self.opened_opaque.load(Ordering::Acquire) {
            target.with_keep_alpha()
        } else {
            target
        }
    }

    /// The adapters to try after the source's own refused to keep alpha.
    pub(crate) fn alternates(&self) -> Vec<Arc<dyn rbs_media_decode::MediaDecoderFactory>> {
        self.alpha_alternates
            .lock()
            .map(|a| a.clone())
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod luid_tests {
    use super::{luid_slot, target_of};
    use rbs_media_decode::DecodeTarget;

    #[test]
    fn the_stored_luid_gives_the_decode_target() {
        assert_eq!(target_of(luid_slot(None)), DecodeTarget::none());
        assert_eq!(target_of(luid_slot(Some(0))), DecodeTarget::adapter(0));
        let luid = 0x0000_0001_0000_d2a5;
        assert_eq!(
            target_of(luid_slot(Some(luid))),
            DecodeTarget::adapter(luid)
        );
    }
}

/// Scratch trace switch (debug branch only): on when `/tmp/rbs-media-dbg` exists.
pub(crate) fn dbg_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::path::Path::new("/tmp/rbs-media-dbg").exists() || std::env::var_os("RBS_MEDIA_DBG").is_some())
}

/// Scratch trace line (debug branch only).
pub(crate) fn dbg_log(line: String) {
    rbs_core::warn!(rbs_core::log::Area::Engine, "MEDIADBG {line}");
}
