//! The Settings window's search results (settings search step 3).

use crate::{AI_TOOLS_READY, App, SECTION_SHORTCUTS, SettingsHit, menu_bar};

/// The Settings window's search field changed: its results (settings search step 3).
pub(crate) fn settings_search(app: &mut App, text: &str) {
    use rbs_ui::command::settings_section_title;
    use rbs_ui::settings_index::{Found, window_search};
    let Some(w) = &app.settings else { return };
    app.settings_found = window_search(text, &settings_section_title);
    // AI tools show once their server side exists (ADR-0134 decision 9); guests only
    // when the feature is on (ADR-0209).
    let off = |n: &str| {
        (!AI_TOOLS_READY && n == "ai_tools")
            || (n == "guests" && !rbs_app::guest_feature::enabled())
    };
    let second_copy = app.second_copy;
    app.settings_found.retain(|f| match f {
        Found::Section(name) => !off(name),
        Found::Setting(hit) => {
            !off(hit.place.section)
                && !(second_copy
                    && matches!(
                        hit.setting.key,
                        "advanced.second-copy" | "settings.advanced.second-copy"
                    ))
        }
        Found::Command(..) => true,
    });
    let section = |name: &str| menu_bar::settings_section(name).unwrap_or_default();
    let hits: Vec<SettingsHit> = app
        .settings_found
        .iter()
        .map(|f| match f {
            Found::Section(name) => SettingsHit {
                title: settings_section_title(name).into(),
                path: slint::SharedString::new(),
                section: section(name),
            },
            Found::Setting(hit) => SettingsHit {
                title: hit.setting.title_text().into(),
                path: match hit.card_title_text() {
                    Some(card) => format!("{} › {card}", settings_section_title(hit.place.section)),
                    None => settings_section_title(hit.place.section),
                }
                .into(),
                section: section(hit.place.section),
            },
            Found::Command(_, title) => SettingsHit {
                title: rbs_ui::text::show_entry(title).into(),
                path: settings_section_title("shortcuts").into(),
                section: SECTION_SHORTCUTS,
            },
        })
        .collect();
    w.set_hits(slint::ModelRc::new(slint::VecModel::from(hits)));
}
