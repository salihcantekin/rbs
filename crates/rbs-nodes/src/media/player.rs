//! The playback of one media source, shared by its picture node and sound node
//! (ADR-0106 decision 1, ADR-0108 decision 5).
//!
//! Either node starts playback when it is prepared and the other is not, so a source
//! that is only heard (its sound node reaches a sink, its picture node is not
//! scheduled) still plays. The worker stops when neither node is prepared. The player
//! sits behind a mutex in [`super::Shared`] that only the control path takes: `process`
//! never touches it.
//!
//! A source whose adapters may read the file (every real adapter) opens in the
//! background (ADR-0108 decisions 3 and 7): `start` spawns the worker and returns, the
//! worker probes or opens, seeks and reads the first picture on its own thread, and
//! [`Player::settle`] takes the result on the control path. The control thread never
//! waits on an open, a seek, or a stopping worker of the same source. A source whose
//! adapters all declare `media.open.instant` (the scripted test adapter) opens inline,
//! as before.

use std::panic::AssertUnwindSafe;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, TryRecvError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use rbs_audio::AudioGraphConfig;
use rbs_core::registry::AdapterId;
use rbs_core::time::Clock;
use rbs_core::time::Timestamp;
use rbs_graph::runtime::RestartPolicy;
use rbs_media_decode::MediaDecoderFactory;

use super::Shared;
use super::control::Record;
use super::picture::{MediaNodeError, MediaPhase};
use super::return_edge::Resumed;
use super::worker::{self, Job, Pending, Progress, Ready};

/// The picture rings of one worker run.
pub(crate) struct Rings {
    pub(crate) pictures: rtrb::Consumer<Pending>,
    pub(crate) returns: rtrb::Producer<Pending>,
}

struct Worker {
    join: JoinHandle<()>,
    shutdown: Arc<AtomicBool>,
}

/// A worker that opens the file in the background and has not reported yet.
struct Opening {
    ready: mpsc::Receiver<Result<Ready, MediaNodeError>>,
}

/// Which node uses the player.
#[derive(Clone, Copy)]
pub(crate) enum User {
    Picture,
    Sound,
}

pub(crate) struct Player {
    /// The source's adapter; `None` until the first run's probe chose one
    /// (ADR-0108 decision 3).
    factory: Option<Arc<dyn MediaDecoderFactory>>,
    /// The adapters the probe tries, in the host's order.
    candidates: Vec<Arc<dyn MediaDecoderFactory>>,
    /// Open on the worker thread and return at once ([`Self::settle`] takes the
    /// result). False opens inline: the adapters never read the file.
    background: bool,
    /// The background open in flight.
    opening: Option<Opening>,
    /// Why the last background open failed, until a run opens again or the source
    /// sleeps. The host shows it as the source's failure.
    pub(crate) open_failure: Option<String>,
    /// When a failed background open is tried again (ADR-0024 back-off).
    retry_at: Option<Timestamp>,
    path: std::path::PathBuf,
    clock: Arc<dyn Clock>,
    config: AudioGraphConfig,
    pub(crate) loop_flag: Arc<AtomicBool>,
    pub(crate) restart_when_shown: bool,
    /// `on_return: continue` (ADR-0152 decision 6); `restart_when_shown` is false.
    pub(crate) continues: bool,
    /// Where a `continue` film was when it left air playing.
    pub(crate) anchor: Option<super::return_edge::Anchor>,
    /// The source has been on air since it was created.
    pub(crate) aired: bool,
    pub(crate) phase: MediaPhase,
    worker: Option<Worker>,
    /// Joins a worker that was signalled to stop. The control path does not wait
    /// on it (ADR-0108 decision 7). The next worker waits for it on its own thread
    /// before it opens (inline, the next start waits), so two decoders of this
    /// source are never open together.
    reaper: Option<JoinHandle<()>>,
    pub(crate) ended: Arc<AtomicBool>,
    pub(crate) progress: Arc<Progress>,
    picture_in: bool,
    sound_in: bool,
    pub(crate) queue_allocations: u32,
    /// The source went to sleep from the end hold: it reports `Ended` until a
    /// command or a shown start leaves it.
    pub(crate) ended_stored: bool,
    pub(crate) attempts: u32,
    pub(crate) retry_after: Option<Duration>,
    /// A program or hold scene draws the source (the binder's on-air set, ADR-0107
    /// decision 6). True until the host says otherwise.
    pub(crate) on_air: bool,
    /// Play or Restart was pressed. Until then a file that goes on air stays
    /// stopped on its first picture (owner, 2026-11-20).
    pub(crate) started: bool,
    /// Stopped because only a preview scene draws the source: it plays when a program
    /// or hold scene draws it (ADR-0108 decision 10). Kept across Standby.
    pub(crate) cued: bool,
    /// The pause release let the worker and the decoder go while the source stays
    /// paused or cued; the next command that needs a picture starts a worker again.
    pub(crate) released: bool,
    /// How long a source stays paused or cued before the pause release
    /// (`pause_release_s`).
    pub(crate) pause_release: Duration,
    /// When the current worker started: the release timer counts from the later of
    /// this and the newest record's instant, so a source that wakes paused or cued
    /// keeps its worker for the full time.
    pub(crate) started_at: rbs_core::time::Timestamp,
    /// Armed as the stinger (ADR-0140 decision 4): the saved `loop` and
    /// return edge, given back when the transition ends.
    pub(crate) armed: Option<(bool, super::return_edge::ReturnEdge)>,
}

