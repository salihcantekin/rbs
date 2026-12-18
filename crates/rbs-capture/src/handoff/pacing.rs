//! Timestamp pacing of a capture consumer (ADR-0265): which waiting frame a render
//! tick shows.
//!
//! A [`FramePacing`] gives each frame a *paced time*: its timestamp run through an
//! alpha-beta tracker of the frame period, so the jitter some devices put on their
//! timestamps does not move frames across render ticks. It also learns the *delay*:
//! how far behind the tick the chosen frame time has to be so that the frame has
//! arrived. [`super::Ring::take_due`] uses both to return, on each tick, the newest
//! waiting frame whose paced time is at or before `tick - delay`.
//!
//! Pure logic on numbers: no clock, no allocation, no lock. Unit tests and the
//! simulations in `tests` drive it with virtual time.

/// Waiting frames a ring can hold for a paced consumer, and the size of the table of
/// paced times. A ring with more slots paces only through the first `MAX_WAITING`
/// waiting frames it finds.
pub const MAX_WAITING: usize = 16;

/// The pending limit camera adapters give their rings (ADR-0265 decision 3): up to
/// three frames wait for their tick.
pub const PACED_PENDING_LIMIT: usize = 3;

/// Slots a paced camera ring needs: the frames the consumer may hold
/// (`capture.frames.in_flight`), [`PACED_PENDING_LIMIT`] waiting frames and one the
/// producer fills. With fewer, a consumer holding its in-flight frames leaves no room
/// to wait: the producer takes the waiting frame back and `take_due` shows frames
/// before they are due, which repeats and skips frames like the newest-frame read did
/// (SC-PC, Logitech BRIO on the D3D11 path, 2026-12-18).
pub const fn paced_ring_slots(frames_in_flight: usize) -> usize {
    frames_in_flight + PACED_PENDING_LIMIT + 1
}

/// Frames whose mean interval gives the first period estimate.
const WARM_UP_FRAMES: u64 = 16;
/// Gain on the phase error: a paced time moves 1/8 of the way to its timestamp.
const PHASE_GAIN: i64 = 8;
/// Gain on the period after warm-up: 1/128 of the phase error per frame.
const PERIOD_GAIN: i64 = 128;
/// A gap of more periods than this restarts the track.
const MAX_GAP: i64 = 8;
/// Frames per block of the lateness window (the window spans one to two blocks).
const LATENESS_BLOCK: usize = 32;
/// A delay above what the window needs falls by 1/`DELAY_DECAY` of the gap per frame.
const DELAY_DECAY: u64 = 512;
/// Tick intervals more than 1.5 times the shortest seen, in a row, after which the
/// shortest is forgotten (the canvas rate fell).
const WIDE_TICKS_TO_RESET: u32 = 8;
/// The hysteresis band around a deadline is the tick interval divided by this.
const HYSTERESIS_FRACTION: u64 = 8;
/// Added to the measured lateness when the delay grows.
pub const DELAY_MARGIN_NS: u64 = 2_000_000;
/// The delay never grows past this.
pub const MAX_DELAY_NS: u64 = 100_000_000;

/// Pacing state of one consumer for one session. Fixed size; create it when the
/// session starts (or [`FramePacing::reset`] it).
#[derive(Debug, Clone)]
pub struct FramePacing {
    started: bool,
    /// Timestamp the warm-up mean is measured from.
    first_raw: i64,
    /// Whole periods between `first_raw` and `last_raw` during warm-up.
    units: i64,
    /// Frames observed since `first_raw`.
    frames: u64,
    /// Estimated frame period in nanoseconds, 0 while unknown.
    period: i64,
    last_raw: i64,
    last_paced: i64,
    delay: u64,
    /// The largest delay of the session, ns.
    max_delay: u64,
    /// Frames whose wanted delay was cut by the cap: their lateness is more than the
    /// ring can wait for, so they may still repeat or skip.
    capped: u64,
    /// The two largest lateness values (ns, 0 when on time) of the current block of
    /// [`LATENESS_BLOCK`] frames and of the block before: a window of one to two
    /// blocks, updated in constant time.
    current: (u64, u64),
    previous: (u64, u64),
    /// Frames in the current block.
    in_block: usize,
    /// The tick of the previous [`super::Ring::take_due`] call.
    last_tick: Option<u64>,
    /// Highest ring publish order observed.
    last_order: u64,
    /// Shortest interval seen between two calls, ns (0 while unknown): the render
    /// cadence, not widened by a skipped tick.
    tick_interval: u64,
    /// Wide intervals in a row (see [`WIDE_TICKS_TO_RESET`]).
    wide_ticks: u32,
    /// How far before its deadline the frame taken at the last tick was, ns; `None`
    /// when the last tick took none.
    last_slack: Option<i64>,
    table: [(u64, u64); MAX_WAITING],
}

