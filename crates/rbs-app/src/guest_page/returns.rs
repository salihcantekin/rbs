//! Settings › Guests: the return sound (ADR-0206, ADR-0207). As a guest this RBS says
//! whether it is on headphones and where the host's sound plays (`guest.host_feed.set`);
//! as a host it turns the sound sent back to a live guest on and off
//! (`guest.return.set`) and shows why a guest cannot get it. State lives here so
//! `guest_page` only forwards the answers and the page's timer.

use std::cell::{Cell, RefCell};

use rbs_api::request::{
    GuestCommand, GuestHostFeedSet, GuestReturnPicture, GuestReturnRow, GuestReturnSet,
    GuestReturnSound,
};
use rbs_api::{ApiError, Command as Api, Response};
use slint::{ModelRc, SharedString, VecModel};

use crate::App;
use crate::ui::SettingsWindow;

/// The delays the Delay choice offers, in milliseconds; the default is the second.
const DELAYS: [u32; 4] = [40, 60, 100, 200];

thread_local! {
    static FEED_ASKED: Cell<Option<u64>> = const { Cell::new(None) };
    /// What the last Listening with choice did, in words.
    static FEED_TEXT: RefCell<String> = const { RefCell::new(String::new()) };
    static DEVICES_ASKED: Cell<Option<u64>> = const { Cell::new(None) };
    /// Playback devices as (id, name); the first entry is the system default.
    static DEVICES: RefCell<Vec<(String, String)>> = const { RefCell::new(Vec::new()) };
    static RETURNS_ASKED: Cell<Option<u64>> = const { Cell::new(None) };
    static RETURNS: RefCell<Vec<GuestReturnRow>> = const { RefCell::new(Vec::new()) };
    /// `guest.return.set` calls out: (ticket, guest source).
    static SETS: RefCell<Vec<(u64, u32)>> = const { RefCell::new(Vec::new()) };
    /// Why a guest does not get the sound, by guest source.
    static REFUSALS: RefCell<Vec<(u32, String)>> = const { RefCell::new(Vec::new()) };
    /// The sources Chosen sources can send, from the last source list: (id, name,
    /// is a microphone).
    static SOUND_SOURCES: RefCell<Vec<(u32, String, bool)>> = const { RefCell::new(Vec::new()) };
}

/// Keeps the sources with sound of a source list, for Chosen sources: never a guest
/// (its own pairing is left out of its return anyway, and other guests come with
/// the whole mix).
pub(crate) fn take_sources(list: &[rbs_api::types::SourceInfo]) {
    let kept = list
        .iter()
        .filter_map(|i| {
            let t = rbs_sources::type_registry::registry().find(&i.type_id)?;
            (t.tracks.sound && !t.carries_peer_program).then(|| {
                (
                    i.id,
                    i.name.clone(),
                    i.type_id == rbs_sources::types::AUDIO_INPUT_SOURCE,
                )
            })
        })
        .collect();
    SOUND_SOURCES.with(|s| *s.borrow_mut() = kept);
}

/// The Send my sound and Send my picture controls of a live guest row.
pub(crate) struct RowState {
    pub on: bool,
    /// 0 microphone, 1 chosen sources, 2 whole mix.
    pub what: i32,
    pub help: String,
    pub picture: bool,
    /// Chosen sources: every source with sound, and whether it is sent.
    pub sources: Vec<(u32, String, bool)>,
}

/// The words for a refused `guest.return.set`, never an id.
pub(crate) fn refusal_text(reason: &str) -> String {
    match reason {
        "guest_not_live" => {
            rbs_ui::text::show(&rbs_ui::text::Message::app_w_this_guest_is_not_connected_yet())
        }
        "guest_return_unsupported" => {
            rbs_ui::text::show(&rbs_ui::text::Message::app_w_this_guest_s_rbs_cannot_receive_a())
        }
        "check_skipped" => rbs_ui::text::show(
            &rbs_ui::text::Message::app_w_the_check_was_skipped_so_nothing_is_sent(),
        ),
        "guest_no_headphones" => {
            rbs_ui::text::show(&rbs_ui::text::Message::app_w_this_guest_has_not_said_whether_they())
        }
        "no_encoder_slot" => {
            rbs_ui::text::show(&rbs_ui::text::Message::app_w_all_encoders_are_in_use())
        }
        "too_many_returns" => rbs_ui::text::show(
            &rbs_ui::text::Message::app_w_four_guests_already_get_a_return_sound(),
        ),
        "no_such_source" => "A source to send no longer exists.".to_owned(),
        _ => rbs_ui::text::show(&rbs_ui::text::Message::app_w_the_sound_could_not_be_sent()),
    }
}

