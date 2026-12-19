//! Settings › Guests › Relay server (ADR-0243 decision 1): the user's own TURN relay.
//!
//! The address and user name go to `guest-relay.toml`, the password only to the
//! credential store (account [`RELAY_ACCOUNT`]); neither field is ever logged. The
//! relay lives in one process-wide [`GuestRelay`] that every studio this window starts
//! shares, so a saved relay serves the next pairing without a restart.

use std::cell::RefCell;
use std::path::Path;
use std::sync::OnceLock;

use rbs_api::request::{GuestRelayState, GuestRelayStatus};
use rbs_app::studio_host::guest_relay::{
    self, GuestRelay, RELAY_ACCOUNT, RelayAddress, relay_is_valid,
};
use rbs_core::log::Area;
use rbs_transport::Secret;
use rbs_ui::text::Message as Msg;

/// `message` in the window's words.
fn t(message: &Msg) -> String {
    rbs_app::host_text::text(message)
}

use crate::ui::SettingsWindow;
use crate::{App, Ctx, entry, studio_start};

static SLOT: OnceLock<GuestRelay> = OnceLock::new();

/// The card is hidden for now (owner, 2026-12-12), so a relay file left from before is
/// not used either: nothing on screen could show or remove it.
const CARD_SHOWN: bool = false;

thread_local! {
    /// The relay's state in the last `guest.status` answer.
    static LAST: RefCell<Option<GuestRelayStatus>> = const { RefCell::new(None) };
}

/// The relay every studio gets (`HostConfig::guest_relay`), read from
/// `guest-relay.toml` the first time.
pub(crate) fn slot(config_dir: &Path) -> GuestRelay {
    SLOT.get_or_init(|| {
        let relay = GuestRelay::default();
        if !CARD_SHOWN {
            return relay;
        }
        let (saved, note) = guest_relay::load(config_dir);
        if let Some(why) = note {
            rbs_core::warn!(Area::App, "guest relay settings: {why}");
        }
        relay.set(saved);
        relay
    })
    .clone()
}

/// Remembers the relay's state from a `guest.status` answer.
pub(crate) fn seen(status: Option<GuestRelayStatus>) {
    LAST.with(|l| *l.borrow_mut() = status);
}

/// The status line under the card.
fn status_text(saved: bool, last: Option<&GuestRelayStatus>) -> String {
    if !saved {
        return String::new();
    }
    match last.map(|s| (s.state, s.reason.as_deref())) {
        Some((GuestRelayState::Ready, _)) => t(&Msg::app_g_relay_ready()),
        Some((GuestRelayState::NotReached, reason)) => t(&Msg::app_g_relay_not_reached(
            reason.map_or_else(|| t(&Msg::app_g_relay_no_answer()), str::to_owned),
        )),
        _ => t(&Msg::app_g_relay_saved()),
    }
}

/// Fills the card from the saved relay.
pub(crate) fn show(app: &App) {
    let Some(w) = &app.settings else { return };
    let saved = slot(&app.config).get();
    let password = studio_start::keys()
        .and_then(|k| k.read(RELAY_ACCOUNT).ok().flatten())
        .is_some();
    let is_saved = saved.is_some() && password;
    let (url, user) = saved.map(|r| (r.url, r.user)).unwrap_or_default();
    w.set_guest_relay_url(url.into());
    w.set_guest_relay_user(user.into());
    w.set_guest_relay_saved(is_saved);
    let text = LAST.with(|l| status_text(is_saved, l.borrow().as_ref()));
    w.set_guest_relay_text(text.into());
}

fn save(app: &mut App, url: &str, user: &str, password: &str) -> Result<(), String> {
    let keys = studio_start::keys().ok_or(rbs_ui::text::show(
        &rbs_ui::text::Message::app_w_the_credential_store_is_not_ready_yet(),
    ))?;
    let had = keys.read(RELAY_ACCOUNT).ok().flatten();
    let check = if password.is_empty() {
        had.as_ref()
            .map(|s| s.expose().to_owned())
            .ok_or(rbs_ui::text::show(
                &rbs_ui::text::Message::app_w_enter_the_relay_s_password(),
            ))?
    } else {
        password.to_owned()
    };
    if !relay_is_valid(url, user, &check) {
        return Err(rbs_ui::text::show(
            &rbs_ui::text::Message::app_w_write_the_relay_as_turn_host_or(),
        )
        .into());
    }
    if !password.is_empty() {
        keys.write(RELAY_ACCOUNT, &Secret::new(password))
            .map_err(|e| t(&Msg::app_g_password_not_saved(e.to_string())))?;
    }
    let address = RelayAddress {
        url: url.trim().to_owned(),
        user: user.to_owned(),
    };
    guest_relay::save(&app.config, Some(&address)).map_err(|e| format!("guest-relay.toml: {e}"))?;
    slot(&app.config).set(Some(address));
    seen(None);
    rbs_core::info!(Area::App, "guest relay saved");
    Ok(())
}

fn remove(app: &mut App) -> Result<(), String> {
    slot(&app.config).set(None);
    seen(None);
    if let Some(keys) = studio_start::keys() {
        keys.remove(RELAY_ACCOUNT)
            .map_err(|e| t(&Msg::app_g_password_not_removed(e.to_string())))?;
    }
    guest_relay::save(&app.config, None).map_err(|e| format!("guest-relay.toml: {e}"))?;
    rbs_core::info!(Area::App, "guest relay removed");
    Ok(())
}

/// The card's callbacks.
pub(crate) fn install(w: &SettingsWindow, ctx: &Ctx) {
    {
        let ctx = ctx.clone();
        w.on_guest_relay_save(move |url, user, password| {
            entry::guard(|| {
                ctx.update(move |app: &mut App| {
                    let result = save(app, &url, &user, &password);
                    show(app);
                    if let (Err(why), Some(w)) = (result, &app.settings) {
                        w.set_guest_relay_text(why.into());
                    }
                });
            });
        });
    }
    let ctx = ctx.clone();
    w.on_guest_relay_remove(move || {
        entry::guard(|| {
            ctx.update(move |app: &mut App| {
                let result = remove(app);
                show(app);
                if let (Err(why), Some(w)) = (result, &app.settings) {
                    w.set_guest_relay_text(why.into());
                }
            });
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_status_line_says_whether_the_relay_answered() {
        assert_eq!(status_text(false, None), "");
        assert!(status_text(true, None).starts_with("Saved."));
        let ready = GuestRelayStatus {
            state: GuestRelayState::Ready,
            reason: None,
        };
        assert!(status_text(true, Some(&ready)).contains("answered"));
        let failed = GuestRelayStatus {
            state: GuestRelayState::NotReached,
            reason: Some("no answer from the relay".into()),
        };
        assert!(status_text(true, Some(&failed)).ends_with("no answer from the relay."));
    }
}
