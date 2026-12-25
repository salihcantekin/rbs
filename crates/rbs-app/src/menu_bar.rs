//! The menu bar, built from the command registry (ADR-0050, U20).
//!
//! Slint needs a window's `MenuBar` written out in the window itself, so the menus'
//! shape (which menus, items, separators and choice submenus, in order) is generated
//! from [`rbs_ui::command::MENU_LAYOUT`] by `slint_text` (tests only) and kept in
//! `ui/main_window.slint` and `ui/settings_window.slint` between marker lines; a test fails when that copy is out of date (run it with
//! `RBS_UPDATE_MENU_BAR=1` to rewrite it). What changes at run time (titles, enabled
//! and checked states, a picker's choices) comes from [`Values`], indexed in the same
//! order, through the `Menus` global.

use rbs_api::types::OutputKind;
use rbs_scene::model::SourceMonitor;
use rbs_ui::command::{CommandId, CommandState, Disabled, Kind, MenuItem, menus};
use rbs_ui::layout::RailAt;
use rbs_ui::panel::PanelId;
use rbs_ui::projector::{ProjectorCanvas, ProjectorSize};
use rbs_ui::workspace::{MixerOrientation, Side, Workspace};

use crate::studio_host::{OutputCanvas, TransformOp};
use crate::studio_ui::filters::{bus_filter_types, filter_types_for};
use crate::studio_ui::multi_select::ArrangeOp;
use crate::studio_ui::{SourceFacts, StudioUi, rec_state, st_state};
use crate::title_bar::WindowCommand;
pub(crate) mod api;
mod dispatch;
mod enabled;
mod entries;
mod text;
use entries::entry_op;
pub use entries::{EntryKind, EntryOp};
use text::{Message, m, show, show_entry, txt};

/// The run-time values of the menu bar, in the generated items' order: one entry
/// per command or choice submenu in `titles`, `enabled` and `checked`, one list per
/// choice submenu in `choices` (`(title, id to run, current)`). `icons` names each
/// item's icon from the set, or is empty while a checkmark takes its place. A picker
/// of `GROUPED_PICKERS` with groups lists in `choices` only the choices before them,
/// its groups in `groups` (each a submenu) and the rest in `after`; both are empty
/// for every other picker.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Values {
    pub titles: Vec<String>,
    pub icons: Vec<&'static str>,
    pub enabled: Vec<bool>,
    pub checked: Vec<bool>,
    pub choices: Vec<Vec<(String, String, bool)>>,
    pub groups: Vec<Vec<GroupValues>>,
    pub after: Vec<Vec<(String, String, bool)>>,
    /// Each choice submenu's choices after its divider (`browser_panel_menu::is_tail`),
    /// in the same order as `choices`.
    pub tails: Vec<Vec<(String, String, bool)>>,
}

/// One choice of a picker: title, command id and whether it is checked.
pub type ChoiceValues = (String, String, bool);

/// A submenu inside a picker's submenu: title, icon and choices.
pub type GroupValues = (String, &'static str, Vec<ChoiceValues>);

/// `choices` split as [`Values`] holds them: before the groups, the groups, after.
fn split_groups(
    nest: bool,
    choices: Vec<(String, CommandId, bool)>,
    groups: &[rbs_ui::command::ChoiceGroup],
) -> (Vec<ChoiceValues>, Vec<GroupValues>, Vec<ChoiceValues>) {
    let flat = |c: (String, CommandId, bool)| (c.0, c.1.to_string(), c.2);
    let Some(first) = groups.iter().map(|g| g.at).min().filter(|_| nest) else {
        return (
            choices.into_iter().map(flat).collect(),
            Vec::new(),
            Vec::new(),
        );
    };
    let (mut before, mut nested, mut after) = (Vec::new(), Vec::new(), Vec::new());
    let mut taken: Vec<Option<(String, CommandId, bool)>> = choices.into_iter().map(Some).collect();
    for row in rbs_ui::command::choice_rows(taken.len(), groups) {
        match row {
            rbs_ui::command::ChoiceRow::Group(g) => nested.push((
                g.title.clone(),
                g.icon,
                taken[g.at..g.at + g.len]
                    .iter_mut()
                    .filter_map(Option::take)
                    .map(flat)
                    .collect(),
            )),
            rbs_ui::command::ChoiceRow::Choice(i) => {
                if let Some(c) = taken[i].take() {
                    // Every group shows where the first one is (a fixed shape).
                    if i < first {
                        before.push(flat(c))
                    } else {
                        after.push(flat(c))
                    }
                }
            }
        }
    }
    (before, nested, after)
}

/// The values for the shell's state.
pub fn values(state: &dyn CommandState) -> Values {
    let mut v = Values::default();
    for (_, items) in menus(state) {
        for item in items {
            match item {
                MenuItem::Command {
                    title,
                    disabled,
                    checked,
                    icon,
                    ..
                } => {
                    v.titles.push(title);
                    v.icons.push(item_icon(icon, checked));
                    v.enabled.push(disabled.is_none());
                    v.checked.push(checked.unwrap_or(false));
                }
                MenuItem::Choices {
                    title,
                    icon,
                    disabled,
                    choices,
                    groups,
                } => {
                    v.titles.push(title);
                    v.icons.push(item_icon(icon, None));
                    v.enabled.push(disabled.is_none() && !choices.is_empty());
                    v.checked.push(false);
                    let (tail, choices): (Vec<_>, Vec<_>) = choices
                        .into_iter()
                        .partition(|(_, id, _)| browser_panel_menu::is_tail(id));
                    v.tails.push(
                        tail.into_iter()
                            .map(|(t, id, on)| (t, id.to_string(), on))
                            .collect(),
                    );
                    let nest = choices
                        .first()
                        .is_some_and(|c| rbs_ui::command::GROUPED_PICKERS.contains(&c.1.base()));
                    let (before, nested, after) = split_groups(nest, choices, &groups);
                    v.choices.push(before);
                    v.groups.push(nested);
                    v.after.push(after);
                }
                MenuItem::Separator => {}
            }
        }
    }
    v
}

/// The icon a menu item shows: its own, or none while it is checked, since menus draw
/// the checkmark in the icon's place (spec, "Icons").
pub fn item_icon(icon: Option<&'static str>, checked: Option<bool>) -> &'static str {
    if checked == Some(true) {
        ""
    } else {
        icon.unwrap_or("")
    }
}

#[cfg(test)]
/// A state with nothing in it: [`menus`] then gives the shape alone.
struct Shape;

#[cfg(test)]
impl CommandState for Shape {
    fn enabled(&self, _: &CommandId) -> Result<(), Disabled> {
        Ok(())
    }
    fn checked(&self, _: &CommandId) -> bool {
        false
    }
    fn choices(&self, id: &CommandId) -> Vec<(String, String, bool)> {
        // The shape knows which submenus have a divider and a tail.
        browser_panel_menu::shape_choices(id)
    }
}

#[cfg(test)]
mod generate;
#[cfg(test)]
pub use generate::{BEGIN, END, quoted, refreshed, slint_text};

/// The shell's state as the registry asks for it.
pub struct Shown<'a> {
    pub workspace: &'a Workspace,
    /// Workspace names, with whether each is built in.
    pub workspaces: &'a [(String, bool)],
    pub studio: &'a StudioUi,
    /// The panels the Window menu lists: `(title, id, open)`.
    pub panels: Vec<(String, String, bool)>,
    /// View › Theme: `(name, id, current)`, at most ten.
    pub themes: Vec<(String, String, bool)>,
    /// View › Settings shown (ADR-0113).
    pub experience: crate::background::Experience,
    /// View › Spacing: the density in use (ADR-0113 decision 2).
    pub density: rbs_ui::tokens::Density,
    /// The maximized panel (ADR-0049 decision 2).
    pub maximized: Option<&'a PanelId>,
    /// The virtual camera, for `vcam.toggle`.
    pub camera: CameraShown,
    /// The replay buffer, for `replay.toggle` and `replay.save`.
    pub replay: ReplayShown,
    /// The layout history has a step to undo.
    pub can_undo: bool,
    /// The layout history has a step to redo.
    pub can_redo: bool,
    /// The open projector windows (ADR-0125).
    pub projectors: Vec<crate::projector::Shown>,
    /// The connected displays by name, for a projector's Full screen.
    pub displays: Vec<String>,
}

/// The virtual camera as `vcam.toggle` sees it (ADR-0066 decision 12).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CameraShown {
    /// This platform has a virtual camera.
    pub available: bool,
    /// It is added, nothing else is being done to it, and it does not start now.
    pub ready: bool,
    /// RBS sends to it.
    pub sending: bool,
}

