//! When the preview's frame thread hands a replaced frame back (code-health C6, audit
//! R4; ADR-0216, which changes who times ADR-0034 decision 3 and ADR-0036 decision 7,
//! not when a frame may go back).
//!
//! A replaced frame may go back to the engine only at its due time (two display
//! refreshes after it was replaced on macOS; the next `IsAvailable` check on Windows).
//! The UI used to keep a one-shot timer for that, so every preview frame woke the UI
//! thread twice: once to show the frame and once, a fraction of a millisecond later, to
//! retire the frame before it. Now the frame thread, which already wakes for every
//! frame, keeps the time ([`Pace`]): the UI thread writes the layer's next due time into
//! a [`DueCell`] after each show or retire, and the frame thread
//!
//! - holds a frame that arrives at most `join` before that time until the time has
//!   passed, and takes the due time before it posts the frame, so one hop shows the
//!   frame and retires the old one (at 30 and 60 fps about three retirements in four;
//!   holding moves the next due time later, so every fourth or fifth one gets its own
//!   post: about 1.25 posts per frame instead of 2);
//! - when no frame comes, wakes at the due time and posts one retire-only call;
//! - after each post, waits only briefly (1, 2, 4 ... ms) until the UI has written the
//!   cell again, so it never sleeps on a due time the UI has already replaced.
//!
//! One race is accepted: the UI may write the cell (a show of the previous frame still
//! running, or a `Latest` call that took its frame just before the new one was put)
//! between [`Pace::posting_frame`] reading the write count and the frame's post. The
//! thread then takes that write as the answer to the new post and may post one
//! retire-only call that the pending show would have covered: at most one extra post,
//! never a frame back early. Reading the count after the post instead would be wrong:
//! once frames stop, a UI that had already answered would leave the thread waiting for
//! a write that never comes.
//!
//! No toolkit and no clock here: the caller passes the times, so the tests run the
//! whole loop against a model of the UI.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use rbs_core::time::Timestamp;

/// macOS: the longest a frame is held so that its hop also retires the frame it
/// replaces. At 30 and 60 fps a due time falls about 0.7 ms after a frame's arrival
/// (34 ms against 33.3 ms), so the picture is late by that much, never by a frame.
/// Windows passes zero: its due time is a poll time, not a time a frame may go back.
pub const JOIN: Duration = Duration::from_millis(3);
/// First wait while the UI has not yet answered a post; doubles up to [`AWAIT_UI_MAX`].
const AWAIT_UI: Duration = Duration::from_millis(1);
/// The longest wait for the UI's answer, so a retirement is never later than the UI's
/// own delay plus this much.
pub const AWAIT_UI_MAX: Duration = Duration::from_millis(16);

/// The next due time of one picture, written by the UI thread and read by its frame
/// thread, with a count of the UI's writes.
#[derive(Debug, Default)]
pub struct DueCell {
    /// Nanoseconds of the shared clock; zero means nothing waits.
    due: AtomicU64,
    /// Bumped by every [`DueCell::set`], so the frame thread knows the UI answered.
    writes: AtomicU64,
}

impl DueCell {
    /// A cell with nothing waiting.
    pub const fn new() -> Self {
        Self {
            due: AtomicU64::new(0),
            writes: AtomicU64::new(0),
        }
    }

    /// Sets the next due time (UI thread, after a show or a retire).
    pub fn set(&self, due: Option<Timestamp>) {
        self.due.store(encode(due), Ordering::Release);
        self.writes.fetch_add(1, Ordering::AcqRel);
    }

    /// The next due time, if anything waits.
    pub fn get(&self) -> Option<Timestamp> {
        decode(self.due.load(Ordering::Acquire))
    }

    /// How many times the UI has written the cell.
    pub fn writes(&self) -> u64 {
        self.writes.load(Ordering::Acquire)
    }

