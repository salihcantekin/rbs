//! The Automation panel's window side (ADR-0200 phase 2): keeps the last
//! `automation.changed` value the host sent, draws `rbs_app::automation_panel`'s model
//! while the panel is open, and sends the panel's controls as `automation.*` calls.
//!
//! Zero cost when unused (P13): the host sends the rules only when they change; while
//! the panel is closed nothing is drawn and no timer runs.

use std::cell::{Cell, RefCell};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rbs_api::Command as Api;
use rbs_api::request::{
    AutomationCommand, AutomationState, RuleRef, SetManualHold, SetRuleEnabled,
};
use rbs_app::automation_panel as model;
use rbs_app::studio_host::Update;
use rbs_ui::panel::PanelId;
use slint::{ComponentHandle, ModelRc, VecModel};

use crate::ui::{Automation, AutomationRuleRow};
use crate::{App, Ask, Ctx, Overlays, entry};

/// How often "Ran 2 min ago" is written again while the panel is open.
const AGO_REFRESH: Duration = Duration::from_secs(30);

thread_local! {
    static STATE: RefCell<Option<AutomationState>> = const { RefCell::new(None) };
    static INSTALLED: Cell<bool> = const { Cell::new(false) };
    /// The panel was drawn by the last sync: a newly opened panel draws at once.
    static SHOWN: Cell<bool> = const { Cell::new(false) };
    static TICKING: Cell<bool> = const { Cell::new(false) };
    /// The status bar note's callback is installed.
    static CHIP: Cell<bool> = const { Cell::new(false) };
    /// A Rule window a command asked for (rule, copy); the next sync opens it.
    static OPEN: Cell<Option<(u32, bool)>> = const { Cell::new(None) };
}

/// Asks for the Rule window of rule `id`, or of an unsaved copy of it
/// (`ui.automation.edit`, `ui.automation.duplicate`); the next window sync opens it.
pub(crate) fn open_rule(id: u32, copy: bool) {
    OPEN.set(Some((id, copy)));
}

/// The stored document of rule `id`.
fn stored(id: u32) -> Option<serde_json::Map<String, serde_json::Value>> {
    STATE.with(|s| {
        s.borrow().as_ref().and_then(|s| {
            s.rules
                .iter()
                .find(|r| r.rule.get("id").and_then(serde_json::Value::as_u64) == Some(id.into()))
                .map(|r| r.rule.clone())
        })
    })
}

/// A copy of rule `id` to save as a new rule.
fn copy_of(id: u32) -> Option<serde_json::Map<String, serde_json::Value>> {
    stored(id).map(rbs_app::automation_draft::copy_rule)
}

/// Opens the Automation panel, or brings its window to the front when it is open.
fn show_panel(app: &mut App) {
    show_panel_by_id(app, "rbs.automation");
}

/// Opens the panel `panel`, or brings it forward when it is open (also the problem
/// strip's Show stats, ADR-0237).
pub(crate) fn show_panel_by_id(app: &mut App, panel: &str) {
    let Ok(id) = PanelId::parse(panel) else {
        return;
    };
    if !app.session.workspace().is_open(&id) {
        app.toggle_from_panels_menu(panel);
        return;
    }
    // Open but maybe behind another tab, or slid away (auto-hide): show it.
    match app.session.workspace().find(&id) {
        Some((window, stack, tab)) => {
            let c = rbs_ui::LayoutCommand::ActivateTab { window, stack, tab };
            app.command(c, rbs_ui::Origin::Command);
        }
        None => {
            app.reveal = Some(id.clone());
            app.dismiss_flyout = false;
        }
    }
    app.raise_host_of(&id);
}

/// What the row menu needs of a rule.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RuleFacts {
    /// It is on.
    pub enabled: bool,
    /// It can run (its types, settings and names are all there).
    pub runnable: bool,
}

/// A rule of the last `automation.changed`, `None` when there is none with `id`.
pub(crate) fn facts(id: u32) -> Option<RuleFacts> {
    STATE.with(|s| {
        let s = s.borrow();
        let r =
            s.as_ref()?.rules.iter().find(|r| {
                r.rule.get("id").and_then(serde_json::Value::as_u64) == Some(id.into())
            })?;
        Some(RuleFacts {
            enabled: r
                .rule
                .get("enabled")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(true),
            runnable: r.runnable,
        })
    })
}

/// The name of rule `id`, `None` when there is none.
fn rule_name(id: u32) -> Option<String> {
    let rule = stored(id)?;
    Some(
        rule.get("name")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_owned(),
    )
}

