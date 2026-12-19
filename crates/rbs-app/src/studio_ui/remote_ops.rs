//! Remote control server, TLS network access, and API token operations.

use super::*;
use rbs_ui::text::Message as Msg;

/// `message` in the window's words.
fn t(message: &Msg) -> String {
    rbs_app::host_text::text(message)
}

impl StudioUi {
    /// Starts or stops the control API server to match the settings: the API thread
    /// while remote control is on or AI tools are started and the studio's control
    /// thread runs, nothing at all otherwise; the WebSocket transport only while remote
    /// control is on (ADR-0134 decision 2). A server whose WebSocket transport stopped
    /// (`restart_remote`) gets only that transport again: its IPC sessions stay.
    pub fn sync_remote(&mut self) {
        let host = self.host.is_some();
        if self.ai_started && !host {
            // AI tools stop with the studio; they start again with it while "Start
            // when RBS opens" is on.
            self.ai_stopped_by(&rbs_ui::text::show(
                &rbs_ui::text::Message::app_w_ai_stopped_with_studio(),
            ));
        }
        let want_ws = self.remote.enabled && host;
        let want_api = want_ws || (self.ai_started && host);
        if !want_api {
            self.stop_remote();
            self.remote_failure = None;
            return;
        }
        if self.remote_server.is_none() {
            self.reload_tokens();
            if !self.start_api() {
                return;
            }
        }
        self.push_slot();
        if !want_ws {
            if let Some(server) = self.remote_server.as_mut()
                && server.serves_ws()
            {
                server.stop_ws();
                rbs_core::info!(Area::Remote, "off; AI tools keep running");
            }
            self.remote_failure = None;
            return;
        }
        if self
            .remote_server
            .as_ref()
            .is_some_and(RemoteServer::serves_ws)
        {
            return;
        }
        // The settings may change on the way (a renewed certificate).
        let network = self.prepare_network();
        let Some(server) = self.remote_server.as_mut() else {
            return;
        };
        let started = match network {
            Some(n) => server.start_ws_network(self.remote.port, n),
            None => server.start_ws_loopback(self.remote.port),
        };
        match started {
            Ok(()) => {
                rbs_core::info!(Area::Remote, "on at {}", self.remote.address());
                self.remote_failure = None;
            }
            Err(e) => {
                rbs_core::error!(Area::Remote, "did not start: {e}");
                let mut why = e.to_string();
                if let Some(first) = why.get(..1) {
                    why.replace_range(..1, &first.to_uppercase());
                }
                self.remote_failure = Some(why);
                // Nothing else needs the API thread: nothing keeps running.
                if !self.ai_started {
                    self.stop_remote();
                }
            }
        }
    }

    /// The token slot: both settings files' tokens with the AI tools flags, set on the
    /// running server (ADR-0134 decision 2: the one composer of slot values).
    pub(super) fn push_slot(&self) {
        self.slot_flags.set(self.ai_started, self.remote.enabled);
        if let Some(server) = &self.remote_server {
            server.set_slot(
                self.slot_flags
                    .slot(ai_settings::union_store(&self.remote, &self.ai)),
            );
        }
    }