    /// Clears `due` if it is still the cell's value, so one call covers it. False when
    /// the UI wrote another time meanwhile.
    pub fn take(&self, due: Timestamp) -> bool {
        self.due
            .compare_exchange(encode(Some(due)), 0, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }
}

fn encode(due: Option<Timestamp>) -> u64 {
    // A due time at the clock's very origin is stored one nanosecond later.
    due.map_or(0, |t| t.as_nanos().max(1))
}

fn decode(v: u64) -> Option<Timestamp> {
    (v != 0).then(|| Timestamp::from_nanos(v))
}

/// What the frame thread does while no frame is in hand.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Idle {
    /// Wait for a frame at most this long (whole milliseconds, rounded up, which is
    /// what the subscribers' receive takes, so it never wakes before the due time).
    Wait(Duration),
    /// Post a retire-only call now (the due time was taken).
    Retire,
}

/// The frame thread's side of one picture.
#[derive(Debug)]
pub struct Pace {
    join: Duration,
    limit: Duration,
    /// The cell's write count when the frame thread last posted, until the UI writes.
    awaiting: Option<u64>,
    backoff: Duration,
    /// The last due time a retire-only call was posted for.
    retired: Option<Timestamp>,
}

impl Pace {
    /// `join`: [`JOIN`] on macOS, zero on Windows; `limit`: the longest wait for a frame.
    pub fn new(join: Duration, limit: Duration) -> Self {
        Self {
            join,
            limit,
            awaiting: None,
            backoff: AWAIT_UI,
            retired: None,
        }
    }

    /// True while the UI has not written the cell since the last post.
    fn waiting_for_ui(&mut self, cell: &DueCell) -> bool {
        match self.awaiting {
            Some(at) if cell.writes() == at => true,
            Some(_) => {
                self.awaiting = None;
                self.backoff = AWAIT_UI;
                false
            }
            None => false,
        }
    }

    /// No frame in hand at `now`: wait, or post a retire-only call.
    pub fn idle(&mut self, now: Timestamp, cell: &DueCell) -> Idle {
        if self.waiting_for_ui(cell) {
            let wait = self.backoff.min(self.limit);
            self.backoff = (self.backoff * 2).min(AWAIT_UI_MAX);
            return Idle::Wait(wait);
        }
        let Some(due) = cell.get() else {
            return Idle::Wait(self.limit);
        };
        if due > now {
            self.backoff = AWAIT_UI;
            return Idle::Wait(ceil_ms(due.saturating_since(now)).min(self.limit));
        }
        if self.retired.is_some_and(|r| due <= r) {
            // The UI retired and still names a time already posted for (a frame that
            // will not go back yet): never a burst of calls, wait and look again.
            let wait = self.backoff.min(self.limit);
            self.backoff = (self.backoff * 2).min(AWAIT_UI_MAX);
            return Idle::Wait(wait);
        }
        if cell.take(due) {
            self.awaiting = Some(cell.writes());
            self.retired = Some(due);
            Idle::Retire
        } else {
            // The UI wrote a new time meanwhile; look again at once.
            Idle::Wait(Duration::ZERO)
        }
    }

    /// A frame arrived at `now`: how long to hold it so its hop also retires the frame
    /// due next (zero: post at once). The UI's newest time counts only once it has
    /// answered the last post; before that the show retires whatever is due anyway.
    pub fn hold(&mut self, now: Timestamp, cell: &DueCell) -> Duration {
        if self.waiting_for_ui(cell) {
            return Duration::ZERO;
        }
        match cell.get() {
            Some(due) if due > now && due.saturating_since(now) <= self.join => {
                due.saturating_since(now)
            }
            _ => Duration::ZERO,
        }
    }

    /// Just before posting a frame at `now`: a due time that has passed is taken, since
    /// the show retires it, and the thread waits for the UI's answer.
    pub fn posting_frame(&mut self, now: Timestamp, cell: &DueCell) {
        if let Some(due) = cell.get()
            && due <= now
        {
            cell.take(due);
        }
        self.awaiting = Some(cell.writes());
    }
}

