//! Ingest session configuration.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use rbs_core::time::Clock;
use rbs_transport::Secret;

/// Smallest receive latency (the TSBPD buffer).
pub const MIN_LATENCY: Duration = Duration::from_millis(20);
/// Largest receive latency.
pub const MAX_LATENCY: Duration = Duration::from_millis(8000);
/// Default receive latency.
pub const DEFAULT_LATENCY: Duration = Duration::from_millis(200);
/// Default port.
pub const DEFAULT_PORT: u16 = 9000;
/// Shortest passphrase, in bytes of UTF-8 (SRT counts bytes).
pub const MIN_PASSPHRASE_BYTES: usize = 10;
/// Longest passphrase, in bytes of UTF-8.
pub const MAX_PASSPHRASE_BYTES: usize = 79;
/// Longest stream id, in bytes of UTF-8.
pub const MAX_STREAM_ID_BYTES: usize = 512;

/// Wakes the session's owner. The session calls [`Wake::wake`] from its I/O thread
/// once per released batch and once per state change. It must be cheap, must never
/// block, and must tolerate calls after [`IngestSession::stop`](crate::IngestSession::stop)
/// returned (a late ring is spurious and harmless). The source worker implements it
/// over its doorbell; any `Fn() + Send + Sync` closure is a `Wake`.
pub trait Wake: Send + Sync {
    /// Rings the owner.
    fn wake(&self);
}

impl<F: Fn() + Send + Sync> Wake for F {
    fn wake(&self) {
        self()
    }
}

/// Which side opens the connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IngestMode {
    /// Connects out to `host:port` and reconnects with back-off after a loss.
    Caller,
    /// Binds `host:port` and serves one sender at a time.
    Listener,
}

/// AES key length requested by a caller. A listener takes the caller's length.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum KeyLength {
    /// 128-bit keys.
    #[default]
    Aes128,
    /// 192-bit keys.
    Aes192,
    /// 256-bit keys.
    Aes256,
}

impl KeyLength {
    /// The key length in bits.
    pub const fn bits(self) -> u16 {
        match self {
            KeyLength::Aes128 => 128,
            KeyLength::Aes192 => 192,
            KeyLength::Aes256 => 256,
        }
    }

    /// The key length in bytes.
    pub const fn bytes(self) -> usize {
        self.bits() as usize / 8
    }

    /// The key length for `bits` (128, 192 or 256).
    pub const fn from_bits(bits: u16) -> Option<Self> {
        match bits {
            128 => Some(KeyLength::Aes128),
            192 => Some(KeyLength::Aes192),
            256 => Some(KeyLength::Aes256),
            _ => None,
        }
    }
}

/// A rule of the port that a configuration breaks. Never carries a value.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigError {
    /// A caller has no host to connect to.
    MissingHost,
    /// The port is 0.
    InvalidPort,
    /// The latency is outside [`MIN_LATENCY`]..=[`MAX_LATENCY`].
    LatencyOutOfRange,
    /// The passphrase is shorter than [`MIN_PASSPHRASE_BYTES`] or longer than
    /// [`MAX_PASSPHRASE_BYTES`].
    PassphraseLength,
    /// The stream id is longer than [`MAX_STREAM_ID_BYTES`].
    StreamIdTooLong,
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            ConfigError::MissingHost => "a caller needs a host",
            ConfigError::InvalidPort => "the port must be 1 to 65535",
            ConfigError::LatencyOutOfRange => "the latency must be 20 to 8000 ms",
            ConfigError::PassphraseLength => "the passphrase must be 10 to 79 bytes",
            ConfigError::StreamIdTooLong => "the stream id must be at most 512 bytes",
        })
    }
}

impl std::error::Error for ConfigError {}

