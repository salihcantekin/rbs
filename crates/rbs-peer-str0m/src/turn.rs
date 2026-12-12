//! A small sans-IO TURN client (RFC 8656) for the user's own relay server (ADR-0243
//! decision 1).
//!
//! UDP over IPv4 only, long-term credentials. The allocation starts unauthenticated,
//! answers the 401 challenge with the realm and nonce, and is retried once on 438
//! (stale nonce). It is refreshed at half its lifetime; permissions every
//! [`PERMISSION_REFRESH`], channels every [`CHANNEL_REFRESH`]. Media to a peer with a
//! bound channel goes as ChannelData (4-byte header), before that as a Send indication
//! (36 bytes for IPv4). A response is accepted only for a transaction this client
//! sent, from the server, and (once authenticated) with a valid MESSAGE-INTEGRITY.
//!
//! The password stays inside: it is turned into the integrity key at once and never
//! printed (`Debug` is redacted).

use std::net::{IpAddr, SocketAddr};
use std::time::{Duration, Instant};

use hmac::{Hmac, KeyInit, Mac};
use md5::{Digest, Md5};
use sha1::Sha1;

use crate::stun::{MAGIC, TransactionId, address, is_stun};

const HEADER_LEN: usize = 20;

const ALLOCATE: u16 = 0x0003;
const REFRESH: u16 = 0x0004;
const SEND_INDICATION: u16 = 0x0016;
const DATA_INDICATION: u16 = 0x0017;
const CREATE_PERMISSION: u16 = 0x0008;
const CHANNEL_BIND: u16 = 0x0009;
/// Class bits of a success and an error response.
const SUCCESS: u16 = 0x0100;
const ERROR: u16 = 0x0110;

const ATTR_USERNAME: u16 = 0x0006;
const ATTR_MESSAGE_INTEGRITY: u16 = 0x0008;
const ATTR_ERROR_CODE: u16 = 0x0009;
const ATTR_CHANNEL_NUMBER: u16 = 0x000C;
const ATTR_LIFETIME: u16 = 0x000D;
const ATTR_XOR_PEER_ADDRESS: u16 = 0x0012;
const ATTR_DATA: u16 = 0x0013;
const ATTR_REALM: u16 = 0x0014;
const ATTR_NONCE: u16 = 0x0015;
const ATTR_XOR_RELAYED_ADDRESS: u16 = 0x0016;
const ATTR_REQUESTED_TRANSPORT: u16 = 0x0019;
/// REQUESTED-TRANSPORT value: UDP (17) and three reserved bytes.
const TRANSPORT_UDP: [u8; 4] = [17, 0, 0, 0];

/// Bytes a Send indication adds to an IPv4 datagram: header 20, XOR-PEER-ADDRESS 12,
/// DATA header 4 (plus up to 3 padding bytes).
pub const SEND_OVERHEAD: usize = 36;
/// Bytes a ChannelData message adds.
pub const CHANNEL_OVERHEAD: usize = 4;
/// First channel number (RFC 8656: 0x4000 to 0x4FFF).
const FIRST_CHANNEL: u16 = 0x4000;
/// Most peers this client keeps a permission and channel for (the other side's code
/// holds at most 5 candidates).
pub const MAX_PEERS: usize = 8;

/// Time between retransmissions of one request.
pub const RETRY_INTERVAL: Duration = Duration::from_millis(500);
/// Sends of one request before the server counts as silent.
pub const MAX_SENDS: u32 = 5;
/// Permissions last 5 minutes; refreshed before that.
pub const PERMISSION_REFRESH: Duration = Duration::from_secs(4 * 60);
/// Channels last 10 minutes; refreshed before that.
pub const CHANNEL_REFRESH: Duration = Duration::from_secs(9 * 60);
/// Lifetime assumed when the server names none.
const DEFAULT_LIFETIME: Duration = Duration::from_secs(600);

/// Why the relay is not usable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum TurnFailure {
    /// The server refused the user name or password (401 after the challenge).
    WrongCredentials,
    /// The server did not answer.
    Unreachable,
    /// The server answered with another error (the code, e.g. 486 quota).
    Refused(u16),
}

