//! SRT source settings (ADR-0275 decisions 4 and 5; spec `srt-source.md`, "Settings"):
//! the `rbs-params` schema, the lenient reader, the pasted `srt://` URL, the listener
//! overlap rule and whether the settings reach the local network.

use std::net::IpAddr;

use rbs_ingest::{IngestMode, KeyLength};
use rbs_params::doc::{DocField, DocKind, TextHint};
use rbs_scene::model::{SettingValue, Settings};

use crate::types::keys;

/// The default port.
pub const DEFAULT_PORT: u16 = 9000;
/// The default latency in milliseconds.
pub const DEFAULT_LATENCY_MS: u32 = 200;
/// The smallest latency in milliseconds.
pub const MIN_LATENCY_MS: u32 = 20;
/// The largest latency in milliseconds.
pub const MAX_LATENCY_MS: u32 = 8000;
/// The longest address (a DNS name).
pub const MAX_ADDRESS_CHARS: u32 = 253;
/// The longest stream id, in bytes (the host checks bytes).
pub const MAX_STREAM_ID_BYTES: u32 = 512;
/// The longest passphrase, in bytes (the host checks 10 to 79 bytes).
pub const MAX_PASSPHRASE_BYTES: u32 = 79;
/// The shortest passphrase, in bytes.
pub const MIN_PASSPHRASE_BYTES: usize = 10;

/// The keys a running source takes in place (ADR-0275 decision 4): sound only.
pub const SRT_LIVE_KEYS: &[&str] = &[keys::SOUND];
/// The keys that reach the network (ADR-0275 decision 10), with the secrets' markers.
pub const SRT_NETWORK_KEYS: &[&str] = &[
    keys::MODE,
    keys::ADDRESS,
    keys::PORT,
    keys::STREAM_ID,
    keys::PASSPHRASE,
    keys::HAS_STREAM_ID,
    keys::HAS_PASSPHRASE,
];
/// The write-only keys (ADR-0275 decision 5).
pub const SRT_SECRET_KEYS: &[&str] = &[keys::STREAM_ID, keys::PASSPHRASE];

/// `mode` choices.
pub const SRT_MODES: &[(&str, &str)] = &[("caller", "Caller"), ("listener", "Listener")];
/// `key_length` choices, in bits.
pub const SRT_KEY_LENGTHS: &[(&str, &str)] = &[
    ("128", "128 bits"),
    ("192", "192 bits"),
    ("256", "256 bits"),
];

/// The settings of the SRT source, in display order (`srt-source.md`, "Settings"). The
/// markers and `secret_ref` are stored outside the schema and written by the host only.
pub const SCHEMA: &[DocField] = &[
    DocField::new(keys::MODE, "Mode", DocKind::choice(SRT_MODES, "listener")).with_help(
        "Listener waits for a sender to connect; caller connects to the sender's address.",
    ),
    DocField::new(
        keys::ADDRESS,
        "Address",
        DocKind::text(MAX_ADDRESS_CHARS, TextHint::SingleLine, ""),
    )
    .optional()
    .with_help(
        "Caller: the sender's host name or IP address. Listener: the local IP address to use, empty for every one.",
    ),
    DocField::new(
        keys::PORT,
        "Port",
        DocKind::int(1, 65535, DEFAULT_PORT as i64, ""),
    ),
    DocField::new(
        keys::STREAM_ID,
        "Stream ID",
        DocKind::text(MAX_STREAM_ID_BYTES, TextHint::Secret, ""),
    )
    .optional()
    .with_help("Optional. Saved in the system's password store, never in the collection."),
    DocField::new(
        keys::PASSPHRASE,
        "Passphrase",
        DocKind::text(MAX_PASSPHRASE_BYTES, TextHint::Secret, ""),
    )
    .optional()
    .with_help(
        "Encrypts the stream: 10 to 79 characters. Saved in the system's password store.",
    ),
    DocField::new(
        keys::KEY_LENGTH,
        "Key length",
        DocKind::choice(SRT_KEY_LENGTHS, "128"),
    )
    .option()
    .shown_when(keys::MODE, "caller"),
    DocField::new(
        keys::LATENCY,
        "Latency",
        DocKind::int(
            MIN_LATENCY_MS as i64,
            MAX_LATENCY_MS as i64,
            DEFAULT_LATENCY_MS as i64,
            "ms",
        ),
    )
    .option()
    .with_help("How long SRT waits for lost packets to be sent again."),
    DocField::new(keys::SOUND, "Sound", DocKind::toggle(true)).option(),
];

