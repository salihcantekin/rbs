//! The SRT source's timing (spec `srt-source.md`, worker steps 4 and 5): the release
//! time of each input byte, the stream-to-master clock map fitted on PCRs, and the
//! windowed minimum slack that gives the pull. Fixed memory; no allocation after
//! construction except the release log's ring, reserved up front.

use std::collections::VecDeque;
use std::time::Duration;

use rbs_core::time::Timestamp;

use crate::timeline::clock_map::{ClockMap, ClockMapConfig};

/// 90 kHz ticks to nanoseconds.
pub fn ticks_90k_ns(ticks: i64) -> i128 {
    i128::from(ticks) * 100_000 / 9
}

/// 27 MHz ticks to nanoseconds.
pub fn ticks_27m_ns(ticks: i64) -> i128 {
    i128::from(ticks) * 1000 / 27
}

fn ts(ns: i128) -> Option<Timestamp> {
    u64::try_from(ns).ok().map(Timestamp::from_nanos)
}

/// Chunks remembered for release lookups: more than a second of 40 Mbit/s in 1316-byte
/// chunks.
const RELEASE_LOG: usize = 8192;

/// The release time of every recent input chunk, by the input offset just past it.
#[derive(Debug)]
pub struct ReleaseLog {
    chunks: VecDeque<(u64, Timestamp)>,
}

impl Default for ReleaseLog {
    fn default() -> Self {
        Self {
            chunks: VecDeque::with_capacity(RELEASE_LOG),
        }
    }
}

impl ReleaseLog {
    /// A chunk ending at input offset `end` was released at `release`.
    pub fn push(&mut self, end: u64, release: Timestamp) {
        if self.chunks.len() == RELEASE_LOG {
            self.chunks.pop_front();
        }
        self.chunks.push_back((end, release));
    }

    /// The release time of the chunk that carried the byte just before `offset` (the
    /// last chunk of a unit that ends at `offset`); the newest release when it is no
    /// longer remembered.
    pub fn release_of(&self, offset: u64) -> Option<Timestamp> {
        let at = self.chunks.partition_point(|(end, _)| *end < offset);
        self.chunks
            .get(at)
            .or_else(|| self.chunks.back())
            .map(|(_, r)| *r)
    }

    /// Forgets every chunk.
    pub fn clear(&mut self) {
        self.chunks.clear();
    }
}

/// Maps 90 kHz stream time to the master clock, fitted on (PCR, release) pairs. Until
/// the [`ClockMap`] has a fit (a whole second of PCRs), the smallest gap seen so far
/// stands in, so the first pictures need not wait a second.
#[derive(Debug, Clone)]
pub struct StreamClock {
    map: ClockMap,
    /// The smallest `release - pcr` seen since the last reset, in nanoseconds.
    min_gap: Option<i128>,
}

impl Default for StreamClock {
    fn default() -> Self {
        Self {
            map: ClockMap::with_config(ClockMapConfig::DEFAULT),
            min_gap: None,
        }
    }
}

impl StreamClock {
    /// A PCR (27 MHz) carried by a chunk released at `release`.
    pub fn observe(&mut self, pcr: i64, release: Timestamp) {
        let ns = ticks_27m_ns(pcr);
        let Ok(sender) = u64::try_from(ns) else {
            return;
        };
        let gap = i128::from(release.as_nanos()) - ns;
        self.min_gap = Some(self.min_gap.map_or(gap, |g| g.min(gap)));
        self.map.observe(sender, release);
    }

    /// The master time of a 90 kHz stream time; `None` before the first PCR.
    pub fn map(&self, ticks: i64) -> Option<Timestamp> {
        let ns = ticks_90k_ns(ticks);
        if let Ok(sender) = u64::try_from(ns)
            && let Some(t) = self.map.map(sender)
        {
            return Some(t);
        }
        ts(ns + self.min_gap?)
    }

    /// Forgets the fit (a discontinuity or a new connection).
    pub fn reset(&mut self) {
        self.map.reset();
        self.min_gap = None;
    }

    /// How often the fit jumped.
    pub fn resyncs(&self) -> u64 {
        self.map.resyncs()
    }
}

/// Seconds the slack minimum looks back.
const SLACK_SECONDS: usize = 10;

/// The windowed minimum of the slack (`mapped(DTS) - release of the last chunk`), one
/// slot per second of master time, as [`ClockMap`] keeps its per-second minimums.
#[derive(Debug, Clone, Default)]
pub struct SlackWindow {
    slots: [Option<(u64, i64)>; SLACK_SECONDS],
}