impl TurnFailure {
    /// A short English reason for logs and the status (no secrets).
    pub fn reason(self) -> &'static str {
        match self {
            Self::WrongCredentials => "wrong user name or password",
            Self::Unreachable => "the relay server did not answer",
            Self::Refused(_) => "the relay server refused the allocation",
        }
    }
}

/// What a datagram from the server held.
#[derive(Debug, PartialEq, Eq)]
pub enum Inbound<'a> {
    /// Not from the server, or not TURN: hand it on as usual.
    NotTurn,
    /// A response or an indication the client used itself.
    Consumed,
    /// Media from `peer` through the relay.
    Data(SocketAddr, &'a [u8]),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Allocate,
    Refresh,
    Permission(IpAddr),
    Bind(u16),
}

#[derive(Debug, Clone)]
struct Pending {
    id: TransactionId,
    kind: Kind,
    bytes: Vec<u8>,
    sends: u32,
    next_send: Instant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    /// The first Allocate, without credentials.
    Challenge,
    /// The Allocate with credentials.
    Allocating,
    Allocated,
    Failed(TurnFailure),
}

#[derive(Debug, Clone, Copy)]
struct Peer {
    addr: SocketAddr,
    channel: u16,
    bound: bool,
    permission_at: Option<Instant>,
    channel_at: Option<Instant>,
}

/// One allocation on the user's relay server.
pub struct TurnClient {
    server: SocketAddr,
    user: String,
    /// Kept only until the realm is known, then replaced by `key`.
    password: Option<String>,
    key: Option<[u8; 16]>,
    realm: Vec<u8>,
    nonce: Vec<u8>,
    state: State,
    stale_retried: bool,
    relayed: Option<SocketAddr>,
    refresh_at: Option<Instant>,
    pending: Vec<Pending>,
    peers: Vec<Peer>,
    /// Requests to send at the next poll: (kind, at).
    due: Vec<Kind>,
}

impl std::fmt::Debug for TurnClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TurnClient")
            .field("server", &self.server)
            .field("credentials", &"<redacted>")
            .field("state", &self.state)
            .field("relayed", &self.relayed)
            .finish_non_exhaustive()
    }
}

impl TurnClient {
    /// Starts an allocation on `server` (an IPv4 address) with long-term credentials.
    pub fn start(server: SocketAddr, user: &str, password: &str) -> Self {
        Self {
            server,
            user: user.to_owned(),
            password: Some(password.to_owned()),
            key: None,
            realm: Vec::new(),
            nonce: Vec::new(),
            state: State::Challenge,
            stale_retried: false,
            relayed: None,
            refresh_at: None,
            pending: Vec::new(),
            peers: Vec::new(),
            due: vec![Kind::Allocate],
        }
    }

    /// An allocated client with a bound channel to `peer`, for the relay benchmark
    /// (`benches/relay.rs`) only: no server is asked.
    #[doc(hidden)]
    pub fn allocated_for_bench(
        server: SocketAddr,
        relayed: SocketAddr,
        peer: SocketAddr,
        bound: bool,
    ) -> Self {
        let mut c = Self::start(server, "bench", "bench");
        c.state = State::Allocated;
        c.relayed = Some(relayed);
        c.due.clear();
        c.add_peer(peer);
        if let Some(p) = c.peers.first_mut() {
            p.bound = bound;
        }
        c
    }

    /// The relay server.
    pub fn server(&self) -> SocketAddr {
        self.server
    }

    /// The relayed address, once allocated.
    pub fn relayed(&self) -> Option<SocketAddr> {
        self.relayed.filter(|_| self.state == State::Allocated)
    }

    /// Why the relay is not usable, once that is known.
    pub fn failure(&self) -> Option<TurnFailure> {
        match self.state {
            State::Failed(f) => Some(f),
            _ => None,
        }
    }

    /// The allocation is settled: made or failed.
    pub fn settled(&self) -> bool {
        matches!(self.state, State::Allocated | State::Failed(_))
    }

    /// Asks for a permission and a channel for `peer` (an IPv4 address; others are
    /// ignored, an IPv4 relay cannot reach them). Sent once allocated.
    pub fn add_peer(&mut self, peer: SocketAddr) {
        if !peer.is_ipv4()
            || self.peers.len() >= MAX_PEERS
            || self.peers.iter().any(|p| p.addr == peer)
        {
            return;
        }
        let channel = FIRST_CHANNEL + self.peers.len() as u16;
        self.peers.push(Peer {
            addr: peer,
            channel,
            bound: false,
            permission_at: None,
            channel_at: None,
        });
    }

