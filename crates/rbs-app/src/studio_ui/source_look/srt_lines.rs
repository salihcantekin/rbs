//! The SRT sources in the window (ADR-0275): each row's status line, read from the
//! running source's control about once a second while an SRT source runs (none runs:
//! no timer, P13), and the card on the Source tab of Properties (`rbs_app::srt_card`)
//! with its edits, Paste URL and the secrets' Save, Clear and Show.
//!
//! Show reads the credential store only when pressed, on a background thread (a read
//! may show an OS prompt), through the store the studio was given; the value stays in
//! this module until Hide, another source or the source's removal, and is never logged.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use rbs_app::setting_fields::{Edit, Row};
use rbs_app::srt_card::{self, Line};
use rbs_app::studio_host::SourceRow;
use rbs_core::log::Area;
use rbs_scene::model::Settings;
use rbs_sources::srt::SrtControl;
use rbs_transport::Secret;
use rbs_ui::text::Message as Msg;
use slint::{Model, ModelRc, VecModel};

use crate::studio_ui::StudioUi;
use crate::ui::{Globals, SrtCardData};

/// How often a running SRT source's status line is read (`srt-source.md`: about once a
/// second).
const POLL: Duration = Duration::from_secs(1);

/// One SRT source of the list.
struct Noted {
    id: i32,
    settings: Settings,
    control: Option<Arc<SrtControl>>,
    /// The studio's health reason (the decode-session cap).
    reason: Option<&'static str>,
}

/// A saved secret Show read, while it is shown.
struct Shown {
    id: i32,
    key: String,
    value: Secret,
}

#[derive(Default)]
struct State {
    rows: Vec<Noted>,
    lines: Vec<(i32, Line)>,
    shown: Option<Shown>,
    /// The answer of the last Show that put nothing in the box, by source.
    note: Option<(i32, String)>,
    /// A Show is reading the store for this source and key.
    reading: Option<(i32, String)>,
    polling: bool,
    /// The card as last drawn, kept so a status change does not draw the fields again
    /// (a password box being typed in keeps its text).
    card: Option<Rc<VecModel<SrtCardData>>>,
    fields: Option<Rc<VecModel<crate::ui::SettingFieldData>>>,
    drawn: Option<(i32, Vec<Row>)>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

fn line_of(n: &Noted) -> Line {
    match &n.control {
        Some(c) => srt_card::line(&c.status(), n.reason),
        None => srt_card::idle_line(),
    }
}

/// Takes the SRT rows of a new list: their settings, controls and lines. Starts the
/// status poll while one of them runs.
pub(in crate::studio_ui) fn note(rows: &[SourceRow]) {
    let noted: Vec<Noted> = rows
        .iter()
        .filter_map(|r| {
            let srt = r.srt.as_ref()?;
            Some(Noted {
                id: r.id.get() as i32,
                settings: srt.settings.clone(),
                control: srt.control.clone(),
                reason: r.browser_reason,
            })
        })
        .collect();
    let start = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.lines = noted.iter().map(|n| (n.id, line_of(n))).collect();
        let ids: Vec<i32> = noted.iter().map(|n| n.id).collect();
        if s.shown.as_ref().is_some_and(|v| !ids.contains(&v.id)) {
            s.shown = None;
        }
        if s.note.as_ref().is_some_and(|(id, _)| !ids.contains(id)) {
            s.note = None;
        }
        s.rows = noted;
        let runs = s.rows.iter().any(|n| n.control.is_some());
        let start = runs && !s.polling;
        if start {
            s.polling = true;
        }
        start
    });
    if start {
        poll();
    }
}

/// The status line of an SRT row and whether it is healthy; `None` for a source that is
/// not an SRT source of the list.
pub(in crate::studio_ui) fn row_line(id: u32) -> Option<(String, bool)> {
    STATE.with(|s| {
        s.borrow()
            .lines
            .iter()
            .find(|(i, _)| *i as u32 == id)
            .map(|(_, l)| (l.state.clone(), l.ok))
    })
}