/// Keys outside the schema, written by the host only: the credential store handle and
/// the secrets' markers (`has_*` are booleans).
pub const OUTSIDE: &[&str] = &[keys::SECRET_REF, keys::HAS_STREAM_ID, keys::HAS_PASSPHRASE];

/// The rules the schema cannot state, one sentence each (`source.types`).
pub const RULES: &[&str] = &[
    "address is required for a caller; a listener's address is empty or an IP address.",
    "stream_id and passphrase are write-only: RBS stores them in the credential store and keeps has_stream_id and has_passphrase.",
    "passphrase is 10 to 79 bytes; stream_id at most 512 bytes.",
    "secret_ref, has_stream_id and has_passphrase are set by RBS only.",
];

/// The SRT source's settings, read leniently.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SrtSettings {
    /// Caller or listener.
    pub mode: IngestMode,
    /// The caller's host, or the listener's bind address ("" for every interface).
    pub address: String,
    /// The port.
    pub port: u16,
    /// The latency in milliseconds, 20 to 8000.
    pub latency_ms: u32,
    /// A caller's key length.
    pub key_length: KeyLength,
    /// Sound is played.
    pub sound: bool,
    /// A stream id is saved.
    pub has_stream_id: bool,
    /// A passphrase is saved.
    pub has_passphrase: bool,
    /// The credential store handle, when one was made.
    pub secret_ref: Option<String>,
}

impl Default for SrtSettings {
    fn default() -> Self {
        read_settings(&Settings::new())
    }
}

fn text<'a>(settings: &'a Settings, key: &str) -> Option<&'a str> {
    match settings.get(key) {
        Some(SettingValue::Text(t)) => Some(t.as_str()),
        _ => None,
    }
}

fn int(settings: &Settings, key: &str) -> Option<i64> {
    match settings.get(key) {
        Some(SettingValue::Int(i)) => Some(*i),
        Some(SettingValue::Float(f)) if f.is_finite() => Some(f.round() as i64),
        Some(SettingValue::Text(t)) => t.trim().parse().ok(),
        _ => None,
    }
}

fn flag(settings: &Settings, key: &str) -> Option<bool> {
    match settings.get(key) {
        Some(SettingValue::Bool(b)) => Some(*b),
        _ => None,
    }
}

/// The mode of stored settings (listener when absent or unknown).
pub fn mode_of(settings: &Settings) -> IngestMode {
    match text(settings, keys::MODE) {
        Some("caller") => IngestMode::Caller,
        _ => IngestMode::Listener,
    }
}

/// Reads the settings leniently: a missing or invalid value takes its default, a value
/// out of range is clamped.
pub fn read_settings(settings: &Settings) -> SrtSettings {
    let port = int(settings, keys::PORT)
        .and_then(|p| u16::try_from(p).ok())
        .filter(|p| *p != 0)
        .unwrap_or(DEFAULT_PORT);
    let latency_ms = int(settings, keys::LATENCY).map_or(DEFAULT_LATENCY_MS, |l| {
        l.clamp(i64::from(MIN_LATENCY_MS), i64::from(MAX_LATENCY_MS)) as u32
    });
    let key_length = text(settings, keys::KEY_LENGTH)
        .and_then(|t| t.parse::<u16>().ok())
        .and_then(KeyLength::from_bits)
        .unwrap_or_default();
    SrtSettings {
        mode: mode_of(settings),
        address: text(settings, keys::ADDRESS)
            .map(|a| a.trim().to_owned())
            .unwrap_or_default(),
        port,
        latency_ms,
        key_length,
        sound: flag(settings, keys::SOUND).unwrap_or(true),
        has_stream_id: flag(settings, keys::HAS_STREAM_ID).unwrap_or(false),
        has_passphrase: flag(settings, keys::HAS_PASSPHRASE).unwrap_or(false),
        secret_ref: text(settings, keys::SECRET_REF)
            .filter(|r| is_secret_ref(r))
            .map(str::to_owned),
    }
}

