//! Finding a share on the local network (ADR-0203 decision 1), the message part.
//!
//! A query and an answer are 15 bytes each: a 4-byte tag, a version byte, 8 random
//! bytes and a `u16` (zero in a query, the TCP port in an answer). The query's random
//! bytes only pad it to the answer's size; the answer's are the announcement id, new for
//! each share number. Neither carries a name, the digits or anything derived from them,
//! and an answer is never larger than its query.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;

use crate::lan::pake::ANNOUNCEMENT_LEN;

/// The UDP port a share listens on while it shows a number.
pub const DISCOVERY_PORT: u16 = 47815;
/// The IPv6 group a query also goes to, where the OS allows.
pub const IPV6_GROUP: Ipv6Addr = Ipv6Addr::new(0xff02, 0, 0, 0, 0, 0, 0, 1);
/// How many times the host sends its query.
pub const QUERY_TRIES: u32 = 3;
/// The pause between two queries.
pub const QUERY_GAP: Duration = Duration::from_millis(500);
/// Bytes of a query and of an answer.
pub const MESSAGE_LEN: usize = 15;

const QUERY_TAG: &[u8; 4] = b"RBSq";
const ANSWER_TAG: &[u8; 4] = b"RBSa";
const VERSION: u8 = 1;

/// A share's answer to a query.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Announcement {
    /// Random, new for each share number; bound into the pairing run.
    pub id: [u8; ANNOUNCEMENT_LEN],
    /// The TCP port of the share's listener.
    pub port: u16,
}

/// A query, padded with `pad` (random bytes) to the size of an answer.
pub fn query(pad: [u8; ANNOUNCEMENT_LEN]) -> [u8; MESSAGE_LEN] {
    message(QUERY_TAG, pad, 0)
}

/// True for a well-formed query.
pub fn is_query(bytes: &[u8]) -> bool {
    bytes.len() == MESSAGE_LEN && bytes[..4] == QUERY_TAG[..] && bytes[4] == VERSION
}

/// The share's answer.
pub fn answer(announcement: Announcement) -> [u8; MESSAGE_LEN] {
    message(ANSWER_TAG, announcement.id, announcement.port)
}

/// Reads an answer; `None` for anything else (including a port of 0).
pub fn read_answer(bytes: &[u8]) -> Option<Announcement> {
    if bytes.len() != MESSAGE_LEN || bytes[..4] != ANSWER_TAG[..] || bytes[4] != VERSION {
        return None;
    }
    let mut id = [0u8; ANNOUNCEMENT_LEN];
    id.copy_from_slice(&bytes[5..13]);
    let port = u16::from_be_bytes([bytes[13], bytes[14]]);
    (port != 0).then_some(Announcement { id, port })
}

fn message(tag: &[u8; 4], random: [u8; ANNOUNCEMENT_LEN], port: u16) -> [u8; MESSAGE_LEN] {
    let mut m = [0u8; MESSAGE_LEN];
    m[..4].copy_from_slice(tag);
    m[4] = VERSION;
    m[5..13].copy_from_slice(&random);
    m[13..].copy_from_slice(&port.to_be_bytes());
    m
}

/// True for a sender a share answers and accepts: private, link-local or loopback.
pub fn is_local(addr: SocketAddr) -> bool {
    match addr.ip() {
        IpAddr::V4(v4) => is_local_v4(v4),
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => is_local_v4(v4),
            None => {
                let first = v6.segments()[0];
                v6.is_loopback()
                    || (first & 0xffc0) == 0xfe80 // link-local fe80::/10
                    || (first & 0xfe00) == 0xfc00 // unique local fc00::/7
            }
        },
    }
}

fn is_local_v4(v4: Ipv4Addr) -> bool {
    v4.is_private() || v4.is_link_local() || v4.is_loopback()
}

#[cfg(test)]
mod tests {

    use super::*;

    #[test]
    fn an_answer_round_trips_and_is_no_larger_than_its_query() {
        let a = Announcement {
            id: [1, 2, 3, 4, 5, 6, 7, 8],
            port: 50_123,
        };
        let q = query([9; 8]);
        let reply = answer(a);
        assert!(is_query(&q));
        assert!(!is_query(&reply));
        assert!(reply.len() <= q.len());
        assert_eq!(read_answer(&reply), Some(a));
        assert_eq!(read_answer(&q), None);
        assert_eq!(read_answer(&reply[..14]), None);
        assert_eq!(
            read_answer(&answer(Announcement {
                id: [0; 8],
                port: 0
            })),
            None
        );
    }

    #[test]
    fn only_local_senders_count() {
        for local in [
            "10.1.2.3:1",
            "172.16.0.1:1",
            "192.168.1.5:1",
            "169.254.3.4:1",
            "127.0.0.1:1",
            "[::1]:1",
            "[fe80::1]:1",
            "[fd00::5]:1",
            "[::ffff:192.168.1.5]:1",
        ] {
            assert!(is_local(local.parse().unwrap()), "{local}");
        }
        for public in [
            "8.8.8.8:1",
            "172.32.0.1:1",
            "203.0.113.4:1",
            "[2001:db8::1]:1",
            "[::ffff:8.8.8.8]:1",
        ] {
            assert!(!is_local(public.parse().unwrap()), "{public}");
        }
    }
}
