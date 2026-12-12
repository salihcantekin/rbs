//! One pairing, sans-IO: str0m plus the STUN client, the code, the check phrase and the
//! timers of ADR-0139 decisions 4, 6, 7 and 10. The owner thread (`net`) feeds it
//! datagrams and time; tests drive two engines through a simulated network.
//!
//! No socket, thread or clock read happens here: every call takes `now`.

use std::collections::VecDeque;
use std::net::{IpAddr, SocketAddr};
use std::time::{Duration, Instant};

use rbs_peer::{
    CheckPhrase, CodeKind, Envelope, FailureReason, PairingCode, PeerError, PeerEvent, PeerRole,
    PeerState, SessionId, SideSettings, TransportKind, phrase_input,
};
use str0m::change::{SdpAnswer, SdpOffer, SdpPendingOffer};
use str0m::media::{Direction, MediaKind};
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, Input, Output, Rtc};

use crate::compact::{self, CheckExchange, CompactPayload};
use crate::media::{Lane, MediaCounters, MediaState, Received, Track, WriteError};
use crate::stun::{Gatherer, TransactionId};
use crate::{crypto, payload};

/// The send estimate's start before a share's output opens (ADR-0205 decision 6).
const BWE_START_BPS: u64 = 2_500_000;
/// The lowest bitrate the estimate may ask for (ADR-0139 decision 9's floor).
const BWE_FLOOR_BPS: u64 = 300_000;
/// The estimate starts from, and may probe up to, this many times the share's
/// bitrate. str0m paces at 1.1 times the estimate, so an estimate held at the
/// share's own bitrate sent a keyframe ten times a frame's size over about 300 ms and
/// held the frames behind it past the host's jitter target (owner's device test
/// 2026-12-11). The encoder still follows the estimate only up to the share's maximum
/// (`BitrateFeedback`), so this raises the pacing rate, not the bitrate.
const BWE_HEADROOM: u64 = 3;

/// Longest time from DTLS up to the check number (version 2, ADR-0203 decision 3).
pub const CHECK_TIMEOUT: Duration = Duration::from_secs(10);
/// Without any datagram from the peer for this long, consent is lost (RFC 7675); the
/// pairing ends and new codes are needed (ADR-0139 decision 10).
pub const CONSENT_TIMEOUT: Duration = Duration::from_secs(30);
/// Most due timeouts one pump feeds back to str0m before it hands the turn to the
/// socket loop (a bound; the pacer's debt ends a burst long before it).
const MAX_DUE_TIMEOUTS: u32 = 4_096;
/// A timeout this close is fed in the pump instead of waited for in the socket loop,
/// whose shortest wait is far longer.
const DUE_AHEAD: Duration = Duration::from_micros(50);
/// Longest time between connectivity check retransmissions while waiting.
const MAX_CHECK_INTERVAL: Duration = Duration::from_secs(3);
/// Most connectivity check retransmissions str0m is given (see `Engine::new`).
const MAX_RETRANSMITS: usize = 96;
/// While the answering side waits, it sends a small STUN request to every remote
/// candidate this often, so its own NAT keeps admitting the offerer until the answer
/// is pasted (ADR-0139 decision 4: checks kept running until the answer expires).
pub const PUNCH_INTERVAL: Duration = Duration::from_secs(10);

/// Where a pairing is, for both roles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// Gathering candidates; no code yet.
    Gathering,
    /// The offerer's code is ready; no answer taken yet.
    Waiting,
    /// Connectivity checks and DTLS.
    Connecting,
    /// DTLS up.
    Connected {
        /// This side may use media.
        confirmed: bool,
    },
    /// Failed for good.
    Failed(FailureReason),
    /// Closed by this side.
    Closed,
    /// Same network, host only, before an engine exists: looking for the share.
    Discovering,
    /// Same network, host only, before an engine exists: the number run.
    Pairing,
}

impl Phase {
    /// The port's session state for this phase.
    pub fn peer_state(self) -> PeerState {
        match self {
            Phase::Gathering => PeerState::Gathering,
            Phase::Waiting | Phase::Connecting => PeerState::Connecting,
            Phase::Connected { confirmed } => PeerState::Connected { confirmed },
            Phase::Failed(reason) => PeerState::Failed(reason),
            Phase::Closed => PeerState::Closed,
            Phase::Discovering => PeerState::Discovering,
            Phase::Pairing => PeerState::Pairing,
        }
    }

    fn is_over(self) -> bool {
        matches!(self, Phase::Failed(_) | Phase::Closed)
    }
}

/// What a new engine needs.
#[derive(Debug, Clone)]
pub struct Setup {
    /// The pairing session (the offerer picks it; the answerer reads it from the invite).
    pub session_id: SessionId,
    /// Network settings and whether this side checks the phrase.
    pub side: SideSettings,
    /// How long this side's code stays valid.
    pub lifetime: Duration,
    /// The local socket's address (the host candidate's base).
    pub local: SocketAddr,
    /// Resolved STUN servers.
    pub stun_servers: Vec<SocketAddr>,
    /// Write a version 2 (compact) code instead of version 1 (ADR-0203). An answerer
    /// follows the invite's version whatever this says.
    pub compact: bool,
    /// The relay server from `side.relay`, resolved to an IPv4 address; `None` when no
    /// relay is set or its name did not resolve (ADR-0243 decision 1).
    pub relay_server: Option<SocketAddr>,
}

/// A version 2 pairing's state.
struct V2 {
    credentials: ([u8; 4], [u8; 16]),
    remote: Option<CompactPayload>,
    channel: Option<str0m::channel::ChannelId>,
    check: Option<CheckExchange>,
    /// When the check must be done: a peer that never reveals fails here instead of
    /// waiting for the invite's expiry.
    check_by: Option<Instant>,
    /// Tests: this side never sends its check messages (a stalled peer).
    #[cfg(test)]
    mute: bool,
}

/// One pairing.
pub struct Engine {
    role: PeerRole,
    session_id: SessionId,
    rtc: Rtc,
    local_fingerprint: [u8; 32],
    remote_fingerprint: Option<Vec<u8>>,
    gatherer: Gatherer,
    local: SocketAddr,
    omit_private: bool,
    check_phrase: bool,
    phase: Phase,
    gather_deadline: Instant,
    /// When this side's code (or, for an offerer that took an answer, the answer)
    /// expires on the monotonic clock.
    expiry: Instant,
    expires_at_unix: u64,
    lifetime: Duration,
    pending_offer: Option<SdpPendingOffer>,
    remote_offer: Option<SdpOffer>,
    code: Option<PairingCode>,
    phrase: Option<CheckPhrase>,
    events: VecDeque<PeerEvent>,
    last_heard: Option<Instant>,
    transmits: VecDeque<(SocketAddr, Vec<u8>)>,
    answer_taken: bool,
    rtc_timeout: Option<Instant>,
    punch_targets: Vec<SocketAddr>,
    next_punch: Option<Instant>,
    /// ICE credentials seen so far (local and remote), for the owner of the engine to
    /// register as secrets (peer-port.md, Secrets).
    secrets: Vec<String>,
    /// Media sections in this side's offer, which a usable answer matches.
    offer_media: usize,
    media: MediaState,
    v2: Option<V2>,
    rng: ring::rand::SystemRandom,
    /// The pairing was authenticated by a PAKE (the same-network number), so a skipped
    /// check does not leave it open to a party in the middle (ADR-0206 decision 4).
    pake: bool,
    /// The return feed (ADR-0206).
    ret: ReturnFeed,
    /// The relay (ADR-0243 decision 1): its client, or why it is not usable.
    relay: Relay,
}

