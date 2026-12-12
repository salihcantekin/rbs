//! Version 2 pairing (ADR-0203 decisions 2 and 3): no SDP. The payload carries the
//! fingerprint, ICE credentials as random bytes and at most 4 candidates; both sides
//! set each other up through str0m's direct API with fixed mids, SSRCs derived from
//! the session, and one negotiated data channel that carries the check number's
//! commit-then-reveal and is closed after it.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use rbs_peer::{CheckPhrase, SessionId, check_number_input};
use ring::rand::{SecureRandom, SystemRandom};
use str0m::Rtc;
use str0m::channel::{ChannelConfig, ChannelId};
use str0m::config::Fingerprint;
use str0m::ice::IceCreds;
use str0m::media::{MediaKind, Mid};
use str0m::rtp::Ssrc;

use crate::crypto;

/// First payload byte of version 2 (version 1 payloads start with `1`).
pub const PAYLOAD_V2: u8 = 2;
/// The sharing side's video and audio mids.
pub const VIDEO_MID: &str = "v";
/// See [`VIDEO_MID`].
pub const AUDIO_MID: &str = "a";
/// The return media's video and audio mids (ADR-0206 decision 2): the answering side
/// sends, the sharing side receives. Declared at start on both sides; nothing flows
/// until the return is enabled.
pub const RETURN_VIDEO_MID: &str = "rv";
/// See [`RETURN_VIDEO_MID`].
pub const RETURN_AUDIO_MID: &str = "ra";
/// The negotiated stream id of the check channel.
const CHECK_STREAM: u16 = 1;
/// Sent on the check channel by a side that closes, after the check: the other side
/// ends at once instead of after the 30 s consent timeout.
pub const GOODBYE: &[u8] = &[4];
/// Sent on the check channel by the sharing side once it is confirmed, and again when
/// it changes (ADR-0206 decision 3): `[RETURN_CAPS, version, flags]`. A host that never
/// received it sends no return media.
pub const RETURN_CAPS: u8 = 5;
/// The return capability version this build speaks.
pub const RETURN_VERSION: u8 = 1;
/// The sharing side plays the return on headphones.
pub const CAP_HEADPHONES: u8 = 1;
/// The sharing side can keep the return's sound and window out of its own capture.
pub const CAP_EXCLUDE_CAPTURE: u8 = 2;
/// The sharing side runs echo cancellation on its microphone against the return
/// (ADR-0207), so the return is safe without headphones.
pub const CAP_ECHO_CANCEL: u8 = 4;
/// Sent on the check channel by the host once it is confirmed, and again when it
/// changes (ADR-0208 rule 9): `[ON_AIR, value]`, the value an [`OnAir`]. An older
/// guest ignores it.
pub const ON_AIR: u8 = 6;
/// Check-channel message: the host's picture limit (ADR-0244 decision 2).
pub const PICTURE_LIMIT: u8 = 7;
/// Check-channel message: what the sharing side sends (ADR-0244 decision 6).
pub const PICTURE_INFO: u8 = 8;
/// At most this many candidates, at most one of them IPv6.
pub const MAX_V2_CANDIDATES: usize = 4;
/// The compact payload version with typed candidates, written by a side with a relay
/// set (ADR-0243 decision 1).
pub const PAYLOAD_V3: u8 = 3;
/// Most candidates in a version 3 payload, at most [`MAX_V3_IPV6`] of them IPv6. One
/// slot is always kept for the relay.
pub const MAX_V3_CANDIDATES: usize = 5;
/// Most IPv6 candidates in a version 3 payload.
pub const MAX_V3_IPV6: usize = 2;

/// A candidate's type in a version 3 payload: the other side adds it as that type, so
/// ICE prefers every direct pair to the relay.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CandidateType {
    /// A local interface address.
    Host,
    /// The address a STUN server saw.
    ServerReflexive,
    /// A relay server's allocated address.
    Relayed,
}

impl CandidateType {
    fn byte(self) -> u8 {
        match self {
            Self::Host => 0,
            Self::ServerReflexive => 1,
            Self::Relayed => 2,
        }
    }

    fn from_byte(b: u8) -> Option<Self> {
        match b {
            0 => Some(Self::Host),
            1 => Some(Self::ServerReflexive),
            2 => Some(Self::Relayed),
            _ => None,
        }
    }
}
const FP_LEN: usize = 32;
const UFRAG_LEN: usize = 4;
const PWD_LEN: usize = 16;
const FIXED_LEN: usize = 1 + FP_LEN + UFRAG_LEN + PWD_LEN + 1;

/// Why a version 2 payload was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompactError {
    /// Damaged, truncated or with trailing bytes.
    Malformed,
    /// More candidates than allowed, or more than one IPv6.
    TooManyCandidates,
}