/// The replay buffer as `replay.toggle` and `replay.save` see it (ADR-0088).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ReplayShown {
    /// The buffer keeps the past now.
    pub armed: bool,
    /// A clip can be saved now.
    pub can_save: bool,
}

/// What the Add source picker lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddWhat {
    /// What a source kind can capture (its code in `SourceKind::ALL`).
    Kind(i32),
    /// The sources other scenes have (UI only, not an engine kind).
    Existing,
}

/// The `kind` choice that lists the sources of other scenes (UI only: the control
/// API's `source.add` has no such kind).
const EXISTING: &str = "existing";

fn rail_at(id: &CommandId) -> Option<RailAt> {
    match id.param("at")? {
        "between" => Some(RailAt::Between),
        "below" => Some(RailAt::Below),
        _ => None,
    }
}

fn side(id: &CommandId) -> Option<Side> {
    match id.param("area")? {
        "left" => Some(Side::Left),
        "right" => Some(Side::Right),
        "bottom" => Some(Side::Bottom),
        _ => None,
    }
}

impl Shown<'_> {
    fn areas(&self) -> impl Iterator<Item = (Side, bool, bool)> + '_ {
        let main = self.workspace.main_layout();
        Side::ALL.into_iter().map(move |s| {
            main.map_or((s, false, false), |m| {
                let a = m.area(s);
                (s, a.layout.is_some(), a.visible)
            })
        })
    }

    /// The source an id names (`source` or `item`), or the selected one.
    fn source(&self, id: &CommandId) -> Result<SourceFacts, Disabled> {
        self.studio
            .source_facts(id.param("source"), id.param("item"))
            .ok_or_else(|| match (id.param("source"), id.param("item")) {
                (None, None) => txt(&m::menu_no_source_is_selected),
                _ => txt(&m::menu_the_source_is_not_in_this),
            })
    }

    /// The scene an id names, or the one being worked on.
    fn scene(&self, id: &CommandId) -> Result<i32, Disabled> {
        self.studio
            .scene_target(id.param("scene"))
            .ok_or_else(|| txt(&m::menu_the_scene_is_gone))
    }

    fn running(&self) -> Result<(), Disabled> {
        match self.studio.state {
            1 => Ok(()),
            0 => Err(txt(&m::menu_the_studio_is_starting)),
            _ => Err(txt(&m::menu_the_studio_stopped)),
        }
    }

    /// The vertical canvas's picture panel is open (in any window).
    fn vertical_panel_open(&self) -> bool {
        PanelId::parse(crate::studio_ui::VERTICAL_PANEL).is_ok_and(|p| self.workspace.is_open(&p))
    }

    /// Whether an item edit with `canvas=vertical` can run: the vertical canvas exists
    /// and shows the scene being edited (not in studio mode, ADR-0093 decision 7).
    fn vertical_edited(&self) -> Result<(), Disabled> {
        self.has_vertical()?;
        if self.studio.studio_mode {
            return Err(txt(&m::menu_in_studio_mode_the_vertical_canvas));
        }
        Ok(())
    }

    /// The canvas a projector command names.
    fn projector_canvas(id: &CommandId) -> Option<ProjectorCanvas> {
        crate::projector::parse_param(id.param("canvas")?)
    }

    /// The projector of `id`'s canvas is in the workspace (open, or waiting for its
    /// canvas).
    fn projector_kept(&self, id: &CommandId) -> bool {
        Self::projector_canvas(id).is_some_and(|c| {
            self.workspace
                .projectors()
                .iter()
                .any(|(_, p)| p.canvas == c)
        })
    }

    /// The window of the projector `id` names, while open.
    fn projector_window(&self, id: &CommandId) -> Result<&crate::projector::Shown, Disabled> {
        let canvas =
            Self::projector_canvas(id).ok_or_else(|| txt::<Disabled>(&m::menu_name_a_canvas))?;
        self.projectors
            .iter()
            .find(|p| p.canvas == canvas)
            .ok_or_else(|| txt(&m::menu_the_projector_is_not_open))
    }

    fn has_vertical(&self) -> Result<(), Disabled> {
        match self.studio.vertical {
            Some(_) => Ok(()),
            None => Err(txt(&m::menu_add_a_vertical_output_first)),
        }
    }
}

/// What a panel's menu needs to know about the tab stack that holds it.
struct PanelCaps {
    floating: bool,
    collapsed: bool,
    can_collapse: bool,
    can_hide: bool,
    stacks: usize,
}

impl Shown<'_> {
    /// The panel's stack as the window view draws it, so the menu offers what the
    /// stack's header does (the same rules, ADR-0049 and ADR-0064).
    fn panel_caps(&self, id: &CommandId) -> Option<PanelCaps> {
        use slint::Model;
        let panel = panel_of(id)?;
        let (w, ..) = self.workspace.find(&panel)?;
        let win = self.workspace.windows.get(w)?;
        // Any area large enough to lay the window out: only the stack's flags are read.
        let area = rbs_ui::layout::Rect {
            x: 0.0,
            y: 0.0,
            w: 1920.0,
            h: 1080.0,
        };
        let (stacks, ..) =
            crate::view::window_view(w, win, area, self.maximized, self.studio.studio_mode);
        let stack = stacks
            .iter()
            .find(|s| s.tabs.iter().any(|t| t.id.as_str() == panel.as_str()))?;
        Some(PanelCaps {
            floating: !win.is_main(),
            collapsed: stack.collapsed,
            can_collapse: stack.can_collapse,
            can_hide: stack.can_hide,
            stacks: win.stack_count(),
        })
    }
}

