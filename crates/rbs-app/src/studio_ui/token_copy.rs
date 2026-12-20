//! Copying an access token again (ADR-0235): the readable copy of a token made in
//! Settings lives in the credential store, never in `remote-control.toml`. It is
//! written when the token is made, read only when the user presses the row's copy
//! button, removed on revoke and written back on Undo.

use super::*;
use rbs_ui::text::Message as Msg;

/// `message` in the window's words.
fn t(message: &Msg) -> String {
    rbs_app::host_text::text(message)
}
use rbs_api::{Token, TokenEntry, TokenHash, TokenKind};
use rbs_app::stream_key::{KeyStore, MemoryKeyStore};
use rbs_transport::Secret;

/// What the Settings > Remote control page keeps for copying tokens.
pub(super) struct TokenCopy {
    /// Where the readable copies are kept (this copy's own service, ADR-0230).
    keys: Arc<dyn KeyStore>,
    /// The token revoked last, held for the undo window only.
    revoked: Option<Secret>,
    /// The token to put on the clipboard: set by `copy_token`, cleared by `copy_done`.
    text: String,
    /// Bumped with each copy, so the page copies again for the same token.
    serial: i32,
}

impl Default for TokenCopy {
    fn default() -> Self {
        Self {
            // Memory only: no copy button until the app gives it the system store.
            keys: Arc::new(MemoryKeyStore::new()),
            revoked: None,
            text: String::new(),
            serial: 0,
        }
    }
}

/// The credential store account of the token with `hash`: its first 16 hex digits, so a
/// reused or revoked name never meets another token's entry.
fn account(hash: &TokenHash) -> String {
    format!("access-token/{}", &hash.to_hex()[..16])
}

impl StudioUi {
    /// Where token copies are kept; the system store when there is one.
    pub fn set_token_keys(&mut self, keys: Arc<dyn KeyStore>) {
        self.token_copy.keys = keys;
        self.refresh_tokens();
    }

    /// The row of `entry` offers "Copy": a user token, in a store that lasts.
    pub(super) fn token_copyable(&self, entry: &TokenEntry) -> bool {
        entry.kind == TokenKind::User && self.token_copy.keys.persistent()
    }

    /// Keeps a copy of a token just made. `Err`: why it cannot be copied again later.
    pub(super) fn token_keep(&self, token: &Token) -> Result<(), (String, String)> {
        let keys = &self.token_copy.keys;
        if !keys.persistent() {
            return Ok(());
        }
        keys.write(&account(&token.hash()), &Secret::new(token.expose()))
            .map_err(|e| {
                (
                    rbs_app::stream_key::shown_place(keys.place()),
                    e.to_string(),
                )
            })
    }

    /// Removes the kept copy of the token with `hash`.
    pub(super) fn token_forget(&self, hash: &TokenHash) {
        if let Err(e) = self.token_copy.keys.remove(&account(hash)) {
            rbs_core::warn!(Area::Remote, "a token copy was not removed: {e}");
        }
    }

    /// A token was revoked: its copy goes now and is held in memory for Undo.
    pub(super) fn token_revoked(&mut self, entry: &TokenEntry) {
        let keys = &self.token_copy.keys;
        self.token_copy.revoked = keys.read(&account(&entry.hash)).ok().flatten();
        self.token_forget(&entry.hash);
    }

    /// Undo of a revoke: the copy is written back; without it the row has no button.
    pub(super) fn token_restored(&mut self, hash: &TokenHash) {
        let Some(secret) = self.token_copy.revoked.take() else {
            return;
        };
        let keys = &self.token_copy.keys;
        if let Err(e) = keys.write(&account(hash), &secret) {
            self.remote_note = t(&Msg::app_sn_token_back_not_kept(e.to_string()));
        }
    }

    /// The undo window is over: the held token text goes.
    pub(super) fn token_undo_over(&mut self) {
        self.token_copy.revoked = None;
    }

    /// The row's copy button: reads the kept copy and hands it to the page, which puts it
    /// on the clipboard (only Slint reaches the clipboard) and then calls `copy_done`.
    pub fn copy_token(&mut self, i: i32) {
        let Some(entry) = usize::try_from(i)
            .ok()
            .and_then(|i| self.remote.tokens.get(i))
            .cloned()
        else {
            return;
        };
        match self.token_copy.keys.read(&account(&entry.hash)) {
            Ok(Some(secret)) => {
                self.token_copy.text = secret.expose().to_owned();
                self.token_copy.serial += 1;
                self.remote_note = t(&Msg::app_sn_token_on_clipboard(entry.name.as_str()));
            }
            Ok(None) => {
                self.remote_note = t(&Msg::app_sn_token_not_copyable(entry.name.as_str()));
            }
            Err(e) => {
                self.remote_note = t(&Msg::app_sn_token_unreadable(
                    entry.name.as_str(),
                    e.to_string(),
                ));
            }
        }
    }

