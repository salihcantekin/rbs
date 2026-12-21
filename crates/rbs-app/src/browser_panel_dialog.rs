//! What the browser panel entries run (ADR-0278 decision 4), and the Add and Edit
//! browser panel window: Name, Address and Keep me signed in, drawn from the panel's
//! schema (`rbs_sources::browser_panel::FIELDS`) by the shared field renderer. Add or
//! Save sends `browser_panel.add` or `browser_panel.edit`; a refusal stays in the
//! window. The address is never read back (the host never answers it): Edit leaves it
//! empty with the page's host as its placeholder, and an empty address keeps the old.
//!
//! Zero cost when unused (P13): nothing here exists until the window opens; closing it
//! drops the window and the answer still out.

use std::cell::{Cell, RefCell};

use rbs_api::request::{
    BrowserPanelAdd, BrowserPanelCommand as B, BrowserPanelEdit, BrowserPanelRef, SettingField,
};
use rbs_api::{ApiError, Command as Api, Response};
use rbs_app::setting_fields::{self as fields, Edit, Lists};
use rbs_sources::browser_panel::{FIELDS, keys};
use rbs_ui::text::{Message, show};
use rbs_ui::{LayoutCommand, Origin};
use serde_json::{Map, Value, json};
use slint::ComponentHandle;

use crate::menu_bar::BrowserPanelOp;
use crate::ui::{BrowserPanelForm, BrowserPanelWindow, Overlays, Theme, Tokens};
use crate::{App, Ask, Ctx, UiError, browser_panel_ui, entry, look, window_place};

/// The panel's schema as the field renderer takes it, in the language shown.
fn schema() -> Vec<SettingField> {
    FIELDS
        .iter()
        .map(rbs_automation::describe::setting_field)
        .map(|f| fields::translated(rbs_sources::browser_panel::BROWSER_PANEL_TYPE, &f))
        .collect()
}

/// What the window edits: a new panel, or panel `id`.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Target {
    New,
    Edit {
        id: String,
        /// The name and Keep me signed in when the window opened.
        name: String,
        keep: bool,
    },
}