/// This side's relay (ADR-0243 decision 1). With none set nothing runs.
#[derive(Debug, Default)]
struct Relay {
    /// A relay is set, so this side writes a version 3 code.
    set: bool,
    client: Option<crate::turn::TurnClient>,
    /// Why there is no client although a relay is set (the name did not resolve).
    note: Option<&'static str>,
    /// The code waits this long for the allocation.
    deadline: Option<Instant>,
    /// Reused for each wrapped datagram's header.
    buf: Vec<u8>,
    /// Transaction ids of Send indications (any value; never a request).
    seq: u64,
    /// The last media or DTLS datagram str0m sent went through the relay.
    relayed_path: bool,
}

/// How long a code waits for the relay's allocation (ADR-0243 decision 1).
pub const RELAY_WAIT: Duration = Duration::from_secs(3);

/// The return feed's state on one side (ADR-0206 decisions 3 and 4).
#[derive(Debug, Default)]
struct ReturnFeed {
    /// The host wants return media sent (answering side).
    enabled: bool,
    /// What the sharing side said it can do; the host sends nothing before this.
    peer: Option<compact::ReturnCaps>,
    /// What the sharing side tells the host (sharing side), and the last one sent.
    local: Option<compact::ReturnCaps>,
    sent: Option<compact::ReturnCaps>,
    /// Whether the host records or streams (ADR-0208 rule 9): what the host tells
    /// (answering side) and the last one sent, and what the sharing side heard.
    on_air: Option<compact::OnAir>,
    on_air_sent: Option<compact::OnAir>,
    peer_on_air: Option<compact::OnAir>,
    /// The host's picture limit (ADR-0244 decision 2): what the host tells (answering
    /// side, sent once its check exchange has a result) and what the sharing side heard.
    limit: Option<compact::PictureLimit>,
    limit_sent: bool,
    peer_limit: Option<compact::PictureLimit>,
    /// What the sharing side sends (ADR-0244 decision 6): told once confirmed, heard by
    /// the host.
    info: Option<compact::PictureInfo>,
    info_sent: bool,
    peer_info: Option<compact::PictureInfo>,
}

impl std::fmt::Debug for Engine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Engine")
            .field("role", &self.role)
            .field("session_id", &self.session_id)
            .field("phase", &self.phase)
            .finish_non_exhaustive()
    }
}

fn failed_io(what: &str) -> PeerError {
    PeerError::Io(what.to_owned())
}

/// The SHA-256 fingerprint in an SDP (`a=fingerprint:sha-256 AB:CD:...`).
///
/// `None` unless every fingerprint line in the SDP, at session or media level, is
/// SHA-256 and names the same digest: str0m authenticates DTLS against a media-level
/// fingerprint before the session-level one, so an SDP that carried two could make
/// the check phrase cover a certificate DTLS never checks.
pub fn sdp_fingerprint(sdp: &str) -> Option<Vec<u8>> {
    let mut found: Option<Vec<u8>> = None;
    for line in sdp.lines().map(str::trim) {
        let Some(value) = line.strip_prefix("a=fingerprint:") else {
            continue;
        };
        let hex = value.trim().strip_prefix("sha-256 ")?;
        let bytes: Vec<u8> = hex
            .trim()
            .split(':')
            .map(|h| u8::from_str_radix(h, 16).ok())
            .collect::<Option<_>>()?;
        if bytes.len() != 32 || found.as_ref().is_some_and(|f| *f != bytes) {
            return None;
        }
        found = Some(bytes);
    }
    found
}

/// The number of media sections (`m=` lines) in an SDP.
fn sdp_media_count(sdp: &str) -> usize {
    sdp.lines().filter(|l| l.trim().starts_with("m=")).count()
}

/// The ICE username fragment and password in an SDP (`a=ice-ufrag:`, `a=ice-pwd:`),
/// each once.
pub fn sdp_ice_credentials(sdp: &str) -> Vec<String> {
    sdp.lines()
        .filter_map(|l| {
            let l = l.trim();
            l.strip_prefix("a=ice-ufrag:")
                .or_else(|| l.strip_prefix("a=ice-pwd:"))
        })
        .map(|v| v.trim().to_owned())
        .fold(Vec::new(), |mut out, v| {
            // Each media section repeats the same pair.
            if !out.contains(&v) {
                out.push(v);
            }
            out
        })
}

/// The candidate addresses in an SDP (`a=candidate:<f> <c> udp <prio> <ip> <port> typ ...`).
pub fn sdp_candidates(sdp: &str) -> Vec<SocketAddr> {
    sdp.lines()
        .filter_map(|l| l.trim().strip_prefix("a=candidate:"))
        .filter_map(|c| {
            let mut parts = c.split_whitespace();
            let ip: IpAddr = parts.nth(4)?.parse().ok()?;
            let port: u16 = parts.next()?.parse().ok()?;
            Some(SocketAddr::new(ip, port))
        })
        .take(crate::payload::MAX_CANDIDATES)
        .collect()
}

fn is_private(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_private() || v4.is_loopback() || v4.is_link_local(),
        IpAddr::V6(v6) => {
            v6.is_loopback()
                || (v6.segments()[0] & 0xfe00) == 0xfc00
                || (v6.segments()[0] & 0xffc0) == 0xfe80
        }
    }
}

