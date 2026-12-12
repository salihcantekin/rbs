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
        }
    }
}
