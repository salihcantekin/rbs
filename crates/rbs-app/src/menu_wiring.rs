//! Menu bar, RBS app menu, and context menu callback wiring.

use super::*;

/// Connect one window's menu bar to the shared state.
pub(crate) fn install_menus(g: &Menus<'_>, ctx: &Ctx) {
    let c = ctx.clone();
    g.on_run(move |id| c.update(move |app| app.run_command(&id)));
}

/// Connect the main window's RBS menu to the shared state. Rows are made when the
/// menu asks, so it shows the state of the moment and costs nothing while closed.
pub(crate) fn install_app_menu(g: &AppMenus<'_>, ctx: &Ctx) {
    let c = ctx.clone();
    let main = ctx.app.borrow().main.as_weak();
    g.on_prepare(move || {
        entry::guard(|| {
            let Some(main) = main.upgrade() else { return };
            let g = main.global::<AppMenus>();
            let (Ok(app), Ok(keys)) = (c.app.try_borrow(), c.keys.try_borrow()) else {
                return;
            };
            let shown = app.shown();
            let cats: Vec<slint::SharedString> = app_menu::categories(&shown)
                .into_iter()
                .map(Into::into)
                .collect();
            g.set_categories(ModelRc::new(VecModel::from(cats)));
            g.set_profile_picker(app_menu::picker_at(&shown, "profile.select"));
            g.set_collection_picker(app_menu::picker_at(&shown, "collection.select"));
            g.set_search_shortcut(keys.label("ui.app_menu.open").unwrap_or_default().into());
            g.set_settings_shortcut(keys.label("ui.settings.open").unwrap_or_default().into());
        })
    });
    let c = ctx.clone();
    g.on_rows(move |category, picker, query| {
        let rows = match (c.app.try_borrow(), c.keys.try_borrow()) {
            (Ok(app), Ok(keys)) => entry::guard_or(Vec::new, || {
                app_menu::rows(
                    &app.shown(),
                    usize::try_from(category).unwrap_or(0),
                    &picker,
                    &query,
                    &|id| keys.label(id),
                )
            }),
            _ => Vec::new(),
        };
        let rows: Vec<AppMenuRow> = rows
            .into_iter()
            .map(|r| AppMenuRow {
                kind: r.kind as i32,
                title: r.title.into(),
                icon: r.icon.into(),
                shortcut: r.shortcut.into(),
                value: r.value.into(),
                id: r.id.into(),
                enabled: r.enabled,
                checkable: r.checkable,
                checked: r.checked,
                reason: r.reason.into(),
                up: r.up.and_then(|i| i32::try_from(i).ok()).unwrap_or(-1),
                down: r.down.and_then(|i| i32::try_from(i).ok()).unwrap_or(-1),
            })
            .collect();
        ModelRc::new(VecModel::from(rows))
    });
    let c = ctx.clone();
    g.on_run(move |id| c.update(move |app| app.run_command(&id)));
}

/// Connect one window's context menus to the shared state. The items are made at
/// once, so the menu shows the state of the moment; the selection a right-click makes
/// reaches the views on the next sync.
/// The name prompt of the main window (Save as new): Enter saves, and a refusal stays
/// in the prompt as its error line; Escape or the Cancel button closes it.
pub(crate) fn install_name_prompt(g: &Overlays<'_>, ctx: &Ctx) {
    {
        let ctx = ctx.clone();
        g.on_name_accepted(move |name| {
            let name = name.to_string();
            ctx.update(move |app: &mut App| {
                // One answer at a time: an Enter while the writer thread works is dropped.
                if library_transfer::NAME_WRITING.get() {
                    return;
                }
                let done = match app.name_for {
                    Some(Ask::Entry(kind, op)) => app.entry_command(kind, op, &name),
                    Some(Ask::Track(t)) => app.track_named(t, &name).map(|()| None),
                    Some(Ask::SharedLevels(id)) => {
                        app.studio.use_shared_levels(id);
                        Ok(None)
                    }
                    Some(Ask::RemoveRule(id)) => {
                        automation_page::remove(app, id);
                        Ok(None)
                    }
                    Some(Ask::BrowserPanel(remove)) => {
                        app.browser_panel_confirmed(remove);
                        Ok(None)
                    }
                    _ => app.save_workspace_as(&name).map(|()| None),
                };
                match done {
                    Ok(Some(write)) => {
                        library_transfer::NAME_WRITING.set(true);
                        library_transfer::when_written(write, App::name_answered);
                    }
                    done => app.name_answered(done.map(drop)),
                }
            });
        });
    }
    let ctx = ctx.clone();
    g.on_name_cancelled(move || {
        entry::guard(|| {
            ctx.update(|app: &mut App| {
                app.name_for = None;
                app.main.global::<Overlays>().set_name_open(false);
            });
        });
    });
}

