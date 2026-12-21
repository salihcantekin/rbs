//! Context menus (ADR-0050 decision 4): where they open and what each holds.

use super::*;

/// Where a context menu opens (ADR-0050 decision 4; spec "Context menus"). Each has
/// its layout in [`CONTEXT_LAYOUT`]; what was right-clicked comes as a target.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Context {
    /// A row of the Scenes panel (target `scene`).
    Scene,
    /// The Scenes panel outside its rows.
    Scenes,
    /// A row of the Sources panel or a source's picture in Preview (target `source`
    /// and `item`, the source's item in the scene).
    Source,
    /// The Sources panel outside its rows.
    Sources,
    /// A group's row in the Sources panel (target `group`, ADR-0182): its commands act
    /// on every member.
    Group,
    /// The editable picture panel (Program, or in studio mode Preview) outside any
    /// source's picture (target `id`, the panel).
    Preview,
    /// A source's strip or row in the Mixer, or its "more" button (target `source`).
    MixerSource,
    /// The headphones button's menu on a Mixer strip (target `source`): monitor
    /// modes and solo.
    MixerMonitor,
    /// The Mixer outside its strips and rows.
    Mixer,
    /// The Master strip or row in the Mixer, or its "more" button (no target;
    /// ADR-0092 decision 3).
    MixerMaster,
    /// A track's strip or row in the Mixer, or its "more" button (target `track`, its
    /// place in the Tracks group; ADR-0170 decision 9).
    MixerTrack,
    /// The "This scene" group's header in the Mixer, or its "more" button (target
    /// `scene`, the program scene; ADR-0091 decision 5).
    MixerScene,
    /// A panel's tab or header menu (target `id`, the panel).
    Panel,
    /// The toolbar's Workspace item (no target).
    Workspace,
    /// The status bar's Output profile picker (no target).
    Profiles,
    /// The status bar's Scene collection picker (no target).
    Collections,
    /// The Add filter button of a source's Properties (target `source`).
    AddFilter,
    /// The Add source button's menu: the source types (no target).
    AddSource,
    /// The ▾ beside the frame's Go live and Record while a vertical canvas exists:
    /// its outputs (no target, ADR-0093 decision 6).
    VerticalOutputs,
    /// A projector window (target `canvas`, ADR-0125 decision 6).
    Projector,
    /// A rule's row in the Automation panel, or its "more" button (target `id`, the
    /// rule; ADR-0200 phase 2).
    AutomationRule,
}

impl Context {
    /// Every context.
    pub const ALL: [Context; 21] = [
        Context::Scene,
        Context::Scenes,
        Context::Source,
        Context::Sources,
        Context::Group,
        Context::Preview,
        Context::MixerSource,
        Context::MixerMonitor,
        Context::Mixer,
        Context::MixerMaster,
        Context::MixerTrack,
        Context::MixerScene,
        Context::Panel,
        Context::Workspace,
        Context::Profiles,
        Context::Collections,
        Context::AddFilter,
        Context::AddSource,
        Context::VerticalOutputs,
        Context::Projector,
        Context::AutomationRule,
    ];

    /// Its name, as the shell's menus ask for it.
    pub fn name(self) -> &'static str {
        match self {
            Context::Scene => "scene",
            Context::Scenes => "scenes",
            Context::Source => "source",
            Context::Sources => "sources",
            Context::Group => "group",
            Context::Preview => "preview",
            Context::MixerSource => "mixer-source",
            Context::MixerMonitor => "mixer-monitor",
            Context::Mixer => "mixer",
            Context::MixerMaster => "mixer-master",
            Context::MixerTrack => "mixer-track",
            Context::MixerScene => "mixer-scene",
            Context::Panel => "panel",
            Context::Workspace => "workspace",
            Context::Profiles => "profiles",
            Context::Collections => "collections",
            Context::AddFilter => "add-filter",
            Context::AddSource => "add-source",
            Context::VerticalOutputs => "vertical-outputs",
            Context::Projector => "projector",
            Context::AutomationRule => "automation-rule",
        }
    }

    /// The context named `name`.
    pub fn parse(name: &str) -> Option<Context> {
        Context::ALL.into_iter().find(|c| c.name() == name)
    }
}

/// The vertical canvas's picture panel (ADR-0093 decision 7).
pub const VERTICAL_PANEL: &str = "rbs.program?canvas=vertical";

/// What the vertical picture's panel menu and a right-click on it outside any source
/// add first (protocol 1.44): Auto layout and the size presets.
/// The Preview panel's own entries after its panel commands: view, then the projector.
const PREVIEW_MENU: &[&str] = &[
    "|",
    "ui.preview.zoom",
    "ui.preview.guide",
    "ui.projector.open?canvas=main",
];

