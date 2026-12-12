//! The sender-to-master clock map (ADR-0139 decision 11, ADR-0229 decision 7).
//!
//! Each frame carries the sender's capture time. The gap between that time and this
//! side's arrival time is the clock offset plus the network delay plus jitter. The
//! smallest gap of each second is the frame that met the least delay, so the map is
//! `gap(sender) = offset + drift * (sender - fit_at)`, refitted once a second: the
//! drift is a least-squares line through the minimums of the last 60 completed seconds
//! of the current delay level (bounded to +-500 ppm by default, minimums far above the
//! line left out; a median 5 ms off the map starts a new level), the offset the median
//! of the last 10 minimums carried along it. The map in use moves toward a new fit by
//! at most 1 ms per second of sender time, so a route change does not jump every
//! release time; a change above 50 ms is a resync, applied at once and counted. One
//! map serves picture and sound, so both keep their sync.

use rbs_core::time::Timestamp;

/// One slot per second of sender time.
const SLOT_NS: u64 = 1_000_000_000;
/// Seconds the fit looks back.
pub const FIT_SECONDS: usize = 60;
/// Largest drift the fit accepts, in parts per million.
pub const MAX_DRIFT_PPM: f64 = 500.0;
/// The map in use moves toward a new fit by at most this much per second.
pub const SLEW_NS_PER_S: f64 = 1_000_000.0;
/// A change larger than this is applied at once and counted as a resync.
pub const RESYNC_NS: f64 = 50_000_000.0;
/// A second's minimum this far above the first fit is left out of the drift fit.
const OUTLIER_NS: f64 = 10_000_000.0;
/// The offset is the median of this many most recent seconds.
const OFFSET_SLOTS: usize = 10;
/// A median this far from the map in use marks a new delay level.
const LEVEL_NS: f64 = 5_000_000.0;
/// The drift is fitted again only from this many seconds of one level.
const MIN_DRIFT_SLOTS: usize = 10;

/// Tunable parameters of [`ClockMap`] (ADR-0229 decision 7: constants change only
/// through the module's own parameters).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClockMapConfig {
    /// Largest drift the fit accepts, in parts per million.
    pub max_drift_ppm: f64,
    /// Maximum slew per second of sender time, in nanoseconds.
    pub slew_ns_per_s: f64,
    /// Step larger than this is applied at once and counted as a resync, in nanoseconds.
    pub resync_ns: f64,
    /// Second minimum this far above the first fit is excluded from the drift fit.
    pub outlier_ns: f64,
    /// Median this far from the map in use starts a new delay level.
    pub level_ns: f64,
    /// With `Some(n)`: when the last `n` per-second minimums are all more than
    /// `resync_ns` below the map in use, the map resyncs to their mean at once and
    /// forgets the older minimums (ADR-0243 decision 4). Only downward: a gap can
    /// shrink only through the sender's clock or a shorter path, while rising gaps may
    /// be congestion. `None` (the default, NDI): the median rule alone.
    pub fast_drop_seconds: Option<u8>,
}

impl ClockMapConfig {
    /// The guest-measured defaults reused by NDI (ADR-0229 decision 7).
    pub const DEFAULT: Self = Self {
        max_drift_ppm: MAX_DRIFT_PPM,
        slew_ns_per_s: SLEW_NS_PER_S,
        resync_ns: RESYNC_NS,
        outlier_ns: OUTLIER_NS,
        level_ns: LEVEL_NS,
        fast_drop_seconds: None,
    };

    /// The guest source's parameters: the defaults plus a downward jump found in 3 s
    /// (ADR-0243 decision 4).
    pub const GUEST: Self = Self {
        fast_drop_seconds: Some(3),
        ..Self::DEFAULT
    };
}

impl Default for ClockMapConfig {
    fn default() -> Self {
        Self::DEFAULT
    }
}

#[derive(Debug, Clone, Copy)]
struct Slot {
    /// The slot's second, counted from `base`.
    second: u64,
    /// The smallest gap (arrival - sender) seen in it, in nanoseconds.
    min_gap: i128,
}

