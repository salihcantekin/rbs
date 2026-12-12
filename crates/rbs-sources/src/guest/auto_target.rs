//! The automatic jitter target (ADR-0243 decision 3; spec `guest-source.md`).
//!
//! Every frame's lateness (its arrival past its mapped master time) is kept as the
//! largest value per second for the last [`WINDOW_SECONDS`] seconds. The wanted target
//! is the maximum of those plus [`MARGIN`], within [`RANGE`]. A frame later than the
//! current target raises it at once to the wanted value; the target falls at most
//! [`FALL_PER_SECOND`] a second, and not in a second in which the clock map moved more
//! than [`SETTLED_STEP`] (the map slewing). For [`QUIET_AFTER_RESYNC`] after a clock
//! map resync no lateness is taken, so one sender clock jump is not counted again as
//! network delay. Fixed memory; per frame one compare and one max, the rest once a
//! second.

use std::time::Duration;

use rbs_core::time::Timestamp;

/// Seconds of per-second maximums the wanted target looks at.
pub const WINDOW_SECONDS: usize = 10;
/// Added to the largest lateness.
pub const MARGIN: Duration = Duration::from_millis(20);
/// The smallest and largest automatic target.
pub const RANGE: (Duration, Duration) = (Duration::from_millis(60), Duration::from_millis(400));
/// The target falls at most this much per second.
pub const FALL_PER_SECOND: Duration = Duration::from_micros(500);
/// A clock map step at or below this is a settled map.
pub const SETTLED_STEP: Duration = Duration::from_micros(500);
/// Lateness is ignored this long after a clock map resync.
pub const QUIET_AFTER_RESYNC: Duration = Duration::from_secs(3);
/// The target an automatic buffer starts with.
pub const START: Duration = Duration::from_millis(150);

const SECOND_NS: u64 = 1_000_000_000;

/// The automatic target of one guest source (sound and picture share it).
#[derive(Debug, Clone)]
pub struct AutoTarget {
    target: Duration,
    /// Largest lateness per second, in nanoseconds, by `second % WINDOW_SECONDS`.
    maxima: [u64; WINDOW_SECONDS],
    /// The second (of `now`) being collected.
    second: Option<u64>,
    resyncs_seen: u64,
    quiet_until: Option<Timestamp>,
    rises: u64,
}

impl Default for AutoTarget {
    fn default() -> Self {
        Self::new()
    }
}

impl AutoTarget {
    /// A target starting at [`START`].
    pub fn new() -> Self {
        Self {
            target: START,
            maxima: [0; WINDOW_SECONDS],
            second: None,
            resyncs_seen: 0,
            quiet_until: None,
            rises: 0,
        }
    }

    /// The current target.
    pub fn target(&self) -> Duration {
        self.target
    }

    /// How often the target rose.
    pub fn rises(&self) -> u64 {
        self.rises
    }

    /// One frame that arrived at `now`, `late` past its mapped master time. The clock
    /// map's resync count and last step come with it. Returns the new target when it
    /// changed.
    pub fn observe(
        &mut self,
        now: Timestamp,
        late: Duration,
        map_resyncs: u64,
        map_step_ns: f64,
    ) -> Option<Duration> {
        let before = self.target;
        if map_resyncs != self.resyncs_seen {
            self.resyncs_seen = map_resyncs;
            self.quiet_until = Some(now + QUIET_AFTER_RESYNC);
        }
        let second = now.as_nanos() / SECOND_NS;
        match self.second {
            None => self.second = Some(second),
            Some(current) if second > current => {
                self.roll(current, second, map_step_ns);
            }
            Some(_) => {}
        }
        if self.quiet_until.is_some_and(|t| now < t) {
            return (self.target != before).then_some(self.target);
        }
        self.quiet_until = None;
        let late_ns = u64::try_from(late.as_nanos()).unwrap_or(u64::MAX);
        let at = (second % WINDOW_SECONDS as u64) as usize;
        self.maxima[at] = self.maxima[at].max(late_ns);
        if late > self.target {
            let wanted = self.wanted();
            if wanted > self.target {
                self.target = wanted;
                self.rises += 1;
            }
        }
        (self.target != before).then_some(self.target)
    }

