//! The decode worker of one media source (ADR-0108 decision 5).
//!
//! It owns the decoder. It paces each stream by master time: it decodes a stream only
//! while that stream's next stamp is at most [`LEAD`] ahead of now, and parks until
//! that stamp (a command unparks it). A paused or held file parks until the next
//! command or the pause release, which unparks on the control path. When the picture
//! ring cannot take another picture of the size already queued, it does not decode
//! the next one; it waits until the picture node takes a picture or until the next
//! sound block is due. A sound block that does not fit is dropped and counted. It
//! stamps pictures and sound with master time from one anchor, set once it holds the
//! first picture (and the first sound chunk while the sound node is prepared), at now
//! plus the lead, and keeps mapping forward across a loop boundary so a loop leaves
//! no timestamp gap.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use rbs_audio::AudioGraphConfig;
use rbs_core::media::{
    ColorSpace, PixelFormat, PlaneLayout, Size, SystemFrame, VideoFormat, VideoFrame,
};
use rbs_core::time::{Clock, Timestamp};
use rbs_gpu::yuv_decode::check_color;
use rbs_media_decode::{
    DecodeError, DecodeTarget, MAX_FRAME_BYTES, MediaDecoder, MediaDecoderFactory, PictureData,
    PictureLayout, PictureSample, SampleColor, refuse_picture,
};

use super::control::Record;
use super::pcm::Converter;
use super::picture::MediaNodeError;
use super::{LEAD, MediaStats, NATIVE_WAITING, PICTURE_SLOTS, Shared, SoundBlock, SoundInlet};

/// A sound timestamp further than this from where the stream already is starts it
/// again at the stated time (a gap is filled with silence, an overlap is cut).
const SOUND_RESYNC: Duration = Duration::from_millis(50);
/// Sound chunks skipped per pass while catching up with a sound node attached late.
const CATCH_UP_CHUNKS: usize = 64;

/// One picture in flight, stamped with master time.
pub(crate) struct Pending {
    /// The picture: system memory, or a native surface until the picture node imports
    /// it (`None` after that).
    pub(crate) frame: Option<VideoFrame>,
    /// Counts a native picture against [`NATIVE_WAITING`] until it is imported or
    /// dropped.
    pub(crate) native: Option<NativeSlot>,
    /// The control generation it was decoded for (ADR-0108 decision 10).
    pub(crate) generation: u32,
    pub(crate) start: Timestamp,
    /// Media time of the picture, for the cursor.
    pub(crate) media: Duration,
    pub(crate) index: u32,
    pub(crate) mark: u8,
    pub(crate) bytes: usize,
}

/// A picture decoded while the picture node was away: the sample, its media time,
/// its master time, and its native slot.
type Unseen = (PictureSample, Duration, i128, Option<NativeSlot>);

/// One native picture counted in [`MediaStats::native_waiting`] until it is imported or
/// dropped. Claiming and dropping are atomic operations only, so the picture node may
/// drop one in `process`.
pub(crate) struct NativeSlot(Arc<MediaStats>);

impl NativeSlot {
    /// A slot, or `None` when the source already holds [`NATIVE_WAITING`] native
    /// pictures that are not imported yet.
    pub(crate) fn claim(stats: &Arc<MediaStats>) -> Option<Self> {
        stats
            .native_waiting
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                (n < NATIVE_WAITING).then_some(n + 1)
            })
            .ok()?;
        Some(Self(Arc::clone(stats)))
    }
}

impl Drop for NativeSlot {
    fn drop(&mut self) {
        self.0.native_waiting.fetch_sub(1, Ordering::AcqRel);
    }
}

/// What the worker hands the picture node once it holds the first picture.
pub(crate) struct Ready {
    pub(crate) pictures: rtrb::Consumer<Pending>,
    pub(crate) returns: rtrb::Producer<Pending>,
    /// Which of [`Job::factories`] opened the file (ADR-0108 decision 3), unless the
    /// source is armed as the stinger: an armed probe may pick an adapter only for its
    /// alpha, so it chooses nothing for the source.
    pub(crate) chosen: Option<usize>,
}

/// Counters the picture node reads.
#[derive(Default)]
pub(crate) struct Progress {
    pub(crate) decoder_held: AtomicBool,
    pub(crate) enqueued: AtomicU32,
    pub(crate) queued_frames: AtomicU32,
    pub(crate) queued_bytes: AtomicU64,
    pub(crate) failed: AtomicBool,
    /// The master time, in nanoseconds plus one, at which the worker last found
    /// nothing due: everything up to that time plus the lead is queued or dropped.
    pub(crate) settled_at: AtomicU64,
}

/// Everything one worker run needs.
pub(crate) struct Job {
    /// The source's adapter, or, while the run probes, every candidate in the host's
    /// order (ADR-0108 decision 3).
    pub(crate) factories: Vec<Arc<dyn MediaDecoderFactory>>,
    /// The adapter is not known yet: the first candidate that yields a picture wins.
    pub(crate) probing: bool,
    /// Where the run starts, read on the control path when it started. A previous
    /// worker that is still stopping may write the shared cursor until it returns, so
    /// the run never reads that.
    pub(crate) cursor: Duration,
    /// The newest command when the run started. A command written while the file
    /// opens is newer, and the run applies it like any other (ADR-0108 decision 10).
    pub(crate) command: Record,
    pub(crate) path: std::path::PathBuf,
    pub(crate) clock: Arc<dyn Clock>,
    pub(crate) config: AudioGraphConfig,
    pub(crate) loop_flag: Arc<AtomicBool>,
    pub(crate) shutdown: Arc<AtomicBool>,
    pub(crate) shared: Arc<Shared>,
    pub(crate) epoch: u32,
    pub(crate) progress: Arc<Progress>,
    pub(crate) ready: mpsc::Sender<Result<Ready, MediaNodeError>>,
}

struct Released<'a>(&'a AtomicBool);

impl Drop for Released<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// Clears the shared worker-thread slot when the worker returns, including on a panic.
struct ClearThread(Arc<super::Shared>);

impl Drop for ClearThread {
    fn drop(&mut self) {
        let mut slot = match self.0.worker_thread.lock() {
            Ok(slot) => slot,
            Err(poisoned) => poisoned.into_inner(),
        };
        *slot = None;
    }
}

/// Runs one worker until the end of the file (without `loop`), a fault, or shutdown.
pub(crate) fn run(job: Job) {
    {
        let mut slot = match job.shared.worker_thread.lock() {
            Ok(slot) => slot,
            Err(poisoned) => poisoned.into_inner(),
        };
        *slot = Some(thread::current());
    }
    let _clear_thread = ClearThread(Arc::clone(&job.shared));
    let target = job.shared.decode_target();
    // The command this run follows: a run started paused shows its first picture and
    // stops (ADR-0108 decision 10).
    let command = job.command;
    let opened = match open_first(&job, &target) {
        Ok(opened) => opened,
        Err(error) => {
            let _ = job.ready.send(Err(error));
            return;
        }
    };
    // Declared before the decoder is bound below so the flag clears only once the
    // decoder has been dropped (callers wait on the flag for the file to be closed).
    job.progress.decoder_held.store(true, Ordering::Release);
    let _released = Released(&job.progress.decoder_held);
    let Opened {
        mut decoder,
        cursor,
        pictures,
        first,
        first_sound,
        chosen,
    } = opened;
    let sound_only = job.shared.sound_only;
    // While the control path may still wait on `ready`. A test clock does not move
    // here; a wall clock does. The loop uses this so a test never sleeps out a frame
    // delay.
    let wall_clock = clock_tracks_wall(job.clock.as_ref());
    let has_audio = decoder.has_audio();
    job.shared.has_audio.store(has_audio, Ordering::Release);
    if let Some(duration) = decoder.duration() {
        job.shared.duration.store(
            u64::try_from(duration.as_nanos())
                .unwrap_or(u64::MAX - 1)
                .saturating_add(1),
            Ordering::Release,
        );
    }
    // With the sound node prepared, the first sound chunk is decoded before the anchor
    // too, so its decode time does not make the first blocks late.
    // An audio file read its first sound at the open (ADR-0277 decision 4).
    let primed_sound = if sound_only {
        first_sound
    } else if has_audio && job.shared.sound_attached.load(Ordering::Acquire) {
        match decoder.next_sound() {
            Ok(sample) => sample,
            Err(error) => {
                let _ = job
                    .ready
                    .send(Err(MediaNodeError::Failed(error.to_string())));
                return;
            }
        }
    } else {
        None
    };
    // The anchor is set before the picture node learns the worker is ready, so a
    // clock that moves after `wake` returns cannot move it.
    // A run that starts paused (a seek after the pause release, a wake into `paused`)
    // shows its one picture from the command's instant, as a seek while paused does.
    let now = job.clock.now();
    let anchor = if command.paused {
        command.instant.max(now)
    } else {
        now + LEAD
    };
    let (pictures_tx, pictures_rx) = rtrb::RingBuffer::new(PICTURE_SLOTS);
    let (returns_tx, returns_rx) = rtrb::RingBuffer::new(PICTURE_SLOTS + 2);
    let mut run = Run {
        anchor,
        cursor,
        generation: command.generation,
        paused: command.paused,
        paused_at: command.paused.then_some(cursor),
        held: false,
        offset: Duration::ZERO,
        prev_offset: Duration::ZERO,
        pictures,
        primed: first,
        pictures_tx,
        returns_rx,
        index: 0,
        sound: SoundStream::new(&job.config, cursor),
        primed_sound,
        unseen: std::collections::VecDeque::new(),
        last_picture_bytes: None,
        wall_clock,
        sound_only,
        job: &job,
        decoder: &mut *decoder,
    };
    job.shared.set_paused_cursor(run.paused.then_some(cursor));
    // A run that starts paused queues its one picture before `wake` returns, so the
    // first tick after it shows the picture.
    if run.paused && !sound_only && run.next_picture().is_err() {
        let _ = job.ready.send(Err(MediaNodeError::Failed(
            "the paused picture could not be queued".into(),
        )));
        return;
    }
    if job
        .ready
        .send(Ok(Ready {
            pictures: pictures_rx,
            returns: returns_tx,
            chosen: (!job.shared.armed.load(Ordering::Acquire)).then_some(chosen),
        }))
        .is_err()
    {
        return;
    }
    if dbg_on() { crate::media::dbg_log(format!("W{} start paused={} cursor={:?} gen={} wall={}", job.epoch, run.paused, cursor, run.generation, wall_clock)); }
    run.loop_until_done();
    if dbg_on() { crate::media::dbg_log(format!("W{} returned shutdown={}", job.epoch, job.shutdown.load(Ordering::Acquire))); }
    if sound_only && !job.shutdown.load(Ordering::Acquire) && !run.paused {
        // The end of the file: the position is the end of the pass (ADR-0277
        // decision 4; a picture node writes it from the last picture).
        job.shared.set_cursor(run.pass_end());
    }
    job.shared.sound_from.store(0, Ordering::Release);
    if let Some(inlet) = run.sound.inlet.take() {
        job.shared.return_inlet(inlet);
    }
}