    /// The TLS identity and settings for network access when it is on, made or renewed
    /// under the settings lock (`network_access::prepare`); `None` (the reason in
    /// `network_failure`) when off or when it cannot be used, so only apps on this
    /// computer can connect.
    fn prepare_network(&mut self) -> Option<NetworkOptions> {
        self.network = None;
        self.network_failure = None;
        if !self.remote.network {
            return None;
        }
        let lock = match remote_profile::try_lock(&self.config) {
            Ok(Some(lock)) => Some(lock),
            Ok(None) => {
                self.network_failure = Some(rbs_ui::text::show(
                    &rbs_ui::text::Message::app_w_remote_settings_busy(),
                ));
                return None;
            }
            Err(e) => {
                rbs_core::warn!(Area::Remote, "settings not locked: {e}");
                None
            }
        };
        // Under the lock: making or renewing the certificate saves the whole settings
        // file, so it must hold the tokens as saved now (`rbs-cli` may have changed them).
        self.reload_tokens();
        let prepared =
            network_access::prepare(&self.config, &mut self.remote, network_access::now());
        drop(lock);
        let host_names = network_access::host_names();
        match prepared {
            Ok(p) => {
                let note = match &p.source {
                    Source::Own(path) => Msg::app_sn_cert_own(path),
                    Source::Generated { created: true, .. } => {
                        rbs_core::info!(Area::Remote, "made a key and certificate");
                        Msg::app_sn_cert_new()
                    }
                    Source::Generated { renewed: true, .. } => {
                        rbs_core::info!(Area::Remote, "renewed the certificate; same key pin",);
                        Msg::app_sn_cert_renewed()
                    }
                    Source::Generated { .. } => Msg::app_sn_cert_made(),
                };
                let note = t(&Msg::app_sn_cert_note(note));
                self.network = Some(NetworkShown {
                    key_pin: p.identity.key_pin().to_owned(),
                    fingerprint: p.identity.fingerprint().to_owned(),
                    note,
                    host: host_names.first().cloned(),
                });
                rbs_core::info!(
                    Area::Remote,
                    "network access on, key pin {}{}",
                    p.identity.key_pin(),
                    if self.remote.remote_admin {
                        ", remote admin allowed"
                    } else {
                        ""
                    }
                );
                Some(NetworkOptions {
                    identity: p.identity,
                    host_names,
                    allow_remote_admin: self.remote.remote_admin,
                })
            }
            Err(why) => {
                rbs_core::warn!(Area::Remote, "network access not started: {why}");
                self.network_failure = Some(why);
                None
            }
        }
    }

    /// Starts the WebSocket transport again with the settings as they are now (its
    /// apps are disconnected and reconnect; IPC sessions stay, ADR-0134 decision 2).
    fn restart_remote(&mut self) {
        if let Some(server) = self.remote_server.as_mut() {
            server.stop_ws();
        }
        self.remote_failure = None;
        self.sync_remote();
    }

    /// "Allow access from other computers".
    pub fn set_network(&mut self, on: bool) {
        self.change_network(|r| {
            let changed = r.network != on;
            r.network = on;
            changed
        });
    }

    /// "Allow remote admin".
    pub fn set_remote_admin(&mut self, on: bool) {
        self.change_network(|r| {
            let changed = r.remote_admin != on;
            r.remote_admin = on;
            changed
        });
    }

    /// Uses the user's own certificate and key files.
    pub fn use_own_certificate(&mut self, cert: &str, key: &str) {
        let own = remote_profile::OwnCertificate {
            certificate: PathBuf::from(cert.trim()),
            key: PathBuf::from(key.trim()),
        };
        if let Some(why) = own.problem() {
            self.network_note = why.to_string();
            return;
        }
        if let Err(why) = network_access::check_own(&own) {
            self.network_note = t(&Msg::app_sn_files_unused(why.to_string()));
            return;
        }
        self.change_network(|r| {
            let changed = r.own_certificate.as_ref() != Some(&own);
            r.own_certificate = Some(own);
            changed
        });
    }

    /// Goes back to the key and certificate RBS made.
    pub fn use_generated_certificate(&mut self) {
        self.change_network(|r| r.own_certificate.take().is_some());
    }

    /// "New key": every client must pin the new key; apps on other computers are
    /// disconnected.
    pub fn new_key(&mut self) {
        let Ok(lock) = self.lock_remote() else {
            self.network_note = std::mem::take(&mut self.remote_note);
            return;
        };
        self.reload_tokens();
        let made = network_access::new_key(&self.config, &mut self.remote, network_access::now());
        drop(lock);
        match made {
            Ok(()) => {
                rbs_core::info!(Area::Remote, "made a new key; clients must pin it again");
                self.network_note.clear();
                self.restart_remote();
            }
            Err(why) => self.network_note = t(&Msg::app_sn_no_new_key(why.to_string())),
        }
    }

    /// Changes a network access setting under the lock, saves it, and restarts the
    /// server when `f` changed something.
    fn change_network(&mut self, f: impl FnOnce(&mut RemoteProfile) -> bool) {
        let Ok(lock) = self.lock_remote() else {
            self.network_note = std::mem::take(&mut self.remote_note);
            return;
        };
        self.network_note.clear();
        self.reload_tokens();
        if !f(&mut self.remote) {
            return;
        }
        self.save_remote();
        // The lock is released first: starting network access takes it again.
        drop(lock);
        self.restart_remote();
    }