fn ceil_ms(d: Duration) -> Duration {
    let ms = d.as_nanos().div_ceil(1_000_000);
    Duration::from_millis(u64::try_from(ms).unwrap_or(u64::MAX))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(v: f64) -> Timestamp {
        Timestamp::from_nanos((v * 1e6).round() as u64)
    }

    const LIMIT: Duration = Duration::from_millis(250);

    #[test]
    fn nothing_waiting_waits_the_limit() {
        let cell = DueCell::new();
        let mut pace = Pace::new(JOIN, LIMIT);
        assert_eq!(pace.idle(ms(10.0), &cell), Idle::Wait(LIMIT));
        assert_eq!(pace.hold(ms(10.0), &cell), Duration::ZERO);
    }

    #[test]
    fn the_wait_ends_at_the_due_time_rounded_up() {
        let cell = DueCell::new();
        let mut pace = Pace::new(JOIN, LIMIT);
        cell.set(Some(ms(34.0)));
        assert_eq!(
            pace.idle(ms(33.3), &cell),
            Idle::Wait(Duration::from_millis(1))
        );
        assert_eq!(
            pace.idle(ms(0.0), &cell),
            Idle::Wait(Duration::from_millis(34))
        );
        cell.set(Some(ms(900.0)));
        assert_eq!(pace.idle(ms(0.0), &cell), Idle::Wait(LIMIT));
    }

    #[test]
    fn a_passed_due_time_posts_one_retire_then_waits_for_the_ui() {
        let cell = DueCell::new();
        let mut pace = Pace::new(JOIN, LIMIT);
        cell.set(Some(ms(34.0)));
        assert_eq!(pace.idle(ms(34.0), &cell), Idle::Retire);
        // The UI has not answered: short, growing waits, never a second retire.
        assert_eq!(
            pace.idle(ms(35.0), &cell),
            Idle::Wait(Duration::from_millis(1))
        );
        assert_eq!(
            pace.idle(ms(36.0), &cell),
            Idle::Wait(Duration::from_millis(2))
        );
        // The UI retired and wrote the next time.
        cell.set(Some(ms(68.0)));
        assert_eq!(
            pace.idle(ms(37.0), &cell),
            Idle::Wait(Duration::from_millis(31))
        );
    }

    #[test]
    fn a_frame_just_before_the_due_time_is_held_to_it() {
        let cell = DueCell::new();
        let mut pace = Pace::new(JOIN, LIMIT);
        // 30 fps: frame at 66.7 ms, the frame replaced at 33.3 ms is due at 67.3 ms.
        cell.set(Some(ms(67.3)));
        let held = pace.hold(ms(66.7), &cell);
        assert!(held > Duration::from_micros(500) && held < Duration::from_micros(700));
        assert_eq!(pace.hold(ms(40.0), &cell), Duration::ZERO);
        assert_eq!(pace.hold(ms(68.0), &cell), Duration::ZERO);
        // Windows: no hold.
        let mut win = Pace::new(Duration::ZERO, LIMIT);
        assert_eq!(win.hold(ms(66.7), &cell), Duration::ZERO);
    }

    #[test]
    fn a_due_time_is_taken_once_and_not_over_a_newer_one() {
        let cell = DueCell::new();
        assert_eq!(cell.get(), None);
        cell.set(Some(ms(34.0)));
        assert!(cell.take(ms(34.0)));
        assert!(!cell.take(ms(34.0)));
        cell.set(Some(ms(68.0)));
        assert!(!cell.take(ms(34.0)), "the UI wrote a newer time");
        assert_eq!(cell.get(), Some(ms(68.0)));
        cell.set(Some(Timestamp::from_nanos(0)));
        assert_eq!(cell.get(), Some(Timestamp::from_nanos(1)));
    }

    /// What one run of the model saw.
    #[derive(Debug)]
    struct Run {
        /// Calls posted to the UI.
        posts: u32,
        /// Frames the engine made and the frame thread received.
        frames: u32,
        /// Frames the engine could not make: no free surface.
        dropped: u32,
        /// The latest a retirement came after its due time.
        late_ms: f64,
    }

    /// The model's settings.
    struct Model {
        interval_ms: f64,
        /// When a posted call runs on the UI thread, after it was posted.
        ui_delay_ms: f64,
        /// The UI thread is blocked over these spans (start, length) in ms.
        hitches: &'static [(f64, f64)],
        /// Frames the engine makes before it stops.
        frames: u32,
        /// How much later than asked a sleep ends.
        overshoot_ms: f64,
        /// The frame thread's `join` (`JOIN` on macOS, zero on Windows).
        join_ms: f64,
        /// Windows: a replaced frame becomes free (`IsAvailable`) this long after it was
        /// replaced, and the due time is a poll time, `DEFAULT_RETIRE_POLL` (4 ms) after
        /// the last check. `None`: macOS, a frame is due 34 ms after it was replaced.
        available_after_ms: Option<f64>,
    }

    /// Runs the frame thread's loop exactly as `preview.rs` does (`idle`, receive,
    /// `hold`, sleep, `posting_frame`, `invoke_latest`) against event-driven models of
    /// the engine, the UI thread and the macOS layer, in whole nanoseconds:
    ///
    /// - the engine makes a frame every interval into a ring of
    ///   `rbs_gpu::share::ring_needed(interval, 34 ms)` surfaces and drops it when the
    ///   shown frame, the retiring ones, one waiting for the UI and the one it writes
    ///   leave none free;
    /// - a posted call runs `ui_delay` later, or when a hitch ends; a frame posted while
    ///   an earlier one still waits replaces it (the `Latest` slot: the replaced frame
    ///   goes back at once and no second call runs);
    /// - a run shows its frame (the one shown before is replaced at that time), retires
    ///   every frame whose 34 ms have passed and writes the next due time (Windows:
    ///   retires every frame that has become available and, while any waits, writes
    ///   the next 4 ms poll time);
    /// - a frame the thread holds before posting it counts as a surface in use.
    fn simulate(m: &Model) -> Run {
        use std::collections::VecDeque;
        const NS: f64 = 1e6;
        let ns = |v: f64| (v * NS).round() as u64;
        let retire_after = ns(34.0);
        let free_after = m.available_after_ms.map_or(retire_after, ns);
        let poll = ns(4.0);
        let interval = ns(m.interval_ms);
        let ring = rbs_gpu::share::ring_needed(
            Duration::from_nanos(interval),
            Duration::from_nanos(retire_after),
        );
        let ui_at = |posted: u64| {
            let mut at = posted + ns(m.ui_delay_ms);
            for &(start, len) in m.hitches {
                let (start, end) = (ns(start), ns(start + len));
                if at >= start && at < end {
                    at = end;
                }
            }
            at
        };
        let t = Timestamp::from_nanos;
        let cell = DueCell::new();
        let mut pace = Pace::new(Duration::from_nanos(ns(m.join_ms)), LIMIT);
        let mut run = Run {
            posts: 0,
            frames: 0,
            dropped: 0,
            late_ms: 0.0,
        };
        // Layer and UI state.
        let mut shown = false;
        let mut retiring: Vec<u64> = Vec::new(); // replace times
        // Pending UI calls: (run time, carries a frame). At most one frame call waits.
        let mut calls: VecDeque<(u64, bool)> = VecDeque::new();
        let mut frame_waiting = false;
        // Engine: frames made but not yet received by the frame thread.
        let mut arrivals: VecDeque<u64> = VecDeque::new();
        let mut next_make = interval;
        let mut made = 0u32;
        let end = u64::from(m.frames) * interval + ns(600.0);

        // Advances the engine and the UI up to `until`, in time order.
        let mut world = |until: u64,
                         holding: bool,
                         calls: &mut VecDeque<(u64, bool)>,
                         frame_waiting: &mut bool,
                         arrivals: &mut VecDeque<u64>,
                         next_make: &mut u64,
                         made: &mut u32,
                         run: &mut Run| {
            loop {
                let call = calls.front().map(|c| c.0).filter(|&c| c <= until);
                let make = (*made < m.frames && *next_make <= until).then_some(*next_make);
                match (call, make) {
                    (Some(c), mk) if mk.is_none_or(|mk| c <= mk) => {
                        let (at, frame) = calls.pop_front().expect("front");
                        retiring.retain(|r| {
                            let due = r + free_after;
                            let gone = at >= due;
                            if gone {
                                run.late_ms = run.late_ms.max((at - due) as f64 / NS);
                            }
                            !gone
                        });
                        if frame {
                            *frame_waiting = false;
                            if shown {
                                retiring.push(at);
                            }
                            shown = true;
                        }
                        let next = if m.available_after_ms.is_some() {
                            (!retiring.is_empty()).then(|| t(at + poll))
                        } else {
                            retiring.iter().map(|r| t(r + retire_after)).min()
                        };
                        cell.set(next);
                    }
                    (_, Some(mk)) => {
                        *next_make += interval;
                        *made += 1;
                        let in_use = usize::from(shown)
                            + usize::from(holding)
                            + retiring.len()
                            + usize::from(*frame_waiting)
                            + arrivals.len()
                            + 1;
                        if in_use > ring {
                            run.dropped += 1;
                        } else {
                            arrivals.push_back(mk);
                        }
                    }
                    _ => return,
                }
            }
        };

        let mut now = 0u64;
        let mut steps = 0u32;
        while now < end {
            steps += 1;
            assert!(steps < 200_000, "the loop does not settle");
            world(
                now,
                false,
                &mut calls,
                &mut frame_waiting,
                &mut arrivals,
                &mut next_make,
                &mut made,
                &mut run,
            );
            let wake = match pace.idle(t(now), &cell) {
                Idle::Retire => {
                    run.posts += 1;
                    calls.push_back((ui_at(now), false));
                    continue;
                }
                Idle::Wait(w) => now + (w.as_nanos() as u64).max(1),
            };
            // `recv` returns as soon as a frame arrives, so the world only runs up to
            // the next frame the engine makes.
            let wake = if made < m.frames {
                wake.min(next_make.max(now))
            } else {
                wake
            };
            world(
                wake,
                false,
                &mut calls,
                &mut frame_waiting,
                &mut arrivals,
                &mut next_make,
                &mut made,
                &mut run,
            );
            let Some(arrived) = arrivals.pop_front() else {
                now = wake;
                continue;
            };
            now = now.max(arrived);
            run.frames += 1;
            let held = pace.hold(t(now), &cell);
            if !held.is_zero() {
                now += held.as_nanos() as u64 + ns(m.overshoot_ms);
                world(
                    now,
                    true,
                    &mut calls,
                    &mut frame_waiting,
                    &mut arrivals,
                    &mut next_make,
                    &mut made,
                    &mut run,
                );
            }
            pace.posting_frame(t(now), &cell);
            if frame_waiting {
                // `Latest`: the waiting frame is replaced and goes back; no new call.
            } else {
                frame_waiting = true;
                run.posts += 1;
                calls.push_back((ui_at(now), true));
            }
        }
        assert!(
            retiring.is_empty() && calls.is_empty(),
            "frames never went back: {retiring:?}"
        );
        run
    }

    fn steady(fps: f64) -> Model {
        Model {
            interval_ms: 1000.0 / fps,
            ui_delay_ms: 0.2,
            hitches: &[],
            frames: 300,
            overshoot_ms: 0.1,
            join_ms: JOIN.as_secs_f64() * 1000.0,
            available_after_ms: None,
        }
    }

    /// At 30 and 60 fps the old timer cost two posts per frame. Holding a frame also
    /// moves the next due time later (a frame is replaced when it is shown), by about
    /// 0.87 ms per frame, so every fourth or fifth hold would pass `JOIN` and that
    /// retirement gets its own post: about 1.25 posts per frame. No frame is dropped.
    #[test]
    fn steady_frames_mostly_share_one_hop() {
        for fps in [30.0, 60.0] {
            let run = simulate(&steady(fps));
            assert_eq!((run.frames, run.dropped), (300, 0), "{fps} fps: {run:?}");
            assert!(run.posts * 100 <= run.frames * 130, "{fps} fps: {run:?}");
            assert!(run.late_ms <= 1.0, "{fps} fps: {run:?}");
        }
    }

    #[test]
    fn other_rates_and_a_slow_ui_never_drop_or_stall() {
        for fps in [24.0, 25.0, 50.0, 60.0, 120.0] {
            for ui_delay_ms in [0.0, 0.5, 2.0, 5.0] {
                let model = Model {
                    ui_delay_ms,
                    ..steady(fps)
                };
                let run = simulate(&model);
                assert_eq!(run.dropped, 0, "{fps} fps, UI {ui_delay_ms} ms: {run:?}");
                let bound = ui_delay_ms + AWAIT_UI_MAX.as_secs_f64() * 1000.0;
                assert!(
                    run.late_ms <= bound,
                    "{fps} fps, UI {ui_delay_ms} ms: {run:?}"
                );
                assert!(run.posts <= 2 * run.frames, "{fps} fps: {run:?}");
            }
        }
    }

    /// A UI thread blocked for 20 or 50 ms (a layout, a resize) delays retirements by
    /// that much, as the old timer did; the frame thread neither spins nor stays
    /// behind afterwards.
    #[test]
    fn a_ui_hitch_delays_retirement_only_while_it_lasts() {
        for len in [20.0, 50.0] {
            let hitches: &'static [(f64, f64)] = if len == 20.0 {
                &[(1000.0, 20.0), (3000.0, 20.0)]
            } else {
                &[(1000.0, 50.0), (3000.0, 50.0)]
            };
            let model = Model {
                hitches,
                ..steady(60.0)
            };
            let run = simulate(&model);
            let bound = len + 0.2 + AWAIT_UI_MAX.as_secs_f64() * 1000.0;
            assert!(run.late_ms <= bound, "hitch {len} ms: {run:?}");
            assert!(run.posts <= 2 * run.frames + 10, "hitch {len} ms: {run:?}");
        }
    }

    /// Windows: no hold, and the due time is the next `IsAvailable` poll. Frames that
    /// the desktop compositor frees 5-40 ms after they were replaced go back at the
    /// first poll after that, and the engine never runs short.
    #[test]
    fn windows_polls_free_frames_without_a_hold() {
        for fps in [30.0, 60.0] {
            for available_after_ms in [5.0, 17.0, 40.0] {
                let model = Model {
                    join_ms: 0.0,
                    available_after_ms: Some(available_after_ms),
                    ..steady(fps)
                };
                let run = simulate(&model);
                let what = format!("{fps} fps, free after {available_after_ms} ms: {run:?}");
                assert_eq!((run.frames, run.dropped), (300, 0), "{what}");
                let bound = 4.0 + 0.2 + AWAIT_UI_MAX.as_secs_f64() * 1000.0;
                assert!(run.late_ms <= bound, "{what}");
            }
        }
    }

    #[test]
    fn frames_that_stop_are_retired_without_a_frame() {
        let model = Model {
            frames: 10,
            ..steady(30.0)
        };
        let run = simulate(&model);
        assert_eq!(run.frames, 10);
        assert!(run.late_ms <= 1.0, "{run:?}");
    }
}
