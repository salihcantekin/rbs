//! The listener's stateless defences (ADR-0275 decision 6, points 4 and 6): the
//! induction cookie, which proves a caller can receive at its address without the
//! listener keeping any state for it, and the handshake rate limits: 10 handshake
//! packets per second per address, checked before any other work, and 50 conclusions
//! with a valid cookie per second in total, checked before a conclusion's work (the
//! PBKDF2 key derivation). Inductions do not count against the total: answering one is
//! one HMAC and no state, so spoofed inductions from many addresses cannot starve real
//! callers of the total.

use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use hmac::{KeyInit, Mac};

/// Handshake packets per second from one address.
pub(crate) const PER_ADDRESS: u32 = 10;
/// Conclusions with a valid cookie per second in total.
pub(crate) const TOTAL: u32 = 50;
/// Addresses tracked at once; the oldest window is reused when full.
const TRACKED: usize = 64;
/// A cookie is valid in the minute it was made and the next one.
const COOKIE_PERIOD: u64 = 60;

/// Makes and checks induction cookies: an HMAC-SHA1 of the caller's address and
/// the current minute under a random secret, so a listener keeps no per-caller
/// state before the conclusion.
pub(crate) struct Cookies {
    secret: [u8; 20],
}

impl Cookies {
    pub(crate) fn new(secret: [u8; 20]) -> Self {
        Self { secret }
    }

    fn make(&self, peer: SocketAddr, minute: u64) -> u32 {
        let Ok(mut mac) = hmac::Hmac::<sha1::Sha1>::new_from_slice(&self.secret) else {
            // HMAC takes keys of any length; unreachable.
            return 0;
        };
        match peer.ip() {
            IpAddr::V4(v4) => mac.update(&v4.octets()),
            IpAddr::V6(v6) => mac.update(&v6.octets()),
        }
        mac.update(&peer.port().to_be_bytes());
        mac.update(&minute.to_be_bytes());
        let tag = mac.finalize().into_bytes();
        u32::from_be_bytes([tag[0], tag[1], tag[2], tag[3]])
    }

    /// The cookie for `peer` at `now`.
    pub(crate) fn issue(&self, peer: SocketAddr, now: Duration) -> u32 {
        self.make(peer, now.as_secs() / COOKIE_PERIOD)
    }

    /// Whether `cookie` was issued to `peer` this minute or the last.
    pub(crate) fn check(&self, peer: SocketAddr, now: Duration, cookie: u32) -> bool {
        let minute = now.as_secs() / COOKIE_PERIOD;
        cookie == self.make(peer, minute) || (minute > 0 && cookie == self.make(peer, minute - 1))
    }
}

#[derive(Debug, Clone, Copy)]
struct Window {
    ip: Option<IpAddr>,
    second: u64,
    count: u32,
}

/// Fixed-size per-second handshake counters.
pub(crate) struct RateLimit {
    windows: [Window; TRACKED],
    total: Window,
}

impl RateLimit {
    pub(crate) fn new() -> Self {
        let empty = Window {
            ip: None,
            second: 0,
            count: 0,
        };
        Self {
            windows: [empty; TRACKED],
            total: empty,
        }
    }

    /// Counts a handshake packet from `ip` at `now` against the per-address limit;
    /// `false` when it is reached (the packet is then dropped without an answer).
    pub(crate) fn allow(&mut self, ip: IpAddr, now: Duration) -> bool {
        let second = now.as_secs();
        let slot = match self.windows.iter().position(|w| w.ip == Some(ip)) {
            Some(i) => i,
            None => {
                // The slot whose window is oldest (an expired one if there is one).
                let i = self
                    .windows
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, w)| (w.ip.is_some(), w.second))
                    .map_or(0, |(i, _)| i);
                self.windows[i] = Window {
                    ip: Some(ip),
                    second,
                    count: 0,
                };
                i
            }
        };
        let w = &mut self.windows[slot];
        if w.second != second {
            w.second = second;
            w.count = 0;
        }
        if w.count >= PER_ADDRESS {
            return false;
        }
        w.count += 1;
        true
    }

    /// Counts a conclusion whose cookie checked out against the total limit; `false`
    /// when it is reached (the conclusion is then dropped without an answer).
    pub(crate) fn allow_conclusion(&mut self, now: Duration) -> bool {
        let second = now.as_secs();
        if self.total.second != second {
            self.total = Window {
                ip: None,
                second,
                count: 0,
            };
        }
        if self.total.count >= TOTAL {
            return false;
        }
        self.total.count += 1;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn addr(last: u8, port: u16) -> SocketAddr {
        SocketAddr::from(([192, 0, 2, last], port))
    }

    #[test]
    fn cookies_hold_for_their_minute_and_the_next() {
        let c = Cookies::new([7; 20]);
        let t = Duration::from_secs(600);
        let cookie = c.issue(addr(1, 5000), t);
        assert!(c.check(addr(1, 5000), t + Duration::from_secs(59), cookie));
        assert!(c.check(addr(1, 5000), t + Duration::from_secs(119), cookie));
        assert!(!c.check(addr(1, 5000), t + Duration::from_secs(120), cookie));
        assert!(!c.check(addr(1, 5001), t, cookie), "another port");
        assert!(!c.check(addr(2, 5000), t, cookie), "another address");
        assert_ne!(Cookies::new([8; 20]).issue(addr(1, 5000), t), cookie);
    }

    #[test]
    fn limits_per_address_and_conclusions_in_total() {
        let mut r = RateLimit::new();
        let t = Duration::from_secs(5);
        let ip = addr(1, 1).ip();
        for _ in 0..PER_ADDRESS {
            assert!(r.allow(ip, t));
        }
        assert!(!r.allow(ip, t), "11th from one address in one second");
        assert!(r.allow(ip, t + Duration::from_secs(1)), "next second");
        // Handshakes from many addresses are limited only per address.
        let mut r = RateLimit::new();
        assert!((0..100_u8).all(|i| r.allow(addr(i, 1).ip(), t)));
        // Conclusions with a valid cookie are limited in total.
        let allowed = (0..100).filter(|_| r.allow_conclusion(t)).count();
        assert_eq!(allowed, TOTAL as usize);
        assert!(
            r.allow_conclusion(t + Duration::from_secs(1)),
            "next second"
        );
        // A flood of distinct addresses keeps the table bounded.
        for i in 0..=255_u8 {
            r.allow(
                SocketAddr::from(([10, 0, 1, i], 1)).ip(),
                t + Duration::from_secs(2),
            );
        }
        assert!(r.allow(ip, t + Duration::from_secs(3)));
    }
}