impl Default for FramePacing {
    fn default() -> Self {
        Self::new()
    }
}

impl FramePacing {
    /// Pacing with no history: delay 0, period unknown.
    pub const fn new() -> Self {
        Self {
            started: false,
            first_raw: 0,
            units: 0,
            frames: 0,
            period: 0,
            last_raw: 0,
            last_paced: 0,
            delay: 0,
            max_delay: 0,
            capped: 0,
            current: (0, 0),
            previous: (0, 0),
            in_block: 0,
            last_tick: None,
            last_order: 0,
            tick_interval: 0,
            wide_ticks: 0,
            last_slack: None,
            table: [(0, 0); MAX_WAITING],
        }
    }

    /// Forgets everything (a new session).
    pub fn reset(&mut self) {
        *self = Self::new();
    }

    /// The delay in nanoseconds: frames are due once their paced time is at or before
    /// `tick - delay`.
    pub fn delay(&self) -> u64 {
        self.delay
    }

    /// The largest delay of the session, ns (a stop report, ADR-0265).
    pub fn max_delay(&self) -> u64 {
        self.max_delay
    }

    /// Frames whose lateness was above the delay cap (`(pending limit - 1)` periods
    /// or 100 ms): pacing cannot fully help such a device (a stop report).
    pub fn capped(&self) -> u64 {
        self.capped
    }

    /// The estimated frame period in nanoseconds, `None` before two frames.
    pub fn period(&self) -> Option<u64> {
        (self.period > 0).then_some(self.period as u64)
    }

    /// Highest publish order observed so far.
    pub(crate) fn last_order(&self) -> u64 {
        self.last_order
    }

    /// The paced time recorded for publish `order`, if it is still in the table.
    pub(crate) fn paced(&self, order: u64) -> Option<u64> {
        let (o, paced) = self.table[(order % MAX_WAITING as u64) as usize];
        (o == order && order != 0).then_some(paced)
    }

    /// Observes a frame first seen at a tick: records its paced time under `order`
    /// and lets the delay grow so that a frame like it would have been due no earlier
    /// than the tick it was first seen at. `waiting_limit` is the ring's limit of
    /// waiting frames (caps the delay to what the ring can hold). Returns the paced
    /// time.
    pub(crate) fn observe(&mut self, order: u64, timestamp: u64, waiting_limit: usize) -> u64 {
        let paced = self.track(timestamp);
        self.last_order = self.last_order.max(order);
        self.table[(order % MAX_WAITING as u64) as usize] = (order, paced);
        if let Some(previous) = self.last_tick {
            // The frame was not there at the previous tick, so its deadline must lie
            // after that tick: previous < paced + delay.
            if self.in_block == LATENESS_BLOCK {
                self.previous = self.current;
                self.current = (0, 0);
                self.in_block = 0;
            }
            self.current = top_two(self.current, previous.saturating_sub(paced));
            self.in_block += 1;
            // The second largest lateness of the window: one stalled delivery does
            // not set the delay for the rest of the session.
            let (_, second) = top_two(top_two(self.current, self.previous.0), self.previous.1);
            let cap = self.delay_cap(waiting_limit);
            let wanted = match second {
                0 => 0,
                late => late.saturating_add(DELAY_MARGIN_NS),
            };
            if wanted > cap {
                self.capped += 1;
            }
            let target = wanted.min(cap);
            if target >= self.delay {
                self.delay = target;
            } else {
                // Decays slowly toward the window's need (about 12 s half-life at
                // 30 fps), so a past stall does not cost latency for hours.
                self.delay -= (self.delay - target).div_ceil(DELAY_DECAY);
            }
        }
        self.max_delay = self.max_delay.max(self.delay);
        paced
    }