/// Reads the running sources' status again; true when a line changed.
fn refresh() -> bool {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        let lines: Vec<(i32, Line)> = s.rows.iter().map(|n| (n.id, line_of(n))).collect();
        let changed = lines != s.lines;
        s.lines = lines;
        changed
    })
}

/// One status read a second while an SRT source of the list runs.
fn poll() {
    crate::entry::single_shot(POLL, || {
        let again = STATE.with(|s| {
            let mut s = s.borrow_mut();
            let runs = s.rows.iter().any(|n| n.control.is_some());
            s.polling = runs;
            runs
        });
        if !again {
            return;
        }
        if let Some(ctx) = crate::CTX.with(|c| c.borrow().clone()) {
            // A window update only when a line changed (an idle listener asks none).
            if refresh() {
                ctx.update(|app| app.studio.patch_srt_rows());
            }
        }
        poll();
    });
}

impl StudioUi {
    /// Writes the SRT rows' new status lines into the Sources list (only the rows
    /// whose line changed).
    pub(in crate::studio_ui) fn patch_srt_rows(&mut self) {
        for i in 0..self.sources.row_count() {
            let Some(mut d) = self.sources.row_data(i) else {
                continue;
            };
            let Some((status, ok)) = u32::try_from(d.id).ok().and_then(row_line) else {
                continue;
            };
            if d.status.as_str() != status || d.ok != ok {
                d.status = status.into();
                d.ok = ok;
                self.sources.set_row_data(i, d);
            }
        }
    }

    /// The stored settings of SRT source `id`.
    fn srt_settings(id: i32) -> Option<Settings> {
        STATE.with(|s| {
            s.borrow()
                .rows
                .iter()
                .find(|n| n.id == id)
                .map(|n| n.settings.clone())
        })
    }

    /// One field of SRT source `id` edited: its patch, one undo step (a secret is
    /// taken out by the host and never undone).
    pub fn srt_edit(&mut self, id: i32, key: &str, edit: Edit) {
        let Some(settings) = Self::srt_settings(id) else {
            return;
        };
        if srt_card::is_secret(key) {
            // A new or cleared value: what Show read is out of date.
            STATE.with(|s| {
                let mut s = s.borrow_mut();
                if s.shown.as_ref().is_some_and(|v| v.id == id && v.key == key) {
                    s.shown = None;
                }
                s.note = None;
            });
        }
        if let Some(patch) = srt_card::patch(&settings, key, edit) {
            self.deleted.clear();
            self.send_settings(id, patch, 0);
        }
    }

    /// A pasted srt:// URL: the host fills the fields from it and keeps nothing of it.
    pub fn srt_paste_url(&mut self, id: i32, url: &str) {
        if Self::srt_settings(id).is_none() {
            return;
        }
        if let Some(patch) = srt_card::url_patch(url) {
            self.deleted.clear();
            self.send_settings(id, patch, 0);
        }
    }