/// One side's version 2 payload.
#[derive(Clone, PartialEq, Eq)]
pub struct CompactPayload {
    /// SHA-256 of the DTLS certificate.
    pub fingerprint: [u8; FP_LEN],
    ufrag: [u8; UFRAG_LEN],
    pwd: [u8; PWD_LEN],
    /// Addresses the peer may reach this side at.
    pub candidates: Vec<SocketAddr>,
    /// Each candidate's type (all [`CandidateType::Host`] in version 2).
    pub types: Vec<CandidateType>,
    /// Written as version 3 (typed candidates).
    pub typed: bool,
}

impl std::fmt::Debug for CompactPayload {
    /// Leaves out the ICE credentials.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CompactPayload")
            .field("candidates", &self.candidates.len())
            .finish_non_exhaustive()
    }
}

/// Fresh random ICE credential bytes.
pub fn random_credentials(rng: &SystemRandom) -> ([u8; UFRAG_LEN], [u8; PWD_LEN]) {
    let mut ufrag = [0u8; UFRAG_LEN];
    let mut pwd = [0u8; PWD_LEN];
    // Without an entropy source the certificate could not be made either.
    let _ = rng.fill(&mut ufrag);
    let _ = rng.fill(&mut pwd);
    (ufrag, pwd)
}

/// Lower-case hex: 8 characters for the ufrag, 32 for the password (RFC 8839 allows
/// these characters and asks for at least 4 and 22).
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// ICE credentials from their bytes.
pub fn credentials(ufrag: &[u8; UFRAG_LEN], pwd: &[u8; PWD_LEN]) -> IceCreds {
    IceCreds {
        ufrag: hex(ufrag),
        pass: hex(pwd),
    }
}

impl CompactPayload {
    /// A payload for this side.
    pub fn new(
        fingerprint: [u8; FP_LEN],
        (ufrag, pwd): ([u8; UFRAG_LEN], [u8; PWD_LEN]),
        candidates: Vec<SocketAddr>,
    ) -> Self {
        let types = vec![CandidateType::Host; candidates.len()];
        Self {
            fingerprint,
            ufrag,
            pwd,
            candidates,
            types,
            typed: false,
        }
    }

    /// A version 3 payload: typed candidates (ADR-0243 decision 1). Past the limits,
    /// the first relayed candidate is kept, then IPv4, then up to two IPv6.
    pub fn new_typed(
        fingerprint: [u8; FP_LEN],
        (ufrag, pwd): ([u8; UFRAG_LEN], [u8; PWD_LEN]),
        candidates: Vec<(SocketAddr, CandidateType)>,
    ) -> Self {
        let relay = candidates
            .iter()
            .find(|(_, t)| *t == CandidateType::Relayed)
            .copied();
        let others = candidates
            .iter()
            .filter(|(_, t)| *t != CandidateType::Relayed);
        let v4 = others.clone().filter(|(a, _)| a.is_ipv4());
        let v6 = others.filter(|(a, _)| a.is_ipv6()).take(MAX_V3_IPV6);
        let room = MAX_V3_CANDIDATES - 1;
        let mut kept: Vec<(SocketAddr, CandidateType)> = v4.chain(v6).copied().take(room).collect();
        kept.extend(relay);
        Self {
            fingerprint,
            ufrag,
            pwd,
            candidates: kept.iter().map(|(a, _)| *a).collect(),
            types: kept.iter().map(|(_, t)| *t).collect(),
            typed: true,
        }
    }

    /// The ICE credentials it carries.
    pub fn credentials(&self) -> IceCreds {
        credentials(&self.ufrag, &self.pwd)
    }

    /// The bytes: version, fingerprint, ufrag, password, candidate count, then each
    /// candidate as `4` + IPv4 + port or `6` + IPv6 + port. Candidates past the limits
    /// are left out (IPv4 first).
    pub fn encode(&self) -> Vec<u8> {
        if self.typed {
            return self.encode_v3();
        }
        let mut out = Vec::with_capacity(FIXED_LEN + MAX_V2_CANDIDATES * 7 + 12);
        out.push(PAYLOAD_V2);
        out.extend_from_slice(&self.fingerprint);
        out.extend_from_slice(&self.ufrag);
        out.extend_from_slice(&self.pwd);
        let mut v4: Vec<_> = self.candidates.iter().filter(|a| a.is_ipv4()).collect();
        let v6 = self.candidates.iter().find(|a| a.is_ipv6());
        v4.truncate(MAX_V2_CANDIDATES - usize::from(v6.is_some()));
        let all: Vec<&SocketAddr> = v4.into_iter().chain(v6).collect();
        // At most MAX_V2_CANDIDATES.
        out.push(all.len() as u8);
        for a in all {
            match a.ip() {
                IpAddr::V4(ip) => {
                    out.push(4);
                    out.extend_from_slice(&ip.octets());
                }
                IpAddr::V6(ip) => {
                    out.push(6);
                    out.extend_from_slice(&ip.octets());
                }
            }
            out.extend_from_slice(&a.port().to_be_bytes());
        }
        out
    }