/// A decoder sought to the cursor, with its first picture, or for an audio file its
/// first sound: what the open hands the run.
struct Opened {
    decoder: Box<dyn MediaDecoder>,
    cursor: Duration,
    pictures: PictureStream,
    /// `None` for an audio file (ADR-0277 decision 4).
    first: Option<PictureSample>,
    /// The first sound of an audio file, read at the open.
    first_sound: Option<rbs_media_decode::SoundSample>,
    /// Index into [`Job::factories`].
    chosen: usize,
}

/// A refused open: a rank (lower is more specific: a refused setting, then a codec
/// with no decoder in this build, then a missing codec or alpha, then any other
/// failure, ADR-0280 decision 3), the error, and whether it was refused for its alpha.
struct Refusal {
    rank: u8,
    error: MediaNodeError,
    alpha: bool,
}

/// Opens the file at the cursor and reads its first picture, on the worker thread.
/// While the run probes (ADR-0108 decision 3), each candidate is tried in order and
/// the first that yields a picture wins; when every one refuses, the most specific
/// error is reported. Otherwise only the source's adapter is opened, then, when it
/// cannot keep alpha, the alternates (ADR-0140 decision 2). When nothing opened, some
/// refused only the alpha, and the source is not armed as the stinger, those are
/// tried once more without `keep_alpha` and the source plays opaque from then on
/// (ADR-0280 decision 2).
fn open_first(job: &Job, target: &DecodeTarget) -> Result<Opened, MediaNodeError> {
    let mut best: Option<Refusal> = None;
    let mut other_failure = false;
    let mut refused_alpha = Vec::new();
    for (chosen, factory) in job.factories.iter().enumerate() {
        if job.shutdown.load(Ordering::Acquire) {
            break;
        }
        match open_one(job, factory.as_ref(), target) {
            Ok(opened) => return Ok(Opened { chosen, ..opened }),
            Err(refusal) => {
                other_failure |= refusal.rank == 3;
                if refusal.alpha {
                    refused_alpha.push(chosen);
                }
                if best.as_ref().is_none_or(|b| refusal.rank < b.rank) {
                    best = Some(refusal);
                }
            }
        }
    }
    if target.keep_alpha
        && !refused_alpha.is_empty()
        && !job.shared.armed.load(Ordering::Acquire)
        && !job.shutdown.load(Ordering::Acquire)
    {
        let mut opaque = target.clone();
        opaque.keep_alpha = false;
        for chosen in refused_alpha {
            if let Ok(opened) = open_one(job, job.factories[chosen].as_ref(), &opaque) {
                rbs_core::info!(
                    rbs_core::log::Area::Engine,
                    "no media decoder keeps this file's transparency; it plays opaque"
                );
                job.shared.opened_opaque.store(true, Ordering::Release);
                return Ok(Opened { chosen, ..opened });
            }
        }
    }
    Err(match best {
        None => MediaNodeError::Failed("no media decoder opened the file".into()),
        // A codec this build cannot play is a refused setting, so the file is not
        // retried, unless another adapter failed for a reason that may pass.
        Some(Refusal {
            rank: 1,
            error: MediaNodeError::Failed(text),
            ..
        }) => {
            rbs_core::warn!(rbs_core::log::Area::Engine, "media file: {text}");
            if other_failure {
                MediaNodeError::Failed(text)
            } else {
                MediaNodeError::Invalid(super::picture::NEEDS_DECODER)
            }
        }
        Some(refusal) => refusal.error,
    })
}

/// One candidate: open, seek to the cursor, and read the first picture. `chosen` is
/// left for the caller.
fn open_one(
    job: &Job,
    factory: &dyn MediaDecoderFactory,
    target: &DecodeTarget,
) -> Result<Opened, Refusal> {
    let refused = |error: DecodeError| {
        let (rank, error) = match error {
            // A refused setting (ADR-0277 decision 3): no retry on the back-off.
            DecodeError::NoPicture => (0, MediaNodeError::Invalid(super::picture::NEEDS_PICTURE)),
            DecodeError::NoSound => (0, MediaNodeError::Invalid(super::picture::NEEDS_SOUND)),
            // Made a refused setting by `open_first` when nothing else failed.
            DecodeError::CodecNotAvailable(_) => (1, MediaNodeError::Failed(error.to_string())),
            DecodeError::AlphaUnsupported => {
                return Refusal {
                    rank: 2,
                    error: MediaNodeError::Failed(error.to_string()),
                    alpha: true,
                };
            }
            DecodeError::Unsupported(_) => (2, MediaNodeError::Failed(error.to_string())),
            _ => (3, MediaNodeError::Failed(error.to_string())),
        };
        Refusal {
            rank,
            error,
            alpha: false,
        }
    };
    // The probe's decoder, when it was opened for this target and is still fresh,
    // saves an open (ADR-0218 decision 3); a stale or other-target one is dropped
    // here, on the worker. A run that probes has no such decoder.
    let spare = if job.probing {
        None
    } else {
        job.shared.spare().take()
    };
    let mut opened = match spare {
        Some(spare) if *target == job.shared.probe_target() && spare.fresh(job.clock.now()) => {
            match spare.into_decoder() {
                Some(decoder) => Ok(decoder),
                None => factory.open_for(&job.path, target),
            }
        }
        _ => factory.open_for(&job.path, target),
    };
    // An adapter that cannot keep alpha passes the file to the next one that can
    // (ADR-0140 decision 2). While probing, the next candidate is tried instead.
    // When none opens, this adapter may still play it opaque (ADR-0280 decision 2).
    let own_alpha = matches!(opened, Err(DecodeError::AlphaUnsupported));
    if !job.probing && own_alpha {
        for alternate in job.shared.alternates() {
            opened = alternate.open_for(&job.path, target);
            if !matches!(opened, Err(DecodeError::AlphaUnsupported)) {
                break;
            }
        }
    }
    let mut decoder = opened.map_err(|error| {
        let mut refusal = refused(error);
        refusal.alpha |= own_alpha;
        refusal
    })?;
    // The cursor inside the play range, and a range start past the end of the file
    // clamped to its last picture (ADR-0108 decision 11).
    let cursor = clamp_into(job.shared.in_range(job.cursor), decoder.duration());
    decoder.seek(cursor).map_err(refused)?;
    let mut pictures = PictureStream::new(cursor);
    if job.shared.sound_only {
        // The probe's success rule for an audio file: the first sound (ADR-0277
        // decision 3). No picture is read.
        pictures.done = true;
        let first_sound = match decoder.next_sound().map_err(refused)? {
            Some(sample) => sample,
            None => return Err(refused(DecodeError::NoSound)),
        };
        return Ok(Opened {
            decoder,
            cursor,
            pictures,
            first: None,
            first_sound: Some(first_sound),
            chosen: 0,
        });
    }
    let first = pictures
        .first(&mut *decoder, job.shared.range_end())
        .map_err(|error| {
            let rank = match error {
                MediaNodeError::Invalid(_) => 0,
                MediaNodeError::Failed(_) => 3,
            };
            Refusal {
                rank,
                error,
                alpha: false,
            }
        })?;
    Ok(Opened {
        decoder,
        cursor,
        pictures,
        first: Some(first),
        first_sound: None,
        chosen: 0,
    })
}