/// Whether `text` is a `secret_ref`: 32 lowercase hex digits.
pub fn is_secret_ref(text: &str) -> bool {
    text.len() == 32 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// An IP literal, with or without IPv6 brackets.
fn ip_literal(address: &str) -> Option<IpAddr> {
    let a = address.trim();
    let inner = a
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(a);
    inner.parse().ok()
}

/// Loopback, link-local, private, shared (100.64/10) or unspecified.
fn is_local_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, ..] = v4.octets();
            v4.is_loopback()
                || v4.is_link_local()
                || v4.is_private()
                || v4.is_unspecified()
                || (a == 100 && (64..128).contains(&b))
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_local_ip(IpAddr::V4(v4));
            }
            let seg0 = v6.segments()[0];
            v6.is_loopback()
                || v6.is_unspecified()
                || (seg0 & 0xffc0) == 0xfe80
                || (seg0 & 0xfe00) == 0xfc00
        }
    }
}

/// Whether a caller's address is on the local network, as far as it can be told
/// without resolving a name (ADR-0275 decision 4). An IP literal answers exactly. A
/// name answers conservatively: `localhost`, a `.local` (mDNS) name or a single label
/// with no dot (a LAN name) is local; every other name is taken as public, since
/// resolving on the control thread could block and a public name that resolves to a
/// private address is rare (macOS then asks at the first connection).
pub fn is_local_address(address: &str) -> bool {
    let a = address.trim();
    if a.is_empty() {
        return false;
    }
    if let Some(ip) = ip_literal(a) {
        return is_local_ip(ip);
    }
    let name = a.trim_end_matches('.').to_ascii_lowercase();
    name == "localhost"
        || name.ends_with(".localhost")
        || name.ends_with(".local")
        || !name.contains('.')
}

/// Whether a source with `settings` reaches the local network (and so needs the Local
/// Network permission on macOS): a listener always, a caller when its address is local
/// ([`is_local_address`]).
pub fn needs_local_network(settings: &Settings) -> bool {
    match mode_of(settings) {
        IngestMode::Listener => true,
        IngestMode::Caller => text(settings, keys::ADDRESS).is_some_and(is_local_address),
    }
}

/// The bind endpoint of a listener's settings; `None` for a caller.
pub fn listen_endpoint(settings: &Settings) -> Option<(String, u16)> {
    let s = read_settings(settings);
    (s.mode == IngestMode::Listener).then_some((s.address, s.port))
}

/// Whether two listeners' bind endpoints overlap: the same port, and an address that
/// is empty or unspecified (`0.0.0.0`, `::`) on either side, or the same address.
pub fn listeners_overlap(a_address: &str, a_port: u16, b_address: &str, b_port: u16) -> bool {
    if a_port != b_port {
        return false;
    }
    let wide = |s: &str| s.trim().is_empty() || ip_literal(s).is_some_and(|ip| ip.is_unspecified());
    if wide(a_address) || wide(b_address) {
        return true;
    }
    match (ip_literal(a_address), ip_literal(b_address)) {
        (Some(a), Some(b)) => a == b,
        _ => a_address.trim().eq_ignore_ascii_case(b_address.trim()),
    }
}