impl Engine {
    fn new(
        role: PeerRole,
        setup: Setup,
        now: Instant,
        unix_now: u64,
        ids: impl FnMut() -> TransactionId,
    ) -> Result<Self, PeerError> {
        let cert = crypto::certificate::self_signed().map_err(|_| failed_io("certificate"))?;
        let local_fingerprint = crypto::sha256(&cert.certificate);
        let mut config = payload::rtc_config()
            .set_crypto_provider(crypto::provider())
            .set_dtls_cert(cert)
            // The send-side estimate and its pacer (ADR-0205 decision 6). The share's
            // own bitrate replaces this start value when its output opens.
            .enable_bwe(Some(str0m::bwe::Bitrate::bps(BWE_START_BPS)));
        // Keep connectivity checks going for the whole lifetime of the code, so the
        // peer's mapping stays open until the other side pastes (decision 4); consent
        // is judged by `CONSENT_TIMEOUT`, not by str0m's retransmission limit.
        config.set_max_stun_rto(MAX_CHECK_INTERVAL);
        // str0m computes `initial_rto << retransmits`; past about 110 that overflows,
        // so the count is capped and `punch` keeps the path open beyond it.
        let checks = (setup.lifetime.as_secs() / MAX_CHECK_INTERVAL.as_secs()) as usize + 16;
        config.set_max_stun_retransmits(checks.min(MAX_RETRANSMITS));
        let relay = Relay::start(&setup, now);
        if relay.set {
            // Room for a Send indication's 36 bytes: str0m sets its MTU only when the
            // session is built, so a session built while a relay is set sends smaller
            // packets and nothing through the relay is fragmented.
            let target = str0m_proto::DATAGRAM_MTU_TARGET - crate::turn::SEND_OVERHEAD;
            config = config.set_mtu(target..=str0m_proto::DATAGRAM_MTU_WARN);
        }
        let mut rtc = config.build(now);
        let rng = ring::rand::SystemRandom::new();
        let v2 = setup.compact.then(|| {
            let credentials = compact::random_credentials(&rng);
            rtc.direct_api()
                .set_local_ice_credentials(compact::credentials(&credentials.0, &credentials.1));
            V2 {
                credentials,
                remote: None,
                channel: None,
                check: None,
                check_by: None,
                #[cfg(test)]
                mute: false,
            }
        });
        let gatherer = Gatherer::start(setup.stun_servers, now, ids);
        Ok(Self {
            role,
            session_id: setup.session_id,
            rtc,
            local_fingerprint,
            remote_fingerprint: None,
            gatherer,
            local: setup.local,
            omit_private: setup.side.omit_private_addresses,
            check_phrase: setup.side.check_phrase,
            phase: Phase::Gathering,
            gather_deadline: now + setup.side.gathering_timeout,
            expiry: now + setup.lifetime,
            expires_at_unix: unix_now.saturating_add(setup.lifetime.as_secs()),
            lifetime: setup.lifetime,
            pending_offer: None,
            remote_offer: None,
            code: None,
            phrase: None,
            events: VecDeque::new(),
            last_heard: None,
            transmits: VecDeque::new(),
            answer_taken: false,
            rtc_timeout: None,
            punch_targets: Vec::new(),
            next_punch: None,
            secrets: Vec::new(),
            offer_media: 0,
            media: MediaState::default(),
            v2,
            rng,
            pake: false,
            ret: ReturnFeed::default(),
            relay,
        })
    }

    /// The sharing side: starts gathering for an invite.
    pub fn offerer(
        setup: Setup,
        now: Instant,
        unix_now: u64,
        ids: impl FnMut() -> TransactionId,
    ) -> Result<Self, PeerError> {
        Self::new(PeerRole::Offerer, setup, now, unix_now, ids)
    }

    /// The host: reads an invite and starts gathering for its answer.
    pub fn answerer(
        invite: &str,
        mut setup: Setup,
        now: Instant,
        unix_now: u64,
        ids: impl FnMut() -> TransactionId,
    ) -> Result<Self, PeerError> {
        let envelope = Envelope::decode(invite)?;
        envelope.expect(CodeKind::Invite, None, unix_now)?;
        if envelope.transport != TransportKind::WebRtc {
            return Err(PeerError::Code(rbs_peer::CodeError::UnknownTransport));
        }
        if matches!(
            envelope.payload.first(),
            Some(&compact::PAYLOAD_V2 | &compact::PAYLOAD_V3)
        ) {
            let remote = CompactPayload::decode(&envelope.payload)
                .map_err(|_| PeerError::Code(rbs_peer::CodeError::Malformed))?;
            setup.session_id = envelope.session_id;
            setup.compact = true;
            let mut engine = Self::new(PeerRole::Answerer, setup, now, unix_now, ids)?;
            engine.remote_fingerprint = Some(remote.fingerprint.to_vec());
            engine.punch_targets = remote.candidates.clone();
            engine.relay.add_peers(&remote.candidates);
            let creds = remote.credentials();
            engine.secrets = vec![creds.ufrag, creds.pass];
            if let Some(v2) = engine.v2.as_mut() {
                v2.remote = Some(remote);
            }
            return Ok(engine);
        }
        setup.compact = false;
        let sdp = payload::decode(&envelope.payload).map_err(payload_error)?;
        let remote_fingerprint =
            sdp_fingerprint(&sdp).ok_or(PeerError::Code(rbs_peer::CodeError::Malformed))?;
        let offer = SdpOffer::from_sdp_string(&sdp)
            .map_err(|_| PeerError::Code(rbs_peer::CodeError::Malformed))?;
        setup.session_id = envelope.session_id;
        let mut engine = Self::new(PeerRole::Answerer, setup, now, unix_now, ids)?;
        engine.remote_fingerprint = Some(remote_fingerprint);
        engine.punch_targets = sdp_candidates(&sdp);
        engine.secrets = sdp_ice_credentials(&sdp);
        engine.remote_offer = Some(offer);
        Ok(engine)
    }

    /// This side's role.
    pub fn role(&self) -> PeerRole {
        self.role
    }

    /// The pairing session.
    pub fn session_id(&self) -> SessionId {
        self.session_id
    }

    /// The current phase.
    pub fn phase(&self) -> Phase {
        self.phase
    }

    /// This side's code, once gathering is done.
    pub fn code(&self) -> Option<&PairingCode> {
        self.code.as_ref()
    }

    /// The advisory expiry written in this side's code.
    pub fn expires_at_unix(&self) -> u64 {
        self.expires_at_unix
    }

    /// The check phrase, once DTLS is connected.
    pub fn phrase(&self) -> Option<CheckPhrase> {
        self.phrase
    }

    /// ICE credentials found since the last call, to be kept out of logs and reports.
    pub fn take_secrets(&mut self) -> Vec<String> {
        std::mem::take(&mut self.secrets)
    }

    /// The media path: relayed while str0m sends media from the relayed address.
    pub fn path(&self) -> rbs_peer::PeerPath {
        if self.relay.relayed_path {
            rbs_peer::PeerPath::Relayed
        } else {
            rbs_peer::PeerPath::Direct
        }
    }

    /// This side's relay (ADR-0243 decision 1).
    pub fn relay_state(&self) -> rbs_peer::RelayState {
        use rbs_peer::RelayState;
        if !self.relay.set {
            return RelayState::Off;
        }
        match &self.relay.client {
            None => RelayState::NotReached(
                self.relay
                    .note
                    .unwrap_or("the relay server name was not found"),
            ),
            Some(c) => match (c.relayed(), c.failure()) {
                (Some(_), _) => RelayState::Ready,
                (None, Some(f)) => RelayState::NotReached(f.reason()),
                (None, None) => RelayState::Pending,
            },
        }
    }

    /// The next event.
    pub fn poll_event(&mut self) -> Option<PeerEvent> {
        self.events.pop_front()
    }

