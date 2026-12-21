//! The RBS menu (spec `ui-design-system.md`, "RBS menu"): the rows of its item
//! column, from [`rbs_ui::command::app_menu`] and [`rbs_ui::command::search`], for
//! `ui/app_menu.slint`. Built when the menu opens or its view changes, never while it
//! is closed (P13).

use rbs_ui::command::{AppRow, CommandId, CommandState, MenuItem, app_menu, search};

/// What a row is (`AppMenuRow.kind`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Command = 1,
    Heading = 2,
    Separator = 3,
    /// Opens its choices; its id is its row index in the category.
    Picker = 4,
    /// Back from a picker's choices.
    Back = 5,
}

/// One row as the toolkit gets it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub kind: Kind,
    pub title: String,
    pub icon: &'static str,
    pub shortcut: String,
    pub value: String,
    pub id: String,
    pub enabled: bool,
    pub checkable: bool,
    pub checked: bool,
    pub reason: String,
    /// The rows Up and Down move to: the nearest command, picker or Back row before and
    /// after it (`None` at either end).
    pub up: Option<usize>,
    pub down: Option<usize>,
}

impl Row {
    /// It can be the current row (Up, Down, Return).
    pub fn live(&self) -> bool {
        matches!(self.kind, Kind::Command | Kind::Picker | Kind::Back)
    }

    fn plain(kind: Kind, title: &str) -> Row {
        Row {
            kind,
            title: title.to_owned(),
            icon: "",
            shortcut: String::new(),
            value: String::new(),
            id: String::new(),
            enabled: true,
            checkable: false,
            checked: false,
            reason: String::new(),
            up: None,
            down: None,
        }
    }

    fn command(item: MenuItem, shortcut: &dyn Fn(&str) -> Option<String>) -> Option<Row> {
        let MenuItem::Command {
            id,
            title,
            disabled,
            checked,
            icon,
            ..
        } = item
        else {
            return None;
        };
        let id = id.to_string();
        // The guest feature is off by default (ADR-0209): its commands are not listed.
        if id.starts_with("ui.guest.") && !rbs_app::guest_feature::enabled() {
            return None;
        }
        // Automation's commands are listed only while it is turned on in Settings.
        if crate::automation_page::owns(&id) && !crate::automation_page::on() {
            return None;
        }
        Some(Row {
            kind: Kind::Command,
            title,
            icon: icon.unwrap_or(""),
            shortcut: shortcut(&id).unwrap_or_default(),
            value: String::new(),
            enabled: disabled.is_none(),
            reason: disabled.map(String::from).unwrap_or_default(),
            checkable: checked.is_some(),
            checked: checked.unwrap_or(false),
            id,
            up: None,
            down: None,
        })
    }
}

/// The menus' titles, in order (the category column).
pub fn categories(state: &dyn CommandState) -> Vec<String> {
    app_menu(state)
        .into_iter()
        .map(|(m, _)| m.title())
        .collect()
}

/// [`rows_of`] with each row's `up` and `down` set.
pub fn rows(
    state: &dyn CommandState,
    category: usize,
    picker: &str,
    query: &str,
    shortcut: &dyn Fn(&str) -> Option<String>,
) -> Vec<Row> {
    let mut rows = rows_of(state, category, picker, query, shortcut);
    let live: Vec<usize> = (0..rows.len()).filter(|i| rows[*i].live()).collect();
    for (i, r) in rows.iter_mut().enumerate() {
        r.up = live.iter().rev().find(|j| **j < i).copied();
        r.down = live.iter().find(|j| **j > i).copied();
    }
    rows
}

