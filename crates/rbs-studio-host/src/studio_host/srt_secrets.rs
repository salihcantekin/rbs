//! The secrets of SRT sources (ADR-0275 decision 5, spec `srt-source.md` "Secrets"):
//! a passphrase and a stream id per source, kept in the credential store
//! ([`KeyStore`], the stream key's) under `srt-source/<secret_ref>/passphrase` and
//! `srt-source/<secret_ref>/stream-id`, never in the settings. The settings keep only
//! the markers (`has_passphrase`, `has_stream_id`) and the random, not secret,
//! `secret_ref`.
//!
//! - `source.set_settings` hands a value to the store and stores the marker; `null` or
//!   `""` removes the entry and the marker. A pasted `url` is parsed and dropped.
//! - When a source becomes Active its secrets are read on a thread of its own (a read
//!   may show an OS prompt), registered with `rbs_crash::add_secret`, and handed to its
//!   worker. Until then it shows *Connecting*; a marker without a value gives
//!   `srt_passphrase_needed`.
//! - A copy of a source gets a new `secret_ref` and copies of the entries.
//! - Secret edits are not undoable: the history keeps the markers only.
//!
//! The record's `secret_keys` names the keys, so nothing here matches on a type.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Weak};

use rbs_scene::model::{SettingValue, Settings, SourceId};
use rbs_sources::srt::{SrtControl, SrtSecrets, SrtUrl, StartTicket};
use rbs_sources::types::keys;
use rbs_transport::Secret;
use rbs_ui::text::Message;

use crate::stream_key::{KeyStore, KeyStoreError};

use super::Refusal;

/// The account prefix of SRT source secrets.
const PREFIX: &str = "srt-source";

/// The credential store account of secret `key` (`passphrase` or `stream_id`) of the
/// source whose handle is `secret_ref`; `None` for another key or a handle that is not
/// 32 lowercase hex digits.
pub fn account(secret_ref: &str, key: &str) -> Option<String> {
    if !rbs_sources::srt::settings::is_secret_ref(secret_ref) {
        return None;
    }
    let leaf = match key {
        keys::PASSPHRASE => "passphrase",
        keys::STREAM_ID => "stream-id",
        _ => return None,
    };
    Some(format!("{PREFIX}/{secret_ref}/{leaf}"))
}

/// The saved value of secret `key` of the source with handle `secret_ref`, for the
/// window's reveal action (read only when pressed, off the UI thread: a read may show
/// an OS prompt). `Ok(None)` when nothing is saved on this computer. Never log it.
pub fn reveal(
    store: &dyn KeyStore,
    secret_ref: &str,
    key: &str,
) -> Result<Option<Secret>, KeyStoreError> {
    let value = match account(secret_ref, key) {
        Some(account) => store.read(&account)?,
        None => None,
    };
    // The window shows it: a crash report from now on redacts it.
    if let Some(v) = &value {
        rbs_crash::add_secret(v.expose());
    }
    Ok(value)
}

/// The source's `secret_ref`, when it has a valid one.
pub fn secret_ref_of(settings: &Settings) -> Option<&str> {
    match settings.get(keys::SECRET_REF) {
        Some(SettingValue::Text(t)) if rbs_sources::srt::settings::is_secret_ref(t) => Some(t),
        _ => None,
    }
}

fn marked(settings: &Settings, key: &str) -> bool {
    rbs_sources::secret_marker(key)
        .is_some_and(|m| settings.get(m) == Some(&SettingValue::Bool(true)))
}

/// A secret the store had nothing for (or refused) while its marker is set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SecretMissing;

/// Reads the secrets `secret_keys` names that `settings` marks saved. Each value read
/// is registered with `rbs_crash::add_secret`. A marked secret the store has nothing
/// for, or refuses, is [`SecretMissing`].
pub fn read_secrets(
    store: &dyn KeyStore,
    secret_keys: &[&str],
    settings: &Settings,
) -> Result<SrtSecrets, SecretMissing> {
    let mut secrets = SrtSecrets::default();
    for key in secret_keys.iter().copied().filter(|k| marked(settings, k)) {
        let account = secret_ref_of(settings)
            .and_then(|r| account(r, key))
            .ok_or(SecretMissing)?;
        let value = match store.read(&account) {
            Ok(Some(v)) if !v.expose().is_empty() => v,
            _ => return Err(SecretMissing),
        };
        rbs_crash::add_secret(value.expose());
        match key {
            keys::PASSPHRASE => secrets.passphrase = Some(value),
            keys::STREAM_ID => secrets.stream_id = Some(value),
            _ => {}
        }
    }
    Ok(secrets)
}