    /// The sharing side takes the answer.
    pub fn accept_answer(
        &mut self,
        answer: &str,
        now: Instant,
        unix_now: u64,
    ) -> Result<(), PeerError> {
        if self.role != PeerRole::Offerer {
            return Err(PeerError::NotConnected);
        }
        if self.answer_taken {
            return Err(PeerError::AlreadyUsed);
        }
        match self.phase {
            Phase::Waiting => {}
            Phase::Gathering => return Err(PeerError::NotConnected),
            Phase::Failed(_) | Phase::Closed => return Err(PeerError::UnknownSession),
            _ => return Err(PeerError::AlreadyUsed),
        }
        let envelope = Envelope::decode(answer)?;
        envelope.expect(CodeKind::Answer, Some(self.session_id), unix_now)?;
        if self.v2.is_some() {
            return self.accept_compact_answer(&envelope, now, unix_now);
        }
        let sdp = payload::decode(&envelope.payload).map_err(payload_error)?;
        let fingerprint =
            sdp_fingerprint(&sdp).ok_or(PeerError::Code(rbs_peer::CodeError::Malformed))?;
        let answer = SdpAnswer::from_sdp_string(&sdp)
            .map_err(|_| PeerError::Code(rbs_peer::CodeError::Malformed))?;
        // str0m consumes the pending offer even when it refuses the answer, so check
        // what it would refuse first: a damaged or foreign answer then leaves the
        // invite waiting for the right one.
        if sdp_ice_credentials(&sdp).len() != 2 || sdp_media_count(&sdp) != self.offer_media {
            return Err(PeerError::Code(rbs_peer::CodeError::Malformed));
        }
        let pending = self.pending_offer.take().ok_or(PeerError::Closed)?;
        if let Err(_e) = self.rtc.sdp_api().accept_answer(pending, answer) {
            // Not caught above: str0m consumed the pending offer, so this invite
            // cannot take another answer.
            self.fail(FailureReason::Unreachable);
            return Err(PeerError::Code(rbs_peer::CodeError::Malformed));
        }
        self.answer_taken = true;
        self.secrets.extend(sdp_ice_credentials(&sdp));
        self.remote_fingerprint = Some(fingerprint);
        // From here, the answer's lifetime bounds the connection attempt.
        let left = envelope.expires_at_unix.saturating_sub(unix_now);
        self.expiry = now + Duration::from_secs(left).min(self.lifetime);
        self.phase = Phase::Connecting;
        Ok(())
    }

    /// Tests: this side stops sending check messages, as a stalled peer would.
    #[cfg(test)]
    pub(crate) fn mute_check(&mut self) {
        if let Some(v2) = self.v2.as_mut() {
            v2.mute = true;
        }
    }

    /// This side's user confirmed the phrase.
    pub fn confirm(&mut self) -> Result<(), PeerError> {
        match self.phase {
            Phase::Connected { confirmed: false } => {
                self.phase = Phase::Connected { confirmed: true };
                self.events.push_back(PeerEvent::Confirmed);
                Ok(())
            }
            Phase::Connected { confirmed: true } => Ok(()),
            Phase::Failed(_) | Phase::Closed => Err(PeerError::Closed),
            _ => Err(PeerError::NotConnected),
        }
    }

    /// Ends the pairing.
    pub fn close(&mut self) {
        if !self.phase.is_over() {
            self.say_goodbye();
            self.rtc.disconnect();
            self.gatherer.set_keepalive(false, self.gather_deadline);
            self.phase = Phase::Closed;
            self.events.push_back(PeerEvent::Closed);
        }
    }

    /// Version 2, once connected: tells the other side this one closes, and queues
    /// the datagram before str0m is disconnected (the owner thread sends it).
    fn say_goodbye(&mut self) {
        if !matches!(self.phase, Phase::Connected { .. }) {
            return;
        }
        let Some(id) = self.v2.as_ref().and_then(|v2| v2.channel) else {
            return;
        };
        let written = self
            .rtc
            .channel(id)
            .is_some_and(|mut c| c.write(true, compact::GOODBYE).unwrap_or(false));
        if written {
            let now = self.last_heard.unwrap_or(self.gather_deadline);
            self.pump_rtc(now);
        }
    }

    /// Ends the pairing for `reason` from outside the engine (the share-number
    /// guess limit).
    pub(crate) fn abort(&mut self, reason: FailureReason) {
        self.fail(reason);
    }

    fn fail(&mut self, reason: FailureReason) {
        if !self.phase.is_over() {
            self.rtc.disconnect();
            self.gatherer.set_keepalive(false, self.gather_deadline);
            self.phase = Phase::Failed(reason);
            self.events.push_back(PeerEvent::Failed(reason));
        }
    }

    /// A datagram from `from` arrived at the local socket.
    pub fn handle_datagram(&mut self, now: Instant, from: SocketAddr, bytes: &[u8]) {
        if self.phase.is_over() {
            return;
        }
        if crate::stun::is_stun(bytes) && self.gatherer.handle(from, bytes) {
            self.drive(now);
            return;
        }
        let (mut from, mut bytes, mut to) = (from, bytes, self.local);
        if let Some(turn) = self.relay.client.as_mut() {
            match turn.handle(from, bytes, now) {
                crate::turn::Inbound::NotTurn => {}
                crate::turn::Inbound::Consumed => {
                    self.drive(now);
                    return;
                }
                crate::turn::Inbound::Data(peer, data) => {
                    // Media through the relay: str0m sees it arrive on the relayed
                    // address from the peer.
                    let Some(relayed) = turn.relayed() else {
                        return;
                    };
                    (from, bytes, to) = (peer, data, relayed);
                }
            }
        }
        if let Ok(rx) = Receive::new(Protocol::Udp, from, to, bytes) {
            let input = Input::Receive(now, rx);
            if self.rtc.accepts(&input) && self.rtc.handle_input(input).is_ok() {
                self.last_heard = Some(now);
            }
        }
        self.drive(now);
    }

    /// Time passed.
    pub fn handle_timeout(&mut self, now: Instant, mut ids: impl FnMut() -> TransactionId) {
        if self.phase.is_over() {
            return;
        }
        while let Some(send) = self.gatherer.poll_send(now, &mut ids) {
            self.transmits.push_back((send.to, send.bytes.to_vec()));
        }
        if let Some(turn) = self.relay.client.as_mut() {
            while let Some(send) = turn.poll_send(now, &mut ids) {
                self.transmits.push_back(send);
            }
        }
        if self.phase == Phase::Connecting
            && let Some(at) = self.next_punch
            && now >= at
        {
            self.next_punch = Some(now + PUNCH_INTERVAL);
            for &to in &self.punch_targets {
                self.transmits
                    .push_back((to, crate::stun::binding_request(&ids()).to_vec()));
            }
        }
        let _ = self.rtc.handle_input(Input::Timeout(now));
        self.drive(now);
    }