mod arrange;
mod automation_menu;
mod browser_panel_menu;
mod density;
mod direct;
mod group_menu;
mod panel_ops;
mod registry;
mod scenes_view;
mod settings_open;
mod track_menu;
mod view_menu;
pub use browser_panel_menu::BrowserPanelOp;
pub(crate) use browser_panel_menu::is_tail;
pub use density::{density_from_id, density_id};
use direct::direct_choices;
pub use group_menu::GroupOp;
use registry::panel_of;
use settings_open::open_settings;
pub use settings_open::{SettingsTarget, settings_section};
pub use track_menu::TrackOp;

impl CommandState for Shown<'_> {
    fn enabled(&self, id: &CommandId) -> Result<(), Disabled> {
        // Scene, source and item ids are unique only within a scene collection.
        if let Some(c) = id.param("collection")
            && self.studio.current_collection().as_deref() != Some(c)
        {
            return Err(txt(&m::menu_in_another_scene_collection));
        }
        if browser_panel_menu::owns(id.base()) {
            return self.browser_panel_enabled(id);
        }
        self.enabled_scene_source(id)
            .or_else(|| self.enabled_ui(id))
            .or_else(|| self.enabled_outputs(id))
            .unwrap_or(Ok(()))
    }

    fn checked(&self, id: &CommandId) -> bool {
        match id.base() {
            "ui.area.toggle" => {
                side(id).is_some_and(|sd| self.areas().any(|(a, has, v)| a == sd && has && v))
            }
            "ui.panel.maximize" => panel_of(id).is_some_and(|p| self.maximized == Some(&p)),
            "ui.panel.collapse" => self.panel_caps(id).is_some_and(|c| c.collapsed),
            "ui.panel.full_height" => self.panel_full_height(id),
            "ui.layout.lock" => self.workspace.locked,
            "ui.panel.float" => self.panel_caps(id).is_some_and(|c| c.floating),
            "ui.layout.studio_rail" => {
                self.workspace.studio_rail().is_some()
                    && self.workspace.studio_rail() == rail_at(id)
            }
            "canvas.studio_mode.toggle" => self.studio.studio_mode,
            "canvas.vertical_preview.toggle" => self.vertical_panel_open(),
            "ui.projector.open" => self.projector_kept(id),
            "ui.window.full_screen" => crate::title_bar::is_full_screen(),
            "canvas.vertical_size" => match (self.studio.vertical, size_of(id)) {
                (Some(v), Some((w, h))) => v.size.width == w && v.size.height == h,
                _ => false,
            },
            "item.flip" => self.source(id).is_ok_and(|f| match id.param("axis") {
                Some("horizontal") => f.flip.horizontal,
                Some("vertical") => f.flip.vertical,
                _ => false,
            }),
            "ui.group.visible.toggle" | "ui.group.locked.toggle" => self.group_checked(id),
            base if automation_menu::is_automation(base) => self.automation_checked(id),
            "item.visible.toggle" => self.source(id).is_ok_and(|f| f.visible),
            "source.active.toggle" => self.source(id).is_ok_and(|f| f.active),
            "item.locked.toggle" => self.source(id).is_ok_and(|f| f.locked),
            "source.muted.toggle" => self.source(id).is_ok_and(|f| f.muted),
            "scene.audio.own_levels.toggle" => self
                .scene(id)
                .is_ok_and(|s| self.studio.scene_own_levels(s)),
            "scene.active.toggle" => self.scene(id).is_ok_and(|s| self.studio.scene_active(s)),
            "source.mixer_hidden.toggle" => self.source(id).is_ok_and(|f| f.mixer_hidden),
            "source.monitor_solo.toggle" => self.source(id).is_ok_and(|f| f.soloed),
            "loudness.shown.toggle" => self.studio.loudness_shown(),
            b if scenes_view::owns(b) => scenes_view::checked(self, id),
            // The resolved toggles show the main canvas's state (ADR-0111 decision 5).
            // With only the vertical canvas showing stream items, Go live is its toggle
            // (ADR-0148 decision 8).
            "stream.toggle" if self.studio.go_live_is_vertical() => self.studio.vertical_st.on(),
            "stream.toggle" | "stream.main.toggle" => {
                matches!(self.studio.st_state, st_state::LIVE | st_state::STARTING)
            }
            "vcam.toggle" => self.camera.sending,
            "replay.toggle" => self.replay.armed,
            "stream.vertical.toggle" => self.studio.vertical_st.on(),
            "record.vertical.toggle" => self.studio.vertical_rec.on(),
            "record.toggle" | "record.main.toggle" => matches!(
                self.studio.rec_state,
                rec_state::RECORDING | rec_state::STARTING
            ),
            _ => false,
        }
    }

    fn choices(&self, id: &CommandId) -> Vec<(String, String, bool)> {
        match id.base() {
            "ui.workspace.select" => self
                .workspaces
                .iter()
                .map(|(n, _)| {
                    let current = rbs_ui::workspace::same_name(n, &self.workspace.name);
                    (rbs_ui::builtin::shown_name(n), n.clone(), current)
                })
                .collect(),
            "ui.panel.select" => self.panels.clone(),
            "ui.browser_panel.select" => self.browser_panel_choices(),
            // A locked layout offers no place to move to: the submenu is disabled.
            "ui.panel.move" if self.workspace.locked => Vec::new(),
            "ui.panel.move" => {
                let stacks = self.panel_caps(id).map_or(0, |c| c.stacks);
                let mut out: Vec<_> = [
                    (show_entry(&m::menu_left_edge), "left"),
                    (show_entry(&m::menu_right_edge), "right"),
                    (show_entry(&m::menu_top_edge), "top"),
                    (show_entry(&m::menu_bottom_edge), "bottom"),
                ]
                .into_iter()
                .map(|(t, v)| (t.to_owned(), v.to_owned(), false))
                .collect();
                if stacks > 1 {
                    out.push((
                        show_entry(&m::menu_next_tab_stack),
                        "next_stack".to_owned(),
                        false,
                    ));
                }
                out
            }
            "source.sends" => self.send_choices(id),
            "source.monitor" => {
                let Ok(f) = self.source(id) else {
                    return Vec::new();
                };
                [
                    (SourceMonitor::Off, show_entry(&m::menu_monitor_off)),
                    (SourceMonitor::Also, show_entry(&m::menu_monitor_and_output)),
                    (SourceMonitor::Only, show_entry(&m::menu_monitor_only)),
                ]
                .into_iter()
                .map(|(m, title)| (title.to_owned(), m.as_str().to_owned(), m == f.monitor))
                .collect()
            }
            "ui.mixer.orientation" => {
                let now = self.workspace.mixer_orientation();
                [
                    (MixerOrientation::Auto, show_entry(&m::menu_automatic)),
                    (MixerOrientation::Rows, show_entry(&m::menu_rows)),
                    (MixerOrientation::Columns, show_entry(&m::menu_columns)),
                ]
                .into_iter()
                .map(|(o, title)| (title.to_owned(), o.name().to_owned(), o == now))
                .collect()
            }
            "profile.select" => self.studio.library_choices(false),
            "collection.select" => self.studio.library_choices(true),
            "collection.direct_transition" => {
                let (t, missing, glide_ms) = self.studio.direct_transition();
                direct_choices(t, missing, glide_ms)
            }
            "ui.theme.select" => self.themes.clone(),
            "ui.experience.select" => {
                use crate::background::Experience;
                [
                    (Experience::Simple, show_entry(&m::menu_simple)),
                    (Experience::Standard, show_entry(&m::menu_standard)),
                    (Experience::Pro, show_entry(&m::menu_pro)),
                ]
                .into_iter()
                .map(|(e, title)| (title.to_owned(), e.id().to_owned(), e == self.experience))
                .collect()
            }
            "ui.density.select" => {
                use rbs_ui::tokens::Density;
                [
                    (Density::Regular, show_entry(&m::menu_regular)),
                    (Density::Compact, show_entry(&m::menu_compact)),
                    (Density::Roomy, show_entry(&m::menu_roomy)),
                ]
                .into_iter()
                .map(|(d, title)| {
                    (
                        title.to_owned(),
                        density_id(d).to_owned(),
                        d == self.density,
                    )
                })
                .collect()
            }
            "output.with_vertical" => {
                let Some(kind) = output_kind(id) else {
                    return Vec::new();
                };
                let on = self.studio.vertical_flags.with_main(kind);
                // The hint of ADR-0111 decision 6: Go live skips a vertical stream that
                // has no server.
                let both = if kind == OutputKind::Stream && !self.studio.vertical_stream_set_up() {
                    show_entry(&m::menu_main_vertical_vertical_stream_not_set)
                } else {
                    show_entry(&m::menu_main_vertical)
                };
                vec![
                    (both.to_owned(), "on".to_owned(), on),
                    (show_entry(&m::menu_main_only), "off".to_owned(), !on),
                ]
            }
            "scene.select" => self.studio.scene_choices(),
            "filter.flip_live" => self.studio.live_filter_choices(),
            b if view_menu::owns(b) => view_menu::choices(self, id),
            "ui.scenes.view" => scenes_view::choices(self),
            "canvas.auto_layout" => vec![
                (txt(&m::menu_fit_each_source), "fit".into(), false),
                (txt(&m::menu_fill_with_each_source), "fill".into(), false),
                (txt(&m::menu_stack_top_to_bottom), "stack".into(), false),
            ],
            "item.align_items" => vec![
                (txt(&m::menu_align_left), "left".into(), false),
                (
                    txt(&m::menu_align_horizontal_centres),
                    "center".into(),
                    false,
                ),
                (txt(&m::menu_align_right), "right".into(), false),
                (txt(&m::menu_align_top), "top".into(), false),
                (txt(&m::menu_align_vertical_centres), "middle".into(), false),
                (txt(&m::menu_align_bottom), "bottom".into(), false),
            ],
            "item.distribute" => vec![
                (
                    txt(&m::menu_distribute_horizontally),
                    "horizontal".into(),
                    false,
                ),
                (
                    txt(&m::menu_distribute_vertically),
                    "vertical".into(),
                    false,
                ),
            ],
            "item.rotate" => vec![
                (txt(&m::menu_rotate_90_clockwise), "90".into(), false),
                (
                    txt(&m::menu_rotate_90_counter_clockwise),
                    "-90".into(),
                    false,
                ),
            ],
            "item.fit" => vec![
                (txt(&m::menu_fit_to_canvas), "fit".into(), false),
                (txt(&m::menu_fill_canvas), "fill".into(), false),
                (txt(&m::menu_stretch_to_canvas), "stretch".into(), false),
            ],
            "item.align" => vec![
                (txt(&m::menu_center_on_canvas), "both".into(), false),
                (
                    txt(&m::menu_center_horizontally),
                    "horizontal".into(),
                    false,
                ),
                (txt(&m::menu_center_vertically), "vertical".into(), false),
            ],
            "filter.add" if id.param("bus").is_some() => bus_filter_types()
                .into_iter()
                .map(|(name, type_id)| (name, type_id, false))
                .collect(),
            "filter.add" => filter_types_for(
                id.param("audio") == Some("1"),
                self.source(id)
                    .map_or(true, |f| self.studio.takes_pointer_filters(f.id)),
            )
            .into_iter()
            .map(|(name, type_id)| (name, type_id, false))
            .collect(),
            "source.add" => {
                let mut list: Vec<(String, String, bool)> = self
                    .studio
                    .add_source_kinds()
                    .into_iter()
                    .map(|(_, api_id, label)| (label, api_id.to_owned(), false))
                    .collect();
                if self.studio.has_existing_sources() {
                    list.push((
                        show_entry(&m::menu_existing_source),
                        EXISTING.to_owned(),
                        false,
                    ));
                }
                list
            }
            _ => Vec::new(),
        }
    }

    fn choice_group(&self, id: &CommandId, value: &str) -> Option<(String, &'static str)> {
        // Add source's similar types share a submenu, by the Sources list filter's
        // category of the type (owner, 2026-12-20): a plugin's type joins its group.
        if id.base() != "source.add" {
            return None;
        }
        let (title, icon) = match self.studio.add_source_category(value)? {
            "screen" | "window" => (&m::menu_capture_sources, "monitor"),
            "audio" => (&m::menu_audio_sources, "speaker"),
            "picture" | "media" | "slideshow" => (&m::menu_media_sources, "image"),
            "network" => (&m::menu_network_sources, "globe"),
            _ => return None,
        };
        Some((show_entry(title), icon))
    }

    fn context(&self, id: &CommandId) -> Vec<(&'static str, String)> {
        match (id.base(), self.studio.current_collection()) {
            ("scene.select" | "filter.add" | "filter.flip_live", Some(c)) => {
                vec![("collection", c)]
            }
            _ => Vec::new(),
        }
    }

    fn title(&self, id: &CommandId) -> Option<String> {
        if id.base() == "record.toggle" && self.studio.record_button_audio() {
            let running = self.studio.rec_state != rec_state::OFF;
            return Some(
                if running {
                    show_entry(&m::menu_stop_audio_recording)
                } else {
                    show_entry(&m::menu_record_audio)
                }
                .to_owned(),
            );
        }
        if id.base() == "stream.hold_toggle" && self.studio.stream_held() {
            return Some(show_entry(&m::menu_resume_stream));
        }
        if id.base() == "record.pause_toggle" && self.studio.record_paused() {
            return Some(show_entry(&m::menu_resume_recording));
        }
        if id.base() == "canvas.vertical_size"
            && let Some((w, h)) = size_of(id)
        {
            return Some(format!("{w} x {h}"));
        }
        if id.base().starts_with("ui.projector.")
            && let Some(canvas) = Self::projector_canvas(id)
        {
            let name = match canvas {
                ProjectorCanvas::Main => show_entry(&m::menu_program),
                ProjectorCanvas::Vertical => show_entry(&m::menu_vertical),
                ProjectorCanvas::HostView => show_entry(&m::menu_host_view),
            };
            match id.base() {
                "ui.projector.open" => {
                    return Some(show(&Message::menu_open_projector_named(name)));
                }
                "ui.projector.close" => {
                    return Some(show(&Message::menu_close_projector_named(name)));
                }
                "ui.projector.size" if id.param("size").is_none() => {
                    return Some(show(&Message::menu_window_size_named(name)));
                }
                "ui.projector.shared" => {
                    return self.projector_window(id).ok().map(|p| p.shared.clone());
                }
                _ => {}
            }
        }
        if id.base() == "ui.layout.lock" {
            return Some(
                if self.workspace.locked {
                    show_entry(&m::menu_unlock_layout)
                } else {
                    show_entry(&m::menu_lock_layout)
                }
                .to_owned(),
            );
        }
        if let Some(p) = panel_of(id) {
            let name = crate::view::title(&p);
            match id.base() {
                "ui.panel.collapse" => {
                    let collapsed = self.panel_caps(id).is_some_and(|c| c.collapsed);
                    return Some(
                        if collapsed {
                            show_entry(&m::menu_expand)
                        } else {
                            show_entry(&m::menu_collapse)
                        }
                        .to_owned(),
                    );
                }
                "ui.panel.float" => {
                    let floating = self.panel_caps(id).is_some_and(|c| c.floating);
                    return Some(
                        if floating {
                            show_entry(&m::menu_dock_back)
                        } else {
                            show_entry(&m::menu_float_in_its_own_window)
                        }
                        .to_owned(),
                    );
                }
                "ui.panel.maximize" => {
                    return Some(if self.maximized == Some(&p) {
                        show_entry(&m::menu_restore_layout)
                    } else {
                        show(&Message::menu_maximize_named(name))
                    });
                }
                // The vertical picture's panel: the registry's "Hide vertical preview"
                // says that the vertical output stays.
                "ui.panel.close" if id.param("id") == Some(crate::studio_ui::VERTICAL_PANEL) => {
                    return None;
                }
                "ui.panel.close" => return Some(show(&Message::menu_close_named(name))),
                _ => {}
            }
        }
        match id.param("axis") {
            Some("horizontal") if id.base() == "item.flip" => {
                return Some(show_entry(&m::menu_flip_horizontally));
            }
            Some("vertical") if id.base() == "item.flip" => {
                return Some(show_entry(&m::menu_flip_vertically));
            }
            _ => {}
        }
        match id.base() {
            "canvas.add_vertical" if self.studio.vertical.is_some() => {
                return Some(show_entry(&m::menu_vertical_output_settings));
            }
            // In the ▾ menu: where the vertical stream is set up.
            "ui.settings.open"
                if id.param("section") == Some("stream") && self.studio.vertical.is_some() =>
            {
                return Some(
                    if self.studio.vertical_stream_set_up() {
                        show_entry(&m::menu_stream_settings)
                    } else {
                        show_entry(&m::menu_set_up_vertical_stream)
                    }
                    .to_owned(),
                );
            }
            "stream.vertical.toggle" if self.studio.vertical_st.on() => {
                return Some(show_entry(&m::menu_end_vertical_stream));
            }
            "record.vertical.toggle" if self.studio.vertical_rec.on() => {
                return Some(show_entry(&m::menu_stop_vertical_recording));
            }
            _ => {}
        }
        match (id.base(), id.param("scene")) {
            // One scene, from its row's menu: what a click on the row does.
            ("scene.select", Some(_)) if self.studio.studio_mode => {
                Some(show_entry(&m::menu_show_in_preview))
            }
            ("scene.select", Some(_)) => Some(show_entry(&m::menu_put_on_air)),
            ("scene.rename", Some(_)) => Some(show_entry(&m::menu_rename)),
            ("scene.remove", Some(_)) => Some(show_entry(&m::menu_remove)),
            ("source.rename", _) if id.param("source").is_some() => {
                Some(show_entry(&m::menu_rename))
            }
            ("source.reload", _) if id.param("source").is_some() => {
                Some(show_entry(&m::menu_reload))
            }
            ("source.delete", _) if id.param("source").is_some() => {
                Some(show_entry(&m::menu_delete_everywhere))
            }
            ("item.remove", _) if id.param("source").is_some() => {
                Some(show_entry(&m::menu_remove_from_this_scene))
            }
            _ => None,
        }
    }

    fn applies(&self, id: &CommandId) -> bool {
        // Type-specific commands leave the menu when the selected source cannot use
        // them (a mic has no Transform). With no source selected they still apply so
        // the menu bar can show the entry disabled ("No source is selected.").
        match id.base() {
            base if track_menu::is_track(base) => self.track_applies(id),
            base if scenes_view::owns(base) => scenes_view::applies(self, id),
            "item.locked.toggle"
            | "item.flip"
            | "item.rotate"
            | "item.fit"
            | "item.align"
            | "item.reset_transform"
            | "item.move" => match self.source(id) {
                Ok(f) => f.picture,
                Err(_) => true,
            },
            "source.settings" => match self.source(id) {
                Ok(f) => f.has_settings,
                Err(_) => true,
            },
            "source.reload" => match self.source(id) {
                Ok(f) => f.reloadable,
                Err(_) => true,
            },
            "ui.properties.show" => match (id.param("tab"), self.source(id)) {
                (Some("transform"), Ok(f)) => f.picture,
                // Every source has a filter chain: picture filters, or audio filters
                // for a source with only sound (both on the Filters tab).
                (Some("filters"), Ok(_)) => true,
                (Some("source"), Ok(f)) => f.reloadable,
                (Some("audio"), Ok(f)) => f.audio,
                (Some("filters" | "transform" | "source" | "audio"), Err(_)) => true,
                _ => false,
            },
            "source.muted.toggle"
            | "source.mixer_hidden.toggle"
            | "source.monitor"
            | "source.monitor_solo.toggle" => match self.source(id) {
                Ok(f) => f.audio,
                Err(_) => true,
            },
            // Only while the program scene has its own level for the source (the
            // Mixer strip's menu, ADR-0091).
            "scene.audio.reset_source" => match (self.scene(id), heard_source(id)) {
                (Ok(scene), Some(source)) => self.studio.has_scene_level(scene, source),
                _ => false,
            },
            // Stream items while their canvas shows them (ADR-0148 decision 8): the
            // frame's Go live and Hold while either canvas does.
            "stream.toggle" | "stream.hold_toggle" => self.studio.streaming_shows(),
            "stream.safe_cut"
            | "stream.safe_return"
            | "stream.restore_delay"
            | "stream.end_now" => self.studio.streaming_shows(),
            "stream.main.toggle" if !self.studio.stream_shows(OutputCanvas::Main) => false,
            "stream.vertical.toggle" if !self.studio.stream_shows(OutputCanvas::Vertical) => false,
            "output.with_vertical"
                if id.param("kind") == Some("stream")
                    && !(self.studio.stream_shows(OutputCanvas::Main)
                        && self.studio.stream_shows(OutputCanvas::Vertical)) =>
            {
                false
            }
            // A vertical canvas's outputs, while it exists (or one of them still runs).
            "stream.vertical.toggle"
            | "record.vertical.toggle"
            | "stream.main.toggle"
            | "record.main.toggle"
            | "output.with_vertical" => {
                self.studio.vertical.is_some()
                    || self.studio.vertical_st.busy()
                    || self.studio.vertical_rec.busy()
            }
            "canvas.remove_vertical" | "canvas.auto_layout" | "canvas.vertical_size" => {
                self.studio.vertical.is_some()
            }
            // Stream settings in the ▾ menu (the only layout that names this id), while
            // a vertical canvas exists.
            "ui.settings.open" if id.param("section") == Some("stream") => {
                self.studio.vertical.is_some()
            }
            // The vertical picture's toggle, while a vertical canvas exists (or its panel
            // is still open).
            "canvas.vertical_preview.toggle" => {
                self.studio.vertical.is_some() || self.vertical_panel_open()
            }
            // The scene shown already: putting it on air again does nothing.
            "scene.select" => {
                id.param("scene").is_none() || self.scene(id).ok() != self.studio.scene_target(None)
            }
            _ => true,
        }
    }
}

