//! The built menus: the context and command menus, the application menu and the
//! default toolbar (ADR-0050).

use super::*;

/// One item of a built menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MenuItem {
    /// A command.
    Command {
        /// What a click runs.
        id: CommandId,
        /// Title.
        title: String,
        /// Default shortcut text.
        shortcut: Option<&'static str>,
        /// Why it is disabled; `None` when enabled.
        disabled: Option<Disabled>,
        /// `Some` for checkable entries.
        checked: Option<bool>,
        /// Icon name from the icon set ([`icon`]).
        icon: Option<&'static str>,
    },
    /// A submenu of a picker's choices or a `{Group}` of commands.
    Choices {
        /// The picker's or group's title.
        title: String,
        /// Icon name from the icon set ([`icon`]).
        icon: Option<&'static str>,
        /// Why the submenu cannot run; `None` when it can (entries inside may still
        /// be filtered out). Locked transforms set this so the menu greys out.
        disabled: Option<Disabled>,
        /// `(title, id to run, checked)`, every choice in menu order; the members of
        /// a group sit together where the group shows.
        choices: Vec<(String, CommandId, bool)>,
        /// Runs of `choices` that show as one submenu inside this one
        /// ([`CommandState::choice_group`]: Add source's Network). A menu that cannot
        /// nest lists `choices` as they are.
        groups: Vec<ChoiceGroup>,
    },
    /// A separator.
    Separator,
}

/// A submenu inside a picker's submenu: `choices[at..at + len]` of its
/// [`MenuItem::Choices`], under one title (Add source › Network › NDI, SRT).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChoiceGroup {
    /// Title.
    pub title: String,
    /// Icon name from the icon set ([`icon`]).
    pub icon: &'static str,
    /// Index of its first choice.
    pub at: usize,
    /// How many choices it holds (at least one).
    pub len: usize,
}

/// One row of a picker's submenu: a choice, or a group of choices shown as a submenu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChoiceRow<'a> {
    /// `choices[i]`.
    Choice(usize),
    /// A group, with the index of its first choice.
    Group(&'a ChoiceGroup),
}

/// The rows of a picker's submenu in order: each choice outside a group, and each
/// group once, where its first choice is.
pub fn choice_rows(choices_len: usize, groups: &[ChoiceGroup]) -> Vec<ChoiceRow<'_>> {
    let mut out = Vec::with_capacity(choices_len);
    let mut i = 0;
    while i < choices_len {
        match groups.iter().find(|g| g.at == i && g.len > 0) {
            Some(g) => {
                out.push(ChoiceRow::Group(g));
                i += g.len;
            }
            None => {
                out.push(ChoiceRow::Choice(i));
                i += 1;
            }
        }
    }
    out
}