    /// Version 3: as version 2, but each candidate starts with its type byte (0 host,
    /// 1 server-reflexive, 2 relayed). At most 5 candidates, at most 2 IPv6: 118 bytes
    /// at most.
    fn encode_v3(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(FIXED_LEN + MAX_V3_CANDIDATES * 20);
        out.push(PAYLOAD_V3);
        out.extend_from_slice(&self.fingerprint);
        out.extend_from_slice(&self.ufrag);
        out.extend_from_slice(&self.pwd);
        // Held to the limits by `new_typed`.
        out.push(self.candidates.len() as u8);
        for (a, t) in self.candidates.iter().zip(&self.types) {
            out.push(t.byte());
            match a.ip() {
                IpAddr::V4(ip) => {
                    out.push(4);
                    out.extend_from_slice(&ip.octets());
                }
                IpAddr::V6(ip) => {
                    out.push(6);
                    out.extend_from_slice(&ip.octets());
                }
            }
            out.extend_from_slice(&a.port().to_be_bytes());
        }
        out
    }

    /// Reads a payload whose first byte is [`PAYLOAD_V2`] or [`PAYLOAD_V3`].
    pub fn decode(bytes: &[u8]) -> Result<Self, CompactError> {
        let typed = match bytes.first() {
            Some(&PAYLOAD_V2) => false,
            Some(&PAYLOAD_V3) => true,
            _ => return Err(CompactError::Malformed),
        };
        if bytes.len() < FIXED_LEN {
            return Err(CompactError::Malformed);
        }
        let (max, max_v6) = if typed {
            (MAX_V3_CANDIDATES, MAX_V3_IPV6)
        } else {
            (MAX_V2_CANDIDATES, 1)
        };
        let mut at = 1;
        let mut take = |n: usize| -> Result<&[u8], CompactError> {
            let s = bytes.get(at..at + n).ok_or(CompactError::Malformed)?;
            at += n;
            Ok(s)
        };
        let mut fingerprint = [0u8; FP_LEN];
        fingerprint.copy_from_slice(take(FP_LEN)?);
        let mut ufrag = [0u8; UFRAG_LEN];
        ufrag.copy_from_slice(take(UFRAG_LEN)?);
        let mut pwd = [0u8; PWD_LEN];
        pwd.copy_from_slice(take(PWD_LEN)?);
        let count = usize::from(take(1)?[0]);
        if count > max {
            return Err(CompactError::TooManyCandidates);
        }
        let mut candidates = Vec::with_capacity(count);
        let mut types = Vec::with_capacity(count);
        let mut v6_seen = 0;
        for _ in 0..count {
            let ty = if typed {
                CandidateType::from_byte(take(1)?[0]).ok_or(CompactError::Malformed)?
            } else {
                CandidateType::Host
            };
            types.push(ty);
            let ip = match take(1)?[0] {
                4 => {
                    let o: [u8; 4] = take(4)?.try_into().map_err(|_| CompactError::Malformed)?;
                    IpAddr::V4(Ipv4Addr::from(o))
                }
                6 => {
                    if v6_seen >= max_v6 {
                        return Err(CompactError::TooManyCandidates);
                    }
                    v6_seen += 1;
                    let o: [u8; 16] = take(16)?.try_into().map_err(|_| CompactError::Malformed)?;
                    IpAddr::V6(Ipv6Addr::from(o))
                }
                _ => return Err(CompactError::Malformed),
            };
            let p = take(2)?;
            let port = u16::from_be_bytes([p[0], p[1]]);
            if port == 0 || ip.is_unspecified() || ip.is_multicast() {
                return Err(CompactError::Malformed);
            }
            candidates.push(SocketAddr::new(ip, port));
        }
        if at != bytes.len() {
            return Err(CompactError::Malformed);
        }
        Ok(Self {
            fingerprint,
            ufrag,
            pwd,
            candidates,
            types,
            typed,
        })
    }
}

/// The sharing side's video, video retransmission and audio SSRCs, derived from the
/// session so neither code carries them.
pub fn ssrcs(session: SessionId) -> (Ssrc, Ssrc, Ssrc) {
    let mut input = b"rbs-guest-ssrc-v2".to_vec();
    input.extend_from_slice(session.as_bytes());
    let d = crypto::sha256(&input);
    let word = |i: usize| u32::from_be_bytes([d[i], d[i + 1], d[i + 2], d[i + 3]]).max(1);
    (word(0).into(), word(4).into(), word(8).into())
}

/// The return media's video, video retransmission and audio SSRCs, derived from the
/// session under their own domain tag so they differ from [`ssrcs`] (ADR-0206).
pub fn return_ssrcs(session: SessionId) -> (Ssrc, Ssrc, Ssrc) {
    let mut input = b"rbs-guest-return-ssrc-v1".to_vec();
    input.extend_from_slice(session.as_bytes());
    let d = crypto::sha256(&input);
    let word = |i: usize| u32::from_be_bytes([d[i], d[i + 1], d[i + 2], d[i + 3]]).max(1);
    (word(0).into(), word(4).into(), word(8).into())
}

