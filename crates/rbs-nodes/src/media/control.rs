//! The playback control handle of a media source (ADR-0108 decision 10).
//!
//! The control path writes records (play, pause, seek, restart); the worker and both
//! nodes read them. A record names a generation, the master time from which it
//! applies, a `paused` flag and, for a seek, a position. The last [`RECORDS`] records
//! sit in a fixed array under a sequence counter: a writer makes the counter odd,
//! writes, and makes it even again. A real-time reader never retries: on a torn read
//! it keeps what it read last time.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering, fence};
use std::time::Duration;

use rbs_core::time::Timestamp;

use super::Shared;
use super::picture::{MediaNodeError, MediaPhase};
use super::player::Player;
use super::return_edge::{Resumed, ReturnEdge};

/// Records kept in the handle.
pub const RECORDS: usize = 4;
/// The instant's margin before the picture node has reported a render period.
const DEFAULT_RENDER_PERIOD: Duration = Duration::from_millis(50);

/// The play state the handle publishes (ADR-0108 decision 10).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum PlayState {
    /// Pictures and sound advance with the master clock.
    Playing,
    /// Stopped at the cursor: the picture holds, the sound is silence.
    Paused,
    /// Only a preview scene draws the source: the picture holds, the sound is
    /// silence, and it plays when a program or hold scene draws it.
    Cued,
    /// The end of the file without `loop`: the last picture holds, no worker.
    Ended,
    /// Asleep with no stored pause or end.
    Standby,
    /// A fault stopped playback.
    Unavailable,
}

/// One command as the nodes and the worker see it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Record {
    pub(crate) generation: u32,
    pub(crate) instant: Timestamp,
    pub(crate) paused: bool,
    pub(crate) position: Option<Duration>,
}

/// What a node does with an item of one generation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Verdict {
    /// Its own stamp decides.
    Play,
    /// A later command ended its generation before its stamp: skip and return it.
    Skip,
    /// Its generation is newer than every record read: leave it for a later read.
    Wait,
}

/// A copy of the records a node read, in generation order. Plain data: copying it
/// does not allocate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Records {
    list: [Option<Record>; RECORDS],
}

impl Records {
    const EMPTY: Self = Self {
        list: [None; RECORDS],
    };

    pub(crate) fn get(&self, generation: u32) -> Option<&Record> {
        self.list
            .iter()
            .flatten()
            .find(|r| r.generation == generation)
    }

    pub(crate) fn newest(&self) -> Option<&Record> {
        self.list.iter().flatten().max_by_key(|r| r.generation)
    }

    fn oldest(&self) -> Option<u32> {
        self.list.iter().flatten().map(|r| r.generation).min()
    }

    /// The verdict for an item of `generation` stamped at `stamp`.
    pub(crate) fn verdict(&self, generation: u32, stamp: Timestamp) -> Verdict {
        if self.get(generation).is_some() {
            return match self.get(generation.wrapping_add(1)) {
                Some(next) if stamp >= next.instant => Verdict::Skip,
                _ => Verdict::Play,
            };
        }
        match self.oldest() {
            Some(oldest) if generation < oldest => Verdict::Skip,
            _ => Verdict::Wait,
        }
    }

    /// The record that applies at `t`: the newest one whose instant is at or before
    /// `t`.
    pub(crate) fn at(&self, t: Timestamp) -> Option<&Record> {
        self.list
            .iter()
            .flatten()
            .filter(|r| r.instant <= t)
            .max_by_key(|r| r.generation)
    }
}

struct Slot {
    generation: AtomicU32,
    /// Nanoseconds plus one; 0 is an empty slot.
    instant: AtomicU64,
    paused: AtomicBool,
    /// Nanoseconds plus one; 0 is no position.
    position: AtomicU64,
}

impl Slot {
    fn new() -> Self {
        Self {
            generation: AtomicU32::new(0),
            instant: AtomicU64::new(0),
            paused: AtomicBool::new(false),
            position: AtomicU64::new(0),
        }
    }
}

