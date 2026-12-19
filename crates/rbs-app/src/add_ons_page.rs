//! Settings › Add-ons (ADR-0145 decision 9): one row per catalog entry and its
//! command.
//!
//! The studio's control thread reads the statuses when the page is shown
//! (`addon.list`, ADR-0168) and reports changes as they happen; nothing runs while
//! the page is not used (P13).
//!
//! Language packs (ADR-0273 decision 10) get a row each under the catalog, after a
//! **Check for languages** or when one is shipped or installed; the Language row of
//! Settings › General lists again when a pack is installed or removed.

use std::cell::RefCell;
use std::hash::{Hash, Hasher};

use crate::ui::GlobalsOf;
use rbs_app::add_on_text::{self, Action};
use rbs_app::studio_host::{ApiReply, Command};
use slint::{ModelRc, VecModel};

use super::{App, Ctx, entry, language_page};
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
    let c = ctx.clone();
    g.on_add_on_check(move || {
        entry::guard(|| c.update(|app| app.studio.check_languages()));
    });
    let c = ctx.clone();
    g.on_add_on_choose_language(move || {
        entry::guard(|| c.update(|app| app.open_settings = Some(language_page::row_target())));
    });
}

/// What the page knows of the language files on this computer.
#[derive(Default)]
struct Files {
    /// The ids of languages whose file ships in the package and that have no pack
    /// installed: their rows have nothing to remove.
    shipped_only: Vec<String>,
    /// The installed languages and versions the page last saw; `None` before the
    /// first list.
    seen: Option<u64>,
}

thread_local! {
    static FILES: RefCell<Files> = RefCell::default();
}

/// The shipped files less the installed packs: one listing of each folder.
fn shipped_only() -> Vec<String> {
    let packs = rbs_app::add_ons::installed_language_packs();
    rbs_app::languages::available(rbs_app::languages::dir().as_deref(), &[])
        .into_iter()
        .filter(|l| !packs.iter().any(|p| p.tag.eq_ignore_ascii_case(l.tag)))
        .map(|l| format!("{}{}", rbs_add_ons::language::LANGUAGE_PREFIX, l.tag))
        .collect()
}

/// The installed languages and their versions, as one number (no allocation: the
/// shell checks it on each refresh).
fn installed_languages(list: &[rbs_api::types::AddOnInfo]) -> u64 {
    use rbs_api::types::AddOnStatus as S;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for info in list.iter().filter(|i| i.kind == "language") {
        match &info.status {
            S::Installed { version }
            | S::UpdateAvailable {
                installed: version, ..
            } => (&info.id, version).hash(&mut h),
            _ => {}
        }
    }
    h.finish()
}

/// A language pack was installed, updated or removed: the page and the Language row
/// read the folders again.
fn sync_languages(app: &App) {
    let now = installed_languages(&app.studio.add_ons.add_ons);
    let changed = FILES.with_borrow_mut(|f| {
        let changed = f.seen.is_some_and(|seen| seen != now);
        f.seen = Some(now);
        changed
    });
    if changed {
        FILES.with_borrow_mut(|f| f.shipped_only = shipped_only());
        language_page::packs_changed(app);
    }
}

/// The page was shown: read the statuses and the shipped language files.
pub fn opened(app: &mut App) {
    FILES.with_borrow_mut(|f| f.shipped_only = shipped_only());
    app.studio.list_add_ons();
}

/// Shows the rows in the Settings window while the page is open.
pub fn push(app: &App) {
    sync_languages(app);
    let Some(w) = &app.settings else {
        return;
    };
    // Only while the page shows: nothing is built for a closed page (P13).
    if w.get_section() != SECTION {
        return;
    }
    let shipped_only = FILES.with_borrow(|f| f.shipped_only.clone());
    let data: Vec<AddOnRowData> = app
        .studio
        .add_ons
        .add_ons
        .iter()
        .map(|info| {
            let r = if info.kind == "language" {
                add_on_text::language_row(info, shipped_only.contains(&info.id))
            } else {
                add_on_text::row(info)
            };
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
    let list = &app.studio.add_ons.language_list;
    let status = add_on_text::language_list_status(list);
    if g.get_add_on_language_status() != status.as_str() {
        g.set_add_on_language_status(status.into());
    }
    g.set_add_on_checking(*list == rbs_api::types::LanguageListState::Fetching);
}