/// The item column: the search results for `query` when it is not blank, else the
/// choices of the picker at row `picker` of menu `category` (with a Back row first)
/// when `picker` is not empty, else that menu's rows. `shortcut` gives the chord
/// bound to an id, as the platform writes it.
fn rows_of(
    state: &dyn CommandState,
    category: usize,
    picker: &str,
    query: &str,
    shortcut: &dyn Fn(&str) -> Option<String>,
) -> Vec<Row> {
    if let Some(scope) = picker.strip_prefix("__palette_") {
        return palette_rows(state, scope, query, shortcut);
    }
    if !query.trim().is_empty() {
        return search(state, query)
            .into_iter()
            .filter_map(|i| Row::command(i, shortcut))
            .collect();
    }
    let menus = app_menu(state);
    let Some((_, menu)) = menus.into_iter().nth(category) else {
        return Vec::new();
    };
    // `at` is a picker's row; `at/g` its group `g` (Add source › Network).
    let (at, group) = match picker.split_once('/') {
        Some((a, g)) => (a.parse::<usize>(), g.parse::<usize>().ok()),
        None => (picker.parse::<usize>(), None),
    };
    if let Ok(at) = at {
        if let Some(AppRow::Item(MenuItem::Choices {
            title,
            icon,
            disabled,
            choices,
            groups,
        })) = menu.into_iter().nth(at)
        {
            let open = disabled.is_none();
            let reason = disabled.map(String::from).unwrap_or_default();
            let choice = |(t, id, current): &(String, CommandId, bool)| {
                let row_icon = rbs_ui::command::choice_icon(id, *current)
                    .or(icon)
                    .unwrap_or("");
                let id = id.to_string();
                Row {
                    kind: Kind::Command,
                    title: t.clone(),
                    icon: row_icon,
                    shortcut: shortcut(&id).unwrap_or_default(),
                    value: String::new(),
                    id,
                    enabled: open,
                    checkable: true,
                    checked: *current,
                    reason: reason.clone(),
                    up: None,
                    down: None,
                }
            };
            if let Some(g) = group {
                let Some(g) = groups.get(g) else {
                    return Vec::new();
                };
                // Back goes to the picker the group is in.
                let mut out = vec![Row {
                    id: at.to_string(),
                    ..Row::plain(Kind::Back, &g.title)
                }];
                out.extend(
                    choices[g.at..(g.at + g.len).min(choices.len())]
                        .iter()
                        .map(choice),
                );
                return out;
            }
            let mut out = vec![Row::plain(Kind::Back, &title)];
            for row in rbs_ui::command::choice_rows(choices.len(), &groups) {
                match row {
                    rbs_ui::command::ChoiceRow::Choice(i) => {
                        // Add browser panel… after a divider (ADR-0278 decision 4).
                        if crate::menu_bar::is_tail(&choices[i].1) && out.len() > 1 {
                            out.push(Row::plain(Kind::Separator, ""));
                        }
                        out.push(choice(&choices[i]));
                    }
                    rbs_ui::command::ChoiceRow::Group(g) => {
                        let index = groups.iter().position(|x| x == g).unwrap_or(0);
                        out.push(Row {
                            icon: g.icon,
                            id: format!("{at}/{index}"),
                            enabled: open,
                            reason: reason.clone(),
                            ..Row::plain(Kind::Picker, &g.title)
                        });
                    }
                }
            }
            return out;
        }
        return Vec::new();
    }
    menu.into_iter()
        .enumerate()
        .filter_map(|(at, row)| match row {
            AppRow::Heading(h) => Some(Row::plain(Kind::Heading, &rbs_ui::command::group_title(h))),
            AppRow::Separator => Some(Row::plain(Kind::Separator, "")),
            AppRow::Item(MenuItem::Choices {
                title,
                icon,
                disabled,
                choices,
                ..
            }) => Some(Row {
                kind: Kind::Picker,
                value: choices
                    .iter()
                    .find(|c| c.2)
                    .map(|c| c.0.clone())
                    .unwrap_or_default(),
                enabled: disabled.is_none() && !choices.is_empty(),
                reason: disabled.map(String::from).unwrap_or_default(),
                icon: icon.unwrap_or(""),
                id: at.to_string(),
                ..Row::plain(Kind::Picker, &title)
            }),
            AppRow::Item(i) => Row::command(i, shortcut),
        })
        .collect::<Vec<_>>()
        .into_iter()
        // A hidden command can leave two separators side by side.
        .fold(Vec::<Row>::new(), |mut out, row| {
            let twice = row.kind == Kind::Separator
                && out.last().is_some_and(|r| r.kind == Kind::Separator);
            if !twice {
                out.push(row);
            }
            out
        })
}