/// Everything an adapter needs to open a session. Build with [`IngestConfig::new`] and
/// the `with_*` methods; [`IngestConfig::validate`] checks the port's rules, and every
/// factory calls it in `create`.
///
/// `Debug` shows neither the host, the port nor the secrets (rule 20).
#[non_exhaustive]
#[derive(Clone)]
pub struct IngestConfig {
    /// Caller or listener.
    pub mode: IngestMode,
    /// Caller: the host name or IP address to connect to. Listener: the local address
    /// to bind; empty binds every interface, IPv6 and IPv4 together where the OS
    /// allows it.
    pub host: String,
    /// Caller: the remote port. Listener: the local port.
    pub port: u16,
    /// The receive latency this side asks for. The effective latency is the larger
    /// of the two peers' values ([`IngestStats::effective_latency`](crate::IngestStats)).
    pub latency: Duration,
    /// Caller: the stream id sent in the handshake. Listener: the id a caller must
    /// send, compared exactly; `None` accepts any caller.
    pub stream_id: Option<Secret>,
    /// Encrypts the stream when set. A listener with a passphrase refuses an
    /// unencrypted caller, and one without refuses an encrypted caller.
    pub passphrase: Option<Secret>,
    /// The key length a caller asks for. Ignored by a listener.
    pub key_length: KeyLength,
    /// The master clock. Release times and every timer of the session use it.
    pub clock: Arc<dyn Clock>,
    /// Rung by the I/O thread when items are ready.
    pub wake: Arc<dyn Wake>,
}

impl IngestConfig {
    /// A configuration with the default latency, no stream id, no passphrase and
    /// 128-bit keys.
    pub fn new(
        mode: IngestMode,
        host: impl Into<String>,
        port: u16,
        clock: Arc<dyn Clock>,
        wake: Arc<dyn Wake>,
    ) -> Self {
        Self {
            mode,
            host: host.into(),
            port,
            latency: DEFAULT_LATENCY,
            stream_id: None,
            passphrase: None,
            key_length: KeyLength::default(),
            clock,
            wake,
        }
    }

    /// Sets the latency.
    pub fn with_latency(mut self, latency: Duration) -> Self {
        self.latency = latency;
        self
    }

    /// Sets the stream id.
    pub fn with_stream_id(mut self, stream_id: Secret) -> Self {
        self.stream_id = Some(stream_id);
        self
    }

    /// Sets the passphrase.
    pub fn with_passphrase(mut self, passphrase: Secret) -> Self {
        self.passphrase = Some(passphrase);
        self
    }

    /// Sets the key length.
    pub fn with_key_length(mut self, key_length: KeyLength) -> Self {
        self.key_length = key_length;
        self
    }

    /// Checks the port's rules (spec invariant 1). An empty stream id or passphrase
    /// counts as unset.
    pub fn validate(&self) -> Result<(), ConfigError> {
        if self.mode == IngestMode::Caller && self.host.trim().is_empty() {
            return Err(ConfigError::MissingHost);
        }
        if self.port == 0 {
            return Err(ConfigError::InvalidPort);
        }
        if self.latency < MIN_LATENCY || self.latency > MAX_LATENCY {
            return Err(ConfigError::LatencyOutOfRange);
        }
        if let Some(passphrase) = self.passphrase() {
            let len = passphrase.expose().len();
            if !(MIN_PASSPHRASE_BYTES..=MAX_PASSPHRASE_BYTES).contains(&len) {
                return Err(ConfigError::PassphraseLength);
            }
        }
        if let Some(stream_id) = self.stream_id() {
            if stream_id.expose().len() > MAX_STREAM_ID_BYTES {
                return Err(ConfigError::StreamIdTooLong);
            }
        }
        Ok(())
    }

    /// The passphrase, `None` when unset or empty.
    pub fn passphrase(&self) -> Option<&Secret> {
        self.passphrase.as_ref().filter(|s| !s.expose().is_empty())
    }

    /// The stream id, `None` when unset or empty.
    pub fn stream_id(&self) -> Option<&Secret> {
        self.stream_id.as_ref().filter(|s| !s.expose().is_empty())
    }
}