/// Whether the probe's kept decoder serves a run that opens for `target`: the probe
/// opened with no import device, keeping no alpha, and with the source's
/// `sound_only` (ADR-0218 decision 3, ADR-0277 decision 3).
struct Run<'a> {
    job: &'a Job,
    decoder: &'a mut dyn MediaDecoder,
    /// Master time of the cursor's picture.
    anchor: Timestamp,
    /// Media time the run (or the last seek) started from.
    cursor: Duration,
    /// The control generation the items carry now.
    generation: u32,
    /// The newest command is a pause: decode nothing.
    paused: bool,
    /// Where the pause stopped, for the next play.
    paused_at: Option<Duration>,
    /// A looping range shorter than one picture: that picture is held and the file
    /// is not sought again until a command (ADR-0108 decision 11).
    held: bool,
    /// Media time added by finished loop passes.
    offset: Duration,
    /// `offset` before the last loop boundary.
    prev_offset: Duration,
    pictures: PictureStream,
    primed: Option<PictureSample>,
    pictures_tx: rtrb::Producer<Pending>,
    returns_rx: rtrb::Consumer<Pending>,
    index: u32,
    sound: SoundStream,
    /// Pictures decoded while the picture node was not prepared, with their media
    /// start and master time: the latest one due and those after it (at most
    /// [`PICTURE_SLOTS`]). Decoded samples, not copies.
    unseen: std::collections::VecDeque<Unseen>,
    /// Bytes of the last picture, so a full ring is seen before the next decode.
    /// `None` until the first picture.
    last_picture_bytes: Option<usize>,
    /// The injected clock moves with wall time. A `TestClock` does not, so a wait
    /// on it returns when the test steps the clock instead of sleeping.
    wall_clock: bool,
    /// The first sound chunk, decoded before the anchor was set.
    primed_sound: Option<rbs_media_decode::SoundSample>,
    /// An audio file (ADR-0277 decision 4): no picture stream, the loop follows the
    /// sound pass, and the worker writes the cursor.
    sound_only: bool,
}