fn scene_position(id: &CommandId) -> Option<usize> {
    id.param("n")?.parse().ok()
}

/// One toolbar item as the frame draws it.
#[derive(Clone, Debug, PartialEq)]
pub struct ToolItem {
    /// The registry id it runs.
    pub id: String,
    pub title: String,
    pub kind: ToolKind,
    pub enabled: bool,
    /// A toggle or area toggle that is on.
    pub checked: bool,
    /// It stops a live output now (a normal button with a `stop` icon in the live
    /// colour, U12).
    pub live: bool,
    /// Icon name from the design system's icon set, or empty.
    pub icon: String,
    /// Drawn as its icon alone (area toggles, and every item in the icons-only style);
    /// the title stays its accessible name and tooltip.
    pub icon_only: bool,
}

/// What a toolbar item is (`ToolbarData.kind`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolKind {
    Command = 0,
    WorkspacePicker = 1,
    Separator = 2,
    Space = 3,
    /// An id this version has no entry or toolbar control for: a disabled placeholder.
    Unknown = 4,
}

/// The toolbar row's two groups (ADR-0071): the items before the flexible space and
/// the items after it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    pub lead: Vec<ToolItem>,
    pub end: Vec<ToolItem>,
    /// Go live and Record: the frame's fixed group (ADR-0073 decision 8), drawn at the
    /// row's end whether or not the toolbar is shown, never customisable.
    pub fixed: Vec<ToolItem>,
}

