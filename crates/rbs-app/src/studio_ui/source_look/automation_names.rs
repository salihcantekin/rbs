//! The scene and source names the Automation panel's summaries use (ADR-0200 phase 2).

use rbs_app::automation_panel::Names;

use crate::studio_ui::StudioUi;

/// Scene and source names copied out of the scene list.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AutomationNames {
    /// `(id, name)` of each scene.
    pub scenes: Vec<(u32, String)>,
    /// `(id, name)` of each source of the collection.
    pub sources: Vec<(u32, String)>,
    /// Ids of the sources that make sound (a sound-only type, or a type with both
    /// tracks), for a rule that listens to a source's level.
    pub with_sound: Vec<u32>,
    /// Ids of the sources that play to an end (media files, slide shows), for a
    /// media-ended rule (ADR-0200 decision 13).
    pub plays_to_end: Vec<u32>,
    /// Of those, the ones whose type turns Loop on when the source leaves it unset.
    pub loops_by_default: Vec<u32>,
}

impl Names for AutomationNames {
    fn scene(&self, id: u64) -> Option<String> {
        find(&self.scenes, id)
    }

    fn source(&self, id: u64) -> Option<String> {
        find(&self.sources, id)
    }

    fn item(&self, _id: u64) -> Option<String> {
        // Scene items of every scene are not in the window; the summary says "a source".
        None
    }
}

impl AutomationNames {
    /// `(id, name)` of each source that makes sound.
    pub fn sound_sources(&self) -> Vec<(u32, String)> {
        self.sources
            .iter()
            .filter(|(id, _)| self.with_sound.contains(id))
            .cloned()
            .collect()
    }

    /// `(id, name)` of each source that plays to an end.
    pub fn ending_sources(&self) -> Vec<(u32, String)> {
        self.sources
            .iter()
            .filter(|(id, _)| self.plays_to_end.contains(id))
            .cloned()
            .collect()
    }
}

fn find(list: &[(u32, String)], id: u64) -> Option<String> {
    list.iter()
        .find(|(i, _)| u64::from(*i) == id)
        .map(|(_, n)| n.clone())
}

impl StudioUi {
    /// The names, empty before the first scene list arrives.
    pub fn automation_names(&self) -> AutomationNames {
        let Some(l) = &self.scene_list else {
            return AutomationNames::default();
        };
        AutomationNames {
            scenes: l
                .scenes
                .iter()
                .map(|s| (s.id.get(), s.name.clone()))
                .collect(),
            sources: l
                .sources
                .iter()
                .map(|s| (s.id.get(), s.name.clone()))
                .collect(),
            with_sound: l
                .sources
                .iter()
                .filter(|s| has_sound(&s.type_id))
                .map(|s| s.id.get())
                .collect(),
            plays_to_end: l
                .sources
                .iter()
                .filter(|s| rbs_sources::source_type(&s.type_id).is_some_and(|t| t.plays_to_end))
                .map(|s| s.id.get())
                .collect(),
            loops_by_default: l
                .sources
                .iter()
                .filter(|s| loop_default(&s.type_id))
                .map(|s| s.id.get())
                .collect(),
        }
    }
}

/// Whether the source type `type_id` has a Loop switch that is on by default.
pub fn loop_default(type_id: &rbs_graph::node::NodeTypeId) -> bool {
    use rbs_params::FieldKind;
    use rbs_params::doc::DocKind;
    rbs_sources::schema::schema(type_id)
        .and_then(|fields| {
            fields
                .iter()
                .find(|f| f.key == rbs_sources::types::keys::LOOP)
        })
        .is_some_and(|f| {
            matches!(
                f.kind,
                DocKind::Plain {
                    kind: FieldKind::Toggle { default: true },
                    ..
                }
            )
        })
}

/// Whether the source type `type_id` has a sound track.
fn has_sound(type_id: &rbs_graph::node::NodeTypeId) -> bool {
    rbs_sources::source_type(type_id).is_some_and(|t| t.tracks.sound)
}