/// Sets up `rtc` for a version 2 pairing once both payloads are known: remote
/// credentials, fingerprint and candidates; the sharing side (`offerer`) is ICE
/// controlling, DTLS passive and SCTP client. Declares the media and the check
/// channel. Returns the check channel.
pub fn start(
    rtc: &mut Rtc,
    offerer: bool,
    session: SessionId,
    remote: &CompactPayload,
) -> Result<ChannelId, str0m::RtcError> {
    for (&a, &t) in remote.candidates.iter().zip(&remote.types) {
        let c = match t {
            CandidateType::Host => str0m::Candidate::host(a, "udp"),
            CandidateType::ServerReflexive => str0m::Candidate::server_reflexive(a, a, "udp"),
            CandidateType::Relayed => str0m::Candidate::relayed(a, a, "udp"),
        };
        if let Ok(c) = c {
            rtc.add_remote_candidate(c);
        }
    }
    let mut api = rtc.direct_api();
    api.set_remote_ice_credentials(remote.credentials());
    api.set_remote_fingerprint(Fingerprint {
        hash_func: "sha-256".to_owned(),
        bytes: remote.fingerprint.to_vec(),
    });
    api.set_ice_controlling(offerer);
    api.start_dtls(!offerer)?;
    api.start_sctp(offerer);
    let (video, rtx, audio) = ssrcs(session);
    let (v, a): (Mid, Mid) = (VIDEO_MID.into(), AUDIO_MID.into());
    api.declare_media(v, MediaKind::Video);
    api.declare_media(a, MediaKind::Audio);
    if offerer {
        api.declare_stream_tx(video, Some(rtx), v, None);
        api.declare_stream_tx(audio, None, a, None);
    } else {
        api.expect_stream_rx(video, Some(rtx), v, None);
        api.expect_stream_rx(audio, None, a, None);
    }
    // The return media (ADR-0206): the host sends, the sharing side receives.
    let (rvideo, rrtx, raudio) = return_ssrcs(session);
    let (rv, ra): (Mid, Mid) = (RETURN_VIDEO_MID.into(), RETURN_AUDIO_MID.into());
    api.declare_media(rv, MediaKind::Video);
    api.declare_media(ra, MediaKind::Audio);
    if offerer {
        api.expect_stream_rx(rvideo, Some(rrtx), rv, None);
        api.expect_stream_rx(raudio, None, ra, None);
    } else {
        api.declare_stream_tx(rvideo, Some(rrtx), rv, None);
        api.declare_stream_tx(raudio, None, ra, None);
    }
    Ok(api.create_data_channel(ChannelConfig {
        negotiated: Some(CHECK_STREAM),
        label: "rbs-check".into(),
        ..Default::default()
    }))
}

/// The commit-then-reveal of ADR-0203 decision 3. The answerer commits to its nonce,
/// the offerer reveals its own, the answerer reveals; each message is a type byte and
/// 32 bytes. Any other order, size or a reveal that does not match fails for good.
pub struct CheckExchange {
    offerer: bool,
    session: SessionId,
    offerer_fp: [u8; FP_LEN],
    answerer_fp: [u8; FP_LEN],
    own: [u8; 32],
    commit: Option<[u8; 32]>,
    nonce_a: Option<[u8; 32]>,
    outbox: Vec<Vec<u8>>,
    result: Option<Result<CheckPhrase, ()>>,
}

const COMMIT: u8 = 1;
const NONCE_A: u8 = 2;
const NONCE_B: u8 = 3;

impl CheckExchange {
    /// A new exchange. The answerer queues its commitment at once.
    pub fn new(
        offerer: bool,
        session: SessionId,
        offerer_fp: [u8; FP_LEN],
        answerer_fp: [u8; FP_LEN],
        rng: &SystemRandom,
    ) -> Self {
        let mut own = [0u8; 32];
        // A predictable nonce would let a party in the middle steer the number, so
        // without a random source the exchange fails instead of starting.
        let no_random = rng.fill(&mut own).is_err();
        let mut x = Self {
            offerer,
            session,
            offerer_fp,
            answerer_fp,
            own,
            commit: None,
            nonce_a: None,
            outbox: Vec::new(),
            result: None,
        };
        if no_random {
            x.result = Some(Err(()));
            return x;
        }
        if !offerer {
            let c = x.commitment(&own);
            x.outbox.push(message(COMMIT, &c));
        }
        x
    }

    fn commitment(&self, nonce_b: &[u8; 32]) -> [u8; 32] {
        let mut input = b"rbs-guest-commit-v2".to_vec();
        input.extend_from_slice(self.session.as_bytes());
        input.extend_from_slice(&self.offerer_fp);
        input.extend_from_slice(&self.answerer_fp);
        input.extend_from_slice(nonce_b);
        crypto::sha256(&input)
    }