/// The commands of the frame's fixed group; a toolbar never draws them itself.
pub const FIXED_COMMANDS: [&str; 2] = ["stream.toggle", "record.toggle"];

/// Gives the frame Go live's and Record's resting titles ([`rest_title`]), and whether
/// the recording (running, or next) is audio only.
pub(crate) fn set_rest_titles(g: &crate::ui::Shell<'_>, audio: bool) {
    g.set_audio_only(audio);
    g.set_go_live_title(rest_title("stream.toggle", false).into());
    g.set_record_title(rest_title("record.toggle", audio).into());
}

/// The title a fixed toggle (Go live, Record) has while its output is off, also while
/// it runs: the frame keeps the button as wide as its widest form, and this is the
/// text of its resting form. `audio`: the next recording has no picture.
pub(crate) fn rest_title(base: &str, audio: bool) -> String {
    if base == "record.toggle" && audio {
        return show_entry(&m::menu_record_audio);
    }
    CommandId::parse(base)
        .ok()
        .and_then(|id| match id.resolve() {
            Ok(Some(entry)) => Some(rbs_ui::command::title(&id, entry)),
            _ => None,
        })
        .unwrap_or_default()
}

/// A command that belongs to streaming: it leaves the menus while no canvas shows
/// stream items, and Shortcuts dims it (ADR-0148 decision 8).
pub fn is_stream_item(command: &str) -> bool {
    command.starts_with("stream.") || command == "output.with_vertical?kind=stream"
}