    /// Stops the control API server, if it runs: connected apps are disconnected.
    /// Stops remote control; the caller drops the server where it may wait (ADR-0156).
    pub fn stop_remote(&mut self) -> Option<RemoteServer> {
        let server = self.remote_server.take()?;
        if let Some(h) = &self.host {
            h.detach_api();
        }
        rbs_core::info!(Area::Remote, "off");
        Some(server)
    }

    pub fn set_remote_enabled(&mut self, on: bool) {
        if self.remote.enabled == on {
            return;
        }
        let Ok(lock) = self.lock_remote() else {
            return;
        };
        self.reload_tokens();
        self.remote.enabled = on;
        self.save_remote();
        // Starting network access takes the lock again.
        drop(lock);
        self.sync_remote();
    }

    pub fn set_remote_port(&mut self, text: &str) {
        match remote_profile::parse_port(text) {
            Ok(port) => {
                self.remote_note.clear();
                self.remote_port_text = port.to_string();
                let lock = (port != self.remote.port).then(|| self.lock_remote());
                if let Some(Err(Busy)) = lock {
                    self.remote_port_text = self.remote.port.to_string();
                } else if port != self.remote.port {
                    self.reload_tokens();
                    self.remote.port = port;
                    self.save_remote();
                    // Listen on the new port: connected apps reconnect there. Starting
                    // network access takes the lock again.
                    drop(lock);
                    self.restart_remote();
                }
            }
            Err(why) => {
                self.remote_note = t(&Msg::app_sn_port_unused(text.trim(), why.to_string()));
                self.remote_port_text = self.remote.port.to_string();
            }
        }
        // The field shows the port in use, also after a refused one.
        self.remote_port_serial += 1;
    }

    pub fn create_token(&mut self, name: &str, access: i32) {
        let access = Access::ALL
            .get(access as usize)
            .copied()
            .unwrap_or(Access::Control);
        let Ok(_lock) = self.lock_remote() else {
            return;
        };
        self.reload_tokens();
        match self.remote.create_token(name, access) {
            Ok(token) => {
                self.revoked = None;
                let name = self
                    .remote
                    .tokens
                    .last()
                    .map(|t| t.name.clone())
                    .unwrap_or_default();
                // The copy first, then the hash: a file that cannot be saved leaves
                // no copy behind (ADR-0235 decision 3).
                let kept = self.token_keep(&token);
                let hash = token.hash();
                self.new_token = Some((name, token));
                self.save_remote();
                if !self.remote_note.is_empty() {
                    self.token_forget(&hash);
                } else if let Err((place, why)) = kept {
                    self.remote_note = t(&Msg::app_sn_token_made_not_kept(place, why));
                }
                self.tokens_changed();
            }
            Err(why) => self.remote_note = why.to_string(),
        }
    }

    pub fn revoke_token(&mut self, i: i32) {
        // The row the user picked, by name: the list may have changed on disk since it
        // was shown.
        let Some(name) = usize::try_from(i)
            .ok()
            .and_then(|i| self.remote.tokens.get(i))
            .map(|t| t.name.clone())
        else {
            return;
        };
        let Ok(_lock) = self.lock_remote() else {
            return;
        };
        self.reload_tokens();
        let Some(i) = self.remote.index_of(&name) else {
            return;
        };
        if let Some(entry) = self.remote.revoke(i) {
            if self
                .new_token
                .as_ref()
                .is_some_and(|(n, _)| *n == entry.name)
            {
                self.new_token = None;
            }
            self.token_revoked(&entry);
            self.revoked = Some((i, entry));
            self.save_remote();
            self.tokens_changed();
        }
    }

    /// Puts the token revoked last back: apps can connect with it again.
    pub fn undo_revoke(&mut self) {
        let Some((i, entry)) = self.revoked.take() else {
            return;
        };
        let Ok(_lock) = self.lock_remote() else {
            return;
        };
        self.reload_tokens();
        let hash = entry.hash;
        match self.remote.restore(i, entry) {
            Ok(()) => {
                self.save_remote();
                self.token_restored(&hash);
                self.tokens_changed();
            }
            Err(why) => self.remote_note = why.to_string(),
        }
    }

