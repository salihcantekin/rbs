//! The status bar's recording and stream notes through the registry (ADR-0254).
//!
//! The notes stay fields of the studio UI (Live controls shows them too); the
//! registry adds the order, the "error never expires" rule and the expiry clock for
//! the transient ones ("Saved ...", "Video encoder: ...").

use super::*;
use rbs_ui::status_bar::{Class, StatusItem};

const REC: &str = "rec-note";
const ST: &str = "st-note";

/// The status bar's notes in the registry, and the file the recording note names.
#[derive(Default)]
pub(crate) struct BarNotes {
    pub(crate) items: std::cell::RefCell<rbs_ui::status_bar::StatusItems>,
    /// The last recording's file, while the recording note names it: the bar shows
    /// its name alone and a click opens its folder (owner, 2026-12-17).
    pub(crate) file: Option<std::path::PathBuf>,
    /// The cursor layer being made: whole percent and whether it waits while an
    /// output is live (ADR-0247 decision 9).
    pub(crate) layer: Option<(u32, bool)>,
    /// The owed cursor layers the host found, as `recording.render_cursor` names them.
    pub(crate) owed: Vec<String>,
}

impl StudioUi {
    /// The note of a recording that stopped, and its error text when it failed.
    pub(super) fn note_stopped(
        &mut self,
        path: std::path::PathBuf,
        failure: Option<rbs_ui::text::Message>,
        frames: u64,
        dropped: u64,
    ) -> Option<String> {
        let (note, error) = match failure {
            None if dropped > 0 => (
                format!(
                    "Saved {} ({dropped} of {} frames dropped)",
                    path.display(),
                    frames + dropped
                ),
                None,
            ),
            None => (format!("Saved {}", path.display()), None),
            Some(why) => {
                let text = format!(
                    "The recording stopped: {why}. What was recorded is in {}.",
                    path.display()
                );
                (text.clone(), Some(text))
            }
        };
        self.set_note(note, error.is_some());
        self.status.file = Some(path);
        error
    }

    /// Sets the recording note shown in Live controls and the status bar.
    pub(super) fn set_note(&mut self, note: String, bad: bool) {
        self.rec_note = note;
        self.rec_note_bad = bad;
        self.status.file = None;
    }

    /// The file the status bar's recording note names, while it shows one: a click on
    /// the note opens its folder (owner, 2026-12-17).
    pub(crate) fn bar_rec_file(&self) -> Option<&std::path::Path> {
        let why_not = self.cannot_record.as_ref().is_some_and(|w| !w.is_empty());
        (self.rec_state == rec_state::OFF && !why_not && !self.rec_note.is_empty())
            .then_some(self.status.file.as_deref())
            .flatten()
    }

    /// The recording note as the bar shows it: only while no recording runs, and why
    /// recording is impossible first.
    fn bar_rec_note(&self) -> Option<StatusItem> {
        if self.rec_state != rec_state::OFF {
            return None;
        }
        let (text, error) = match &self.cannot_record {
            Some(why) if !why.is_empty() => (why.clone(), true),
            _ => (
                bar_words(&self.rec_note, self.status.file.as_deref()),
                self.rec_note_bad,
            ),
        };
        item(REC, text, error)
    }

    /// The stream note: the words while no stream runs. What is still missing to
    /// stream is a standing hint, not a transient note.
    fn bar_st_note(&self) -> Option<StatusItem> {
        if self.st_state != st_state::OFF {
            return None;
        }
        let error = self.st_bad && self.rec_state == rec_state::OFF && !self.setup_note_stale();
        let mut it = item(ST, self.stream_text(), error)?;
        if self.st_setup_note {
            it.transient = false;
        }
        Some(it)
    }

    /// Brings the registry in line with the note fields: publishes what is there
    /// (the same words keep their clock), clears what is gone.
    fn sync_status_notes(&self) {
        let mut reg = self.status.items.borrow_mut();
        for (id, want) in [(REC, self.bar_rec_note()), (ST, self.bar_st_note())] {
            match want {
                Some(it) => reg.publish(it),
                None => reg.clear(id),
            }
        }
    }

    /// The bar's note values for the `Outputs` global.
    pub(super) fn push_status_notes(&self, g: &Outputs<'_>) {
        self.sync_status_notes();
        let reg = self.status.items.borrow();
        let find = |id: &str| reg.ordered().into_iter().find(|i| i.id == id).cloned();
        let (rec, st) = (find(REC), find(ST));
        g.set_bar_rec_note(rec.as_ref().map(|i| i.text.as_str()).unwrap_or("").into());
        g.set_bar_rec_note_bad(rec.as_ref().is_some_and(|i| i.class == Class::Error));
        let file = rec.as_ref().and(self.bar_rec_file());
        g.set_bar_rec_file(
            file.map(|f| f.display().to_string())
                .unwrap_or_default()
                .into(),
        );
        g.set_bar_st_note(st.as_ref().map(|i| i.text.as_str()).unwrap_or("").into());
        g.set_bar_st_note_bad(st.is_some_and(|i| i.class == Class::Error));
        g.set_bar_timer(reg.needs_timer());
        let (percent, waiting) = self.status.layer.unwrap_or((0, false));
        g.set_bar_layer_percent(if self.status.layer.is_some() {
            i32::try_from(percent.min(100)).unwrap_or(100)
        } else {
            -1
        });
        g.set_bar_layer_waiting(waiting);
        g.set_bar_layer_owed(i32::try_from(self.status.owed.len()).unwrap_or(i32::MAX));
    }