    /// Puts `data` for `peer` into `out` (cleared first) as ChannelData when the
    /// peer's channel is bound, else as a Send indication. `false` when the peer is
    /// unknown or the relay is not allocated: nothing to send.
    pub fn wrap(
        &self,
        peer: SocketAddr,
        data: &[u8],
        out: &mut Vec<u8>,
        id: &TransactionId,
    ) -> bool {
        out.clear();
        if self.state != State::Allocated {
            return false;
        }
        let Some(p) = self.peers.iter().find(|p| p.addr == peer) else {
            return false;
        };
        let Ok(len) = u16::try_from(data.len()) else {
            return false;
        };
        if p.bound {
            out.extend_from_slice(&p.channel.to_be_bytes());
            out.extend_from_slice(&len.to_be_bytes());
            out.extend_from_slice(data);
            return true;
        }
        let mut m = Message::new(SEND_INDICATION, id);
        m.xor_address(ATTR_XOR_PEER_ADDRESS, peer, id);
        m.attr(ATTR_DATA, data);
        out.extend_from_slice(&m.finish());
        true
    }

    /// Reads a datagram from `from`. Bounds-checked throughout: the bytes come from
    /// the network.
    pub fn handle<'a>(&mut self, from: SocketAddr, bytes: &'a [u8], now: Instant) -> Inbound<'a> {
        if from != self.server {
            return Inbound::NotTurn;
        }
        if bytes.len() >= 4 && (0x40..0x50).contains(&bytes[0]) {
            let channel = u16::from_be_bytes([bytes[0], bytes[1]]);
            let len = usize::from(u16::from_be_bytes([bytes[2], bytes[3]]));
            let (Some(data), Some(p)) = (
                bytes.get(4..4 + len),
                self.peers.iter().find(|p| p.channel == channel && p.bound),
            ) else {
                return Inbound::Consumed;
            };
            return Inbound::Data(p.addr, data);
        }
        if !is_stun(bytes) {
            return Inbound::NotTurn;
        }
        let kind = u16::from_be_bytes([bytes[0], bytes[1]]);
        let Some(attrs) = Attrs::of(bytes) else {
            return Inbound::Consumed;
        };
        if kind == DATA_INDICATION {
            let id: TransactionId = bytes[8..20].try_into().unwrap_or_default();
            let peer = attrs
                .get(ATTR_XOR_PEER_ADDRESS)
                .and_then(|v| address(v, Some(&id)));
            return match (peer, attrs.get(ATTR_DATA)) {
                // The server forwards only from permitted addresses (by IP): a new
                // port of a known peer (peer-reflexive) becomes a peer of its own, so
                // the answer can go back to it.
                (Some(peer), Some(data)) if self.peers.iter().any(|p| p.addr.ip() == peer.ip()) => {
                    self.add_peer(peer);
                    Inbound::Data(peer, data)
                }
                _ => Inbound::Consumed,
            };
        }
        let Some(at) = self.pending.iter().position(|p| bytes[8..20] == p.id) else {
            return Inbound::Consumed;
        };
        let class = kind & 0x0110;
        // A success must carry valid integrity once authenticated. An error may not
        // (a server that refuses the credentials cannot sign with them); an attacker
        // on the path could drop the answers anyway.
        if class == SUCCESS && self.key.is_some() && !self.integrity_ok(bytes, &attrs) {
            return Inbound::Consumed;
        }
        let pending = self.pending.swap_remove(at);
        if class == SUCCESS {
            self.success(pending.kind, &pending.id, &attrs, now);
        } else if class == ERROR {
            self.error(pending.kind, &attrs);
        }
        Inbound::Consumed
    }

    fn success(&mut self, kind: Kind, id: &TransactionId, attrs: &Attrs<'_>, now: Instant) {
        let lifetime = attrs
            .get(ATTR_LIFETIME)
            .and_then(|v| v.get(0..4))
            .map(|v| Duration::from_secs(u64::from(u32::from_be_bytes([v[0], v[1], v[2], v[3]]))))
            .unwrap_or(DEFAULT_LIFETIME);
        match kind {
            Kind::Allocate => {
                let relayed = attrs
                    .get(ATTR_XOR_RELAYED_ADDRESS)
                    .and_then(|v| address(v, Some(id)));
                match relayed {
                    Some(addr) if addr.is_ipv4() => {
                        self.relayed = Some(addr);
                        self.state = State::Allocated;
                        self.refresh_at = Some(now + lifetime / 2);
                    }
                    _ => self.state = State::Failed(TurnFailure::Refused(0)),
                }
            }
            Kind::Refresh => self.refresh_at = Some(now + lifetime / 2),
            Kind::Permission(ip) => {
                for p in self.peers.iter_mut().filter(|p| p.addr.ip() == ip) {
                    p.permission_at = Some(now + PERMISSION_REFRESH);
                }
            }
            Kind::Bind(channel) => {
                if let Some(p) = self.peers.iter_mut().find(|p| p.channel == channel) {
                    p.bound = true;
                    p.channel_at = Some(now + CHANNEL_REFRESH);
                    // A channel binding also installs the permission.
                    p.permission_at = Some(now + PERMISSION_REFRESH);
                }
            }
        }
    }

    fn error(&mut self, kind: Kind, attrs: &Attrs<'_>) {
        let code = attrs
            .get(ATTR_ERROR_CODE)
            .and_then(|v| v.get(2..4))
            .map(|v| u16::from(v[0] & 0x07) * 100 + u16::from(v[1]))
            .unwrap_or(0);
        if let (Some(realm), Some(nonce)) = (attrs.get(ATTR_REALM), attrs.get(ATTR_NONCE)) {
            if code == 401 && self.state == State::Challenge {
                self.realm = realm.to_vec();
                self.nonce = nonce.to_vec();
                self.key = self.password.take().map(|pw| self.long_term_key(&pw));
                self.state = State::Allocating;
                self.due.push(Kind::Allocate);
                return;
            }
            if code == 438 && !self.stale_retried {
                self.stale_retried = true;
                self.nonce = nonce.to_vec();
                self.due.push(kind);
                return;
            }
        }
        if code == 438 {
            // A later stale nonce (after a refresh) gets one more try too.
            if let Some(nonce) = attrs.get(ATTR_NONCE) {
                self.nonce = nonce.to_vec();
                self.due.push(kind);
                return;
            }
        }
        match kind {
            Kind::Allocate => {
                self.state = State::Failed(if code == 401 {
                    TurnFailure::WrongCredentials
                } else {
                    TurnFailure::Refused(code)
                });
            }
            Kind::Refresh => self.state = State::Failed(TurnFailure::Refused(code)),
            // A refused permission or channel leaves that peer to direct paths.
            Kind::Permission(_) | Kind::Bind(_) => {}
        }
    }

    fn long_term_key(&self, password: &str) -> [u8; 16] {
        let mut h = Md5::new();
        h.update(self.user.as_bytes());
        h.update(b":");
        h.update(&self.realm);
        h.update(b":");
        h.update(password.as_bytes());
        h.finalize().into()
    }

    fn integrity_ok(&self, bytes: &[u8], attrs: &Attrs<'_>) -> bool {
        let (Some(key), Some((offset, mac))) = (self.key, attrs.integrity) else {
            return false;
        };
        let Ok(mut h) = Hmac::<Sha1>::new_from_slice(&key) else {
            return false;
        };
        // The length field counts up to and including MESSAGE-INTEGRITY.
        let len = (offset + 24 - HEADER_LEN) as u16;
        h.update(&bytes[0..2]);
        h.update(&len.to_be_bytes());
        h.update(&bytes[4..offset]);
        h.verify_slice(mac).is_ok()
    }

    /// The next control message to send (requests and their retransmissions).
    pub fn poll_send(
        &mut self,
        now: Instant,
        mut ids: impl FnMut() -> TransactionId,
    ) -> Option<(SocketAddr, Vec<u8>)> {
        if matches!(self.state, State::Failed(_)) {
            return None;
        }
        self.schedule(now);
        if let Some(kind) = self.due.pop() {
            let id = ids();
            let bytes = self.request(kind, &id);
            self.pending.retain(|p| p.kind != kind);
            self.pending.push(Pending {
                id,
                kind,
                bytes: bytes.clone(),
                sends: 1,
                next_send: now + RETRY_INTERVAL,
            });
            return Some((self.server, bytes));
        }
        let at = self.pending.iter().position(|p| p.next_send <= now)?;
        if self.pending[at].sends >= MAX_SENDS {
            let gone = self.pending.swap_remove(at);
            if matches!(gone.kind, Kind::Allocate | Kind::Refresh) {
                self.state = State::Failed(TurnFailure::Unreachable);
                return None;
            }
            return self.poll_send(now, ids);
        }
        let p = &mut self.pending[at];
        p.sends += 1;
        p.next_send = now + RETRY_INTERVAL;
        Some((self.server, p.bytes.clone()))
    }

    /// Queues the refreshes, permissions and channels that are due.
    fn schedule(&mut self, now: Instant) {
        if self.state != State::Allocated {
            return;
        }
        let in_flight = |pending: &[Pending], k: Kind| pending.iter().any(|p| p.kind == k);
        if self.refresh_at.is_some_and(|t| now >= t) && !in_flight(&self.pending, Kind::Refresh) {
            self.refresh_at = None;
            self.due.push(Kind::Refresh);
        }
        for i in 0..self.peers.len() {
            let p = self.peers[i];
            let bind = Kind::Bind(p.channel);
            if p.channel_at.is_none_or(|t| now >= t)
                && !in_flight(&self.pending, bind)
                && !self.due.contains(&bind)
            {
                self.peers[i].channel_at = Some(now + CHANNEL_REFRESH);
                self.due.push(bind);
            }
            let permit = Kind::Permission(p.addr.ip());
            if p.permission_at.is_none_or(|t| now >= t)
                && !in_flight(&self.pending, permit)
                && !self.due.contains(&permit)
            {
                for q in self.peers.iter_mut().filter(|q| q.addr.ip() == p.addr.ip()) {
                    q.permission_at = Some(now + PERMISSION_REFRESH);
                }
                self.due.push(permit);
            }
        }
    }

    fn request(&self, kind: Kind, id: &TransactionId) -> Vec<u8> {
        let method = match kind {
            Kind::Allocate => ALLOCATE,
            Kind::Refresh => REFRESH,
            Kind::Permission(_) => CREATE_PERMISSION,
            Kind::Bind(_) => CHANNEL_BIND,
        };
        let mut m = Message::new(method, id);
        match kind {
            Kind::Allocate => m.attr(ATTR_REQUESTED_TRANSPORT, &TRANSPORT_UDP),
            Kind::Refresh => {}
            Kind::Permission(ip) => {
                m.xor_address(ATTR_XOR_PEER_ADDRESS, SocketAddr::new(ip, 0), id)
            }
            Kind::Bind(channel) => {
                let mut v = [0u8; 4];
                v[0..2].copy_from_slice(&channel.to_be_bytes());
                m.attr(ATTR_CHANNEL_NUMBER, &v);
                if let Some(p) = self.peers.iter().find(|p| p.channel == channel) {
                    m.xor_address(ATTR_XOR_PEER_ADDRESS, p.addr, id);
                }
            }
        }
        if let Some(key) = self.key {
            m.attr(ATTR_USERNAME, self.user.as_bytes());
            m.attr(ATTR_REALM, &self.realm);
            m.attr(ATTR_NONCE, &self.nonce);
            m.integrity(&key);
        }
        m.finish()
    }

    /// When [`TurnClient::poll_send`] should run next.
    pub fn next_timeout(&self) -> Option<Instant> {
        if matches!(self.state, State::Failed(_)) {
            return None;
        }
        let mut next = self.pending.iter().map(|p| p.next_send).min();
        let mut take = |t: Option<Instant>| {
            if let Some(t) = t {
                next = Some(next.map_or(t, |n| n.min(t)));
            }
        };
        if self.state == State::Allocated {
            take(self.refresh_at);
            for p in &self.peers {
                take(p.channel_at);
                take(p.permission_at);
            }
        }
        next
    }

    /// Whether a request waits to go out at once.
    pub fn has_due(&self) -> bool {
        !self.due.is_empty()
            || (self.state == State::Allocated
                && self
                    .peers
                    .iter()
                    .any(|p| p.channel_at.is_none() || p.permission_at.is_none()))
    }
}