    fn finish(&mut self, nonce_a: &[u8; 32], nonce_b: &[u8; 32]) {
        let number = check_number_input(
            self.session,
            &self.offerer_fp,
            &self.answerer_fp,
            nonce_a,
            nonce_b,
        )
        .ok()
        .and_then(|input| CheckPhrase::number_from_digest(&crypto::sha256(&input)).ok());
        self.result = Some(number.ok_or(()));
    }

    /// A message from the peer.
    pub fn receive(&mut self, data: &[u8]) {
        if self.result.is_some() {
            return;
        }
        let Some((&kind, body)) = data.split_first() else {
            self.result = Some(Err(()));
            return;
        };
        let Ok(value) = <[u8; 32]>::try_from(body) else {
            self.result = Some(Err(()));
            return;
        };
        match (self.offerer, kind) {
            (true, COMMIT) if self.commit.is_none() => {
                self.commit = Some(value);
                self.outbox.push(message(NONCE_A, &self.own));
            }
            (true, NONCE_B) if self.commit.is_some() => {
                if self.commitment(&value) == self.commit.unwrap_or_default() {
                    let own = self.own;
                    self.finish(&own, &value);
                } else {
                    self.result = Some(Err(()));
                }
            }
            (false, NONCE_A) if self.nonce_a.is_none() => {
                self.nonce_a = Some(value);
                self.outbox.push(message(NONCE_B, &self.own));
                let own = self.own;
                self.finish(&value, &own);
            }
            _ => self.result = Some(Err(())),
        }
    }

    /// The next message to send.
    pub fn take_outgoing(&mut self) -> Option<Vec<u8>> {
        (!self.outbox.is_empty()).then(|| self.outbox.remove(0))
    }

    /// Puts back a message the channel could not take yet.
    pub fn put_back(&mut self, message: Vec<u8>) {
        self.outbox.insert(0, message);
    }

    /// The check number once both nonces are known, or `Err` after a protocol error.
    pub fn result(&self) -> Option<Result<CheckPhrase, ()>> {
        self.result
    }

    /// True while a message waits to be sent.
    pub fn has_outgoing(&self) -> bool {
        !self.outbox.is_empty()
    }
}

fn message(kind: u8, value: &[u8; 32]) -> Vec<u8> {
    let mut m = Vec::with_capacity(33);
    m.push(kind);
    m.extend_from_slice(value);
    m
}

#[cfg(test)]
mod tests {

    use super::*;

    #[test]
    fn the_capability_flags_read_back() {
        let c = ReturnCaps::new(CAP_ECHO_CANCEL);
        assert!(c.echo_cancels() && !c.headphones() && !c.excludes_capture());
        let m = ReturnCaps::parse(&c.message()).unwrap();
        assert!(m.echo_cancels());
        let all = ReturnCaps::new(CAP_HEADPHONES | CAP_EXCLUDE_CAPTURE | CAP_ECHO_CANCEL);
        assert!(all.headphones() && all.excludes_capture() && all.echo_cancels());
    }

    fn payload(candidates: Vec<SocketAddr>) -> CompactPayload {
        CompactPayload::new([7; 32], ([1; 4], [2; 16]), candidates)
    }

    #[test]
    fn a_payload_round_trips_with_at_most_one_ipv6() {
        let c: Vec<SocketAddr> = vec![
            "10.0.0.1:5000".parse().unwrap(),
            "[2001:db8::1]:6000".parse().unwrap(),
            "[2001:db8::2]:6000".parse().unwrap(),
            "203.0.113.5:40000".parse().unwrap(),
        ];
        let p = payload(c);
        let bytes = p.encode();
        let back = CompactPayload::decode(&bytes).unwrap();
        assert_eq!(back.candidates.len(), 3);
        assert_eq!(back.candidates.iter().filter(|a| a.is_ipv6()).count(), 1);
        assert_eq!(back.credentials().ufrag, "01010101");
        assert_eq!(back.credentials().pass.len(), 32);
        // Two IPv4 candidates: 68 bytes, so the code is about 150 characters.
        let two = payload(vec![
            "10.0.0.1:5000".parse().unwrap(),
            "203.0.113.5:4".parse().unwrap(),
        ]);
        assert_eq!(two.encode().len(), 68);
    }