    /// The next datagram to send.
    pub fn poll_transmit(&mut self) -> Option<(SocketAddr, Vec<u8>)> {
        self.transmits.pop_front()
    }

    /// Puts back a datagram the socket could not take yet; it goes first next time.
    pub fn unsend(&mut self, to: SocketAddr, bytes: Vec<u8>) {
        self.transmits.push_front((to, bytes));
    }

    /// When [`Engine::handle_timeout`] should run next.
    pub fn next_timeout(&mut self, now: Instant) -> Instant {
        let mut next = now + Duration::from_secs(1);
        if let Some(t) = self.gatherer.next_timeout() {
            next = next.min(t);
        }
        if let Some(turn) = &self.relay.client {
            if turn.has_due() {
                return now;
            }
            if let Some(t) = turn.next_timeout() {
                next = next.min(t);
            }
        }
        if let Some(t) = self
            .relay
            .deadline
            .filter(|_| self.phase == Phase::Gathering)
        {
            next = next.min(t);
        }
        if matches!(self.phase, Phase::Gathering) {
            next = next.min(self.gather_deadline);
        }
        if let Some(t) = self.next_punch.filter(|_| self.phase == Phase::Connecting) {
            next = next.min(t);
        }
        if !self.transmits.is_empty() {
            // Datagrams wait for room in the socket's buffer: try again soon.
            return now;
        }
        next.min(self.rtc_timeout.unwrap_or(next)).max(now)
    }

    fn drive(&mut self, now: Instant) {
        if self.phase == Phase::Gathering
            && ((self.gatherer.done() && self.relay.ready_for_code(now))
                || now >= self.gather_deadline)
        {
            self.finish_gathering(now);
        }
        self.pump_rtc(now);
        self.drive_check(now);
        self.send_return_caps(now);
        self.send_on_air(now);
        self.send_picture(now);
        self.check_timers(now);
    }

    fn finish_gathering(&mut self, now: Instant) {
        let reflexive = self.gatherer.reflexive();
        let host_ok = !(self.omit_private && is_private(self.local.ip()));
        if reflexive.is_none() && !host_ok {
            self.fail(FailureReason::NoPublicAddress);
            return;
        }
        if host_ok && let Ok(c) = Candidate::host(self.local, "udp") {
            self.rtc.add_local_candidate(c);
        }
        if let Some(addr) = reflexive.filter(|a| *a != self.local)
            && let Ok(c) = Candidate::server_reflexive(addr, self.local, "udp")
        {
            self.rtc.add_local_candidate(c);
        }
        let relayed = self
            .relay
            .client
            .as_ref()
            .and_then(crate::turn::TurnClient::relayed);
        if let Some(addr) = relayed
            && let Ok(c) = Candidate::relayed(addr, self.local, "udp")
        {
            self.rtc.add_local_candidate(c);
        }
        if self.v2.is_some() {
            let mut addresses: Vec<(SocketAddr, compact::CandidateType)> = host_ok
                .then_some((self.local, compact::CandidateType::Host))
                .into_iter()
                .collect();
            addresses.extend(
                reflexive
                    .filter(|a| *a != self.local)
                    .map(|a| (a, compact::CandidateType::ServerReflexive)),
            );
            addresses.extend(relayed.map(|a| (a, compact::CandidateType::Relayed)));
            self.finish_compact(now, addresses);
            return;
        }
        let (kind, sdp) = match self.role {
            PeerRole::Offerer => {
                let mut change = self.rtc.sdp_api();
                let video =
                    change.add_media(MediaKind::Video, Direction::SendOnly, None, None, None);
                let audio =
                    change.add_media(MediaKind::Audio, Direction::SendOnly, None, None, None);
                self.media.set_mids(video, audio);
                let Some((offer, pending)) = change.apply() else {
                    self.fail(FailureReason::Unreachable);
                    return;
                };
                self.pending_offer = Some(pending);
                let sdp = offer.to_sdp_string();
                self.offer_media = sdp_media_count(&sdp);
                (CodeKind::Invite, sdp)
            }
            _ => {
                let Some(offer) = self.remote_offer.take() else {
                    self.fail(FailureReason::Unreachable);
                    return;
                };
                match self.rtc.sdp_api().accept_offer(offer) {
                    Ok(answer) => (CodeKind::Answer, answer.to_sdp_string()),
                    Err(_) => {
                        self.fail(FailureReason::Unreachable);
                        return;
                    }
                }
            }
        };
        self.secrets.extend(sdp_ice_credentials(&sdp));
        let envelope = Envelope::new(
            kind,
            TransportKind::WebRtc,
            self.session_id,
            self.expires_at_unix,
            payload::encode(&sdp),
        );
        match envelope.encode() {
            Ok(code) => self.code = Some(code),
            Err(_) => {
                self.fail(FailureReason::Unreachable);
                return;
            }
        }
        self.gatherer.set_keepalive(true, now);
        self.phase = match self.role {
            PeerRole::Offerer => Phase::Waiting,
            _ => Phase::Connecting,
        };
        if self.role != PeerRole::Offerer {
            self.events.push_back(PeerEvent::AnswerReady);
            self.next_punch = Some(now + PUNCH_INTERVAL);
        }
    }

    fn pump_rtc(&mut self, now: Instant) {
        // The pacer sends one packet per poll and then asks for a timeout at once
        // (`t <= now`). Feeding it here, not on the next turn of the socket loop, keeps
        // the pacer at its rate: a socket wait per packet (at least a timer tick, 1 to
        // 16 ms by OS) held video to about 1 Mbit/s whatever the estimate, so its
        // frames fell further behind the sound every second.
        let mut due = 0;
        loop {
            match self.rtc.poll_output() {
                Ok(Output::Timeout(t)) if t <= now + DUE_AHEAD && due < MAX_DUE_TIMEOUTS => {
                    due += 1;
                    // The pacer's "at once" is often a microsecond ahead: it is fed
                    // as due. A later input a few microseconds before it is safe:
                    // str0m ignores a timeout that goes back and still takes a datagram.
                    if self.rtc.handle_input(Input::Timeout(t.max(now))).is_err() {
                        self.fail(FailureReason::Disconnected);
                        break;
                    }
                }
                Ok(Output::Timeout(t)) => {
                    self.rtc_timeout = Some(t);
                    break;
                }
                Ok(Output::Transmit(t)) => {
                    match self.relay.wrap(t.source, t.destination, &t.contents) {
                        Wrapped::Direct => {
                            self.transmits
                                .push_back((t.destination, t.contents.to_vec()));
                        }
                        Wrapped::Relay(out) => self.transmits.push_back(out),
                        Wrapped::Drop => {}
                    }
                }
                Ok(Output::Event(event)) => self.on_event(event, now),
                Err(_) => {
                    self.fail(FailureReason::Disconnected);
                    break;
                }
            }
        }
    }