impl Run<'_> {
    /// Master time of media time `media` in the current pass, in nanoseconds.
    fn master(&self, media: Duration) -> i128 {
        self.anchor.as_nanos() as i128 - self.cursor.as_nanos() as i128
            + self.offset.as_nanos() as i128
            + media.as_nanos() as i128
    }

    fn base(&self) -> i128 {
        self.anchor.as_nanos() as i128 - self.cursor.as_nanos() as i128
    }

    /// Media time shown at master time `instant` in this run.
    fn media_at(&self, instant: Timestamp) -> Duration {
        let at = instant.as_nanos() as i128;
        let mut nanos = at - self.master(Duration::ZERO);
        if nanos < 0 && !self.offset.is_zero() {
            // The worker decodes one lead ahead, so it may already have started the
            // next pass: the instant is still in the previous one.
            nanos = at - (self.base() + self.prev_offset.as_nanos() as i128);
        }
        let media = Duration::from_nanos(u64::try_from(nanos.max(0)).unwrap_or(0));
        if self.offset.is_zero() {
            // Before the anchor of the first pass the cursor is shown.
            media.max(self.cursor)
        } else {
            media
        }
    }

    /// Follows every control record newer than the one applied, in order, so a
    /// command the worker has not read yet is never lost (ADR-0108 decision 10).
    fn apply_new(&mut self) -> Result<bool, DecodeError> {
        let records = self.job.shared.controls.read();
        let Some(newest) = records.newest().map(|r| r.generation) else {
            return Ok(false);
        };
        let mut applied = false;
        let mut generation = self.generation;
        while generation != newest {
            generation = generation.wrapping_add(1);
            // A record that already left the array (more than 4 commands in one pass)
            // is skipped; the ones after it still apply.
            if let Some(record) = records.get(generation).copied() {
                self.apply(record)?;
                applied = true;
            }
        }
        self.generation = newest;
        Ok(applied)
    }

    /// Follows a new control record (ADR-0108 decision 10).
    fn apply(&mut self, record: Record) -> Result<(), DecodeError> {
        let job = self.job;
        if dbg_on() { crate::media::dbg_log(format!("W{} apply {:?} now={:?}", job.epoch, (record.generation, record.paused, record.position, record.instant), job.clock.now())); }
        self.generation = record.generation;
        match (record.paused, record.position) {
            (true, None) => {
                if !self.paused {
                    let at = self.media_at(record.instant);
                    job.shared.set_cursor(at);
                    job.shared.set_paused_cursor(Some(at));
                    self.paused_at = Some(at);
                    self.paused = true;
                }
                Ok(())
            }
            (true, Some(position)) => {
                let position = clamp_into(job.shared.in_range(position), self.decoder.duration());
                self.paused = true;
                self.paused_at = Some(position);
                job.shared.set_cursor(position);
                job.shared.set_paused_cursor(Some(position));
                self.restart_at(position, record.instant)?;
                if self.sound_only {
                    return Ok(());
                }
                // The picture at the new position, shown from the instant and held.
                self.next_picture()
                    .map_err(|()| DecodeError::Failed("seek while paused".to_owned()))
            }
            (false, position) => {
                let from = position
                    .or(self.paused_at.take())
                    .unwrap_or_else(|| job.shared.cursor());
                let from = clamp_into(job.shared.in_range(from), self.decoder.duration());
                self.paused = false;
                self.paused_at = None;
                job.shared.set_paused_cursor(None);
                // The new anchor is one lead after the instant: time to seek and
                // decode, and the same whenever the worker reads the record.
                let anchor = record.instant + LEAD;
                self.restart_at(from, anchor)
            }
        }
    }

    /// Seeks to `position` and maps it to master time `anchor`: a new pass with no
    /// offset, new picture and sound streams, nothing primed.
    fn restart_at(&mut self, position: Duration, anchor: Timestamp) -> Result<(), DecodeError> {
        self.decoder.seek(position)?;
        self.held = false;
        self.anchor = anchor;
        self.cursor = position;
        self.offset = Duration::ZERO;
        self.prev_offset = Duration::ZERO;
        self.pictures = PictureStream::new(position);
        self.pictures.done = self.sound_only;
        self.primed = None;
        self.unseen.clear();
        self.primed_sound = None;
        self.sound.reset(&self.job.config, position);
        // Silence before the new generation's first block is not an underrun.
        self.job.shared.sound_from.store(0, Ordering::Release);
        Ok(())
    }

    fn loop_until_done(&mut self) {
        let job = self.job;
        loop {
            if job.shutdown.load(Ordering::Acquire) {
                return;
            }
            // Buffers the picture node handed back are freed here, off the render thread.
            while self.returns_rx.pop().is_ok() {}
            let now = job.clock.now();
            let horizon = now.as_nanos() as i128 + LEAD.as_nanos() as i128;
            let mut busy = false;

            // Commands.
            match self.apply_new() {
                Ok(applied) => busy |= applied,
                Err(_) => {
                    job.progress.failed.store(true, Ordering::Release);
                    return;
                }
            }
            if self.sound_only && !job.shared.sound_attached.load(Ordering::Acquire) {
                // The sound node is the only node: without it nothing is decoded
                // until it is back or the control path stops this run.
                if dbg_on() { crate::media::dbg_log(format!("W{} detached wait", job.epoch)); }
                self.wait_idle();
                continue;
            }
            if self.sound_only && !self.paused {
                // No picture node writes the position: the worker writes what is
                // heard now, not the sound it cuts one lead ahead (ADR-0277
                // decision 4).
                job.shared.set_cursor(self.media_at(now));
                if dbg_on() && dbg_every() { crate::media::dbg_log(format!("W{} now={:?} anchor={:?} cur={:?} off={:?} media={:?} gen={}", job.epoch, now, self.anchor, self.cursor, self.offset, self.media_at(now), self.generation)); }
            }
            if self.paused {
                if !(job.shared.sound_attached.load(Ordering::Acquire)) {
                    self.sound.inlet = None;
                }
                // A picture decoded while the picture node was away (a seek while
                // paused) is queued once it is back.
                if job.shared.picture_attached.load(Ordering::Acquire) && !self.unseen.is_empty() {
                    busy = true;
                    let unseen = std::mem::take(&mut self.unseen);
                    for (sample, start, master, slot) in unseen {
                        if self.queue_picture(sample, start, master, slot).is_err() {
                            job.progress.failed.store(true, Ordering::Release);
                            return;
                        }
                    }
                }
                job.progress
                    .settled_at
                    .store(now.as_nanos().saturating_add(1), Ordering::Release);
                if !busy {
                    // A command, shutdown, or the pause release (it joins this
                    // thread) unparks. Nothing else does, so a paused file waits
                    // for one of those.
                    self.wait_idle();
                }
                continue;
            }
            if self.held {
                job.progress
                    .settled_at
                    .store(now.as_nanos().saturating_add(1), Ordering::Release);
                if !busy {
                    self.wait_idle();
                }
                continue;
            }

            // Pictures. What was decoded while nobody showed pictures (the picture due
            // now and those within the lead) goes first once the picture node is
            // back, so it shows the current picture.
            if job.shared.picture_attached.load(Ordering::Acquire) && !self.unseen.is_empty() {
                busy = true;
                let unseen = std::mem::take(&mut self.unseen);
                for (sample, start, master, slot) in unseen {
                    if self.queue_picture(sample, start, master, slot).is_err() {
                        job.progress.failed.store(true, Ordering::Release);
                        return;
                    }
                }
            }
            let picture_due = !self.pictures.done && self.master(self.pictures.next) <= horizon;
            // A full ring would decode this picture and then drop it. Wait instead.
            // Sound still runs up to its next block, below.
            let waiting_for_room = picture_due
                && job.shared.picture_attached.load(Ordering::Acquire)
                && self.picture_ring_full();
            if picture_due && !waiting_for_room {
                busy = true;
                match self.next_picture() {
                    Ok(()) => {}
                    Err(()) => {
                        job.progress.failed.store(true, Ordering::Release);
                        return;
                    }
                }
            }

            // Sound.
            let attached = job.shared.sound_attached.load(Ordering::Acquire);
            let has_audio = job.shared.has_audio.load(Ordering::Acquire);
            if !attached {
                // The sound node let go of its ring: decode no sound until it is back.
                self.sound.inlet = None;
                self.primed_sound = None;
            }
            if attached && has_audio {
                if self
                    .sound
                    .inlet
                    .as_ref()
                    .is_none_or(|i| i.blocks.is_abandoned())
                {
                    self.sound.inlet = job.shared.take_inlet();
                    self.sound.fill_spares(&job.config);
                }
                if !self.sound.done && self.sound_next_master() <= horizon {
                    busy = true;
                    if self.next_sound(now).is_err() {
                        job.progress.failed.store(true, Ordering::Release);
                        return;
                    }
                }
                busy |= self.cut_blocks(now, false);
            }

            // The end of the pass: both streams are done.
            let sound_done = !(attached && has_audio) || self.sound.done;
            if self.pictures.done && sound_done {
                if attached && has_audio {
                    self.finish_sound(now);
                }
                if dbg_on() { crate::media::dbg_log(format!("W{} pass end loop={} pass_end={:?} offset={:?} now={:?}", job.epoch, job.loop_flag.load(Ordering::Acquire), self.pass_end(), self.offset, now)); }
                if !job.loop_flag.load(Ordering::Acquire) {
                    if attached && has_audio {
                        if let Some(due) = self.sound_block_due(true) {
                            let horizon = now.as_nanos() as i128 + LEAD.as_nanos() as i128;
                            let wait = due - horizon;
                            self.wait_for(Duration::from_nanos(
                                u64::try_from(wait.max(0)).unwrap_or(u64::MAX),
                            ));
                            continue;
                        }
                    }
                    return;
                }
                let start = self.range_start();
                let pass = self.pass_end().saturating_sub(start);
                let shorter = self.pictures.known.is_some_and(|picture| pass < picture);
                if !self.sound_only
                    && (self.pictures.count == 0 || (self.pictures.count == 1 && shorter))
                {
                    // A range shorter than one picture, or past the last one: hold
                    // the picture, seek no more (ADR-0108 decision 11).
                    self.held = true;
                    continue;
                }
                if self.decoder.seek(start).is_err() {
                    job.progress.failed.store(true, Ordering::Release);
                    return;
                }
                // The next pass starts where this one's range ended.
                self.prev_offset = self.offset;
                self.offset = self.offset.saturating_add(pass);
                self.pictures.restart(start);
                self.pictures.done = self.sound_only;
                self.sound.restart(start);
                self.primed_sound = None;
                continue;
            }
            if waiting_for_room {
                self.wait_for_picture_room(now);
                continue;
            }
            if !busy {
                job.progress
                    .settled_at
                    .store(now.as_nanos().saturating_add(1), Ordering::Release);
                let next = self.next_due().map(|due| {
                    let wait = due - horizon;
                    Duration::from_nanos(u64::try_from(wait.max(0)).unwrap_or(u64::MAX))
                });
                if dbg_on() && dbg_every() { crate::media::dbg_log(format!("W{} idle next={:?} inlet={} playing={} done={}", job.epoch, next, self.sound.inlet.is_some(), self.sound_playing(), self.sound.done)); }
                match next {
                    Some(wait) if !wait.is_zero() => self.wait_for(wait),
                    Some(_) => {}
                    // Nothing is due until a command. Shutdown and control unpark.
                    None => self.wait_idle(),
                }
            }
        }
    }

    /// Parks until a command, shutdown, or the pause release unparks this thread.
    /// A test clock returns once it changes, so the loop can record `settled_at`
    /// for the wait the tests already poll. It does not sleep.
    fn wait_idle(&self) {
        if self.wall_clock {
            thread::park();
            return;
        }
        self.wait_for_clock_change();
    }

    /// Parks for `wait` of a wall clock: the real time until the next stamp, with
    /// no shorter cap. A command unparks early. A test clock returns when it
    /// changes instead of sleeping for `wait`.
    fn wait_for(&self, wait: Duration) {
        if wait.is_zero() {
            return;
        }
        if self.wall_clock {
            thread::park_timeout(wait);
            return;
        }
        self.wait_for_clock_change();
    }

    /// One turn of a test-clock wait. `park_timeout(0)` collects a command unpark.
    /// A yield lets the test thread step the clock. The caller loops.
    fn wait_for_clock_change(&self) {
        let start = self.job.clock.now();
        thread::park_timeout(Duration::ZERO);
        if self.job.clock.now() == start {
            thread::yield_now();
        }
    }

    fn next_due(&mut self) -> Option<i128> {
        let mut due = None;
        if !self.pictures.done {
            due = Some(self.master(self.pictures.next));
        }
        if self.sound.inlet.is_some() && self.sound_playing() {
            let decode = (!self.sound.done).then(|| self.sound_next_master());
            let block = self.sound_block_due(self.sound.done && self.pictures.done);
            if let Some(s) = decode.into_iter().chain(block).min() {
                due = Some(due.map_or(s, |d: i128| d.min(s)));
            }
        }
        due
    }

    /// Master time of the next complete buffered block, or final partial block.
    fn sound_block_due(&mut self, last: bool) -> Option<i128> {
        let grid = self.job.shared.grid()?;
        let (stamp, first) = self.sound.next_block(grid, self.base())?;
        let frames = i64::try_from(self.sound.block_frames).ok()?;
        let available = self.sound.end_frame().saturating_sub(first);
        (if last {
            available > 0
        } else {
            available >= frames
        })
        .then_some(stamp)
    }

    /// True when another picture of the last size would be dropped. The first picture
    /// has no size yet, so it is decoded.
    fn picture_ring_full(&self) -> bool {
        let Some(bytes) = self.last_picture_bytes else {
            return false;
        };
        let fill = fill_count(bytes);
        let queued = self.job.progress.queued_frames.load(Ordering::Relaxed) as usize;
        let queued_bytes = self.job.progress.queued_bytes.load(Ordering::Relaxed) as usize;
        queued >= fill || queued_bytes.saturating_add(bytes) > MAX_FRAME_BYTES
    }

    /// Parks until the picture node takes a picture, or until the next sound block is
    /// due. A slot that frees after the flag is set wakes this thread.
    fn wait_for_picture_room(&self, now: Timestamp) {
        self.job
            .shared
            .picture_waiting
            .store(true, Ordering::Release);
        if self.picture_ring_full() {
            match self.sound_park_wait(now) {
                Some(wait) if !wait.is_zero() => self.wait_for(wait),
                Some(_) => {}
                None => self.wait_idle(),
            }
        }
        self.job
            .shared
            .picture_waiting
            .store(false, Ordering::Release);
    }

    /// How long until the next sound block is inside the lead. `None` when sound is
    /// not running. `Some(0)` when a block is already due.
    fn sound_park_wait(&self, now: Timestamp) -> Option<Duration> {
        let playing = self.job.shared.sound_attached.load(Ordering::Acquire)
            && self.job.shared.has_audio.load(Ordering::Acquire)
            && !self.sound.done
            && self.sound.inlet.is_some();
        if !playing {
            return None;
        }
        let horizon = now.as_nanos() as i128 + LEAD.as_nanos() as i128;
        let wait = self.sound_next_master() - horizon;
        if wait <= 0 {
            return Some(Duration::ZERO);
        }
        Some(Duration::from_nanos(
            u64::try_from(wait).unwrap_or(u64::MAX),
        ))
    }

    /// The worker decodes sound now.
    fn sound_playing(&self) -> bool {
        self.job.shared.sound_attached.load(Ordering::Acquire)
            && self.job.shared.has_audio.load(Ordering::Acquire)
    }

    /// Media end of the pass that just ended: the later end of its pictures and its
    /// sound, so the next pass starts after both, and at most the range end. With an
    /// audio stream the file's stated duration counts too, so the loop phase does not
    /// depend on whether the sound node is prepared.
    fn pass_end(&self) -> Duration {
        let mut end = self.pictures.pass_end.max(self.sound.pass_end);
        if self.job.shared.has_audio.load(Ordering::Acquire) {
            if let Some(duration) = self.decoder.duration() {
                end = end.max(duration);
            }
        }
        match self.job.shared.range_end() {
            Some(range_end) => end.min(range_end),
            None => end,
        }
    }

    /// Where each loop pass starts: the range start, clamped into the file.
    fn range_start(&self) -> Duration {
        clamp_into(self.job.shared.range_start(), self.decoder.duration())
    }

    fn next_picture(&mut self) -> Result<(), ()> {
        let sample = match self.primed.take() {
            Some(sample) => sample,
            None => match if self.pictures.count == 0 {
                self.pictures
                    .first_of_pass(self.decoder, self.job.shared.range_end())
            } else {
                self.pictures.pull(self.decoder)
            } {
                Ok(Some(sample)) => sample,
                Ok(None) => {
                    self.pictures.done = true;
                    return Ok(());
                }
                Err(_) => return Err(()),
            },
        };
        // A picture at or after the range end ends the pass; the first one of a pass is
        // always shown, so an empty range shows one picture (ADR-0108 decision 11).
        let starts = sample.pts.unwrap_or(self.pictures.next);
        if self.pictures.count > 0 && self.job.shared.range_end().is_some_and(|end| starts >= end) {
            self.pictures.done = true;
            return Ok(());
        }
        let Some((start, _end)) = self.pictures.stamp(&sample) else {
            return Err(());
        };
        // Nobody shows pictures: keep the pass timing and the latest picture, copy and
        // queue nothing.
        if !self.job.shared.picture_attached.load(Ordering::Acquire) {
            let master = self.master(start).max(self.anchor.as_nanos() as i128);
            let now = self.job.clock.now().as_nanos() as i128;
            // Keep the latest picture that is due and the ones after it, this one
            // included: drop the first while the one after it is due.
            loop {
                let second = match self.unseen.len() {
                    0 => None,
                    1 => Some(master),
                    _ => self.unseen.get(1).map(|(_, _, m, _)| *m),
                };
                if self.unseen.len() >= PICTURE_SLOTS || second.is_some_and(|m| m <= now) {
                    self.unseen.pop_front();
                } else {
                    break;
                }
            }
            // A native picture is kept only within the surface budget.
            let slot = if sample.picture.is_native() {
                let Some(slot) = NativeSlot::claim(&self.job.shared.stats) else {
                    self.job
                        .shared
                        .stats
                        .worker_dropped_pictures
                        .fetch_add(1, Ordering::Relaxed);
                    return Ok(());
                };
                Some(slot)
            } else {
                None
            };
            self.unseen.push_back((sample, start, master, slot));
            return Ok(());
        }
        self.unseen.clear();
        // A picture that starts before the position is not shown before the anchor,
        // so it never changes before the sound (ADR-0108 decision 10).
        let master = self.master(start).max(self.anchor.as_nanos() as i128);
        self.queue_picture(sample, start, master, None)
    }

    /// Copies one picture into a frame and queues it, or drops and counts it when the
    /// ring, the byte cap, or the surface budget is full. An `Rgba8` picture's buffer
    /// becomes the frame's `Bytes` (no second copy). A native picture moves on
    /// uncopied; `slot` is its claim when it was kept in `unseen`.
    fn queue_picture(
        &mut self,
        sample: PictureSample,
        start: Duration,
        master: i128,
        slot: Option<NativeSlot>,
    ) -> Result<(), ()> {
        let job = self.job;
        let picture = sample.picture;
        if refuse_picture(picture.width, picture.height, picture.system_bytes()).is_some() {
            return Err(());
        }
        job.shared
            .stats
            .set_picture_size(picture.width, picture.height);
        let start_master = to_timestamp(master);
        let index = self.index;
        self.index = self.index.wrapping_add(1);
        let (frame, native, mark, bytes, fill) = if picture.is_native() {
            self.last_picture_bytes = Some(0);
            let Some(slot) = slot.or_else(|| NativeSlot::claim(&job.shared.stats)) else {
                job.shared
                    .stats
                    .worker_dropped_pictures
                    .fetch_add(1, Ordering::Relaxed);
                return Ok(());
            };
            let PictureData::Native(frame) = picture.into_data() else {
                return Err(());
            };
            (
                frame.with_timestamp(start_master),
                Some(slot),
                0,
                0,
                PICTURE_SLOTS,
            )
        } else {
            let width = picture.width;
            let height = picture.height;
            // An owned buffer becomes `Bytes` without a copy; a shared one is a
            // reference count (ADR-0218 decision 1).
            let (layout, color, bytes) = match picture.into_data() {
                PictureData::System {
                    layout,
                    color,
                    bytes,
                } => (layout, color, bytes::Bytes::from(bytes)),
                PictureData::Shared {
                    layout,
                    color,
                    bytes,
                } => (layout, color, bytes),
                _ => return Err(()),
            };
            let len = bytes.len();
            self.last_picture_bytes = Some(len);
            let fill = fill_count(len);
            let queued = job.progress.queued_frames.load(Ordering::Relaxed) as usize;
            let queued_bytes = job.progress.queued_bytes.load(Ordering::Relaxed) as usize;
            if queued >= fill || queued_bytes.saturating_add(len) > MAX_FRAME_BYTES {
                job.shared
                    .stats
                    .worker_dropped_pictures
                    .fetch_add(1, Ordering::Relaxed);
                return Ok(());
            }
            let mark = bytes.first().copied().unwrap_or(0);
            let frame = if layout == PictureLayout::Rgba8 {
                let Ok(frame) = rgba_owned(width, height, bytes, start_master) else {
                    return Err(());
                };
                frame
            } else {
                let Ok(frame) = system_frame(layout, color, start_master) else {
                    return Err(());
                };
                frame
            };
            (frame, None, mark, len, fill)
        };
        if job.progress.queued_frames.load(Ordering::Relaxed) as usize >= fill {
            job.shared
                .stats
                .worker_dropped_pictures
                .fetch_add(1, Ordering::Relaxed);
            return Ok(());
        }
        let item = Pending {
            frame: Some(frame),
            native,
            generation: self.generation,
            start: start_master,
            media: start,
            index,
            mark,
            bytes,
        };
        match self.pictures_tx.push(item) {
            Ok(()) => {
                job.progress.queued_frames.fetch_add(1, Ordering::Relaxed);
                job.progress
                    .queued_bytes
                    .fetch_add(bytes as u64, Ordering::Relaxed);
                job.progress.enqueued.fetch_add(1, Ordering::Release);
                job.shared.stats.uploaded.fetch_add(1, Ordering::Relaxed);
                job.shared
                    .queued_generation
                    .store(self.generation.wrapping_add(1), Ordering::Release);
            }
            Err(_) => {
                job.shared
                    .stats
                    .worker_dropped_pictures
                    .fetch_add(1, Ordering::Relaxed);
            }
        }
        Ok(())
    }

    /// Master time of the sound frame the stream reaches next, in nanoseconds.
    fn sound_next_master(&self) -> i128 {
        self.base() + self.sound.frame_time(self.sound.end_frame())
    }

    fn next_sound(&mut self, now: Timestamp) -> Result<(), DecodeError> {
        let job = self.job;
        let rate = i128::from(job.config.format.sample_rate.hz());
        let too_old = now.as_nanos() as i128 - job.config.latency.as_nanos() as i128;
        for _ in 0..CATCH_UP_CHUNKS {
            let next = match self.primed_sound.take() {
                Some(sample) => Some(sample),
                None => self.decoder.next_sound()?,
            };
            let Some(sample) = next else {
                self.sound.done = true;
                return Ok(());
            };
            let pcm = &sample.pcm;
            let src_rate = pcm.sample_rate.max(1);
            let src_frames = pcm.samples.len() / usize::from(pcm.channels.max(1));
            let length = Duration::from_nanos(
                (src_frames as u64).saturating_mul(1_000_000_000) / u64::from(src_rate),
            );
            let media = sample.pts.unwrap_or(self.sound.next_media);
            let range_end = job.shared.range_end();
            if let Some(end) = range_end.filter(|end| media >= *end) {
                // Sound at or after the range end ends the pass, cut at its sample.
                self.sound.pass_end = self.sound.pass_end.max(end);
                self.sound
                    .flush(self.sound.frame_of(self.offset + end, rate));
                return Ok(());
            }
            self.sound.next_media = media.saturating_add(length);
            self.sound.pass_end = self.sound.pass_end.max(self.sound.next_media);
            // A sound node attached late skips what the graph can no longer play.
            if self.master(media.saturating_add(length)) < too_old {
                self.sound
                    .skip_to(self.sound.frame_of(self.offset + media + length, rate));
                continue;
            }
            let stated = self.sound.frame_of(self.offset + media, rate);
            self.sound.append(
                &sample,
                stated,
                job.config.format.sample_rate.hz(),
                job.config.format.channels.channels(),
            );
            if let Some(end) = range_end.filter(|end| self.sound.next_media >= *end) {
                // No sample past the range end is cut into a block.
                self.sound
                    .flush(self.sound.frame_of(self.offset + end, rate));
            }
            return Ok(());
        }
        Ok(())
    }

    /// Ends the pass's sound: flushes the converter and pads with silence to the end
    /// of the range, then cuts every block that is complete.
    fn finish_sound(&mut self, now: Timestamp) {
        let rate = i128::from(self.job.config.format.sample_rate.hz());
        let end = self.sound.frame_of(self.offset + self.pass_end(), rate);
        self.sound.flush(end);
        self.cut_blocks(now, !self.job.loop_flag.load(Ordering::Acquire));
    }

    /// Cuts complete blocks on the grid and pushes them. With `last`, a final partial
    /// block is padded. Returns whether anything was cut or dropped.
    fn cut_blocks(&mut self, now: Timestamp, last: bool) -> bool {
        let job = self.job;
        let config = &job.config;
        let stats = &job.shared.stats;
        let base = self.base();
        let late_before = now.as_nanos() as i128
            - config.latency.as_nanos() as i128
            - config.period().as_nanos() as i128;
        let Some(grid) = job.shared.grid() else {
            // No block time yet: keep only what a block could still use.
            let keep = self.sound.frame_at(late_before - base);
            self.sound.drop_before(keep);
            return false;
        };
        let mut busy = false;
        let horizon = now.as_nanos() as i128 + LEAD.as_nanos() as i128;
        loop {
            let Some((stamp, first)) = self.sound.next_block(grid, base) else {
                return busy;
            };
            let frames = config.block_frames as i64;
            if !last && self.sound.end_frame() < first + frames {
                return busy;
            }
            if last && self.sound.end_frame() <= first {
                return busy;
            }
            if stamp > horizon {
                return busy;
            }
            busy = true;
            if stamp < late_before {
                stats.worker_dropped_blocks.fetch_add(1, Ordering::Relaxed);
                self.sound.consume_block(first, frames);
                continue;
            }
            let Some(mut buffer) = self.sound.buffer() else {
                stats.worker_dropped_blocks.fetch_add(1, Ordering::Relaxed);
                self.sound.consume_block(first, frames);
                continue;
            };
            self.sound.copy_block(first, frames, &mut buffer);
            self.sound.consume_block(first, frames);
            let block = SoundBlock {
                stamp: to_timestamp(stamp),
                epoch: job.epoch,
                generation: self.generation,
                samples: buffer,
                channels: self.sound.channels,
            };
            let Some(inlet) = self.sound.inlet.as_mut() else {
                stats.worker_dropped_blocks.fetch_add(1, Ordering::Relaxed);
                continue;
            };
            match inlet.blocks.push(block) {
                Ok(()) => {
                    if job.shared.sound_from.load(Ordering::Relaxed) == 0 {
                        job.shared
                            .sound_gen
                            .store(self.generation, Ordering::Release);
                        job.shared.sound_from.store(
                            u64::try_from(stamp.max(0)).unwrap_or(0).saturating_add(1),
                            Ordering::Release,
                        );
                    }
                }
                Err(rtrb::PushError::Full(block)) => {
                    stats.worker_dropped_blocks.fetch_add(1, Ordering::Relaxed);
                    self.sound.spares.push(block.samples);
                }
            }
        }
    }
}

