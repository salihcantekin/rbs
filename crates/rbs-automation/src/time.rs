//! Time as the engine sees it (ADR-0200 decision 9): the monotonic master clock for
//! holds, cooldowns and delays, and the local wall time for time-of-day triggers. Both
//! are passed in with every input, so tests control them (ADR-0032).

use std::time::Duration;

use rbs_core::time::Timestamp;

/// Seconds in a day.
pub const DAY_S: u32 = 86_400;

/// The longest the engine sleeps while a wall-time rule exists, so a sleep of the
/// computer, a daylight-saving step or a clock change is caught on the next wake.
pub const WALL_REPLAN: Duration = Duration::from_secs(15 * 60);

/// A time of day that was missed by more than this is skipped until the next day.
pub const MISSED_AFTER_S: u32 = 60;

/// The local wall time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalTime {
    /// Day of the week, 0 for Monday to 6 for Sunday.
    pub weekday: u8,
    /// Seconds since local midnight, below [`DAY_S`].
    pub second_of_day: u32,
    /// Days since 1970-01-01 in local time, to run a time of day once per day.
    pub day: i64,
}

impl LocalTime {
    /// Builds a local time; out-of-range parts are wrapped into range.
    pub fn new(day: i64, weekday: u8, second_of_day: u32) -> Self {
        Self {
            weekday: weekday % 7,
            second_of_day: second_of_day % DAY_S,
            day,
        }
    }

    /// The weekday's bit in a weekday mask (bit 0 Monday to bit 6 Sunday).
    pub fn weekday_bit(self) -> u8 {
        1 << self.weekday
    }
}

/// The moment of one input: the master clock and the local wall time read together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Moment {
    /// The master clock.
    pub now: Timestamp,
    /// The local wall time.
    pub local: LocalTime,
}

/// Every weekday.
pub const ALL_DAYS: u8 = 0b111_1111;