/// A line `gap = offset + drift * (rel - at)`, with `rel` sender time from `base`.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Line {
    offset: f64,
    drift: f64,
    at: f64,
}

impl Line {
    fn gap(&self, rel: f64) -> f64 {
        self.offset + self.drift * (rel - self.at)
    }
}

/// Maps sender capture times to this side's master clock. Fixed memory: one ring of
/// [`FIT_SECONDS`] slots.
#[derive(Debug, Clone)]
pub struct ClockMap {
    config: ClockMapConfig,
    base: Option<u64>,
    /// The second frames are being collected in.
    current: u64,
    slots: [Option<Slot>; FIT_SECONDS],
    /// The map in use.
    applied: Option<Line>,
    /// The second of the last refit.
    last_closed: u64,
    /// The first second of the current delay level.
    level_from: u64,
    resyncs: u64,
    /// How far the map in use moved at the last refit, in nanoseconds (absolute).
    last_step_ns: f64,
}

impl Default for ClockMap {
    fn default() -> Self {
        Self::new()
    }
}

impl ClockMap {
    /// An empty map with [`ClockMapConfig::DEFAULT`], not valid.
    pub fn new() -> Self {
        Self::with_config(ClockMapConfig::DEFAULT)
    }

    /// An empty map with explicit parameters, not valid.
    pub fn with_config(config: ClockMapConfig) -> Self {
        Self {
            config,
            base: None,
            current: 0,
            slots: [None; FIT_SECONDS],
            applied: None,
            last_closed: 0,
            level_from: 0,
            resyncs: 0,
            last_step_ns: 0.0,
        }
    }

    /// Resets the map to its initial invalid state, keeping its configuration and
    /// resync count (e.g. when a track's sample rate changes mid-stream).
    pub fn reset(&mut self) {
        *self = Self {
            resyncs: self.resyncs,
            ..Self::with_config(self.config)
        };
    }

    /// Adds one frame's sender capture time and its arrival on this side's master
    /// clock. The caller has checked the capture time; a time before the first one
    /// starts the map over.
    pub fn observe(&mut self, sender_ns: u64, arrived: Timestamp) {
        let base = *self.base.get_or_insert(sender_ns);
        if sender_ns < base {
            *self = Self {
                resyncs: self.resyncs + 1,
                ..Self::with_config(self.config)
            };
            self.observe(sender_ns, arrived);
            return;
        }
        let second = (sender_ns - base) / SLOT_NS;
        if second > self.current {
            let closed = self.current;
            self.current = second;
            self.refit(closed);
        }
        let gap = i128::from(arrived.as_nanos()) - i128::from(sender_ns);
        let at = usize::try_from(second % FIT_SECONDS as u64).unwrap_or(0);
        match &mut self.slots[at] {
            Some(slot) if slot.second == second => slot.min_gap = slot.min_gap.min(gap),
            Some(slot) if slot.second > second => {} // older than the window
            entry => {
                *entry = Some(Slot {
                    second,
                    min_gap: gap,
                });
            }
        }
    }

    /// The map has a fit: at least one whole second of frames was seen.
    pub fn is_valid(&self) -> bool {
        self.applied.is_some()
    }

    /// The master time of a sender time, once valid.
    pub fn map(&self, sender_ns: u64) -> Option<Timestamp> {
        let line = self.applied?;
        let rel = sender_ns.checked_sub(self.base?)? as f64;
        // The gap is small next to the times, so the sum is exact in integers.
        let master = i128::from(sender_ns) + line.gap(rel).round() as i128;
        u64::try_from(master).ok().map(Timestamp::from_nanos)
    }

    /// The drift in use, in parts per million (positive: this side's clock runs fast).
    pub fn drift_ppm(&self) -> Option<f64> {
        self.applied.map(|l| l.drift * 1e6)
    }

    /// How often the map jumped instead of slewing.
    pub fn resyncs(&self) -> u64 {
        self.resyncs
    }

    /// How far the map in use moved at its last refit (once a second), in nanoseconds:
    /// below 0.5 ms the map is settled, above it slewing (ADR-0243 decision 3).
    pub fn last_step_ns(&self) -> f64 {
        self.last_step_ns
    }