const VERTICAL_EXTRAS: &[&str] = &[
    "canvas.auto_layout",
    "{Size:canvas-vertical",
    "canvas.vertical_size?height=1920&width=1080",
    "canvas.vertical_size?height=1280&width=720",
    "canvas.vertical_size?height=2560&width=1440",
    "}",
    "|",
];

/// Most items a context menu holds, separators and submenus included (the shell
/// declares this many slots).
pub const MAX_CONTEXT_ITEMS: usize = 16;

/// What each context menu holds, in order: command ids and `|` separators. Every
/// parameter an entry declares, the id leaves unset and the target names is filled
/// from the target (`scene.remove` in a Scene row's menu gets the row's `scene`); an
/// item whose required parameters stay unset is left out.
pub const CONTEXT_LAYOUT: &[(Context, &[&str])] = &[
    (
        Context::Scene,
        &[
            "scene.select",
            "scene.rename",
            "scene.duplicate",
            "scene.duplicate?sources=copied",
            "scene.active.toggle",
            "scene.audio.own_levels.toggle",
            "ui.scene.transition",
            "|",
            "scene.move?direction=up",
            "scene.move?direction=down",
            "|",
            "scene.add",
            "|",
            "scene.remove",
        ],
    ),
    (
        Context::Scenes,
        &[
            "scene.add",
            "|",
            "ui.scenes.view",
            "ui.scenes.tile_size",
            "ui.scenes.double_click_air",
        ],
    ),
    // The filter types that fit the source, as items of the menu itself.
    (Context::AddFilter, &["*filter.add"]),
    // The source types (and "Existing source" when other scenes have sources), as
    // items of the menu; a type opens the device picker.
    (Context::AddSource, &["*source.add"]),
    (
        Context::Source,
        &[
            "{Transform:fit",
            "item.flip?axis=horizontal",
            "item.flip?axis=vertical",
            "item.rotate",
            "item.fit",
            "item.align",
            "item.reset_transform",
            "}",
            "|",
            "{Arrange:chevron-up",
            "item.move?direction=front",
            "item.move?direction=up",
            "item.move?direction=down",
            "item.move?direction=back",
            "|",
            "item.group",
            "item.ungroup",
            "item.align_items",
            "item.distribute",
            "}",
            "|",
            "source.active.toggle",
            "item.visible.toggle",
            "item.locked.toggle",
            "source.muted.toggle",
            "|",
            "{Source:gear",
            "source.rename",
            "source.duplicate",
            "source.settings",
            "ui.properties.show?tab=filters",
            "source.reload",
            "ui.properties.show?tab=source",
            "}",
            "{Attributes:copy",
            "source.copy_attributes",
            "ui.source.paste_attributes",
            "ui.source.reset",
            "}",
            "|",
            "item.remove",
            "source.delete",
        ],
    ),
    (Context::Sources, &["source.add"]),
    (
        Context::Group,
        &[
            "ui.group.visible.toggle",
            "ui.group.locked.toggle",
            "|",
            "ui.group.rename",
            "item.ungroup",
            "|",
            "ui.group.remove",
        ],
    ),
    // The shared size first (never enabled: it informs), then the sizes as items of
    // the menu itself (ADR-0125 decision 6).
    (
        Context::Projector,
        &[
            "ui.projector.shared",
            "|",
            "ui.projector.size",
            "|",
            "ui.projector.close",
        ],
    ),
    // A rule's row (ADR-0200 phase 2). Edit opens from a double-click and the row's
    // Edit rule button.
    (
        Context::AutomationRule,
        &[
            "automation.run",
            "ui.automation.edit",
            "ui.automation.duplicate",
            "automation.enabled.toggle",
            "|",
            "automation.remove",
        ],
    ),
    (
        Context::VerticalOutputs,
        &[
            "output.with_vertical?kind=record",
            "output.with_vertical?kind=stream",
            "|",
            "record.main.toggle",
            "record.vertical.toggle",
            "stream.main.toggle",
            "stream.vertical.toggle",
            "|",
            "ui.settings.open?section=stream",
        ],
    ),
    (
        Context::Preview,
        &[
            "source.add",
            "|",
            "canvas.studio_mode.toggle",
            "ui.panel.maximize",
        ],
    ),
    (
        Context::MixerSource,
        &[
            "ui.mixer.orientation",
            "|",
            "source.muted.toggle",
            "scene.audio.reset_source",
            "source.mixer_hidden.toggle",
            "source.monitor",
            "source.monitor_solo.toggle",
            "source.sends",
            "ui.mixer.send_levels",
            "|",
            "source.rename",
            "ui.properties.show?tab=audio",
        ],
    ),
    (
        Context::MixerScene,
        &["scene.audio.own_levels.toggle", "|", "ui.mixer.orientation"],
    ),
    (
        Context::MixerMonitor,
        &["*source.monitor", "|", "source.monitor_solo.toggle"],
    ),
    (
        Context::Mixer,
        &[
            "ui.mixer.orientation",
            "|",
            "mixer.hide_all",
            "mixer.hide_muted",
            "mixer.unhide_all",
            "|",
            "loudness.shown.toggle",
            "mixer.track.add",
        ],
    ),
    (
        Context::MixerMaster,
        &[
            "loudness.shown.toggle",
            "loudness.reset",
            "ui.settings.open?setting=settings.audio.loudness",
            "|",
            "ui.mixer.bus_filters",
            "mixer.track.add",
            "|",
            "ui.mixer.orientation",
        ],
    ),
    (
        Context::MixerTrack,
        &[
            "mixer.track.rename",
            "ui.mixer.bus_filters",
            "mixer.track.remove",
            "|",
            "mixer.track.add",
            "|",
            "ui.mixer.orientation",
        ],
    ),
    (
        Context::Panel,
        &[
            "ui.panel.collapse",
            "ui.panel.maximize",
            "ui.panel.move",
            "ui.panel.float",
            "ui.panel.auto_hide",
            "ui.panel.full_height",
            "|",
            "ui.panel.close",
        ],
    ),
    (
        Context::Workspace,
        &[
            "ui.workspace.select",
            "|",
            "ui.workspace.save",
            "ui.workspace.save_as",
            "ui.workspace.reset",
            "|",
            "ui.layout.lock",
            "ui.layout.undo",
            "ui.layout.redo",
        ],
    ),
    (
        Context::Profiles,
        &[
            "profile.select",
            "|",
            "ui.profile.new",
            "ui.profile.duplicate",
            "ui.profile.rename",
            "|",
            "ui.profile.import",
            "ui.profile.export",
            "|",
            "ui.profile.delete",
        ],
    ),
    (
        Context::Collections,
        &[
            "collection.select",
            "|",
            "ui.collection.new",
            "ui.collection.duplicate",
            "ui.collection.rename",
            "|",
            "ui.collection.import",
            "ui.collection.import_obs",
            "ui.collection.add_samples",
            "ui.collection.export",
            "|",
            "ui.collection.delete",
        ],
    ),
];

