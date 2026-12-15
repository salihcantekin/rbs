//! The status bar's recording and stream notes through the registry (ADR-0254).
//!
//! The notes stay fields of the studio UI (Live controls shows them too); the
//! registry adds the order, the "error never expires" rule and the expiry clock for
//! the transient ones ("Saved ...", "Video encoder: ...").

use super::*;
use rbs_ui::status_bar::{Class, StatusItem};

const REC: &str = "rec-note";
const ST: &str = "st-note";

impl StudioUi {
    /// Sets the recording note shown in Live controls and the status bar.
    pub(super) fn set_note(&mut self, note: String, bad: bool) {
        self.rec_note = note;
        self.rec_note_bad = bad;
    }

    /// The recording note as the bar shows it: only while no recording runs, and why
    /// recording is impossible first.
    fn bar_rec_note(&self) -> Option<StatusItem> {
        if self.rec_state != rec_state::OFF {
            return None;
        }
        let (text, error) = match &self.cannot_record {
            Some(why) if !why.is_empty() => (why.clone(), true),
            _ => (self.rec_note.clone(), self.rec_note_bad),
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
        let mut reg = self.status.borrow_mut();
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
        let reg = self.status.borrow();
        let find = |id: &str| reg.ordered().into_iter().find(|i| i.id == id).cloned();
        let (rec, st) = (find(REC), find(ST));
        g.set_bar_rec_note(rec.as_ref().map(|i| i.text.as_str()).unwrap_or("").into());
        g.set_bar_rec_note_bad(rec.is_some_and(|i| i.class == Class::Error));
        g.set_bar_st_note(st.as_ref().map(|i| i.text.as_str()).unwrap_or("").into());
        g.set_bar_st_note_bad(st.is_some_and(|i| i.class == Class::Error));
        g.set_bar_timer(reg.needs_timer());
    }

    /// One step of the bar's clock. A note that expired is cleared at its source, so
    /// Live controls drops it too. Returns whether anything changed.
    pub fn status_tick(
        &mut self,
        elapsed_ms: u32,
        expire_ms: u32,
        visible: usize,
        held: bool,
    ) -> bool {
        self.sync_status_notes();
        let gone = self
            .status
            .borrow_mut()
            .tick(elapsed_ms, visible, held, expire_ms);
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
    use super::*;

    #[test]
    fn saved_note_expires_only_while_the_bar_is_crowded() {
        let (mut ui, d) = super::super::tests::ui("status-note");
        ui.set_note("Saved a.mp4".into(), false);
        // Room for every note: it stays.
        assert!(!ui.status_tick(60_000, 10_000, 1, false));
        assert_eq!(ui.rec_note, "Saved a.mp4");
        // Crowded (one of two shown): after ten seconds seen it goes, at its source.
        ui.set_note("Saved a.mp4".into(), false);
        ui.st_note = "The stream ended before it reached the server.".into();
        assert!(!ui.status_tick(9_000, 10_000, 1, false));
        assert!(ui.status_tick(1_000, 10_000, 1, false));
        assert_eq!(ui.rec_note, "");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn an_error_note_never_expires() {
        let (mut ui, d) = super::super::tests::ui("status-error");
        ui.set_note("The recording did not start: disk full".into(), true);
        ui.st_note = "x".into();
        assert!(!ui.status_tick(600_000, 10_000, 1, false));
        assert!(!ui.rec_note.is_empty());
        let _ = std::fs::remove_dir_all(d);
    }
}