thread_local! {
    static WINDOW: RefCell<Option<BrowserPanelWindow>> = const { RefCell::new(None) };
    static TARGET: RefCell<Target> = const { RefCell::new(Target::New) };
    static VALUES: RefCell<Map<String, Value>> = RefCell::new(Map::new());
    static SAVING: Cell<Option<u64>> = const { Cell::new(None) };
    static CTX: RefCell<Option<Ctx>> = const { RefCell::new(None) };
    /// The panel a confirmation asks about.
    static ASKED: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// The schema needs no scene, source or host list.
struct NoLists;

impl Lists for NoLists {
    fn scenes(&self) -> Vec<(u64, String)> {
        Vec::new()
    }
    fn sources(&self) -> Vec<(u64, String)> {
        Vec::new()
    }
    fn host(&self, _: &str) -> Vec<(String, String)> {
        Vec::new()
    }
}

/// Calls `f` with the window while it is open (theme and capture settings).
pub fn each_window(f: impl Fn(&BrowserPanelWindow)) {
    WINDOW.with(|w| {
        if let Some(w) = w.borrow().as_ref() {
            f(w);
        }
    });
}

/// Whether the window is open.
pub fn count() -> usize {
    WINDOW.with(|w| usize::from(w.borrow().is_some()))
}

impl App {
    /// Runs a browser panel entry; `confirm` false (a control surface, a shortcut
    /// elsewhere) runs at once what a menu asks about first, and opens no window.
    pub(crate) fn run_browser_panel(&mut self, op: BrowserPanelOp, confirm: bool) {
        let call = |c| Api::BrowserPanel(c);
        match op {
            BrowserPanelOp::Toggle(id) => {
                if let Some(p) = browser_panel_ui::panel_id(&id) {
                    self.toggle_from_panels_menu(p.as_str());
                }
            }
            BrowserPanelOp::Add | BrowserPanelOp::Edit(_) if !confirm => {}
            BrowserPanelOp::Add | BrowserPanelOp::Edit(_) => {
                let edit = match op {
                    BrowserPanelOp::Edit(id) => Some(id),
                    _ => None,
                };
                if let Some(ctx) = crate::CTX.with(|c| c.borrow().clone()) {
                    open(&ctx, self, edit);
                }
            }
            BrowserPanelOp::Reload(id) => self.studio.call(call(B::Reload(BrowserPanelRef { id }))),
            BrowserPanelOp::ForgetSignIn(id) if confirm => self.ask_browser_panel(id, false),
            BrowserPanelOp::ForgetSignIn(id) => {
                self.studio
                    .call(call(B::ForgetSignIn(BrowserPanelRef { id })));
            }
            BrowserPanelOp::Remove(id) if confirm => self.ask_browser_panel(id, true),
            BrowserPanelOp::Remove(id) => self.remove_browser_panel(id),
        }
    }

    /// Asks before panel `id` is removed (`remove`) or forgets its sign-in.
    fn ask_browser_panel(&mut self, id: String, remove: bool) {
        let Some(row) = browser_panel_ui::row(&id) else {
            return;
        };
        let name = row.name.as_str();
        let (title, detail, confirm) = if remove {
            (
                show(&Message::app_w_remove_browser_panel(name)),
                show(&Message::app_w_its_sign_in_is_deleted_too()),
                show(&Message::app_w_remove()),
            )
        } else {
            (
                show(&Message::app_w_forget_sign_in_of(name)),
                show(&Message::app_w_the_page_signs_out_and_starts_again()),
                show(&Message::app_w_forget_sign_in()),
            )
        };
        let o = self.main.global::<Overlays>();
        o.set_name_error("".into());
        o.set_name_value("".into());
        o.set_name_title(title.into());
        o.set_name_detail(detail.into());
        o.set_name_confirm(confirm.into());
        o.set_name_cancel(show(&Message::app_w_keep()).into());
        o.set_name_ask(false);
        o.set_name_open(true);
        window_place::raise(self.main.window());
        ASKED.with(|a| *a.borrow_mut() = Some(id));
        self.name_for = Some(Ask::BrowserPanel(remove));
    }

    /// The confirmation was answered yes.
    pub(crate) fn browser_panel_confirmed(&mut self, remove: bool) {
        let Some(id) = ASKED.with(|a| a.borrow_mut().take()) else {
            return;
        };
        if remove {
            self.remove_browser_panel(id);
        } else {
            let c = Api::BrowserPanel(B::ForgetSignIn(BrowserPanelRef { id }));
            self.studio.call(c);
        }
    }

    /// Removes panel `id` and closes it in the shown workspace (decision 3).
    fn remove_browser_panel(&mut self, id: String) {
        if let Some(p) = browser_panel_ui::panel_id(&id)
            && self.session.workspace().is_open(&p)
        {
            self.command(LayoutCommand::ClosePanel(p), Origin::Command);
        }
        self.studio
            .call(Api::BrowserPanel(B::Remove(BrowserPanelRef { id })));
    }
}

/// Opens the window for a new panel, or for panel `edit`; one at a time.
fn open(ctx: &Ctx, app: &mut App, edit: Option<String>) {
    if app.studio.host.is_none() {
        return;
    }
    let target = match edit {
        None => Target::New,
        Some(id) => {
            let Some(row) = browser_panel_ui::row(&id) else {
                return;
            };
            Target::Edit {
                id,
                name: row.name,
                keep: row.keep_signed_in,
            }
        }
    };
    let mut values = fields::defaults(&schema());
    if let Target::Edit { name, keep, .. } = &target {
        values.insert(keys::NAME.into(), json!(name));
        values.insert(keys::KEEP_SIGNED_IN.into(), json!(keep));
    }
    VALUES.with(|v| *v.borrow_mut() = values);
    TARGET.with(|t| *t.borrow_mut() = target.clone());
    CTX.with(|c| *c.borrow_mut() = Some(ctx.clone()));
    SAVING.set(None);
    if count() == 0 {
        let Ok(w) = BrowserPanelWindow::new() else {
            app.show_error(UiError::Other(show(
                &Message::app_w_the_browser_panel_window_cannot_be_opened(),
            )));
            return;
        };
        rbs_app::window_events::install(&w);
        look::apply(
            &w.global::<Theme>(),
            &w.global::<Tokens>(),
            ctx.look.borrow().as_ref(),
        );
        install(ctx, &w);
        entry::on_close_requested(w.window(), || {
            entry::guard(forget);
            slint::CloseRequestResponse::HideWindow
        });
        let t = w.global::<Tokens>();
        let size = slint::LogicalSize::new(t.get_size_floating_w(), t.get_size_floating_min_h());
        let _ = window_place::show_centred(&w, &app.main, size, app.hidden);
        let _ = crate::exclude_window_from_capture(w.window(), app.bg.exclude_own_window);
        app.capture_applied.1 = usize::MAX;
        app.capture_retry = None;
        WINDOW.with(|x| *x.borrow_mut() = Some(w));
    }
    each_window(|w| {
        let g = w.global::<BrowserPanelForm>();
        let (title, confirm) = match target {
            Target::New => (Message::app_w_add_browser_panel(), Message::app_w_add()),
            Target::Edit { .. } => (Message::app_w_edit_browser_panel(), Message::app_w_save()),
        };
        g.set_title(show(&title).into());
        g.set_confirm(show(&confirm).into());
        g.set_error("".into());
        g.set_busy(false);
        window_place::raise(w.window());
    });
    push();
}

/// The rows the window draws: for an edit, the address field is empty and names the
/// page's host as its placeholder.
fn rows() -> Vec<fields::Row> {
    let values = VALUES.with(|v| v.borrow().clone());
    let mut rows = fields::rows(&schema(), &values, &NoLists);
    let host = TARGET.with(|t| match &*t.borrow() {
        Target::Edit { id, .. } => browser_panel_ui::row(id).map(|r| r.host),
        Target::New => None,
    });
    if let Some(host) = host
        && let Some(row) = rows.iter_mut().find(|r| r.key == keys::URL)
    {
        row.placeholder = host;
    }
    rows
}

fn push() {
    let model = crate::automation_rule::rows_model(rows());
    each_window(|w| w.global::<BrowserPanelForm>().set_fields(model.clone()));
}

fn forget() {
    let w = WINDOW.with(|w| w.borrow_mut().take());
    if let Some(w) = w {
        let _ = w.hide();
    }
    SAVING.set(None);
    CTX.with(|c| c.borrow_mut().take());
    VALUES.with(|v| v.borrow_mut().clear());
}

fn edit_field(key: &str, e: Edit) {
    let schema = schema();
    VALUES.with(|v| fields::apply(&schema, &mut v.borrow_mut(), key, e, &NoLists));
}

/// The request Add or Save sends, from what is typed; `None` when an edit changes
/// nothing. The host checks the name and the address.
fn request(target: &Target, values: &Map<String, Value>) -> Option<B> {
    let text = |k: &str| {
        values
            .get(k)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_owned()
    };
    let keep = values
        .get(keys::KEEP_SIGNED_IN)
        .and_then(Value::as_bool)
        .unwrap_or(true);
    match target {
        Target::New => Some(B::Add(BrowserPanelAdd {
            name: text(keys::NAME),
            url: text(keys::URL),
            keep_signed_in: Some(keep),
        })),
        Target::Edit {
            id,
            name,
            keep: was,
        } => {
            let (new_name, url) = (text(keys::NAME), text(keys::URL));
            let edit = BrowserPanelEdit {
                id: id.clone(),
                name: (new_name != *name).then_some(new_name),
                url: (!url.is_empty()).then_some(url),
                keep_signed_in: (keep != *was).then_some(keep),
            };
            let changed =
                edit.name.is_some() || edit.url.is_some() || edit.keep_signed_in.is_some();
            changed.then_some(B::Edit(edit))
        }
    }
}

fn install(ctx: &Ctx, w: &BrowserPanelWindow) {
    let g = w.global::<BrowserPanelForm>();
    g.on_field_text(|key, t| entry::guard(|| edit_field(&key, Edit::Text(t.to_string()))));
    g.on_field_toggle(|key, on| {
        entry::guard(|| {
            edit_field(&key, Edit::Toggle(on));
            push();
        });
    });
    g.on_cancel(|| entry::guard(forget));
    let c = ctx.clone();
    g.on_save(move || {
        entry::guard(|| {
            let target = TARGET.with(|t| t.borrow().clone());
            let values = VALUES.with(|v| v.borrow().clone());
            let Some(req) = request(&target, &values) else {
                forget();
                return;
            };
            each_window(|w| w.global::<BrowserPanelForm>().set_busy(true));
            c.update(move |app| {
                if app.studio.host.is_some() {
                    SAVING.set(Some(app.studio.ask_quietly(Api::BrowserPanel(req))));
                }
            });
        });
    });
}

/// The host's answer to Add or Save; `true` when the ticket was this window's.
pub(crate) fn answered(ticket: u64, result: &Result<Response, ApiError>) -> bool {
    if SAVING.get() != Some(ticket) {
        return false;
    }
    SAVING.set(None);
    match result {
        Ok(answer) => {
            // A new panel opens in the shown workspace (decision 4).
            if let Response::BrowserPanelAdded(added) = answer
                && let Some(p) = browser_panel_ui::panel_id(&added.id)
                && let Some(ctx) = CTX.with(|c| c.borrow().clone())
            {
                ctx.update(move |app| {
                    if !app.session.workspace().is_open(&p) {
                        app.command(LayoutCommand::OpenPanel(p), Origin::Command);
                    }
                });
            }
            forget();
        }
        Err(e) => each_window(|w| {
            let g = w.global::<BrowserPanelForm>();
            g.set_busy(false);
            g.set_error(rbs_app::host_text::api_error_text(e).as_str().into());
        }),
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn values(name: &str, url: &str, keep: bool) -> Map<String, Value> {
        let mut v = Map::new();
        v.insert(keys::NAME.into(), json!(name));
        v.insert(keys::URL.into(), json!(url));
        v.insert(keys::KEEP_SIGNED_IN.into(), json!(keep));
        v
    }

    #[test]
    fn add_sends_what_is_typed_trimmed() {
        let Some(B::Add(add)) = request(
            &Target::New,
            &values(" Chat ", " https://example.com/chat ", false),
        ) else {
            panic!("an add");
        };
        assert_eq!(add.name, "Chat");
        assert_eq!(add.url, "https://example.com/chat");
        assert_eq!(add.keep_signed_in, Some(false));
    }

    #[test]
    fn an_edit_sends_only_what_changed_and_keeps_an_empty_address() {
        let target = Target::Edit {
            id: "abcdefghijkl".into(),
            name: "Chat".into(),
            keep: true,
        };
        assert_eq!(request(&target, &values("Chat", "", true)), None);
        let Some(B::Edit(e)) = request(&target, &values("Chat 2", "", true)) else {
            panic!("an edit");
        };
        assert_eq!(e.name.as_deref(), Some("Chat 2"));
        assert_eq!(e.url, None);
        assert_eq!(e.keep_signed_in, None);
        let Some(B::Edit(e)) = request(&target, &values("Chat", "https://a.example", false)) else {
            panic!("an edit");
        };
        assert_eq!(e.name, None);
        assert_eq!(e.url.as_deref(), Some("https://a.example"));
        assert_eq!(e.keep_signed_in, Some(false));
    }

    #[test]
    fn the_form_has_name_address_and_sign_in() {
        let keys: Vec<String> = schema().into_iter().map(|f| f.key).collect();
        assert_eq!(keys, ["name", "url", "keep_signed_in"]);
    }
}
