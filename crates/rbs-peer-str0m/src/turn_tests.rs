//! The TURN client against a small fake server (RFC 8656 messages, long-term
//! credentials, MESSAGE-INTEGRITY checked both ways).

use std::net::{Ipv4Addr, SocketAddr};
use std::time::{Duration, Instant};

use super::*;

const SERVER: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(203, 0, 113, 5)), 3478);
const RELAYED: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(203, 0, 113, 5)), 50_000);
const PEER: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(198, 51, 100, 7)), 40_000);
const REALM: &[u8] = b"example.org";

fn ids() -> impl FnMut() -> TransactionId {
    let mut n = 0u8;
    move || {
        n = n.wrapping_add(1);
        [n; 12]
    }
}

fn key(user: &str, password: &str) -> [u8; 16] {
    let mut h = Md5::new();
    h.update(format!("{user}:example.org:{password}").as_bytes());
    h.finalize().into()
}

/// A fake TURN server: challenges, checks integrity, allocates, permits, binds.
struct Server {
    key: [u8; 16],
    nonce: Vec<u8>,
    /// Answer the first authenticated request with 438.
    stale_once: bool,
    lifetime: u32,
    seen: Vec<u16>,
}

impl Server {
    fn new(password: &str) -> Self {
        Self {
            key: key("alice", password),
            nonce: b"n1".to_vec(),
            stale_once: false,
            lifetime: 600,
            seen: Vec::new(),
        }
    }

    fn answer(&mut self, req: &[u8]) -> Option<Vec<u8>> {
        let method = u16::from_be_bytes([req[0], req[1]]);
        if method == SEND_INDICATION {
            return None;
        }
        self.seen.push(method);
        let id: TransactionId = req[8..20].try_into().unwrap();
        let attrs = Attrs::of(req).unwrap();
        let Some((offset, mac)) = attrs.integrity else {
            return Some(self.error(method, &id, 401));
        };
        let mut h = Hmac::<Sha1>::new_from_slice(&self.key).unwrap();
        h.update(&req[0..2]);
        h.update(&((offset + 24 - HEADER_LEN) as u16).to_be_bytes());
        h.update(&req[4..offset]);
        if h.verify_slice(mac).is_err() {
            return Some(self.error(method, &id, 401));
        }
        assert_eq!(attrs.get(ATTR_USERNAME), Some(&b"alice"[..]));
        if self.stale_once {
            self.stale_once = false;
            self.nonce = b"n2".to_vec();
            return Some(self.error(method, &id, 438));
        }
        assert_eq!(attrs.get(ATTR_NONCE), Some(&self.nonce[..]));
        let mut m = Message::new(method | SUCCESS, &id);
        if method == ALLOCATE {
            m.xor_address(ATTR_XOR_RELAYED_ADDRESS, RELAYED, &id);
            m.attr(ATTR_LIFETIME, &self.lifetime.to_be_bytes());
        }
        m.integrity(&self.key);
        Some(m.finish())
    }

    fn error(&self, method: u16, id: &TransactionId, code: u16) -> Vec<u8> {
        let mut m = Message::new(method | ERROR, id);
        m.attr(
            ATTR_ERROR_CODE,
            &[0, 0, (code / 100) as u8, (code % 100) as u8],
        );
        m.attr(ATTR_REALM, REALM);
        m.attr(ATTR_NONCE, &self.nonce);
        m.finish()
    }
}

/// Runs client and server until nothing is left to send at `now`.
fn exchange(
    c: &mut TurnClient,
    s: &mut Server,
    now: Instant,
    ids: &mut impl FnMut() -> TransactionId,
) {
    for _ in 0..32 {
        let Some((to, bytes)) = c.poll_send(now, &mut *ids) else {
            return;
        };
        assert_eq!(to, SERVER);
        if let Some(reply) = s.answer(&bytes) {
            assert_eq!(c.handle(SERVER, &reply, now), Inbound::Consumed);
        }
    }
    panic!("the client kept sending");
}

fn allocated(password: &str) -> (TurnClient, Server, Instant, impl FnMut() -> TransactionId) {
    let mut c = TurnClient::start(SERVER, "alice", "secret");
    let mut s = Server::new(password);
    let now = Instant::now();
    let mut ids = ids();
    exchange(&mut c, &mut s, now, &mut ids);
    (c, s, now, ids)
}

#[test]
fn an_allocation_answers_the_challenge_and_gets_a_relayed_address() {
    let (c, s, _, _) = allocated("secret");
    assert_eq!(c.relayed(), Some(RELAYED));
    assert!(c.settled());
    assert_eq!(
        s.seen,
        [ALLOCATE, ALLOCATE],
        "unauthenticated, then with credentials"
    );
}

#[test]
fn a_wrong_password_fails_with_its_reason() {
    let (c, _, _, _) = allocated("other");
    assert_eq!(c.failure(), Some(TurnFailure::WrongCredentials));
    assert_eq!(c.relayed(), None);
}

#[test]
fn a_silent_server_fails_after_five_sends() {
    let mut c = TurnClient::start(SERVER, "alice", "secret");
    let mut ids = ids();
    let start = Instant::now();
    let mut sends = 0;
    for step in 0..20 {
        let now = start + RETRY_INTERVAL * step;
        while c.poll_send(now, &mut ids).is_some() {
            sends += 1;
        }
    }
    assert_eq!(sends, MAX_SENDS);
    assert_eq!(c.failure(), Some(TurnFailure::Unreachable));
    assert_eq!(c.next_timeout(), None);
}

