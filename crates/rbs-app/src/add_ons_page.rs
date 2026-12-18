//! Settings › Add-ons (ADR-0145 decision 9): one row per catalog entry and its
//! command.
//!
//! The studio's control thread reads the statuses when the page is shown
//! (`addon.list`, ADR-0168) and reports changes as they happen; nothing runs while
//! the page is not used (P13).

use crate::ui::GlobalsOf;
use rbs_app::add_on_text::{self, Action};
use rbs_app::studio_host::{ApiReply, Command};
use slint::{ModelRc, VecModel};

use super::{App, Ctx, entry};
use crate::ui::{AddOnRowData, Globals};

/// The page's section number in the Settings window.
pub const SECTION: i32 = 12;
/// The page's list card, flashed when another place leads here.
pub const LIST_CARD: &str = "settings.add-ons.list";

/// The Studio callbacks of the page, on one window's global.
pub fn install(g: &Globals<'_>, ctx: &Ctx) {
    let c = ctx.clone();
    g.on_add_on_action(move |id, action| {
        entry::guard(|| {
            c.update(move |app| {
                use rbs_api::Command as C;
                let id = rbs_api::request::AddOnRef { id: id.to_string() };
                let call = match Action::from_code(action) {
                    Action::Download | Action::Retry => C::AddonInstall(id),
                    Action::Update => C::AddonUpdate(id),
                    Action::Cancel => C::AddonCancel(id),
                    Action::Remove => C::AddonRemove(id),
                    Action::None => return,
                };
                app.studio.send(Command::Api {
                    call: Box::new(call),
                    reply: ApiReply::Shown,
                });
            });
        });
    });
}

/// The page was shown: read the statuses.
pub fn opened(app: &mut App) {
    app.studio.list_add_ons();
}

/// Shows the rows in the Settings window while the page is open.
pub fn push(app: &App) {
    let Some(w) = &app.settings else {
        return;
    };
    // Only while the page shows: nothing is built for a closed page (P13).
    if w.get_section() != SECTION {
        return;
    }
    let data: Vec<AddOnRowData> = app
        .studio
        .add_ons
        .iter()
        // Language packs get their own rows once the owner approved them (rule 16,
        // ADR-0273 decision 10); until then the page shows the catalog only.
        .filter(|info| info.kind != "language")
        .map(|info| {
            let r = add_on_text::row(info);
            AddOnRowData {
                id: r.id.into(),
                label: r.label.into(),
                help: r.help.into(),
                problem: r.problem,
                value: r.value.into(),
                action: r.action.code(),
                action_text: r.action.text().into(),
            }
        })
        .collect();
    let g = w.globals();
    let current: Vec<AddOnRowData> = {
        use slint::Model;
        g.get_add_on_rows().iter().collect()
    };
    if current != data {
        g.set_add_on_rows(ModelRc::new(VecModel::from(data)));
    }
}
