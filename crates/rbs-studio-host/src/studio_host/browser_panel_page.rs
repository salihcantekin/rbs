//! The page of an open browser panel (ADR-0278 decisions 5, 6 and 8): the host starts
//! it on the browser tree every browser source uses, outside the scene graph, so a
//! studio restart or a collection switch leaves it running. It has its own slot class
//! ([`super::browser_panel::RUNNING_MAX`] pages, its own budget), runs only while its
//! panel is open, paints once a second while the panel is hidden, and has no sound.
//!
//! The order only hands out a free slot: a running panel is never stopped for another
//! one (decision 6). When the running panel closes, the panel the window opened first
//! among those waiting gets the slot.

use std::sync::Arc;
use std::time::Duration;

use rbs_api::request::BrowserPanelState;
use rbs_core::time::Timestamp;
use rbs_sources::{
    BROWSER_RUNTIME_MISMATCH, BROWSER_RUNTIME_MISSING, BrowserClaim, BrowserControlSidecar,
    BrowserMessage, BrowserSettings, HELPER_MISSING, PANEL_KEY, RestartStep, ShowClass,
};

use super::browser_panel::PanelView;
use super::{Host, Update};
use crate::browser_panel_settings::BrowserPanel;

/// How long a new panel size waits before the page starts again at that size
/// (ADR-0278 decision 9), so a drag of the divider restarts it once.
pub(super) const RESIZE_DEBOUNCE: Duration = Duration::from_millis(100);

/// While a page runs the host looks at it at least this often: an exit is seen and its
/// restart back-off runs without a frame or a request to wake the loop.
pub(super) const PAGE_POLL: Duration = Duration::from_secs(1);

/// The running (or restarting) page of one panel.
pub(super) struct PanelPage {
    pub(super) id: String,
    control: BrowserControlSidecar,
    /// The page's size in physical pixels, as it was started.
    size: (u32, u32),
    /// The window's scale factor it was started with (its page zoom).
    scale: f32,
    /// A new size and when the page starts again at it.
    resize: Option<((u32, u32), Timestamp)>,
    /// Why the last start was refused, until one succeeds.
    refused: Option<&'static str>,
}

impl PanelPage {
    /// The state `browser_panel.list` shows for this page's panel.
    pub(super) fn state(&self) -> BrowserPanelState {
        match self.refused {
            Some(BROWSER_RUNTIME_MISSING | BROWSER_RUNTIME_MISMATCH | HELPER_MISSING) => {
                BrowserPanelState::EngineMissing
            }
            _ if self.control.helper_running() => BrowserPanelState::Running,
            _ if self.control.restarting() || self.resize.is_some() => {
                BrowserPanelState::Restarting
            }
            _ => BrowserPanelState::Stopped,
        }
    }

    /// Whether the page runs now (input and reload reach it).
    pub(super) fn running(&self) -> bool {
        self.control.helper_running()
    }

    /// The page's size in physical pixels.
    pub(super) fn size(&self) -> (u32, u32) {
        self.size
    }

    /// The sink the page's pictures arrive in, lent to the panel picture node.
    pub(super) fn sink(&self) -> Arc<rbs_sources::BrowserFrameSink> {
        self.control.sink()
    }

    /// Sends one message to the running page; false when none runs.
    pub(super) fn send(&self, message: &BrowserMessage) -> bool {
        self.control.send(message)
    }
}

/// The page size in physical pixels for a panel `view`: even sides, as the runner
/// takes them, never 0 and at most the runner's largest side.
pub(super) fn physical_size(view: &PanelView) -> (u32, u32) {
    let side = |logical: u32| {
        // The scale is checked to be 1 to 4 and the side at most 3840, so the product
        // fits; the cast rounds a fractional scale to whole pixels.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let px = (f64::from(logical) * f64::from(view.scale)).round() as u32;
        // The runner's largest side (a 4K-wide panel at scale 4 would pass it).
        ((px.max(2) + 1) & !1).min(rbs_sources::BROWSER_MAX_SIDE)
    };
    (side(view.width), side(view.height))
}