#[test]
fn a_stale_nonce_is_retried_with_the_new_one() {
    let mut c = TurnClient::start(SERVER, "alice", "secret");
    let mut s = Server::new("secret");
    s.stale_once = true;
    let mut ids = ids();
    exchange(&mut c, &mut s, Instant::now(), &mut ids);
    assert_eq!(c.relayed(), Some(RELAYED));
    assert_eq!(s.seen, [ALLOCATE, ALLOCATE, ALLOCATE]);
}

#[test]
fn a_peer_gets_a_permission_and_a_channel_and_media_moves_to_channel_data() {
    let (mut c, mut s, now, mut ids) = allocated("secret");
    c.add_peer(PEER);
    let mut out = Vec::new();
    // Before the channel is bound: a Send indication, 36 bytes more for IPv4.
    // (The permission and binding go out at the next poll.)
    assert!(c.wrap(PEER, &[9; 100], &mut out, &[7; 12]));
    assert_eq!(out.len(), 100 + SEND_OVERHEAD);
    exchange(&mut c, &mut s, now, &mut ids);
    assert!(s.seen.contains(&CREATE_PERMISSION) && s.seen.contains(&CHANNEL_BIND));
    assert!(c.wrap(PEER, &[9; 100], &mut out, &[7; 12]));
    assert_eq!(out.len(), 100 + CHANNEL_OVERHEAD);
    assert_eq!(&out[0..2], &FIRST_CHANNEL.to_be_bytes());
    // Inbound ChannelData from the server is the peer's media.
    assert_eq!(
        c.handle(SERVER, &out, now),
        Inbound::Data(PEER, &[9; 100][..])
    );
    // The same bytes from anyone else are not TURN.
    assert_eq!(c.handle(PEER, &out, now), Inbound::NotTurn);
    // An unknown peer gets nothing.
    assert!(!c.wrap(RELAYED, &[1], &mut out, &[7; 12]));
}

#[test]
fn a_data_indication_from_a_permitted_ip_on_a_new_port_adds_that_peer() {
    let (mut c, mut s, now, mut ids) = allocated("secret");
    c.add_peer(PEER);
    exchange(&mut c, &mut s, now, &mut ids);
    let moved = SocketAddr::new(PEER.ip(), 40_001);
    let id = [3; 12];
    let mut m = Message::new(DATA_INDICATION, &id);
    m.xor_address(ATTR_XOR_PEER_ADDRESS, moved, &id);
    m.attr(ATTR_DATA, b"hello");
    let bytes = m.finish();
    assert_eq!(
        c.handle(SERVER, &bytes, now),
        Inbound::Data(moved, &b"hello"[..])
    );
    let mut out = Vec::new();
    assert!(c.wrap(moved, b"back", &mut out, &[7; 12]));
    // A stranger's IP is dropped.
    let id = [4; 12];
    let mut m = Message::new(DATA_INDICATION, &id);
    m.xor_address(ATTR_XOR_PEER_ADDRESS, RELAYED, &id);
    m.attr(ATTR_DATA, b"x");
    assert_eq!(c.handle(SERVER, &m.finish(), now), Inbound::Consumed);
}

#[test]
fn a_response_without_valid_integrity_is_ignored() {
    let mut c = TurnClient::start(SERVER, "alice", "secret");
    let mut s = Server::new("secret");
    let now = Instant::now();
    let mut ids = ids();
    // Challenge round.
    let (_, first) = c.poll_send(now, &mut ids).unwrap();
    let challenge = s.answer(&first).unwrap();
    c.handle(SERVER, &challenge, now);
    let (_, second) = c.poll_send(now, &mut ids).unwrap();
    let id: TransactionId = second[8..20].try_into().unwrap();
    // A forged success with no integrity names another relayed address.
    let mut forged = Message::new(ALLOCATE | SUCCESS, &id);
    forged.xor_address(ATTR_XOR_RELAYED_ADDRESS, PEER, &id);
    c.handle(SERVER, &forged.finish(), now);
    assert_eq!(c.relayed(), None);
    let real = s.answer(&second).unwrap();
    c.handle(SERVER, &real, now);
    assert_eq!(c.relayed(), Some(RELAYED));
}

#[test]
fn refreshes_come_at_half_the_lifetime_and_permissions_every_four_minutes() {
    let (mut c, mut s, now, mut ids) = allocated("secret");
    s.lifetime = 600;
    c.add_peer(PEER);
    exchange(&mut c, &mut s, now, &mut ids);
    s.seen.clear();
    exchange(&mut c, &mut s, now + Duration::from_secs(239), &mut ids);
    assert!(s.seen.is_empty(), "{:x?}", s.seen);
    exchange(&mut c, &mut s, now + PERMISSION_REFRESH, &mut ids);
    assert_eq!(s.seen, [CREATE_PERMISSION]);
    s.seen.clear();
    exchange(&mut c, &mut s, now + Duration::from_secs(300), &mut ids);
    assert_eq!(s.seen, [REFRESH]);
    s.seen.clear();
    exchange(&mut c, &mut s, now + CHANNEL_REFRESH, &mut ids);
    assert!(s.seen.contains(&CHANNEL_BIND), "{:x?}", s.seen);
    assert_eq!(c.relayed(), Some(RELAYED));
}

#[test]
fn debug_never_prints_the_password() {
    let c = TurnClient::start(SERVER, "alice", "hunter2");
    let text = format!("{c:?}");
    assert!(
        !text.contains("hunter2") && !text.contains("alice"),
        "{text}"
    );
}