/// What a settings patch asks of a source's secrets.
#[derive(Default)]
pub(super) struct SecretPatch {
    /// The patch without secret values, markers, `secret_ref` and `url`.
    pub rest: BTreeMap<String, serde_json::Value>,
    /// Per secret key: `Some` saves the value, `None` removes the entry.
    pub secrets: Vec<(&'static str, Option<String>)>,
    /// A pasted `srt://` URL, parsed (its secrets are in `secrets`).
    pub url: Option<SrtUrl>,
}

impl std::fmt::Debug for SecretPatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Rule 20: no value.
        f.debug_struct("SecretPatch")
            .field("rest", &self.rest.keys().collect::<Vec<_>>())
            .field(
                "secrets",
                &self
                    .secrets
                    .iter()
                    .map(|(k, v)| (*k, v.is_some()))
                    .collect::<Vec<_>>(),
            )
            .field("url", &self.url.is_some())
            .finish()
    }
}

/// The key `url`: a pasted `srt://` address (never stored).
pub const URL_KEY: &str = "url";

/// Splits a `source.set_settings` patch of a type with secret keys. Markers and
/// `secret_ref` are the host's to write, so a client's are ignored (a client sending
/// back what `source.get_settings` gave passes). A secret value must be text or null.
pub(super) fn split_patch(
    patch: &BTreeMap<String, serde_json::Value>,
    secret_keys: &'static [&'static str],
) -> Result<SecretPatch, Refusal> {
    let mut out = SecretPatch::default();
    for (key, value) in patch {
        if key == URL_KEY {
            let Some(text) = value.as_str() else {
                return Err(invalid(URL_KEY, "an srt:// address"));
            };
            let url = rbs_sources::srt::parse_srt_url(text)
                .map_err(|e| invalid(e.key(), "valid in the srt:// address"))?;
            out.url = Some(url);
            continue;
        }
        if key == keys::SECRET_REF || rbs_sources::is_secret_marker(key) {
            continue;
        }
        if let Some(k) = secret_keys.iter().copied().find(|k| *k == key) {
            let v = match value {
                serde_json::Value::Null => None,
                serde_json::Value::String(t) if t.is_empty() => None,
                serde_json::Value::String(t) => Some(t.clone()),
                _ => return Err(invalid(k, "text or null")),
            };
            out.secrets.push((k, v));
            continue;
        }
        out.rest.insert(key.clone(), value.clone());
    }
    // The URL's secrets, unless the patch names the key itself.
    if let Some(url) = &out.url {
        for (k, v) in [
            (keys::PASSPHRASE, &url.passphrase),
            (keys::STREAM_ID, &url.stream_id),
        ] {
            if let Some(v) = v
                && secret_keys.contains(&k)
                && !out.secrets.iter().any(|(s, _)| *s == k)
            {
                out.secrets.push((k, Some(v.clone())));
            }
        }
    }
    Ok(out)
}

fn invalid(key: &'static str, expected: &'static str) -> Refusal {
    Refusal::Invalid(Message::source_error_invalid_setting(key, expected))
}

