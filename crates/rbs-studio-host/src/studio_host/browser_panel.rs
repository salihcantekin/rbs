//! Browser panels in the host (ADR-0278; control API 1.174): this computer's panels
//! (`browser-panels.toml`) and the `browser_panel.*` methods.
//!
//! A panel's page is not a source: it has no `SourceId`, no item and no sound strip.
//! The desktop window opens and closes it with `browser_panel.view`, the one signal
//! that starts and stops a page (decision 13). With no panel open nothing here runs
//! (P13): the host keeps the definitions and one small record per panel the window
//! has asked about.

use rbs_api::error::{ApiError, ErrorKind};
use rbs_api::request::{self as req, BrowserPanelCommand, Empty, Response};

use super::Host;
use crate::browser_panel_settings::{
    self as settings, BrowserPanel, BrowserPanels, MAX_PANELS, check_name, check_url,
};

/// How many panel pages can run at a time (ADR-0278 decision 6): one until a measured
/// panel and the owner's word raise it.
pub const RUNNING_MAX: u8 = 1;

/// What the window last said about one panel (`browser_panel.view`).
#[derive(Clone, Debug, PartialEq)]
pub(super) struct PanelView {
    pub(super) id: String,
    pub(super) shown: bool,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) scale: f32,
}

/// What the host keeps of the browser panels.
pub(super) struct BrowserPanelHost {
    panels: BrowserPanels,
    /// The panels the window has open, in the order they were opened.
    open: Vec<PanelView>,
}

impl BrowserPanelHost {
    pub(super) fn new(panels: BrowserPanels) -> Self {
        Self {
            panels,
            open: Vec::new(),
        }
    }
}

fn invalid(message: impl Into<String>) -> ApiError {
    ApiError::new(ErrorKind::InvalidParams, message.into())
}

fn not_found(id: &str) -> ApiError {
    // The id is RBS's own: never an address.
    ApiError::new(
        ErrorKind::NotFound,
        format!("there is no browser panel {id}"),
    )
}

fn not_running(id: &str) -> ApiError {
    let mut data = serde_json::Map::new();
    data.insert("reason".into(), "browser_not_running".into());
    ApiError::with_data(
        ErrorKind::Conflict,
        format!("browser panel {id} has no running page"),
        data,
    )
}

fn internal(e: impl std::fmt::Display) -> ApiError {
    ApiError::new(ErrorKind::Internal, e.to_string())
}

impl Host {
    pub(super) fn answer_browser_panel(
        &mut self,
        command: BrowserPanelCommand,
    ) -> Result<Response, ApiError> {
        match command {
            BrowserPanelCommand::List => Ok(Response::BrowserPanels(self.api_browser_panel_list())),
            BrowserPanelCommand::Add(p) => {
                let id = self.add_browser_panel(p)?;
                Ok(Response::BrowserPanelAdded(req::BrowserPanelAdded { id }))
            }
            BrowserPanelCommand::Edit(p) => {
                self.edit_browser_panel(p)?;
                Ok(Response::Done(Empty {}))
            }
            BrowserPanelCommand::Remove(p) => {
                self.remove_browser_panel(&p.id)?;
                Ok(Response::Done(Empty {}))
            }
            BrowserPanelCommand::ForgetSignIn(p) => {
                self.forget_browser_panel_sign_in(&p.id)?;
                Ok(Response::Done(Empty {}))
            }
            BrowserPanelCommand::Reload(p) => {
                self.browser_panel(&p.id)?;
                Err(not_running(&p.id))
            }
            BrowserPanelCommand::View(p) => {
                self.view_browser_panel(p)?;
                Ok(Response::Done(Empty {}))
            }
            BrowserPanelCommand::Input(p) => {
                self.browser_panel(&p.id)?;
                self.check_browser_input(&p.events)?;
                Err(not_running(&p.id))
            }
        }
    }