/// The schema's rules (`RULES`) for the keys `touched` names. `(key, expected)` on a
/// refusal.
pub fn srt_rules(
    settings: &Settings,
    touched: &dyn Fn(&str) -> bool,
) -> Result<(), (&'static str, &'static str)> {
    let mode = mode_of(settings);
    if touched(keys::ADDRESS) || touched(keys::MODE) {
        let address = text(settings, keys::ADDRESS).unwrap_or("").trim();
        match mode {
            IngestMode::Caller if address.is_empty() => {
                return Err((keys::ADDRESS, "a host name or IP address"));
            }
            IngestMode::Listener if !address.is_empty() && ip_literal(address).is_none() => {
                return Err((keys::ADDRESS, "empty or a local IP address"));
            }
            _ => {}
        }
    }
    if touched(keys::PASSPHRASE)
        && let Some(SettingValue::Text(p)) = settings.get(keys::PASSPHRASE)
        && !p.is_empty()
        && !(MIN_PASSPHRASE_BYTES..=MAX_PASSPHRASE_BYTES as usize).contains(&p.len())
    {
        return Err((keys::PASSPHRASE, "10 to 79 bytes"));
    }
    if touched(keys::STREAM_ID)
        && let Some(SettingValue::Text(id)) = settings.get(keys::STREAM_ID)
        && id.len() > MAX_STREAM_ID_BYTES as usize
    {
        return Err((keys::STREAM_ID, "at most 512 bytes"));
    }
    if touched(keys::SECRET_REF)
        && let Some(v) = settings.get(keys::SECRET_REF)
        && !matches!(v, SettingValue::Text(t) if is_secret_ref(t))
    {
        return Err((keys::SECRET_REF, "32 lowercase hex digits"));
    }
    for marker in [keys::HAS_STREAM_ID, keys::HAS_PASSPHRASE] {
        if touched(marker)
            && settings
                .get(marker)
                .is_some_and(|v| !matches!(v, SettingValue::Bool(_)))
        {
            return Err((marker, "true or false"));
        }
    }
    Ok(())
}

/// Why a pasted URL was refused. Never carries a value (rule 20).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SrtUrlError {
    /// Not an `srt://` URL.
    NotSrt,
    /// The host is missing or not valid.
    BadHost,
    /// No port.
    MissingPort,
    /// The port is not 1 to 65535.
    BadPort,
    /// `mode` is not `caller` or `listener`.
    BadMode,
    /// `latency` is not a whole number of milliseconds from 20 to 8000.
    BadLatency,
    /// `pbkeylen` is not 16, 24 or 32 (or 128, 192, 256 bits).
    BadKeyLength,
    /// The passphrase is not 10 to 79 bytes.
    PassphraseLength,
    /// The stream id is longer than 512 bytes.
    StreamIdTooLong,
    /// A `%` escape is not valid or not UTF-8.
    BadEscape,
}

impl SrtUrlError {
    /// The settings key the error is about.
    pub fn key(self) -> &'static str {
        match self {
            SrtUrlError::NotSrt | SrtUrlError::BadEscape => "url",
            SrtUrlError::BadHost => keys::ADDRESS,
            SrtUrlError::MissingPort | SrtUrlError::BadPort => keys::PORT,
            SrtUrlError::BadMode => keys::MODE,
            SrtUrlError::BadLatency => keys::LATENCY,
            SrtUrlError::BadKeyLength => keys::KEY_LENGTH,
            SrtUrlError::PassphraseLength => keys::PASSPHRASE,
            SrtUrlError::StreamIdTooLong => keys::STREAM_ID,
        }
    }
}

impl std::fmt::Display for SrtUrlError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let what = match self {
            SrtUrlError::NotSrt => "not an srt:// address",
            SrtUrlError::BadHost => "the host is not valid",
            SrtUrlError::MissingPort => "the address has no port",
            SrtUrlError::BadPort => "the port is not 1 to 65535",
            SrtUrlError::BadMode => "mode is not caller or listener",
            SrtUrlError::BadLatency => "latency is not 20 to 8000 ms",
            SrtUrlError::BadKeyLength => "pbkeylen is not 16, 24 or 32",
            SrtUrlError::PassphraseLength => "the passphrase is not 10 to 79 bytes",
            SrtUrlError::StreamIdTooLong => "the stream id is longer than 512 bytes",
            SrtUrlError::BadEscape => "the address has a bad % escape",
        };
        f.write_str(what)
    }
}