/// The first entries of a browser panel's menu (ADR-0278 decision 4).
const BROWSER_PANEL_EXTRAS: &[&str] = &[
    "ui.browser_panel.reload",
    "ui.browser_panel.edit",
    "ui.browser_panel.forget_sign_in",
    "ui.browser_panel.remove",
    "|",
];

/// Collects the ordered command/group/separator tokens for `context` and `target`.
fn collect_context_ids(
    context: Context,
    layout: &'static [&'static str],
    target: &[(String, String)],
) -> Vec<&'static str> {
    // The Mixer's "..." is the panel menu (context `panel`, target `id=rbs.mixer`).
    // The layout picker is a submenu there, as it is on a right-click and on a
    // strip's "..." (ADR-0083). The same command, not a second one.
    let mut ids: Vec<&'static str> = Vec::with_capacity(layout.len() + VERTICAL_EXTRAS.len());
    if context == Context::Panel && target.iter().any(|(k, v)| k == "id" && v == "rbs.mixer") {
        ids.push("ui.mixer.orientation");
        ids.push("|");
    }
    // The Scenes panel's "..." holds its view options too (ADR-0251 decision 1).
    if context == Context::Panel && target.iter().any(|(k, v)| k == "id" && v == "rbs.scenes") {
        ids.extend_from_slice(&[
            "ui.scenes.view",
            "ui.scenes.tile_size",
            "ui.scenes.double_click_air",
            "|",
        ]);
    }
    // A browser panel's own entries (ADR-0278 decision 4).
    if context == Context::Panel
        && target
            .iter()
            .any(|(k, v)| k == "id" && v.starts_with("rbs.browser?"))
    {
        ids.extend_from_slice(BROWSER_PANEL_EXTRAS);
    }
    if matches!(context, Context::Panel | Context::Preview)
        && target.iter().any(|(k, v)| k == "id" && v == VERTICAL_PANEL)
    {
        ids.extend_from_slice(VERTICAL_EXTRAS);
    }
    ids.extend_from_slice(layout);
    // A canvas's picture opens that canvas's projector (ADR-0125 decision 9).
    if context == Context::Preview {
        match target
            .iter()
            .find(|(k, _)| k == "id")
            .map(|(_, v)| v.as_str())
        {
            // Outside studio mode the Preview panel shows the program.
            Some("rbs.program" | "rbs.preview") => {
                ids.extend_from_slice(PREVIEW_MENU);
            }
            Some(VERTICAL_PANEL) => {
                ids.extend_from_slice(&["|", "ui.projector.open?canvas=vertical"]);
            }
            _ => {}
        }
    }
    // A source right-clicked on a picture (`picture=main|vertical`) offers that
    // canvas's projector too: sources often cover the whole picture.
    if context == Context::Source {
        match target
            .iter()
            .find(|(k, _)| k == "picture")
            .map(|(_, v)| v.as_str())
        {
            Some("main") => ids.extend_from_slice(&["|", "ui.projector.open?canvas=main"]),
            Some("vertical") => {
                ids.extend_from_slice(&["|", "ui.projector.open?canvas=vertical"]);
            }
            _ => {}
        }
    }
    // Its Close reads "Hide vertical preview"; removing the output is said apart.
    if context == Context::Panel && target.iter().any(|(k, v)| k == "id" && v == VERTICAL_PANEL) {
        ids.push("canvas.remove_vertical");
    }
    ids
}