    /// The maximum of the window plus the margin, within the range.
    fn wanted(&self) -> Duration {
        let max = self.maxima.iter().copied().max().unwrap_or(0);
        (Duration::from_nanos(max) + MARGIN).clamp(RANGE.0, RANGE.1)
    }

    /// Closes the seconds from `current` to `second`: clears the slots that start
    /// again and lets the target fall.
    fn roll(&mut self, current: u64, second: u64, map_step_ns: f64) {
        let passed = second - current;
        for s in (current + 1)..=second.min(current + WINDOW_SECONDS as u64) {
            self.maxima[(s % WINDOW_SECONDS as u64) as usize] = 0;
        }
        self.second = Some(second);
        let settled = map_step_ns <= SETTLED_STEP.as_nanos() as f64;
        let wanted = self.wanted();
        if settled && wanted < self.target {
            let fall = FALL_PER_SECOND * u32::try_from(passed).unwrap_or(u32::MAX);
            self.target = self.target.saturating_sub(fall).max(wanted);
        }
        self.target = self.target.clamp(RANGE.0, RANGE.1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: u64 = 1_000_000;

    fn at_ms(ms: u64) -> Timestamp {
        Timestamp::from_nanos(1_000 * SECOND_NS + ms * MS)
    }

    /// 50 frames a second for `seconds` from `from_s`, each `late_ms` late.
    fn run(a: &mut AutoTarget, from_s: u64, seconds: u64, late_ms: u64, resyncs: u64, step: f64) {
        for i in 0..seconds * 50 {
            let t = at_ms(from_s * 1000 + i * 20);
            a.observe(t, Duration::from_millis(late_ms), resyncs, step);
        }
    }

    #[test]
    fn a_quiet_network_falls_slowly_to_the_floor() {
        let mut a = AutoTarget::new();
        run(&mut a, 0, 60, 5, 0, 0.0);
        let after_60 = a.target();
        assert!(
            after_60 <= START - Duration::from_millis(29),
            "{after_60:?}"
        );
        assert!(
            after_60 >= START - Duration::from_millis(31),
            "{after_60:?}"
        );
        run(&mut a, 60, 200, 5, 0, 0.0);
        assert_eq!(a.target(), RANGE.0);
        assert_eq!(a.rises(), 0);
    }

    #[test]
    fn a_late_frame_raises_the_target_at_once() {
        let mut a = AutoTarget::new();
        run(&mut a, 0, 5, 10, 0, 0.0);
        let t = at_ms(5_000);
        let changed = a.observe(t, Duration::from_millis(230), 0, 0.0);
        assert_eq!(changed, Some(Duration::from_millis(250)));
        assert_eq!(a.rises(), 1);
        // Smaller late frames after it do not raise it again.
        run(&mut a, 5, 1, 200, 0, 0.0);
        assert_eq!(a.rises(), 1);
    }

    #[test]
    fn the_rise_is_capped_and_the_fall_waits_out_the_window() {
        let mut a = AutoTarget::new();
        run(&mut a, 0, 1, 900, 0, 0.0);
        assert_eq!(a.target(), RANGE.1);
        run(&mut a, 1, 9, 10, 0, 0.0);
        assert_eq!(a.target(), RANGE.1, "the spike is still in the window");
        run(&mut a, 10, 20, 10, 0, 0.0);
        let t = a.target();
        assert!(
            t < RANGE.1 && t >= RANGE.1 - Duration::from_millis(11),
            "{t:?}"
        );
    }

    #[test]
    fn it_does_not_fall_while_the_clock_map_slews() {
        let mut a = AutoTarget::new();
        run(&mut a, 0, 30, 5, 0, 1_000_000.0);
        assert_eq!(a.target(), START);
    }

    #[test]
    fn lateness_after_a_resync_is_ignored_for_three_seconds() {
        let mut a = AutoTarget::new();
        run(&mut a, 0, 5, 5, 0, 0.0);
        run(&mut a, 5, 2, 300, 1, 0.0);
        assert_eq!(a.rises(), 0, "a clock jump is not network delay");
        run(&mut a, 8, 1, 300, 1, 0.0);
        assert_eq!(a.rises(), 1, "lateness counts again after 3 s");
    }
}