impl std::error::Error for SrtUrlError {}

/// A pasted `srt://host:port?mode=..&latency=..&streamid=..&passphrase=..&pbkeylen=..`
/// URL, parsed. It is never stored: [`SrtUrl::apply_to`] writes the plain fields and
/// the host takes the secrets.
#[derive(Clone, PartialEq, Eq)]
pub struct SrtUrl {
    /// The host or IP; empty for `srt://:port` (a listener on every interface).
    pub host: String,
    /// The port.
    pub port: u16,
    /// `mode`, when given.
    pub mode: Option<IngestMode>,
    /// `latency` in milliseconds, when given.
    pub latency_ms: Option<u32>,
    /// `streamid`, when given and not empty.
    pub stream_id: Option<String>,
    /// `passphrase`, when given and not empty.
    pub passphrase: Option<String>,
    /// `pbkeylen`, when given.
    pub key_length: Option<KeyLength>,
}

impl std::fmt::Debug for SrtUrl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Rule 20: no address or secret.
        f.debug_struct("SrtUrl")
            .field("mode", &self.mode)
            .field("latency_ms", &self.latency_ms)
            .field("stream_id", &self.stream_id.as_ref().map(|_| "<set>"))
            .field("passphrase", &self.passphrase.as_ref().map(|_| "<set>"))
            .field("key_length", &self.key_length)
            .finish_non_exhaustive()
    }
}

impl SrtUrl {
    /// Writes mode, address, port, latency and key length into `settings`; never a
    /// secret (the host stores those).
    pub fn apply_to(&self, settings: &mut Settings) {
        if let Some(mode) = self.mode {
            let m = match mode {
                IngestMode::Caller => "caller",
                IngestMode::Listener => "listener",
            };
            settings.insert(keys::MODE.into(), SettingValue::Text(m.into()));
        }
        settings.insert(keys::ADDRESS.into(), SettingValue::Text(self.host.clone()));
        settings.insert(keys::PORT.into(), SettingValue::Int(i64::from(self.port)));
        if let Some(l) = self.latency_ms {
            settings.insert(keys::LATENCY.into(), SettingValue::Int(i64::from(l)));
        }
        if let Some(k) = self.key_length {
            settings.insert(
                keys::KEY_LENGTH.into(),
                SettingValue::Text(k.bits().to_string()),
            );
        }
    }
}