/// The default of the `pause_release_s` app setting (ADR-0108 decision 10).
pub const PAUSE_RELEASE: Duration = Duration::from_secs(30);

impl Player {
    /// A player for a source whose adapter is known.
    pub(crate) fn new(
        factory: Arc<dyn MediaDecoderFactory>,
        path: std::path::PathBuf,
        loop_playback: bool,
        restart_when_shown: bool,
        clock: Arc<dyn Clock>,
        config: AudioGraphConfig,
    ) -> Self {
        let candidates = vec![Arc::clone(&factory)];
        Self::build(
            Some(factory),
            candidates,
            path,
            loop_playback,
            restart_when_shown,
            clock,
            config,
        )
    }

    /// A player whose first run probes `candidates` in order (ADR-0108 decision 3).
    /// It opens in the background.
    pub(crate) fn probing(
        candidates: Vec<Arc<dyn MediaDecoderFactory>>,
        path: std::path::PathBuf,
        loop_playback: bool,
        restart_when_shown: bool,
        clock: Arc<dyn Clock>,
        config: AudioGraphConfig,
    ) -> Self {
        let mut player = Self::build(
            None,
            candidates,
            path,
            loop_playback,
            restart_when_shown,
            clock,
            config,
        );
        player.background = true;
        player
    }

    fn build(
        factory: Option<Arc<dyn MediaDecoderFactory>>,
        candidates: Vec<Arc<dyn MediaDecoderFactory>>,
        path: std::path::PathBuf,
        loop_playback: bool,
        restart_when_shown: bool,
        clock: Arc<dyn Clock>,
        config: AudioGraphConfig,
    ) -> Self {
        Self {
            factory,
            candidates,
            background: false,
            opening: None,
            open_failure: None,
            retry_at: None,
            path,
            clock,
            config,
            loop_flag: Arc::new(AtomicBool::new(loop_playback)),
            restart_when_shown,
            continues: false,
            anchor: None,
            aired: false,
            phase: MediaPhase::Standby,
            worker: None,
            reaper: None,
            ended: Arc::new(AtomicBool::new(false)),
            progress: Arc::new(Progress::default()),
            picture_in: false,
            sound_in: false,
            queue_allocations: 0,
            ended_stored: false,
            attempts: 0,
            retry_after: None,
            on_air: true,
            started: true,
            cued: false,
            released: false,
            pause_release: PAUSE_RELEASE,
            started_at: rbs_core::time::Timestamp::ZERO,
            armed: None,
        }
    }