    /// Fits the completed slots up to `closed` and moves the map in use toward it.
    fn refit(&mut self, closed: u64) {
        let oldest = closed.saturating_sub(FIT_SECONDS as u64 - 1);
        let live = |s: &&Slot| s.second >= oldest && s.second <= closed;
        let slots = || self.slots.iter().flatten().filter(live);
        let from = self.level_from.max(oldest);
        let level = || slots().filter(move |s| s.second >= from);
        let previous = self.applied.map(|l| l.drift);
        let cfg = self.config;
        let drift = match fit(level(), None, cfg) {
            Some(first) if level().count() >= MIN_DRIFT_SLOTS || previous.is_none() => {
                fit(level(), Some(first), cfg).unwrap_or(first).drift
            }
            _ => previous.unwrap_or(0.0),
        };
        let now = (closed as f64 + 1.0) * SLOT_NS as f64;
        let mut recent = [0.0_f64; OFFSET_SLOTS];
        let mut n = 0;
        for s in slots().filter(|s| s.second + OFFSET_SLOTS as u64 > closed) {
            let x = (s.second as f64 + 0.5) * SLOT_NS as f64;
            if n < OFFSET_SLOTS {
                recent[n] = s.min_gap as f64 + drift * (now - x);
                n += 1;
            }
        }
        let recent = &mut recent[..n];
        recent.sort_by(f64::total_cmp);
        let Some(&offset) = recent.get(n / 2) else {
            return;
        };
        let target = Line {
            offset,
            drift,
            at: now,
        };
        let elapsed = closed.saturating_sub(self.last_closed).max(1) as f64;
        self.last_closed = closed;
        let Some(applied) = self.applied else {
            self.applied = Some(target);
            return;
        };
        if let Some(offset) = self.fast_drop(closed, drift, now, applied.gap(now)) {
            self.resyncs += 1;
            self.last_step_ns = (offset - applied.gap(now)).abs();
            self.applied = Some(Line {
                offset,
                drift,
                at: now,
            });
            return;
        }
        let step = offset - applied.gap(now);
        if step.abs() > cfg.level_ns {
            self.level_from = (closed + 1).saturating_sub(OFFSET_SLOTS as u64 / 2);
        }
        if step.abs() > cfg.resync_ns {
            self.resyncs += 1;
            self.last_step_ns = step.abs();
            self.applied = Some(target);
            return;
        }
        let slew = cfg.slew_ns_per_s * elapsed;
        self.last_step_ns = step.clamp(-slew, slew).abs();
        self.applied = Some(Line {
            offset: applied.gap(now) + step.clamp(-slew, slew),
            drift,
            at: now,
        });
    }
}

impl ClockMap {
    /// The mean of the last `fast_drop_seconds` minimums (carried to `now`) when every
    /// one of them is more than `resync_ns` below `current`; the older slots are then
    /// dropped and a new level starts, so the next refit's median stays at the new
    /// level (one resync, not a jump back). Once a second, on the refit.
    fn fast_drop(&mut self, closed: u64, drift: f64, now: f64, current: f64) -> Option<f64> {
        let n = u64::from(self.config.fast_drop_seconds?);
        if n == 0 || closed + 1 < n {
            return None;
        }
        let first = closed + 1 - n;
        let mut sum = 0.0;
        for second in first..=closed {
            let at = usize::try_from(second % FIT_SECONDS as u64).unwrap_or(0);
            let slot = self.slots[at].filter(|s| s.second == second)?;
            let x = (second as f64 + 0.5) * SLOT_NS as f64;
            let carried = slot.min_gap as f64 + drift * (now - x);
            if current - carried <= self.config.resync_ns {
                return None;
            }
            sum += carried;
        }
        for slot in &mut self.slots {
            if slot.is_some_and(|s| s.second < first) {
                *slot = None;
            }
        }
        self.level_from = first;
        Some(sum / n as f64)
    }
}

