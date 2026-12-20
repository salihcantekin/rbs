//! Timestamp-based packet delivery (TSBPD, SRT draft section 4.5) as libsrt does
//! it: each packet is released at the peer's start time on our clock, plus its
//! timestamp, plus the latency, plus the tracked drift. Timestamps are 32-bit
//! microseconds that wrap every 71.6 minutes; they are unwrapped against the
//! newest one seen. Drift is the mean of 1000 samples (the arrival of an ACKACK
//! against its timestamp, corrected by the change of RTT since the first sample);
//! when it passes 5 ms the excess moves the time base, as libsrt's `DriftTracer`.

use std::time::Duration;

/// Samples per drift update (`TSBPD_DRIFT_MAX_SAMPLES`).
pub(crate) const DRIFT_SAMPLES: u32 = 1000;
/// Drift kept in the drift term; more moves the base (`TSBPD_DRIFT_MAX_VALUE`).
pub(crate) const DRIFT_MAX_US: i64 = 5000;
/// A drift sample further than this from the current drift is ignored: an ACKACK
/// whose timestamp is wrong (a forged or damaged packet) must not move the time base.
pub(crate) const DRIFT_SAMPLE_LIMIT_US: i64 = 1_000_000;

/// The TSBPD clock of one connection. Local times are microseconds on the
/// receiver's monotonic clock (the `now` of the state machine).
#[derive(Debug, Clone)]
pub(crate) struct Tsbpd {
    /// The peer's timestamp 0 on our clock (microseconds, may be negative).
    base_us: i64,
    latency_us: i64,
    /// The newest unwrapped timestamp.
    newest: i64,
    drift_us: i64,
    sum: i64,
    count: u32,
    first_rtt_us: Option<i64>,
    /// How often the excess drift moved the base.
    pub base_moves: u64,
    /// Drift samples ignored for being off by more than [`DRIFT_SAMPLE_LIMIT_US`].
    pub ignored_samples: u64,
}

impl Tsbpd {
    /// The clock of a connection whose handshake with timestamp `peer_ts` arrived
    /// at `now`.
    pub(crate) fn new(now: Duration, peer_ts: u32, latency: Duration) -> Self {
        Self {
            base_us: micros(now) - i64::from(peer_ts),
            latency_us: micros(latency),
            newest: i64::from(peer_ts),
            drift_us: 0,
            sum: 0,
            count: 0,
            first_rtt_us: None,
            base_moves: 0,
            ignored_samples: 0,
        }
    }

    /// Unwraps a 32-bit timestamp to the one nearest the newest seen, without
    /// keeping it.
    pub(crate) fn peek(&self, ts: u32) -> i64 {
        self.newest + i64::from(ts.wrapping_sub(self.newest as u32) as i32)
    }

    /// Unwraps a 32-bit timestamp to the one nearest the newest seen, and keeps
    /// the newest.
    pub(crate) fn unwrap(&mut self, ts: u32) -> i64 {
        let near = self.newest as u32;
        let t = self.newest + i64::from(ts.wrapping_sub(near) as i32);
        if t > self.newest {
            self.newest = t;
        }
        t
    }

    /// The release time (our clock, microseconds) of a packet with unwrapped
    /// timestamp `ts`.
    pub(crate) fn release_us(&self, ts: i64) -> i64 {
        self.base_us + ts + self.latency_us + self.drift_us
    }

    /// Adds a drift sample: an ACKACK with timestamp `ts` arrived at `now`, with
    /// the RTT sample it gave. The timestamp is only peeked: a control packet never
    /// moves the newest data timestamp, so an ACKACK far ahead cannot put later data
    /// one 2^32 wrap off. A sample off by more than [`DRIFT_SAMPLE_LIMIT_US`] is
    /// ignored.
    pub(crate) fn drift_sample(&mut self, now: Duration, ts: u32, rtt: Duration) {
        let ts = self.peek(ts);
        let rtt = micros(rtt);
        let first = *self.first_rtt_us.get_or_insert(rtt);
        let sample = micros(now)
            .saturating_sub(self.base_us.saturating_add(ts))
            .saturating_sub((rtt - first) / 2);
        if sample.saturating_sub(self.drift_us).abs() > DRIFT_SAMPLE_LIMIT_US {
            self.ignored_samples += 1;
            return;
        }
        self.sum += sample;
        self.count += 1;
        if self.count < DRIFT_SAMPLES {
            return;
        }
        let mut drift = self.sum / i64::from(self.count);
        self.sum = 0;
        self.count = 0;
        if drift.abs() > DRIFT_MAX_US {
            let over = drift - drift.signum() * DRIFT_MAX_US;
            self.base_us += over;
            drift -= over;
            self.base_moves += 1;
        }
        self.drift_us = drift;
    }