    /// What the host said about cursor layers, for the status bar's items (ADR-0247
    /// decision 9).
    pub fn cursor_layer_update(&mut self, u: &rbs_app::studio_host::CursorLayerUpdate) {
        use rbs_app::studio_host::CursorLayerUpdate as L;
        match u {
            L::Started { .. } => self.status.layer = Some((0, false)),
            L::Progress(p) => {
                if let Some(l) = self.status.layer.as_mut() {
                    l.0 = *p;
                }
            }
            L::Waiting(w) => {
                if let Some(l) = self.status.layer.as_mut() {
                    l.1 = *w;
                }
            }
            L::Done(_) => self.status.layer = None,
            L::Owed(names) => self.status.owed = names.clone(),
        }
    }

    /// The status bar's Make: asks for every owed layer; the host makes them one
    /// after another and takes each off the offer.
    pub fn make_owed_layers(&self) {
        for name in &self.status.owed {
            self.call(rbs_api::Command::RecordingRenderCursor(
                rbs_api::request::RenderCursor {
                    recording: name.clone(),
                    size: None,
                },
            ));
        }
    }

    /// One step of the bar's clock. A note that expired is cleared at its source, so
    /// Live controls drops it too. Returns whether anything changed.
    pub fn status_tick(
        &mut self,
        elapsed_ms: u32,
        expire_ms: u32,
        crowded: bool,
        stream_hidden: bool,
        held: bool,
    ) -> bool {
        self.sync_status_notes();
        let hidden: &[&str] = if stream_hidden { &[ST] } else { &[] };
        let gone = self
            .status
            .items
            .borrow_mut()
            .tick(elapsed_ms, crowded, hidden, held, expire_ms);
        for id in &gone {
            match id.as_str() {
                REC => self.set_note(String::new(), false),
                ST => {
                    self.st_note.clear();
                    self.st_bad = false;
                }
                _ => {}
            }
        }
        !gone.is_empty()
    }
}

/// The recording note as the status bar says it: the file by its name alone, since
/// the bar has little room; the whole path is the note's tooltip (owner, 2026-12-17).
fn bar_words(note: &str, file: Option<&std::path::Path>) -> String {
    let Some(file) = file else {
        return note.to_owned();
    };
    let Some(name) = file.file_name() else {
        return note.to_owned();
    };
    note.replace(&file.display().to_string(), &name.to_string_lossy())
}

/// A note item: an error never expires, anything else is transient.
fn item(id: &str, text: String, error: bool) -> Option<StatusItem> {
    if text.is_empty() {
        return None;
    }
    Some(StatusItem {
        id: id.into(),
        class: if error { Class::Error } else { Class::Info },
        text,
        transient: !error,
    })
}

#[cfg(test)]
mod tests {

    #[test]
    fn saved_note_expires_only_while_the_bar_is_crowded() {
        let (mut ui, d) = super::super::tests::ui("status-note");
        ui.set_note("Saved a.mp4".into(), false);
        // Room for everything: it stays.
        assert!(!ui.status_tick(60_000, 10_000, false, false, false));
        assert_eq!(ui.rec_note, "Saved a.mp4");
        // Crowded: after ten seconds seen it goes, at its source.
        assert!(!ui.status_tick(9_000, 10_000, true, false, false));
        assert!(ui.status_tick(1_000, 10_000, true, false, false));
        assert_eq!(ui.rec_note, "");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn the_bar_names_the_saved_file_by_its_name_and_keeps_its_path() {
        let (mut ui, d) = super::super::tests::ui("status-file");
        ui.cannot_record = None;
        let file = std::path::Path::new("/Videos/RBS 2026-12-17/RBS 2026-12-17 14-30-06.mkv");
        ui.set_note(format!("Saved {}", file.display()), false);
        ui.status.file = Some(file.to_path_buf());
        let it = ui.bar_rec_note().expect("a note");
        assert_eq!(it.text, "Saved RBS 2026-12-17 14-30-06.mkv");
        assert_eq!(ui.bar_rec_file(), Some(file));
        // Live controls keeps the whole sentence.
        assert_eq!(ui.rec_note, format!("Saved {}", file.display()));
        // Another note names no file.
        ui.set_note("Video encoder: x".into(), false);
        assert_eq!(ui.bar_rec_file(), None);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn the_cursor_layer_items_follow_the_host() {
        use rbs_app::studio_host::CursorLayerUpdate as L;
        let (mut ui, d) = super::super::tests::ui("status-layer");
        ui.cursor_layer_update(&L::Owed(vec!["a.rbs.toml".into(), "b".into()]));
        assert_eq!(ui.status.owed.len(), 2);
        ui.cursor_layer_update(&L::Started {
            file: "a.mkv".into(),
        });
        ui.cursor_layer_update(&L::Progress(42));
        ui.cursor_layer_update(&L::Waiting(true));
        assert_eq!(ui.status.layer, Some((42, true)));
        ui.cursor_layer_update(&L::Waiting(false));
        assert_eq!(ui.status.layer, Some((42, false)));
        ui.cursor_layer_update(&L::Done(Ok("a.cursor.mov".into())));
        assert_eq!(ui.status.layer, None);
        ui.cursor_layer_update(&L::Owed(Vec::new()));
        assert!(ui.status.owed.is_empty());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn an_error_note_never_expires() {
        let (mut ui, d) = super::super::tests::ui("status-error");
        ui.set_note("The recording did not start: disk full".into(), true);
        assert!(!ui.status_tick(600_000, 10_000, true, false, false));
        assert!(!ui.rec_note.is_empty());
        let _ = std::fs::remove_dir_all(d);
    }
}