    /// The page has copied: the token text no longer waits there.
    pub fn copy_done(&mut self) {
        self.token_copy.text.clear();
    }

    /// The token properties of the page: a token just made, the one revoked last, and
    /// the one to copy.
    pub(super) fn push_token_props(&self, g: &Globals<'_>) {
        let (name, token) = self
            .new_token
            .as_ref()
            .map(|(n, t)| (n.as_str(), t.expose()))
            .unwrap_or_default();
        g.set_rc_new_token(token.into());
        g.set_rc_new_token_name(name.into());
        g.set_rc_note(self.remote_note.as_str().into());
        let revoked = self.revoked.as_ref().map(|(_, e)| e.name.as_str());
        g.set_rc_revoked(revoked.unwrap_or_default().into());
        g.set_rc_copy_text(self.token_copy.text.as_str().into());
        g.set_rc_copy_serial(self.token_copy.serial);
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::ui;
    use super::*;
    use rbs_app::stream_key::KeyStoreError;

    /// A store that lasts, as the system's does; can be made to fail writes.
    #[derive(Debug, Default)]
    struct Lasting {
        inner: MemoryKeyStore,
        fail_writes: std::sync::atomic::AtomicBool,
    }
    impl KeyStore for Lasting {
        fn place(&self) -> &'static str {
            "the test store"
        }
        fn persistent(&self) -> bool {
            true
        }
        fn read(&self, a: &str) -> Result<Option<Secret>, KeyStoreError> {
            self.inner.read(a)
        }
        fn write(&self, a: &str, k: &Secret) -> Result<(), KeyStoreError> {
            if self.fail_writes.load(std::sync::atomic::Ordering::SeqCst) {
                return Err(KeyStoreError::Os("refused".into()));
            }
            self.inner.write(a, k)
        }
        fn remove(&self, a: &str) -> Result<(), KeyStoreError> {
            self.inner.remove(a)
        }
    }

    fn with_store(name: &str) -> (StudioUi, Arc<Lasting>) {
        let (mut ui, _d) = ui(name);
        let store = Arc::new(Lasting::default());
        ui.set_token_keys(store.clone());
        (ui, store)
    }

    fn made(ui: &mut StudioUi, name: &str) -> String {
        ui.create_token(name, 0);
        ui.new_token.as_ref().unwrap().1.expose().to_owned()
    }

    #[test]
    fn a_made_token_is_copied_again_from_the_store() {
        let (mut ui, _store) = with_store("tc-copy");
        let text = made(&mut ui, "Deck");
        assert!(ui.token_copyable(&ui.remote.tokens[0]));
        ui.copy_token(0);
        assert_eq!(ui.token_copy.text, text);
        assert_eq!(ui.token_copy.serial, 1);
        ui.copy_done();
        assert!(ui.token_copy.text.is_empty());
    }

    #[test]
    fn nothing_is_kept_without_a_lasting_store() {
        let (mut ui, _d) = ui("tc-memory");
        made(&mut ui, "Deck");
        assert!(!ui.token_copyable(&ui.remote.tokens[0]));
    }

    #[test]
    fn a_failed_store_write_still_makes_the_token_without_a_copy() {
        let (mut ui, store) = with_store("tc-write-fails");
        store
            .fail_writes
            .store(true, std::sync::atomic::Ordering::SeqCst);
        made(&mut ui, "Deck");
        assert!(ui.remote_note.contains("could not be kept"));
        ui.copy_token(0);
        assert!(ui.token_copy.text.is_empty());
        assert!(ui.remote_note.contains("cannot be copied"));
    }

    #[test]
    fn revoke_removes_the_copy_and_undo_writes_it_back() {
        let (mut ui, _store) = with_store("tc-undo");
        let text = made(&mut ui, "Deck");
        ui.revoke_token(0);
        assert!(ui.remote.tokens.is_empty());
        ui.undo_revoke();
        ui.copy_token(0);
        assert_eq!(ui.token_copy.text, text);
    }

    #[test]
    fn a_revoke_that_is_not_undone_leaves_no_copy_and_a_reused_name_is_safe() {
        let (mut ui, store) = with_store("tc-reuse");
        let first = made(&mut ui, "Deck");
        let first_hash = ui.remote.tokens[0].hash;
        ui.revoke_token(0);
        ui.token_undo_over();
        assert!(store.read(&account(&first_hash)).unwrap().is_none());
        let second = made(&mut ui, "Deck");
        assert_ne!(first, second);
        ui.copy_token(0);
        assert_eq!(ui.token_copy.text, second);
    }

    #[test]
    fn a_token_without_a_copy_says_so() {
        let (mut ui, store) = with_store("tc-missing");
        made(&mut ui, "Deck");
        store
            .inner
            .remove(&account(&ui.remote.tokens[0].hash))
            .unwrap();
        ui.copy_token(0);
        assert!(ui.token_copy.text.is_empty());
        assert!(ui.remote_note.contains("cannot be copied"));
    }
}
