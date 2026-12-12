//! Exact byte token bucket, refilled from an injected clock (ADR-0139 decision 11,
//! ADR-0229 decision 7).

use rbs_core::time::Timestamp;

const NANOS: u128 = 1_000_000_000;

/// A token bucket counted in bytes, refilled from the time passed in. Exact: the
/// part of a byte earned between calls is kept, so many small calls refill the same
/// as one large one.
#[derive(Debug, Clone)]
pub struct TokenBucket {
    rate_bytes: u64,
    burst: u64,
    tokens: u64,
    /// Byte-nanoseconds earned but not yet a whole byte.
    carry: u128,
    last: Option<Timestamp>,
}

impl TokenBucket {
    /// A full bucket of `burst` bytes refilled at `rate_bps` bits per second.
    pub fn new(rate_bps: u64, burst: u64) -> Self {
        Self {
            rate_bytes: rate_bps / 8,
            burst,
            tokens: burst,
            carry: 0,
            last: None,
        }
    }

    /// Takes `bytes` at `now`; false (and nothing taken) when the bucket holds fewer.
    /// A time before the last one refills nothing.
    pub fn take(&mut self, now: Timestamp, bytes: u64) -> bool {
        self.refill(now);
        if bytes > self.tokens {
            return false;
        }
        self.tokens -= bytes;
        true
    }

    /// Bytes the bucket holds now.
    pub fn tokens(&self) -> u64 {
        self.tokens
    }

    fn refill(&mut self, now: Timestamp) {
        let elapsed = match self.last {
            Some(last) => now.saturating_since(last).as_nanos(),
            None => 0,
        };
        if self.last.is_none_or(|last| now > last) {
            self.last = Some(now);
        }
        if self.tokens >= self.burst {
            self.carry = 0;
            return;
        }
        let earned = elapsed * u128::from(self.rate_bytes) + self.carry;
        let whole = earned / NANOS;
        self.carry = earned % NANOS;
        let room = u128::from(self.burst - self.tokens);
        if whole >= room {
            self.tokens = self.burst;
            self.carry = 0;
        } else {
            // `whole < room <= u64::MAX`, so it fits.
            self.tokens += u64::try_from(whole).unwrap_or(0);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn at(ms: u64) -> Timestamp {
        Timestamp::ZERO + Duration::from_millis(ms)
    }

    #[test]
    fn small_steps_refill_exactly_like_one_large_one() {
        let mut steps = TokenBucket::new(8_000, 1_000_000); // 1000 bytes/s
        let mut once = steps.clone();
        assert!(steps.take(at(0), 1_000_000));
        assert!(once.take(at(0), 1_000_000));
        for ms in 1..=1000 {
            steps.take(at(ms), 0);
        }
        once.take(at(1000), 0);
        assert_eq!(steps.tokens(), 1000);
        assert_eq!(once.tokens(), 1000);
    }

    #[test]
    fn it_never_holds_more_than_the_burst_and_ignores_time_going_back() {
        let mut b = TokenBucket::new(8_000, 500);
        assert!(b.take(at(0), 500));
        b.take(at(60_000), 0);
        assert_eq!(b.tokens(), 500);
        assert!(b.take(at(60_000), 500));
        b.take(at(1), 0);
        assert_eq!(b.tokens(), 0, "an earlier time refills nothing");
        b.take(at(60_500), 0);
        assert_eq!(b.tokens(), 500, "half a second from the latest time");
    }
}