    /// The Settings window opened: it shows the access tokens as saved now, including
    /// changes `rbs-cli token` made while the app ran.
    pub fn settings_opened(&mut self) {
        // Under the lock, so an older list read here never replaces in the server one
        // the control thread saved meanwhile (`tokens.*` over IPC). While another
        // program holds the lock, only the list shown is updated: that program's
        // change reaches the server its own way, or with the next change made here.
        match remote_profile::try_lock(&self.config) {
            Ok(None) => self.read_tokens(false),
            Ok(Some(_lock)) => self.read_tokens(true),
            Err(_) => self.read_tokens(true),
        }
    }

    /// Holds the settings file while this window reads, changes and saves it, so a
    /// change `rbs-cli token` makes at the same time is not lost. `Ok(None)` (logged)
    /// when the lock file cannot be used; the change is still made.
    /// The window never waits for the lock: while `rbs-cli` holds it, the change is
    /// not made and the section says why (`Busy`).
    fn lock_remote(&mut self) -> Result<Option<remote_profile::SettingsLock>, Busy> {
        match remote_profile::try_lock(&self.config) {
            Ok(Some(lock)) => Ok(Some(lock)),
            Ok(None) => {
                self.remote_note = rbs_ui::text::show(
                    &rbs_ui::text::Message::app_w_another_program_rbs_cli_is_changing_the_2(),
                );
                Err(Busy)
            }
            Err(e) => {
                rbs_core::warn!(Area::Remote, "settings not locked: {e}");
                Ok(None)
            }
        }
    }

    /// Takes the access tokens as saved now: another program (`rbs-cli token`) may have
    /// added or revoked some since the file was read. Called before every change made
    /// here, so saving does not undo theirs, and a token revoked there stops working
    /// (its apps are disconnected). A file that cannot be used now is left alone and
    /// the tokens held are kept; the next change writes them back.
    pub(super) fn reload_tokens(&mut self) {
        self.read_tokens(true);
    }

    /// [`Self::reload_tokens`]; with `to_server` false only the list shown changes.
    pub(super) fn read_tokens(&mut self, to_server: bool) {
        match remote_profile::read(&self.config) {
            Ok(Some(saved)) => {
                if self.remote.take_tokens(saved) {
                    if self
                        .new_token
                        .as_ref()
                        .is_some_and(|(n, _)| self.remote.index_of(n).is_none())
                    {
                        self.new_token = None;
                    }
                    self.tokens_read(to_server);
                }
            }
            // Deleted: no tokens (the next change writes the file again).
            Ok(None) => {
                if self.remote.take_tokens(RemoteProfile::new()) {
                    self.new_token = None;
                    self.tokens_read(to_server);
                }
            }
            Err(why) => {
                rbs_core::warn!(Area::Remote, "settings not read again: {why}");
            }
        }
    }

    /// The Settings window closed: a token shown once is not shown again, and the
    /// revoke can no longer be undone there.
    pub fn settings_closed(&mut self) {
        // Recent actions are kept after Stop until Settings closes (ADR-0134 decision 7).
        if !self.ai_started {
            self.ai_forward.clear();
        }
        self.ai_note.clear();
        self.commit_server();
        self.new_token = None;
        self.revoked = None;
        self.token_undo_over();
        self.monitor_page_shown(false);
    }

    pub fn dismiss_new_token(&mut self) {
        self.new_token = None;
    }

    /// The token list changed: the server accepts the new set (apps using a removed
    /// token are disconnected) and the list shows it.
    fn tokens_read(&mut self, to_server: bool) {
        if to_server {
            self.tokens_changed();
        } else {
            self.refresh_tokens();
        }
    }

    fn tokens_changed(&mut self) {
        self.push_slot();
        self.refresh_tokens();
    }

    /// Fills the token list from the settings.
    pub fn refresh_tokens(&self) {
        let rows = self
            .remote
            .tokens
            .iter()
            .map(|t| TokenRow {
                name: t.name.as_str().into(),
                access: Access::of(t.scopes)
                    .map_or_else(
                        || Access::describe(t.scopes),
                        super::window_texts::access_label,
                    )
                    .into(),
                copy: self.token_copyable(t),
            })
            .collect();
        set_rows(&self.tokens, rows);
    }

    fn save_remote(&mut self) {
        self.remote_note = match remote_profile::save(&self.config, &self.remote) {
            Ok(()) => String::new(),
            Err(e) => t(&Msg::app_sn_remote_not_saved(e.to_string())),
        };
    }
}