    /// Show (`show`) or Hide of a saved secret. Show reads the store on a background
    /// thread; the card shows the value when the read returns.
    pub fn srt_secret_show(&mut self, id: i32, key: &str, show: bool) {
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.shown = None;
            s.note = None;
        });
        if !show || !srt_card::is_secret(key) {
            return;
        }
        let (Some(settings), Some(store)) = (Self::srt_settings(id), crate::studio_start::keys())
        else {
            return;
        };
        let Some(secret_ref) = srt_card::secret_ref(&settings).map(str::to_owned) else {
            set_note(id, not_saved(key));
            return;
        };
        let key = key.to_owned();
        STATE.with(|s| s.borrow_mut().reading = Some((id, key.clone())));
        let spawned = std::thread::Builder::new()
            .name("rbs-srt-reveal".into())
            .spawn(move || {
                let read = rbs_app::studio_host::srt_secrets::reveal(&*store, &secret_ref, &key);
                let _ = crate::entry::invoke(move || revealed(id, key, read));
            });
        if spawned.is_err() {
            STATE.with(|s| s.borrow_mut().reading = None);
            rbs_core::warn!(Area::Ui, "the store read for Show did not start");
        }
    }

    /// The card of the SRT source Properties shows, into a window's `Sources` global;
    /// an empty list for any other source. A status change redraws only the status.
    pub(in crate::studio_ui) fn push_srt_card(&self, g: &Globals<'_>) {
        let shown = self.props_target.inspected.get();
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            let card = Rc::clone(s.card.get_or_insert_with(|| Rc::new(VecModel::default())));
            let fields = Rc::clone(s.fields.get_or_insert_with(|| Rc::new(VecModel::default())));
            // What Show read goes when Properties shows another source.
            if s.shown.as_ref().is_some_and(|v| v.id != shown) {
                s.shown = None;
            }
            let Some(n) = s.rows.iter().find(|n| n.id == shown) else {
                if card.row_count() > 0 {
                    card.set_vec(Vec::new());
                }
                s.drawn = None;
                set_cards(g, &card);
                return;
            };
            let revealed = s
                .shown
                .as_ref()
                .filter(|v| v.id == shown)
                .map(|v| (v.key.clone(), v.value.expose().to_owned()));
            let rows = srt_card::rows(
                &n.settings,
                revealed.as_ref().map(|(k, v)| (k.as_str(), v.as_str())),
            );
            let line = s
                .lines
                .iter()
                .find(|(i, _)| *i == shown)
                .map(|(_, l)| l.clone())
                .unwrap_or_else(|| line_of(n));
            let note = s
                .note
                .as_ref()
                .filter(|(i, _)| *i == shown)
                .map(|(_, t)| t.clone())
                .unwrap_or_default();
            if s.drawn.as_ref() != Some(&(shown, rows.clone())) {
                let model = crate::automation_rule::rows_model(rows.clone());
                let same_keys = s.drawn.as_ref().is_some_and(|(id, old)| {
                    *id == shown
                        && old.len() == rows.len()
                        && old.iter().zip(&rows).all(|(a, b)| a.key == b.key)
                });
                if same_keys {
                    for (i, r) in model.iter().enumerate() {
                        fields.set_row_data(i, r);
                    }
                } else {
                    fields.set_vec(model.iter().collect::<Vec<_>>());
                }
                s.drawn = Some((shown, rows));
            }
            let data = SrtCardData {
                id: shown,
                state: line.state.into(),
                ok: line.ok,
                stats: line.stats.into(),
                reason: line.reason.into(),
                warning: line.warning.into(),
                note: note.into(),
                fields: ModelRc::from(Rc::clone(&fields)),
            };
            if card.row_count() == 0 {
                card.set_vec(vec![data]);
            } else if card.row_data(0).as_ref() != Some(&data) {
                card.set_row_data(0, data);
            }
            set_cards(g, &card);
        });
    }
}

/// Points the window's list at the card model, once per window.
fn set_cards(g: &Globals<'_>, card: &Rc<VecModel<SrtCardData>>) {
    let model = ModelRc::from(Rc::clone(card));
    if g.sources.get_srt_cards() != model {
        g.sources.set_srt_cards(model);
    }
}

fn set_note(id: i32, text: String) {
    STATE.with(|s| s.borrow_mut().note = Some((id, text)));
}

/// "Passphrase is not saved on this computer."
fn not_saved(key: &str) -> String {
    rbs_app::host_text::text(&Msg::app_srt_not_saved_here(srt_card::secret_label(key)))
}

/// The store read of a Show returned (UI thread). A read for a source or key no longer
/// asked about is dropped.
fn revealed(
    id: i32,
    key: String,
    read: Result<Option<Secret>, rbs_app::stream_key::KeyStoreError>,
) {
    let asked = STATE.with(|s| s.borrow_mut().reading.take()) == Some((id, key.clone()));
    if !asked {
        return;
    }
    match read {
        Ok(Some(value)) => {
            // A crash report never carries it (as the guest's codes).
            rbs_crash::add_secret(value.expose());
            STATE.with(|s| s.borrow_mut().shown = Some(Shown { id, key, value }));
        }
        Ok(None) => set_note(id, not_saved(&key)),
        Err(e) => set_note(
            id,
            rbs_app::host_text::text(&Msg::app_srt_store_unreadable(e.to_string())),
        ),
    }
    if let Some(ctx) = crate::CTX.with(|c| c.borrow().clone()) {
        ctx.update(|_| {});
    }
}