/// The records of one source, inside [`Shared`]. On cache lines of their own: the
/// worker's and the nodes' frequent writes elsewhere in `Shared` do not evict them
/// from the readers' caches.
#[repr(align(64))]
pub(crate) struct Controls {
    seq: AtomicU64,
    slots: [Slot; RECORDS],
    /// The picture node's last render period, in nanoseconds; 0 before it is known.
    pub(crate) render_period: AtomicU64,
}

impl Controls {
    pub(crate) fn new() -> Self {
        let controls = Self {
            seq: AtomicU64::new(0),
            slots: std::array::from_fn(|_| Slot::new()),
            render_period: AtomicU64::new(0),
        };
        // Generation 0: playing from the start of time.
        controls.write(Record {
            generation: 0,
            instant: Timestamp::ZERO,
            paused: false,
            position: None,
        });
        controls
    }

    /// Writes `record` over the oldest slot. Control path only, one writer at a time
    /// (the player lock).
    pub(crate) fn write(&self, record: Record) {
        let slot = &self.slots[record.generation as usize % RECORDS];
        let seq = self.seq.load(Ordering::Relaxed);
        self.seq.store(seq.wrapping_add(1), Ordering::Relaxed);
        fence(Ordering::Release);
        slot.generation.store(record.generation, Ordering::Relaxed);
        slot.instant.store(
            record.instant.as_nanos().saturating_add(1),
            Ordering::Relaxed,
        );
        slot.paused.store(record.paused, Ordering::Relaxed);
        slot.position.store(
            record.position.map_or(0, |p| {
                u64::try_from(p.as_nanos()).unwrap_or(u64::MAX - 1) + 1
            }),
            Ordering::Relaxed,
        );
        self.seq.store(seq.wrapping_add(2), Ordering::Release);
    }

    /// Reads the records once. `None` on a torn read (a write was in progress).
    /// Never blocks, never retries.
    pub(crate) fn try_read(&self) -> Option<Records> {
        let before = self.seq.load(Ordering::Acquire);
        if before % 2 == 1 {
            return None;
        }
        let mut records = Records::EMPTY;
        for (out, slot) in records.list.iter_mut().zip(&self.slots) {
            let instant = slot.instant.load(Ordering::Relaxed);
            if instant == 0 {
                continue;
            }
            let position = slot.position.load(Ordering::Relaxed);
            *out = Some(Record {
                generation: slot.generation.load(Ordering::Relaxed),
                instant: Timestamp::from_nanos(instant - 1),
                paused: slot.paused.load(Ordering::Relaxed),
                position: (position != 0).then(|| Duration::from_nanos(position - 1)),
            });
        }
        fence(Ordering::Acquire);
        (self.seq.load(Ordering::Relaxed) == before).then_some(records)
    }

    /// Reads the records, retrying a torn read. Worker and control path only.
    pub(crate) fn read(&self) -> Records {
        loop {
            if let Some(records) = self.try_read() {
                return records;
            }
            std::hint::spin_loop();
        }
    }

    /// The newest record. Worker and control path only.
    pub(crate) fn newest(&self) -> Record {
        self.read().newest().copied().unwrap_or(Record {
            generation: 0,
            instant: Timestamp::ZERO,
            paused: false,
            position: None,
        })
    }
}

/// A node's view of the records: the last good read.
pub(crate) struct View {
    records: Records,
}

impl View {
    pub(crate) fn new() -> Self {
        Self {
            records: Records::EMPTY,
        }
    }

    /// Reads again; keeps the previous records on a torn read and says so.
    pub(crate) fn refresh(&mut self, controls: &Controls) -> bool {
        match controls.try_read() {
            Some(records) => {
                self.records = records;
                true
            }
            None => false,
        }
    }

    pub(crate) fn records(&self) -> &Records {
        &self.records
    }
}

/// Play, pause, seek, and restart for one media source (ADR-0108 decision 10).
///
/// Every method runs on the control path. A command never writes the document, is
/// not an undo step, and does not replace the source.
#[derive(Clone)]
pub struct MediaControl {
    pub(super) shared: Arc<Shared>,
}

impl MediaControl {
    pub(crate) fn new(shared: Arc<Shared>) -> Self {
        Self { shared }
    }