    fn on_event(&mut self, event: Event, now: Instant) {
        if let Event::Connected = event {
            self.connected(now);
            return;
        }
        if let Event::ChannelData(data) = &event
            && let Some(v2) = self.v2.as_mut()
            && v2.channel == Some(data.id)
        {
            // The exchange takes messages only until it has a result: a message that
            // came in the same input as its last one is the next kind (ADR-0244
            // decision 1).
            if let Some(check) = v2.check.as_mut().filter(|c| c.result().is_none()) {
                check.receive(&data.data);
            } else if let Some(limit) = compact::PictureLimit::parse(&data.data) {
                // Only the sharing side reads it.
                if self.role == PeerRole::Offerer {
                    self.ret.peer_limit = Some(limit);
                }
            } else if let Some(info) = compact::PictureInfo::parse(&data.data) {
                // Only the host reads it.
                if self.role == PeerRole::Answerer {
                    self.ret.peer_info = Some(info);
                }
            } else if let Some(caps) = compact::ReturnCaps::parse(&data.data) {
                // Only the host reads it; a sharing side ignores it.
                if self.role == PeerRole::Answerer {
                    self.ret.peer = Some(caps);
                }
            } else if let Some(on_air) = compact::OnAir::parse(&data.data) {
                // Only the sharing side reads it.
                if self.role == PeerRole::Offerer {
                    self.ret.peer_on_air = Some(on_air);
                }
            } else if data.data == compact::GOODBYE {
                // The other side closed: end now, not after the consent timeout.
                self.rtc.disconnect();
                self.gatherer.set_keepalive(false, now);
                self.phase = Phase::Closed;
                self.events.push_back(PeerEvent::Closed);
            }
            return;
        }
        let confirmed = self.is_confirmed();
        self.media.on_event(&event, confirmed);
    }

    fn is_confirmed(&self) -> bool {
        self.phase == Phase::Connected { confirmed: true }
    }

    /// The sharing side writes one frame (an H.264 access unit in Annex B, or one Opus
    /// packet). Refused until this side is confirmed (ADR-0139 decision 6).
    pub fn write_media(
        &mut self,
        now: Instant,
        track: Track,
        capture_nanos: u64,
        data: &[u8],
    ) -> Result<(), WriteError> {
        // The sharing side writes its program; the host writes the return, and only
        // when it is open (ADR-0206 decisions 3 and 4).
        let lane = match self.role {
            PeerRole::Answerer => self.return_open().then_some(Lane::Return),
            PeerRole::Offerer => self.is_confirmed().then_some(Lane::Share),
            _ => None,
        };
        let result = self
            .media
            .write(&mut self.rtc, lane, now, track, capture_nanos, data);
        self.pump_rtc(now);
        result
    }

    /// The host side's next received frame (only after this side is confirmed).
    pub fn poll_received(&mut self) -> Option<Received> {
        self.media.poll_received()
    }

    /// True once after the received queue dropped a video frame.
    pub fn take_lost_video(&mut self) -> bool {
        self.media.take_lost_video()
    }

    /// The host side asks the sharer for a keyframe.
    pub fn request_keyframe(&mut self, now: Instant) -> bool {
        // The sharing side receives the return's video; the host receives the share's.
        let ret = self.role == PeerRole::Offerer;
        let sent = self.media.request_keyframe(&mut self.rtc, ret);
        self.pump_rtc(now);
        sent
    }

    /// Media counters.
    pub fn media_counters(&self) -> MediaCounters {
        self.media.counters()
    }

    /// The congestion estimate towards the peer, in bits per second.
    pub fn bitrate_estimate(&self) -> Option<u64> {
        self.media.estimate()
    }

    /// Starts the send estimate again from [`BWE_HEADROOM`] times `bps` and lets it
    /// probe up to that, never below the share's floor (ADR-0139 decision 9). 0 does
    /// nothing.
    pub fn set_send_bitrate(&mut self, bps: u64) {
        if bps == 0 {
            return;
        }
        let headroom = bps.saturating_mul(BWE_HEADROOM);
        let desired = str0m::bwe::Bitrate::bps(headroom.max(BWE_FLOOR_BPS));
        let mut bwe = self.rtc.bwe();
        bwe.reset(desired);
        bwe.set_bitrate(str0m::bwe::Bitrate::bps(BWE_FLOOR_BPS), desired);
    }

    /// The pairing was authenticated by a PAKE (same-network number), not only by a
    /// check the user may have skipped.
    pub(crate) fn set_pake_authenticated(&mut self) {
        self.pake = true;
    }

    /// Tests: delivers `data` on the check channel while a finished check exchange is
    /// still held, as when the exchange's last message and the next one arrive in one
    /// input (ADR-0244 decision 1).
    #[cfg(test)]
    pub(crate) fn deliver_after_finished_check_for_test(
        &mut self,
        finished: CheckExchange,
        data: &[u8],
        now: Instant,
    ) {
        let id = self
            .v2
            .as_ref()
            .and_then(|v| v.channel)
            .expect("check channel");
        if let Some(v2) = self.v2.as_mut() {
            v2.check = Some(finished);
        }
        self.on_event(
            Event::ChannelData(str0m::channel::ChannelData {
                id,
                binary: true,
                data: data.to_vec(),
            }),
            now,
        );
    }

    /// Tests: this side's check was skipped, as when its user turned the check off.
    #[cfg(test)]
    pub(crate) fn skip_check_for_test(&mut self) {
        self.check_phrase = false;
    }

    /// The host turns the return media on or off (ADR-0206). Nothing is sent until the
    /// gates of [`Engine::return_open`] also hold.
    pub fn set_return_enabled(&mut self, enabled: bool) {
        self.ret.enabled = enabled;
    }

    /// The sharing side's answer to "can you receive a return": sent on the check
    /// channel once this side is confirmed, again when it changes.
    pub fn set_local_return_caps(&mut self, caps: Option<compact::ReturnCaps>) {
        self.ret.local = caps;
    }

    /// The host tells its guest whether it records or streams (ADR-0208 rule 9): sent
    /// on the check channel once this side is confirmed, again when it changes.
    pub fn set_on_air(&mut self, on_air: Option<compact::OnAir>) {
        self.ret.on_air = on_air;
    }

    /// What the host said about recording or streaming (sharing side), `None` before
    /// that or from an older host.
    pub fn peer_on_air(&self) -> Option<compact::OnAir> {
        self.ret.peer_on_air
    }

    /// The host's picture limit (answering side): sent once, as soon as this side's
    /// check exchange has a result (ADR-0244 decision 2).
    pub fn set_picture_limit(&mut self, limit: Option<compact::PictureLimit>) {
        self.ret.limit = limit;
    }

    /// What the host said its picture limit is (sharing side), `None` before that or
    /// from an older host.
    pub fn peer_picture_limit(&self) -> Option<compact::PictureLimit> {
        self.ret.peer_limit
    }