fn hex(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Percent-decodes a query value (`+` is a space, as in forms).
fn unescape(value: &str) -> Result<String, SrtUrlError> {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' => {
                let h = bytes.get(i + 1).copied().and_then(hex);
                let l = bytes.get(i + 2).copied().and_then(hex);
                let (Some(h), Some(l)) = (h, l) else {
                    return Err(SrtUrlError::BadEscape);
                };
                out.push(h << 4 | l);
                i += 3;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8(out).map_err(|_| SrtUrlError::BadEscape)
}

/// Parses a pasted `srt://` URL (pure). Unknown query keys are ignored; an invalid
/// value is refused as for its field.
pub fn parse_srt_url(url: &str) -> Result<SrtUrl, SrtUrlError> {
    let url = url.trim();
    let rest = url
        .get(..6)
        .filter(|s| s.eq_ignore_ascii_case("srt://"))
        .and_then(|_| url.get(6..))
        .ok_or(SrtUrlError::NotSrt)?;
    let (authority, query) = match rest.split_once('?') {
        Some((a, q)) => (a, q),
        None => (rest, ""),
    };
    let authority = authority.trim_end_matches('/');
    if authority.contains('@') || authority.contains('/') {
        return Err(SrtUrlError::BadHost);
    }
    let (host, port) = if let Some(after) = authority.strip_prefix('[') {
        let (h, p) = after.split_once(']').ok_or(SrtUrlError::BadHost)?;
        let p = p.strip_prefix(':').ok_or(SrtUrlError::MissingPort)?;
        if h.parse::<std::net::Ipv6Addr>().is_err() {
            return Err(SrtUrlError::BadHost);
        }
        (h.to_owned(), p)
    } else {
        let (h, p) = authority.rsplit_once(':').ok_or(SrtUrlError::MissingPort)?;
        if h.contains(':') {
            return Err(SrtUrlError::BadHost);
        }
        (h.to_owned(), p)
    };
    if host.len() > MAX_ADDRESS_CHARS as usize
        || host
            .chars()
            .any(|c| !(c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ':')))
    {
        return Err(SrtUrlError::BadHost);
    }
    if port.is_empty() {
        return Err(SrtUrlError::MissingPort);
    }
    let port: u16 = port
        .parse()
        .ok()
        .filter(|p| *p != 0)
        .ok_or(SrtUrlError::BadPort)?;
    let mut out = SrtUrl {
        host,
        port,
        mode: None,
        latency_ms: None,
        stream_id: None,
        passphrase: None,
        key_length: None,
    };
    for pair in query.split('&').filter(|p| !p.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        match k.to_ascii_lowercase().as_str() {
            "mode" => {
                out.mode = Some(match unescape(v)?.as_str() {
                    "caller" | "client" => IngestMode::Caller,
                    "listener" | "server" => IngestMode::Listener,
                    _ => return Err(SrtUrlError::BadMode),
                });
            }
            "latency" => {
                let l: u32 = unescape(v)?.parse().map_err(|_| SrtUrlError::BadLatency)?;
                if !(MIN_LATENCY_MS..=MAX_LATENCY_MS).contains(&l) {
                    return Err(SrtUrlError::BadLatency);
                }
                out.latency_ms = Some(l);
            }
            "streamid" => {
                let id = unescape(v)?;
                if id.len() > MAX_STREAM_ID_BYTES as usize {
                    return Err(SrtUrlError::StreamIdTooLong);
                }
                out.stream_id = (!id.is_empty()).then_some(id);
            }
            "passphrase" => {
                let p = unescape(v)?;
                if !p.is_empty()
                    && !(MIN_PASSPHRASE_BYTES..=MAX_PASSPHRASE_BYTES as usize).contains(&p.len())
                {
                    return Err(SrtUrlError::PassphraseLength);
                }
                out.passphrase = (!p.is_empty()).then_some(p);
            }
            "pbkeylen" => {
                let n: u16 = unescape(v)?
                    .parse()
                    .map_err(|_| SrtUrlError::BadKeyLength)?;
                let bits = if n <= 32 { n * 8 } else { n };
                out.key_length = Some(KeyLength::from_bits(bits).ok_or(SrtUrlError::BadKeyLength)?);
            }
            _ => {}
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(pairs: &[(&str, SettingValue)]) -> Settings {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), v.clone()))
            .collect()
    }

    fn t(s: &str) -> SettingValue {
        SettingValue::Text(s.into())
    }

    #[test]
    fn a_full_url_fills_every_field() {
        let u = parse_srt_url(
            "srt://192.168.1.20:9001?mode=caller&latency=350&streamid=live%2Fcam1&passphrase=correct+horse&pbkeylen=32",
        )
        .expect("valid");
        assert_eq!(u.host, "192.168.1.20");
        assert_eq!(u.port, 9001);
        assert_eq!(u.mode, Some(IngestMode::Caller));
        assert_eq!(u.latency_ms, Some(350));
        assert_eq!(u.stream_id.as_deref(), Some("live/cam1"));
        assert_eq!(u.passphrase.as_deref(), Some("correct horse"));
        assert_eq!(u.key_length, Some(KeyLength::Aes256));
        let mut s = Settings::new();
        u.apply_to(&mut s);
        assert_eq!(s.get(keys::MODE), Some(&t("caller")));
        assert_eq!(s.get(keys::ADDRESS), Some(&t("192.168.1.20")));
        assert_eq!(s.get(keys::PORT), Some(&SettingValue::Int(9001)));
        assert_eq!(s.get(keys::LATENCY), Some(&SettingValue::Int(350)));
        assert_eq!(s.get(keys::KEY_LENGTH), Some(&t("256")));
        // The URL and the secrets are never written.
        assert!(!s.contains_key(keys::STREAM_ID) && !s.contains_key(keys::PASSPHRASE));
        assert!(!s.contains_key("url"));
        let debug = format!("{u:?}");
        assert!(!debug.contains("192.168") && !debug.contains("horse") && !debug.contains("cam1"));
    }

    #[test]
    fn short_urls_ipv6_and_unknown_keys() {
        let u = parse_srt_url("srt://:9000").expect("listener on every interface");
        assert_eq!((u.host.as_str(), u.port, u.mode), ("", 9000, None));
        let u = parse_srt_url("SRT://[fe80::1]:7000?foo=bar&mode=listener").expect("v6");
        assert_eq!(u.host, "fe80::1");
        assert_eq!(u.mode, Some(IngestMode::Listener));
        let u = parse_srt_url("srt://studio.example.com:1935/?pbkeylen=16").expect("name");
        assert_eq!(u.host, "studio.example.com");
        assert_eq!(u.key_length, Some(KeyLength::Aes128));
    }

    #[test]
    fn invalid_urls_name_the_field() {
        let cases = [
            ("http://a:1", SrtUrlError::NotSrt),
            ("srt://host", SrtUrlError::MissingPort),
            ("srt://host:", SrtUrlError::MissingPort),
            ("srt://host:0", SrtUrlError::BadPort),
            ("srt://host:70000", SrtUrlError::BadPort),
            ("srt://user@host:1", SrtUrlError::BadHost),
            ("srt://a b:1", SrtUrlError::BadHost),
            ("srt://h:1?mode=rendezvous", SrtUrlError::BadMode),
            ("srt://h:1?latency=5", SrtUrlError::BadLatency),
            ("srt://h:1?latency=x", SrtUrlError::BadLatency),
            ("srt://h:1?pbkeylen=20", SrtUrlError::BadKeyLength),
            ("srt://h:1?passphrase=short", SrtUrlError::PassphraseLength),
            ("srt://h:1?streamid=%zz", SrtUrlError::BadEscape),
        ];
        for (url, e) in cases {
            assert_eq!(parse_srt_url(url), Err(e), "{url}");
        }
        let long = format!("srt://h:1?streamid={}", "x".repeat(513));
        assert_eq!(parse_srt_url(&long), Err(SrtUrlError::StreamIdTooLong));
        assert_eq!(SrtUrlError::BadPort.key(), keys::PORT);
    }

    #[test]
    fn settings_read_leniently_with_defaults() {
        let d = read_settings(&Settings::new());
        assert_eq!(d.mode, IngestMode::Listener);
        assert_eq!((d.port, d.latency_ms, d.sound), (9000, 200, true));
        assert_eq!(d.key_length, KeyLength::Aes128);
        assert!(!d.has_passphrase && d.secret_ref.is_none());
        let s = read_settings(&settings(&[
            (keys::MODE, t("caller")),
            (keys::ADDRESS, t(" relay.example.org ")),
            (keys::PORT, SettingValue::Int(4200)),
            (keys::LATENCY, SettingValue::Int(99_999)),
            (keys::KEY_LENGTH, t("192")),
            (keys::SOUND, SettingValue::Bool(false)),
            (keys::HAS_PASSPHRASE, SettingValue::Bool(true)),
            (keys::SECRET_REF, t("0123456789abcdef0123456789abcdef")),
        ]));
        assert_eq!(s.mode, IngestMode::Caller);
        assert_eq!(s.address, "relay.example.org");
        assert_eq!((s.port, s.latency_ms, s.sound), (4200, 8000, false));
        assert_eq!(s.key_length, KeyLength::Aes192);
        assert!(s.has_passphrase && !s.has_stream_id);
        assert!(s.secret_ref.is_some());
    }

    #[test]
    fn local_addresses_need_the_local_network() {
        for a in [
            "127.0.0.1",
            "10.1.2.3",
            "172.20.0.1",
            "192.168.0.10",
            "169.254.1.1",
            "100.64.0.1",
            "::1",
            "[fe80::1]",
            "fd00::5",
            "::ffff:192.168.1.1",
            "localhost",
            "studio.local",
            "encoder",
            "0.0.0.0",
        ] {
            assert!(is_local_address(a), "{a}");
        }
        for a in [
            "8.8.8.8",
            "2001:db8::1",
            "relay.example.com",
            "",
            "100.128.0.1",
        ] {
            assert!(!is_local_address(a), "{a}");
        }
        let listener = settings(&[(keys::MODE, t("listener")), (keys::ADDRESS, t(""))]);
        assert!(needs_local_network(&listener));
        assert!(needs_local_network(&Settings::new()));
        let public = settings(&[(keys::MODE, t("caller")), (keys::ADDRESS, t("203.0.113.9"))]);
        assert!(!needs_local_network(&public));
        let private = settings(&[(keys::MODE, t("caller")), (keys::ADDRESS, t("192.168.4.4"))]);
        assert!(needs_local_network(&private));
        let named = settings(&[
            (keys::MODE, t("caller")),
            (keys::ADDRESS, t("cdn.example.net")),
        ]);
        assert!(!needs_local_network(&named));
    }

    #[test]
    fn overlapping_listeners() {
        assert!(listeners_overlap("0.0.0.0", 9000, "127.0.0.1", 9000));
        assert!(listeners_overlap("", 9000, "192.168.1.2", 9000));
        assert!(listeners_overlap("::", 9000, "", 9000));
        assert!(listeners_overlap("192.168.1.2", 9000, "192.168.1.2", 9000));
        assert!(!listeners_overlap("192.168.1.2", 9000, "192.168.1.3", 9000));
        assert!(!listeners_overlap("", 9000, "", 9001));
        let l = settings(&[
            (keys::ADDRESS, t("10.0.0.1")),
            (keys::PORT, SettingValue::Int(5000)),
        ]);
        assert_eq!(listen_endpoint(&l), Some(("10.0.0.1".to_owned(), 5000)));
        let c = settings(&[(keys::MODE, t("caller"))]);
        assert_eq!(listen_endpoint(&c), None);
    }

    #[test]
    fn rules_refuse_what_the_schema_cannot_say() {
        let all = |_: &str| true;
        let caller = settings(&[(keys::MODE, t("caller"))]);
        assert_eq!(
            srt_rules(&caller, &all).map_err(|e| e.0),
            Err(keys::ADDRESS)
        );
        let listener_name = settings(&[(keys::ADDRESS, t("my.host"))]);
        assert_eq!(
            srt_rules(&listener_name, &all).map_err(|e| e.0),
            Err(keys::ADDRESS)
        );
        let listener_ip = settings(&[(keys::ADDRESS, t("192.168.1.1"))]);
        assert_eq!(srt_rules(&listener_ip, &all), Ok(()));
        let short = settings(&[(keys::PASSPHRASE, t("short"))]);
        assert_eq!(
            srt_rules(&short, &all).map_err(|e| e.0),
            Err(keys::PASSPHRASE)
        );
        let bad_ref = settings(&[(keys::SECRET_REF, t("XYZ"))]);
        assert_eq!(
            srt_rules(&bad_ref, &all).map_err(|e| e.0),
            Err(keys::SECRET_REF)
        );
        let bad_marker = settings(&[(keys::HAS_PASSPHRASE, t("yes"))]);
        assert_eq!(
            srt_rules(&bad_marker, &all).map_err(|e| e.0),
            Err(keys::HAS_PASSPHRASE)
        );
        assert_eq!(rbs_params::doc::check_doc_fields(SCHEMA), Ok(()));
    }
}