    /// Records the tick of a `take_due` call and the paced time of the frame it took,
    /// if any (after its frames were observed).
    pub(crate) fn end_tick(&mut self, tick: u64, taken: Option<u64>) {
        if let Some(previous) = self.last_tick
            && tick > previous
        {
            let interval = tick - previous;
            if self.tick_interval == 0 || interval < self.tick_interval {
                self.tick_interval = interval;
                self.wide_ticks = 0;
            } else if interval > self.tick_interval + self.tick_interval / 2 {
                // A missed tick is one wide interval; a slower canvas makes them all
                // wide, and then the band follows it.
                self.wide_ticks += 1;
                if self.wide_ticks >= WIDE_TICKS_TO_RESET {
                    self.tick_interval = interval;
                    self.wide_ticks = 0;
                }
            } else {
                self.wide_ticks = 0;
            }
        }
        self.last_slack = taken.map(|paced| {
            let deadline = i128::from(tick) - i128::from(self.delay);
            (deadline - i128::from(paced)).clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64
        });
        self.last_tick = Some(tick);
    }

    /// The latest paced time a frame may have to be shown at `tick` (ADR-0265 decision
    /// 5): `tick - delay`, moved by a hysteresis of an eighth of the tick interval
    /// while the frames sit near a deadline, so timestamp noise cannot flip a frame
    /// between two ticks. When the last frame taken was barely due, a frame slightly
    /// late is still taken; when it was due almost a whole tick early, a frame slightly
    /// early still waits.
    pub(crate) fn deadline(&self, tick: u64) -> u64 {
        let deadline = tick.saturating_sub(self.delay);
        let band = self.tick_interval / HYSTERESIS_FRACTION;
        match self.last_slack {
            Some(slack) if band > 0 && slack < band as i64 => deadline.saturating_add(band),
            Some(slack) if band > 0 && slack > (self.tick_interval - band) as i64 => {
                deadline.saturating_sub(band)
            }
            _ => deadline,
        }
    }

    /// The largest delay the ring can hold frames for: `limit - 1` periods, and at
    /// most [`MAX_DELAY_NS`].
    fn delay_cap(&self, waiting_limit: usize) -> u64 {
        match self.period() {
            Some(period) => {
                let frames = waiting_limit.saturating_sub(1) as u64;
                period.saturating_mul(frames).min(MAX_DELAY_NS)
            }
            None => 0,
        }
    }

    /// The paced time of the next timestamp (alpha-beta tracker, ADR-0265 decision 4).
    pub fn track(&mut self, timestamp: u64) -> u64 {
        let raw = i64::try_from(timestamp).unwrap_or(i64::MAX);
        if !self.started {
            self.started = true;
            self.restart(raw);
            self.last_paced = raw;
            return timestamp;
        }
        let delta = raw.saturating_sub(self.last_raw).max(1);
        if self.period == 0 {
            self.period = delta;
            self.units = 1;
            self.frames = 1;
            self.last_raw = raw;
            self.last_paced = raw;
            return timestamp;
        }
        let period = self.period;
        let n = ((delta + period / 2) / period).max(1);
        let paced = if n > MAX_GAP {
            self.restart(raw);
            raw
        } else {
            let predicted = self.last_paced.saturating_add(n.saturating_mul(period));
            let err = raw.saturating_sub(predicted);
            if err.abs() > period / 2 {
                // Too far from the track: follow the timestamp and measure again.
                self.restart(raw);
                raw
            } else {
                self.units += n;
                self.frames += 1;
                if self.frames < WARM_UP_FRAMES {
                    // Warm-up: the mean interval since the first frame.
                    self.period = ((raw - self.first_raw) / self.units).max(1);
                } else {
                    self.period = (self.period + err / PERIOD_GAIN).max(1);
                }
                predicted + err / PHASE_GAIN
            }
        };
        let paced = paced.max(self.last_paced.saturating_add(1));
        self.last_raw = raw;
        self.last_paced = paced;
        u64::try_from(paced).unwrap_or(0)
    }

    /// Starts a new track at `raw`, keeping the period estimate.
    fn restart(&mut self, raw: i64) {
        self.first_raw = raw;
        self.units = 0;
        self.frames = 0;
        self.last_raw = raw;
    }
}