/// Rows for the floating Command Palette, filtered by `scope`:
/// `"commands"` (default: runnable studio/source/scene/panel commands, no settings),
/// `"settings"` (only Settings sections and settings index hits), or `"all"` (everything).
fn palette_rows(
    state: &dyn CommandState,
    scope: &str,
    query: &str,
    shortcut: &dyn Fn(&str) -> Option<String>,
) -> Vec<Row> {
    use rbs_ui::command::{MAX_SEARCH_RESULTS, Menu, SETTINGS_SECTIONS, settings_section_title};
    let is_setting = |id: &str| id.starts_with("ui.settings.open");
    if !query.trim().is_empty() {
        return search(state, query)
            .into_iter()
            .filter_map(|i| Row::command(i, shortcut))
            .filter(|r| match scope {
                "commands" => !is_setting(&r.id),
                "settings" => is_setting(&r.id),
                _ => true,
            })
            .collect();
    }
    if scope == "settings" {
        return SETTINGS_SECTIONS
            .iter()
            .map(|s| {
                let id = format!("ui.settings.open?section={s}");
                Row {
                    kind: Kind::Command,
                    title: settings_section_title(s),
                    icon: "gear",
                    shortcut: shortcut(&id).unwrap_or_default(),
                    value: String::new(),
                    id,
                    enabled: true,
                    checkable: false,
                    checked: false,
                    reason: String::new(),
                    up: None,
                    down: None,
                }
            })
            .collect();
    }
    let order = [
        Menu::Output,
        Menu::Source,
        Menu::Scene,
        Menu::Edit,
        Menu::View,
        Menu::File,
        Menu::Window,
        Menu::Help,
    ];
    let menus = app_menu(state);
    let mut out = Vec::new();
    for want in order {
        for (menu, rows) in &menus {
            if *menu != want {
                continue;
            }
            for row in rows {
                let AppRow::Item(item) = row else { continue };
                if let Some(r) = Row::command(item.clone(), shortcut)
                    && r.enabled
                    && (scope != "commands" || !is_setting(&r.id))
                {
                    out.push(r);
                    if out.len() >= MAX_SEARCH_RESULTS {
                        return out;
                    }
                }
            }
        }
    }
    out
}

/// Where the picker `base` (`profile.select`) is in the RBS menu, as
/// `(category, row)` for [`rows`]' `picker`: the bottom row's buttons open it.
pub fn picker_of(state: &dyn CommandState, base: &str) -> Option<(usize, usize)> {
    app_menu(state)
        .into_iter()
        .enumerate()
        .find_map(|(category, (_, rows))| {
            rows.into_iter()
                .position(|row| {
                    matches!(row, AppRow::Item(MenuItem::Choices { choices, .. })
                    if choices.iter().any(|c| c.1.base() == base))
                })
                .map(|at| (category, at))
        })
}