/// Orders `choices` so each group's members sit together where its first member was,
/// and returns the groups ([`CommandState::choice_group`]; `param` is the picker's
/// parameter, read from each choice's id).
fn group_choices(
    id: &CommandId,
    param: &str,
    choices: Vec<(String, CommandId, bool)>,
    state: &dyn CommandState,
) -> (Vec<(String, CommandId, bool)>, Vec<ChoiceGroup>) {
    // Each choice's group (index into `heads`), in the order groups first appear.
    let mut heads: Vec<(String, &'static str)> = Vec::new();
    let mut tagged: Vec<(Option<usize>, (String, CommandId, bool))> = Vec::new();
    for c in choices {
        let group =
            c.1.param(param)
                .and_then(|value| state.choice_group(id, value))
                .map(
                    |(title, icon)| match heads.iter().position(|h| h.0 == title) {
                        Some(at) => at,
                        None => {
                            heads.push((title, icon));
                            heads.len() - 1
                        }
                    },
                );
        tagged.push((group, c));
    }
    // A group of one is no group: its choice stays a plain row.
    for g in 0..heads.len() {
        if tagged.iter().filter(|(t, _)| *t == Some(g)).count() < 2 {
            for t in tagged.iter_mut().filter(|(t, _)| *t == Some(g)) {
                t.0 = None;
            }
        }
    }
    if tagged.iter().all(|(t, _)| t.is_none()) {
        return (tagged.into_iter().map(|(_, c)| c).collect(), Vec::new());
    }
    let mut out = Vec::with_capacity(tagged.len());
    let mut groups = Vec::new();
    let mut placed = vec![false; heads.len()];
    for at in 0..tagged.len() {
        match tagged[at].0 {
            None => out.push(tagged[at].1.clone()),
            Some(g) if !placed[g] => {
                placed[g] = true;
                let start = out.len();
                out.extend(
                    tagged[at..]
                        .iter()
                        .filter(|(t, _)| *t == Some(g))
                        .map(|(_, c)| c.clone()),
                );
                groups.push(ChoiceGroup {
                    title: heads[g].0.clone(),
                    icon: heads[g].1,
                    at: start,
                    len: out.len() - start,
                });
            }
            Some(_) => {}
        }
    }
    (out, groups)
}

pub(super) fn item(id: CommandId, e: &Entry, state: &dyn CommandState) -> MenuItem {
    if let Kind::Picker { param, .. } = e.kind
        && id.param(param).is_none()
    {
        let choices = state
            .choices(&id)
            .into_iter()
            .map(|(t, v, current)| {
                // The choice keeps the menu's target (`id=` of a panel), so it runs on it.
                let mut params = id.params().to_vec();
                params.push((param.to_owned(), v));
                params.sort();
                let run = CommandId {
                    base: e.id.to_owned(),
                    params,
                };
                (t, run, current)
            })
            // A choice whose id would pass the length limit cannot be run by id.
            .filter(|(_, run, _)| run.to_string().len() <= MAX_COMMAND_ID_LEN)
            .collect();
        let (choices, groups) = group_choices(&id, param, choices, state);
        return MenuItem::Choices {
            title: title(&id, e),
            icon: icon(&id, e),
            disabled: state.enabled(&id).err(),
            choices,
            groups,
        };
    }
    MenuItem::Command {
        title: state.title(&id).unwrap_or_else(|| title(&id, e)),
        shortcut: e.shortcut,
        disabled: state.enabled(&id).err(),
        checked: e.checkable.then(|| state.checked(&id)),
        icon: icon(&id, e),
        id,
    }
}

/// One row of a menu in the RBS menu: a section heading, a separator or an item.
#[derive(Clone, Debug, PartialEq)]
pub enum AppRow {
    /// A section heading (`#Layout` in [`MENU_LAYOUT`]).
    Heading(&'static str),
    /// A separator.
    Separator,
    /// A command or a picker's submenu.
    Item(MenuItem),
}

/// The menus of [`MENU_LAYOUT`] with their rows, for the shell's state, in menu bar
/// order. Menus without items are left out, and so are headings and separators that
/// would end a menu, lead it (a separator) or come twice (a separator after a
/// heading, a heading or separator after a separator, the later one wins). A
/// `{Title:icon` … `}` group becomes one [`MenuItem::Choices`] submenu (as in
/// [`context_menu`]); commands that do not [`CommandState::applies`] are left out.
pub fn app_menu(state: &dyn CommandState) -> Vec<(Menu, Vec<AppRow>)> {
    let mut out = Vec::new();
    for menu in Menu::ALL {
        let Some((_, ids)) = MENU_LAYOUT.iter().find(|(m, _)| *m == menu) else {
            continue;
        };
        let mut rows: Vec<AppRow> = Vec::new();
        // The picker ids that a group lists more than once with different parameters
        // (`output.with_vertical` for recording and for going live): flattened into
        // one submenu their choices would read the same, so each takes its picker's
        // title first ("When recording: Main only").
        let mut twice: Vec<&str> = Vec::new();
        #[allow(clippy::type_complexity)] // Local scratch, same shape as context_menu.
        let mut group: Option<(
            String,
            Option<&'static str>,
            Vec<(String, CommandId, bool)>,
            Option<Disabled>,
        )> = None;
        for (at, text) in ids.iter().enumerate() {
            if let Some(head) = text.strip_prefix('{') {
                let (title, icon) = match head.split_once(':') {
                    Some((t, i)) => (t, Some(i)),
                    None => (head, None),
                };
                group = Some((group_title(title), icon, Vec::new(), None));
                twice = repeated_bases(&ids[at + 1..]);
                continue;
            }
            if *text == "}" {
                if let Some((title, icon, choices, disabled)) = group.take() {
                    // Always keep the group row: the menu bar's Slint shape is fixed
                    // from Shape, so dropping a type-empty group would mis-index choices.
                    rows.push(AppRow::Item(MenuItem::Choices {
                        title,
                        icon,
                        // Runnable entries keep the submenu open; an empty group
                        // (locked, wrong type, nothing selected) stays greyed out.
                        disabled: if choices.is_empty() {
                            disabled.or_else(|| Some(show_entry(&t::command_nothing_to_do).into()))
                        } else {
                            None
                        },
                        choices,
                        // A `{Group}`'s submenu lists its pickers' choices flat.
                        groups: Vec::new(),
                    }));
                }
                continue;
            }
            if *text == "|" {
                if group.is_some() {
                    continue;
                }
                if matches!(rows.last(), Some(AppRow::Item(_))) {
                    rows.push(AppRow::Separator);
                }
                continue;
            }
            if let Some(h) = text.strip_prefix('#') {
                if group.is_some() {
                    continue;
                }
                if matches!(rows.last(), Some(AppRow::Heading(_) | AppRow::Separator)) {
                    rows.pop();
                }
                rows.push(AppRow::Heading(h));
                continue;
            }
            let Ok(id) = CommandId::parse(text) else {
                continue;
            };
            let Ok(Some(e)) = id.resolve() else {
                continue;
            };
            // Non-applying commands stay out of the submenu (mic: no Transform
            // rows); the group row itself is still emitted above so the menu
            // bar's choice indices stay aligned with the generated Slint shape.
            if !state.applies(&id) {
                continue;
            }
            let prefix = twice.contains(&id.base()).then(|| flat_title(&id, e));
            let made = item(id, e, state);
            if let Some((_, _, choices, group_disabled)) = group.as_mut() {
                match made {
                    MenuItem::Command {
                        title,
                        disabled: None,
                        checked,
                        id,
                        ..
                    } => choices.push((title, id, checked.unwrap_or(false))),
                    MenuItem::Command {
                        disabled: Some(reason),
                        ..
                    } => {
                        group_disabled.get_or_insert(reason);
                    }
                    MenuItem::Choices {
                        disabled: None,
                        choices: c,
                        ..
                    } => match &prefix {
                        Some(p) => choices.extend(
                            c.into_iter()
                                .map(|(t, run, on)| (format!("{p}: {t}"), run, on)),
                        ),
                        None => choices.extend(c),
                    },
                    MenuItem::Choices {
                        disabled: Some(reason),
                        ..
                    } => {
                        group_disabled.get_or_insert(reason);
                    }
                    _ => {}
                }
                continue;
            }
            rows.push(AppRow::Item(made));
        }
        while matches!(rows.last(), Some(AppRow::Heading(_) | AppRow::Separator)) {
            rows.pop();
        }
        if !rows.is_empty() {
            out.push((menu, rows));
        }
    }
    out
}

/// What a picker's choices start with when a group lists the picker twice and its
/// choices are flattened into the group's submenu: shorter than its submenu title, so
/// the row with its choice still fits the menu.
fn flat_title(id: &CommandId, e: &Entry) -> String {
    match (e.id, id.param("kind")) {
        ("output.with_vertical", Some("record")) => {
            show_entry(&t::command_output_with_vertical_flat_record)
        }
        ("output.with_vertical", Some("stream")) => {
            show_entry(&t::command_output_with_vertical_flat_stream)
        }
        _ => title(id, e),
    }
}

/// The base ids listed more than once in a `{Group` whose entries start `inside` (up
/// to its `}`).
fn repeated_bases<'a>(inside: &[&'a str]) -> Vec<&'a str> {
    let bases: Vec<&str> = inside
        .iter()
        .take_while(|t| **t != "}")
        .map(|t| t.split_once('?').map_or(*t, |(base, _)| base))
        .collect();
    let mut out: Vec<&str> = Vec::new();
    for (i, base) in bases.iter().enumerate() {
        if bases[i + 1..].contains(base) && !out.contains(base) {
            out.push(base);
        }
    }
    out
}