/// The picture stream: timestamps, the fallback for a missing one, and the pass end.
struct PictureStream {
    cursor: Duration,
    /// Media time the next picture is expected at.
    next: Duration,
    known: Option<Duration>,
    pass_end: Duration,
    done: bool,
    /// Pictures stamped in this pass.
    count: u32,
    /// A picture read past the cursor while looking back for the one that covers it:
    /// the next one [`Self::pull`] gives.
    pending: Option<PictureSample>,
}

impl PictureStream {
    fn new(cursor: Duration) -> Self {
        Self {
            cursor,
            next: cursor,
            known: None,
            pass_end: cursor,
            done: false,
            count: 0,
            pending: None,
        }
    }

    /// The next loop pass, from the range start.
    fn restart(&mut self, start: Duration) {
        self.cursor = start;
        self.next = start;
        self.pass_end = start;
        self.done = false;
        self.count = 0;
        self.pending = None;
    }

    /// The first picture that ends after the cursor (an adapter may seek to the
    /// keyframe before it), checked against the size limits.
    fn first(
        &mut self,
        decoder: &mut dyn MediaDecoder,
        end: Option<Duration>,
    ) -> Result<PictureSample, MediaNodeError> {
        let sample = match self.first_of_pass(decoder, end) {
            Ok(Some(sample)) => sample,
            Ok(None) => return Err(MediaNodeError::Invalid(super::picture::NEEDS_PICTURE)),
            Err(error) => return Err(MediaNodeError::Failed(error.to_string())),
        };
        let picture = &sample.picture;
        if let Some(why) = refuse_picture(picture.width, picture.height, picture.system_bytes()) {
            return Err(MediaNodeError::Invalid(why.expected()));
        }
        if sample.pts.is_none() && sample.frame_duration.is_none() {
            return Err(MediaNodeError::Failed(DecodeError::NoTimestamp.to_string()));
        }
        Ok(sample)
    }

