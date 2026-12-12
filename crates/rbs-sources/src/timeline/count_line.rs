//! Once-a-minute summary timer for worker drop/stage logs (ADR-0139, ADR-0229, rule 20).

use std::time::Duration;

use rbs_core::time::Timestamp;

/// How often a summary line may be written.
pub const COUNT_LINE_PERIOD: Duration = Duration::from_secs(60);

/// Tracks the 60-second summary window on a worker thread.
#[derive(Debug, Default, Clone, Copy)]
pub struct MinuteWindow {
    since: Option<Timestamp>,
}

impl MinuteWindow {
    /// Returns `true` when at least [`COUNT_LINE_PERIOD`] has elapsed since the previous
    /// tick (advancing the window to `now`). The first call starts the window and returns
    /// `false`.
    pub fn elapsed(&mut self, now: Timestamp) -> bool {
        let since = *self.since.get_or_insert(now);
        if now.saturating_since(since) < COUNT_LINE_PERIOD {
            return false;
        }
        self.since = Some(now);
        true
    }
}

/// Saturating difference between two monotonic counters.
pub fn sub(now: u64, before: u64) -> u64 {
    now.saturating_sub(before)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: u64) -> Timestamp {
        Timestamp::from_nanos(s * 1_000_000_000)
    }

    #[test]
    fn fires_once_every_sixty_seconds() {
        let mut w = MinuteWindow::default();
        assert!(!w.elapsed(at(0)));
        assert!(!w.elapsed(at(59)));
        assert!(w.elapsed(at(60)));
        assert!(!w.elapsed(at(119)));
        assert!(w.elapsed(at(120)));
    }
}