/// Writes the patch's secrets to `store` and the markers into `settings` (a new
/// `secret_ref` first when the source has none). Called after the settings passed
/// their checks. True when any secret changed.
pub(super) fn store_secrets(
    store: &dyn KeyStore,
    settings: &mut Settings,
    secrets: &[(&'static str, Option<String>)],
) -> Result<bool, Refusal> {
    if secrets.is_empty() {
        return Ok(false);
    }
    if secret_ref_of(settings).is_none() {
        settings.insert(keys::SECRET_REF.to_owned(), SettingValue::Text(new_ref()?));
    }
    let secret_ref = secret_ref_of(settings).unwrap_or_default().to_owned();
    for (key, value) in secrets {
        let Some(account) = account(&secret_ref, key) else {
            continue;
        };
        let failed =
            |e: KeyStoreError| Refusal::Failed(Message::app_g_password_not_saved(e.to_string()));
        match value {
            Some(v) => {
                // Registered before anything could log it (rbs-crash). The value it
                // replaces is not unregistered: knowing it would take a store read on
                // the control thread (an OS prompt); the redaction list drops its
                // oldest entries by itself.
                rbs_crash::add_secret(v);
                store
                    .write(&account, &Secret::new(v.clone()))
                    .map_err(failed)?
            }
            None => store.remove(&account).map_err(failed)?,
        }
        if let Some(marker) = rbs_sources::secret_marker(key) {
            if value.is_some() {
                settings.insert(marker.to_owned(), SettingValue::Bool(true));
            } else {
                settings.remove(marker);
            }
        }
    }
    Ok(true)
}

/// A new random `secret_ref`: 32 lowercase hex digits (128 bits).
pub(super) fn new_ref() -> Result<String, Refusal> {
    crate::browser_profiles::new_id().map_err(|e| Refusal::Failed(e.message()))
}

/// Gives a copied source's settings a new `secret_ref` and copies the entries of the
/// old one to it. A refused read leaves that secret out (its marker goes, and the copy
/// shows `srt_passphrase_needed` only if a marker stays). Nothing for settings without
/// a `secret_ref`.
pub fn rekey(
    store: &dyn KeyStore,
    secret_keys: &[&str],
    settings: &mut Settings,
) -> Result<(), Refusal> {
    let Some(old) = secret_ref_of(settings).map(str::to_owned) else {
        return Ok(());
    };
    let new = new_ref()?;
    settings.insert(keys::SECRET_REF.to_owned(), SettingValue::Text(new.clone()));
    for key in secret_keys.iter().copied().filter(|k| marked(settings, k)) {
        // A refused read or write copies nothing: the marker stays, so the copy says
        // `srt_passphrase_needed` instead of connecting without the secret.
        if let (Some(from), Some(to)) = (account(&old, key), account(&new, key))
            && let Ok(Some(v)) = store.read(&from)
        {
            let _ = store.write(&to, &v);
        }
    }
    Ok(())
}

/// Gives every source of a copied or imported collection that has a `secret_ref` a
/// new one with copies of its secrets ([`rekey`]); not an undo step. Returns how many
/// sources changed. A source whose new handle could not be made keeps its old one.
pub fn rekey_collection(
    store: &dyn KeyStore,
    collection: &mut rbs_scene::SceneCollection,
) -> usize {
    let owned: Vec<(SourceId, Settings, &'static [&'static str])> = collection
        .sources()
        .filter(|s| secret_ref_of(&s.settings).is_some())
        .filter_map(|s| {
            let keys = rbs_sources::source_type(&s.type_id)?.secret_keys;
            (!keys.is_empty()).then(|| (s.id, s.settings.clone(), keys))
        })
        .collect();
    let mut changed = 0;
    for (id, mut settings, secret_keys) in owned {
        if rekey(store, secret_keys, &mut settings).is_ok()
            && collection.set_source_settings(id, settings).is_ok()
        {
            changed += 1;
        }
    }
    changed
}

/// Removes the store entries of `secret_ref` (both keys). Errors are ignored: an entry
/// left behind is the accepted leak of the spec.
pub fn remove_entries(store: &dyn KeyStore, secret_keys: &[&str], secret_ref: &str) {
    for key in secret_keys {
        if let Some(account) = account(secret_ref, key) {
            let _ = store.remove(&account);
        }
    }
}

/// Every `secret_ref` a collection names.
pub fn refs_of(collection: &rbs_scene::SceneCollection) -> BTreeSet<String> {
    collection
        .sources()
        .filter_map(|s| secret_ref_of(&s.settings).map(str::to_owned))
        .collect()
}

/// `saver` with the store set, so a copied or imported collection gets SRT secrets
/// of its own and a deleted one's go ([`crate::user_session::CollectionSaver::set_srt_key_store`]).
pub(super) fn with_store(
    saver: Option<crate::user_session::CollectionSaver>,
    store: &Arc<dyn KeyStore>,
) -> Option<crate::user_session::CollectionSaver> {
    if let Some(s) = &saver {
        s.set_srt_key_store(Arc::clone(store));
    }
    saver
}

/// The host's store, also handed to its collection saver ([`with_store`]).
pub(super) fn share_store(config: &super::HostConfig) -> Arc<dyn KeyStore> {
    if let Some(s) = &config.autosave {
        s.set_srt_key_store(Arc::clone(&config.keys));
    }
    Arc::clone(&config.keys)
}

/// The SRT sources whose workers the host started, by the control it started.
#[derive(Default)]
pub(super) struct SrtStarts {
    started: BTreeMap<SourceId, Weak<SrtControl>>,
    /// Sources whose secrets changed: read again and restart.
    again: BTreeSet<SourceId>,
    /// The `secret_ref`s the collection named at its last save.
    saved_refs: BTreeSet<String>,
}

impl SrtStarts {
    /// The secrets of `source` changed: its worker starts again with the new ones.
    pub(super) fn read_again(&mut self, source: SourceId) {
        self.again.insert(source);
    }

    /// The handles the collection named at its last save and does not name in `now`
    /// (a source deleted); `now` is remembered for the next save.
    pub(super) fn left(&mut self, now: BTreeSet<String>) -> BTreeSet<String> {
        let left = self.saved_refs.difference(&now).cloned().collect();
        self.saved_refs = now;
        left
    }

    /// Starts every SRT source instance not started yet (or whose secrets changed) on
    /// a thread of its own that reads the secrets first; forgets the ones gone.
    pub(super) fn start_new<'a>(
        &mut self,
        controls: impl Iterator<Item = (SourceId, &'a Arc<SrtControl>)>,
        settings_of: impl Fn(SourceId) -> Option<Settings>,
        store: &Arc<dyn KeyStore>,
    ) {
        let mut seen = BTreeSet::new();
        for (id, control) in controls {
            seen.insert(id);
            let known = self
                .started
                .get(&id)
                .is_some_and(|w| std::ptr::eq(w.as_ptr(), Arc::as_ptr(control)));
            if known && !self.again.remove(&id) {
                continue;
            }
            self.started.insert(id, Arc::downgrade(control));
            let Some(settings) = settings_of(id) else {
                continue;
            };
            let secret_keys = rbs_sources::srt::SRT_SECRET_KEYS;
            let store = Arc::clone(store);
            let weak = Arc::downgrade(control);
            // Drawn here, in apply order: a slower read of older secrets that finishes
            // after this one's is dropped by the control.
            let ticket = control.start_ticket();
            // Without a thread the source stays *Connecting* until its next start.
            let _ = std::thread::Builder::new()
                .name("rbs-srt-secrets".into())
                .spawn(move || start_with_secrets(&*store, secret_keys, &settings, &weak, ticket));
        }
        self.started.retain(|id, _| seen.contains(id));
        self.again.retain(|id| seen.contains(id));
    }
}

/// Reads the secrets and starts the worker, or says `srt_passphrase_needed`. Nothing
/// when the source left meanwhile, or when a newer start drew its ticket after
/// `ticket` (the control drops a stale start).
pub(super) fn start_with_secrets(
    store: &dyn KeyStore,
    secret_keys: &[&str],
    settings: &Settings,
    control: &Weak<SrtControl>,
    ticket: StartTicket,
) {
    let secrets = read_secrets(store, secret_keys, settings);
    let Some(control) = control.upgrade() else {
        return;
    };
    match secrets {
        // A failed start shows in the source's status; the session retries by itself.
        Ok(secrets) => drop(control.start_with(ticket, secrets)),
        Err(SecretMissing) => control.passphrase_needed_with(ticket),
    }
}

#[cfg(test)]
#[path = "srt_secrets_tests.rs"]
mod tests;
