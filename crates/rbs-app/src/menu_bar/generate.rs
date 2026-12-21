//! The window files' generated menu bar (test support): `RBS_UPDATE_MENU_BAR=1` refreshes them.

use super::*;

/// `s` as a Slint string literal.
pub fn quoted(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Whether `id` belongs to the guest feature (ADR-0209).
fn is_guest(id: &str) -> bool {
    id.starts_with("ui.guest.")
}

/// A state whose every picker has one choice, so its submenu names the picker.
struct OneChoice;

impl CommandState for OneChoice {
    fn enabled(&self, _: &CommandId) -> Result<(), Disabled> {
        Ok(())
    }
    fn checked(&self, _: &CommandId) -> bool {
        false
    }
    fn choices(&self, _: &CommandId) -> Vec<(String, String, bool)> {
        vec![(String::new(), "x".into(), false)]
    }
}

/// The generated `MenuBar` element, each line indented by `indent`.
pub fn slint_text(indent: &str) -> String {
    let mut out = String::new();
    let mut line = |depth: usize, text: &str| {
        out.push_str(indent);
        for _ in 0..depth {
            out.push_str("    ");
        }
        out.push_str(text);
        out.push('\n');
    };
    // macOS only: Windows and Linux use the RBS menu instead (spec, "RBS menu").
    line(0, "if Shell.native-menu-bar: MenuBar {");
    let mut index = 0usize;
    let mut picker = 0usize;
    // Per picker, in order: whether its choices may be grouped (`GROUPED_PICKERS`).
    let grouped_pickers: Vec<bool> = menus(&OneChoice)
        .into_iter()
        .flat_map(|(_, items)| items)
        .filter_map(|i| match i {
            MenuItem::Choices { choices, .. } => Some(
                choices
                    .first()
                    .is_some_and(|c| rbs_ui::command::GROUPED_PICKERS.contains(&c.1.base())),
            ),
            _ => None,
        })
        .collect();
    for (menu, items) in menus(&Shape) {
        line(1, "Menu {");
        line(2, &format!("title: @tr({});", quoted(&menu.title())));
        let items: Vec<_> = items.into_iter().collect();
        for (at, item) in items.iter().enumerate() {
            match item {
                MenuItem::Command { id, checked, .. } => {
                    let run = quoted(&id.to_string());
                    // The guest feature is off by default (ADR-0209): its items are
                    // not made while `Experience.guests` is false.
                    let head = if is_guest(&id.to_string()) {
                        "for _ in Experience.guests ? 1 : 0: MenuItem"
                    } else {
                        "MenuItem"
                    };
                    let mut props = format!(
                        "{head} {{ title: Menus.titles[{index}]; icon: Menus.icons[{index}]; enabled: Menus.enabled[{index}];"
                    );
                    if checked.is_some() {
                        props.push_str(&format!(
                            " checkable: true; checked: Menus.checked[{index}];"
                        ));
                    }
                    props.push_str(&format!(" activated => {{ Menus.run({run}); }} }}"));
                    line(2, &props);
                    index += 1;
                }
                MenuItem::Choices { choices, .. } => {
                    line(2, "Menu {");
                    line(3, &format!("title: Menus.titles[{index}];"));
                    line(3, &format!("icon: Menus.icons[{index}];"));
                    line(3, &format!("enabled: Menus.enabled[{index}];"));
                    line(
                        3,
                        &format!(
                            "for c in Menus.choices[{picker}]: MenuItem {{ title: c.title; icon: c.icon; checkable: true; checked: c.checked; activated => {{ Menus.run(c.id); }} }}"
                        ),
                    );
                    // A picker whose choices may be grouped: each group a submenu,
                    // then the choices after it (`Values::groups`, `Values::after`).
                    if grouped_pickers.get(picker).copied().unwrap_or(false) {
                        line(
                            3,
                            &format!(
                                "for g in Menus.groups[{picker}]: Menu {{ title: g.title; icon: g.icon; for c in g.choices: MenuItem {{ title: c.title; icon: c.icon; checkable: true; checked: c.checked; activated => {{ Menus.run(c.id); }} }} }}"
                            ),
                        );
                        line(
                            3,
                            &format!(
                                "for c in Menus.after[{picker}]: MenuItem {{ title: c.title; icon: c.icon; checkable: true; checked: c.checked; activated => {{ Menus.run(c.id); }} }}"
                            ),
                        );
                    }
                    // Add browser panel… after a divider (ADR-0278 decision 4).
                    if choices
                        .iter()
                        .any(|(_, id, _)| browser_panel_menu::is_tail(id))
                    {
                        line(
                            3,
                            &format!(
                                "for _ in Menus.choices[{picker}].length > 0 ? 1 : 0: MenuSeparator {{ }}"
                            ),
                        );
                        line(
                            3,
                            &format!(
                                "for c in Menus.tails[{picker}]: MenuItem {{ title: c.title; icon: c.icon; activated => {{ Menus.run(c.id); }} }}"
                            ),
                        );
                    }
                    line(2, "}");
                    index += 1;
                    picker += 1;
                }
                MenuItem::Separator => {
                    let guest_next = matches!(items.get(at + 1),
                        Some(MenuItem::Command { id, .. }) if is_guest(&id.to_string()));
                    line(
                        2,
                        if guest_next {
                            "for _ in Experience.guests ? 1 : 0: MenuSeparator { }"
                        } else {
                            "MenuSeparator { }"
                        },
                    );
                }
            }
        }
        line(1, "}");
    }
    line(0, "}");
    out
}

/// The begin and end marker lines around each generated copy in the window files.
pub const BEGIN: &str = "// BEGIN generated menu bar (menu_bar.rs; do not edit)";
pub const END: &str = "// END generated menu bar";

/// `text` with every generated copy replaced by the current one, or `None` when it
/// has no marker pair or a broken one.
pub fn refreshed(text: &str) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    let mut found = false;
    while let Some(begin) = rest.find(BEGIN) {
        let line_start = rest[..begin].rfind('\n').map_or(0, |i| i + 1);
        let indent = &rest[line_start..begin];
        let after = begin + BEGIN.len();
        let end = after + rest[after..].find(END)?;
        let end_line = rest[..end].rfind('\n').map_or(0, |i| i + 1);
        out.push_str(&rest[..after]);
        out.push('\n');
        out.push_str(&slint_text(indent));
        out.push_str(&rest[end_line..end]);
        rest = &rest[end..];
        found = true;
    }
    if !found {
        return None;
    }
    out.push_str(rest);
    Some(out)
}