/// The Add vertical output dialog: Add and Remove send the host's commands and close
/// it (a refusal comes back as a notice); Escape or Cancel closes it.
pub(crate) fn install_vertical_prompt(g: &Overlays<'_>, ctx: &Ctx) {
    {
        let ctx = ctx.clone();
        g.on_vertical_accepted(move || {
            entry::guard(|| {
                ctx.update(|app: &mut App| {
                    let o = app.main.global::<Overlays>();
                    let (w, h) =
                        match rbs_app::option_lists::VERTICAL_SIZES.at(o.get_vertical_size()) {
                            Some((w, h)) => (w as f32, h as f32),
                            None => (o.get_vertical_w(), o.get_vertical_h()),
                        };
                    let fits =
                        |v: f32| (64.0..=8192.0).contains(&v) && v.fract() == 0.0 && v % 2.0 == 0.0;
                    if !fits(w) || !fits(h) {
                        o.set_vertical_error(
                            rbs_ui::text::show(
                                &rbs_ui::text::Message::app_w_width_and_height_must_be_even_numbers(
                                ),
                            )
                            .into(),
                        );
                        return;
                    }
                    let (follow, layout) = (o.get_vertical_follow(), o.get_vertical_layout());
                    app.studio.add_vertical(w as u32, h as u32, follow, layout);
                    o.set_vertical_open(false);
                });
            });
        });
    }
    {
        let ctx = ctx.clone();
        g.on_vertical_removed(move || {
            entry::guard(|| {
                ctx.update(|app: &mut App| {
                    app.studio.remove_vertical();
                    app.main.global::<Overlays>().set_vertical_open(false);
                });
            });
        });
    }
    let ctx = ctx.clone();
    g.on_vertical_cancelled(move || {
        entry::guard(|| {
            ctx.update(|app: &mut App| {
                app.main.global::<Overlays>().set_vertical_open(false);
            });
        });
    });
}

/// The searchable picker's callbacks (every window has them; the one it is open in
/// answers).
pub(crate) fn install_picker(g: &Overlays<'_>, ctx: &Ctx) {
    {
        let ctx = ctx.clone();
        g.on_picker_chosen(move |index| {
            entry::guard(|| {
                ctx.update(move |app: &mut App| {
                    if ui_commands::chosen(app, index) {
                        app.close_picker_ui();
                    }
                });
            });
        });
    }
    {
        let ctx = ctx.clone();
        g.on_picker_filtered(move |text| {
            let text = text.to_string();
            entry::guard(|| {
                ctx.update(move |app: &mut App| {
                    app.studio.filter_add_picker(&text);
                    app.sync_picker();
                });
            });
        });
    }
    {
        let ctx = ctx.clone();
        g.on_picker_option_toggled(move |on| {
            entry::guard(|| {
                ctx.update(move |app: &mut App| {
                    app.studio.set_picker_audio(on);
                    app.sync_picker();
                });
            });
        });
    }
    {
        let ctx = ctx.clone();
        g.on_picker_retry(move || {
            entry::guard(|| {
                ctx.update(move |app: &mut App| {
                    app.studio.retry_add_picker();
                    app.sync_picker();
                });
            });
        });
    }
    let ctx = ctx.clone();
    g.on_picker_cancelled(move || {
        entry::guard(|| ctx.update(|app: &mut App| app.close_picker_ui()));
    });
}

