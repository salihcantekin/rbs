//! What the Guests panel reads from the scene list (ADR-0208 rule 3b).

use rbs_app::studio_host::SourceKind;

use crate::studio_ui::StudioUi;

/// The scenes and guest source names the panel needs, copied out of the scene list.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GuestFacts {
    /// The canvas's scenes `(id, name)`, in panel order.
    pub scenes: Vec<(u32, String)>,
    /// The scene on air.
    pub program: u32,
    /// Every guest source `(id, name)`.
    pub guests: Vec<(u32, String)>,
}

impl StudioUi {
    /// The scenes and guest sources, empty before the first scene list arrives.
    pub fn guest_facts(&self) -> GuestFacts {
        let Some(l) = &self.scene_list else {
            return GuestFacts::default();
        };
        GuestFacts {
            scenes: l
                .scenes
                .iter()
                .map(|s| (s.id.get(), s.name.clone()))
                .collect(),
            program: l.program.get(),
            guests: l
                .sources
                .iter()
                .filter(|s| s.kind == Some(SourceKind::Guest))
                .map(|s| (s.id.get(), s.name.clone()))
                .collect(),
        }
    }
}