/// The menu bar's menus with their items, from [`MENU_LAYOUT`] and the shell's state:
/// the RBS menu's rows with each heading drawn as a separator (none at a menu's
/// start). Menus without items are left out.
pub fn menus(state: &dyn CommandState) -> Vec<(Menu, Vec<MenuItem>)> {
    app_menu(state)
        .into_iter()
        .map(|(menu, rows)| {
            let mut items = Vec::new();
            for row in rows {
                match row {
                    AppRow::Item(i) => items.push(i),
                    AppRow::Heading(_) | AppRow::Separator => {
                        if !items.is_empty() {
                            items.push(MenuItem::Separator);
                        }
                    }
                }
            }
            (menu, items)
        })
        .collect()
}

/// The default toolbar (Edit's, and that of user workspaces without one). Only
/// commands the registry has; items join as their commands do. The area toggles sit
/// on the left, after the Workspace picker, where the row has room; Settings is the
/// frame's own button before the window buttons (owner, 2026-12-16).
pub fn default_toolbar() -> Toolbar {
    let items = [
        "ui.workspace.select",
        "ui.area.toggle?area=left",
        "ui.area.toggle?area=bottom",
        "ui.area.toggle?area=right",
        "canvas.vertical_preview.toggle",
        "~",
    ];
    Toolbar {
        style: ToolbarStyle::IconsText,
        visible: true,
        items: items
            .iter()
            .map(|t| match *t {
                "|" => ToolbarItem::Separator,
                "~" => ToolbarItem::Space,
                id => ToolbarItem::Command((*id).to_owned()),
            })
            .collect(),
    }
}