    /// The first picture of a pass. An adapter may give the first picture at or after
    /// the cursor instead of the one that covers it (the port contract): when that
    /// one starts at or after the range end, or there is none (a cursor in the last
    /// picture), the worker seeks back in growing steps for the last picture at or
    /// before the cursor, so the range shows a picture of its own (ADR-0108 decision
    /// 11).
    fn first_of_pass(
        &mut self,
        decoder: &mut dyn MediaDecoder,
        end: Option<Duration>,
    ) -> Result<Option<PictureSample>, DecodeError> {
        let cursor = self.cursor;
        let sample = self.pull(decoder)?;
        let outside = match &sample {
            None => true,
            Some(sample) => {
                let start = sample.pts.unwrap_or(self.next);
                start > cursor && end.is_some_and(|end| start >= end)
            }
        };
        if !outside || cursor.is_zero() {
            return Ok(sample);
        }
        drop(sample);
        let mut step = LOOK_BACK;
        loop {
            let from = cursor.saturating_sub(step);
            decoder.seek(from)?;
            self.pending = None;
            let mut last = None;
            while let Some(sample) = decoder.next_picture()? {
                if sample.pts.is_some_and(|start| start > cursor) {
                    self.pending = Some(sample);
                    break;
                }
                last = Some(sample);
            }
            if last.is_some() {
                return Ok(last);
            }
            if from.is_zero() {
                return Ok(self.pending.take());
            }
            step = step.saturating_mul(2);
        }
    }

    fn pull(
        &mut self,
        decoder: &mut dyn MediaDecoder,
    ) -> Result<Option<PictureSample>, DecodeError> {
        loop {
            let next = match self.pending.take() {
                Some(sample) => Some(sample),
                None => decoder.next_picture()?,
            };
            let Some(sample) = next else {
                return Ok(None);
            };
            let start = sample.pts.unwrap_or(self.next);
            let duration = sample.frame_duration.or(self.known);
            let ends_after_cursor = duration.map_or(start >= self.cursor, |d| {
                start.saturating_add(d) > self.cursor
            });
            if ends_after_cursor {
                return Ok(Some(sample));
            }
            self.known = duration;
            self.next = duration.map_or(start, |d| start.saturating_add(d));
        }
    }

    /// Media start and end of `sample`; `None` when neither a timestamp nor a duration
    /// is known.
    fn stamp(&mut self, sample: &PictureSample) -> Option<(Duration, Duration)> {
        let start = sample.pts.unwrap_or(self.next);
        let duration = sample.frame_duration.or(self.known)?;
        self.known = Some(duration);
        let end = start.saturating_add(duration);
        self.next = end;
        self.pass_end = self.pass_end.max(end);
        self.count = self.count.saturating_add(1);
        Some((start, end))
    }
}