/// A STUN message being written.
struct Message(Vec<u8>);

impl Message {
    fn new(method: u16, id: &TransactionId) -> Self {
        let mut b = Vec::with_capacity(160);
        b.extend_from_slice(&method.to_be_bytes());
        b.extend_from_slice(&[0, 0]);
        b.extend_from_slice(&MAGIC.to_be_bytes());
        b.extend_from_slice(id);
        Self(b)
    }

    fn attr(&mut self, ty: u16, value: &[u8]) {
        self.0.extend_from_slice(&ty.to_be_bytes());
        self.0
            .extend_from_slice(&(value.len() as u16).to_be_bytes());
        self.0.extend_from_slice(value);
        let pad = (4 - value.len() % 4) % 4;
        self.0.extend(std::iter::repeat_n(0, pad));
        self.set_len(self.0.len());
    }

    fn xor_address(&mut self, ty: u16, addr: SocketAddr, id: &TransactionId) {
        let cookie = MAGIC.to_be_bytes();
        let port = addr.port() ^ u16::from_be_bytes([cookie[0], cookie[1]]);
        let mut v = vec![0u8, 0];
        v.extend_from_slice(&port.to_be_bytes());
        match addr.ip() {
            IpAddr::V4(ip) => {
                v[1] = 1;
                v.extend(ip.octets().iter().zip(cookie).map(|(b, c)| b ^ c));
            }
            IpAddr::V6(ip) => {
                v[1] = 2;
                let key = cookie.iter().chain(id.iter());
                v.extend(ip.octets().iter().zip(key).map(|(b, k)| b ^ k));
            }
        }
        self.attr(ty, &v);
    }