/// A toolbar item that is not drawn while its command does not apply: a canvas's own
/// toggle without the canvas, a stream item while streaming is off (ADR-0148).
fn hidden_with_its_feature(command: &str) -> bool {
    command == "canvas.vertical_preview.toggle" || is_stream_item(command)
}

/// Splits items at the first flexible space (later ones are dropped) and drops the
/// separators that would lead, end or double within a group. Without a space, every
/// item leads.
pub fn split_row(items: Vec<ToolItem>) -> Row {
    let mut row = Row::default();
    let mut after = false;
    for item in items {
        if item.kind == ToolKind::Space {
            after = true;
            continue;
        }
        let group = if after { &mut row.end } else { &mut row.lead };
        let sep = item.kind == ToolKind::Separator;
        let last_sep = group.last().is_none_or(|l| l.kind == ToolKind::Separator);
        if sep && last_sep {
            continue;
        }
        group.push(item);
    }
    for group in [&mut row.lead, &mut row.end] {
        if group.last().is_some_and(|l| l.kind == ToolKind::Separator) {
            group.pop();
        }
    }
    row
}

/// The workspace's toolbar (its own or the default one), split into the row's groups,
/// and whether it is shown.
pub fn toolbar(state: &Shown<'_>) -> (Row, bool) {
    use rbs_ui::workspace::{Toolbar, ToolbarItem, ToolbarStyle};
    let default;
    let bar = match &state.workspace.toolbar {
        Some(t) => t,
        None => {
            default = rbs_ui::command::default_toolbar();
            &default
        }
    };
    let mut row = split_row(build_items(state, bar));
    let fixed = Toolbar {
        style: ToolbarStyle::IconsText,
        visible: true,
        items: FIXED_COMMANDS
            .iter()
            .map(|c| ToolbarItem::Command((*c).to_owned()))
            .collect(),
    };
    row.fixed = build_items(state, &fixed);
    (row, bar.visible)
}

/// The items of `bar` as toolbar data, without the frame's fixed commands when `bar`
/// is a workspace's toolbar (a saved toolbar from before ADR-0073 may still list them).
fn build_items(state: &Shown<'_>, bar: &rbs_ui::workspace::Toolbar) -> Vec<ToolItem> {
    use rbs_ui::workspace::{ToolbarItem, ToolbarStyle};
    let is_fixed_bar = bar.items.len() == FIXED_COMMANDS.len()
        && bar
            .items
            .iter()
            .all(|i| matches!(i, ToolbarItem::Command(c) if FIXED_COMMANDS.contains(&c.as_str())));
    let blank = |kind| ToolItem {
        id: String::new(),
        title: String::new(),
        kind,
        enabled: false,
        checked: false,
        live: false,
        icon: String::new(),
        icon_only: false,
    };
    bar.items
        .iter()
        .filter(|item| {
            is_fixed_bar
                || !matches!(item, ToolbarItem::Command(c) if FIXED_COMMANDS.contains(&c.as_str()))
        })
        // A canvas's own toggle shows only while that canvas exists, and a stream item
        // only while its canvas shows stream items (ADR-0148 decision 8: a placed item
        // stays saved but is not drawn).
        .filter(|item| match item {
            ToolbarItem::Command(c) if hidden_with_its_feature(c) => {
                CommandId::parse(c).is_ok_and(|id| state.applies(&id))
            }
            _ => true,
        })
        .map(|item| match item {
            ToolbarItem::Separator => blank(ToolKind::Separator),
            ToolbarItem::Space => blank(ToolKind::Space),
            ToolbarItem::Command(text) => {
                let unknown = ToolItem {
                    id: text.clone(),
                    title: text.clone(),
                    ..blank(ToolKind::Unknown)
                };
                let Ok(id) = CommandId::parse(text) else {
                    return unknown;
                };
                let Ok(Some(entry)) = id.resolve() else {
                    return unknown;
                };
                let title = rbs_ui::command::title(&id, entry);
                if let Kind::Picker { .. } = entry.kind {
                    return match id.base() {
                        "ui.workspace.select" => ToolItem {
                            title,
                            enabled: true,
                            ..blank(ToolKind::WorkspacePicker)
                        },
                        // Opens the Add source menu: a button, like a command.
                        "source.add" => ToolItem {
                            id: id.to_string(),
                            title,
                            kind: ToolKind::Command,
                            enabled: state.enabled(&id).is_ok(),
                            icon: rbs_ui::command::icon(&id, entry)
                                .unwrap_or_default()
                                .to_owned(),
                            icon_only: bar.style == ToolbarStyle::Icons,
                            ..blank(ToolKind::Command)
                        },
                        _ => ToolItem { title, ..unknown },
                    };
                }
                let on = entry.checkable && state.checked(&id);
                // A running output's toggle says what it does now (as Live controls do).
                let audio = state.studio.record_button_audio();
                let (title, live) = match (id.base(), on) {
                    ("stream.toggle", true) => (show_entry(&m::menu_end_stream), true),
                    ("record.toggle", true) if audio => {
                        (show_entry(&m::menu_stop_audio_recording), true)
                    }
                    ("record.toggle", true) => (show_entry(&m::menu_stop_recording), true),
                    ("record.toggle", false) if audio => (rest_title("record.toggle", true), false),
                    ("vcam.toggle", true) => (show_entry(&m::menu_stop_virtual_camera), true),
                    ("replay.toggle", true) => (show_entry(&m::menu_disarm_replay_buffer), false),
                    _ => (title, false),
                };
                // A running output's toggle shows a stop square in the live colour; the
                // button itself stays a normal one (U12: calm, red only as a mark).
                let icon = if live {
                    "stop"
                } else {
                    rbs_ui::command::icon(&id, entry).unwrap_or_default()
                };
                let icon_only = !icon.is_empty()
                    && (bar.style == ToolbarStyle::Icons || rbs_ui::command::icon_only(&id));
                ToolItem {
                    id: id.to_string(),
                    title,
                    kind: ToolKind::Command,
                    enabled: state.enabled(&id).is_ok(),
                    checked: on,
                    live,
                    icon: icon.to_owned(),
                    icon_only,
                }
            }
        })
        .collect()
}

