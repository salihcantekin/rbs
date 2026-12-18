//! The studio's status bar items (ADR-0254): the recording and stream notes, the
//! stream's words while it runs, the disk left and the markers chip.
//!
//! The notes stay fields of the studio UI (Live controls shows them too); the
//! registry adds the order, the "error never expires" rule and the expiry clock for
//! the transient ones ("Saved ...", "Video encoder: ..."). A note that expires or is
//! dismissed is cleared here, at its source.

use super::*;
use rbs_app::host_text::text;
use rbs_ui::status_bar::{Class, StatusItem};
use rbs_ui::text::Message;

/// The recording note's id.
pub(crate) const REC: &str = "rec-note";
/// The stream's id: its words while it runs, its note while it does not.
pub(crate) const ST: &str = "stream";
/// The disk left for the running recording (ADR-0226).
pub(crate) const DISK: &str = "disk";
/// The markers chip (ADR-0089 decision 10).
pub(crate) const MARKERS: &str = "markers";
/// The cursor layer being made (ADR-0247 decision 9).
pub(crate) const LAYER: &str = "cursor-layer";
/// The owed cursor layers; a click makes them (ADR-0247 decision 9).
pub(crate) const OWED: &str = "cursor-owed";

/// The file the recording note names.
#[derive(Default)]
pub(crate) struct BarNotes {
    /// The last recording's file, while the recording note names it: the bar shows
    /// its name alone and a click opens its folder (owner, 2026-12-17).
    pub(crate) file: Option<std::path::PathBuf>,
    /// Why recording is impossible, as the user dismissed it from the bar: it stays
    /// away until the reason changes.
    pub(crate) why_dismissed: Option<String>,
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
        let why_not = self
            .cannot_record
            .as_ref()
            .is_some_and(|w| !w.is_empty() && self.status.why_dismissed.as_ref() != Some(w));
        (self.rec_state == rec_state::OFF && !why_not && !self.rec_note.is_empty())
            .then_some(self.status.file.as_deref())
            .flatten()
    }

    /// The recording note as the bar shows it: only while no recording runs, and why
    /// recording is impossible first (until dismissed). A saved file's note is a chip
    /// that shows the file in its folder.
    fn bar_rec_note(&self) -> Option<StatusItem> {
        if self.rec_state != rec_state::OFF {
            return None;
        }
        let why = self
            .cannot_record
            .as_ref()
            .filter(|w| !w.is_empty() && self.status.why_dismissed.as_ref() != Some(*w));
        let (words, error) = match why {
            Some(why) => (why.clone(), true),
            None => (
                bar_words(&self.rec_note, self.status.file.as_deref()),
                self.rec_note_bad,
            ),
        };
        let mut it = item(REC, words, error)?.named(text(&Message::status_recording_name()));
        if let (false, Some(file)) = (error, self.bar_rec_file()) {
            let spoken = text(&Message::status_saved_spoken(it.text.clone()));
            it = it
                .icon("folder")
                .tip(file.display().to_string())
                .spoken(spoken)
                .actionable(true);
        }
        Some(it)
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

    /// The studio's items for the bar, by id (`None`: not shown now).
    pub(crate) fn bar_items(&self) -> [(&'static str, Option<StatusItem>); 6] {
        [
            (REC, self.bar_rec_note()),
            (ST, self.bar_stream()),
            (DISK, self.bar_disk()),
            (MARKERS, self.bar_markers()),
            (LAYER, self.bar_layer()),
            (OWED, self.bar_owed()),
        ]
    }

    /// The cursor layer being made, and that it waits while an output is live.
    fn bar_layer(&self) -> Option<StatusItem> {
        let (percent, waiting) = self.status.layer?;
        let percent = i64::from(percent.min(100));
        let words = if waiting {
            Message::status_cursor_layer_waiting(percent)
        } else {
            Message::status_cursor_layer(percent)
        };
        Some(
            StatusItem::new(LAYER, Class::Info, text(&words))
                .named(text(&Message::status_cursor_layer_name()))
                .value(format!("{percent} %")),
        )
    }

    /// The owed cursor layers; a click asks for every one ([`Self::make_owed_layers`]).
    fn bar_owed(&self) -> Option<StatusItem> {
        if self.status.owed.is_empty() {
            return None;
        }
        let n = u32::try_from(self.status.owed.len()).unwrap_or(u32::MAX);
        let words = text(&Message::status_cursor_owed(n));
        Some(
            StatusItem::new(OWED, Class::Control, words.clone())
                .named(text(&Message::status_cursor_owed_name()))
                .icon("play")
                .tip(text(&Message::status_cursor_owed_tip()))
                .spoken(text(&Message::status_cursor_owed_spoken(words)))
                .actionable(true),
        )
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

    /// The status bar's owed layers chip: asks for every owed layer; the host makes
    /// them one after another and takes each off the offer.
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

    /// The stream's words while it runs, else its note.
    fn bar_stream(&self) -> Option<StatusItem> {
        let it = if self.st_state == st_state::OFF {
            self.bar_st_note()?
        } else {
            let words = self.stream_text();
            if words.is_empty() {
                return None;
            }
            StatusItem::new(ST, Class::Info, words)
        };
        Some(it.named(text(&Message::status_stream_name())))
    }

    /// About how long the disk lasts for the running recording, once the rate is known.
    fn bar_disk(&self) -> Option<StatusItem> {
        let minutes = self.disk_left_minutes();
        let recording = self.rec_state != rec_state::OFF || self.vertical_rec == VerticalOut::On;
        if minutes < 0 || !recording {
            return None;
        }
        let words = if minutes >= 120 {
            Message::status_disk_hours(minutes / 60)
        } else {
            Message::status_disk_minutes(minutes)
        };
        let class = if minutes < 30 {
            Class::Warning
        } else {
            Class::Info
        };
        Some(StatusItem::new(DISK, class, text(&words)).named(text(&Message::status_disk_name())))
    }

    /// The running recording's manual markers, while it writes an editor project; a
    /// click adds one.
    fn bar_markers(&self) -> Option<StatusItem> {
        if !(self.rec_markers_shown && self.rec_state == rec_state::RECORDING) {
            return None;
        }
        let n = self.rec_markers;
        Some(
            StatusItem::new(MARKERS, Class::Control, n.to_string())
                .named(text(&Message::status_markers_name()))
                .icon("flag")
                .tip(text(&Message::status_markers_tip()))
                .spoken(text(&Message::status_markers_spoken(n as i64)))
                .actionable(true),
        )
    }

    /// The bar's item `id` expired or was dismissed: its note goes at its source, so
    /// Live controls drops it too.
    pub(crate) fn bar_item_gone(&mut self, id: &str) {
        match id {
            REC => {
                self.set_note(String::new(), false);
                self.status.why_dismissed = self.cannot_record.clone();
            }
            ST => {
                self.st_note.clear();
                self.st_bad = false;
            }
            _ => {}
        }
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
fn item(id: &str, words: String, error: bool) -> Option<StatusItem> {
    if words.is_empty() {
        return None;
    }
    let class = if error { Class::Error } else { Class::Info };
    Some(StatusItem::new(id, class, words).transient(!error))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rbs_ui::status_bar::StatusItems;

    /// The registry as the bar holds it after the studio's items are published.
    fn publish(ui: &StudioUi, reg: &mut StatusItems) {
        for (id, it) in ui.bar_items() {
            match it {
                Some(it) => reg.publish(it),
                None => reg.clear(id),
            }
        }
    }

    #[test]
    fn the_cursor_layer_items_follow_the_host() {
        use rbs_app::studio_host::CursorLayerUpdate as L;
        let (mut ui, d) = super::super::tests::ui("status-layer");
        ui.cursor_layer_update(&L::Owed(vec!["a.rbs.toml".into(), "b".into()]));
        let owed = ui.bar_owed().unwrap();
        assert_eq!(owed.text, "2 cursor layers not made");
        assert!(owed.actionable);
        ui.cursor_layer_update(&L::Started {
            file: "a.mkv".into(),
        });
        ui.cursor_layer_update(&L::Progress(42));
        assert_eq!(ui.bar_layer().unwrap().text, "Cursor layer 42 %");
        ui.cursor_layer_update(&L::Waiting(true));
        assert_eq!(
            ui.bar_layer().unwrap().text,
            "Cursor layer waits while live · 42 %"
        );
        ui.cursor_layer_update(&L::Waiting(false));
        assert_eq!(ui.status.layer, Some((42, false)));
        ui.cursor_layer_update(&L::Done(Ok("a.cursor.mov".into())));
        assert!(ui.bar_layer().is_none());
        ui.cursor_layer_update(&L::Owed(Vec::new()));
        assert!(ui.bar_owed().is_none());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn saved_note_expires_only_while_the_bar_is_crowded() {
        let (mut ui, d) = super::super::tests::ui("status-note");
        ui.cannot_record = None;
        ui.set_note("Saved a.mp4".into(), false);
        let mut reg = StatusItems::new();
        publish(&ui, &mut reg);
        // Room for everything: it stays.
        assert!(reg.tick(60_000, false, &[], false, 10_000).is_empty());
        // Crowded: after ten seconds seen it goes, and the app clears it at its source.
        assert!(reg.tick(9_000, true, &[], false, 10_000).is_empty());
        let gone = reg.tick(1_000, true, &[], false, 10_000);
        assert_eq!(gone, [REC]);
        ui.bar_item_gone(REC);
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
        assert!(it.actionable, "a click shows the file");
        assert_eq!(it.icon, "folder");
        assert_eq!(it.tip, file.display().to_string());
        assert_eq!(ui.bar_rec_file(), Some(file));
        // Live controls keeps the whole sentence.
        assert_eq!(ui.rec_note, format!("Saved {}", file.display()));
        // Another note names no file, and is words, not a chip.
        ui.set_note("Video encoder: x".into(), false);
        assert_eq!(ui.bar_rec_file(), None);
        assert!(!ui.bar_rec_note().expect("a note").actionable);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn an_error_note_never_expires_and_goes_when_dismissed() {
        let (mut ui, d) = super::super::tests::ui("status-error");
        ui.cannot_record = None;
        ui.set_note("The recording did not start: disk full".into(), true);
        let mut reg = StatusItems::new();
        publish(&ui, &mut reg);
        assert!(reg.tick(600_000, true, &[], false, 10_000).is_empty());
        assert!(!ui.rec_note.is_empty());
        ui.bar_item_gone(REC);
        assert!(ui.bar_rec_note().is_none());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn why_recording_is_impossible_stays_away_once_dismissed_until_it_changes() {
        let (mut ui, d) = super::super::tests::ui("status-why");
        ui.cannot_record = Some("No encoder.".into());
        assert_eq!(ui.bar_rec_note().expect("the reason").class, Class::Error);
        ui.bar_item_gone(REC);
        assert!(ui.bar_rec_note().is_none());
        ui.cannot_record = Some("No disk.".into());
        assert_eq!(ui.bar_rec_note().expect("the new reason").text, "No disk.");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn disk_and_markers_show_only_while_recording() {
        let (mut ui, d) = super::super::tests::ui("status-rec");
        ui.view.disk_left = Some(25);
        ui.rec_markers_shown = true;
        ui.rec_markers = 3;
        assert!(ui.bar_disk().is_none());
        assert!(ui.bar_markers().is_none());
        ui.rec_state = rec_state::RECORDING;
        let disk = ui.bar_disk().expect("the disk left");
        assert_eq!(disk.text, "≈ 25 min left");
        assert_eq!(disk.class, Class::Warning, "under half an hour warns");
        ui.view.disk_left = Some(185);
        assert_eq!(ui.bar_disk().expect("hours").text, "≈ 3 h left");
        let m = ui.bar_markers().expect("the markers chip");
        assert_eq!(m.text, "3");
        assert!(m.actionable);
        let _ = std::fs::remove_dir_all(d);
    }
}
