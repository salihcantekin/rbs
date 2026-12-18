//! Sentences of the permission notes.

messages! {
    /// Pt restart.
    app_pt_restart = "app-permissions.restart": " If you just allowed it, quit RBS and open it again.";
    /// Pt blocked.
    app_pt_blocked = "app-permissions.blocked": "Blocked. Allow RBS in the system's privacy settings.{restart}", restart: Detail;
    /// Pt not asked prompt.
    app_pt_not_asked_prompt = "app-permissions.not-asked-prompt": "Not asked yet. The system asks once when you press Allow.{restart}", restart: Detail;
    /// Pt not asked start allow.
    app_pt_not_asked_start_allow = "app-permissions.not-asked-start-allow": "Not asked yet. Start RBS from RBS.app to be asked, or allow {app}.{restart}", app: Name, restart: Detail;
    /// Pt not asked start.
    app_pt_not_asked_start = "app-permissions.not-asked-start": "Not asked yet. Start RBS from RBS.app to be asked.{restart}", restart: Detail;
    /// Pt not asked.
    app_pt_not_asked = "app-permissions.not-asked": "Not asked yet.{restart}", restart: Detail;
    /// Pt cannot see until.
    app_pt_cannot_see_until = "app-permissions.cannot-see-until": "RBS can't see {what} until Input monitoring is allowed.", what: Detail;
    /// Pt cannot see managed.
    app_pt_cannot_see_managed = "app-permissions.cannot-see-managed": "RBS can't see {what}: your organization manages Input monitoring.", what: Detail;
    /// Pt cannot see blocked.
    app_pt_cannot_see_blocked = "app-permissions.cannot-see-blocked": "RBS can't see {what}: Input monitoring is blocked.{restart}", what: Detail, restart: Detail;
    /// Pt what clicks.
    app_pt_what_clicks = "app-permissions.what-clicks": "clicks";
    /// Pt what keys.
    app_pt_what_keys = "app-permissions.what-keys": "keys";
    /// Pt started from.
    app_pt_started_from = "app-permissions.started-from": "RBS was started from {app}, so macOS most likely gives these permissions to {app}, not to RBS.", app: Name;
}