/// The label context of a submenu group's title (`{Title:icon`) or a menu heading
/// (`#Title`) in the layouts (ADR-0273 decision 7): `menu.group.<title in lower case,
/// spaces as dashes>`.
#[must_use]
pub fn group_context(english: &str) -> String {
    let slug: String = english
        .chars()
        .map(|c| {
            if c == ' ' {
                '-'
            } else {
                c.to_ascii_lowercase()
            }
        })
        .collect();
    format!("menu.group.{slug}")
}

/// A layout's group title or heading as the window shows it.
#[must_use]
pub fn group_title(english: &str) -> String {
    crate::text::label(&group_context(english), english)
}

/// Every group title and heading the layouts hold, English, each once: what the
/// translation template lists under [`group_context`].
#[must_use]
pub fn group_titles() -> Vec<&'static str> {
    let lists = CONTEXT_LAYOUT
        .iter()
        .map(|(_, l)| *l)
        .chain(super::MENU_LAYOUT.iter().map(|(_, l)| *l))
        .chain([PREVIEW_MENU, VERTICAL_EXTRAS]);
    let mut out: Vec<&'static str> = Vec::new();
    for text in lists.flatten() {
        let head = text.strip_prefix('{').or_else(|| text.strip_prefix('#'));
        if let Some(head) = head {
            let title = head.split_once(':').map_or(head, |(t, _)| t);
            if !out.contains(&title) {
                out.push(title);
            }
        }
    }
    out
}

/// An in-progress `{Title:icon ... }` submenu group while building a context menu.
struct ContextGroup {
    title: String,
    icon: Option<&'static str>,
    choices: Vec<(String, CommandId, bool)>,
    disabled: Option<Disabled>,
}

impl ContextGroup {
    fn open(head: &'static str) -> Self {
        let (title, icon) = match head.split_once(':') {
            Some((t, i)) => (t, Some(i)),
            None => (head, None),
        };
        Self {
            title: group_title(title),
            icon,
            choices: Vec::new(),
            disabled: None,
        }
    }

    fn push(&mut self, made: MenuItem) {
        match made {
            MenuItem::Command {
                title,
                disabled: None,
                checked,
                id,
                ..
            } => self.choices.push((title, id, checked.unwrap_or(false))),
            MenuItem::Command {
                disabled: Some(reason),
                ..
            }
            | MenuItem::Choices {
                disabled: Some(reason),
                ..
            } => {
                self.disabled.get_or_insert(reason);
            }
            MenuItem::Choices {
                disabled: None,
                choices,
                ..
            } => self.choices.extend(choices),
            MenuItem::Separator => {}
        }
    }

    fn finish(self) -> Option<MenuItem> {
        if self.choices.is_empty() && self.disabled.is_none() {
            return None;
        }
        Some(MenuItem::Choices {
            title: self.title,
            icon: self.icon,
            // Runnable entries keep the submenu open; only an empty group
            // stays greyed out (locked transform, no picture, …).
            disabled: if self.choices.is_empty() {
                self.disabled
                    .or_else(|| Some(show_entry(&t::command_nothing_to_do).into()))
            } else {
                None
            },
            choices: self.choices,
            // A `{Group}`'s submenu lists its pickers' choices flat.
            groups: Vec::new(),
        })
    }
}