/// Removes rule `id` (the confirmation said yes).
pub(crate) fn remove(app: &App, id: u32) {
    call(app, AutomationCommand::Remove(RuleRef { id }));
}

impl App {
    /// Asks before rule `id` is removed: there is no undo for it (U4). Keep is
    /// focused, so Return or Escape keeps the rule.
    pub(crate) fn ask_remove_rule(&mut self, id: u32) {
        let Some(name) = rule_name(id) else {
            return;
        };
        let o = self.main.global::<Overlays>();
        o.set_name_error("".into());
        o.set_name_value("".into());
        o.set_name_title(
            rbs_ui::text::show(&rbs_ui::text::Message::app_w_remove_rule(name.as_str())).into(),
        );
        o.set_name_detail(
            rbs_ui::text::show(
                &rbs_ui::text::Message::app_w_it_stops_running_and_cannot_be_brought_back(),
            )
            .into(),
        );
        o.set_name_confirm(rbs_ui::text::show(&rbs_ui::text::Message::app_w_remove()).into());
        o.set_name_cancel(rbs_ui::text::show(&rbs_ui::text::Message::app_w_keep()).into());
        o.set_name_ask(false);
        o.set_name_open(true);
        crate::window_place::raise(self.main.window());
        self.name_for = Some(Ask::RemoveRule(id));
    }
}

/// Automation is paused.
pub(crate) fn paused() -> bool {
    STATE.with(|s| s.borrow().as_ref().is_some_and(|s| s.paused))
}

/// The shell's updates: the rules for this panel, the rest for the replay buffer's
/// page.
pub fn shell_update(app: &mut App, u: &Update) {
    match u {
        Update::Automation(state) => {
            // The status bar's note follows it whether or not the panel shows.
            app.main.global::<Automation>().set_paused(state.paused);
            // Turned off in Settings: no rule of this collection runs.
            if !crate::automation_page::on() && !state.paused {
                call(app, AutomationCommand::Pause);
            }
            STATE.with(|s| *s.borrow_mut() = Some(state.clone()));
            if shown(app) {
                push(app);
            }
        }
        _ => crate::replay_page::update(app, u),
    }
}

/// Called every window sync: installs the callbacks once the panel is open, draws a
/// newly opened panel and keeps its times current.
pub(crate) fn sync(ctx: &Ctx, app: &mut App) {
    let on = app.bg.automation;
    app.main.global::<crate::ui::Studio>().set_automation_on(on);
    if let Some(w) = &app.settings {
        w.global::<crate::ui::Studio>().set_automation_on(on);
    }
    if !CHIP.replace(true) {
        let c = ctx.clone();
        app.main.global::<Automation>().on_show_panel(move || {
            entry::guard(|| c.update(show_panel));
        });
    }
    if let Some((id, copy)) = OPEN.take() {
        let rule = if copy { copy_of(id) } else { stored(id) };
        if rule.is_some() {
            crate::automation_rule::open(ctx, app, rule);
        }
    }
    let now = shown(app);
    if SHOWN.replace(now) == now || !now {
        return;
    }
    install(ctx, app);
    push(app);
    if !TICKING.replace(true) {
        tick(ctx);
    }
}

fn shown(app: &App) -> bool {
    !app.hidden
        && PanelId::parse("rbs.automation").is_ok_and(|id| app.session.workspace().is_open(&id))
}