impl SlackWindow {
    /// One access unit's slack in nanoseconds (may be negative), measured at `at`.
    pub fn observe(&mut self, at: Timestamp, slack_ns: i64) {
        let second = at.as_nanos() / 1_000_000_000;
        let i = (second % SLACK_SECONDS as u64) as usize;
        match &mut self.slots[i] {
            Some((s, min)) if *s == second => *min = (*min).min(slack_ns),
            slot => *slot = Some((second, slack_ns)),
        }
    }

    /// The smallest slack of the last [`SLACK_SECONDS`] seconds before `now`.
    pub fn minimum(&self, now: Timestamp) -> Option<i64> {
        let second = now.as_nanos() / 1_000_000_000;
        let oldest = second.saturating_sub(SLACK_SECONDS as u64 - 1);
        self.slots
            .iter()
            .flatten()
            .filter(|(s, _)| *s >= oldest && *s <= second)
            .map(|(_, m)| *m)
            .min()
    }

    /// Forgets every slot.
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

/// How fast the pull may grow (pictures earlier) per second of master time; it shrinks
/// at once, since a smaller pull only adds latency.
pub const PULL_SLEW_PER_S: Duration = Duration::from_millis(5);

/// The pull: `max(S - H, 0)`, growing at most [`PULL_SLEW_PER_S`] and shrinking at once.
#[derive(Debug, Clone, Copy, Default)]
pub struct Pull {
    applied: Option<(i64, Timestamp)>,
}

impl Pull {
    /// Moves toward `max(slack - hold, 0)` at `now`; returns the pull in nanoseconds.
    pub fn update(&mut self, slack_min_ns: i64, hold: Duration, now: Timestamp) -> i64 {
        let target = (slack_min_ns - hold.as_nanos() as i64).max(0);
        let next = match self.applied {
            Some((p, at)) if target > p => {
                let dt = now.saturating_since(at).as_secs_f64();
                let step = (PULL_SLEW_PER_S.as_nanos() as f64 * dt) as i64;
                p + (target - p).min(step)
            }
            _ => target,
        };
        self.applied = Some((next, now));
        next
    }

    /// The pull in use, once set.
    pub fn get(&self) -> Option<i64> {
        self.applied.map(|(p, _)| p)
    }

    /// Forgets it.
    pub fn reset(&mut self) {
        self.applied = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(ms: u64) -> Timestamp {
        Timestamp::from_nanos(ms * 1_000_000)
    }

    #[test]
    fn a_unit_takes_the_release_of_its_last_chunk() {
        let mut log = ReleaseLog::default();
        log.push(1316, at(10));
        log.push(2632, at(15));
        log.push(3948, at(20));
        assert_eq!(log.release_of(1), Some(at(10)));
        assert_eq!(log.release_of(1316), Some(at(10)));
        assert_eq!(log.release_of(1317), Some(at(15)));
        assert_eq!(log.release_of(3948), Some(at(20)));
        assert_eq!(log.release_of(9999), Some(at(20)));
    }

    #[test]
    fn the_clock_maps_before_a_fit_with_the_least_gap() {
        let mut c = StreamClock::default();
        assert_eq!(c.map(0), None);
        // PCR 27 MHz of 1 s released at 5 s, then a later one with more delay.
        c.observe(27_000_000, at(5_000));
        c.observe(27_000_000 * 2, at(6_010));
        // 90 kHz 1.5 s maps to 5.5 s.
        assert_eq!(c.map(135_000), Some(at(5_500)));
    }

    #[test]
    fn the_slack_minimum_forgets_old_seconds() {
        let mut w = SlackWindow::default();
        w.observe(at(1_000), 50_000_000);
        w.observe(at(1_500), 30_000_000);
        w.observe(at(5_000), 80_000_000);
        assert_eq!(w.minimum(at(5_000)), Some(30_000_000));
        assert_eq!(w.minimum(at(11_000)), Some(80_000_000));
        assert_eq!(w.minimum(at(20_000)), None);
    }

    #[test]
    fn the_pull_shrinks_at_once_and_grows_slowly() {
        let mut p = Pull::default();
        let h = Duration::from_millis(20);
        assert_eq!(p.update(700_000_000, h, at(0)), 680_000_000);
        assert_eq!(p.update(500_000_000, h, at(100)), 480_000_000);
        // Grows by at most 5 ms per second.
        assert_eq!(p.update(700_000_000, h, at(1_100)), 485_000_000);
        assert_eq!(p.update(10_000_000, h, at(1_200)), 0);
    }
}
