//! The Panels menu (View › Panels, Window › Panels): each item toggles its panel
//! (ADR-0172 decision 1). A checked item is an open panel; choosing it closes the
//! panel, which remembers where it was, and choosing an unchecked one opens it
//! there again.

use rbs_ui::workspace::Workspace;
use rbs_ui::{LayoutCommand, Origin};

use super::{App, panel};

impl App {
    /// Entering studio mode opens a closed Preview panel where it opens by default
    /// (ADR-0061) and makes sure the Transition rail is on screen.
    pub(crate) fn studio_mode_layout(&mut self) {
        if let Some(p) = panel("rbs.preview")
            && !self.session.workspace().is_open(&p)
        {
            self.command(LayoutCommand::OpenPanel(p), Origin::Command);
        }
        self.ensure_studio_rail();
    }

    /// Switches to a workspace just loaded; in studio mode it gets its rail.
    pub(crate) fn switch_loaded(&mut self, ws: Workspace) {
        self.command(LayoutCommand::Switch(ws), Origin::Command);
        self.ensure_studio_rail();
    }

    /// In studio mode the Transition rail is always on screen (owner, 2026-12-16): a
    /// workspace without it gets the Pictures area, or the Transition panel beside
    /// a loose Preview or Program.
    fn ensure_studio_rail(&mut self) {
        if !self.studio.studio_mode {
            return;
        }
        if let Some(p) = self.session.workspace().studio_rail_missing() {
            self.command(LayoutCommand::OpenPanel(p), Origin::Command);
        }
    }

    /// Runs a Panels menu item for panel `id`.
    pub(crate) fn toggle_from_panels_menu(&mut self, id: &str) {
        let Some(id) = panel(id) else {
            return;
        };
        if self.session.workspace().is_open(&id) {
            self.command(LayoutCommand::ClosePanel(id), Origin::Command);
            return;
        }
        self.command(LayoutCommand::OpenPanel(id.clone()), Origin::Command);
        if self
            .session
            .workspace()
            .main_layout()
            .is_some_and(|m| m.group_of(&id).is_some())
        {
            self.reveal = Some(id.clone());
            self.dismiss_flyout = false;
        }
        self.raise_host_of(&id);
    }
}