/// The settings a panel's page starts with: the address, the size in physical pixels,
/// the default frame rate and its kept profile. No CSS or script, and no zoom of the
/// user's (decision 2): the page zoom is the window's scale factor (decision 9), so
/// the page lays out at the panel's logical size, paints sharp at its physical size,
/// and Chromium gives the page that `devicePixelRatio`.
fn page_settings(panel: &BrowserPanel, size: (u32, u32), scale: f32) -> BrowserSettings {
    let mut settings = BrowserSettings::page(panel.url.clone());
    (settings.width, settings.height) = size;
    // The scale is checked to be 1 to 4: 100 to 400 percent, inside the zoom range.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let zoom = (f64::from(scale) * 100.0).round() as u32;
    settings.zoom_percent = zoom.clamp(100, 400);
    settings.profile_id = (!panel.profile_id.is_empty()).then(|| panel.profile_id.clone());
    settings
}

impl Host {
    /// Starts the page of open panel `id` when the panel class has a free slot
    /// (decision 6). Nothing happens while another panel's page holds it.
    pub(super) fn start_browser_panel_page(&mut self, id: &str) {
        if self.browser_panels.page.is_some() {
            return;
        }
        let Some(view) = self
            .browser_panels
            .open
            .iter()
            .find(|v| v.id == id)
            .cloned()
        else {
            return;
        };
        let Some(panel) = self.browser_panels.panels.get(id) else {
            return;
        };
        let size = physical_size(&view);
        let settings = page_settings(panel, size, view.scale);
        let budget = Arc::clone(&self.browser_panels.budget);
        let page = match self.browser_tree.clone() {
            Some(tree) => {
                let control = BrowserControlSidecar::for_panel(Arc::clone(&budget), settings, tree);
                // A hidden panel's page still runs, at one frame a second (decision 8),
                // and starts again after an exit while hidden.
                control.set_background(true);
                control.set_shown(view.shown);
                PanelPage {
                    id: id.to_owned(),
                    control,
                    size,
                    scale: view.scale,
                    resize: None,
                    refused: None,
                }
            }
            None => return,
        };
        self.browser_panels.page = Some(page);
        self.run_browser_panel_page();
        rbs_core::info!(
            rbs_core::log::Area::Browser,
            "browser panel {id} page started at {}x{}",
            size.0,
            size.1
        );
    }

    /// Grants the slot and starts the page's helper; a refusal is kept for the state.
    fn run_browser_panel_page(&mut self) {
        let now = self.clock.now();
        let Some(page) = self.browser_panels.page.as_mut() else {
            return;
        };
        self.browser_panels.budget.grant(&[BrowserClaim {
            source: PANEL_KEY,
            class: ShowClass::Program,
        }]);
        let result = page.control.start();
        page.control.restart_done(now, &result);
        page.refused = result.err().map(|failure| failure.reason);
    }

    /// Stops the page of panel `id`, if it runs, and hands the slot to the panel the
    /// window opened first among those still open.
    pub(super) fn stop_browser_panel_page(&mut self, id: &str) {
        if self.browser_panels.page.as_ref().is_none_or(|p| p.id != id) {
            return;
        }
        if let Some(page) = self.browser_panels.page.take() {
            page.control.stop();
            rbs_core::info!(
                rbs_core::log::Area::Browser,
                "browser panel {id} page stopped"
            );
        }
        let next = self.browser_panels.open.first().map(|v| v.id.clone());
        if let Some(next) = next {
            self.start_browser_panel_page(&next);
        }
    }

    /// Stops the panel page at the end of the session; the window opens its panels
    /// again at the next start.
    pub(super) fn close_browser_panels(&mut self) {
        if let Some(page) = self.browser_panels.page.take() {
            page.control.stop();
        }
        self.browser_panels.open.clear();
    }

    /// Starts panel `id`'s page again with its current definition (a new address or
    /// profile), when it runs.
    pub(super) fn restart_browser_panel_page(&mut self, id: &str) {
        if self
            .browser_panels
            .page
            .as_ref()
            .is_some_and(|p| p.id == id)
        {
            if let Some(page) = self.browser_panels.page.take() {
                page.control.stop();
            }
            self.start_browser_panel_page(id);
        }
    }