fn reason_of(e: &ApiError) -> String {
    e.data
        .as_ref()
        .and_then(|d| d.get("reason"))
        .and_then(|r| r.as_str())
        .unwrap_or_default()
        .to_string()
}

/// The sentence for the answer of `headphones: false`.
pub(crate) fn echo_text(added: u32) -> String {
    match added {
        0 => {
            rbs_ui::text::show(&rbs_ui::text::Message::app_w_your_microphones_already_cancel_echo())
                .to_string()
        }
        1 => rbs_ui::text::show(
            &rbs_ui::text::Message::app_w_echo_cancellation_was_added_to_1_microphone(),
        )
        .to_string(),
        n => format!(
            "Echo cancellation was added to {n} microphones. Remove it from a microphone's Filters if you do not want it."
        ),
    }
}

/// Takes the answers to this page's questions; `true` when `ticket` was one.
pub(crate) fn answered(ticket: u64, result: &Result<Response, ApiError>) -> bool {
    if FEED_ASKED.get() == Some(ticket) {
        FEED_ASKED.set(None);
        match result {
            Ok(Response::GuestHostFeedState(s)) => {
                if s.echo_cancellation_added > 0 {
                    FEED_TEXT.with(|t| *t.borrow_mut() = echo_text(s.echo_cancellation_added));
                }
            }
            Ok(_) => {}
            Err(_) => FEED_TEXT.with(|t| {
                *t.borrow_mut() = rbs_ui::text::show(
                    &rbs_ui::text::Message::app_w_the_choice_could_not_be_saved(),
                )
                .to_string()
            }),
        }
        return true;
    }
    if DEVICES_ASKED.get() == Some(ticket) {
        DEVICES_ASKED.set(None);
        if let Ok(Response::MonitorDevices(list)) = result {
            let mut v = vec![(
                String::new(),
                rbs_ui::text::show(&rbs_ui::text::Message::app_w_system_default()).to_string(),
            )];
            v.extend(
                list.devices
                    .iter()
                    .map(|d| (d.device.clone(), d.name.clone())),
            );
            DEVICES.with(|d| *d.borrow_mut() = v);
        }
        return true;
    }
    if RETURNS_ASKED.get() == Some(ticket) {
        RETURNS_ASKED.set(None);
        if let Ok(Response::GuestReturnStatus(s)) = result {
            RETURNS.with(|r| *r.borrow_mut() = s.returns.clone());
        }
        return true;
    }
    let source = SETS.with(|s| {
        let mut s = s.borrow_mut();
        let at = s.iter().position(|(t, _)| *t == ticket)?;
        Some(s.remove(at).1)
    });
    let Some(source) = source else { return false };
    REFUSALS.with(|r| {
        let mut r = r.borrow_mut();
        r.retain(|(s, _)| *s != source);
        if let Err(e) = result {
            r.push((source, refusal_text(&reason_of(e)).to_string()));
            RETURNS.with(|rows| rows.borrow_mut().retain(|x| x.source != source));
        }
    });
    true
}

/// Asked every second while the page shows: the running returns (only while a guest is
/// listed) and, once, the playback devices.
pub(crate) fn refresh(app: &App, guests: bool) {
    if app.studio.host.is_none() {
        return;
    }
    if guests && RETURNS_ASKED.get().is_none() {
        RETURNS_ASKED.set(Some(
            app.studio
                .ask_quietly(Api::Guest(GuestCommand::ReturnStatus)),
        ));
    }
    if DEVICES.with(|d| d.borrow().is_empty()) && DEVICES_ASKED.get().is_none() {
        DEVICES_ASKED.set(Some(app.studio.ask_quietly(Api::MonitorDevices)));
    }
}

/// The controls of a live guest row.
pub(crate) fn row(source: u32) -> RowState {
    let running = RETURNS.with(|r| r.borrow().iter().find(|x| x.source == source).cloned());
    let help = REFUSALS.with(|r| {
        r.borrow()
            .iter()
            .find(|(s, _)| *s == source)
            .map(|(_, t)| t.clone())
            .unwrap_or_default()
    });
    let chosen = running
        .as_ref()
        .map(|r| r.sources.clone())
        .unwrap_or_default();
    let sources = SOUND_SOURCES.with(|s| {
        s.borrow()
            .iter()
            .map(|(id, name, _)| (*id, name.clone(), chosen.contains(id)))
            .collect()
    });
    match running {
        Some(r) => RowState {
            on: true,
            what: what_index(r.sound),
            help,
            picture: !r.picture.is_off(),
            sources,
        },
        None => RowState {
            on: false,
            what: 0,
            help,
            picture: false,
            sources,
        },
    }
}

