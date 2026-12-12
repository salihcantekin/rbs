//! Pairing settings and their bounds (docs/specs/peer-port.md, "Settings and bounds").
//!
//! The port validates; it never clamps. An adapter sees only validated settings.

use std::time::Duration;

use crate::error::SettingsError;

/// Default invite lifetime.
pub const DEFAULT_INVITE_LIFETIME: Duration = Duration::from_secs(10 * 60);
/// Longest invite lifetime.
pub const MAX_INVITE_LIFETIME: Duration = Duration::from_secs(30 * 60);
/// Default answer lifetime.
pub const DEFAULT_ANSWER_LIFETIME: Duration = Duration::from_secs(3 * 60);
/// Longest answer lifetime.
pub const MAX_ANSWER_LIFETIME: Duration = Duration::from_secs(10 * 60);
/// Shortest invite or answer lifetime.
pub const MIN_LIFETIME: Duration = Duration::from_secs(60);
/// Default candidate gathering timeout.
pub const DEFAULT_GATHERING_TIMEOUT: Duration = Duration::from_secs(3);
/// Shortest candidate gathering timeout.
pub const MIN_GATHERING_TIMEOUT: Duration = Duration::from_millis(500);
/// Longest candidate gathering timeout.
pub const MAX_GATHERING_TIMEOUT: Duration = Duration::from_secs(10);
/// Most STUN servers in the list.
pub const MAX_STUN_SERVERS: usize = 8;
/// Longest STUN server entry, in bytes.
pub const MAX_STUN_SERVER_LEN: usize = 253;

/// Settings each side sets for itself: the network, and whether this side compares
/// the check phrase.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct SideSettings {
    /// How long candidate gathering may take before the code is shown.
    pub gathering_timeout: Duration,
    /// STUN servers, `host:port` or `stun:host:port`. Empty: local network only.
    pub stun_servers: Vec<String>,
    /// Leave private host addresses out of the code (pairings across the internet).
    pub omit_private_addresses: bool,
    /// Compare the check phrase before media is used on this side.
    pub check_phrase: bool,
    /// The user's own TURN relay, if set (ADR-0243 decision 1). Its password is never
    /// printed.
    pub relay: Option<RelaySettings>,
}

/// Longest relay user name or password, in bytes (RFC 8489 limits USERNAME to 513).
pub const MAX_RELAY_CREDENTIAL_LEN: usize = 256;

/// A relay password: `Debug` prints `<redacted>`.
#[derive(Clone, PartialEq, Eq)]
pub struct RelaySecret(String);

impl RelaySecret {
    /// Wraps a password.
    pub fn new(password: impl Into<String>) -> Self {
        Self(password.into())
    }

    /// The password, for the adapter that signs with it.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for RelaySecret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("<redacted>")
    }
}

/// The user's own TURN relay: UDP over IPv4, long-term credentials (ADR-0243
/// decision 1). `turns:`, TCP and IPv6 relays are refused for now.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct RelaySettings {
    /// `turn:host:port` (port 3478 when left out).
    pub url: String,
    /// The user name.
    pub user: String,
    /// The password.
    pub password: RelaySecret,
}

impl RelaySettings {
    /// A relay entry.
    pub fn new(url: impl Into<String>, user: impl Into<String>, password: RelaySecret) -> Self {
        Self {
            url: url.into(),
            user: user.into(),
            password,
        }
    }

    /// `host:port` of the URL, once validated.
    pub fn host_port(&self) -> Option<String> {
        let rest = self.url.trim().strip_prefix("turn:")?;
        let rest = rest.split('?').next()?;
        if rest.is_empty() {
            return None;
        }
        Some(
            if rest
                .rsplit_once(':')
                .is_some_and(|(_, p)| p.parse::<u16>().is_ok())
            {
                rest.to_owned()
            } else {
                format!("{rest}:3478")
            },
        )
    }

    /// Checks the relay alone: a `turn:` URL over UDP with an IPv4 or host name and
    /// a port, and a user name and password of 1 to 256 bytes.
    pub fn validate(&self) -> Result<(), SettingsError> {
        let url = self.url.trim();
        let query = url.split_once('?').map(|(_, q)| q);
        let udp = query.is_none_or(|q| q == "transport=udp");
        let host_ok = self
            .host_port()
            .is_some_and(|hp| !hp.starts_with('[') && validate_stun_server(&hp).is_ok());
        let cred = |s: &str| !s.is_empty() && s.len() <= MAX_RELAY_CREDENTIAL_LEN;
        if !url.starts_with("turn:")
            || !udp
            || !host_ok
            || !cred(&self.user)
            || !cred(self.password.expose())
        {
            return Err(SettingsError::Relay);
        }
        Ok(())
    }
}

