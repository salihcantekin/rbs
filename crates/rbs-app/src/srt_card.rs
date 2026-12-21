//! The SRT source's card in Properties (ADR-0275, `srt-source.md` "Settings",
//! "Secrets > Window", "Connection life" and "Reasons"): its settings drawn from the
//! type's `rbs-params` schema by the shared field renderer (`setting_fields`), the
//! edits as `source.set_settings` patches, and its status line and reason in words.
//! Pure: the window supplies the stored settings and the status it polls.

use rbs_api::request::SettingField;
use rbs_scene::model::{SettingValue, Settings};
use rbs_sources::srt::{SrtState, SrtStatus, reasons};
use rbs_sources::types::{SRT_SOURCE, keys};
use rbs_ui::text::Message as Msg;
use std::collections::BTreeMap;

use serde_json::{Map, Value, json};

use crate::setting_fields::{self as fields, Edit, Lists};

/// `message` in the window's words.
fn t(message: &Msg) -> String {
    crate::host_text::text(message)
}

/// The reason id the decode-session cap gives a shown SRT source (the guest's wire id,
/// `srt-source.md` "Decode sessions").
pub const DECODE_CAP: &str = "guest_decode_cap";

/// The key a pasted `srt://` URL is sent under (`source.set_settings`); the host parses
/// it, fills the fields and drops it (never stored).
pub const URL: &str = "url";

/// The card's fields, in schema order, in the language shown.
#[must_use]
pub fn fields() -> Vec<SettingField> {
    rbs_sources::srt::settings::SCHEMA
        .iter()
        .map(|f| fields::translated(SRT_SOURCE, &rbs_automation::describe::setting_field(f)))
        .collect()
}

/// Stored settings as the renderer's JSON map (markers included, no secret values:
/// the host never gives those out).
#[must_use]
pub fn values(settings: &Settings) -> Map<String, Value> {
    settings
        .iter()
        .filter_map(|(k, v)| {
            let v = match v {
                SettingValue::Bool(b) => json!(b),
                SettingValue::Int(i) => json!(i),
                SettingValue::Float(f) => json!(f),
                SettingValue::Text(s) => json!(s),
                // A kind of value this build does not know: not drawn.
                _ => return None,
            };
            Some((k.clone(), v))
        })
        .collect()
}

/// The card's rows for these stored settings; `revealed` is a secret's key and the
/// value Show read, while it is shown.
#[must_use]
pub fn rows(settings: &Settings, revealed: Option<(&str, &str)>) -> Vec<fields::Row> {
    let mut rows = fields::rows(&fields(), &values(settings), &NoLists);
    // A listener's empty address listens on every interface: the box says so.
    if rbs_sources::srt::settings::listen_endpoint(settings).is_some() {
        for r in rows.iter_mut().filter(|r| r.key == keys::ADDRESS) {
            r.placeholder = t(&Msg::app_srt_any_interface());
        }
    }
    if let Some((key, value)) = revealed {
        fields::reveal(&mut rows, key, value);
    }
    rows
}

/// The settings patch one edit of field `key` sends (`source.set_settings`), or `None`
/// when the edit changes nothing (an unknown field, an empty secret, an option that is
/// not there). Only the edited key is sent: the host keeps the others.
#[must_use]
pub fn patch(settings: &Settings, key: &str, edit: Edit) -> Option<BTreeMap<String, Value>> {
    let fields = fields();
    let mut values = values(settings);
    // The value in force before: the stored one, else the schema's default.
    let before = values
        .get(key)
        .cloned()
        .or_else(|| fields.iter().find(|f| f.key == key)?.default.clone());
    if !fields::apply(&fields, &mut values, key, edit, &NoLists) {
        return None;
    }
    let after = values.get(key).cloned().unwrap_or(Value::Null);
    // A secret typed again is still saved again.
    if !is_secret(key) && before.as_ref() == Some(&after) {
        return None;
    }
    Some(BTreeMap::from([(key.to_owned(), after)]))
}

