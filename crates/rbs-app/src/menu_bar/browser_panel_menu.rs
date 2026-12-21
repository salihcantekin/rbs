//! Browser panels' entries (ADR-0278 decision 4): Window › Browser panels (each panel
//! opens or closes it, the last choice adds one) and a browser panel's own menu
//! (Reload, Edit browser panel…, Forget sign-in, Remove browser panel). They name the
//! panel by its panel id (`rbs.browser?id=<id>`); the definition comes from the host's
//! rows, which never hold the address.

use super::text::{m, show_entry, txt};
use rbs_api::request::BrowserPanelState;
use rbs_ui::command::{CommandId, Disabled};

use super::registry::panel_of;
use super::{Run, Shown};
use crate::browser_panel_ui as ui;

/// The Browser panels choice that adds a panel.
pub(crate) const ADD: &str = "add";

/// What a browser panel entry does, by definition id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BrowserPanelOp {
    /// Open the panel, or close it when it is open.
    Toggle(String),
    /// Ask for a new panel.
    Add,
    /// Ask for the panel's new name, address or sign-in setting.
    Edit(String),
    /// Load the saved address again.
    Reload(String),
    /// Forget the panel's sign-in (asks first from a menu).
    ForgetSignIn(String),
    /// Delete the panel and its profile (asks first from a menu).
    Remove(String),
}

/// Whether a choice goes after its submenu's divider: Add browser panel… (decision 4).
pub(super) fn is_tail(id: &CommandId) -> bool {
    id.base() == "ui.browser_panel.select" && id.param("id") == Some(ADD)
}

/// The choices the generated menu shape sees: the tail only, so the generator knows
/// which submenu draws a divider and its tail.
#[cfg(test)]
pub(super) fn shape_choices(id: &CommandId) -> Vec<(String, String, bool)> {
    match id.base() {
        "ui.browser_panel.select" => vec![(String::new(), ADD.to_owned(), false)],
        _ => Vec::new(),
    }
}

/// Whether `base` is a browser panel entry.
pub(super) fn owns(base: &str) -> bool {
    matches!(
        base,
        "ui.browser_panel.select"
            | "ui.browser_panel.reload"
            | "ui.browser_panel.edit"
            | "ui.browser_panel.forget_sign_in"
            | "ui.browser_panel.remove"
    )
}

/// The definition id an entry names.
fn definition_of(id: &CommandId) -> Option<String> {
    let panel = panel_of(id)?;
    ui::definition(&panel).map(str::to_owned)
}

impl Shown<'_> {
    /// Whether a browser panel entry can run now.
    pub(super) fn browser_panel_enabled(&self, id: &CommandId) -> Result<(), Disabled> {
        if !ui::SUPPORTED {
            return Err(txt(&m::menu_browser_panels_need_macos_or_windows));
        }
        if id.base() == "ui.browser_panel.select" {
            return Ok(());
        }
        let row = definition_of(id)
            .and_then(|d| ui::row(&d))
            .ok_or_else(|| txt::<Disabled>(&m::menu_the_browser_panel_is_gone))?;
        match id.base() {
            "ui.browser_panel.forget_sign_in" if !row.keep_signed_in => {
                Err(txt(&m::menu_the_panel_keeps_no_sign_in))
            }
            "ui.browser_panel.reload" if row.state != BrowserPanelState::Running => {
                Err(txt(&m::menu_the_page_is_not_running))
            }
            _ => Ok(()),
        }
    }

    /// Browser panels' choices: each panel by name, checked when open, then Add.
    pub(super) fn browser_panel_choices(&self) -> Vec<(String, String, bool)> {
        let mut out: Vec<(String, String, bool)> = ui::rows()
            .into_iter()
            .filter_map(|r| {
                let panel = ui::panel_id(&r.id)?;
                let open = self.workspace.is_open(&panel);
                Some((r.name, panel.as_str().to_owned(), open))
            })
            .collect();
        out.push((
            show_entry(&m::menu_add_browser_panel),
            ADD.to_owned(),
            false,
        ));
        out
    }
}

/// What a browser panel entry runs.
pub(super) fn run(id: &CommandId) -> Option<Run> {
    Some(Run::BrowserPanel(match id.base() {
        "ui.browser_panel.select" => match id.param("id")? {
            ADD => BrowserPanelOp::Add,
            value => {
                let panel = rbs_ui::panel::PanelId::parse(value).ok()?;
                BrowserPanelOp::Toggle(ui::definition(&panel)?.to_owned())
            }
        },
        "ui.browser_panel.reload" => BrowserPanelOp::Reload(definition_of(id)?),
        "ui.browser_panel.edit" => BrowserPanelOp::Edit(definition_of(id)?),
        "ui.browser_panel.forget_sign_in" => BrowserPanelOp::ForgetSignIn(definition_of(id)?),
        "ui.browser_panel.remove" => BrowserPanelOp::Remove(definition_of(id)?),
        _ => return None,
    }))
}
