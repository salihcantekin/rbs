//! The host's side of SRT sources (ADR-0275): secrets in a settings edit, the
//! listener port check, a copy's own secrets and starting the workers once their
//! secrets are read. The secrets themselves are in [`super::srt_secrets`].

use super::srt_secrets::{self, SecretPatch};
use super::*;
use rbs_sources::types::keys;
use rbs_ui::text::Message;

impl Host {
    /// Splits a settings patch of a type whose record has secret keys; `None` for
    /// every other type (nothing changes for them).
    pub(super) fn srt_split(
        type_id: &NodeTypeId,
        patch: &BTreeMap<String, serde_json::Value>,
    ) -> Result<Option<SecretPatch>, Refusal> {
        match rbs_sources::source_type(type_id).map(|t| t.secret_keys) {
            Some(secret_keys) if !secret_keys.is_empty() => {
                srt_secrets::split_patch(patch, secret_keys).map(Some)
            }
            _ => Ok(None),
        }
    }

    /// Before the settings' checks: the pasted URL's fields, and the new secret values
    /// so the type's rules check their lengths (taken out again by [`Self::srt_commit`]).
    pub(super) fn srt_prepare(settings: &mut Settings, split: &SecretPatch) {
        if let Some(url) = &split.url {
            url.apply_to(settings);
        }
        for (key, value) in &split.secrets {
            match value {
                Some(v) => settings.insert((*key).to_owned(), SettingValue::Text(v.clone())),
                None => settings.remove(*key),
            };
        }
    }

    /// After the settings' checks: the secret values leave the settings for the
    /// credential store, the markers stay; a listener whose bind endpoint changed may
    /// not overlap another listener of the collection. True when a secret changed (the
    /// running worker then starts again with it).
    pub(super) fn srt_commit(
        &mut self,
        id: SourceId,
        before: &Settings,
        settings: &mut Settings,
        split: &SecretPatch,
    ) -> Result<bool, Refusal> {
        for (key, _) in &split.secrets {
            settings.remove(*key);
        }
        self.check_listener_port(id, before, settings)?;
        let changed = srt_secrets::store_secrets(&*self.streaming.keys, settings, &split.secrets)?;
        if changed {
            self.streaming.srt_starts.read_again(id);
        }
        Ok(changed)
    }

    /// Refuses a listener whose endpoint overlaps another SRT listener of the
    /// collection (spec `srt-source.md`, "Listener ports"). Only when its mode,
    /// address or port changed, so an older overlap does not block other edits.
    fn check_listener_port(
        &self,
        id: SourceId,
        before: &Settings,
        settings: &Settings,
    ) -> Result<(), Refusal> {
        let Some((address, port)) = rbs_sources::srt::listen_endpoint(settings) else {
            return Ok(());
        };
        if rbs_sources::srt::listen_endpoint(before) == Some((address.clone(), port))
            && before.get(keys::MODE) == settings.get(keys::MODE)
        {
            return Ok(());
        }
        let type_id = self.collection.source(id).map(|s| s.type_id.clone());
        let first = self
            .collection
            .sources()
            .filter(|s| s.id != id && Some(&s.type_id) == type_id.as_ref())
            .find(|s| {
                rbs_sources::srt::listen_endpoint(&s.settings).is_some_and(|(a, p)| {
                    rbs_sources::srt::listeners_overlap(&address, port, &a, p)
                })
            });
        match first {
            Some(_) => Err(port_taken()),
            None => Ok(()),
        }
    }

    /// True when `type_id` names the sound file source type (`source.add` by
    /// `type_id`, ADR-0277 decision 2).
    pub(super) fn is_audio_file_type(type_id: Option<&str>) -> bool {
        type_id == Some(rbs_sources::types::AUDIO_FILE_SOURCE)
    }

    /// True when `type_id` names the SRT source type (`source.add` by `type_id`).
    pub(super) fn is_srt_type(type_id: Option<&str>) -> bool {
        type_id.is_some_and(|t| {
            SourceKind::of(&NodeTypeId::new(t.to_owned())) == Some(SourceKind::Srt)
        })
    }