/// The patch of a pasted URL; `None` for an empty paste.
#[must_use]
pub fn url_patch(url: &str) -> Option<BTreeMap<String, Value>> {
    let url = url.trim();
    if url.is_empty() {
        return None;
    }
    Some(BTreeMap::from([(URL.to_owned(), json!(url))]))
}

/// A secret field's label (for "… is not saved on this computer").
#[must_use]
pub fn secret_label(key: &str) -> String {
    fields()
        .into_iter()
        .find(|f| f.key == key)
        .map_or_else(|| key.to_owned(), |f| f.label)
}

/// Whether `key` is one of the source's write-only settings.
#[must_use]
pub fn is_secret(key: &str) -> bool {
    rbs_sources::srt::SRT_SECRET_KEYS.contains(&key)
}

/// The stored `secret_ref` (the credential store handle), when set.
#[must_use]
pub fn secret_ref(settings: &Settings) -> Option<&str> {
    match settings.get(keys::SECRET_REF) {
        Some(SettingValue::Text(r)) if !r.is_empty() => Some(r.as_str()),
        _ => None,
    }
}

/// What the card says about a running source, as the window shows it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Line {
    /// The state in a few words ("Connected", "Waiting for the sender").
    pub state: String,
    /// Healthy: the picture plays.
    pub ok: bool,
    /// The connection's numbers while connected; empty otherwise.
    pub stats: String,
    /// Why it does not play, with what to do; empty while it plays.
    pub reason: String,
    /// The open-listener warning; empty when a passphrase is set or for a caller.
    pub warning: String,
}

/// The line of a source in Standby (no running control): nothing is known yet.
#[must_use]
pub fn idle_line() -> Line {
    Line {
        state: t(&Msg::app_srt_connecting()),
        ..Line::default()
    }
}

/// The reason in words, with what to do; empty for none or an id this build does not
/// know.
#[must_use]
pub fn reason_text(reason: &str, detail: Option<&str>) -> String {
    match reason {
        reasons::WAITING => t(&Msg::app_srt_r_waiting()),
        reasons::UNREACHABLE => t(&Msg::app_srt_r_unreachable()),
        reasons::REJECTED_PASSPHRASE => t(&Msg::app_srt_r_rejected_passphrase()),
        reasons::REJECTED_STREAM_ID => t(&Msg::app_srt_r_rejected_stream_id()),
        reasons::BUSY => t(&Msg::app_srt_r_busy()),
        reasons::PORT_IN_USE => t(&Msg::app_srt_r_port_in_use()),
        reasons::PASSPHRASE_NEEDED => t(&Msg::app_srt_r_passphrase_needed()),
        reasons::WAITING_KEYFRAME => t(&Msg::app_srt_r_waiting_keyframe()),
        reasons::UNSUPPORTED_CONTENT => match detail {
            Some(what) => t(&Msg::app_srt_r_unsupported(what)),
            None => t(&Msg::app_srt_r_unsupported_plain()),
        },
        DECODE_CAP => t(&Msg::app_srt_r_decode_cap()),
        _ => String::new(),
    }
}

/// A number for the stats line; a dash while unknown.
fn shown<T: std::fmt::Display>(v: Option<T>) -> String {
    v.map_or_else(|| "–".to_owned(), |v| v.to_string())
}

/// The status line of a running source: state, RTT, loss, bit rate and effective
/// latency (`srt-source.md` "Connection life"), and the reason. `cap_reason` is the
/// studio's reason when it differs (the decode-session cap).
#[must_use]
pub fn line(status: &SrtStatus, cap_reason: Option<&str>) -> Line {
    let state = match status.state {
        SrtState::Connecting => Msg::app_srt_connecting(),
        SrtState::Listening => Msg::app_srt_listening(),
        SrtState::Connected => Msg::app_srt_connected(),
        SrtState::Waiting => Msg::app_srt_waiting(),
        SrtState::Refused => Msg::app_srt_refused(),
    };
    let reason = cap_reason
        .filter(|r| *r == DECODE_CAP)
        .or(status.reason)
        .map(|r| reason_text(r, status.detail))
        .unwrap_or_default();
    let connected = status.state == SrtState::Connected;
    let stats = if connected {
        let loss = status
            .loss_permille
            .map(|p| format!("{}.{}", p / 10, p % 10));
        let rate = status
            .bitrate_bps
            .map(|b| format!("{:.1}", b as f64 / 1_000_000.0));
        t(&Msg::app_srt_stats(
            shown(status.rtt_ms),
            shown(loss),
            shown(rate),
            shown(status.effective_latency_ms),
        ))
    } else {
        String::new()
    };
    Line {
        state: t(&state),
        ok: connected && reason.is_empty(),
        stats,
        reason,
        warning: if status.open_listener {
            t(&Msg::app_srt_open_listener())
        } else {
            String::new()
        },
    }
}