    fn set_len(&mut self, total: usize) {
        let len = (total - HEADER_LEN) as u16;
        self.0[2..4].copy_from_slice(&len.to_be_bytes());
    }

    /// Appends MESSAGE-INTEGRITY (HMAC-SHA1 with the long-term key).
    fn integrity(&mut self, key: &[u8; 16]) {
        self.set_len(self.0.len() + 24);
        // Invariant: HMAC accepts a key of any length.
        let Ok(mut h) = Hmac::<Sha1>::new_from_slice(key) else {
            return;
        };
        h.update(&self.0);
        let mac = h.finalize().into_bytes();
        self.0
            .extend_from_slice(&ATTR_MESSAGE_INTEGRITY.to_be_bytes());
        self.0.extend_from_slice(&20u16.to_be_bytes());
        self.0.extend_from_slice(&mac);
    }

    fn finish(self) -> Vec<u8> {
        self.0
    }
}

/// The attributes of a received message, read once.
struct Attrs<'a> {
    list: [(u16, &'a [u8]); 16],
    n: usize,
    /// Offset of MESSAGE-INTEGRITY and its value.
    integrity: Option<(usize, &'a [u8])>,
}

impl<'a> Attrs<'a> {
    fn of(bytes: &'a [u8]) -> Option<Self> {
        let len = usize::from(u16::from_be_bytes([bytes[2], bytes[3]]));
        let body = bytes.get(HEADER_LEN..HEADER_LEN + len)?;
        let mut out = Self {
            list: [(0, &[]); 16],
            n: 0,
            integrity: None,
        };
        let mut at = 0;
        while at + 4 <= body.len() {
            let ty = u16::from_be_bytes([body[at], body[at + 1]]);
            let alen = usize::from(u16::from_be_bytes([body[at + 2], body[at + 3]]));
            let value = body.get(at + 4..at + 4 + alen)?;
            if ty == ATTR_MESSAGE_INTEGRITY {
                out.integrity = Some((HEADER_LEN + at, value));
                // Attributes after it are not covered: stop.
                break;
            }
            if out.n < out.list.len() {
                out.list[out.n] = (ty, value);
                out.n += 1;
            }
            at += (4 + alen).div_ceil(4) * 4;
        }
        Some(out)
    }

    fn get(&self, ty: u16) -> Option<&'a [u8]> {
        self.list[..self.n]
            .iter()
            .find(|(t, _)| *t == ty)
            .map(|(_, v)| *v)
    }
}

#[cfg(test)]
#[path = "turn_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "turn_fake.rs"]
pub(crate) mod fake;