impl std::fmt::Debug for RelaySettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RelaySettings")
            .field("url", &self.host_port())
            .field("user", &"<redacted>")
            .field("password", &self.password)
            .finish()
    }
}

impl SideSettings {
    /// Settings with the given STUN list and every other value at its default.
    pub fn with_stun_servers(stun_servers: Vec<String>) -> Self {
        Self {
            gathering_timeout: DEFAULT_GATHERING_TIMEOUT,
            stun_servers,
            omit_private_addresses: false,
            check_phrase: true,
            relay: None,
        }
    }

    fn validate(&self) -> Result<(), SettingsError> {
        if !(MIN_GATHERING_TIMEOUT..=MAX_GATHERING_TIMEOUT).contains(&self.gathering_timeout) {
            return Err(SettingsError::GatheringTimeout);
        }
        if self.stun_servers.len() > MAX_STUN_SERVERS {
            return Err(SettingsError::TooManyStunServers);
        }
        self.stun_servers
            .iter()
            .try_for_each(|s| validate_stun_server(s))?;
        self.relay.as_ref().map_or(Ok(()), RelaySettings::validate)
    }
}

/// Settings for *Share* (the inviting side).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct InviteSettings {
    /// How long the invite stays valid.
    pub lifetime: Duration,
    /// Settings both sides share.
    pub side: SideSettings,
}

impl InviteSettings {
    /// An invite with the default lifetime.
    pub fn new(side: SideSettings) -> Self {
        Self {
            lifetime: DEFAULT_INVITE_LIFETIME,
            side,
        }
    }

    /// Checks every bound.
    pub fn validate(&self) -> Result<(), SettingsError> {
        if !(MIN_LIFETIME..=MAX_INVITE_LIFETIME).contains(&self.lifetime) {
            return Err(SettingsError::Lifetime);
        }
        self.side.validate()
    }
}

/// Settings for *Add source › Guest* (the answering side).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct AcceptSettings {
    /// How long the answer stays valid.
    pub lifetime: Duration,
    /// Settings both sides share.
    pub side: SideSettings,
}

impl AcceptSettings {
    /// An answer with the default lifetime.
    pub fn new(side: SideSettings) -> Self {
        Self {
            lifetime: DEFAULT_ANSWER_LIFETIME,
            side,
        }
    }

    /// Checks every bound.
    pub fn validate(&self) -> Result<(), SettingsError> {
        if !(MIN_LIFETIME..=MAX_ANSWER_LIFETIME).contains(&self.lifetime) {
            return Err(SettingsError::Lifetime);
        }
        self.side.validate()
    }
}

/// `host:port` or `stun:host:port`. A host is an IPv4 address, a DNS name (labels of
/// letters, digits and inner hyphens) or an IPv6 address in brackets.
fn validate_stun_server(entry: &str) -> Result<(), SettingsError> {
    if entry.is_empty() || entry.len() > MAX_STUN_SERVER_LEN {
        return Err(SettingsError::StunServer);
    }
    let rest = entry.strip_prefix("stun:").unwrap_or(entry);
    let (host, port) = rest.rsplit_once(':').ok_or(SettingsError::StunServer)?;
    let port_ok = !port.is_empty()
        && !port.starts_with('0')
        && port.bytes().all(|b| b.is_ascii_digit())
        && port.parse::<u16>().is_ok();
    let host_ok = match host.strip_prefix('[') {
        Some(inner) => inner
            .strip_suffix(']')
            .is_some_and(|ip| ip.parse::<std::net::Ipv6Addr>().is_ok()),
        None => host.parse::<std::net::Ipv4Addr>().is_ok() || is_dns_name(host),
    };
    if port_ok && host_ok {
        Ok(())
    } else {
        Err(SettingsError::StunServer)
    }
}