    pub(crate) fn clock(&self) -> &Arc<dyn Clock> {
        &self.clock
    }

    /// Opens in the background from the next start on.
    pub(crate) fn set_background(&mut self, on: bool) {
        self.background = on;
    }

    /// A background open is in flight.
    pub(crate) fn is_opening(&self) -> bool {
        self.opening.is_some()
    }

    /// The source's adapter, once known.
    pub(crate) fn adapter(&self) -> Option<AdapterId> {
        self.factory.as_ref().map(|factory| factory.id())
    }

    /// Marks `user` as prepared. Starts a worker from Standby; a held player stays
    /// held (the end of the file is silent until the picture node wakes it again).
    pub(crate) fn acquire(
        &mut self,
        user: User,
        shared: &Arc<Shared>,
    ) -> Result<(), MediaNodeError> {
        match user {
            User::Picture => self.picture_in = true,
            User::Sound => self.sound_in = true,
        }
        if super::dbg_enabled() && shared.sound_only { super::dbg_log(format!("P@{:p} acquire phase={:?}", Arc::as_ptr(shared), self.phase)); }
        if self.phase == MediaPhase::Standby {
            self.start_shown(shared)
        } else if self.released && matches!(user, User::Picture) {
            // A picture node that wakes after the pause release needs the picture at
            // the cursor: one is decoded, then the release timer runs again.
            self.start(shared)
        } else {
            Ok(())
        }
    }

    /// Starts a worker because the source is shown, following the transition table
    /// of ADR-0108 decision 10. Shown only in a preview scene, a source with no
    /// stored pause or end is cued at the range start (or at the stored cursor with
    /// `restart_when_shown` false) and a stored pause or end stays. On air,
    /// `restart_when_shown` moves the cursor to the start and makes a stored pause or
    /// end play; without it a stored pause or end stays and a cued source plays.
    pub(crate) fn start_shown(&mut self, shared: &Arc<Shared>) -> Result<(), MediaNodeError> {
        let newest = shared.controls.newest();
        // A take of a cued file still starts. A file that was never started and
        // was not waiting in preview stays on its first picture.
        if self.on_air && !self.started && !self.cued {
            // Added to a scene: show the first picture and wait for Play.
            if self.restart_when_shown {
                shared.move_cursor(shared.range_start());
            }
            if !newest.paused {
                self.write_now(shared, true);
            }
            return self.start(shared);
        }
        if !self.on_air {
            let stored = self.ended_stored || (newest.paused && !self.cued);
            if !stored {
                self.cued = true;
                if self.restart_when_shown {
                    shared.move_cursor(shared.range_start());
                }
            }
            if !newest.paused {
                self.write_now(shared, true);
            }
            return self.start(shared);
        }
        let was_cued = std::mem::replace(&mut self.cued, false);
        if let Some(resumed) = self.continue_at(shared, self.clock.now()) {
            // `continue`: where it would be had it kept playing (ADR-0152 decision 6).
            let (position, ended) = match resumed {
                Resumed::At(position) => (position, false),
                Resumed::Ended(position) => (position, true),
            };
            self.ended_stored = ended;
            shared.move_cursor(position);
            if newest.paused != ended {
                self.write_now(shared, ended);
            }
        } else if self.restart_when_shown {
            self.ended_stored = false;
            shared.move_cursor(shared.range_start());
            if newest.paused {
                self.write_now(shared, false);
            }
        } else if self.ended_stored {
            // A stored end stays ended (the table): the last picture is shown, paused.
            if !newest.paused {
                self.write_now(shared, true);
            }
        } else if was_cued && newest.paused {
            self.write_now(shared, false);
        }
        self.start(shared)
    }

    /// Writes a record that applies from now: the worker that starts next follows it.
    fn write_now(&self, shared: &Shared, paused: bool) {
        let newest = shared.controls.newest();
        shared.controls.write(Record {
            generation: newest.generation.wrapping_add(1),
            instant: self.clock.now(),
            paused,
            position: None,
        });
    }