    /// The events of a `browser_panel.input`, checked as `browser.input` checks them
    /// (a bad event sends none of them). Text is never logged.
    fn check_browser_input(
        &self,
        events: &[req::BrowserInputEvent],
    ) -> Result<Vec<rbs_browser_ipc::input::InputEvent>, ApiError> {
        if events.is_empty() || events.len() > req::BrowserInput::MAX_EVENTS {
            return Err(invalid(format!(
                "give 1 to {} events per call",
                req::BrowserInput::MAX_EVENTS
            )));
        }
        events
            .iter()
            .map(super::browser_input_event)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|why| invalid(why.to_string()))
    }

    fn browser_panel(&self, id: &str) -> Result<&BrowserPanel, ApiError> {
        self.browser_panels
            .panels
            .get(id)
            .ok_or_else(|| not_found(id))
    }

    /// `browser_panel.list`'s answer: never an address, only its host.
    pub(super) fn api_browser_panel_list(&self) -> req::BrowserPanelList {
        use rbs_sources::browser_panel::FIELDS;
        let panels = self
            .browser_panels
            .panels
            .panels
            .iter()
            .map(|p| req::BrowserPanelStatus {
                id: p.id.clone(),
                name: p.name.clone(),
                host: p.host().to_owned(),
                keep_signed_in: p.keep_signed_in,
                state: self.browser_panel_state(&p.id),
            })
            .collect();
        req::BrowserPanelList {
            max: MAX_PANELS,
            running_max: RUNNING_MAX,
            panels,
            fields: FIELDS
                .iter()
                .map(rbs_automation::describe::setting_field)
                .collect(),
        }
    }

    /// Whether panel `id`'s page runs. Pages start in a later step of ADR-0278; until
    /// then an open panel reports that the engine is missing.
    fn browser_panel_state(&self, id: &str) -> req::BrowserPanelState {
        if self.browser_panels.open.iter().any(|v| v.id == id) {
            req::BrowserPanelState::EngineMissing
        } else {
            req::BrowserPanelState::Stopped
        }
    }

    fn add_browser_panel(&mut self, p: req::BrowserPanelAdd) -> Result<String, ApiError> {
        let name = check_name(&p.name)
            .map_err(|r| invalid(r.text()))?
            .to_owned();
        let url = check_url(&p.url).map_err(|r| invalid(r.text()))?.to_owned();
        let mut next = self.browser_panels.panels.clone();
        if next.panels.len() >= usize::from(MAX_PANELS) {
            return Err(ApiError::new(
                ErrorKind::Conflict,
                format!("there can be at most {MAX_PANELS} browser panels"),
            ));
        }
        let keep_signed_in = p.keep_signed_in.unwrap_or(true);
        let id = settings::new_id(&next).map_err(internal)?;
        let profile_id = if keep_signed_in {
            crate::browser_profiles::new_id().map_err(internal)?
        } else {
            String::new()
        };
        next.panels.push(BrowserPanel {
            id: id.clone(),
            name,
            url,
            keep_signed_in,
            profile_id,
            other: toml::Table::new(),
        });
        self.save_browser_panels(&next)?;
        self.browser_panels.panels = next;
        rbs_core::info!(rbs_core::log::Area::Browser, "browser panel {id} added");
        Ok(id)
    }

    fn edit_browser_panel(&mut self, p: req::BrowserPanelEdit) -> Result<(), ApiError> {
        self.browser_panel(&p.id)?;
        let name = p
            .name
            .as_deref()
            .map(check_name)
            .transpose()
            .map_err(|r| invalid(r.text()))?
            .map(str::to_owned);
        let url = p
            .url
            .as_deref()
            .map(check_url)
            .transpose()
            .map_err(|r| invalid(r.text()))?
            .map(str::to_owned);
        let new_profile = match p.keep_signed_in {
            Some(true) => Some(crate::browser_profiles::new_id().map_err(internal)?),
            _ => None,
        };
        let mut next = self.browser_panels.panels.clone();
        let Some(panel) = next.get_mut(&p.id) else {
            return Err(not_found(&p.id));
        };
        if let Some(name) = name {
            panel.name = name;
        }
        if let Some(url) = url {
            panel.url = url;
        }
        match p.keep_signed_in {
            Some(true) if panel.profile_id.is_empty() => {
                panel.profile_id = new_profile.unwrap_or_default();
            }
            // Off keeps the directory until the start-up sweep finds no panel naming
            // it; nothing is deleted now (ADR-0278 decision 13).
            Some(false) => panel.profile_id.clear(),
            _ => {}
        }
        if let Some(keep) = p.keep_signed_in {
            panel.keep_signed_in = keep;
        }
        self.save_browser_panels(&next)?;
        self.browser_panels.panels = next;
        Ok(())
    }

    fn remove_browser_panel(&mut self, id: &str) -> Result<(), ApiError> {
        self.browser_panel(id)?;
        let mut next = self.browser_panels.panels.clone();
        let removed = next.remove(id).ok_or_else(|| not_found(id))?;
        self.save_browser_panels(&next)?;
        self.browser_panels.panels = next;
        self.browser_panels.open.retain(|v| v.id != id);
        if let Some(dir) = &self.profiles_dir
            && !removed.profile_id.is_empty()
        {
            crate::browser_profiles::remove_soon(dir, &removed.profile_id);
        }
        rbs_core::info!(rbs_core::log::Area::Browser, "browser panel {id} removed");
        Ok(())
    }

    /// Forget sign-in: a new profile id, the old directory deleted once its page has
    /// let go. A running page is stopped and started again with the new profile, on
    /// purpose unlike `browser.forget_sign_in` (ADR-0278 decision 13).
    fn forget_browser_panel_sign_in(&mut self, id: &str) -> Result<(), ApiError> {
        let panel = self.browser_panel(id)?;
        if panel.profile_id.is_empty() {
            return Err(invalid(format!("browser panel {id} keeps no sign-in")));
        }
        let new = crate::browser_profiles::new_id().map_err(internal)?;
        let mut next = self.browser_panels.panels.clone();
        let Some(panel) = next.get_mut(id) else {
            return Err(not_found(id));
        };
        let old = std::mem::replace(&mut panel.profile_id, new);
        self.save_browser_panels(&next)?;
        self.browser_panels.panels = next;
        if let Some(dir) = &self.profiles_dir {
            crate::browser_profiles::remove_soon(dir, &old);
        }
        Ok(())
    }

    fn view_browser_panel(&mut self, p: req::BrowserPanelView) -> Result<(), ApiError> {
        self.browser_panel(&p.id)?;
        if !(1..=req::BrowserPanelView::MAX_WIDTH).contains(&p.width)
            || !(1..=req::BrowserPanelView::MAX_HEIGHT).contains(&p.height)
        {
            return Err(invalid(format!(
                "width must be 1 to {} and height 1 to {}",
                req::BrowserPanelView::MAX_WIDTH,
                req::BrowserPanelView::MAX_HEIGHT
            )));
        }
        if !(p.scale.is_finite() && (1.0..=req::BrowserPanelView::MAX_SCALE).contains(&p.scale)) {
            return Err(invalid(format!(
                "scale must be 1 to {}",
                req::BrowserPanelView::MAX_SCALE
            )));
        }
        let open = &mut self.browser_panels.open;
        let at = open.iter().position(|v| v.id == p.id);
        match (p.open, at) {
            (false, Some(at)) => {
                open.remove(at);
            }
            (false, None) => {}
            (true, at) => {
                let view = PanelView {
                    id: p.id,
                    shown: p.shown,
                    width: p.width,
                    height: p.height,
                    scale: p.scale,
                };
                match at {
                    Some(at) => open[at] = view,
                    None => open.push(view),
                }
            }
        }
        Ok(())
    }

    /// Writes `next` to the config folder; without one (tests, a headless host) the
    /// panels are kept in memory only.
    fn save_browser_panels(&self, next: &BrowserPanels) -> Result<(), ApiError> {
        let Some(dir) = &self.config_dir else {
            return Ok(());
        };
        settings::save(dir, next)
            .map_err(|e| internal(format!("the browser panels were not saved: {e}")))
    }
}