/// The items of `context`'s menu for `target` (`(parameter, value)` pairs naming what
/// was right-clicked), from [`CONTEXT_LAYOUT`] and the shell's state. Commands that do
/// not apply ([`CommandState::applies`]) are left out, and so are separators that
/// would lead, end or follow another separator. A picker whose choice the target
/// fills is one item that runs that choice.
pub fn context_menu(
    context: Context,
    target: &[(String, String)],
    state: &dyn CommandState,
) -> Vec<MenuItem> {
    let Some((_, layout)) = CONTEXT_LAYOUT.iter().find(|(c, _)| *c == context) else {
        return Vec::new();
    };
    let ids = collect_context_ids(context, layout, target);
    let mut items: Vec<MenuItem> = Vec::new();
    // A group (`{Title:icon` ... `}`) is one submenu of every command and choice
    // inside it, so a family of commands takes one row of the menu.
    let mut group: Option<ContextGroup> = None;
    for text in &ids {
        if let Some(head) = text.strip_prefix('{') {
            group = Some(ContextGroup::open(head));
            continue;
        }
        if *text == "}" {
            if let Some(item) = group.take().and_then(ContextGroup::finish) {
                items.push(item);
            }
            continue;
        }
        if *text == "|" {
            if items.last().is_some_and(|i| *i != MenuItem::Separator) {
                items.push(MenuItem::Separator);
            }
            continue;
        }
        // `*id` lists a picker's choices as items of the menu itself, not a submenu.
        let (inline, text) = match text.strip_prefix('*') {
            Some(rest) => (true, rest),
            None => (false, *text),
        };
        let Ok(id) = CommandId::parse(text) else {
            continue;
        };
        let Some(e) = entry(id.base()) else {
            continue;
        };
        let mut params: Vec<(&str, &str)> = id
            .params()
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        for (k, v) in target {
            if id.param(k).is_none() && e.params.iter().any(|p| p.name == k) {
                params.push((k.as_str(), v.as_str()));
            }
        }
        // A required parameter the target does not fill leaves the item out.
        let Ok(id) = CommandId::with_params(e.id, &params) else {
            continue;
        };
        if !matches!(id.resolve(), Ok(Some(_))) || !state.applies(&id) {
            continue;
        }
        if inline {
            // A picker that cannot run shows as one disabled item with its reason.
            if let Err(reason) = state.enabled(&id) {
                items.push(MenuItem::Command {
                    id,
                    title: e.title_text(),
                    shortcut: e.shortcut,
                    disabled: Some(reason),
                    checked: None,
                    icon: e.icon,
                });
                continue;
            }
            if let MenuItem::Choices {
                mut choices,
                groups,
                ..
            } = item(id.clone(), e, state)
            {
                // A group of choices is one submenu of this menu, where its first
                // choice would be (Add source › Network).
                let rows: Vec<(usize, Option<usize>)> = choice_rows(choices.len(), &groups)
                    .into_iter()
                    .map(|r| match r {
                        ChoiceRow::Choice(i) => (i, None),
                        ChoiceRow::Group(g) => (g.at, Some(g.len)),
                    })
                    .collect();
                let mut taken: Vec<Option<(String, CommandId, bool)>> =
                    choices.drain(..).map(Some).collect();
                for (at, len) in rows {
                    if items.len() >= MAX_CONTEXT_ITEMS {
                        break;
                    }
                    if let Some(len) = len {
                        let Some(g) = groups.iter().find(|g| g.at == at) else {
                            continue;
                        };
                        items.push(MenuItem::Choices {
                            title: g.title.clone(),
                            icon: Some(g.icon),
                            disabled: None,
                            choices: taken[at..at + len]
                                .iter_mut()
                                .filter_map(Option::take)
                                .collect(),
                            groups: Vec::new(),
                        });
                        continue;
                    }
                    let Some((title, run, current)) = taken[at].take() else {
                        continue;
                    };
                    items.push(MenuItem::Command {
                        icon: choice_icon(&run, current),
                        id: run,
                        title,
                        shortcut: None,
                        disabled: None,
                        checked: current.then_some(true),
                    });
                }
            }
            continue;
        }
        let made = item(id, e, state);
        if let Some(g) = group.as_mut() {
            g.push(made);
            continue;
        }
        items.push(made);
        if items.len() >= MAX_CONTEXT_ITEMS {
            break;
        }
    }
    while items.last() == Some(&MenuItem::Separator) {
        items.pop();
    }
    items
}
