//! The compact code text, version 2 (ADR-0203 decision 2; docs/specs/peer-port.md,
//! "Compact code"): `RBS`, one version character, the body in Crockford base32, then
//! two check characters. Letters and digits only; case, spaces, dashes and line
//! breaks are ignored on reading.

use crate::code::{CodeKind, Envelope, PairingCode, SessionId, TransportKind};
use crate::error::CodeError;

/// The text every compact code starts with (any case on reading).
pub const COMPACT_PREFIX: &str = "RBS";
/// The version character this crate writes and reads.
pub const COMPACT_VERSION: char = '2';
/// Crockford base32: digits, then letters without I, L, O and U.
const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
/// kind, transport, session id, expiry in Unix minutes.
const HEADER_LEN: usize = 1 + 1 + 16 + 4;
/// The longest compact payload, in bytes (keeps a code under about 300 characters).
pub const MAX_COMPACT_PAYLOAD: usize = 160;

/// The version number a version character stands for: `2` to `9`, then the letters of
/// the alphabet in order from 10. `None` for anything else.
fn version_of(c: u8) -> Option<u32> {
    let c = c.to_ascii_uppercase();
    match c {
        b'2'..=b'9' => Some(u32::from(c - b'0')),
        _ => ALPHABET[10..]
            .iter()
            .position(|&a| a == c)
            .and_then(|i| u32::try_from(i + 10).ok()),
    }
}

/// True when `text` (noise already removed) is a compact code: `RBS` in any case and
/// a version character, and nothing but letters and digits.
pub(crate) fn is_compact(text: &str) -> bool {
    let b = text.as_bytes();
    b.len() >= 4
        && b[..3].eq_ignore_ascii_case(COMPACT_PREFIX.as_bytes())
        && version_of(b[3]).is_some()
        && b.iter().all(u8::is_ascii_alphanumeric)
}

impl Envelope {
    /// The compact code text (version 2). `TooLarge` for a payload over
    /// [`MAX_COMPACT_PAYLOAD`]. The expiry is rounded up to a whole minute.
    pub fn encode_compact(&self) -> Result<PairingCode, CodeError> {
        if self.payload.len() > MAX_COMPACT_PAYLOAD {
            return Err(CodeError::TooLarge);
        }
        let minutes =
            u32::try_from(self.expires_at_unix.div_ceil(60)).map_err(|_| CodeError::Malformed)?;
        let mut body = Vec::with_capacity(HEADER_LEN + self.payload.len());
        body.push(kind_wire(self.kind));
        body.push(transport_wire(self.transport));
        body.extend_from_slice(self.session_id.as_bytes());
        body.extend_from_slice(&minutes.to_be_bytes());
        body.extend_from_slice(&self.payload);
        let mut text = String::with_capacity(4 + body.len() * 8 / 5 + 3);
        text.push_str(COMPACT_PREFIX);
        text.push(COMPACT_VERSION);
        base32_encode(&body, &mut text);
        let check = check_of(COMPACT_VERSION as u8, &body);
        text.push(char::from(ALPHABET[usize::from(check >> 5)]));
        text.push(char::from(ALPHABET[usize::from(check & 31)]));
        Ok(PairingCode::new(text))
    }
}

/// Reads a compact code whose noise (whitespace, dashes, zero-width characters) is
/// already removed and whose prefix [`is_compact`] accepted.
pub(crate) fn decode_compact(text: &str) -> Result<Envelope, CodeError> {
    let bytes = text.as_bytes();
    let version = bytes
        .get(3)
        .and_then(|&c| version_of(c))
        .ok_or(CodeError::Malformed)?;
    if version > 2 {
        return Err(CodeError::NewerVersion { version });
    }
    let rest = &bytes[4..];
    if rest.len() < 2 {
        return Err(CodeError::Malformed);
    }
    let (data, check) = rest.split_at(rest.len() - 2);
    let body = base32_decode(data).ok_or(CodeError::Malformed)?;
    let given = (u16::from(value(check[0]).ok_or(CodeError::Malformed)?) << 5)
        | u16::from(value(check[1]).ok_or(CodeError::Malformed)?);
    if given != check_of(COMPACT_VERSION as u8, &body) {
        return Err(CodeError::CheckFailed);
    }
    if body.len() < HEADER_LEN || body.len() > HEADER_LEN + MAX_COMPACT_PAYLOAD {
        return Err(CodeError::Malformed);
    }
    let kind = match body[0] {
        1 => CodeKind::Invite,
        2 => CodeKind::Answer,
        _ => return Err(CodeError::Malformed),
    };
    let transport = match body[1] {
        1 => TransportKind::WebRtc,
        _ => return Err(CodeError::UnknownTransport),
    };
    let mut id = [0u8; 16];
    id.copy_from_slice(&body[2..18]);
    let session_id = SessionId::new(id).ok_or(CodeError::Malformed)?;
    let minutes = u32::from_be_bytes([body[18], body[19], body[20], body[21]]);
    Ok(Envelope::new(
        kind,
        transport,
        session_id,
        u64::from(minutes) * 60,
        body[HEADER_LEN..].to_vec(),
    ))
}

fn kind_wire(kind: CodeKind) -> u8 {
    match kind {
        CodeKind::Invite => 1,
        CodeKind::Answer => 2,
    }
}

fn transport_wire(transport: TransportKind) -> u8 {
    match transport {
        TransportKind::WebRtc => 1,
    }
}

/// The 10-bit check: the top 10 bits of CRC-16/CCITT-FALSE over the version character
/// and the body. It catches typos; it is not a security measure.
fn check_of(version: u8, body: &[u8]) -> u16 {
    let mut crc: u16 = 0xffff;
    for &b in std::iter::once(&version).chain(body) {
        crc ^= u16::from(b) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 {
                (crc << 1) ^ 0x1021
            } else {
                crc << 1
            };
        }
    }
    crc >> 6
}

