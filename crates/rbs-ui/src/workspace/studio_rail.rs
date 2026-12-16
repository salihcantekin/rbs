//! Studio mode always shows its Transition rail (owner, 2026-12-16).

use super::{PanelId, Workspace, main_has_no_pictures};

impl Workspace {
    /// What to open so studio mode shows its Transition rail (owner, 2026-12-16):
    /// `None` when the main window has the Pictures leaf or the Transition panel is
    /// open; the Pictures leaf when no loose Preview or Program is open; else the
    /// Transition panel.
    pub fn studio_rail_missing(&self) -> Option<PanelId> {
        let transition = crate::panel::id("rbs.transition");
        if !main_has_no_pictures(self) || self.is_open(&transition) {
            return None;
        }
        let loose = self.is_open(&crate::panel::id("rbs.preview"))
            || self.is_open(&crate::panel::id("rbs.program"));
        Some(if loose {
            transition
        } else {
            crate::panel::id("rbs.pictures")
        })
    }
}

#[cfg(test)]
mod tests {
    use crate::builtin;
    use crate::panel::id;
    use crate::workspace::Workspace;

    const LOOSE: &str = r#"format = 3
name = "Old live"

[[windows]]
kind = "main"

[windows.centre]
split = "vertical"
ratios = [0.7, 0.3]

[[windows.centre.children]]
split = "horizontal"
ratios = [0.5, 0.5]

[[windows.centre.children.children]]
tabs = ["rbs.preview"]

[[windows.centre.children.children]]
tabs = ["rbs.program"]

[[windows.centre.children]]
tabs = ["rbs.mixer"]
"#;

    #[test]
    fn a_saved_preview_program_split_loads_as_the_pictures_area() {
        let ws = Workspace::from_toml(LOOSE).unwrap();
        assert!(ws.main().pictures_leaf().is_some());
        assert!(ws.is_open(&id("rbs.mixer")));
        assert_eq!(ws.studio_rail_missing(), None);
    }

    #[test]
    fn a_workspace_without_the_rail_asks_for_it() {
        assert_eq!(builtin::edit().studio_rail_missing(), None);
        assert_eq!(builtin::live().studio_rail_missing(), None);
        // Program alone: the Transition panel beside it.
        let mut ws = builtin::minimal();
        assert_eq!(ws.studio_rail_missing(), Some(id("rbs.transition")));
        ws.open(id("rbs.transition")).unwrap();
        assert_eq!(ws.studio_rail_missing(), None);
        // No picture at all: the Pictures area, which brings the rail.
        let mut ws = Workspace::from_toml(
            LOOSE
                .replace("rbs.preview", "rbs.stats")
                .replace("rbs.program", "rbs.scenes")
                .as_str(),
        )
        .unwrap();
        assert_eq!(ws.studio_rail_missing(), Some(id("rbs.pictures")));
        ws.open(id("rbs.pictures")).unwrap();
        assert_eq!(ws.studio_rail_missing(), None);
    }
}
