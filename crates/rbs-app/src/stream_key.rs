//! The stream key in the operating system's credential store: the studio host's part
//! (`rbs_studio_host::stream_key`: the key store trait, the memory store, the account
//! names) and the system store, which stays in this composition root (ADR-0159
//! decision 2).

use std::sync::Arc;

pub use rbs_studio_host::stream_key::*;
#[cfg(any(target_os = "macos", windows))]
use rbs_transport::Secret;

/// Keychain service name for the second copy (ADR-0230 decision 6), keeping its stream
/// keys isolated from the main copy's `"RBS"` entries.
pub const SECOND_COPY_SERVICE: &str = "RBS Second Copy";

/// The system credential store, through the `keyring` crate.
#[cfg(any(target_os = "macos", windows))]
#[derive(Debug)]
pub struct SystemKeyStore {
    service: String,
}

#[cfg(any(target_os = "macos", windows))]
impl SystemKeyStore {
    /// A store using `service` as the OS credential service name.
    pub fn new(service: impl Into<String>) -> Self {
        Self {
            service: service.into(),
        }
    }

    fn entry(&self, account: &str) -> Result<keyring::Entry, KeyStoreError> {
        keyring::Entry::new(&self.service, account).map_err(|e| KeyStoreError::Os(e.to_string()))
    }
}

#[cfg(any(target_os = "macos", windows))]
impl KeyStore for SystemKeyStore {
    fn place(&self) -> &'static str {
        if cfg!(target_os = "macos") {
            "the macOS Keychain"
        } else {
            "the Windows Credential Manager"
        }
    }
    fn persistent(&self) -> bool {
        true
    }
    fn read(&self, account: &str) -> Result<Option<Secret>, KeyStoreError> {
        match self.entry(account)?.get_password() {
            Ok(k) => Ok(Some(Secret::new(k))),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(KeyStoreError::Os(e.to_string())),
        }
    }
    fn write(&self, account: &str, key: &Secret) -> Result<(), KeyStoreError> {
        self.entry(account)?
            .set_password(key.expose())
            .map_err(|e| KeyStoreError::Os(e.to_string()))
    }
    fn remove(&self, account: &str) -> Result<(), KeyStoreError> {
        match self.entry(account)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(KeyStoreError::Os(e.to_string())),
        }
    }
}

/// The system's credential store for `service`, or memory where RBS has none.
pub fn system_for(service: impl Into<String>) -> Arc<dyn KeyStore> {
    #[cfg(any(target_os = "macos", windows))]
    {
        Arc::new(SystemKeyStore::new(service))
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let _ = service;
        Arc::new(MemoryKeyStore::new())
    }
}

/// The system's credential store, or memory where RBS has none.
pub fn system() -> Arc<dyn KeyStore> {
    system_for(SERVICE)
}

/// The key store of this copy: the second copy and a custom settings folder keep their
/// own keychain service so they never read each other's keys (ADR-0230 decision 6).
pub fn for_copy(
    second_copy: bool,
    custom_config: bool,
    config: &std::path::Path,
) -> Arc<dyn KeyStore> {
    if second_copy {
        system_for(SECOND_COPY_SERVICE)
    } else if custom_config {
        system_for(format!("RBS ({})", crate::instance::folder_key(config)))
    } else {
        system()
    }
}