    /// True while a node is prepared.
    pub(crate) fn in_use(&self) -> bool {
        self.picture_in || self.sound_in
    }

    /// Wakes a parked worker so it reads a new control record at once.
    pub(crate) fn unpark(&self) {
        if let Some(worker) = &self.worker {
            worker.join.thread().unpark();
        }
    }

    /// Marks `user` as released. With neither node prepared, stops the worker and
    /// frees the decoder and the rings.
    pub(crate) fn release(&mut self, user: User, shared: &Shared) {
        if super::dbg_enabled() && shared.sound_only { super::dbg_log(format!("P@{:p} release {:?}", shared as *const Shared, matches!(user, User::Sound))); }
        match user {
            User::Picture => self.picture_in = false,
            User::Sound => self.sound_in = false,
        }
        if !self.picture_in && !self.sound_in {
            self.stop(shared);
        }
    }

    /// Starts a worker that opens the file (probing the candidates while the
    /// adapter is not known), seeks to the cursor, and follows the newest control
    /// record (paused or playing). Control thread only. In the background it returns
    /// at once and [`Self::settle`] takes the result; inline it blocks until the
    /// worker holds its first picture.
    pub(crate) fn start(&mut self, shared: &Arc<Shared>) -> Result<(), MediaNodeError> {
        // The previous decoder must be gone before this one opens: it still writes
        // the cursor and the worker-thread slot until it returns. In the background
        // the new worker waits for it on its own thread (ADR-0108 decision 7).
        self.detach_worker();
        let previous = if self.background {
            self.reaper.take()
        } else {
            self.wait_reaped();
            None
        };
        let was_released = std::mem::replace(&mut self.released, false);
        if super::dbg_enabled() && shared.sound_only { super::dbg_log(format!("P@{:p} start background={} released={was_released} phase={:?} newest={:?}", Arc::as_ptr(shared), self.background, self.phase, (shared.controls.newest().generation, shared.controls.newest().paused))); }
        shared.offer_rings(None);
        self.phase = MediaPhase::Standby;
        self.ended = Arc::new(AtomicBool::new(false));
        self.progress = Arc::new(Progress::default());
        // A new epoch: sound blocks a previous worker left in the ring are skipped.
        let epoch = shared.epoch.fetch_add(1, Ordering::AcqRel).wrapping_add(1);

        let shutdown = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        let (factories, probing) = match &self.factory {
            Some(factory) => (vec![Arc::clone(factory)], false),
            None => (self.candidates.clone(), true),
        };
        // Read here, not by the worker: a previous worker still stopping writes the
        // shared cursor until it returns.
        let cursor = shared.cursor();
        let command = shared.controls.newest();
        let job = Job {
            factories,
            probing,
            cursor,
            command,
            path: self.path.clone(),
            clock: Arc::clone(&self.clock),
            config: self.config,
            loop_flag: Arc::clone(&self.loop_flag),
            shutdown: Arc::clone(&shutdown),
            shared: Arc::clone(shared),
            epoch,
            progress: Arc::clone(&self.progress),
            ready: tx,
        };
        let ended = Arc::clone(&self.ended);
        let progress = Arc::clone(&self.progress);
        let join = thread::Builder::new()
            .name("rbs-media".into())
            .spawn(move || {
                if let Some(previous) = previous {
                    let _ = previous.join();
                }
                if std::panic::catch_unwind(AssertUnwindSafe(|| worker::run(job))).is_err() {
                    progress.failed.store(true, Ordering::Release);
                }
                ended.store(true, Ordering::Release);
            })
            .map_err(|error| MediaNodeError::Failed(error.to_string()))?;

        if self.background {
            // Playing from the nodes' view: the picture node keeps its last picture
            // and takes the rings when `settle` offers them.
            self.worker = Some(Worker { join, shutdown });
            self.opening = Some(Opening { ready: rx });
            self.phase = MediaPhase::Playing;
            self.started_at = self.clock.now();
            return Ok(());
        }

        let ready = rx.recv().unwrap_or(Err(MediaNodeError::Failed(
            "media worker stopped before it queued a picture".into(),
        )));
        match ready {
            Ok(ready) => {
                self.worker = Some(Worker { join, shutdown });
                self.opened(shared, ready);
                Ok(())
            }
            Err(error) => {
                shutdown.store(true, Ordering::Release);
                join.thread().unpark();
                let _ = join.join();
                if was_released {
                    // The file could not be opened again after the pause release (it
                    // moved, its drive left): the nodes stay prepared and keep the last
                    // picture, the source reports `Unavailable`, and the next command
                    // tries again. The picture node's `service` holds the picture and
                    // counts the attempt.
                    self.progress.failed.store(true, Ordering::Release);
                    self.released = true;
                    self.phase = MediaPhase::Playing;
                } else {
                    self.phase = MediaPhase::Standby;
                }
                Err(error)
            }
        }
    }