/// The sound stream on the graph's sample grid: converted frames waiting to be cut
/// into blocks, indexed in graph-rate frames from the run's base time.
struct SoundStream {
    rate: u32,
    channels: usize,
    block_frames: usize,
    converter: Option<Converter>,
    /// Graph-rate frames from `head`, one plane per channel (channel-major).
    fifo: Vec<Vec<f32>>,
    head: i64,
    /// Media time of the next source chunk when it states none.
    next_media: Duration,
    /// The next block: index on the grid, from the grid's reference stamp.
    block: Option<i64>,
    /// Frames still to cut from the front of the converter's next output.
    skip: u64,
    resync: bool,
    done: bool,
    /// Media end of the sound decoded in this pass.
    pass_end: Duration,
    inlet: Option<SoundInlet>,
    spares: Vec<Box<[f32]>>,
    scratch: Vec<f32>,
}

impl SoundStream {
    fn new(config: &AudioGraphConfig, cursor: Duration) -> Self {
        let rate = config.format.sample_rate.hz();
        let channels = config.format.channels.channels().max(1);
        let mut stream = Self {
            rate,
            channels,
            block_frames: config.block_frames as usize,
            converter: None,
            fifo: vec![Vec::new(); channels],
            head: 0,
            next_media: cursor,
            block: None,
            skip: 0,
            resync: true,
            done: false,
            pass_end: Duration::ZERO,
            inlet: None,
            spares: Vec::new(),
            scratch: Vec::new(),
        };
        stream.head = stream.frame_of(cursor, i128::from(rate));
        stream
    }

    /// Starts again at media time `position` after a seek: nothing buffered, the
    /// inlet and the spare buffers kept.
    fn reset(&mut self, config: &AudioGraphConfig, position: Duration) {
        self.converter = None;
        self.clear_frames();
        self.head = self.frame_of(position, i128::from(config.format.sample_rate.hz()));
        self.next_media = position;
        self.block = None;
        self.skip = 0;
        self.resync = true;
        self.done = false;
        self.pass_end = Duration::ZERO;
    }

    /// The next loop pass, from the range start: the frames keep flowing on.
    fn restart(&mut self, start: Duration) {
        self.converter = None;
        self.next_media = start;
        self.skip = 0;
        self.resync = true;
        self.done = false;
        self.pass_end = Duration::ZERO;
    }

    /// Buffers for the blocks in flight: one per ring slot plus one.
    fn fill_spares(&mut self, config: &AudioGraphConfig) {
        let want = super::sound::MediaSoundNode::ring_slots(config) + 1;
        let width = self.channels * self.block_frames;
        while self.spares.len() < want {
            self.spares.push(vec![0.0; width].into_boxed_slice());
        }
    }

    fn buffer(&mut self) -> Option<Box<[f32]>> {
        if let Some(inlet) = self.inlet.as_mut() {
            while let Ok(buffer) = inlet.returns.pop() {
                self.spares.push(buffer);
            }
        }
        self.spares.pop()
    }

    fn frame_of(&self, media: Duration, rate: i128) -> i64 {
        let n = media.as_nanos() as i128 * rate;
        i64::try_from((n + 500_000_000) / 1_000_000_000).unwrap_or(i64::MAX)
    }

    /// The frame at `nanos` after the base time, rounded down.
    fn frame_at(&self, nanos: i128) -> i64 {
        i64::try_from((nanos * i128::from(self.rate)).div_euclid(1_000_000_000)).unwrap_or(0)
    }

    /// Nanoseconds after the base time of frame `frame`.
    fn frame_time(&self, frame: i64) -> i128 {
        i128::from(frame) * 1_000_000_000 / i128::from(self.rate.max(1))
    }

    fn end_frame(&self) -> i64 {
        self.head + self.buffered_frames() as i64
    }

    /// Full frames buffered: the shortest plane. A partial trailing frame sits on the
    /// earlier channels only, the same as a leftover in an interleaved buffer.
    fn buffered_frames(&self) -> usize {
        self.fifo.iter().map(Vec::len).min().unwrap_or(0)
    }

    fn clear_frames(&mut self) {
        for plane in &mut self.fifo {
            plane.clear();
        }
    }

    /// Appends `frames` of silence to every plane.
    fn push_silence(&mut self, frames: usize) {
        if frames == 0 {
            return;
        }
        for plane in &mut self.fifo {
            plane.resize(plane.len().saturating_add(frames), 0.0);
        }
    }

    fn drop_before(&mut self, frame: i64) {
        let buffered = self.buffered_frames() as i64;
        let n = frame.saturating_sub(self.head).clamp(0, buffered);
        let drop = usize::try_from(n).unwrap_or(0);
        for plane in &mut self.fifo {
            let n = drop.min(plane.len());
            plane.drain(..n);
        }
        self.head += n;
    }

    fn skip_to(&mut self, frame: i64) {
        if frame > self.end_frame() {
            self.clear_frames();
            self.head = frame;
            self.converter = None;
            self.resync = true;
            self.block = None;
        }
    }

    /// Appends one decoded chunk whose first frame is stated at `stated`.
    fn append(
        &mut self,
        sample: &rbs_media_decode::SoundSample,
        stated: i64,
        rate: u32,
        channels: usize,
    ) {
        let pcm = &sample.pcm;
        let end = self.end_frame();
        let tolerance = (SOUND_RESYNC.as_nanos() as i64 * i64::from(rate)) / 1_000_000_000;
        let restart = self.resync
            || self
                .converter
                .as_ref()
                .is_none_or(|c| c.src_rate() != pcm.sample_rate)
            || (stated - end).abs() > tolerance;
        if restart {
            let mut out = std::mem::take(&mut self.scratch);
            out.clear();
            if let Some(converter) = self.converter.as_mut() {
                converter.finish(&mut out);
            }
            self.extend(&out);
            self.scratch = out;
            let end = self.end_frame();
            if stated > end {
                let frames = usize::try_from(stated.saturating_sub(end)).unwrap_or(usize::MAX);
                self.push_silence(frames);
            }
            self.skip = u64::try_from(self.end_frame() - stated).unwrap_or(0);
            self.converter = Some(Converter::new(pcm.sample_rate, rate, channels));
            self.resync = false;
        }
        let mut out = std::mem::take(&mut self.scratch);
        out.clear();
        if let Some(converter) = self.converter.as_mut() {
            converter.push(&pcm.samples, pcm.channels, &mut out);
        }
        self.extend(&out);
        self.scratch = out;
    }

    /// Appends converted frames, minus any still to skip.
    ///
    /// `out` is interleaved. Each channel is appended to its own plane, including a
    /// trailing partial frame on the earlier channels.
    fn extend(&mut self, out: &[f32]) {
        let channels = self.channels;
        if channels == 0 {
            return;
        }
        let frames = (out.len() / channels) as u64;
        let skip = self.skip.min(frames);
        self.skip -= skip;
        let start = usize::try_from(skip)
            .unwrap_or(usize::MAX)
            .saturating_mul(channels);
        if start >= out.len() {
            return;
        }
        let rest = &out[start..];
        let full = rest.len() / channels;
        for (c, plane) in self.fifo.iter_mut().enumerate().take(channels) {
            plane.reserve(full);
            for frame in 0..full {
                plane.push(rest[frame * channels + c]);
            }
        }
        for (c, sample) in rest[full * channels..].iter().enumerate() {
            if let Some(plane) = self.fifo.get_mut(c) {
                plane.push(*sample);
            }
        }
    }

    /// Flushes the converter and pads or cuts to `end`.
    fn flush(&mut self, end: i64) {
        let mut out = std::mem::take(&mut self.scratch);
        out.clear();
        if let Some(converter) = self.converter.as_mut() {
            converter.finish(&mut out);
        }
        self.extend(&out);
        self.scratch = out;
        self.converter = None;
        let have = self.end_frame();
        if have < end {
            let frames = usize::try_from(end.saturating_sub(have)).unwrap_or(usize::MAX);
            self.push_silence(frames);
        } else if have > end {
            let keep = usize::try_from(end.saturating_sub(self.head).max(0)).unwrap_or(usize::MAX);
            for plane in &mut self.fifo {
                plane.truncate(keep);
            }
        }
        self.done = true;
    }

    /// The stamp (nanoseconds) and first frame of the next block on the grid whose
    /// reference block time is `grid`.
    fn next_block(&mut self, grid: Timestamp, base: i128) -> Option<(i128, i64)> {
        let period_num = i128::from(self.block_frames as u64) * 1_000_000_000;
        let rate = i128::from(self.rate.max(1));
        let stamp_of = |j: i64| grid.as_nanos() as i128 + i128::from(j) * period_num / rate;
        let j = match self.block {
            Some(j) => j,
            None => {
                // The block that holds the stream's first frame.
                let head_time = base + self.frame_time(self.head) - grid.as_nanos() as i128;
                let j = i64::try_from((head_time * rate).div_euclid(period_num)).ok()?;
                self.block = Some(j);
                j
            }
        };
        let stamp = stamp_of(j);
        let first = self.frame_at(stamp - base);
        Some((stamp, first))
    }