    /// What the sharing side sends (sharing side): sent once, once confirmed
    /// (ADR-0244 decision 6).
    pub fn set_picture_info(&mut self, info: Option<compact::PictureInfo>) {
        self.ret.info = info;
    }

    /// What the sharing side said it sends (host side), `None` before that or from an
    /// older guest.
    pub fn peer_picture_info(&self) -> Option<compact::PictureInfo> {
        self.ret.peer_info
    }

    /// What the sharing side said it can do (host side), or `None` before that.
    pub fn peer_return_caps(&self) -> Option<compact::ReturnCaps> {
        self.ret.peer
    }

    /// Whether the host's check protects this pairing: the check was shown (and, to be
    /// confirmed, done), or a PAKE authenticated it (ADR-0206 decision 4).
    pub fn is_authenticated(&self) -> bool {
        self.check_phrase || self.pake
    }

    /// The host may send return media: this side is confirmed and authenticated, the
    /// host turned the return on, and the sharing side said it can receive one.
    pub fn return_open(&self) -> bool {
        self.role == PeerRole::Answerer
            && self.is_confirmed()
            && self.is_authenticated()
            && self.ret.enabled
            && self.ret.peer.is_some()
    }

    /// The sharing side sends its capability message once confirmed (and again on a
    /// change), on the check channel.
    fn send_return_caps(&mut self, now: Instant) {
        if self.role != PeerRole::Offerer || !self.is_confirmed() || self.ret.local == self.ret.sent
        {
            return;
        }
        let (Some(caps), Some(id)) = (self.ret.local, self.v2.as_ref().and_then(|v| v.channel))
        else {
            return;
        };
        let written = self
            .rtc
            .channel(id)
            .is_some_and(|mut c| c.write(true, &caps.message()).unwrap_or(false));
        if written {
            self.ret.sent = Some(caps);
            self.pump_rtc(now);
        }
    }

    /// The host sends whether it records or streams once confirmed (and again on a
    /// change), on the check channel.
    fn send_on_air(&mut self, now: Instant) {
        if self.role != PeerRole::Answerer
            || !self.is_confirmed()
            || self.ret.on_air == self.ret.on_air_sent
        {
            return;
        }
        let (Some(on_air), Some(id)) = (self.ret.on_air, self.v2.as_ref().and_then(|v| v.channel))
        else {
            return;
        };
        let written = self
            .rtc
            .channel(id)
            .is_some_and(|mut c| c.write(true, &on_air.message()).unwrap_or(false));
        if written {
            self.ret.on_air_sent = Some(on_air);
            self.pump_rtc(now);
        }
    }

    /// The host's limit once its check exchange has a result; the sharing side's info
    /// once confirmed. Each is written once on the check channel (ADR-0244).
    fn send_picture(&mut self, now: Instant) {
        let message = match self.role {
            PeerRole::Answerer
                if !self.ret.limit_sent && matches!(self.phase, Phase::Connected { .. }) =>
            {
                self.ret.limit.map(|l| l.message().to_vec())
            }
            PeerRole::Offerer if !self.ret.info_sent && self.is_confirmed() => {
                self.ret.info.map(|i| i.message().to_vec())
            }
            _ => None,
        };
        let (Some(message), Some(id)) = (message, self.v2.as_ref().and_then(|v| v.channel)) else {
            return;
        };
        let written = self
            .rtc
            .channel(id)
            .is_some_and(|mut c| c.write(true, &message).unwrap_or(false));
        if written {
            if self.role == PeerRole::Answerer {
                self.ret.limit_sent = true;
            } else {
                self.ret.info_sent = true;
            }
            self.pump_rtc(now);
        }
    }

    fn connected(&mut self, now: Instant) {
        if !matches!(self.phase, Phase::Connecting) {
            return;
        }
        let Some(remote) = self.remote_fingerprint.as_deref() else {
            self.fail(FailureReason::FingerprintMismatch);
            return;
        };
        if let Some(v2) = self.v2.as_mut() {
            // Version 2: the check number comes from the commit-then-reveal on the
            // check channel; the phase stays Connecting until it is known.
            let (Ok(remote), local) = (<[u8; 32]>::try_from(remote), self.local_fingerprint) else {
                self.fail(FailureReason::FingerprintMismatch);
                return;
            };
            let offerer = self.role == PeerRole::Offerer;
            let (o, a) = if offerer {
                (local, remote)
            } else {
                (remote, local)
            };
            v2.check = Some(CheckExchange::new(
                offerer,
                self.session_id,
                o,
                a,
                &self.rng,
            ));
            v2.check_by = Some(now + CHECK_TIMEOUT);
            self.last_heard = Some(now);
            self.gatherer.set_keepalive(false, now);
            return;
        }
        let (offerer, answerer) = match self.role {
            PeerRole::Offerer => (&self.local_fingerprint[..], remote),
            _ => (remote, &self.local_fingerprint[..]),
        };
        let phrase = phrase_input(self.session_id, offerer, answerer)
            .ok()
            .and_then(|input| CheckPhrase::from_digest(&crypto::sha256(&input)).ok());
        let Some(phrase) = phrase else {
            self.fail(FailureReason::FingerprintMismatch);
            return;
        };
        self.shown_phrase(now, phrase);
    }

    /// Both sides know what to compare: the session is connected.
    fn shown_phrase(&mut self, now: Instant, phrase: CheckPhrase) {
        self.phrase = Some(phrase);
        self.last_heard = Some(now);
        self.gatherer.set_keepalive(false, now);
        self.phase = Phase::Connected {
            confirmed: !self.check_phrase,
        };
        self.events.push_back(PeerEvent::Connected { phrase });
        if !self.check_phrase {
            self.events.push_back(PeerEvent::Confirmed);
        }
    }

    /// Version 2: builds this side's compact code from its candidates; the answerer
    /// also starts the connection, since it knows the invite.
    fn finish_compact(
        &mut self,
        now: Instant,
        addresses: Vec<(SocketAddr, compact::CandidateType)>,
    ) {
        let Some(v2) = self.v2.as_mut() else {
            return;
        };
        // A side with a relay set writes version 3, whether it invites or answers;
        // without one, version 2 as before (ADR-0243 decision 1).
        let own = if self.relay.set {
            CompactPayload::new_typed(self.local_fingerprint, v2.credentials, addresses)
        } else {
            let plain = addresses.into_iter().map(|(a, _)| a).collect();
            CompactPayload::new(self.local_fingerprint, v2.credentials, plain)
        };
        let secrets = own.credentials();
        self.secrets.extend([secrets.ufrag, secrets.pass]);
        let (video, audio) = (compact::VIDEO_MID.into(), compact::AUDIO_MID.into());
        self.media.set_mids(video, audio);
        self.media.set_return_mids(
            compact::RETURN_VIDEO_MID.into(),
            compact::RETURN_AUDIO_MID.into(),
        );
        let kind = match self.role {
            PeerRole::Offerer => CodeKind::Invite,
            _ => {
                let Some(remote) = v2.remote.as_ref() else {
                    self.fail(FailureReason::Unreachable);
                    return;
                };
                match compact::start(&mut self.rtc, false, self.session_id, remote) {
                    Ok(channel) => v2.channel = Some(channel),
                    Err(_) => {
                        self.fail(FailureReason::Unreachable);
                        return;
                    }
                }
                CodeKind::Answer
            }
        };
        let envelope = Envelope::new(
            kind,
            TransportKind::WebRtc,
            self.session_id,
            self.expires_at_unix,
            own.encode(),
        );
        match envelope.encode_compact() {
            Ok(code) => self.code = Some(code),
            Err(_) => {
                self.fail(FailureReason::Unreachable);
                return;
            }
        }
        self.gatherer.set_keepalive(true, now);
        self.phase = match self.role {
            PeerRole::Offerer => Phase::Waiting,
            _ => Phase::Connecting,
        };
        if self.role != PeerRole::Offerer {
            self.events.push_back(PeerEvent::AnswerReady);
            self.next_punch = Some(now + PUNCH_INTERVAL);
        }
    }

