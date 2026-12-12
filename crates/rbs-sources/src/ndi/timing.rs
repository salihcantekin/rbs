//! Untrusted NDI timestamp checks (ADR-0229 decision 7; spec `ndi-source.md` invariants
//! 4 and 5).
//!
//! - An undefined (`i64::MAX`), negative, constant, or non-advancing sender timestamp
//!   falls back to arrival time and flags the track.
//! - A timestamp that moves backward by more than 50 ms, or jumps forward ahead of
//!   elapsed arrival time by more than 2 s in a single step, is an outlier, dropped and
//!   counted; 50 outliers in a row trigger a receiver restart. Legitimate low-frame-rate
//!   or static senders (e.g. 1 fps test patterns or idle screen shares) whose sender
//!   clock advances in step with wall time, including an initial buffered frame burst,
//!   are accepted.
//! - Video rates above 120 frames in any 1 s window of sender time are dropped.

use std::collections::VecDeque;

use rbs_core::time::Timestamp;

/// Maximum backward step allowed before a timestamp is an outlier (50 ms).
pub const MAX_BACKWARD_NS: u64 = 50_000_000;
/// Maximum forward jump ahead of elapsed arrival time allowed before a timestamp is an
/// outlier (2 s, leaving headroom for an initial cached 1 fps frame followed immediately
/// by a live frame).
pub const MAX_FORWARD_NS: u64 = 2_000_000_000;
/// Consecutive outliers that trigger a receiver restart.
pub const MAX_CONSECUTIVE_OUTLIERS: u32 = 50;
/// Maximum video frames accepted in any 1 s window of sender time.
pub const MAX_VIDEO_FPS: usize = 120;
/// Undefined NDI timestamp sentinel (`INT64_MAX`).
pub const UNDEFINED_TIMESTAMP: i64 = i64::MAX;
/// Consecutive identical timestamps before falling back to arrival time.
const CONSTANT_LIMIT: u32 = 3;

/// Result of validating one incoming NDI frame's timestamp.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StampOutcome {
    /// Accepted with sender time (nanoseconds) and whether arrival-time fallback was used.
    Accept {
        /// Effective sender time in nanoseconds.
        sender_ns: u64,
        /// `true` when the sender's timestamp was undefined/constant and arrival time was used.
        arrival_fallback: bool,
    },
    /// Timestamp jumped too far backward or forward; drop and count.
    Outlier,
    /// 50 consecutive outliers; drop and restart the receiver.
    RestartReceiver,
    /// Video frame rate exceeded 120 fps in 1 s of sender time; drop and count.
    RateExceeded,
}

/// Per-track NDI timestamp validator.
#[derive(Debug, Default)]
pub struct NdiTrackTiming {
    last_good: Option<(u64, Timestamp)>,
    last_raw: Option<i64>,
    same_raw_streak: u32,
    outlier_streak: u32,
    using_fallback: bool,
    video_window: VecDeque<u64>,
}

impl NdiTrackTiming {
    /// Creates a fresh validator.
    pub fn new() -> Self {
        Self::default()
    }

    /// True if this track fell back to arrival timestamps due to undefined or constant
    /// sender timestamps.
    pub fn is_fallback(&self) -> bool {
        self.using_fallback
    }

    /// Resets all tracking state (e.g. on receiver restart or sample-rate change).
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Validates a frame's raw NDI timestamp (in nanoseconds) against `arrived`.
    /// Set `check_video_rate = true` for video frames to enforce the 120 fps ceiling.
    pub fn check(
        &mut self,
        raw_timestamp_ns: i64,
        arrived: Timestamp,
        check_video_rate: bool,
    ) -> StampOutcome {
        // Undefined or negative timestamps immediately fall back to arrival time.
        if raw_timestamp_ns == UNDEFINED_TIMESTAMP || raw_timestamp_ns < 0 {
            self.using_fallback = true;
            self.outlier_streak = 0;
            let sender_ns = arrived.as_nanos();
            return self.finish_rate_check(sender_ns, true, check_video_rate);
        }

        // Detect constant / stuck timestamps.
        if self.last_raw == Some(raw_timestamp_ns) {
            self.same_raw_streak = self.same_raw_streak.saturating_add(1);
            if self.same_raw_streak >= CONSTANT_LIMIT {
                self.using_fallback = true;
                self.outlier_streak = 0;
                let sender_ns = arrived.as_nanos();
                return self.finish_rate_check(sender_ns, true, check_video_rate);
            }
        } else {
            self.last_raw = Some(raw_timestamp_ns);
            self.same_raw_streak = 0;
        }

        let ts = raw_timestamp_ns as u64;
        if let Some((prev, prev_arrived)) = self.last_good {
            let bad = if ts < prev {
                prev - ts > MAX_BACKWARD_NS
            } else {
                let sender_delta = ts - prev;
                let wall_delta = arrived
                    .saturating_since(prev_arrived)
                    .as_nanos()
                    .min(u128::from(u64::MAX)) as u64;
                sender_delta.saturating_sub(wall_delta) > MAX_FORWARD_NS
            };
            if bad {
                self.outlier_streak = self.outlier_streak.saturating_add(1);
                if self.outlier_streak >= MAX_CONSECUTIVE_OUTLIERS {
                    self.outlier_streak = 0;
                    return StampOutcome::RestartReceiver;
                }
                return StampOutcome::Outlier;
            }
        }

        self.outlier_streak = 0;
        self.using_fallback = false;
        self.last_good = Some((ts, arrived));
        self.finish_rate_check(ts, false, check_video_rate)
    }