/// The Mixer's bulk commands (ADR-0080).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MixerBulk {
    /// Hide every shown source.
    HideAll,
    /// Hide the shown sources that are muted.
    HideMuted,
    /// Show every hidden source.
    ShowAll,
}

/// What running an id from the menu bar does.
#[derive(Clone, Debug, PartialEq)]
pub enum Run {
    /// An automation request of a rule's menu or Pause automation (ADR-0200 phase 2).
    Automation(rbs_api::request::AutomationCommand),
    /// Open the Rule window for rule `id`, or for an unsaved copy of it (`true`).
    OpenRule(u32, bool),
    /// Add the filter type (its id) to the source (`filter.add`).
    AddFilter(i32, String),
    /// Flip the live toggle `key` of the filter (`filter.flip_live`, ADR-0202).
    FlipFilterLive(u32, String),
    /// An Output profile or Scene collection command (`ui.profile.new`, ...). New,
    /// Duplicate and Rename take a name; without one the window asks for it.
    Entry(EntryKind, EntryOp, Option<String>),
    /// Read the token, appearance and theme files again (`ui.theme.reload`).
    ReloadThemes,
    /// Use this theme id in Fixed mode (`ui.theme.select`).
    SelectTheme(String),
    /// Draw the sections of this level (`ui.experience.select`, ADR-0113).
    SelectExperience(crate::background::Experience),
    /// Use this density (`ui.density.select`, ADR-0113 decision 2).
    SelectDensity(rbs_ui::tokens::Density),
    /// Show the Settings window, at this section (`SettingsWindow.section`) when
    /// given, and at this setting or Shortcuts command (`ui.settings.open`).
    OpenSettings(Option<i32>, Option<SettingsTarget>),
    /// Open the RBS menu with its search field (`ui.app_menu.open`).
    OpenAppMenu,
    /// Open this version's release notes in the browser (`ui.help.whats_new`).
    OpenWhatsNew,
    /// A main window command (`ui.window.*`, ADR-0180 decision 5).
    Window(WindowCommand),
    /// Open the Import from OBS window (`ui.collection.import_obs`, ADR-0131).
    OpenObsImport,
    /// Open the guest window to share (`true`, `ui.guest.share`) or to add a guest
    /// (`false`, `ui.guest.add`) (ADR-0139).
    OpenGuest(bool),
    /// Scene edit undo (`true`) or redo.
    UndoEdit(bool),
    /// Load and switch to the named workspace.
    Workspace(String),
    /// Open (or show) a panel.
    Panel(String),
    /// Use the output profile with this id.
    Profile(String),
    /// Run the scene collection with this id.
    Collection(String),
    /// The kind a scene switch uses outside studio mode (ADR-0153).
    DirectTransition(rbs_scene::TransitionKind),
    /// Put the scene with this id on air.
    Scene(i32),
    /// A layout change.
    Layout(rbs_ui::LayoutCommand),
    /// Maximize the panel (`true`) or restore the layout.
    Maximize(PanelId, bool),
    /// Write the shown workspace to its file now (`ui.workspace.save`).
    SaveWorkspace,
    /// Save the shown workspace as a new one named so and switch to it
    /// (`ui.workspace.save_as`); without a name the window asks for one.
    SaveWorkspaceAs(Option<String>),
    /// Undo (`true`) or redo (`false`) a layout change.
    LayoutHistory(bool),
    /// Auto-hide the panel's tab stack to the edge (`ui.panel.auto_hide`).
    AutoHide(PanelId),
    /// Move the panel to an edge of its window or to the next tab stack
    /// (`ui.panel.move`, `to`: `left`, `right`, `top`, `bottom`, `next_stack`).
    MovePanel(PanelId, String),
    /// Open the device picker of a source type, or of the sources other scenes have.
    AddSource(AddWhat),
    /// Turn studio mode on (`true`) or off (ADR-0061).
    StudioMode(bool),
    /// Put the preview scene on air (ADR-0061).
    Transition,
    /// Rehearse on Preview (ADR-0135 decision 11).
    Rehearse,
    /// Add a scene.
    AddScene,
    /// Copy a scene with the same sources and layouts.
    DuplicateScene(i32),
    /// Duplicate scene with new sources (ADR-0133 decision 4).
    DuplicateSceneWithCopies(i32),
    /// Duplicate source (ADR-0133 decision 3).
    DuplicateSource(i32),
    /// Copy attributes of a source (ADR-0133 decision 6).
    CopyAttributes(i32),
    /// Open the Paste attributes (`true`) or Reset source window for a source.
    OpenAttributes(i32, bool),
    /// Open the Add vertical output dialog (ADR-0093 decision 8).
    AddVertical,
    /// Rename the scene with this id; without a name, ask for one in its row.
    RenameScene(i32, Option<String>),
    /// Next (1) or previous (-1) active scene.
    SceneStep(i32),
    /// The active scene at this 1-based slot.
    ScenePosition(u32),
    /// Opens the scene's "Transition into this scene" card (ADR-0135).
    SceneTransition(i32),
    /// Remove the scene with this id.
    RemoveScene(i32),
    /// Rename the source with this id; without a name, ask for one in its row.
    RenameSource(i32, Option<String>),
    /// Open a source again (ADR-0077).
    ReloadSource(i32),
    /// Open the Source settings window (ADR-0077 / ADR-0084).
    OpenSourceSettings(i32),
    /// Open Properties on a tab: 0 Transform, 1 Filters, 2 Audio, 3 Source.
    ShowProperties {
        source: i32,
        tab: i32,
    },
    /// Delete the source with this id.
    DeleteSource(i32),
    RemoveFromScene(i32),
    /// Move the source with this id in the layer order (ADR-0084 Arrange).
    MoveSource(i32, rbs_api::request::LayerDirection),
    /// Move a scene in the scene list.
    MoveScene(i32, rbs_api::request::LayerDirection),
    /// Keep a source's device open (`true`) or release it.
    SetSourceActive(i32, bool),
    /// Show (`true`) or hide the source with this id in the scene.
    SourceVisible(i32, bool),
    /// Lock (`true`) or unlock the source with this id.
    SourceLocked(i32, bool),
    /// Flip, turn, fit or centre the source with this id (ADR-0084), on this canvas
    /// (`canvas`, protocol 1.44), or without one on the canvas Properties edits.
    Transform(i32, TransformOp, Option<OutputCanvas>),
    /// Group, ungroup, align or distribute the selected sources (ADR-0182).
    Arrange(ArrangeOp),
    /// A group row's menu entry, on the group with this id (ADR-0182).
    Group(i32, GroupOp),
    /// A track entry (ADR-0170 decision 9).
    Track(TrackOp),
    /// A browser panel entry (ADR-0278 decision 4).
    BrowserPanel(BrowserPanelOp),
    /// Arrange the scene the vertical canvas shows (`canvas.auto_layout`).
    AutoLayoutVertical(rbs_api::request::VerticalLayout),
    /// The vertical canvas's size in pixels (`canvas.vertical_size`).
    VerticalSize(u32, u32),
    /// Mute (`true`) or unmute the source with this id.
    SourceMuted(i32, bool),
    /// Hide (`true`) or show the source with this id in the Mixer (ADR-0080).
    SourceMixerHidden(i32, bool),
    /// A source's monitor mode (`source.monitor`, ADR-0097).
    SourceMonitor(i32, SourceMonitor),
    /// Solo a source on the monitor or end its solo (`source.monitor_solo.toggle`).
    SourceSolo(i32, bool),
    /// Hide every shown source, only the muted ones, or show every hidden one.
    MixerBulk(MixerBulk),
    /// Show loudness on or off (`loudness.shown.toggle`, ADR-0092).
    LoudnessShown(bool),
    /// A scene's Own levels on (`true`) or back to Shared levels, which asks first
    /// from a window (`scene.audio.own_levels.toggle`, ADR-0091).
    SceneOwnLevels(i32, bool),
    SceneActive(i32, bool),
    /// Remove a scene's own level for a source (`scene.audio.reset_source`).
    ResetSceneLevel(i32, i32),
    /// Restart the loudness measurement (`loudness.reset`).
    ResetLoudness,
    /// The Mixer's layout (ADR-0083); view state, not layout history.
    MixerOrientation(MixerOrientation),
    /// The Scenes panel's view options (ADR-0251, `ui.scenes.set_view`); each `None`
    /// keeps its value. View state, not layout history.
    ScenesView {
        view: Option<rbs_ui::ScenesView>,
        tile: Option<u32>,
        double_click_air: Option<bool>,
    },
    /// Open the Scenes grid's tile size slider (`ui.scenes.tile_size`, ADR-0251).
    OpenScenesTileSize,
    /// Go live; `true`: also the vertical stream (ADR-0111, resolved at the press).
    GoLive(bool),
    /// Ask first, then end the stream (U4); `true`: also the vertical one.
    AskEndStream(bool),
    /// Record; `true`: also the vertical recording.
    Record(bool),
    /// Stop recording; `true`: also the vertical recording.
    StopRecording(bool),
    /// Whether Record (or Go live) also acts on the vertical canvas (ADR-0111).
    WithVertical(OutputKind, bool),
    /// Remove the vertical canvas.
    RemoveVertical,
    /// Stream the vertical canvas (ADR-0093 decision 6).
    GoLiveVertical,
    /// Ask first, then end the vertical stream (U4).
    AskEndVerticalStream,
    RecordVertical,
    StopVerticalRecording,
    /// Start (`true`) or stop sending to the virtual camera.
    VirtualCamera(bool),
    /// Arm (`true`) or disarm the replay buffer.
    Replay(bool),
    /// Save the replay buffer's past as a clip.
    SaveReplay,
    /// A PNG of the Program in the recording folder (protocol 1.120).
    TakeScreenshot,
    /// A marker in every running recording (ADR-0089 decision 1).
    AddMarker,
    /// Pause the running recordings, or resume them (ADR-0124).
    PauseRecording,
    /// Hold the live streams, or resume them (ADR-0124).
    HoldStream,
    /// One of a delayed stream's commands (ADR-0250).
    StreamDelay(crate::studio_ui::stream_delay::DelayStep),
    /// Break: hold every stream and pause every recording, or resume them all.
    Break,
    /// Open (`true`) or close a canvas's projector (`ui.projector.open`,
    /// `ui.projector.close`, ADR-0125).
    Projector(ProjectorCanvas, bool),
    /// A view guide on or off, or the preview zoom (`ui.preview.guide` ADR-0226,
    /// `ui.preview.zoom` ADR-0228).
    PreviewView(String),
    /// A projector's size, or full screen on the display named (`ui.projector.size`).
    ProjectorSize(ProjectorCanvas, ProjectorSize, Option<String>),
}