    #[cfg(test)]
    pub(crate) fn drift_us(&self) -> i64 {
        self.drift_us
    }
}

pub(crate) fn micros(d: Duration) -> i64 {
    i64::try_from(d.as_micros()).unwrap_or(i64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamps_unwrap_across_32_bits() {
        let mut t = Tsbpd::new(Duration::ZERO, u32::MAX - 1000, Duration::from_millis(120));
        assert_eq!(t.unwrap(u32::MAX - 10), i64::from(u32::MAX) - 10);
        assert_eq!(t.unwrap(5), (1_i64 << 32) + 5, "crossed the wrap");
        // A late retransmission from before the wrap stays before it.
        assert_eq!(t.unwrap(u32::MAX - 500), i64::from(u32::MAX) - 500);
        assert_eq!(t.unwrap(100), (1_i64 << 32) + 100);
    }

    #[test]
    fn release_is_base_plus_timestamp_plus_latency() {
        let mut t = Tsbpd::new(
            Duration::from_secs(10),
            2_000_000,
            Duration::from_millis(200),
        );
        let ts = t.unwrap(2_500_000);
        assert_eq!(t.release_us(ts), 10_000_000 + 500_000 + 200_000);
    }

    #[test]
    fn drift_beyond_5_ms_moves_the_base() {
        let mut t = Tsbpd::new(Duration::ZERO, 0, Duration::ZERO);
        let rtt = Duration::from_millis(10);
        // Arrivals 7 ms later than the timestamps say (a slow sender clock).
        for i in 0..DRIFT_SAMPLES {
            let ts = i * 1000;
            t.drift_sample(Duration::from_micros(u64::from(ts) + 7000), ts, rtt);
        }
        assert_eq!(t.drift_us(), DRIFT_MAX_US);
        assert_eq!(t.base_moves, 1);
        assert_eq!(t.release_us(0), 7000, "2 ms in the base, 5 ms as drift");
        // Small drift stays in the drift term.
        let mut t = Tsbpd::new(Duration::ZERO, 0, Duration::ZERO);
        for i in 0..DRIFT_SAMPLES {
            let ts = i * 1000;
            t.drift_sample(Duration::from_micros(u64::from(ts) + 3000), ts, rtt);
        }
        assert_eq!((t.drift_us(), t.base_moves), (3000, 0));
    }

    #[test]
    fn an_ackack_far_ahead_neither_moves_newest_nor_the_drift() {
        let mut t = Tsbpd::new(Duration::ZERO, 0, Duration::from_millis(120));
        let rtt = Duration::from_millis(10);
        assert_eq!(t.unwrap(1_000_000), 1_000_000);
        // An ACKACK stamped 2^31 - 1 µs ahead (35 minutes), arriving now.
        let ahead = 1_000_000_u32 + (1 << 31) - 1;
        t.drift_sample(Duration::from_secs(1), ahead, rtt);
        assert_eq!(t.ignored_samples, 1);
        // Data after it still unwraps near the data before it, not one wrap off.
        assert_eq!(t.unwrap(1_100_000), 1_100_000);
        assert_eq!(t.release_us(1_100_000), 1_100_000 + 120_000);
        // A thousand such samples never reach the drift.
        for _ in 0..DRIFT_SAMPLES {
            t.drift_sample(Duration::from_secs(1), ahead, rtt);
        }
        assert_eq!((t.drift_us(), t.base_moves), (0, 0));
        // An ACKACK far behind is ignored too.
        t.drift_sample(
            Duration::from_secs(1),
            1_100_000_u32.wrapping_sub(5_000_000),
            rtt,
        );
        assert_eq!(t.ignored_samples, 1 + u64::from(DRIFT_SAMPLES) + 1);
    }
}
