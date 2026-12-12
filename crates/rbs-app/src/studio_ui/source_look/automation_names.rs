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
        }
    }
}

/// Whether the source type `type_id` has a sound track.
fn has_sound(type_id: &rbs_graph::node::NodeTypeId) -> bool {
    rbs_sources::source_type(type_id).is_some_and(|t| t.tracks.sound)
}