    /// A worker holds its first picture: its rings go to the picture node, and a
    /// probe's choice is kept until `path` or `adapter` replaces the source.
    fn opened(&mut self, shared: &Shared, ready: Ready) {
        if self.factory.is_none()
            && let Some(chosen) = ready.chosen
            && let Some(factory) = self.candidates.get(chosen).cloned()
        {
            // The candidates after it, tried in order when it cannot keep the file's
            // alpha as the stinger (ADR-0140 decision 2).
            let after: Vec<_> = self.candidates.iter().skip(chosen + 1).cloned().collect();
            if let Ok(mut alternates) = shared.alpha_alternates.lock()
                && alternates.is_empty()
            {
                *alternates = after;
            }
            self.factory = Some(factory);
        }
        if shared.sound_only {
            // No picture node takes rings (ADR-0277 decision 4): none are offered, so
            // the pause release is not held back waiting for a hand-off.
            drop(ready);
        } else {
            shared.offer_rings(Some((
                Rings {
                    pictures: ready.pictures,
                    returns: ready.returns,
                },
                Arc::clone(&self.progress),
            )));
        }
        self.queue_allocations = self.queue_allocations.saturating_add(1);
        self.phase = MediaPhase::Playing;
        self.started_at = self.clock.now();
    }

    /// Takes the result of a background open, without waiting. Control path; called
    /// by the host's service about once per frame and before every command.
    ///
    /// A failed open leaves the nodes prepared with their last picture, reports
    /// `Unavailable` and the reason ([`Self::open_failure`]), and tries again after
    /// the ADR-0024 back-off ([`Self::retry_due`]); a command tries at once.
    pub(crate) fn settle(&mut self, shared: &Arc<Shared>) {
        let Some(opening) = &self.opening else {
            return;
        };
        let ready = match opening.ready.try_recv() {
            Ok(ready) => ready,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err(MediaNodeError::Failed(
                "media worker stopped before it queued a picture".into(),
            )),
        };
        self.opening = None;
        match ready {
            Ok(ready) => {
                self.opened(shared, ready);
                // Opened again: the failure and its back-off are over.
                self.open_failure = None;
                self.retry_at = None;
                self.attempts = 0;
                self.retry_after = None;
            }
            Err(error) => {
                let text = error.to_string();
                rbs_core::warn!(
                    rbs_core::log::Area::Engine,
                    "media file did not open: {text}"
                );
                // The worker has returned or is about to: the reaper joins it.
                self.detach_worker();
                self.ended = Arc::new(AtomicBool::new(false));
                self.progress.failed.store(true, Ordering::Release);
                self.released = true;
                self.phase = MediaPhase::Playing;
                self.open_failure = Some(text);
                self.attempts = self.attempts.saturating_add(1);
                if matches!(error, MediaNodeError::Invalid(_)) {
                    // A refused file (no picture stream, too large) does not change by
                    // itself: no retry until a command or a new `path`.
                    self.retry_after = None;
                    self.retry_at = None;
                } else {
                    let delay = RestartPolicy::default().delay(self.attempts);
                    self.retry_after = Some(delay);
                    self.retry_at = Some(self.clock.now() + delay);
                }
            }
        }
    }