    /// A new `browser_panel.view` for an open panel: shown or hidden at once, a new
    /// size after [`RESIZE_DEBOUNCE`]; a panel without a page tries to start one.
    pub(super) fn view_changed_browser_panel(&mut self, view: &PanelView) {
        let now = self.clock.now();
        match self.browser_panels.page.as_mut() {
            Some(page) if page.id == view.id => {
                page.control.set_shown(view.shown);
                let size = physical_size(view);
                #[allow(clippy::float_cmp)] // The same checked value sent again.
                let changed = size != page.size || view.scale != page.scale;
                page.resize = changed.then(|| (size, now + RESIZE_DEBOUNCE));
            }
            Some(_) => {}
            None => self.start_browser_panel_page(&view.id),
        }
    }

    /// The control loop's look at the panel page: polls the helper, starts it again
    /// after an exit once its back-off is over, and applies a size whose debounce is
    /// over, then brings the panel picture in line. Returns when to look again; `None`
    /// while no page exists (P13).
    pub(super) fn drive_browser_panels(&mut self, notify: &dyn Fn(Update)) -> Option<Duration> {
        self.sync_browser_panel_picture(notify);
        let now = self.clock.now();
        let page = self.browser_panels.page.as_mut()?;
        page.control.control_tick();
        if let Some((_, due)) = page.resize
            && now >= due
        {
            let id = page.id.clone();
            self.restart_browser_panel_page(&id);
            return Some(PAGE_POLL);
        }
        // A page refused for want of the engine starts once the engine is installed.
        let installed = matches!(
            page.refused,
            Some(BROWSER_RUNTIME_MISSING | BROWSER_RUNTIME_MISMATCH)
        ) && self
            .browser_tree
            .as_ref()
            .is_some_and(|tree| tree.unavailable().is_none());
        if installed || page.control.restart_step(now) == RestartStep::Start {
            self.run_browser_panel_page();
        }
        let page = self.browser_panels.page.as_ref()?;
        Some(match page.resize {
            Some((_, due)) => due.saturating_since(now).min(PAGE_POLL),
            None => PAGE_POLL,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(width: u32, height: u32, scale: f32) -> PanelView {
        PanelView {
            id: "abcdefghijkl".into(),
            shown: true,
            width,
            height,
            scale,
        }
    }

    #[test]
    fn the_page_size_is_physical_and_even() {
        assert_eq!(physical_size(&view(400, 600, 1.0)), (400, 600));
        assert_eq!(physical_size(&view(401, 601, 1.0)), (402, 602));
        assert_eq!(physical_size(&view(400, 600, 2.0)), (800, 1200));
        assert_eq!(physical_size(&view(333, 100, 1.5)), (500, 150));
        assert_eq!(physical_size(&view(1, 1, 1.0)), (2, 2));
        assert_eq!(physical_size(&view(3840, 2160, 4.0)), (8192, 8192));
    }

    #[test]
    fn a_panel_page_takes_its_address_size_and_kept_profile_only() {
        let mut panel = BrowserPanel {
            id: "abcdefghijkl".into(),
            name: "Chat".into(),
            url: "https://example.com/chat".into(),
            keep_signed_in: true,
            profile_id: "p".repeat(32),
            other: toml::Table::new(),
        };
        let s = page_settings(&panel, (800, 1200), 2.0);
        assert_eq!(s.url, "https://example.com/chat");
        assert_eq!((s.width, s.height), (800, 1200));
        assert_eq!(s.profile_id.as_deref(), Some(panel.profile_id.as_str()));
        assert!(s.css.is_empty() && s.script.is_empty());
        assert_eq!(s.zoom_percent, 200, "the scale factor is the page zoom");
        assert_eq!(page_settings(&panel, (2, 2), 1.25).zoom_percent, 125);
        panel.profile_id.clear();
        assert_eq!(page_settings(&panel, (2, 2), 1.0).profile_id, None);
    }
}
