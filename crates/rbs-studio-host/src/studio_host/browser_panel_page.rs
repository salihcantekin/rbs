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
/// (ADR-0278 decision 9), so a drag of the divider, with its pauses, restarts it once
/// after it ends; meanwhile the old picture stays, letterboxed (SC-PC, 2026-12-21: at
/// 100 ms a slow drag restarted the page again and again).
pub(super) const RESIZE_DEBOUNCE: Duration = Duration::from_millis(750);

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
    /// The other site the window was last told this page shows (decision 11); `None`
    /// until this page's first report, so a restarted page back on its saved site
    /// clears the site an earlier page left in the title.
    site: Option<Option<String>>,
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

    /// Has the page show its picture again: its last picture is republished and the
    /// engine paints the view, as when a hidden panel is shown again. A hidden page
    /// is left alone. Control path; never waits.
    pub(super) fn repaint(&self) {
        if self.control.shown() {
            self.control.set_shown(false);
            self.control.set_shown(true);
        }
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
                    site: None,
                }
            }
            None => return,
        };
        self.browser_panels.page = Some(page);
        self.run_browser_panel_page();
        if self
            .browser_panels
            .page
            .as_ref()
            .is_some_and(|p| p.refused.is_none())
        {
            rbs_core::info!(
                rbs_core::log::Area::Browser,
                "browser panel {id} page started at {}x{}",
                size.0,
                size.1
            );
        }
    }

    /// Grants the slot and starts the page's helper; a refusal is kept for the state.
    fn run_browser_panel_page(&mut self) {
        let now = self.clock.now();
        // The engine slot is filled at start only for a collection with a browser
        // source: a panel needs the engine without one (ADR-0278 decision 6).
        if self.engine_slot.get().is_none() {
            self.engine_slot.set(self.add_ons.browser_engine());
        }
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
        self.sync_browser_panel_rows(notify);
        self.sync_browser_panel_picture(notify);
        let now = self.clock.now();
        let page = self.browser_panels.page.as_mut()?;
        page.control.control_tick();
        while let Some(address) = page.control.take_popup() {
            let last = &mut self.browser_panels.last_popup;
            if popup_allowed(&address, *last, now) {
                *last = Some(now);
                notify(Update::BrowserPanelPopup(address));
            }
        }
        while let Some(site) = page.control.take_site() {
            let saved = self
                .browser_panels
                .panels
                .get(&page.id)
                .map(|p| p.url.as_str());
            let other = off_site(&site, saved);
            if page.site.as_ref() != Some(&other) {
                page.site = Some(other.clone());
                notify(Update::BrowserPanelSite {
                    id: page.id.clone(),
                    site: other,
                });
            }
        }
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
        let wait = match page.resize {
            Some((_, due)) => due.saturating_since(now).min(PAGE_POLL),
            None => PAGE_POLL,
        };
        Some(
            self.browser_panels
                .pictures
                .wait()
                .map_or(wait, |soon| soon.min(wait)),
        )
    }
}

/// The site to name in the panel's title row (decision 11): `site`, the one the page
/// reports (untrusted), when it is a well-formed `http` or `https` site other than the
/// saved address's; `None` when they match or the report is not a site.
fn off_site(site: &str, saved: Option<&str>) -> Option<String> {
    let reported = rbs_browser_ipc::site_of(site).filter(|s| s == site)?;
    let home = saved.and_then(rbs_browser_ipc::site_of);
    (home.as_deref() != Some(reported.as_str())).then_some(reported)
}

/// The shortest time between two pop-ups the system browser opens (decision 11).
pub(super) const POPUP_GAP: Duration = Duration::from_secs(1);

/// Whether a pop-up the page asked for goes to the system browser: an `https` address
/// the panel address check accepts, at most one a [`POPUP_GAP`]. The helper only
/// offers pop-ups from a user gesture; the address is never logged.
fn popup_allowed(address: &str, last: Option<Timestamp>, now: Timestamp) -> bool {
    let https = address
        .get(..8)
        .is_some_and(|scheme| scheme.eq_ignore_ascii_case("https://"));
    let checked = crate::browser_panel_settings::check_url(address).is_ok_and(|a| a == address);
    let spaced = last.is_none_or(|last| now.saturating_since(last) >= POPUP_GAP);
    https && checked && spaced
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_spaced_https_pop_ups_reach_the_system_browser() {
        let t0 = Timestamp::from_nanos(5_000_000_000);
        let half = Timestamp::from_nanos(5_500_000_000);
        let later = Timestamp::from_nanos(6_000_000_000);
        assert!(popup_allowed("https://example.com/a", None, t0));
        assert!(!popup_allowed("http://example.com/a", None, t0));
        assert!(!popup_allowed("file:///etc/passwd", None, t0));
        assert!(!popup_allowed("javascript:alert(1)", None, t0));
        assert!(!popup_allowed(" https://example.com", None, t0));
        assert!(!popup_allowed("https://", None, t0));
        assert!(!popup_allowed("https://example.com/a", Some(t0), half));
        assert!(popup_allowed("https://example.com/a", Some(t0), later));
    }

    #[test]
    fn only_another_well_formed_site_is_named() {
        let saved = Some("https://www.youtube.com/live_chat?v=abc");
        assert_eq!(off_site("https://www.youtube.com", saved), None);
        assert_eq!(
            off_site("https://accounts.google.com", saved).as_deref(),
            Some("https://accounts.google.com")
        );
        assert_eq!(
            off_site("http://www.youtube.com", saved).as_deref(),
            Some("http://www.youtube.com")
        );
        // Not a bare site (the helper is untrusted): never named.
        assert_eq!(off_site("https://evil.example/path?token=1", saved), None);
        assert_eq!(off_site("file:///etc", saved), None);
        assert_eq!(off_site("https://Upper.example", saved), None);
    }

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