    #[test]
    fn a_typed_payload_round_trips_and_keeps_the_relay_slot() {
        let v4 = |o: u8, p: u16| SocketAddr::new(IpAddr::V4(Ipv4Addr::new(192, 0, 2, o)), p);
        let v6 = |o: u16, p: u16| {
            SocketAddr::new(
                IpAddr::V6(Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, o)),
                p,
            )
        };
        let relay = v4(9, 50_000);
        let list = vec![
            (v4(1, 1), CandidateType::Host),
            (v6(1, 2), CandidateType::Host),
            (v6(2, 3), CandidateType::Host),
            (v6(3, 4), CandidateType::Host),
            (v4(2, 5), CandidateType::ServerReflexive),
            (v4(3, 6), CandidateType::Host),
            (relay, CandidateType::Relayed),
        ];
        let p = CompactPayload::new_typed([7; FP_LEN], ([1; UFRAG_LEN], [2; PWD_LEN]), list);
        assert_eq!(p.candidates.len(), MAX_V3_CANDIDATES);
        assert_eq!(p.candidates.last(), Some(&relay));
        assert_eq!(
            p.candidates.iter().filter(|a| a.is_ipv6()).count(),
            1,
            "IPv4 first, the relay kept"
        );
        let bytes = p.encode();
        assert_eq!(bytes[0], PAYLOAD_V3);
        let back = CompactPayload::decode(&bytes).unwrap();
        assert_eq!(back.candidates, p.candidates);
        assert_eq!(back.types, p.types);
        assert!(back.typed);
        // The longest version 3 payload fits the compact code.
        let longest = CompactPayload::new_typed(
            [7; FP_LEN],
            ([1; UFRAG_LEN], [2; PWD_LEN]),
            vec![
                (v6(1, 1), CandidateType::Host),
                (v6(2, 2), CandidateType::Host),
                (v4(1, 3), CandidateType::Host),
                (v4(2, 4), CandidateType::ServerReflexive),
                (relay, CandidateType::Relayed),
            ],
        )
        .encode();
        assert_eq!(longest.len(), 118);
        assert!(longest.len() <= rbs_peer::compact::MAX_COMPACT_PAYLOAD);
        // A bad type byte or a third IPv6 is refused.
        let mut bad = bytes.clone();
        bad[FIXED_LEN] = 9;
        assert_eq!(CompactPayload::decode(&bad), Err(CompactError::Malformed));
    }

    #[test]
    fn bad_payloads_are_refused() {
        let good = payload(vec!["10.0.0.1:5000".parse().unwrap()]).encode();
        assert_eq!(
            CompactPayload::decode(&good[..good.len() - 1]),
            Err(CompactError::Malformed)
        );
        let mut trailing = good.clone();
        trailing.push(0);
        assert_eq!(
            CompactPayload::decode(&trailing),
            Err(CompactError::Malformed)
        );
        let mut many = good[..FIXED_LEN].to_vec();
        many[FIXED_LEN - 1] = 5;
        assert_eq!(
            CompactPayload::decode(&many),
            Err(CompactError::TooManyCandidates)
        );
        let mut zero_port = good.clone();
        let n = zero_port.len();
        zero_port[n - 2..].copy_from_slice(&[0, 0]);
        assert_eq!(
            CompactPayload::decode(&zero_port),
            Err(CompactError::Malformed)
        );
    }

    fn run(a: &mut CheckExchange, b: &mut CheckExchange) {
        for _ in 0..4 {
            while let Some(m) = b.take_outgoing() {
                a.receive(&m);
            }
            while let Some(m) = a.take_outgoing() {
                b.receive(&m);
            }
        }
    }

    #[test]
    fn both_sides_get_the_same_number_and_a_wrong_reveal_fails() {
        let rng = SystemRandom::new();
        let id = SessionId::new([5; 16]).unwrap();
        let mut a = CheckExchange::new(true, id, [1; 32], [2; 32], &rng);
        let mut b = CheckExchange::new(false, id, [1; 32], [2; 32], &rng);
        run(&mut a, &mut b);
        let (na, nb) = (a.result().unwrap().unwrap(), b.result().unwrap().unwrap());
        assert_eq!(na, nb);
        assert!(na.number().is_some());

        // An answerer that reveals another nonce than it committed to.
        let mut a = CheckExchange::new(true, id, [1; 32], [2; 32], &rng);
        let mut b = CheckExchange::new(false, id, [1; 32], [2; 32], &rng);
        a.receive(&b.take_outgoing().unwrap());
        b.receive(&a.take_outgoing().unwrap());
        let mut reveal = b.take_outgoing().unwrap();
        reveal[1] ^= 1;
        a.receive(&reveal);
        assert_eq!(a.result(), Some(Err(())));
    }

    #[test]
    fn out_of_order_or_wrong_sized_messages_fail() {
        let rng = SystemRandom::new();
        let id = SessionId::new([5; 16]).unwrap();
        let mut a = CheckExchange::new(true, id, [1; 32], [2; 32], &rng);
        a.receive(&message(NONCE_B, &[0; 32]));
        assert_eq!(a.result(), Some(Err(())));
        let mut b = CheckExchange::new(false, id, [1; 32], [2; 32], &rng);
        b.receive(&[NONCE_A, 1, 2]);
        assert_eq!(b.result(), Some(Err(())));
    }

    #[test]
    fn sides_that_disagree_on_a_fingerprint_fail_the_reveal() {
        let rng = SystemRandom::new();
        let id = SessionId::new([5; 16]).unwrap();
        let mut a = CheckExchange::new(true, id, [1; 32], [2; 32], &rng);
        let mut b = CheckExchange::new(false, id, [1; 32], [3; 32], &rng);
        run(&mut a, &mut b);
        // The commitment covers the fingerprints, so a's check of b's reveal fails.
        assert_eq!(a.result(), Some(Err(())));
    }
}