fn tick(ctx: &Ctx) {
    let c = ctx.clone();
    entry::single_shot(AGO_REFRESH, move || {
        let again = c.clone();
        c.update(move |app| {
            if !shown(app) {
                TICKING.set(false);
                return;
            }
            push(app);
            tick(&again);
        });
    });
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// Shows the model in the window.
fn push(app: &App) {
    let g = app.main.global::<Automation>();
    g.set_ready(app.studio.host.is_some());
    let Some(state) = STATE.with(|s| s.borrow().clone()) else {
        g.set_rules(ModelRc::new(
            VecModel::from(Vec::<AutomationRuleRow>::new()),
        ));
        return;
    };
    let header = model::header(&state);
    g.set_state_text(header.text.into());
    g.set_paused(header.paused);
    g.set_by_limit(header.by_limit);
    g.set_manual_hold(state.manual_hold_ms as f32 / 1000.0);
    let names = app.studio.automation_names();
    let rows: Vec<AutomationRuleRow> = model::rows(&state, &names, now_ms())
        .into_iter()
        .map(|r| AutomationRuleRow {
            id: i32::try_from(r.id).unwrap_or(0),
            name: r.name.into(),
            enabled: r.enabled,
            summary: r.summary.into(),
            status: r.status.into(),
            problem: r.problem,
            author: r.author.unwrap_or_default().into(),
            can_run: r.can_run,
        })
        .collect();
    g.set_rules(ModelRc::new(VecModel::from(rows)));
}

fn rule(id: i32) -> RuleRef {
    RuleRef {
        id: u32::try_from(id).unwrap_or(0),
    }
}

fn call(app: &App, c: AutomationCommand) {
    if app.studio.host.is_some() {
        app.studio.call(Api::Automation(c));
    }
}

fn install(ctx: &Ctx, app: &App) {
    if INSTALLED.replace(true) {
        return;
    }
    let g = app.main.global::<Automation>();
    macro_rules! on {
        ($method:ident, |$ctx:ident, $app:ident $(, $arg:ident)*| $body:block) => {{
            let c = ctx.clone();
            g.$method(move |$($arg),*| {
                entry::guard(|| {
                    let $ctx = c.clone();
                    c.update(move |$app| $body);
                });
            });
        }};
    }
    on!(on_pause, |_c, app, pause| {
        call(
            app,
            if pause {
                AutomationCommand::Pause
            } else {
                AutomationCommand::Resume
            },
        );
    });
    on!(on_set_manual_hold, |_c, app, seconds| {
        let ms = (f64::from(seconds).clamp(0.0, 600.0) * 1000.0).round() as u32;
        call(app, AutomationCommand::SetManualHold(SetManualHold { ms }));
    });
    on!(on_run, |_c, app, id| {
        call(app, AutomationCommand::Run(rule(id)));
    });
    on!(on_set_enabled, |_c, app, id, enabled| {
        let id = rule(id).id;
        call(
            app,
            AutomationCommand::SetEnabled(SetRuleEnabled { id, enabled }),
        );
    });
    on!(on_remove, |_c, app, id| {
        call(app, AutomationCommand::Remove(rule(id)));
    });
    on!(on_add, |c, app| {
        crate::automation_rule::open(&c, app, None);
    });
    on!(on_edit, |c, app, id| {
        crate::automation_rule::open(&c, app, stored(rule(id).id));
    });
}

impl App {
    /// Settings › Automation's switch (owner, 2026-12-17), saved in `app.toml`. On,
    /// the rules run again and the panel shows once; off, they pause and the panel,
    /// its commands and the status note go out of sight.
    pub(crate) fn set_automation_on(&mut self, on: bool) {
        if self.bg.automation == on {
            return;
        }
        self.bg.automation = on;
        crate::automation_page::set(on);
        if let Err(e) = rbs_app::background::save(&self.config, &self.bg) {
            self.show_error(crate::UiError::Other(rbs_ui::text::show(
                &rbs_ui::text::Message::app_w_setting_not_saved(e.to_string()),
            )));
        }
        call(
            self,
            if on {
                AutomationCommand::Resume
            } else {
                AutomationCommand::Pause
            },
        );
        let open = shown(self);
        if on && !open {
            show_panel(self);
        } else if !on && open {
            self.toggle_from_panels_menu("rbs.automation");
        }
    }
}

// Whether automation rules are turned on in Settings › Automation (owner,
// 2026-12-17). Off by default: the Automation panel, its commands and the status
// bar's "Automation paused" stay out of sight, and the window keeps the rules of the
// collection in use paused, so none runs. Kept here for the parts that list panels
// and commands without the app at hand; `App::set_automation_on` changes it with the
// saved setting.
use std::sync::atomic::{AtomicBool, Ordering};

static ON: AtomicBool = AtomicBool::new(false);

/// Whether automation is turned on.
pub(crate) fn on() -> bool {
    ON.load(Ordering::Relaxed)
}

/// Sets whether automation is turned on (at start-up from `app.toml`, then from the
/// Settings switch).
pub(crate) fn set(on: bool) {
    ON.store(on, Ordering::Relaxed);
}

/// Whether the panel or command `id` belongs to automation, so it is hidden while
/// automation is off.
pub(crate) fn owns(id: &str) -> bool {
    id == "rbs.automation"
        || id.starts_with("automation.")
        || id.starts_with("ui.automation.")
        || id.contains("rbs.automation")
}

#[cfg(test)]
mod feature_tests {
    #[test]
    fn automation_owns_its_panel_and_commands_only() {
        for id in [
            "rbs.automation",
            "automation.run",
            "automation.paused.toggle",
            "ui.automation.edit",
            "ui.panel.open?panel=rbs.automation",
        ] {
            assert!(super::owns(id), "{id}");
        }
        for id in ["rbs.mixer", "ui.settings.open", "scene.switch"] {
            assert!(!super::owns(id), "{id}");
        }
    }
}