/// [`picker_of`] as the menu's `AppMenuPicker` takes it: category -1 when the picker
/// is in no menu.
pub fn picker_at(state: &dyn CommandState, base: &str) -> crate::ui::AppMenuPicker {
    let (category, at) = picker_of(state, base)
        .and_then(|(category, at)| Some((i32::try_from(category).ok()?, at.to_string())))
        .unwrap_or((-1, String::new()));
    crate::ui::AppMenuPicker {
        category,
        picker: at.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rbs_ui::command::CommandId;

    struct State;

    impl CommandState for State {
        fn enabled(&self, id: &CommandId) -> Result<(), rbs_ui::command::Disabled> {
            match id.base() {
                "edit.redo" => Err("Nothing to redo.".into()),
                _ => Ok(()),
            }
        }
        fn checked(&self, id: &CommandId) -> bool {
            id.param("area") == Some("left")
        }
        fn choices(&self, id: &CommandId) -> Vec<(String, String, bool)> {
            match id.base() {
                "ui.workspace.select" => vec![
                    ("Edit".into(), "Edit".into(), true),
                    ("Live".into(), "Live".into(), false),
                ],
                "profile.select" => vec![
                    ("Default".into(), "p1".into(), true),
                    ("Podcast".into(), "p2".into(), false),
                ],
                "ui.browser_panel.select" => vec![
                    ("Chat".into(), "rbs.browser?id=abcdefghijkl".into(), true),
                    ("Add browser panel…".into(), "add".into(), false),
                ],
                _ => Vec::new(),
            }
        }
    }

    fn none(_: &str) -> Option<String> {
        None
    }

    #[test]
    fn categories_follow_the_menu_bar() {
        let c = categories(&State);
        assert_eq!(c[0], "File");
        assert!(c.iter().any(|t| t == "View") && c.iter().any(|t| t == "Help"));
    }

    #[test]
    fn a_menu_has_pickers_groups_and_commands() {
        let view = categories(&State)
            .iter()
            .position(|c| *c == "View")
            .unwrap();
        let r = rows(&State, view, "", "", &|id| {
            (id == "ui.area.hide_all").then(|| "Ctrl+Alt+0".to_owned())
        });
        assert_eq!(r[0].kind, Kind::Picker);
        assert_eq!(
            (r[0].title.as_str(), r[0].value.as_str()),
            ("Workspace", "Edit")
        );
        assert_eq!(r[0].icon, "layout");
        let areas = r.iter().find(|x| x.title == "Areas").unwrap();
        assert_eq!(areas.kind, Kind::Picker);
        let area_rows = rows(&State, view, &areas.id, "", &|id| {
            (id == "ui.area.hide_all").then(|| "Ctrl+Alt+0".to_owned())
        });
        assert_eq!(area_rows[0].kind, Kind::Back);
        let left = area_rows
            .iter()
            .find(|x| x.id == "ui.area.toggle?area=left")
            .unwrap();
        assert!(left.checkable && left.checked);
        let hide = area_rows
            .iter()
            .find(|x| x.id == "ui.area.hide_all")
            .unwrap();
        assert_eq!(hide.shortcut, "Ctrl+Alt+0");
        assert!(r.iter().any(|x| x.title == "Display"));

        assert_eq!((r[0].up, r[0].down), (None, Some(2)));
        assert_eq!(r[2].up, Some(0), "the separator is skipped");
        let choices = rows(&State, view, &r[0].id, "", &none);
        assert_eq!(choices[0].kind, Kind::Back);
        assert_eq!(choices[1].id, "ui.workspace.select?name=Edit");
        assert!(choices[1].checked && !choices[2].checked);
    }

    #[test]
    fn disabled_rows_say_why() {
        let edit = categories(&State)
            .iter()
            .position(|c| *c == "Edit")
            .unwrap();
        let r = rows(&State, edit, "", "", &none);
        let redo = r.iter().find(|x| x.id == "edit.redo").unwrap();
        assert!(!redo.enabled);
        assert_eq!(redo.reason, "Nothing to redo.");
    }

    #[test]
    fn search_finds_commands_choices_and_settings_sections() {
        let r = rows(&State, 0, "", "live", &none);
        assert!(r.iter().any(|x| x.title == "Workspace: Live"));
        let r = rows(&State, 0, "", "settings appear", &none);
        assert_eq!(r[0].id, "ui.settings.open?section=appearance");
        assert_eq!(r[0].title, "Settings: Appearance");
        let r = rows(&State, 0, "", "view reset", &none);
        assert!(r.iter().all(|x| x.kind == Kind::Command));
        assert!(r.iter().any(|x| x.id == "ui.layout.reset_sizes"));
        assert!(rows(&State, 0, "", "zzz", &none).is_empty());
    }

    #[test]
    fn the_profile_picker_opens_its_choices() {
        let (category, at) = picker_of(&State, "profile.select").unwrap();
        let r = rows(&State, category, &at.to_string(), "", &none);
        assert_eq!(r[0].kind, Kind::Back);
        assert_eq!(r[1].id, "profile.select?id=p1");
        assert!(r[1].checked);
        assert_eq!(picker_of(&State, "no.such"), None);
    }

    #[test]
    fn add_browser_panel_follows_a_divider() {
        let (category, at) = picker_of(&State, "ui.browser_panel.select").unwrap();
        let r = rows(&State, category, &at.to_string(), "", &none);
        let kinds: Vec<Kind> = r.iter().map(|r| r.kind).collect();
        assert_eq!(
            kinds,
            [Kind::Back, Kind::Command, Kind::Separator, Kind::Command]
        );
        assert_eq!(r[3].id, "ui.browser_panel.select?id=add");
    }
}
