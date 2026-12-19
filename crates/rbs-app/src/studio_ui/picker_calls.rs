//! The searchable picker's operations (Add source, Add existing source, fonts; design
//! system, "Searchable picker"): opening and closing it, the filter, a pick, "Look
//! again", the pictures of display and window rows (ADR-0077) and what it shows.

use rbs_app::studio_host::{Command, SourceEntry, SourceKind, SourceRow, Target};
use rbs_scene::model::SourceId;
use rbs_ui::text::Message as Msg;

/// `message` in the window's words.
fn t(message: &Msg) -> String {
    rbs_app::host_text::text(message)
}

use super::{StudioUi, THUMB_REQUEST, THUMBS_PER_LIST, add_picker};

impl StudioUi {
    /// Opens the Add source picker for a source type (its devices are listed by the
    /// studio and fill the rows when they arrive) or for the sources already made.
    /// A picker that is open is replaced.
    pub fn open_add_picker(&mut self, what: crate::menu_bar::AddWhat) {
        use crate::menu_bar::AddWhat;
        let picker = match what {
            AddWhat::Kind(code) => {
                let Some(kind) = self.kind_list.get(code as usize).copied() else {
                    return;
                };
                self.list_kind_targets(kind);
                add_picker::AddPicker::for_kind(kind)
            }
            AddWhat::Existing => add_picker::AddPicker::existing(&self.existing),
        };
        self.add_picker = Some(picker);
        self.picker_dirty = true;
    }

    /// The picker was closed or cancelled: a late answer fills nothing.
    pub fn close_add_picker(&mut self) {
        let pictured = self
            .add_picker
            .as_ref()
            .is_some_and(|p| p.kind().is_some_and(super::source_look::pictured));
        self.add_picker = None;
        self.picker_dirty = false;
        // The grabs end with the list (ADR-0077), unless the Source tab still shows one.
        if pictured && self.source_targets_for.is_none() {
            self.send(Command::StopThumbnails);
        }
    }

    /// "Look again" after an empty answer: the kind's targets are listed again.
    pub fn retry_add_picker(&mut self) {
        if let Some(kind) = self.add_picker.as_mut().and_then(|p| p.look_again()) {
            self.picker_dirty = true;
            self.list_kind_targets(kind);
        }
    }

    /// Asks for the pictures of the picker's display or window rows that have none yet,
    /// a few at a time, while it is open (ADR-0077: the grabs are the host's, off the
    /// control thread, and end when the list closes).
    pub(super) fn ask_picker_pictures(&mut self) {
        let Some(p) = &self.add_picker else { return };
        let Some(kind) = p.kind().filter(|k| super::source_look::pictured(*k)) else {
            return;
        };
        let asked: Vec<(String, String)> = p
            .rows()
            .into_iter()
            .filter_map(|r| r.picture)
            .filter(|key| !self.source_pictures.contains_key(key))
            .take(THUMBS_PER_LIST)
            .collect();
        if !asked.is_empty() {
            self.send(Command::GrabThumbnails {
                kind,
                rows: asked,
                max: (THUMB_REQUEST.0, THUMB_REQUEST.1),
            });
        }
    }

    /// "Capture audio too" in the Add source dialog was checked or unchecked.
    pub fn set_picker_audio(&mut self, on: bool) {
        if let Some(p) = &mut self.add_picker {
            p.set_audio(on);
            self.picker_dirty = true;
        }
    }

    pub fn filter_add_picker(&mut self, text: &str) {
        if let Some(p) = &mut self.add_picker {
            p.set_query(text);
            self.picker_dirty = true;
            self.ask_picker_pictures();
        }
    }

    /// A row was chosen (`index` is of the picker's listing, see [`add_picker::Row`]).
    /// Returns whether something was added, so the caller closes the dialog.
    pub fn choose_add_picker(&mut self, index: usize) -> bool {
        let pick = self
            .add_picker
            .as_ref()
            .and_then(|p| p.pick(index))
            .cloned();
        match pick {
            Some(add_picker::Pick::Target(kind, target)) => {
                let audio = self.add_picker.as_ref().is_some_and(|p| p.audio());
                self.adding = true;
                self.deleted.clear();
                // A camera without a microphone of its own adds just the camera.
                let with_sound =
                    audio && !target.picker && (kind != SourceKind::Camera || target.mic.is_some());
                // A camera another source already captures is placed again: a second
                // source would take the device from the first (`one_device.rs`).
                match self.capturing_source(kind, &target).map(|s| s.id) {
                    Some(id) => self.add_existing_source(id.get() as i32),
                    None => self.add_target(kind, target, with_sound, false),
                }
            }
            Some(add_picker::Pick::Existing(id)) => self.add_existing_source(id.get() as i32),
            Some(add_picker::Pick::Font(id, family)) => {
                self.set_text_value(id.get() as i32, rbs_sources::types::keys::FONT, &family);
            }
            None => return false,
        }
        self.add_picker = None;
        true
    }

    /// The source that already captures `target`'s device, when `kind` takes one source
    /// per target (a camera): Add source places it again instead of adding a source.
    fn capturing_source(&self, kind: SourceKind, target: &Target) -> Option<&SourceEntry> {
        capturing(&self.scene_list.as_ref()?.sources, kind, target)
    }

    /// The note for choosing row `index` of the Add source dialog when it places a
    /// source again instead of adding one (see [`Self::choose_add_picker`]); asked
    /// before the choice, which closes the dialog.
    pub fn placed_again_note(&self, index: usize) -> Option<String> {
        let Some(add_picker::Pick::Target(kind, target)) = self.add_picker.as_ref()?.pick(index)
        else {
            return None;
        };
        let source = self.capturing_source(*kind, target)?;
        Some(rbs_ui::text::show(&Msg::app_sn_camera_placed_again(
            &source.name,
        )))
    }