    fn finish_rate_check(
        &mut self,
        sender_ns: u64,
        arrival_fallback: bool,
        check_video_rate: bool,
    ) -> StampOutcome {
        if check_video_rate {
            let cutoff = sender_ns.saturating_sub(1_000_000_000);
            while self.video_window.front().is_some_and(|&t| t <= cutoff) {
                self.video_window.pop_front();
            }
            if self.video_window.len() >= MAX_VIDEO_FPS {
                return StampOutcome::RateExceeded;
            }
            self.video_window.push_back(sender_ns);
        }
        StampOutcome::Accept {
            sender_ns,
            arrival_fallback,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ts(ms: u64) -> Timestamp {
        Timestamp::from_nanos(ms * 1_000_000)
    }

    #[test]
    fn undefined_and_constant_timestamps_fall_back_to_arrival_time() {
        let mut t = NdiTrackTiming::new();
        assert_eq!(
            t.check(UNDEFINED_TIMESTAMP, ts(100), true),
            StampOutcome::Accept {
                sender_ns: 100_000_000,
                arrival_fallback: true
            }
        );
        assert!(t.is_fallback());

        let mut c = NdiTrackTiming::new();
        for i in 0..4_u64 {
            let out = c.check(500_000_000, ts(100 + i * 16), true);
            if i == 3 {
                assert_eq!(
                    out,
                    StampOutcome::Accept {
                        sender_ns: (100 + i * 16) * 1_000_000,
                        arrival_fallback: true
                    }
                );
            }
        }
        assert!(c.is_fallback());
    }

    #[test]
    fn fifty_consecutive_outliers_trigger_receiver_restart() {
        let mut t = NdiTrackTiming::new();
        assert!(matches!(
            t.check(1_000_000_000, ts(1000), true),
            StampOutcome::Accept { .. }
        ));
        for i in 1..MAX_CONSECUTIVE_OUTLIERS {
            assert_eq!(
                t.check(5_000_000_000 + i64::from(i), ts(1000 + u64::from(i)), true),
                StampOutcome::Outlier
            );
        }
        assert_eq!(
            t.check(5_000_000_999, ts(2000), true),
            StampOutcome::RestartReceiver
        );
    }

    #[test]
    fn video_rate_above_120_fps_is_dropped() {
        let mut t = NdiTrackTiming::new();
        for i in 0..120_u64 {
            let ns = 1_000_000_000 + i * 5_000_000;
            assert!(matches!(
                t.check(ns as i64, Timestamp::from_nanos(ns), true),
                StampOutcome::Accept { .. }
            ));
        }
        let extra = 1_000_000_000 + 120 * 5_000_000;
        assert_eq!(
            t.check(extra as i64, Timestamp::from_nanos(extra), true),
            StampOutcome::RateExceeded
        );
    }

    #[test]
    fn low_fps_static_sender_advancing_with_wall_time_is_accepted() {
        let mut t = NdiTrackTiming::new();
        // Simulates NDI Test Patterns sending 1 fps frames ~1.0003 s apart, then a 10 s idle gap.
        let steps_ns = [
            1_000_000_000_u64,
            2_000_300_000,
            3_000_600_000,
            13_000_600_000,
        ];
        for ns in steps_ns {
            assert_eq!(
                t.check(ns as i64, Timestamp::from_nanos(ns), true),
                StampOutcome::Accept {
                    sender_ns: ns,
                    arrival_fallback: false,
                }
            );
        }
        // Also accept an initial cached 1 fps frame followed immediately (10 ms later) by
        // the next live frame (1.05 s sender jump in 10 ms of wall time).
        let mut burst = NdiTrackTiming::new();
        assert_eq!(
            burst.check(1_000_000_000, ts(1000), true),
            StampOutcome::Accept {
                sender_ns: 1_000_000_000,
                arrival_fallback: false,
            }
        );
        assert_eq!(
            burst.check(2_050_000_000, ts(1010), true),
            StampOutcome::Accept {
                sender_ns: 2_050_000_000,
                arrival_fallback: false,
            }
        );
    }
}