/// What the sharing side tells the host about receiving a return (ADR-0206 decision 3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ReturnCaps {
    /// The capability version (`RETURN_VERSION` for this build).
    pub version: u8,
    /// `CAP_*` bits.
    pub flags: u8,
}

impl ReturnCaps {
    /// Capabilities of this build with these flags.
    pub const fn new(flags: u8) -> Self {
        Self {
            version: RETURN_VERSION,
            flags,
        }
    }

    /// The check-channel message.
    pub fn message(self) -> [u8; 3] {
        [RETURN_CAPS, self.version, self.flags]
    }

    /// Reads a check-channel message; `None` for anything else (wrong type, length or
    /// version 0).
    pub fn parse(data: &[u8]) -> Option<Self> {
        match data {
            [RETURN_CAPS, version, flags] if *version != 0 => Some(Self {
                version: *version,
                flags: *flags,
            }),
            _ => None,
        }
    }

    /// Whether the receiving side is on headphones.
    pub const fn headphones(self) -> bool {
        self.flags & CAP_HEADPHONES != 0
    }

    /// Whether it cancels the return's echo from its microphone.
    pub const fn echo_cancels(self) -> bool {
        self.flags & CAP_ECHO_CANCEL != 0
    }

    /// Whether it can keep the return out of its own capture.
    pub const fn excludes_capture(self) -> bool {
        self.flags & CAP_EXCLUDE_CAPTURE != 0
    }
}

/// Whether the host records or streams, as the host tells its guest (ADR-0208 rule 9).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnAir {
    /// Neither.
    None = 0,
    /// The host records.
    Recording = 1,
    /// The host streams (it may record too).
    Live = 2,
}

impl OnAir {
    /// The check-channel message.
    pub fn message(self) -> [u8; 2] {
        [ON_AIR, self as u8]
    }

    /// Reads a check-channel message; `None` for anything else.
    pub fn parse(data: &[u8]) -> Option<Self> {
        match data {
            [ON_AIR, v] => Self::from_byte(*v),
            _ => None,
        }
    }

    /// The value of `v`, `None` for an unknown one.
    pub fn from_byte(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::None),
            1 => Some(Self::Recording),
            2 => Some(Self::Live),
            _ => None,
        }
    }
}

/// The host's picture limit (ADR-0244 decision 2): the box that holds every canvas of
/// the host and their highest frame rate in whole frames per second.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PictureLimit {
    /// Width, 2 to 7680.
    pub width: u16,
    /// Height, 2 to 7680.
    pub height: u16,
    /// Frames per second, 1 to 240.
    pub fps: u8,
}

/// The longest side a picture limit or picture info may name.
const MAX_SIDE: u16 = 7680;

impl PictureLimit {
    /// The check-channel message.
    pub fn message(self) -> [u8; 6] {
        let [w0, w1] = self.width.to_be_bytes();
        let [h0, h1] = self.height.to_be_bytes();
        [PICTURE_LIMIT, w0, w1, h0, h1, self.fps]
    }

    /// Reads a check-channel message; `None` for anything else or a value out of
    /// range (peer data: an out-of-range limit counts as none).
    pub fn parse(data: &[u8]) -> Option<Self> {
        let [PICTURE_LIMIT, w0, w1, h0, h1, fps] = *data else {
            return None;
        };
        let limit = Self {
            width: u16::from_be_bytes([w0, w1]),
            height: u16::from_be_bytes([h0, h1]),
            fps,
        };
        limit.valid().then_some(limit)
    }

    /// Whether every value is in range.
    pub fn valid(self) -> bool {
        (2..=MAX_SIDE).contains(&self.width)
            && (2..=MAX_SIDE).contains(&self.height)
            && (1..=240).contains(&self.fps)
    }

    /// Packed into one word for an atomic (0 is no limit).
    pub fn pack(limit: Option<Self>) -> u64 {
        limit.map_or(0, |l| {
            1 << 40 | u64::from(l.width) << 24 | u64::from(l.height) << 8 | u64::from(l.fps)
        })
    }

    /// The limit of [`PictureLimit::pack`].
    pub fn unpack(v: u64) -> Option<Self> {
        (v >> 40 == 1)
            .then_some(Self {
                width: (v >> 24) as u16,
                height: (v >> 8) as u16,
                fps: v as u8,
            })
            .filter(|l| l.valid())
    }
}

/// What the sharing side sends (ADR-0244 decision 6): the encoded size, the frame
/// rate after the divisor as a reduced fraction, and the start bitrate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PictureInfo {
    /// Width, 2 to 7680.
    pub width: u16,
    /// Height, 2 to 7680.
    pub height: u16,
    /// Frame rate numerator, not 0.
    pub fps_num: u16,
    /// Frame rate denominator, not 0 (1001 for 29.97).
    pub fps_den: u16,
    /// Start bitrate in kbit/s, not 0.
    pub kbps: u16,
}

