//! Settings › General › Language (ADR-0273 decision 6): the row, the stored choice and
//! the live switch.
//!
//! The offered languages are listed once at start (a listing of the shipped folder and
//! of the add-ons folder, no `.po` read while English shows, P13), again when the user
//! picks a language, and after a language pack is installed or removed, so a language
//! installed meanwhile is found.

use std::cell::RefCell;

use rbs_app::background;
use rbs_app::languages::{self, Choice, Language, Picked};
use rbs_ui::text::Message;

use super::{App, UiError};
use crate::ui::GlobalsOf as _;
use slint::{ComponentHandle as _, Model as _};

use crate::ui::Studio;

/// The row's key in the settings index, marked when another place leads here.
const ROW: &str = "general.language";

/// What this run offers and the system asks for.
#[derive(Default)]
struct Offered {
    languages: Vec<Language>,
    locale: Option<String>,
    /// The row as last pushed, so an unchanged row is not pushed again.
    pushed: Option<languages::Row>,
}

thread_local! {
    // UI thread only, as the translator is.
    static OFFERED: RefCell<Offered> = RefCell::default();
}

fn list() {
    let packs = rbs_app::add_ons::installed_language_packs();
    OFFERED.with_borrow_mut(|o| {
        o.languages = languages::available(languages::dir().as_deref(), &packs);
        o.locale = languages::system_locale();
        o.pushed = None;
    });
}

/// A language pack was installed or removed in Settings › Add-ons: the row lists again.
pub(crate) fn packs_changed(app: &App) {
    list();
    push(app);
}

/// At start, once the main window exists: shows the stored language.
pub(crate) fn start(app: &mut App) {
    list();
    apply(app);
}

/// Shows the language `app.bg.language` picks, and has every Rust-built string pushed
/// again in it.
fn apply(app: &mut App) {
    let choice = Choice::from_stored(app.bg.language.as_deref());
    let failed = OFFERED.with_borrow(|o| {
        let language = languages::pick(&choice, o.locale.as_deref(), &o.languages);
        let name = language.map(|l| l.name);
        languages::show(language).err().map(|e| (name, e))
    });
    if let Some((name, e)) = failed {
        rbs_core::warn!(rbs_core::log::Area::Ui, "language not shown: {e}");
        if let Some(name) = name {
            let note = Message::app_language_not_loaded(name, e.to_string());
            app.show_error(UiError::Other(rbs_app::host_text::text(&note)));
        }
    }
    rebuild(app);
}

/// Forgets what was pushed, so the next sync builds every Rust-built string again in
/// the language now shown (menus, the command list, the settings search, this row,
/// the studio's rows: Sources, Properties' type name and filters, Mixer, Add source).
fn rebuild(app: &mut App) {
    app.menus.forget();
    // The word lists pushed once per window (option lists, access levels), floating
    // windows included: a panel dragged out shows them too.
    crate::studio_ui::StudioUi::attach_texts(&app.main.globals());
    for f in &app.floats {
        crate::studio_ui::StudioUi::attach_texts(&f.window.globals());
    }
    if let Some(w) = &app.settings {
        crate::studio_ui::StudioUi::attach_texts(&w.globals());
    }
    if let Some(w) = &app.source_settings {
        crate::studio_ui::StudioUi::attach_texts(&w.globals());
    }
    if let Some(w) = &app.sync_measure {
        crate::studio_ui::StudioUi::attach_texts(&w.globals());
    }
    if let Some(w) = &app.attributes {
        crate::studio_ui::StudioUi::attach_texts(&w.globals());
    }
    // Rows the studio sent are kept as built; build them again in the new language.
    app.studio.relabel();
    OFFERED.with_borrow_mut(|o| o.pushed = None);
    super::Ctx::push_general(app);
    push(app);
}

/// Where Settings › Add-ons leads to pick a downloaded language: the Language row.
pub(crate) fn row_target() -> (Option<i32>, Option<super::menu_bar::SettingsTarget>) {
    (
        Some(super::SECTION_GENERAL),
        Some(super::menu_bar::SettingsTarget::Setting(ROW.into())),
    )
}

/// The user picked entry `index` of the Language row.
pub(crate) fn picked(app: &mut App, index: i32) {
    list();
    let picked = OFFERED.with_borrow(|o| languages::picked(index, &o.languages));
    match picked {
        Some(Picked::Choice(choice)) => {
            let stored = choice.stored();
            if app.bg.language != stored {
                app.bg.language = stored;
                if let Err(e) = background::save(&app.config, &app.bg) {
                    let note = Message::app_language_not_saved(e.to_string());
                    app.show_error(UiError::Other(rbs_app::host_text::text(&note)));
                }
            }
            apply(app);
        }
        Some(Picked::More) => {
            app.open_settings = Some((
                Some(super::add_ons_page::SECTION),
                Some(super::menu_bar::SettingsTarget::Setting(
                    super::add_ons_page::LIST_CARD.into(),
                )),
            ));
            // The Select shows "More languages…" now: put the choice in use back.
            OFFERED.with_borrow_mut(|o| o.pushed = None);
            push(app);
        }
        None => {}
    }
}

/// Pushes the Language row into the Settings window while it is open: when the row
/// changed, or the window is new (its list is still empty).
pub(crate) fn push(app: &App) {
    let Some(w) = &app.settings else {
        return;
    };
    let g = w.global::<Studio>();
    let fresh = g.get_language_options().row_count() == 0;
    let choice = Choice::from_stored(app.bg.language.as_deref());
    let row = OFFERED.with_borrow_mut(|o| {
        let row = languages::row(&choice, o.locale.as_deref(), &o.languages);
        if !fresh && o.pushed.as_ref() == Some(&row) {
            return None;
        }
        o.pushed = Some(row.clone());
        Some(row)
    });
    let Some(row) = row else {
        return;
    };
    let options: Vec<slint::SharedString> = row.options.iter().map(Into::into).collect();
    g.set_language_options(slint::ModelRc::new(slint::VecModel::from(options)));
    g.set_language_index(row.index);
}

#[cfg(test)]
mod tests {
    use super::super::menu_bar::{SettingsTarget, settings_section};

    #[test]
    fn add_ons_leads_to_the_language_row() {
        let (section, target) = super::row_target();
        let Some(SettingsTarget::Setting(key)) = target else {
            panic!("a setting is shown");
        };
        let places = rbs_ui::settings_index::find(&key).map_or(&[][..], |s| s.places);
        assert!(!places.is_empty(), "{key} is in the settings index");
        assert!(
            places
                .iter()
                .any(|p| settings_section(p.section) == section),
            "{key} is on the page shown"
        );
    }
}