    /// A failed background open is due to be tried again: the back-off passed and a
    /// node is still prepared. Clears the due time.
    pub(crate) fn retry_due(&mut self) -> bool {
        let due = self.opening.is_none()
            && self.released
            && self.in_use()
            && self.retry_at.is_some_and(|at| self.clock.now() >= at);
        if due {
            self.retry_at = None;
        }
        due
    }

    /// Joins the worker after it ended and moves to Hold. A fault counts towards the
    /// back-off.
    pub(crate) fn hold(&mut self, shared: &Shared) {
        if super::dbg_enabled() && shared.sound_only { super::dbg_log(format!("P@{:p} hold", shared as *const Shared)); }
        let failed = self.progress.failed.load(Ordering::Acquire);
        self.join_worker();
        shared.offer_rings(None);
        if failed {
            self.attempts = self.attempts.saturating_add(1);
            self.retry_after = Some(RestartPolicy::default().delay(self.attempts));
        }
        if self.phase == MediaPhase::Playing {
            self.phase = MediaPhase::Hold;
        }
    }

    /// Stops the worker and frees the decoder and the rings.
    pub(crate) fn stop(&mut self, shared: &Shared) {
        if super::dbg_enabled() && shared.sound_only { super::dbg_log(format!("P@{:p} stop phase={:?}", shared as *const Shared, self.phase)); }
        let failed = self.progress.failed.load(Ordering::Acquire);
        let ended = self.phase == MediaPhase::Hold
            || (self.phase == MediaPhase::Playing && self.ended.load(Ordering::Acquire));
        // A source woken from a stored end that never left it keeps it.
        self.ended_stored = (ended || self.ended_stored) && !failed;
        self.released = false;
        self.open_failure = None;
        self.retry_at = None;
        self.join_worker();
        shared.offer_rings(None);
        self.phase = MediaPhase::Standby;
    }

    /// The pause release (ADR-0108 decision 10): joins the worker, which frees the
    /// decoder, the file handle and the worker's buffers, while the state, the cursor
    /// and the picture node's last picture stay. Control path.
    pub(crate) fn release_worker(&mut self, shared: &Shared) {
        // A worker that reached the end of the file goes to the end hold instead. One
        // still opening in the background is abandoned (the next command opens
        // again).
        if self.phase != MediaPhase::Playing
            || self.worker.is_none()
            || self.ended.load(Ordering::Acquire)
        {
            return;
        }
        self.join_worker();
        // The thread marks itself ended when it returns; this run did not end.
        self.ended = Arc::new(AtomicBool::new(false));
        shared.offer_rings(None);
        self.released = true;
    }

    pub(crate) fn worker_joined(&self) -> bool {
        match &self.reaper {
            Some(reaper) => reaper.is_finished(),
            None => self.worker.is_none(),
        }
    }

    /// Signals the worker to stop and hands the join to a reaper thread. Returns
    /// without waiting (ADR-0108 decision 7).
    fn join_worker(&mut self) {
        self.detach_worker();
    }

    fn detach_worker(&mut self) {
        // A background open still in flight is abandoned: its send fails and the
        // worker returns after its open.
        self.opening = None;
        let Some(worker) = self.worker.take() else {
            return;
        };
        worker.shutdown.store(true, Ordering::Release);
        worker.join.thread().unpark();
        let previous = self.reaper.take();
        // A failed spawn drops the closure, which detaches the worker. It still
        // sees the shutdown flag and exits on its own.
        if let Ok(reaper) = thread::Builder::new()
            .name("rbs-media-reaper".into())
            .spawn(move || {
                if let Some(previous) = previous {
                    let _ = previous.join();
                }
                let _ = worker.join.join();
            })
        {
            self.reaper = Some(reaper);
        }
    }

    /// Waits for a reaper handed off earlier. The next start calls this so it
    /// does not open a second decoder while the previous one is still closing.
    fn wait_reaped(&mut self) {
        if let Some(reaper) = self.reaper.take() {
            let _ = reaper.join();
        }
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.join_worker();
    }
}