pub(crate) fn install_context_menus<W>(w: &W, ctx: &Ctx, origin: Option<slint::Weak<FloatWindow>>)
where
    W: ComponentHandle + 'static,
    for<'a> ContextMenus<'a>: slint::Global<'a, W>,
{
    let g = w.global::<ContextMenus>();
    let c = ctx.clone();
    // The native menu (the projector, ADR-0137 decision 1).
    g.on_prepare(move |context, target| {
        let items = match c.app.try_borrow_mut() {
            Ok(mut app) => entry::guard_or(Vec::new, || app.context_items(&context, &target)),
            Err(_) => Vec::new(),
        };
        c.update(|_| {});
        let rows: Vec<ContextItem> = items.into_iter().map(context_row).collect();
        ModelRc::new(VecModel::from(rows))
    });
    // The drawn menu: its submenus and the focus it found, kept until the next one.
    let subs: Rc<RefCell<Vec<Vec<MenuRow>>>> = Rc::default();
    let nested: Rc<RefCell<Vec<Vec<Vec<MenuRow>>>>> = Rc::default();
    let focus: Rc<RefCell<Option<i_slint_core::item_tree::ItemWeak>>> = Rc::default();
    let c = ctx.clone();
    let weak = w.as_weak();
    let (subs_rows, nested_rows, focus_rows) = (subs.clone(), nested.clone(), focus.clone());
    g.on_rows(move |context, target| {
        let items = match c.app.try_borrow_mut() {
            Ok(mut app) => entry::guard_or(Vec::new, || app.context_items(&context, &target)),
            Err(_) => Vec::new(),
        };
        c.update(|_| {});
        let label = |id: &str| {
            c.keys
                .try_borrow()
                .ok()
                .and_then(|k| k.label(id))
                .unwrap_or_default()
        };
        let (rows, subs, inner) = menu_rows(items, &label);
        if let Some(w) = weak.upgrade() {
            *focus_rows.borrow_mut() = Some(rbs_app::popups::focused(w.window()));
            w.global::<ContextMenus>()
                .set_has_reasons(rows.iter().any(|r| !r.reason.is_empty()));
        }
        // One layer at a time (decision 2): the RBS menu and Command Palette give way.
        c.update(|app| {
            let g = app.main.global::<AppMenus>();
            g.set_open(false);
            g.set_palette_open(false);
        });
        *subs_rows.borrow_mut() = subs;
        *nested_rows.borrow_mut() = inner;
        ModelRc::new(VecModel::from(rows))
    });
    g.on_subsubmenu(move |index, row| {
        let rows = usize::try_from(index)
            .ok()
            .zip(usize::try_from(row).ok())
            .and_then(|(i, j)| nested.borrow().get(i).and_then(|r| r.get(j)).cloned())
            .unwrap_or_default();
        ModelRc::new(VecModel::from(rows))
    });
    g.on_submenu(move |index| {
        let rows = usize::try_from(index)
            .ok()
            .and_then(|i| subs.borrow().get(i).cloned())
            .unwrap_or_default();
        ModelRc::new(VecModel::from(rows))
    });
    g.on_find(|rows, from, letter| {
        entry::guard_or(
            || -1,
            || rbs_app::menu_layout::find_row(&rows, from, &letter),
        )
    });
    g.on_place(|anchor, w, h, win_w, win_h, margin, beside| {
        entry::guard_or(
            || anchor.clone(),
            || {
                rbs_app::menu_layout::place_cover(
                    anchor.clone(),
                    [w, h],
                    [win_w, win_h],
                    margin,
                    beside,
                )
            },
        )
    });
    let weak = w.as_weak();
    g.on_closed(move || {
        entry::guard(|| {
            let Some(item) = focus.borrow_mut().take() else {
                return;
            };
            let weak = weak.clone();
            // After the event that closed the menu, which Slint is still dispatching.
            entry::single_shot(Duration::ZERO, move || {
                if let Some(w) = weak.upgrade() {
                    rbs_app::popups::refocus(w.window(), &item);
                }
            });
        });
    });
    let c = ctx.clone();
    g.on_run(move |id| {
        // A row whose entry is disabled by now is refused (`run_command` shows why);
        // the menu then closes instead of showing a switch that did not move.
        let refused = c.app.try_borrow().is_ok_and(|app| app.refuses(&id));
        let origin = origin.clone();
        c.update(move |app| {
            app.run_origin = origin;
            app.run_command(&id);
            app.run_origin = None;
        });
        !refused
    });
}