    /// Adds an SRT source to the scene being edited (`source.add` by `type_id`), with
    /// the fields of a pasted `url` (parsed and dropped; its secrets go to the store),
    /// otherwise the defaults (a listener on every interface, port 9000). One undo
    /// step; the secrets are not part of it.
    pub(super) fn add_srt_source(
        &mut self,
        url: Option<&str>,
        name: Option<&str>,
    ) -> Result<SourceId, Refusal> {
        let kind = SourceKind::Srt;
        let canvas = self
            .collection
            .canvas(self.canvas)
            .ok_or_else(|| Refusal::NotFound(Message::source_canvas_gone()))?;
        let (w, h) = (canvas.size.width, canvas.size.height);
        let mut patch = BTreeMap::new();
        if let Some(url) = url.filter(|u| !u.trim().is_empty()) {
            patch.insert(
                srt_secrets::URL_KEY.to_owned(),
                serde_json::Value::from(url),
            );
        }
        let split: SecretPatch = Self::srt_split(&kind.type_id(), &patch)?.unwrap_or_default();
        let mut settings = Settings::new();
        Self::srt_prepare(&mut settings, &split);
        rbs_sources::validate_settings(&kind.type_id(), &settings)
            .map_err(|e| Refusal::Invalid(crate::error_text::source_error(&e)))?;
        for (key, _) in &split.secrets {
            settings.remove(*key);
        }
        self.check_new_listener(&settings)?;
        srt_secrets::store_secrets(&*self.streaming.keys, &mut settings, &split.secrets)?;
        let secret_ref = srt_secrets::secret_ref_of(&settings).map(str::to_owned);
        let base = name
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| kind.label());
        let added = self.add_still(base, kind, settings, Layout::fit(w, h, w, h), None);
        if added.is_err()
            && let Some(r) = secret_ref
        {
            srt_secrets::remove_entries(
                &*self.streaming.keys,
                rbs_sources::srt::SRT_SECRET_KEYS,
                &r,
            );
        }
        added
    }

    /// [`Self::check_listener_port`] for a source not in the collection yet.
    fn check_new_listener(&self, settings: &Settings) -> Result<(), Refusal> {
        let Some((address, port)) = rbs_sources::srt::listen_endpoint(settings) else {
            return Ok(());
        };
        let srt = SourceKind::Srt.type_id();
        let taken = self.collection.sources().any(|s| {
            s.type_id == srt
                && rbs_sources::srt::listen_endpoint(&s.settings).is_some_and(|(a, p)| {
                    rbs_sources::srt::listeners_overlap(&address, port, &a, p)
                })
        });
        if taken {
            return Err(port_taken());
        }
        Ok(())
    }

    /// After a save: the secrets of SRT sources that left the collection are removed
    /// on the writer thread, after the save, once no saved collection names their
    /// handle (spec `srt-source.md`, "Life cycle"). Nothing while no SRT source ever
    /// had secrets.
    pub(super) fn forget_left_srt_secrets(&mut self) {
        let now = srt_secrets::refs_of(&self.collection);
        let left = self.streaming.srt_starts.left(now);
        if let (false, Some(saver)) = (left.is_empty(), &self.autosave) {
            saver.forget_srt_secrets(left, Arc::clone(&self.streaming.keys));
        }
    }

    /// Starts the SRT sources whose instances are new, or whose secrets changed, once
    /// their secrets are read on a thread of their own. Engine start never waits.
    pub(super) fn start_srt_sources(&mut self) {
        let collection = &self.collection;
        self.streaming.srt_starts.start_new(
            self.studio.srt_controls(),
            |id| collection.source(id).map(|s| s.settings.clone()),
            &self.streaming.keys,
        );
    }
}

/// Another SRT listener of the collection already listens on this endpoint.
fn port_taken() -> Refusal {
    Refusal::Conflict(Message::source_error_invalid_setting(
        keys::PORT,
        "a port no other SRT listener of this collection uses",
    ))
}

/// A copy of `source` (Duplicate source, Duplicate scene with new sources) gets its
/// own `secret_ref` and copies of the secrets (spec `srt-source.md`, "Secrets").
pub(super) fn own_secrets(
    copy: rbs_scene::SourceCopy,
    source: &rbs_scene::model::Source,
    store: &dyn crate::stream_key::KeyStore,
) -> Result<rbs_scene::SourceCopy, Refusal> {
    let secret_keys = rbs_sources::source_type(&source.type_id).map_or(&[][..], |t| t.secret_keys);
    if secret_keys.is_empty() || srt_secrets::secret_ref_of(&source.settings).is_none() {
        return Ok(copy);
    }
    let mut settings = source.settings.clone();
    srt_secrets::rekey(store, secret_keys, &mut settings)?;
    Ok(match settings.get(keys::SECRET_REF) {
        Some(v) => copy.with_setting(keys::SECRET_REF, v.clone()),
        None => copy,
    })
}