/// `pair` (largest first) with `value` added, keeping the two largest.
fn top_two((first, second): (u64, u64), value: u64) -> (u64, u64) {
    if value > first {
        (value, first)
    } else {
        (first, second.max(value))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: u64 = 1_000_000;

    #[test]
    fn regular_timestamps_pace_to_themselves() {
        let mut p = FramePacing::new();
        let period = 33_333_333;
        for i in 0..200u64 {
            let t = 1_000 * MS + i * period;
            let paced = p.track(t);
            assert!(paced.abs_diff(t) < 1_000, "frame {i}: {paced} vs {t}");
        }
        assert!(p.period().is_some_and(|x| x.abs_diff(period) < 100));
    }

    #[test]
    fn jitter_is_smoothed() {
        let mut p = FramePacing::new();
        let period = 33_333_333i64;
        let mut seed = 7u64;
        let mut worst = 0i64;
        for i in 0..600i64 {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            let jitter = ((seed >> 33) % 6_000_000) as i64 - 3_000_000;
            let truth = 1_000_000_000 + i * period;
            let paced = p.track((truth + jitter) as u64) as i64;
            if i > 60 {
                // Paced intervals stay near the period: no frame crosses a tick.
                worst = worst.max((paced - truth).abs());
            }
        }
        assert!(worst < 2_500_000, "paced error {worst} ns");
    }

    #[test]
    fn a_gap_of_whole_periods_keeps_the_track() {
        let mut p = FramePacing::new();
        let period = 20 * MS;
        for i in 0..40 {
            p.track(i * period);
        }
        // Two frames lost by the OS.
        let paced = p.track(42 * period);
        assert!(paced.abs_diff(42 * period) < 10_000);
        assert!(p.period().is_some_and(|x| x.abs_diff(period) < 10_000));
    }

    #[test]
    fn a_jump_restarts_the_track_and_paced_times_increase() {
        let mut p = FramePacing::new();
        let mut last = 0;
        for i in 0..30 {
            last = p.track(i * 33 * MS);
        }
        let after = p.track(29 * 33 * MS + 400 * MS);
        assert_eq!(after, 29 * 33 * MS + 400 * MS);
        assert!(after > last);
        // A timestamp equal to the last one still gives a later paced time.
        let again = p.track(29 * 33 * MS + 400 * MS);
        assert!(again > after);
    }

    /// Feeds frames every 33 ms; frame `i` is seen `late(i)` ns after the previous
    /// tick (0 = on time). Returns the delay after each frame.
    fn feed(
        p: &mut FramePacing,
        frames: std::ops::RangeInclusive<u64>,
        late: impl Fn(u64) -> u64,
    ) -> Vec<u64> {
        let period = 33 * MS;
        frames
            .map(|i| {
                let paced_guess = 1_000 * MS + i * period;
                // The previous tick sits `late` after the frame's time.
                p.end_tick(paced_guess + late(i), None);
                p.observe(i, paced_guess, 3);
                p.delay()
            })
            .collect()
    }

    #[test]
    fn delay_follows_repeated_lateness_not_a_single_stall() {
        let mut p = FramePacing::new();
        // Every frame 4 ms late: the delay is 4 ms plus the margin.
        let delays = feed(&mut p, 1..=40, |_| 4 * MS);
        assert_eq!(delays.last().copied(), Some(4 * MS + DELAY_MARGIN_NS));
        // One 60 ms stall among on-time frames: ignored.
        let mut p = FramePacing::new();
        let delays = feed(&mut p, 1..=40, |i| if i == 20 { 60 * MS } else { 0 });
        assert!(delays.iter().all(|d| *d == 0), "{delays:?}");
    }

    #[test]
    fn delay_is_capped_and_decays_after_the_lateness_stops() {
        let mut p = FramePacing::new();
        let delays = feed(&mut p, 1..=40, |i| if i < 30 { 300 * MS } else { 0 });
        // Capped at (limit - 1) periods while frames are far too late.
        let cap = p.period().map_or(0, |x| 2 * x).min(MAX_DELAY_NS);
        assert_eq!(delays[28], cap);
        // Then it falls: the window still holds old lateness for up to 64 frames, after
        // which it decays toward 0.
        let mut more = feed(&mut p, 41..=6_040, |_| 0);
        let end = more.pop().unwrap_or(u64::MAX);
        assert!(end < MS, "delay {end} ns after the stall");
    }

    #[test]
    fn table_keeps_the_newest_orders() {
        let mut p = FramePacing::new();
        for order in 1..=40 {
            p.observe(order, order * 33 * MS, 3);
        }
        assert!(p.paced(40).is_some());
        assert!(p.paced(40 - MAX_WAITING as u64).is_none());
        assert!(p.paced(0).is_none());
        assert_eq!(p.last_order(), 40);
    }
}
