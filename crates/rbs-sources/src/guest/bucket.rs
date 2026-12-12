//! The incoming rate limit: 50 Mbit/s with a 2 s burst (ADR-0139 decision 11). A peer
//! above it is closed with `guest_limits`.

pub use crate::timeline::TokenBucket;

/// The guest rate: 50 Mbit/s.
pub const GUEST_RATE_BPS: u64 = 50_000_000;
/// The guest burst: 2 s at [`GUEST_RATE_BPS`].
pub const GUEST_BURST_BYTES: u64 = GUEST_RATE_BPS / 8 * 2;

/// Extension constructor for the guest source's bucket (50 Mbit/s, 2 s burst).
pub trait GuestBucketExt {
    /// The guest source's bucket: 50 Mbit/s, 2 s burst.
    fn guest() -> Self;
}

impl GuestBucketExt for TokenBucket {
    fn guest() -> Self {
        Self::new(GUEST_RATE_BPS, GUEST_BURST_BYTES)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use rbs_core::time::Timestamp;

    use super::*;

    fn at(ms: u64) -> Timestamp {
        Timestamp::ZERO + Duration::from_millis(ms)
    }

    #[test]
    fn the_burst_passes_then_the_rate_holds() {
        let mut b = TokenBucket::guest();
        assert!(b.take(at(0), GUEST_BURST_BYTES), "the whole burst at once");
        assert!(!b.take(at(0), 1), "then nothing");
        // 10 ms at 50 Mbit/s is 62 500 bytes.
        assert!(!b.take(at(10), 62_501));
        assert!(b.take(at(10), 62_500));
        assert_eq!(b.tokens(), 0);
    }

    #[test]
    fn a_sustained_rate_above_the_limit_is_refused_within_the_burst_time() {
        let mut b = TokenBucket::guest();
        let frame = 7_500_u64;
        let mut refused_at = None;
        for ms in 0..20_000 {
            if !b.take(at(ms), frame) {
                refused_at = Some(ms);
                break;
            }
        }
        let ms = refused_at.unwrap_or(u64::MAX);
        assert!((9_900..=10_100).contains(&ms), "refused at {ms} ms");
    }
}