    /// A newly added file waits on its first picture until Play or Restart.
    pub fn hold_until_play(&self) {
        self.shared.player().started = false;
    }

    /// Plays from the cursor. From the end hold it restarts. Does nothing while
    /// playing.
    pub fn play(&self) -> Result<(), MediaNodeError> {
        let shared = Arc::clone(&self.shared);
        let mut player = shared.player();
        player.started = true;
        let state = Self::state_of(&shared, &player);
        if Self::off_air(&player) {
            // Never plays in a preview: cued, it plays on the take.
            return match state {
                PlayState::Ended => {
                    player.cued = true;
                    let start = shared.range_start();
                    Self::start_at(&shared, &mut player, start, true)
                }
                PlayState::Paused => {
                    player.cued = true;
                    Ok(())
                }
                _ => Ok(()),
            };
        }
        match state {
            PlayState::Playing => Ok(()),
            PlayState::Ended => {
                let start = shared.range_start();
                Self::start_at(&shared, &mut player, start, false)
            }
            _ => Self::command(&shared, &mut player, false, None),
        }
    }

    /// Stops at the media time of the command's instant. Asleep, the source wakes
    /// paused (with `restart_when_shown` false). A cued source stays where it is and
    /// no longer plays on the take. Does nothing when paused or ended.
    pub fn pause(&self) -> Result<(), MediaNodeError> {
        let shared = Arc::clone(&self.shared);
        let mut player = shared.player();
        player.anchor = None;
        match Self::state_of(&shared, &player) {
            PlayState::Playing | PlayState::Standby => {
                player.cued = false;
                Self::command(&shared, &mut player, true, None)
            }
            PlayState::Cued => {
                player.cued = false;
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// Moves the cursor to `position`, clamped into the play range and to the stated
    /// duration. While paused, or from the end hold, the picture at the new position
    /// is shown and held.
    pub fn seek(&self, position: Duration) -> Result<(), MediaNodeError> {
        let shared = Arc::clone(&self.shared);
        let mut player = shared.player();
        player.anchor = None;
        let position = match self.duration() {
            Some(duration) => position.min(duration),
            None => position,
        };
        // The range end itself is the next pass: the last picture before it is held.
        let position = match shared.range_end() {
            Some(end) => position.min(end.saturating_sub(Duration::from_nanos(1))),
            None => position,
        };
        let position = position.max(shared.range_start());
        match Self::state_of(&shared, &player) {
            PlayState::Ended => Self::start_at(&shared, &mut player, position, true),
            _ => {
                let paused = shared.controls.newest().paused;
                Self::command(&shared, &mut player, paused, Some(position))
            }
        }
    }

    /// Plays from the start of the play range.
    pub fn restart(&self) -> Result<(), MediaNodeError> {
        let shared = Arc::clone(&self.shared);
        let mut player = shared.player();
        player.anchor = None;
        player.started = true;
        let off_air = Self::off_air(&player);
        if off_air {
            player.cued = true;
        }
        let start = shared.range_start();
        if Self::state_of(&shared, &player) == PlayState::Ended {
            return Self::start_at(&shared, &mut player, start, off_air);
        }
        // Off air, a restart is a seek to the start that stays cued.
        Self::command(&shared, &mut player, off_air, Some(start))
    }

    /// Sets the play range (ADR-0108 decision 11): `start` and, when set, `end`
    /// (`None` is the end of the file). Refuses `end <= start` and changes nothing.
    /// A cursor outside the new range moves to its start (decision 12); playing, the
    /// source seeks there, and a range end that moves takes effect at the end of the
    /// pass.
    pub fn set_range(&self, start: Duration, end: Option<Duration>) -> Result<(), MediaNodeError> {
        if end.is_some_and(|end| end <= start) {
            return Err(MediaNodeError::Invalid("start_ms less than end_ms"));
        }
        let shared = Arc::clone(&self.shared);
        let mut player = shared.player();
        shared.set_range(start, end);
        let cursor = shared.cursor();
        let moved = shared.in_range(cursor);
        if moved == cursor {
            return Ok(());
        }
        match Self::state_of(&shared, &player) {
            // No worker follows a record: the next start begins at the new start.
            PlayState::Standby | PlayState::Ended | PlayState::Unavailable => {
                shared.move_cursor(moved);
                Ok(())
            }
            _ => {
                let paused = shared.controls.newest().paused;
                Self::command(&shared, &mut player, paused, Some(moved))
            }
        }
    }

    /// Whether a program or hold scene draws the source: the binder's on-air set,
    /// written by the host in the same apply (ADR-0107 decision 6). A source that is
    /// Active but not on air is cued: it shows its picture and does not advance
    /// (ADR-0108 decision 10). True until the host writes it.
    pub fn set_on_air(&self, on_air: bool) -> Result<(), MediaNodeError> {
        let shared = Arc::clone(&self.shared);
        let mut player = shared.player();
        if super::dbg_enabled() && shared.sound_only && player.on_air != on_air { super::dbg_log(format!("C@{:p} set_on_air {on_air}", Arc::as_ptr(&shared))); }
        if player.on_air == on_air {
            return Ok(());
        }
        player.on_air = on_air;
        if player.phase == MediaPhase::Standby || !player.in_use() {
            // Asleep: the next wake follows the table with the new membership.
            return Ok(());
        }
        let state = Self::state_of(&shared, &player);
        let restart = player.restart_when_shown;
        if on_air {
            let instant = Self::instant(&shared, player.clock().now());
            let resumed = player.continue_at(&shared, instant);
            match state {
                PlayState::Cued => {
                    // `restart_when_shown` starts at the range start (the table),
                    // also after a seek while cued; `continue` where it would be.
                    // Going on air is a start.
                    player.started = true;
                    player.cued = false;
                    match resumed {
                        Some(Resumed::Ended(at)) => {
                            player.ended_stored = true;
                            Self::command(&shared, &mut player, true, Some(at))
                        }
                        Some(Resumed::At(at)) => {
                            Self::command(&shared, &mut player, false, Some(at))
                        }
                        None => {
                            let position = restart.then(|| shared.range_start());
                            Self::command(&shared, &mut player, false, position)
                        }
                    }
                }
                PlayState::Ended if restart => {
                    let start = shared.range_start();
                    Self::start_at(&shared, &mut player, start, false)
                }
                PlayState::Paused if restart && player.started => {
                    let start = shared.range_start();
                    Self::command(&shared, &mut player, false, Some(start))
                }
                _ => Ok(()),
            }
        } else if state == PlayState::Playing {
            // A take swapped it out: cued where it stopped, or at the start; with
            // `continue` the anchor says where it would be on the next take.
            player.cued = true;
            let position = restart.then(|| shared.range_start());
            let paused = Self::command(&shared, &mut player, true, position);
            player.anchor_leaving(&shared);
            paused
        } else {
            Ok(())
        }
    }

    /// The live `loop` key (ADR-0108 decision 12). While playing it takes effect at
    /// the next end of the range; an end hold whose `loop` becomes true plays again
    /// from the range start (a restart: cued when the source is not on air).
    pub fn set_loop(&self, on: bool) -> Result<(), MediaNodeError> {
        let ended = {
            let mut player = self.shared.player();
            if let Some((saved, _)) = player.armed.as_mut() {
                // Armed: the key comes back when the transition ends.
                *saved = on;
                return Ok(());
            }
            let was = player.loop_flag.swap(on, Ordering::AcqRel);
            on && !was && Self::state_of(&self.shared, &player) == PlayState::Ended
        };
        if ended { self.restart() } else { Ok(()) }
    }

    /// The live `restart_when_shown` key (ADR-0108 decision 12): read by the next
    /// transition of the on-air table and the next wake.
    pub fn set_restart_when_shown(&self, on: bool) {
        self.set_on_return(if on {
            ReturnEdge::Restart
        } else {
            ReturnEdge::Resume
        });
    }

    /// Arms the source as the stinger for one transition (ADR-0140 decision 4): a
    /// runtime override that sets `loop` and `restart_when_shown` false, clears the
    /// cued and stored-end states, has every open keep the alpha or fail, and writes
    /// a paused record at the start of the play range. Returns that record's
    /// generation: [`Self::picture_ready`] says when its first picture is queued.
    /// Never written to the document. Arming again re-arms in place.
    pub fn arm(&self) -> Result<u32, MediaNodeError> {
        let shared = Arc::clone(&self.shared);
        let mut player = shared.player();
        if player.armed.is_none() {
            let saved = (
                player.loop_flag.load(Ordering::Acquire),
                player.return_edge(),
            );
            player.armed = Some(saved);
        }
        player.loop_flag.store(false, Ordering::Release);
        player.set_return_edge(ReturnEdge::Resume);
        player.cued = false;
        let was_armed = shared.armed.swap(true, Ordering::AcqRel);
        if !was_armed
            && shared.opened_opaque.load(Ordering::Acquire)
            && player.phase != MediaPhase::Standby
            && !player.worker_joined()
        {
            // A worker that fell back to opaque pictures: the next one must keep the
            // alpha or fail (ADR-0280 decision 2).
            player.release_worker(&shared);
        }
        let start = shared.range_start();
        if Self::state_of(&shared, &player) == PlayState::Ended {
            Self::start_at(&shared, &mut player, start, true)?;
        } else {
            player.ended_stored = false;
            Self::command(&shared, &mut player, true, Some(start))?;
        }
        Ok(shared.controls.newest().generation)
    }

    /// True once the worker queued the first picture of control generation
    /// `generation` (from [`Self::arm`]).
    pub fn picture_ready(&self, generation: u32) -> bool {
        self.shared.queued_generation.load(Ordering::Acquire) == generation.wrapping_add(1)
    }

    /// Plays the armed stinger now: returns the master time its first picture is
    /// shown at, the instant of the play record plus [`super::LEAD`].
    pub fn play_now(&self) -> Result<Timestamp, MediaNodeError> {
        let shared = Arc::clone(&self.shared);
        let mut player = shared.player();
        Self::command(&shared, &mut player, false, None)?;
        Ok(shared.controls.newest().instant + super::LEAD)
    }

    /// Ends the stinger override: the saved `loop` and `restart_when_shown` keys come
    /// back. Does nothing when not armed.
    pub fn disarm(&self) {
        let shared = Arc::clone(&self.shared);
        let mut player = shared.player();
        let Some((looped, edge)) = player.armed.take() else {
            return;
        };
        player.loop_flag.store(looped, Ordering::Release);
        player.set_return_edge(edge);
        shared.armed.store(false, Ordering::Release);
    }

    /// True while armed as the stinger: play, pause and seek from outside are refused
    /// (ADR-0140 decision 5).
    pub fn is_armed(&self) -> bool {
        self.shared.player().armed.is_some()
    }

    /// Further adapters to try, in order, when the source's own cannot keep alpha
    /// (ADR-0140 decision 2).
    pub fn set_alpha_alternates(
        &self,
        factories: Vec<Arc<dyn rbs_media_decode::MediaDecoderFactory>>,
    ) {
        if let Ok(mut alternates) = self.shared.alpha_alternates.lock() {
            *alternates = factories;
        }
    }

    /// How long a paused or cued source keeps its worker and decoder (the
    /// `pause_release_s` app setting, default 30 s).
    pub fn set_pause_release(&self, after: Duration) {
        self.shared.player().pause_release = after;
    }

    /// Control path, called by the host about once per frame. Releases the worker,
    /// the decoder and the worker's buffers of a source that has been paused or cued
    /// for the pause release time since its last command; the state, the cursor and
    /// the shown picture stay (ADR-0108 decision 10).
    ///
    /// It also takes the result of a background open (ADR-0108 decisions 3 and 7) and,
    /// after a failed one, opens again once the ADR-0024 back-off has passed.
    pub fn service(&self) {
        let shared = Arc::clone(&self.shared);
        self.drop_stale_spare();
        let mut player = shared.player();
        player.settle(&shared);
        if player.retry_due() {
            // The failure stays reported until this open succeeds.
            let _ = player.start(&shared);
            return;
        }
        if shared.sound_only
            && player.phase == MediaPhase::Playing
            && !player.is_opening()
            && player.ended.load(Ordering::Acquire)
        {
            // An audio file has no picture node to set the end hold: its worker
            // returned after cutting the last sound block, and the blocks left in the
            // sound node's ring still play (ADR-0277 decision 4).
            player.hold(&shared);
            return;
        }
        if player.released
            || player.is_opening()
            || player.worker_joined()
            || player.phase != MediaPhase::Playing
        {
            return;
        }
        // A run whose rings the picture node has not taken yet still has a picture
        // to show.
        if shared.handoff_ready.load(Ordering::Acquire) {
            return;
        }
        let newest = shared.controls.newest();
        let since = newest.instant.max(player.started_at);
        if newest.paused && player.clock().now() >= since + player.pause_release {
            player.release_worker(&shared);
        }
    }

    /// Keeps the probe's decoder for the first run (ADR-0218 decision 3): the decoder
    /// `factory.open` gave the probe, which already read a picture. The first run
    /// that opens with `DecodeTarget::none()` within [`super::SPARE_GRACE`] takes it
    /// and seeks; `service` drops it after that. Returns false, and drops it, when
    /// [`super::MAX_SPARES`] probe decoders are alive in the process.
    pub fn keep_probe_decoder(&self, decoder: Box<dyn rbs_media_decode::MediaDecoder>) -> bool {
        let now = self.shared.player().clock().now();
        self.shared.keep_spare(decoder, now)
    }

    /// The inline probe found no adapter that keeps the file's alpha and opened it
    /// opaque: runs open without `keep_alpha` while not armed (ADR-0280 decision 2).
    pub fn mark_opened_opaque(&self) {
        self.shared.opened_opaque.store(true, Ordering::Release);
    }

    /// Whether the file plays opaque because no adapter keeps its alpha.
    pub fn opened_opaque(&self) -> bool {
        self.shared.opened_opaque.load(Ordering::Acquire)
    }

    /// Whether a probe's decoder waits for the first run.
    pub fn has_probe_decoder(&self) -> bool {
        self.shared.spare().is_some()
    }

    /// Drops a probe's decoder past its grace, whatever the play state, so a source
    /// that stays Standby holds no decoder or file handle (P13).
    fn drop_stale_spare(&self) {
        let now = self.shared.player().clock().now();
        let stale = {
            let mut spare = self.shared.spare();
            if spare.as_ref().is_some_and(|s| !s.fresh(now)) {
                spare.take()
            } else {
                None
            }
        };
        // Dropped outside the lock (closing a file may take a moment).
        drop(stale);
    }

    /// Opens the file on the source's worker thread from the next start on, so the
    /// control path never waits on an open, a seek or the first picture (ADR-0108
    /// decisions 3 and 7). The host sets it unless every candidate adapter declares
    /// `media.open.instant`; a pair built by [`super::media_pair_probing`] already
    /// has it.
    pub fn set_open_in_background(&self, on: bool) {
        self.shared.player().set_background(on);
    }

    /// A background open is in flight: the picture node keeps its last picture until
    /// the first picture of the new run.
    pub fn is_opening(&self) -> bool {
        let shared = Arc::clone(&self.shared);
        let mut player = shared.player();
        player.settle(&shared);
        player.is_opening()
    }

    /// The adapter that opened the file, once one has; for a source whose adapter
    /// the probe chooses, `None` until its first run opened (ADR-0108 decision 3).
    pub fn adapter(&self) -> Option<rbs_core::registry::AdapterId> {
        self.shared.player().adapter()
    }

    /// Why the last background open failed, while the source waits to try again
    /// (`SourceError::Media` text or a refused setting). `None` once a run opened or
    /// the source went to sleep.
    pub fn open_failure(&self) -> Option<String> {
        self.shared.player().open_failure.clone()
    }

    /// True after the pause release let the worker and the decoder go.
    pub fn is_released(&self) -> bool {
        self.shared.player().released
    }

    fn off_air(player: &Player) -> bool {
        !player.on_air && player.in_use() && player.phase != MediaPhase::Standby
    }

    /// The play state now.
    pub fn state(&self) -> PlayState {
        let shared = Arc::clone(&self.shared);
        let mut player = shared.player();
        player.settle(&shared);
        Self::state_of(&shared, &player)
    }

    fn state_of(shared: &Shared, player: &Player) -> PlayState {
        let paused = shared.controls.newest().paused;
        if super::dbg_enabled() && shared.sound_only { super::dbg_log(format!("C@{:p} state phase={:?} paused={paused} ended={} opening={} stored={} cued={} failed={} on_air={}", shared as *const Shared, player.phase, player.ended.load(Ordering::Acquire), player.is_opening(), player.ended_stored, player.cued, player.progress.failed.load(Ordering::Acquire), player.on_air)); }
        // A failed background open stays reported while it is tried again.
        if player.progress.failed.load(Ordering::Acquire) || player.open_failure.is_some() {
            return PlayState::Unavailable;
        }
        // While a background open runs, a worker that returned has not been
        // settled yet: not an end.
        let ended = player.ended.load(Ordering::Acquire) && !player.is_opening();
        match player.phase {
            MediaPhase::Standby if player.ended_stored => PlayState::Ended,
            // Asleep from cued: the next wake follows the table, as from Standby.
            MediaPhase::Standby if player.cued => PlayState::Standby,
            MediaPhase::Standby if paused => PlayState::Paused,
            MediaPhase::Standby => PlayState::Standby,
            MediaPhase::Hold => PlayState::Ended,
            MediaPhase::Playing if ended => PlayState::Ended,
            // Woken from a stored end with `restart_when_shown` false: the last
            // picture, still ended.
            MediaPhase::Playing if player.ended_stored => PlayState::Ended,
            MediaPhase::Playing if paused && player.cued => PlayState::Cued,
            MediaPhase::Playing if paused => PlayState::Paused,
            MediaPhase::Playing => PlayState::Playing,
        }
    }

    /// The media cursor: the picture shown last, or where a pause stopped.
    pub fn cursor(&self) -> Duration {
        if super::dbg_enabled() && self.shared.sound_only { super::dbg_log(format!("C@{:p} cursor raw={} paused_cursor={}", Arc::as_ptr(&self.shared), self.shared.cursor.load(Ordering::Relaxed), self.shared.paused_cursor.load(Ordering::Relaxed))); }
        self.shared.cursor()
    }

    /// The latest master time at which the worker found nothing due, as
    /// `MediaPictureNode::worker_settled_at`: for an audio file, which has no picture
    /// node (ADR-0277). For tests and diagnostics.
    pub fn worker_settled_at(&self) -> Option<Timestamp> {
        match self
            .shared
            .player()
            .progress
            .settled_at
            .load(Ordering::Acquire)
        {
            0 => None,
            n => Some(Timestamp::from_nanos(n - 1)),
        }
    }

    /// The current worker returned (the end of the file, a fault, or a stop). For
    /// tests and diagnostics.
    pub fn worker_ended(&self) -> bool {
        self.shared.player().ended.load(Ordering::Acquire)
    }

    /// The worker holds the decoder and the file. For tests and diagnostics.
    pub fn decoder_held(&self) -> bool {
        self.shared
            .player()
            .progress
            .decoder_held
            .load(Ordering::Acquire)
    }

    /// The file's stated duration, once a worker has opened it.
    pub fn duration(&self) -> Option<Duration> {
        match self.shared.duration.load(Ordering::Acquire) {
            0 => None,
            n => Some(Duration::from_nanos(n - 1)),
        }
    }

    /// Writes one record whose instant is now plus the render period, on the audio
    /// block grid, and wakes the worker. After the pause release it starts a worker
    /// that follows the record (one picture when paused). Under the player lock: one
    /// writer.
    fn command(
        shared: &Arc<Shared>,
        player: &mut Player,
        paused: bool,
        position: Option<Duration>,
    ) -> Result<(), MediaNodeError> {
        player.settle(shared);
        let instant = Self::instant(shared, player.clock().now());
        let generation = shared.controls.newest().generation.wrapping_add(1);
        if super::dbg_enabled() { super::dbg_log(format!("C@{:p} command gen={generation} paused={paused} pos={position:?} instant={instant:?} now={:?} phase={:?} released={} opening={} worker={}", Arc::as_ptr(shared), player.clock().now(), player.phase, player.released, player.is_opening(), player.worker_joined())); }
        // A worker still opening in the background applies this record (with its
        // position) as newer than the one it started with.
        let no_worker = player.phase == MediaPhase::Standby || player.released;
        if let (Some(position), true) = (position, no_worker) {
            // No worker reads the record: the next start begins here.
            shared.move_cursor(position);
        }
        shared.controls.write(Record {
            generation,
            instant,
            paused,
            position,
        });
        if player.released && player.in_use() {
            return player.start(shared);
        }
        player.unpark();
        Ok(())
    }

    /// Leaves the end hold at `position`, paused or playing: starts a worker when a
    /// node is prepared, otherwise stores the state for the next start.
    fn start_at(
        shared: &Arc<Shared>,
        player: &mut Player,
        position: Duration,
        paused: bool,
    ) -> Result<(), MediaNodeError> {
        let instant = Self::instant(shared, player.clock().now());
        let generation = shared.controls.newest().generation.wrapping_add(1);
        shared.controls.write(Record {
            generation,
            instant,
            paused,
            position: None,
        });
        shared.move_cursor(position);
        player.ended_stored = false;
        if player.in_use() {
            player.start(shared)
        } else {
            Ok(())
        }
    }

    fn instant(shared: &Shared, now: Timestamp) -> Timestamp {
        let period = match shared.controls.render_period.load(Ordering::Relaxed) {
            0 => DEFAULT_RENDER_PERIOD,
            n => Duration::from_nanos(n),
        };
        let t = now + period;
        let Some(grid) = shared.grid() else {
            return t;
        };
        let block = shared.block_period.as_nanos().max(1);
        let (t, g) = (u128::from(t.as_nanos()), u128::from(grid.as_nanos()));
        if t <= g {
            return Timestamp::from_nanos(u64::try_from(t).unwrap_or(u64::MAX));
        }
        let up = (t - g).div_ceil(block) * block + g;
        Timestamp::from_nanos(u64::try_from(up).unwrap_or(u64::MAX))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(generation: u32, instant_ms: u64, paused: bool) -> Record {
        Record {
            generation,
            instant: Timestamp::from_nanos(instant_ms * 1_000_000),
            paused,
            position: None,
        }
    }

    fn ms(n: u64) -> Timestamp {
        Timestamp::from_nanos(n * 1_000_000)
    }

    #[test]
    fn an_item_plays_until_the_next_records_instant() {
        let controls = Controls::new();
        controls.write(rec(1, 100, true));
        let records = controls.try_read().unwrap_or(Records::EMPTY);
        assert_eq!(records.verdict(0, ms(99)), Verdict::Play);
        assert_eq!(records.verdict(0, ms(100)), Verdict::Skip);
        assert_eq!(records.verdict(1, ms(500)), Verdict::Play);
        assert_eq!(records.verdict(2, ms(0)), Verdict::Wait);
        assert!(records.at(ms(99)).is_some_and(|r| !r.paused));
        assert!(records.at(ms(100)).is_some_and(|r| r.paused));
    }

    #[test]
    fn a_generation_that_left_the_array_is_skipped() {
        let controls = Controls::new();
        for g in 1..=5 {
            controls.write(rec(g, 10 * u64::from(g), false));
        }
        let records = controls.try_read().unwrap_or(Records::EMPTY);
        assert_eq!(records.verdict(0, ms(0)), Verdict::Skip);
        assert_eq!(records.verdict(1, ms(0)), Verdict::Skip);
        assert_eq!(records.verdict(2, ms(0)), Verdict::Play);
        assert_eq!(records.newest().map(|r| r.generation), Some(5));
    }

    #[test]
    fn a_read_during_a_write_is_torn_and_the_view_keeps_the_last_records() {
        let controls = Controls::new();
        let mut view = View::new();
        assert!(view.refresh(&controls));
        let before = *view.records();
        // A write in progress: the counter is odd.
        controls.seq.fetch_add(1, Ordering::Relaxed);
        assert!(!view.refresh(&controls));
        assert_eq!(*view.records(), before);
        controls.seq.fetch_add(1, Ordering::Relaxed);
        assert!(view.refresh(&controls));
    }
}