/// The What to send index of a sound.
fn what_index(sound: GuestReturnSound) -> i32 {
    match sound {
        GuestReturnSound::Sources => 1,
        GuestReturnSound::Main => 2,
        _ => 0,
    }
}

/// Pushes the Host sound card's state into the Settings window.
pub(crate) fn push(w: &SettingsWindow) {
    w.set_guest_feed_text(FEED_TEXT.with(|t| t.borrow().clone()).into());
    let names: Vec<SharedString> = DEVICES.with(|d| {
        let d = d.borrow();
        if d.is_empty() {
            vec![rbs_ui::text::show(&rbs_ui::text::Message::app_w_system_default()).into()]
        } else {
            d.iter().map(|(_, n)| n.as_str().into()).collect()
        }
    });
    w.set_guest_feed_devices(ModelRc::new(VecModel::from(names)));
    let delays: Vec<SharedString> = DELAYS.iter().map(|d| format!("{d} ms").into()).collect();
    w.set_guest_feed_delays(ModelRc::new(VecModel::from(delays)));
}

/// The Host sound choices changed: sends them (`guest.host_feed.set`).
pub(crate) fn feed_changed(app: &App) {
    let (Some(w), true) = (&app.settings, app.studio.host.is_some()) else {
        return;
    };
    let headphones = match w.get_guest_headphones() {
        0 => Some(true),
        1 => Some(false),
        _ => None,
    };
    // Kept in guest.toml: the next run sends it with its first share.
    let (mut saved, _) = rbs_app::guest_settings::load(&app.config);
    if headphones.is_some() && saved.headphones != headphones {
        saved.headphones = headphones;
        if let Err(e) = rbs_app::guest_settings::save(&app.config, &saved) {
            rbs_core::warn!(rbs_core::log::Area::Ui, "guest.toml not saved: {e}");
        }
    }
    let device = usize::try_from(w.get_guest_feed_device())
        .ok()
        .and_then(|i| DEVICES.with(|d| d.borrow().get(i).map(|(id, _)| id.clone())));
    let playout_ms = usize::try_from(w.get_guest_feed_delay())
        .ok()
        .and_then(|i| DELAYS.get(i))
        .copied();
    FEED_TEXT.with(|t| t.borrow_mut().clear());
    FEED_ASKED.set(Some(app.studio.ask_quietly(Api::Guest(
        GuestCommand::HostFeedSet(GuestHostFeedSet {
            headphones,
            device,
            playout_ms,
            window: None,
        }),
    ))));
}

/// Tells the studio whether this RBS, as a guest, is on headphones (sent with every
/// share); its answer shows the echo cancellation notice like a change in Settings.
pub(crate) fn send_headphones(app: &App, headphones: bool) {
    FEED_TEXT.with(|t| t.borrow_mut().clear());
    FEED_ASKED.set(Some(app.studio.ask_quietly(Api::Guest(
        GuestCommand::HostFeedSet(GuestHostFeedSet {
            headphones: Some(headphones),
            ..Default::default()
        }),
    ))));
}

/// Send my sound to a guest was turned on or off, or its choice changed.
pub(crate) fn return_changed(app: &App, source: u32, on: bool, what: i32) {
    let current = RETURNS.with(|r| r.borrow().iter().find(|x| x.source == source).cloned());
    let sound = match (on, what) {
        (false, _) => GuestReturnSound::Off,
        (true, 1) => GuestReturnSound::Sources,
        (true, 2) => GuestReturnSound::Main,
        (true, _) => GuestReturnSound::HostMic,
    };
    let sources = match (&current, sound) {
        (_, s) if s != GuestReturnSound::Sources => Vec::new(),
        (Some(r), _) if !r.sources.is_empty() => r.sources.clone(),
        // Switching to Chosen sources starts from the microphones, never silence.
        _ => SOUND_SOURCES.with(|s| {
            s.borrow()
                .iter()
                .filter(|(_, _, mic)| *mic)
                .map(|(id, _, _)| *id)
                .collect()
        }),
    };
    send(app, source, sound, sources, None);
}

/// A source was turned on or off in Chosen sources.
pub(crate) fn return_source_changed(app: &App, guest: u32, source: u32, on: bool) {
    let mut sources = RETURNS.with(|r| {
        r.borrow()
            .iter()
            .find(|x| x.source == guest)
            .map(|x| x.sources.clone())
            .unwrap_or_default()
    });
    sources.retain(|s| *s != source);
    if on {
        sources.push(source);
    }
    send(app, guest, GuestReturnSound::Sources, sources, None);
}

