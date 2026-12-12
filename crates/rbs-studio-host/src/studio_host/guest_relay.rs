//! The user's own relay server for guest pairings (ADR-0243 decision 1).
//!
//! The address and user name come from the window (Settings › Guests, kept in
//! `guest-relay.toml` by [`load`] and [`save`]); the password stays in the credential store under
//! [`RELAY_ACCOUNT`] and is read only when a pairing over the internet starts. No
//! control API method sets any of it, so a token cannot route a user's calls through a
//! relay of its choice.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

use rbs_peer::{RelaySecret, RelaySettings};

use crate::stream_key::KeyStore;

/// The credential store's account of the relay password.
pub const RELAY_ACCOUNT: &str = "guest-relay";

/// A relay's address and user name (not secret, but kept out of logs).
#[derive(Clone, PartialEq, Eq)]
pub struct RelayAddress {
    /// `turn:host:port`.
    pub url: String,
    /// The user name.
    pub user: String,
}

impl std::fmt::Debug for RelayAddress {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RelayAddress(<set>)")
    }
}

/// The relay the window set, shared between the window and every studio host it
/// starts. Empty: no relay.
#[derive(Clone, Default, Debug)]
pub struct GuestRelay(Arc<Mutex<Option<RelayAddress>>>);

impl GuestRelay {
    /// Sets or clears the relay for pairings started from now on.
    pub fn set(&self, relay: Option<RelayAddress>) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = relay;
    }

    /// The relay set, if any.
    pub fn get(&self) -> Option<RelayAddress> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// The relay with its password from `keys`, for a pairing that starts now; `None`
    /// when no relay is set or no password is saved.
    pub fn settings(&self, keys: &dyn KeyStore) -> Option<RelaySettings> {
        let address = self.get()?;
        let password = keys.read(RELAY_ACCOUNT).ok()??;
        Some(RelaySettings::new(
            address.url,
            address.user,
            RelaySecret::new(password.expose()),
        ))
    }
}

const FORMAT: u32 = 1;

/// `guest-relay.toml`: the address and user name, never the password.
#[derive(Serialize, Deserialize)]
struct RelayFile {
    format_version: u32,
    url: String,
    user: String,
}

fn file(config: &Path) -> PathBuf {
    config.join("guest-relay.toml")
}

/// The saved relay, if any. A file that cannot be read or has a newer format gives no
/// relay and the reason (the file is left as it is).
pub fn load(config: &Path) -> (Option<RelayAddress>, Option<String>) {
    let path = file(config);
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return (None, None),
        Err(e) => return (None, Some(format!("{}: {e}", path.display()))),
    };
    match toml::from_str::<RelayFile>(&text) {
        Ok(f) if f.format_version != FORMAT => (
            None,
            Some(format!(
                "{}: format version {} is not supported",
                path.display(),
                f.format_version
            )),
        ),
        Ok(f) => (
            Some(RelayAddress {
                url: f.url,
                user: f.user,
            }),
            None,
        ),
        Err(e) => (None, Some(format!("{}: {e}", path.display()))),
    }
}

/// Writes the relay (replacing the file in one step), or removes the file for `None`.
pub fn save(config: &Path, relay: Option<&RelayAddress>) -> std::io::Result<()> {
    let path = file(config);
    let Some(relay) = relay else {
        return match std::fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    };
    std::fs::create_dir_all(config)?;
    let text = toml::to_string(&RelayFile {
        format_version: FORMAT,
        url: relay.url.clone(),
        user: relay.user.clone(),
    })
    .map_err(std::io::Error::other)?;
    let tmp = path.with_extension("toml.tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, &path)
}

/// Whether the window's values make a relay a pairing can use (ADR-0243 decision 1:
/// `turn:` over UDP, IPv4 or a host name, user name and password of 1 to 256 bytes).
pub fn relay_is_valid(url: &str, user: &str, password: &str) -> bool {
    RelaySettings::new(url.trim(), user, RelaySecret::new(password))
        .validate()
        .is_ok()
}

/// The relay and the key store it reads its password from, as the guest shares and
/// sources hold them.
#[derive(Clone)]
pub struct RelaySource {
    /// The relay set by the window.
    pub relay: GuestRelay,
    /// The credential store.
    pub keys: Arc<dyn KeyStore>,
}

impl std::fmt::Debug for RelaySource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RelaySource").finish_non_exhaustive()
    }
}

impl RelaySource {
    /// The window's relay and the credential store.
    pub fn new(relay: &GuestRelay, keys: &Arc<dyn KeyStore>) -> Self {
        Self {
            relay: relay.clone(),
            keys: Arc::clone(keys),
        }
    }

    /// The relay settings for a new pairing; never for a local-only one.
    pub fn for_pairing(source: Option<&Self>, local_only: bool) -> Option<RelaySettings> {
        if local_only {
            return None;
        }
        let s = source?;
        s.relay.settings(s.keys.as_ref())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stream_key::MemoryKeyStore;
    use rbs_transport::Secret;

    #[test]
    fn a_relay_needs_its_password_and_never_serves_a_local_only_pairing() {
        let keys: Arc<dyn KeyStore> = Arc::new(MemoryKeyStore::new());
        let source = RelaySource {
            relay: GuestRelay::default(),
            keys: Arc::clone(&keys),
        };
        assert!(RelaySource::for_pairing(Some(&source), false).is_none());
        source.relay.set(Some(RelayAddress {
            url: "turn:relay.example.org".into(),
            user: "alice".into(),
        }));
        assert!(
            RelaySource::for_pairing(Some(&source), false).is_none(),
            "no password"
        );
        keys.write(RELAY_ACCOUNT, &Secret::new("pw")).unwrap();
        let got = RelaySource::for_pairing(Some(&source), false).unwrap();
        assert_eq!(got.user, "alice");
        assert_eq!(got.password.expose(), "pw");
        assert!(RelaySource::for_pairing(Some(&source), true).is_none());
        assert!(!format!("{:?}", source.relay).contains("alice"));
    }

    #[test]
    fn the_file_keeps_address_and_user_and_never_a_password() {
        let d = std::env::temp_dir().join(format!("rbs-guest-relay-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        assert_eq!(load(&d), (None, None));
        let r = RelayAddress {
            url: "turn:relay.example.org".into(),
            user: "alice".into(),
        };
        save(&d, Some(&r)).unwrap();
        assert_eq!(load(&d), (Some(r), None));
        let text = std::fs::read_to_string(file(&d)).unwrap();
        assert!(!text.contains("password"));
        std::fs::write(file(&d), "format_version = 2\nurl = \"x\"\nuser = \"y\"\n").unwrap();
        assert!(load(&d).0.is_none() && load(&d).1.is_some());
        save(&d, None).unwrap();
        save(&d, None).unwrap();
        assert_eq!(load(&d), (None, None));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn only_a_turn_url_over_udp_with_credentials_is_valid() {
        assert!(relay_is_valid(
            " turn:relay.example.org:3478 ",
            "alice",
            "pw"
        ));
        assert!(relay_is_valid("turn:192.0.2.7", "alice", "pw"));
        for (url, user, pw) in [
            ("turns:relay.example.org", "alice", "pw"),
            ("turn:relay.example.org?transport=tcp", "alice", "pw"),
            ("turn:[2001:db8::1]:3478", "alice", "pw"),
            ("relay.example.org", "alice", "pw"),
            ("turn:relay.example.org", "", "pw"),
            ("turn:relay.example.org", "alice", ""),
        ] {
            assert!(!relay_is_valid(url, user, pw), "{url} {user}");
        }
    }
}
