//! Reconnect back-off of a caller (ADR-0024's numbers, ADR-0275 decision 9).

use std::time::Duration;

use rbs_core::time::Timestamp;

/// The delays between a caller's connection attempts: 0.5 s, doubling up to 30 s,
/// never giving up, and forgiven (back to 0.5 s) after 10 s connected. Pure: the
/// adapter passes master-clock times, so tests drive it with a `TestClock`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Backoff {
    next: Duration,
    connected_at: Option<Timestamp>,
}

impl Backoff {
    /// The first delay.
    pub const INITIAL: Duration = Duration::from_millis(500);
    /// The largest delay.
    pub const MAX: Duration = Duration::from_secs(30);
    /// How long a connection must last for the delays to start over.
    pub const FORGIVE_AFTER: Duration = Duration::from_secs(10);

    /// A back-off whose next delay is [`Backoff::INITIAL`].
    pub fn new() -> Self {
        Self {
            next: Self::INITIAL,
            connected_at: None,
        }
    }

    /// An attempt failed (or was refused for a transient reason). Returns how long to
    /// wait before the next attempt, and doubles the delay after it.
    pub fn failed(&mut self) -> Duration {
        self.connected_at = None;
        let delay = self.next;
        self.next = (self.next * 2).min(Self::MAX);
        delay
    }

    /// A connection was made at `now`.
    pub fn connected(&mut self, now: Timestamp) {
        self.connected_at = Some(now);
    }

    /// The connection made by [`Backoff::connected`] ended at `now`. Returns how long
    /// to wait before the next attempt: the delays start over if it lasted
    /// [`Backoff::FORGIVE_AFTER`] or longer.
    pub fn lost(&mut self, now: Timestamp) -> Duration {
        if let Some(at) = self.connected_at.take() {
            if now.saturating_since(at) >= Self::FORGIVE_AFTER {
                self.next = Self::INITIAL;
            }
        }
        self.failed()
    }
}

impl Default for Backoff {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(v: u64) -> Duration {
        Duration::from_millis(v)
    }

    #[test]
    fn delays_double_up_to_thirty_seconds() {
        let mut b = Backoff::new();
        let delays: Vec<_> = (0..9).map(|_| b.failed()).collect();
        assert_eq!(
            delays,
            [
                ms(500),
                ms(1000),
                ms(2000),
                ms(4000),
                ms(8000),
                ms(16000),
                ms(30000),
                ms(30000),
                ms(30000)
            ]
        );
    }

    #[test]
    fn a_long_connection_is_forgiven() {
        let mut b = Backoff::new();
        for _ in 0..5 {
            b.failed();
        }
        let t0 = Timestamp::from_nanos(1_000_000_000);
        b.connected(t0);
        assert_eq!(b.lost(t0 + Backoff::FORGIVE_AFTER), ms(500));
        assert_eq!(b.failed(), ms(1000));
    }

    #[test]
    fn a_short_connection_keeps_escalating() {
        let mut b = Backoff::new();
        for _ in 0..3 {
            b.failed();
        }
        let t0 = Timestamp::from_nanos(1_000_000_000);
        b.connected(t0);
        assert_eq!(b.lost(t0 + ms(9_999)), ms(4000));
    }
}