/// Send my picture was turned on or off; the sound stays as it is.
pub(crate) fn return_picture_changed(app: &App, guest: u32, on: bool) {
    let Some(r) = RETURNS.with(|r| r.borrow().iter().find(|x| x.source == guest).cloned()) else {
        return;
    };
    let picture = if on {
        GuestReturnPicture::Program
    } else {
        GuestReturnPicture::Off
    };
    send(app, guest, r.sound, r.sources, Some(picture));
}

/// Sends `guest.return.set` and shows its effect at once; the answer corrects it when
/// the host refuses. `picture: None` keeps the host's choice.
fn send(
    app: &App,
    source: u32,
    sound: GuestReturnSound,
    sources: Vec<u32>,
    picture: Option<GuestReturnPicture>,
) {
    if app.studio.host.is_none() {
        return;
    }
    RETURNS.with(|r| {
        let mut r = r.borrow_mut();
        let kept = r
            .iter()
            .find(|x| x.source == source)
            .map(|x| x.picture)
            .unwrap_or_default();
        r.retain(|x| x.source != source);
        if sound != GuestReturnSound::Off {
            r.push(GuestReturnRow {
                source,
                sound,
                sources: sources.clone(),
                picture: picture.unwrap_or(kept),
            });
        }
    });
    REFUSALS.with(|r| r.borrow_mut().retain(|(s, _)| *s != source));
    let ticket = app
        .studio
        .ask_quietly(Api::Guest(GuestCommand::ReturnSet(GuestReturnSet {
            source,
            sound,
            sources,
            picture,
        })));
    SETS.with(|s| s.borrow_mut().push((ticket, source)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_refusal_has_words_and_none_shows_an_id() {
        for reason in [
            "guest_not_live",
            "guest_return_unsupported",
            "check_skipped",
            "guest_no_headphones",
            "no_encoder_slot",
            "too_many_returns",
            "no_such_source",
            "something_new",
        ] {
            let t = refusal_text(reason);
            assert!(t.ends_with('.') && !t.contains('_'), "{reason}: {t}");
        }
    }

    #[test]
    fn the_echo_sentence_counts_microphones() {
        assert!(echo_text(0).contains("already"));
        assert!(echo_text(1).contains("1 microphone."));
        assert!(echo_text(3).contains("3 microphones"));
    }

    #[test]
    fn a_refused_set_clears_the_row_and_keeps_the_words() {
        SETS.with(|s| s.borrow_mut().push((900, 7)));
        RETURNS.with(|r| {
            *r.borrow_mut() = vec![GuestReturnRow {
                source: 7,
                sound: GuestReturnSound::HostMic,
                sources: Vec::new(),
                picture: Default::default(),
            }];
        });
        let e = ApiError::with_data(
            rbs_api::ErrorKind::Conflict,
            "no",
            serde_json::json!({"reason": "check_skipped"})
                .as_object()
                .cloned()
                .unwrap_or_default(),
        );
        assert!(answered(900, &Err(e)));
        let r = row(7);
        assert!(!r.on);
        assert!(r.help.contains("check was skipped"));
    }

    fn info(id: u32, name: &str, type_id: &str) -> rbs_api::types::SourceInfo {
        serde_json::from_value(serde_json::json!({
            "id": id, "name": name, "kind": null, "type_id": type_id,
            "status": {"state": "running"}, "volume": 1.0, "muted": false,
        }))
        .unwrap_or_else(|e| panic!("a source row: {e}"))
    }

    #[test]
    fn chosen_sources_lists_sound_sources_never_a_guest_and_marks_what_is_sent() {
        take_sources(&[
            info(1, "Microphone", rbs_sources::types::AUDIO_INPUT_SOURCE),
            info(2, "Picture", rbs_sources::types::IMAGE_SOURCE),
            info(3, "Guest 1", rbs_sources::types::GUEST_SOURCE),
            info(4, "Unknown", "org.example.nothing"),
        ]);
        RETURNS.with(|r| {
            *r.borrow_mut() = vec![GuestReturnRow {
                source: 3,
                sound: GuestReturnSound::Sources,
                sources: vec![1],
                picture: GuestReturnPicture::Program,
            }];
        });
        let r = row(3);
        assert!(r.on && r.picture);
        assert_eq!(r.what, 1);
        assert_eq!(r.sources, vec![(1, "Microphone".to_string(), true)]);
    }

    #[test]
    fn what_to_send_keeps_its_order_microphone_chosen_whole_mix() {
        assert_eq!(what_index(GuestReturnSound::HostMic), 0);
        assert_eq!(what_index(GuestReturnSound::Sources), 1);
        assert_eq!(what_index(GuestReturnSound::Main), 2);
    }
}