/// A Crockford character's value: case-insensitive, `O` read as `0`, `I` and `L` as
/// `1`; `U` and anything else is `None`.
fn value(c: u8) -> Option<u8> {
    let c = match c.to_ascii_uppercase() {
        b'O' => b'0',
        b'I' | b'L' => b'1',
        c => c,
    };
    ALPHABET
        .iter()
        .position(|&a| a == c)
        .and_then(|i| u8::try_from(i).ok())
}

fn base32_encode(bytes: &[u8], out: &mut String) {
    let (mut acc, mut bits) = (0u32, 0u32);
    for &b in bytes {
        acc = (acc << 8) | u32::from(b);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(char::from(ALPHABET[((acc >> bits) & 31) as usize]));
        }
    }
    if bits > 0 {
        out.push(char::from(ALPHABET[((acc << (5 - bits)) & 31) as usize]));
    }
}

/// Strict: the unused trailing bits must be zero, and a length that cannot come from
/// whole bytes is refused.
fn base32_decode(text: &[u8]) -> Option<Vec<u8>> {
    if matches!(text.len() % 8, 1 | 3 | 6) {
        return None;
    }
    let mut out = Vec::with_capacity(text.len() * 5 / 8);
    let (mut acc, mut bits) = (0u32, 0u32);
    for &c in text {
        acc = ((acc << 5) | u32::from(value(c)?)) & 0xfff;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push(((acc >> bits) & 0xff) as u8);
        }
    }
    (acc & ((1 << bits) - 1) == 0).then_some(out)
}

#[cfg(test)]
mod tests {

    use super::*;

    fn envelope(payload: Vec<u8>) -> Envelope {
        Envelope::new(
            CodeKind::Answer,
            TransportKind::WebRtc,
            SessionId::new([7; 16]).unwrap(),
            1_800_000_020,
            payload,
        )
    }

    #[test]
    fn a_compact_code_round_trips_and_is_letters_and_digits_only() {
        let original = envelope((0..96).collect());
        let code = original.encode_compact().unwrap();
        let text = code.expose();
        assert!(text.starts_with("RBS2"));
        assert!(text.bytes().all(|b| b.is_ascii_alphanumeric()), "{text}");
        let back = Envelope::decode(text).unwrap();
        assert_eq!(back.payload, original.payload);
        assert_eq!(back.session_id, original.session_id);
        assert_eq!(back.kind, CodeKind::Answer);
        assert_eq!(
            back.expires_at_unix, 1_800_000_060,
            "rounded up to the minute"
        );
        // About 165 characters for a typical WebRTC body (ADR-0203 decision 2).
        assert!((150..=200).contains(&text.len()), "{}", text.len());
    }

    #[test]
    fn case_spaces_dashes_and_lookalikes_are_ignored() {
        let code = envelope(vec![0, 1, 0x10, 0xff]).encode_compact().unwrap();
        let text = code.expose().to_owned();
        let grouped: String = text
            .chars()
            .enumerate()
            .flat_map(|(i, c)| {
                let sep = if i > 0 && i % 5 == 0 {
                    Some(if i % 10 == 0 { '\n' } else { '-' })
                } else {
                    None
                };
                sep.into_iter()
                    .chain(std::iter::once(c.to_ascii_lowercase()))
            })
            .collect();
        assert_eq!(
            Envelope::decode(&grouped).unwrap().payload,
            vec![0, 1, 0x10, 0xff]
        );
        // O for 0 and l for 1 read as the digits.
        let looked = text.replacen('0', "O", 1);
        assert_eq!(
            Envelope::decode(&looked).unwrap().payload,
            vec![0, 1, 0x10, 0xff]
        );
    }

    #[test]
    fn a_typo_is_caught_by_the_check() {
        let text = envelope(vec![9; 64])
            .encode_compact()
            .unwrap()
            .expose()
            .to_owned();
        let mut caught = 0;
        let mut tried = 0;
        for i in 4..text.len() {
            let mut b = text.clone().into_bytes();
            b[i] = if b[i] == b'X' { b'Y' } else { b'X' };
            tried += 1;
            match Envelope::decode(std::str::from_utf8(&b).unwrap()) {
                Err(CodeError::CheckFailed | CodeError::Malformed) => caught += 1,
                other => assert!(other.is_ok() || other.is_err()),
            }
        }
        assert_eq!(caught, tried, "every single-character change is caught");
    }

    #[test]
    fn a_newer_version_is_refused_as_newer_and_a_body_may_start_with_a_digit() {
        assert_eq!(
            Envelope::decode("RBS3ABCDE"),
            Err(CodeError::NewerVersion { version: 3 })
        );
        assert_eq!(
            Envelope::decode("rbsA0000"),
            Err(CodeError::NewerVersion { version: 10 })
        );
        // Find a body whose first character is a digit and check it parses.
        for seed in 0..=255u8 {
            let mut e = envelope(vec![seed; 40]);
            e.kind = CodeKind::Invite;
            let text = e.encode_compact().unwrap().expose().to_owned();
            if text.as_bytes()[4].is_ascii_digit() {
                assert_eq!(Envelope::decode(&text).unwrap().payload, vec![seed; 40]);
                return;
            }
        }
        panic!("no body started with a digit");
    }

    #[test]
    fn version_1_codes_still_read() {
        let e = envelope(b"x".to_vec());
        let v1 = e.encode().unwrap();
        assert!(v1.expose().starts_with("rbs-guest:1:"));
        assert_eq!(Envelope::decode(v1.expose()).unwrap(), e);
    }
}