/// A least-squares line through the slots' minimums at their centres; with `around`,
/// minimums more than `cfg.outlier_ns` above that line are left out.
fn fit<'a>(
    slots: impl Iterator<Item = &'a Slot>,
    around: Option<Line>,
    cfg: ClockMapConfig,
) -> Option<Line> {
    let (mut n, mut sx, mut sy, mut sxx, mut sxy) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for s in slots {
        let x = (s.second as f64 + 0.5) * SLOT_NS as f64;
        let y = s.min_gap as f64;
        if around.is_some_and(|l| y - l.gap(x) > cfg.outlier_ns) {
            continue;
        }
        n += 1.0;
        sx += x;
        sy += y;
        sxx += x * x;
        sxy += x * y;
    }
    if n == 0.0 {
        return None;
    }
    let spread = n * sxx - sx * sx;
    let limit = cfg.max_drift_ppm * 1e-6;
    let drift = if n >= 3.0 && spread > 0.0 {
        ((n * sxy - sx * sy) / spread).clamp(-limit, limit)
    } else {
        0.0
    };
    Some(Line {
        offset: sy / n,
        drift,
        at: sx / n,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A deterministic jitter source (xorshift).
    struct Noise(u64);

    impl Noise {
        fn next(&mut self, max_ns: u64) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0 % (max_ns + 1)
        }
    }

    fn at(i: u64) -> u64 {
        START + i * 1_000_000_000 / 30
    }
    const START: u64 = 5_000_000_000_000;
    const OFFSET: u64 = 70_000_000_000;
    const DELAY: u64 = 30_000_000;

    fn feed(m: &mut ClockMap, noise: &mut Noise, from: u64, to: u64, extra: u64) {
        for i in from..to {
            let s = at(i);
            let arrived = s + OFFSET + DELAY + extra + noise.next(40_000_000);
            m.observe(s, Timestamp::from_nanos(arrived));
        }
    }

    #[test]
    fn nothing_maps_until_a_whole_second_of_frames() {
        let mut m = ClockMap::new();
        let mut noise = Noise(7);
        feed(&mut m, &mut noise, 0, 30, 0);
        assert!(!m.is_valid());
        assert_eq!(m.map(START), None);
        feed(&mut m, &mut noise, 30, 31, 0);
        assert!(m.is_valid());
    }

    #[test]
    fn it_finds_offset_plus_least_delay_within_2_5_ms_in_ten_seconds() {
        let mut m = ClockMap::new();
        let mut noise = Noise(0x9E37_79B9_7F4A_7C15);
        feed(&mut m, &mut noise, 0, 300, 0);
        let s = at(300);
        let mapped = m.map(s).unwrap().as_nanos();
        let want = s + OFFSET + DELAY;
        let off = mapped.abs_diff(want);
        assert!(off < 2_500_000, "off by {off} ns");
    }

    #[test]
    fn it_follows_a_200_ppm_drift_for_an_hour_within_a_millisecond() {
        let mut m = ClockMap::new();
        let mut noise = Noise(0x2545_F491_4F6C_DD1D);
        let mut worst = 0_u64;
        let frames = 3600 * 30;
        for i in 0..frames {
            let s = at(i);
            let rel = s - START;
            let truth = s + OFFSET + DELAY + rel / 5_000;
            m.observe(s, Timestamp::from_nanos(truth + noise.next(2_000_000)));
            if i > 30 * 120 && i % 300 == 0 {
                let next = at(i + 1);
                let want = next + OFFSET + DELAY + (next - START) / 5_000;
                worst = worst.max(m.map(next).unwrap().as_nanos().abs_diff(want));
            }
        }
        assert!(worst < 1_000_000, "worst error {worst} ns");
        let ppm = m.drift_ppm().unwrap();
        assert!((ppm - 200.0).abs() < 20.0, "drift {ppm} ppm");
        assert_eq!(m.resyncs(), 0);
    }

    #[test]
    fn a_route_change_slews_and_a_large_one_resyncs() {
        let mut m = ClockMap::new();
        let mut noise = Noise(11);
        feed(&mut m, &mut noise, 0, 900, 0);
        let probe = at(900);
        let before = m.map(probe).unwrap().as_nanos();
        feed(&mut m, &mut noise, 900, 1200, 20_000_000);
        let after = m.map(probe).unwrap().as_nanos();
        let moved = after.abs_diff(before);
        assert!(
            (2_000_000..=8_000_000).contains(&moved),
            "moved {moved} ns in 10 s"
        );
        assert_eq!(m.resyncs(), 0);
        feed(&mut m, &mut noise, 1200, 1800, 20_000_000);
        let mut worst = 0_u64;
        for second in 60..90_u64 {
            feed(
                &mut m,
                &mut noise,
                second * 30,
                second * 30 + 30,
                20_000_000,
            );
            let s = at(second * 30 + 30);
            let want = s + OFFSET + DELAY + 20_000_000;
            worst = worst.max(m.map(s).unwrap().as_nanos().abs_diff(want));
        }
        assert!(
            worst < 3_000_000,
            "worst {worst} ns while the fit carries the step"
        );
        feed(&mut m, &mut noise, 2700, 4200, 20_000_000);
        let s = at(4200);
        let off = m
            .map(s)
            .unwrap()
            .as_nanos()
            .abs_diff(s + OFFSET + DELAY + 20_000_000);
        assert!(off < 2_500_000, "off by {off} ns 110 s after the change");
        assert!(m.drift_ppm().unwrap().abs() < 30.0, "{:?}", m.drift_ppm());
        let mut big = ClockMap::new();
        feed(&mut big, &mut noise, 0, 900, 0);
        feed(&mut big, &mut noise, 900, 4000, 2_000_000_000);
        assert_eq!(big.resyncs(), 1);
        let s = at(4000);
        let off = big
            .map(s)
            .unwrap()
            .as_nanos()
            .abs_diff(s + OFFSET + DELAY + 2_000_000_000);
        assert!(off < 5_000_000, "off by {off} ns");
    }

    #[test]
    fn one_far_off_second_does_not_move_the_map() {
        let mut m = ClockMap::new();
        let mut noise = Noise(5);
        feed(&mut m, &mut noise, 0, 600, 0);
        let probe = at(600);
        let before = m.map(probe).unwrap().as_nanos();
        feed(&mut m, &mut noise, 600, 630, 300_000_000);
        feed(&mut m, &mut noise, 630, 700, 0);
        let after = m.map(probe).unwrap().as_nanos();
        assert!(
            after.abs_diff(before) < 1_000_000,
            "moved {} ns",
            after.abs_diff(before)
        );
        assert_eq!(m.resyncs(), 0);
    }

    #[test]
    fn the_drift_is_bounded_and_a_restarted_sender_starts_over() {
        let mut m = ClockMap::new();
        for i in 0..20 {
            let s = START + i * SLOT_NS;
            m.observe(s, Timestamp::from_nanos(s + OFFSET + i * 1_000_000));
        }
        assert!((m.drift_ppm().unwrap() - MAX_DRIFT_PPM).abs() < 1e-6);
        m.observe(1_000, Timestamp::from_nanos(OFFSET));
        assert!(!m.is_valid(), "a sender time before the base starts over");
        assert_eq!(m.resyncs(), 1);
    }

    /// ADR-0229 decision 7: NDI over Wi-Fi/TCP can stall for ~200 ms and then deliver a
    /// burst of buffered frames back-to-back. The default constants stay steady without
    /// resyncing or tilting the drift.
    #[test]
    fn ndi_tcp_stall_and_burst_keeps_the_map_steady() {
        let mut m = ClockMap::new();
        let mut noise = Noise(0x517C_C1B7_2722_0A95);
        // 30 s of steady 60 fps NDI.
        for i in 0..1800_u64 {
            let s = START + i * 1_000_000_000 / 60;
            let arrived = s + OFFSET + DELAY + noise.next(5_000_000);
            m.observe(s, Timestamp::from_nanos(arrived));
        }
        let probe = START + 1800 * 1_000_000_000 / 60;
        let before = m.map(probe).unwrap().as_nanos();
        // A 250 ms TCP stall: 15 frames arrive in a tight 1 ms burst right after the stall,
        // then normal 60 fps resumes for 10 s.
        let stall_release = START + 1815 * 1_000_000_000 / 60 + OFFSET + DELAY;
        for i in 1800..1815_u64 {
            let s = START + i * 1_000_000_000 / 60;
            let burst_arrived = stall_release + (i - 1800) * 60_000;
            m.observe(s, Timestamp::from_nanos(burst_arrived));
        }
        for i in 1815..2400_u64 {
            let s = START + i * 1_000_000_000 / 60;
            let arrived = s + OFFSET + DELAY + noise.next(5_000_000);
            m.observe(s, Timestamp::from_nanos(arrived));
        }
        let after = m.map(probe).unwrap().as_nanos();
        assert!(
            after.abs_diff(before) < 2_000_000,
            "stall burst shifted map by {} ns",
            after.abs_diff(before)
        );
        assert_eq!(m.resyncs(), 0);
        assert!(m.drift_ppm().unwrap().abs() < 25.0, "{:?}", m.drift_ppm());
    }

    /// The second (counted from the start) in which the map first lands within
    /// `tol_ns` of `want_extra` and stays there to `to_second`.
    fn settles(
        m: &mut ClockMap,
        noise: &mut Noise,
        from_second: u64,
        to_second: u64,
        extra: u64,
        tol_ns: u64,
    ) -> Option<u64> {
        let mut since = None;
        for second in from_second..to_second {
            feed(m, noise, second * 30, second * 30 + 30, extra);
            let s = at(second * 30 + 30);
            let off = m
                .map(s)
                .unwrap()
                .as_nanos()
                .abs_diff(s + OFFSET + DELAY + extra);
            if off < tol_ns {
                since.get_or_insert(second);
            } else {
                since = None;
            }
        }
        since
    }

    #[test]
    fn a_guest_map_follows_a_downward_clock_jump_in_three_seconds() {
        let mut m = ClockMap::with_config(ClockMapConfig::GUEST);
        let mut noise = Noise(23);
        feed(&mut m, &mut noise, 0, 30 * 30, 200_000_000);
        let resyncs = m.resyncs();
        let since = settles(&mut m, &mut noise, 30, 90, 0, 3_000_000).expect("settled");
        assert!(since <= 30 + 4, "settled {} s after the jump", since - 30);
        assert_eq!(m.resyncs(), resyncs + 1, "one resync, no jump back");
    }

    #[test]
    fn the_default_map_keeps_the_median_rule_for_a_downward_jump() {
        let mut m = ClockMap::new();
        let mut noise = Noise(23);
        feed(&mut m, &mut noise, 0, 30 * 30, 200_000_000);
        let since = settles(&mut m, &mut noise, 30, 90, 0, 3_000_000).expect("settled");
        assert!(
            since >= 30 + 5,
            "NDI default unchanged: settled after {} s",
            since - 30
        );
    }

    #[test]
    fn a_guest_map_does_not_fast_resync_on_rising_congestion() {
        let mut m = ClockMap::with_config(ClockMapConfig::GUEST);
        let mut noise = Noise(29);
        feed(&mut m, &mut noise, 0, 30 * 30, 0);
        let probe = at(30 * 30);
        let before = m.map(probe).unwrap().as_nanos();
        feed(&mut m, &mut noise, 30 * 30, 34 * 30, 100_000_000);
        let after = m.map(probe).unwrap().as_nanos();
        assert!(
            after.abs_diff(before) < 5_000_000,
            "moved {} ns in 4 s of congestion",
            after.abs_diff(before)
        );
        assert_eq!(m.resyncs(), 0);
    }

    #[test]
    fn two_low_seconds_do_not_fast_resync_a_guest_map() {
        let mut m = ClockMap::with_config(ClockMapConfig::GUEST);
        let mut noise = Noise(31);
        feed(&mut m, &mut noise, 0, 30 * 30, 200_000_000);
        feed(&mut m, &mut noise, 30 * 30, 32 * 30, 0);
        feed(&mut m, &mut noise, 32 * 30, 40 * 30, 200_000_000);
        assert_eq!(m.resyncs(), 0);
    }
}
