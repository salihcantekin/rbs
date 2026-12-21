//! Browser panels in the window (ADR-0278): the panel page's picture and the pop-ups
//! its page opens. The panel layer that draws the picture comes with the panel UI.

use super::*;

impl StudioUi {
    /// Takes a browser panel update; true when it was one.
    pub(super) fn browser_panel_update(&mut self, u: &Update) -> bool {
        match u {
            Update::BrowserPanel { .. } => true,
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
