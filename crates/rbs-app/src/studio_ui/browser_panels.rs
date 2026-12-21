//! Browser panels in the window (ADR-0278): the panels' rows, the shown page's picture
//! and the pop-ups its page opens (`crate::browser_panel_ui` draws them).

use super::*;

impl StudioUi {
    /// Takes a browser panel update; true when it was one.
    pub(super) fn browser_panel_update(&mut self, u: &Update) -> bool {
        match u {
            Update::BrowserPanel { id, picture } => {
                crate::browser_panel_ui::picture(id.clone(), picture.clone());
                true
            }
            Update::BrowserPanelSite { id, site } => {
                crate::browser_panel_ui::set_site(id, site.as_deref());
                true
            }
            Update::BrowserPanels(rows) => {
                crate::browser_panel_ui::set_rows(rows.clone());
                true
            }
            // The host checked it: https, a user gesture, at most one a second
            // (ADR-0278 decision 11). Never logged: it may carry a token.
            Update::BrowserPanelPopup(address) => {
                if !crate::reveal::open_url(address) {
                    rbs_core::warn!(
                        rbs_core::log::Area::App,
                        "the system browser did not start for a browser panel's pop-up"
                    );
                }
                true
            }
            _ => false,
        }
    }
}