    /// Writes one block as channel-major planes of `frames` samples.
    ///
    /// Each plane is one `copy_from_slice` of the frames this stream has. A block that
    /// starts before `head`, or runs past the buffered frames, fills that part with
    /// silence. The buffer is not shared with the stream.
    fn copy_block(&self, first: i64, frames: i64, buffer: &mut [f32]) {
        let frames = usize::try_from(frames.max(0)).unwrap_or(0);
        let at = first.saturating_sub(self.head);
        for c in 0..self.channels {
            let start = c.saturating_mul(frames);
            if start >= buffer.len() {
                break;
            }
            let end = start.saturating_add(frames).min(buffer.len());
            let src = self.fifo.get(c).map(Vec::as_slice).unwrap_or(&[]);
            write_plane(&mut buffer[start..end], src, at);
        }
        let covered = self.channels.saturating_mul(frames).min(buffer.len());
        buffer[covered..].fill(0.0);
    }

    fn consume_block(&mut self, first: i64, frames: i64) {
        self.drop_before(first + frames);
        if let Some(j) = self.block.as_mut() {
            *j += 1;
        }
    }
}

/// Writes one channel plane. `at` is the index in `src` of `dest[0]` (negative when
/// the block starts before the buffered frames). The overlap is one `copy_from_slice`;
/// the rest of `dest` is silence.
fn write_plane(dest: &mut [f32], src: &[f32], at: i64) {
    let Ok(dest_len) = i64::try_from(dest.len()) else {
        dest.fill(0.0);
        return;
    };
    let src_len = i64::try_from(src.len()).unwrap_or(i64::MAX);
    let from = if at < 0 {
        at.saturating_neg().min(dest_len)
    } else {
        0
    };
    let to = src_len.saturating_sub(at).clamp(from, dest_len);
    let from_u = usize::try_from(from).unwrap_or(0);
    let to_u = usize::try_from(to).unwrap_or(dest.len()).min(dest.len());
    if from_u > 0 {
        dest[..from_u].fill(0.0);
    }
    if to_u < dest.len() {
        dest[to_u..].fill(0.0);
    }
    let src_at = usize::try_from(at.saturating_add(from)).unwrap_or(0);
    let n = to_u
        .saturating_sub(from_u)
        .min(src.len().saturating_sub(src_at))
        .min(dest.len().saturating_sub(from_u));
    if n > 0 {
        dest[from_u..from_u + n].copy_from_slice(&src[src_at..src_at + n]);
    }
}

/// The first step back when a seek gave no picture covering the cursor; it doubles
/// until one is found.
const LOOK_BACK: Duration = Duration::from_millis(100);

/// `position` clamped to just before the stated end of the file, so a range start
/// past the end shows the last picture (ADR-0108 decision 11).
fn clamp_into(position: Duration, duration: Option<Duration>) -> Duration {
    match duration {
        Some(duration) if !duration.is_zero() => {
            position.min(duration.saturating_sub(Duration::from_nanos(1)))
        }
        _ => position,
    }
}

/// Picture slots the worker fills: at most [`PICTURE_SLOTS`] and at most 128 MiB.
fn fill_count(bytes: usize) -> usize {
    (MAX_FRAME_BYTES / bytes.max(1)).clamp(1, PICTURE_SLOTS)
}

fn to_timestamp(nanos: i128) -> Timestamp {
    Timestamp::from_nanos(u64::try_from(nanos.max(0)).unwrap_or(u64::MAX))
}

/// How long a one-time probe watches the clock. A wall clock moves in this
/// window; a `TestClock` does not, because the caller is blocked until the
/// worker reports ready. This is not the per-frame wait.
const CLOCK_PROBE: Duration = Duration::from_millis(1);

/// True when `clock` advances with wall time.
fn clock_tracks_wall(clock: &dyn Clock) -> bool {
    let start = clock.now();
    let wall = Instant::now();
    while wall.elapsed() < CLOCK_PROBE {
        if clock.now() > start {
            return true;
        }
        std::hint::spin_loop();
    }
    clock.now() > start
}

fn system_frame(
    layout: PictureLayout,
    color: SampleColor,
    _timestamp: Timestamp,
) -> Result<VideoFrame, DecodeError> {
    match layout {
        PictureLayout::Nv12 => {
            check_color(map_color(color), 8).map_err(|error| {
                DecodeError::Failed(format!("colour is not decodable: {error}"))
            })?;
            Err(DecodeError::Unsupported(
                "nv12 is checked with check_color; YUV upload on the worker is not wired yet"
                    .to_owned(),
            ))
        }
        PictureLayout::P010 => {
            check_color(map_color(color), 10).map_err(|error| {
                DecodeError::Failed(format!("colour is not decodable: {error}"))
            })?;
            Err(DecodeError::Unsupported(
                "p010 is checked with check_color; YUV upload on the worker is not wired yet"
                    .to_owned(),
            ))
        }
        _ => Err(DecodeError::Unsupported("picture layout".to_owned())),
    }
}

fn map_color(color: SampleColor) -> ColorSpace {
    match color {
        SampleColor::Srgb => ColorSpace::SRGB,
        SampleColor::Bt709Limited => ColorSpace::BT709_LIMITED,
        SampleColor::Bt709Full => ColorSpace::BT709_FULL,
        // A colour this node does not know is refused by `check_color` later.
        _ => ColorSpace::SRGB,
    }
}

fn rgba_owned(
    width: u32,
    height: u32,
    bytes: bytes::Bytes,
    timestamp: Timestamp,
) -> Result<VideoFrame, DecodeError> {
    let format = VideoFormat::new(
        Size::new(width, height),
        PixelFormat::Rgba8,
        ColorSpace::SRGB,
    );
    let stride = (width as usize).saturating_mul(4);
    // The picture's buffer, owned or shared by the adapter: never copied here.
    let planes = [PlaneLayout { offset: 0, stride }];
    let system = SystemFrame::new(format, bytes, &planes)
        .map_err(|error| DecodeError::Failed(format!("picture layout: {error}")))?;
    let frame = VideoFrame::system(timestamp, system, None);
    // A `Bytes` built from a `Vec` gains its shared header on the first clone. Do that
    // here, on the worker, so the picture node's `share` only counts a reference.
    drop(frame.share());
    Ok(frame)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use rbs_audio::AudioGraphConfig;

    use super::{SoundStream, clock_tracks_wall, rgba_owned};

    /// ADR-0218 decision 1: a shared picture from the adapter (an animation's kept
    /// frame) becomes the frame's payload without a copy.
    #[test]
    fn a_shared_picture_becomes_the_frame_without_a_copy() {
        let pixels = bytes::Bytes::from(vec![9u8; 4 * 4 * 4]);
        let frame = rgba_owned(4, 4, pixels.clone(), rbs_core::time::Timestamp::ZERO)
            .expect("an Rgba8 frame");
        let rbs_core::media::FramePayload::System(system) = frame.payload() else {
            panic!("a system frame");
        };
        assert_eq!(system.data().as_ptr(), pixels.as_ptr());
    }

    #[test]
    fn a_wall_clock_moves_and_a_test_clock_does_not() {
        assert!(clock_tracks_wall(&rbs_core::time::MonotonicClock::new()));
        assert!(!clock_tracks_wall(&rbs_core::time::TestClock::new()));
    }

    #[test]
    fn copy_block_writes_channel_major_planes() {
        let config = AudioGraphConfig::default();
        let mut stream = SoundStream::new(&config, Duration::ZERO);
        stream.extend(&[1.0, -1.0, 2.0, -2.0, 3.0, -3.0, 4.0, -4.0]);

        let mut buffer = vec![7.0; 8];
        stream.copy_block(0, 4, &mut buffer);
        assert_eq!(buffer[..4], [1.0, 2.0, 3.0, 4.0]);
        assert_eq!(buffer[4..], [-1.0, -2.0, -3.0, -4.0]);

        buffer.fill(7.0);
        stream.copy_block(-2, 4, &mut buffer);
        assert_eq!(buffer[..4], [0.0, 0.0, 1.0, 2.0]);
        assert_eq!(buffer[4..], [0.0, 0.0, -1.0, -2.0]);

        buffer = vec![7.0; 12];
        stream.copy_block(0, 6, &mut buffer);
        assert_eq!(buffer[..6], [1.0, 2.0, 3.0, 4.0, 0.0, 0.0]);
        assert_eq!(buffer[6..], [-1.0, -2.0, -3.0, -4.0, 0.0, 0.0]);

        stream.drop_before(1);
        buffer = vec![7.0; 6];
        stream.copy_block(stream.head, 3, &mut buffer);
        assert_eq!(buffer[..3], [2.0, 3.0, 4.0]);
        assert_eq!(buffer[3..], [-2.0, -3.0, -4.0]);
    }
}

/// Scratch trace switch (debug branch only).
fn dbg_on() -> bool {
    crate::media::dbg_enabled()
}

fn dbg_every() -> bool {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    N.fetch_add(1, Ordering::Relaxed) % 40 == 0
}