impl fmt::Debug for IngestConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IngestConfig")
            .field("mode", &self.mode)
            .field("host", &"<hidden>")
            .field("port", &"<hidden>")
            .field("latency", &self.latency)
            .field("stream_id", &self.stream_id().map(|_| "<set>"))
            .field("passphrase", &self.passphrase().map(|_| "<set>"))
            .field("key_length", &self.key_length)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rbs_core::time::TestClock;

    fn config(mode: IngestMode, host: &str) -> IngestConfig {
        IngestConfig::new(
            mode,
            host,
            DEFAULT_PORT,
            Arc::new(TestClock::new()),
            Arc::new(|| {}),
        )
    }

    #[test]
    fn defaults_are_valid_for_a_listener_on_every_interface() {
        let c = config(IngestMode::Listener, "");
        assert_eq!(c.validate(), Ok(()));
        assert_eq!(c.latency, DEFAULT_LATENCY);
        assert_eq!(c.key_length, KeyLength::Aes128);
    }

    #[test]
    fn a_caller_needs_a_host() {
        assert_eq!(
            config(IngestMode::Caller, " ").validate(),
            Err(ConfigError::MissingHost)
        );
        assert_eq!(
            config(IngestMode::Caller, "relay.example").validate(),
            Ok(())
        );
    }

    #[test]
    fn port_zero_is_refused() {
        let mut c = config(IngestMode::Listener, "");
        c.port = 0;
        assert_eq!(c.validate(), Err(ConfigError::InvalidPort));
    }

    #[test]
    fn latency_bounds_are_inclusive() {
        let c = config(IngestMode::Listener, "");
        assert_eq!(c.clone().with_latency(MIN_LATENCY).validate(), Ok(()));
        assert_eq!(c.clone().with_latency(MAX_LATENCY).validate(), Ok(()));
        assert_eq!(
            c.clone().with_latency(Duration::from_millis(19)).validate(),
            Err(ConfigError::LatencyOutOfRange)
        );
        assert_eq!(
            c.with_latency(Duration::from_millis(8001)).validate(),
            Err(ConfigError::LatencyOutOfRange)
        );
    }

    #[test]
    fn passphrase_length_is_counted_in_bytes() {
        let c = config(IngestMode::Listener, "");
        assert_eq!(
            c.clone()
                .with_passphrase(Secret::new("a".repeat(10)))
                .validate(),
            Ok(())
        );
        assert_eq!(
            c.clone()
                .with_passphrase(Secret::new("a".repeat(79)))
                .validate(),
            Ok(())
        );
        assert_eq!(
            c.clone()
                .with_passphrase(Secret::new("a".repeat(9)))
                .validate(),
            Err(ConfigError::PassphraseLength)
        );
        assert_eq!(
            c.clone()
                .with_passphrase(Secret::new("a".repeat(80)))
                .validate(),
            Err(ConfigError::PassphraseLength)
        );
        // 40 two-byte characters are 80 bytes.
        assert_eq!(
            c.with_passphrase(Secret::new("é".repeat(40))).validate(),
            Err(ConfigError::PassphraseLength)
        );
    }

    #[test]
    fn empty_secrets_count_as_unset() {
        let c = config(IngestMode::Listener, "")
            .with_passphrase(Secret::new(""))
            .with_stream_id(Secret::new(""));
        assert_eq!(c.validate(), Ok(()));
        assert!(c.passphrase().is_none());
        assert!(c.stream_id().is_none());
    }

    #[test]
    fn stream_id_is_at_most_512_bytes() {
        let c = config(IngestMode::Caller, "h");
        assert_eq!(
            c.clone()
                .with_stream_id(Secret::new("s".repeat(512)))
                .validate(),
            Ok(())
        );
        assert_eq!(
            c.with_stream_id(Secret::new("s".repeat(513))).validate(),
            Err(ConfigError::StreamIdTooLong)
        );
    }

    #[test]
    fn debug_hides_host_port_and_secrets() {
        let c = config(IngestMode::Caller, "relay.example")
            .with_stream_id(Secret::new("publish:live/abc"))
            .with_passphrase(Secret::new("correct horse battery"));
        let text = format!("{c:?}");
        assert!(!text.contains("relay.example"));
        assert!(!text.contains("9000"));
        assert!(!text.contains("publish:live"));
        assert!(!text.contains("horse"));
        assert!(text.contains("<set>"));
    }

    #[test]
    fn key_lengths_round_trip_through_bits() {
        for k in [KeyLength::Aes128, KeyLength::Aes192, KeyLength::Aes256] {
            assert_eq!(KeyLength::from_bits(k.bits()), Some(k));
        }
        assert_eq!(KeyLength::Aes192.bytes(), 24);
        assert_eq!(KeyLength::from_bits(64), None);
    }

    #[test]
    fn closures_are_wakes() {
        use std::sync::atomic::{AtomicU32, Ordering};
        let rings = Arc::new(AtomicU32::new(0));
        let counter = Arc::clone(&rings);
        let wake: Arc<dyn Wake> = Arc::new(move || {
            counter.fetch_add(1, Ordering::Relaxed);
        });
        wake.wake();
        wake.wake();
        assert_eq!(rings.load(Ordering::Relaxed), 2);
    }
}