    /// What the dialog shows now, once after each change.
    pub fn take_picker_view(&mut self) -> Option<PickerView> {
        if !std::mem::take(&mut self.picker_dirty) {
            return None;
        }
        let p = self.add_picker.as_ref()?;
        let what = p
            .kind()
            .map_or("existing source".to_owned(), |k| k.label().to_lowercase());
        let rows = p.rows();
        let pictures = rows
            .iter()
            .map(|r| {
                r.picture
                    .as_ref()
                    .and_then(|key| self.source_pictures.get(key).cloned())
            })
            .collect();
        let (icon, hint) = p.header();
        Some(PickerView {
            title: if p.is_fonts() {
                t(&Msg::app_sm_choose_font())
            } else {
                t(&Msg::app_sm_add_what(what))
            },
            icon,
            hint,
            fonts: p.is_fonts(),
            status: p.status(),
            can_retry: p.kind().is_some(),
            rows,
            pictures,
            offers_audio: p.offers_audio(),
            offers_mic: p.offers_microphone(),
            audio: p.audio(),
        })
    }
}

/// The Add source dialog's content ([`StudioUi::take_picker_view`]).
pub struct PickerView {
    pub title: String,
    /// The picker lists font families (a text source's Font).
    pub fonts: bool,
    pub status: add_picker::Status,
    pub rows: Vec<add_picker::Row>,
    /// Each row's picture, once it came (displays and windows, ADR-0077).
    pub pictures: Vec<Option<slint::Image>>,
    /// The header's icon name and the line that says what to pick.
    pub icon: &'static str,
    pub hint: String,
    /// An empty answer can be asked again ("Look again").
    pub can_retry: bool,
    /// Show "Capture audio too" (displays and windows) and whether it is checked.
    pub offers_audio: bool,
    /// The dialog offers "Add its microphone too" (a camera with a microphone of its own).
    pub offers_mic: bool,
    pub audio: bool,
}

/// What "Add existing source" offers: each placed source of the collection that is
/// not global. A source this scene already has is offered while it has a picture, so it
/// can be placed a second time with a box of its own (ADR-0189); one with only sound
/// is not, as a second placement would change nothing.
pub(super) fn existing_choices(
    sources: &[SourceEntry],
    rows: &[SourceRow],
) -> Vec<(SourceId, String, Option<SourceKind>)> {
    sources
        .iter()
        .filter(|s| s.placed && !s.global)
        .filter(|s| {
            rows.iter()
                .filter(|r| r.id == s.id)
                .all(|r| r.layout.is_some())
        })
        .map(|s| (s.id, s.name.clone(), s.kind))
        .collect()
}

/// The source of `sources` that captures `target`'s device, when `kind` takes one
/// source per target (`rbs_sources::exclusive_device`).
fn capturing<'a>(
    sources: &'a [SourceEntry],
    kind: SourceKind,
    target: &Target,
) -> Option<&'a SourceEntry> {
    let device = rbs_sources::exclusive_device(&kind.type_id(), &target.adapter, &target.target)?;
    sources
        .iter()
        .find(|s| s.device.as_deref() == Some(device.as_str()))
}

#[cfg(test)]
mod tests {
    use rbs_app::studio_host::{SourceEntry, SourceKind};
    use rbs_scene::model::SourceId;

    use super::{capturing, existing_choices};
    use crate::studio_ui::multi_select::member_tests::row;

    fn entry(id: u32, placed: bool, global: bool) -> SourceEntry {
        SourceEntry {
            id: SourceId::from_raw(id),
            name: format!("S{id}"),
            kind: Some(SourceKind::Color),
            type_id: rbs_graph::node::NodeTypeId::new_static("org.rbs.source.color"),
            type_missing: false,
            global,
            glide: None,
            record_separately: Default::default(),
            placed,
            device: None,
        }
    }

    /// A picture already in this scene is offered for a second placement (ADR-0189);
    /// sound only in this scene, a global source and one placed nowhere are not.
    #[test]
    fn a_picture_in_this_scene_is_offered_again_and_its_sound_alone_is_not() {
        let mut mic = row(3, None, 0.0);
        mic.layout = None;
        let rows = vec![row(1, None, 0.0), mic];
        let sources = [
            entry(1, true, false),
            entry(2, true, false),
            entry(3, true, false),
            entry(4, false, false),
            entry(5, true, true),
        ];
        let ids: Vec<u32> = existing_choices(&sources, &rows)
            .iter()
            .map(|(id, _, _)| id.get())
            .collect();
        assert_eq!(ids, [1, 2]);
    }

    /// Add source of a camera another source captures finds that source (it is placed
    /// again); another camera, or a display of the same target id, finds none.
    #[test]
    fn a_camera_in_use_is_found_by_its_device_and_other_kinds_never() {
        let target = |adapter: &str, id: &str| rbs_app::studio_host::Target {
            name: id.into(),
            adapter: adapter.into(),
            target: id.into(),
            is_default: false,
            size: None,
            app: None,
            recent: None,
            picker: false,
            mic: None,
            sound: false,
            presence: None,
            display: None,
        };
        let camera = SourceKind::Camera;
        let mut brio = entry(7, true, false);
        brio.device = rbs_sources::exclusive_device(&camera.type_id(), "mf", "cam:brio");
        let sources = [entry(1, true, false), brio];
        let found = capturing(&sources, camera, &target("mf", "cam:brio"));
        assert_eq!(found.map(|s| s.id), Some(SourceId::from_raw(7)));
        assert!(capturing(&sources, camera, &target("mf", "cam:other")).is_none());
        assert!(capturing(&sources, SourceKind::Screen, &target("mf", "cam:brio")).is_none());
    }
}