/// The output kind an `output.with_vertical` id names.
fn output_kind(id: &CommandId) -> Option<OutputKind> {
    match id.param("kind")? {
        "record" => Some(OutputKind::Record),
        "stream" => Some(OutputKind::Stream),
        _ => None,
    }
}

/// What `text` runs in this state; `None` for ids that cannot run (unknown, bad
/// parameters, a bare picker, disabled).
pub fn run(text: &str, state: &Shown<'_>) -> Option<Run> {
    let id = CommandId::parse(text).ok()?;
    let entry = registry::resolve_catalogued_entry(&id)?;
    state.enabled(&id).ok()?;
    if browser_panel_menu::owns(id.base()) {
        return browser_panel_menu::run(&id);
    }
    if let Kind::Picker { param, .. } = entry.kind {
        return dispatch::run_picker(&id, param, state);
    }
    let on = state.checked(&id);
    dispatch::run_ui(&id, state, on)
        .or_else(|| dispatch::run_scene_source(&id, state, on))
        .or_else(|| dispatch::run_outputs(&id, state, on))
}

/// `canvas.vertical_size`'s width and height, when both are numbers.
fn size_of(id: &CommandId) -> Option<(u32, u32)> {
    Some((
        id.param("width")?.parse().ok()?,
        id.param("height")?.parse().ok()?,
    ))
}

/// The source an id names by its `source` parameter: a source the Mixer hears may not
/// be in the scene being edited (studio mode), so it is not looked up there.
fn heard_source(id: &CommandId) -> Option<i32> {
    id.param("source")?.parse().ok()
}

#[cfg(test)]
mod tests;