/// The SRT card has no scene, source or host lists.
struct NoLists;

impl Lists for NoLists {
    fn scenes(&self) -> Vec<(u64, String)> {
        Vec::new()
    }
    fn sources(&self) -> Vec<(u64, String)> {
        Vec::new()
    }
    fn host(&self, _: &str) -> Vec<(String, String)> {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::setting_fields::Control;

    fn stored(pairs: &[(&str, SettingValue)]) -> Settings {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), v.clone()))
            .collect()
    }

    fn keys_of(rows: &[fields::Row]) -> Vec<&str> {
        rows.iter().map(|r| r.key.as_str()).collect()
    }

    #[test]
    fn the_card_follows_the_schema_and_shows_key_length_only_for_a_caller() {
        let listener = rows(&Settings::new(), None);
        assert_eq!(
            keys_of(&listener),
            [
                "mode",
                "address",
                "port",
                "stream_id",
                "passphrase",
                "latency",
                "sound"
            ]
        );
        let caller = rows(
            &stored(&[("mode", SettingValue::Text("caller".into()))]),
            None,
        );
        assert_eq!(
            keys_of(&caller),
            [
                "mode",
                "address",
                "port",
                "stream_id",
                "passphrase",
                "key_length",
                "latency",
                "sound"
            ]
        );
        // The markers and the handle are outside the schema: never a row.
        for r in &caller {
            assert!(!r.key.starts_with("has_") && r.key != "secret_ref");
        }
        let mode = &listener[0];
        assert_eq!((mode.control, mode.index), (Control::Choice, 1));
        // A listener's empty address says it listens everywhere; a caller's has no hint.
        assert_eq!(listener[1].placeholder, "All network interfaces (0.0.0.0)");
        assert_eq!(caller[1].placeholder, "");
    }

    #[test]
    fn secrets_are_password_boxes_saved_by_their_markers_and_revealed_only_on_request() {
        let s = stored(&[
            ("has_passphrase", SettingValue::Bool(true)),
            ("has_stream_id", SettingValue::Bool(false)),
            (
                "secret_ref",
                SettingValue::Text("0123456789abcdef0123456789abcdef".into()),
            ),
        ]);
        let r = rows(&s, None);
        let get = |r: &[fields::Row], k: &str| r.iter().find(|x| x.key == k).cloned().unwrap();
        let pass = get(&r, "passphrase");
        assert_eq!(
            (pass.control, pass.saved, pass.text.as_str()),
            (Control::Secret, true, "")
        );
        let sid = get(&r, "stream_id");
        assert_eq!((sid.control, sid.saved), (Control::Secret, false));
        assert_eq!(secret_ref(&s), Some("0123456789abcdef0123456789abcdef"));
        let shown = rows(&s, Some(("passphrase", "correct horse")));
        let pass = get(&shown, "passphrase");
        assert_eq!((pass.revealed, pass.text.as_str()), (true, "correct horse"));
        // Show is offered only for a saved one: an unsaved secret is never filled.
        let none = rows(&s, Some(("stream_id", "x")));
        assert!(!get(&none, "stream_id").revealed);
        assert!(is_secret("passphrase") && is_secret("stream_id") && !is_secret("address"));
    }

    #[test]
    fn an_edit_sends_only_its_key_and_a_cleared_secret_is_sent_empty() {
        let s = Settings::new();
        assert_eq!(
            patch(&s, "mode", Edit::Choose(0)),
            Some(BTreeMap::from([("mode".to_owned(), json!("caller"))]))
        );
        // The listener default again changes nothing.
        assert_eq!(patch(&s, "mode", Edit::Choose(1)), None);
        assert_eq!(
            patch(&s, "port", Edit::Number(70_000.0)),
            Some(BTreeMap::from([("port".to_owned(), json!(65_535))]))
        );
        assert_eq!(
            patch(&s, "passphrase", Edit::Text("a long passphrase".into())),
            Some(BTreeMap::from([(
                "passphrase".to_owned(),
                json!("a long passphrase")
            )]))
        );
        assert_eq!(patch(&s, "passphrase", Edit::Text(String::new())), None);
        assert_eq!(
            patch(&s, "stream_id", Edit::Clear),
            Some(BTreeMap::from([("stream_id".to_owned(), json!(""))]))
        );
        assert_eq!(patch(&s, "address", Edit::Clear), None);
        assert_eq!(patch(&s, "nope", Edit::Toggle(true)), None);
        assert_eq!(
            url_patch(" srt://10.0.0.2:9000?mode=caller "),
            Some(BTreeMap::from([(
                "url".to_owned(),
                json!("srt://10.0.0.2:9000?mode=caller")
            )]))
        );
        assert_eq!(url_patch("  "), None);
    }

    #[test]
    fn the_status_line_names_the_state_numbers_and_every_reason() {
        let mut s = SrtStatus {
            state: SrtState::Connected,
            rtt_ms: Some(12),
            loss_permille: Some(5),
            bitrate_bps: Some(6_000_000),
            effective_latency_ms: Some(200),
            ..SrtStatus::default()
        };
        let l = line(&s, None);
        assert_eq!(l.state, "Connected");
        assert!(l.ok);
        assert_eq!(
            l.stats,
            "Round trip 12 ms, 0.5 % lost, 6.0 Mbit/s, latency 200 ms"
        );
        assert!(l.reason.is_empty() && l.warning.is_empty());
        // The decode cap on a shown source keeps the picture but is not healthy.
        let capped = line(&s, Some(DECODE_CAP));
        assert!(!capped.ok);
        assert!(capped.reason.starts_with("Too many live pictures"));
        s.state = SrtState::Listening;
        s.reason = Some(reasons::WAITING);
        s.open_listener = true;
        let l = line(&s, None);
        assert_eq!(l.state, "Waiting for a sender");
        assert!(!l.ok && l.stats.is_empty());
        assert!(l.warning.starts_with("Anyone who can reach this port"));
        for r in [
            reasons::WAITING,
            reasons::UNREACHABLE,
            reasons::REJECTED_PASSPHRASE,
            reasons::REJECTED_STREAM_ID,
            reasons::BUSY,
            reasons::PORT_IN_USE,
            reasons::PASSPHRASE_NEEDED,
            reasons::WAITING_KEYFRAME,
            reasons::UNSUPPORTED_CONTENT,
            DECODE_CAP,
        ] {
            assert!(!reason_text(r, None).is_empty(), "{r} has no words");
        }
        assert!(
            reason_text(reasons::UNSUPPORTED_CONTENT, Some("interlaced")).contains("interlaced")
        );
        assert_eq!(reason_text("srt_from_the_future", None), "");
        assert_eq!(idle_line().state, "Connecting…");
        // No reason text ever carries an address, port or secret: they are fixed words.
        assert!(!line(&s, None).reason.contains("9000"));
    }

    #[test]
    fn stored_settings_become_the_renderers_values() {
        let s = stored(&[
            ("port", SettingValue::Int(9001)),
            ("sound", SettingValue::Bool(false)),
            ("address", SettingValue::Text("10.0.0.2".into())),
        ]);
        let v = values(&s);
        assert_eq!(
            (v["port"].clone(), v["sound"].clone()),
            (json!(9001), json!(false))
        );
        let r = rows(&s, None);
        let port = r.iter().find(|r| r.key == "port").unwrap();
        assert_eq!((port.number, port.whole), (9001.0, true));
        assert_eq!(secret_label("passphrase"), "Passphrase");
    }
}