    /// Version 2: the sharing side takes the host's compact answer.
    fn accept_compact_answer(
        &mut self,
        envelope: &Envelope,
        now: Instant,
        unix_now: u64,
    ) -> Result<(), PeerError> {
        let remote = CompactPayload::decode(&envelope.payload)
            .map_err(|_| PeerError::Code(rbs_peer::CodeError::Malformed))?;
        let channel = compact::start(&mut self.rtc, true, self.session_id, &remote)
            .map_err(|_| PeerError::Code(rbs_peer::CodeError::Malformed))?;
        let creds = remote.credentials();
        self.secrets.extend([creds.ufrag, creds.pass]);
        self.remote_fingerprint = Some(remote.fingerprint.to_vec());
        self.relay.add_peers(&remote.candidates);
        if let Some(v2) = self.v2.as_mut() {
            v2.channel = Some(channel);
            v2.remote = Some(remote);
        }
        self.answer_taken = true;
        let left = envelope.expires_at_unix.saturating_sub(unix_now);
        self.expiry = now + Duration::from_secs(left).min(self.lifetime);
        self.phase = Phase::Connecting;
        self.pump_rtc(now);
        Ok(())
    }

    /// Version 2: sends the check messages as the channel takes them, and finishes
    /// the connection once the check number is known. A protocol error is final.
    fn drive_check(&mut self, now: Instant) {
        let Some(v2) = self.v2.as_mut() else {
            return;
        };
        #[cfg(test)]
        if v2.mute {
            self.check_timers(now);
            return;
        }
        let (Some(check), Some(id)) = (v2.check.as_mut(), v2.channel) else {
            return;
        };
        let mut sent = false;
        while let Some(message) = check.take_outgoing() {
            let written = self
                .rtc
                .channel(id)
                .is_some_and(|mut channel| channel.write(true, &message).unwrap_or(false));
            if !written {
                check.put_back(message);
                break;
            }
            sent = true;
        }
        let result = check.result().filter(|_| !check.has_outgoing());
        if sent {
            self.pump_rtc(now);
        }
        match result {
            Some(Ok(number)) => {
                if let Some(v2) = self.v2.as_mut() {
                    v2.check = None;
                }
                self.shown_phrase(now, number);
            }
            Some(Err(())) => self.fail(FailureReason::FingerprintMismatch),
            None => {}
        }
    }

    fn check_timers(&mut self, now: Instant) {
        let check_late = self
            .v2
            .as_ref()
            .is_some_and(|v2| v2.check.is_some() && v2.check_by.is_some_and(|by| now >= by));
        if check_late {
            self.fail(FailureReason::FingerprintMismatch);
            return;
        }
        match self.phase {
            Phase::Waiting if now >= self.expiry => self.fail(FailureReason::Expired),
            Phase::Connecting if now >= self.expiry => self.fail(FailureReason::Unreachable),
            Phase::Connected { .. }
                if self.last_heard.is_some_and(|t| now >= t + CONSENT_TIMEOUT) =>
            {
                self.fail(FailureReason::Disconnected);
            }
            _ => {}
        }
    }
}

fn payload_error(e: payload::PayloadError) -> PeerError {
    PeerError::Code(match e {
        payload::PayloadError::NewerVersion => rbs_peer::CodeError::NewerVersion { version: 2 },
        _ => rbs_peer::CodeError::Malformed,
    })
}

impl Relay {
    fn start(setup: &Setup, now: Instant) -> Self {
        let Some(relay) = setup.side.relay.as_ref() else {
            return Self::default();
        };
        let client = setup
            .relay_server
            .filter(SocketAddr::is_ipv4)
            .map(|server| {
                crate::turn::TurnClient::start(server, &relay.user, relay.password.expose())
            });
        Self {
            set: true,
            note: client
                .is_none()
                .then_some("the relay server name was not found"),
            client,
            deadline: Some(now + RELAY_WAIT),
            buf: Vec::with_capacity(str0m_proto::DATAGRAM_MTU_WARN + crate::turn::SEND_OVERHEAD),
            seq: 0,
            relayed_path: false,
        }
    }

    /// Permissions and channels for the other side's addresses.
    fn add_peers(&mut self, candidates: &[SocketAddr]) {
        if let Some(c) = self.client.as_mut() {
            for &a in candidates {
                c.add_peer(a);
            }
        }
    }

    /// The code may be written: no relay, the allocation settled, or the wait is over.
    fn ready_for_code(&self, now: Instant) -> bool {
        match &self.client {
            None => true,
            Some(c) => c.settled() || self.deadline.is_none_or(|t| now >= t),
        }
    }

    /// A datagram str0m sends from `source`: through the relay when that is the
    /// relayed address (wrapped, to the server), else `None` (sent as it is). Notes
    /// which path media takes.
    fn wrap(&mut self, source: SocketAddr, to: SocketAddr, data: &[u8]) -> Wrapped {
        let Some(client) = self.client.as_ref() else {
            return Wrapped::Direct;
        };
        let relayed = client.relayed();
        let through = relayed == Some(source);
        if !crate::stun::is_stun(data) {
            self.relayed_path = through;
        }
        if !through {
            return Wrapped::Direct;
        }
        self.seq = self.seq.wrapping_add(1);
        let mut id = [0u8; 12];
        id[4..].copy_from_slice(&self.seq.to_be_bytes());
        if client.wrap(to, data, &mut self.buf, &id) {
            Wrapped::Relay((client.server(), self.buf.clone()))
        } else {
            // A peer the relay has no permission for: dropped, ICE retries.
            Wrapped::Drop
        }
    }
}

/// What becomes of a datagram str0m sends.
enum Wrapped {
    /// Sent as it is.
    Direct,
    /// Wrapped for the relay server.
    Relay((SocketAddr, Vec<u8>)),
    /// Through the relay to an address it has no permission for.
    Drop,
}