/// The rows of a drawn menu (ADR-0137 decision 3) and the rows of each of its
/// submenus by row index; `label` gives the shortcut bound to an id, or "".
/// The drawn menu's rows of `items`, the rows of each item's submenu (empty for a
/// command or separator), and the rows of each submenu row's own submenu (a group of
/// choices, Add source › Network; empty for other rows), by `[item][row]`.
#[allow(clippy::type_complexity)] // Rows, submenus and their submenus, by index.
pub(crate) fn menu_rows(
    items: Vec<context_menu::Item>,
    label: &dyn Fn(&str) -> String,
) -> (Vec<MenuRow>, Vec<Vec<MenuRow>>, Vec<Vec<Vec<MenuRow>>>) {
    let mut subs = Vec::with_capacity(items.len());
    let mut nested = Vec::with_capacity(items.len());
    let choice_row = |(title, id, checked): &(String, String, bool)| {
        let cid = CommandId::parse(id).ok();
        // A boolean setting gets a switch; a picker's choice a check.
        let toggle = cid.as_ref().is_some_and(|c| {
            rbs_ui::command::entry(c.base()).is_some_and(|e| {
                e.checkable && !matches!(e.kind, rbs_ui::command::Kind::Picker { .. })
            })
        });
        let icon = cid
            .as_ref()
            .and_then(|c| rbs_ui::command::choice_icon(c, *checked && !toggle))
            .unwrap_or("");
        MenuRow {
            kind: context_menu::Kind::Command as i32,
            title: title.into(),
            icon: icon.into(),
            shortcut: label(id).into(),
            id: id.into(),
            enabled: true,
            checkable: toggle,
            checked: *checked,
            reason: Default::default(),
        }
    };
    let rows = items
        .into_iter()
        .map(|i| {
            let mut sub = Vec::new();
            let mut inner = Vec::new();
            for row in rbs_ui::command::choice_rows(i.choices.len(), &i.groups) {
                match row {
                    rbs_ui::command::ChoiceRow::Choice(at) => {
                        sub.push(choice_row(&i.choices[at]));
                        inner.push(Vec::new());
                    }
                    rbs_ui::command::ChoiceRow::Group(g) => {
                        let members = &i.choices[g.at..(g.at + g.len).min(i.choices.len())];
                        sub.push(MenuRow {
                            kind: context_menu::Kind::Choices as i32,
                            title: g.title.as_str().into(),
                            icon: g.icon.into(),
                            shortcut: Default::default(),
                            id: Default::default(),
                            enabled: !members.is_empty(),
                            checkable: false,
                            checked: false,
                            reason: Default::default(),
                        });
                        inner.push(members.iter().map(choice_row).collect());
                    }
                }
            }
            subs.push(sub);
            nested.push(inner);
            MenuRow {
                kind: i.kind as i32,
                shortcut: if i.kind == context_menu::Kind::Command {
                    label(&i.id).into()
                } else {
                    Default::default()
                },
                title: i.title.into(),
                // A checkable row shows a switch, so it keeps its own icon.
                icon: if i.checkable { i.symbol } else { i.icon }.into(),
                id: i.id.into(),
                enabled: i.enabled,
                checkable: i.checkable,
                checked: i.checked,
                reason: i.reason.into(),
            }
        })
        .collect();
    (rows, subs, nested)
}

pub(crate) fn context_row(i: context_menu::Item) -> ContextItem {
    let choices: Vec<ContextChoice> = i
        .choices
        .into_iter()
        .map(|(title, id, checked)| {
            let icon = CommandId::parse(&id)
                .ok()
                .and_then(|cid| rbs_ui::command::choice_icon(&cid, checked))
                .unwrap_or("");
            ContextChoice {
                title: title.into(),
                id: id.into(),
                checked,
                icon: icons::menu_image(icon),
            }
        })
        .collect();
    ContextItem {
        kind: i.kind as i32,
        title: i.title.into(),
        icon: icons::menu_image(i.icon),
        id: i.id.into(),
        enabled: i.enabled,
        checkable: i.checkable,
        checked: i.checked,
        choices: ModelRc::new(VecModel::from(choices)),
    }
}

/// The menu bar's rows of one choice list.
pub(crate) fn menu_choices(list: &[(String, String, bool)]) -> ModelRc<MenuChoice> {
    let items: Vec<MenuChoice> = list
        .iter()
        .map(|(title, id, checked)| {
            let icon = CommandId::parse(id)
                .ok()
                .and_then(|cid| rbs_ui::command::choice_icon(&cid, *checked))
                .unwrap_or("");
            MenuChoice {
                title: title.as_str().into(),
                id: id.as_str().into(),
                checked: *checked,
                icon: icons::menu_image(icon),
            }
        })
        .collect();
    ModelRc::from(Rc::new(VecModel::from(items)))
}

/// The menu bar's choice lists, one per picker.
pub(crate) fn menu_lists(lists: &[Vec<(String, String, bool)>]) -> Vec<ModelRc<MenuChoice>> {
    lists.iter().map(|list| menu_choices(list)).collect()
}

/// The menu bar's groups inside pickers (`menu_bar::Values::groups`), one list per picker.
pub(crate) fn menu_groups(groups: &[Vec<menu_bar::GroupValues>]) -> Vec<ModelRc<MenuGroup>> {
    groups
        .iter()
        .map(|gs| {
            let items: Vec<MenuGroup> = gs
                .iter()
                .map(|(title, icon, list)| MenuGroup {
                    title: title.as_str().into(),
                    icon: icons::menu_image(icon),
                    choices: menu_choices(list),
                })
                .collect();
            ModelRc::from(Rc::new(VecModel::from(items)))
        })
        .collect()
}