fn is_dns_name(host: &str) -> bool {
    !host.is_empty()
        && host.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn network() -> SideSettings {
        SideSettings::with_stun_servers(vec!["stun.example.org:3478".to_owned()])
    }

    #[test]
    fn defaults_are_valid() {
        assert_eq!(InviteSettings::new(network()).validate(), Ok(()));
        assert_eq!(AcceptSettings::new(network()).validate(), Ok(()));
        let local_only = SideSettings::with_stun_servers(Vec::new());
        assert_eq!(InviteSettings::new(local_only).validate(), Ok(()));
    }

    #[test]
    fn lifetimes_are_bounded_not_clamped() {
        let mut invite = InviteSettings::new(network());
        invite.lifetime = MAX_INVITE_LIFETIME;
        assert_eq!(invite.validate(), Ok(()));
        invite.lifetime = MAX_INVITE_LIFETIME + Duration::from_secs(1);
        assert_eq!(invite.validate(), Err(SettingsError::Lifetime));
        invite.lifetime = Duration::from_secs(59);
        assert_eq!(invite.validate(), Err(SettingsError::Lifetime));

        let mut answer = AcceptSettings::new(network());
        answer.lifetime = MAX_ANSWER_LIFETIME;
        assert_eq!(answer.validate(), Ok(()));
        answer.lifetime = MAX_ANSWER_LIFETIME + Duration::from_secs(1);
        assert_eq!(answer.validate(), Err(SettingsError::Lifetime));
    }

    #[test]
    fn gathering_timeout_is_bounded() {
        let mut net = network();
        net.gathering_timeout = Duration::from_millis(499);
        assert_eq!(
            InviteSettings::new(net.clone()).validate(),
            Err(SettingsError::GatheringTimeout)
        );
        net.gathering_timeout = MAX_GATHERING_TIMEOUT + Duration::from_millis(1);
        assert_eq!(
            InviteSettings::new(net).validate(),
            Err(SettingsError::GatheringTimeout)
        );
    }

    #[test]
    fn stun_entries_are_checked() {
        for good in [
            "stun.l.example.com:19302",
            "stun:1.2.3.4:3478",
            "[2001:db8::1]:3478",
            "stun:[::1]:1",
        ] {
            assert_eq!(validate_stun_server(good), Ok(()), "{good}");
        }
        for bad in [
            "",
            "stun.example.org",
            "stun.example.org:",
            "stun.example.org:0",
            "stun.example.org:70000",
            ":3478",
            "turn:relay:3478:x",
            "host name:3478",
            "[]:3478",
            "[::1:3478",
            "stun.example.org:+1",
            "a..b:1",
            "-x:1",
            "x-:1",
            "[1.2.3.4]:1",
            "[:::]:1",
            "stun.example.org:01",
        ] {
            assert_eq!(
                validate_stun_server(bad),
                Err(SettingsError::StunServer),
                "{bad}"
            );
        }
        let long = format!("{}:3478", "a".repeat(MAX_STUN_SERVER_LEN));
        assert_eq!(validate_stun_server(&long), Err(SettingsError::StunServer));
    }

    #[test]
    fn a_relay_must_be_turn_over_udp_with_credentials_and_never_prints_them() {
        let relay = |url: &str, user: &str, pw: &str| {
            let mut net = SideSettings::with_stun_servers(Vec::new());
            net.relay = Some(RelaySettings::new(url, user, RelaySecret::new(pw)));
            InviteSettings::new(net).validate()
        };
        assert_eq!(relay("turn:relay.example.org", "u", "p"), Ok(()));
        assert_eq!(
            relay("turn:203.0.113.5:3479?transport=udp", "u", "p"),
            Ok(())
        );
        for bad in [
            "turns:relay.example.org",
            "turn:relay.example.org?transport=tcp",
            "stun:x:1",
            "turn:",
            "turn:[2001:db8::1]:3478",
        ] {
            assert_eq!(relay(bad, "u", "p"), Err(SettingsError::Relay), "{bad}");
        }
        assert_eq!(
            relay("turn:r.example:1", "", "p"),
            Err(SettingsError::Relay)
        );
        assert_eq!(
            relay("turn:r.example:1", "u", ""),
            Err(SettingsError::Relay)
        );
        let r = RelaySettings::new("turn:r.example", "alice", RelaySecret::new("hunter2"));
        assert_eq!(r.host_port().as_deref(), Some("r.example:3478"));
        let text = format!("{r:?}");
        assert!(
            !text.contains("hunter2") && !text.contains("alice"),
            "{text}"
        );
    }

    #[test]
    fn the_stun_list_is_bounded() {
        let net =
            SideSettings::with_stun_servers(vec!["a.example:1".to_owned(); MAX_STUN_SERVERS + 1]);
        assert_eq!(
            InviteSettings::new(net).validate(),
            Err(SettingsError::TooManyStunServers)
        );
    }
}