impl PictureInfo {
    /// The check-channel message.
    pub fn message(self) -> [u8; 11] {
        let mut m = [PICTURE_INFO; 11];
        for (i, v) in [
            self.width,
            self.height,
            self.fps_num,
            self.fps_den,
            self.kbps,
        ]
        .into_iter()
        .enumerate()
        {
            m[1 + 2 * i..3 + 2 * i].copy_from_slice(&v.to_be_bytes());
        }
        m
    }

    /// Reads a check-channel message; `None` for anything else or a value out of range.
    pub fn parse(data: &[u8]) -> Option<Self> {
        if data.len() != 11 || data[0] != PICTURE_INFO {
            return None;
        }
        let v = |i: usize| u16::from_be_bytes([data[1 + 2 * i], data[2 + 2 * i]]);
        let info = Self {
            width: v(0),
            height: v(1),
            fps_num: v(2),
            fps_den: v(3),
            kbps: v(4),
        };
        info.valid().then_some(info)
    }

    /// Whether every value is in range.
    pub fn valid(self) -> bool {
        (2..=MAX_SIDE).contains(&self.width)
            && (2..=MAX_SIDE).contains(&self.height)
            && self.fps_num != 0
            && self.fps_den != 0
            && self.kbps != 0
    }

    /// Packed into two words for atomics: the first holds size and rate, the second
    /// the bitrate with a present bit (written last, read first).
    pub fn pack(self) -> (u64, u64) {
        (
            u64::from(self.width) << 48
                | u64::from(self.height) << 32
                | u64::from(self.fps_num) << 16
                | u64::from(self.fps_den),
            1 << 32 | u64::from(self.kbps),
        )
    }

    /// The info of [`PictureInfo::pack`]; `None` without the present bit.
    pub fn unpack(a: u64, b: u64) -> Option<Self> {
        (b >> 32 == 1)
            .then_some(Self {
                width: (a >> 48) as u16,
                height: (a >> 32) as u16,
                fps_num: (a >> 16) as u16,
                fps_den: a as u16,
                kbps: b as u16,
            })
            .filter(|i| i.valid())
    }
}

#[cfg(test)]
mod picture_tests {
    use super::*;

    #[test]
    fn picture_messages_round_trip_and_refuse_bad_values() {
        let limit = PictureLimit {
            width: 1920,
            height: 1080,
            fps: 30,
        };
        assert_eq!(PictureLimit::parse(&limit.message()), Some(limit));
        assert_eq!(
            PictureLimit::unpack(PictureLimit::pack(Some(limit))),
            Some(limit)
        );
        assert_eq!(PictureLimit::unpack(PictureLimit::pack(None)), None);
        for bad in [
            PictureLimit { fps: 0, ..limit },
            PictureLimit { fps: 241, ..limit },
            PictureLimit { width: 1, ..limit },
            PictureLimit {
                height: 7681,
                ..limit
            },
        ] {
            assert_eq!(PictureLimit::parse(&bad.message()), None, "{bad:?}");
        }
        assert_eq!(PictureLimit::parse(&limit.message()[..5]), None);
        assert_eq!(PictureLimit::parse(&OnAir::Live.message()), None);
        let info = PictureInfo {
            width: 1280,
            height: 720,
            fps_num: 30000,
            fps_den: 1001,
            kbps: 2500,
        };
        assert_eq!(PictureInfo::parse(&info.message()), Some(info));
        let (a, b) = info.pack();
        assert_eq!(PictureInfo::unpack(a, b), Some(info));
        assert_eq!(PictureInfo::unpack(a, 0), None);
        for bad in [
            PictureInfo { fps_den: 0, ..info },
            PictureInfo { fps_num: 0, ..info },
            PictureInfo { kbps: 0, ..info },
            PictureInfo { width: 0, ..info },
        ] {
            assert_eq!(PictureInfo::parse(&bad.message()), None, "{bad:?}");
        }
        assert_eq!(PictureInfo::parse(&limit.message()), None);
        assert_eq!(OnAir::parse(&limit.message()), None);
        assert_eq!(ReturnCaps::parse(&info.message()), None);
    }
}

#[cfg(test)]
mod on_air_tests {
    use super::*;

    #[test]
    fn on_air_round_trips_and_nothing_else_reads_as_it() {
        for v in [OnAir::None, OnAir::Recording, OnAir::Live] {
            assert_eq!(OnAir::parse(&v.message()), Some(v));
        }
        assert_eq!(OnAir::parse(&[ON_AIR, 3]), None);
        assert_eq!(OnAir::parse(&[ON_AIR]), None);
        assert_eq!(
            OnAir::parse(&ReturnCaps::new(CAP_HEADPHONES).message()),
            None
        );
        assert_eq!(OnAir::parse(GOODBYE), None);
        assert_eq!(ReturnCaps::parse(&OnAir::Live.message()), None);
    }
}
