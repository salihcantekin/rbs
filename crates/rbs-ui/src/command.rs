//! The command registry (ADR-0050): every command the desktop UI offers, once, with
//! the control API methods it runs. The menu bar, context menus, toolbar, command
//! palette and shortcut map are built from it.
//!
//! Spec: `docs/specs/ui-design-system.md`, "Commands, menus and the toolbar".
//!
//! An entry runs control API methods only (U20): engine methods (`stream.start`) or
//! client-scoped `ui.*` methods. Whether an entry is enabled, why not, whether a
//! toggle is on and which choices a picker offers is the shell's state; it answers
//! through [`CommandState`], so this crate stays free of engine and toolkit types.
//!
//! Titles and tooltips are catalogue messages (`rbs_ui::text::catalogue::command`,
//! ADR-0273 decision 7): an entry holds the catalogue entries, and [`Entry::title_text`]
//! and [`Entry::tooltip_text`] give the words. Icons name the design system's icon set;
//! an area toggle's icon depends on its area (see [`icon`]).

mod category;
mod context;
mod entries_output;
mod errors;
mod id;
mod labels;
mod layout;
mod menus;
mod params;
mod search;
mod state;
pub use category::Category;
pub use context::*;
pub use errors::{CommandIdError, Disabled};
pub use labels::{choice_icon, icon, icon_only, title};
pub use layout::{MENU_LAYOUT, NOT_IN_MENU};
use menus::item;
pub use menus::*;
pub use params::SETTINGS_SECTIONS;
use params::*;
pub use search::{
    MAX_SEARCH_RESULTS, SETTINGS_SEARCH_ROOM, search, settings_hit_title, settings_hit_title_with,
    settings_section_title,
};
pub use state::{CommandState, GROUPED_PICKERS};

use crate::panel::{PanelId, built_in};
use crate::text::catalogue::command::entry as t;
use crate::text::{Entry as TextEntry, show_entry};
use crate::workspace::{Toolbar, ToolbarItem, ToolbarStyle};

/// Longest command id in bytes, counting the percent-encoded form.
pub const MAX_COMMAND_ID_LEN: usize = 128;

/// The menus of the menu bar, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Menu {
    /// File.
    File,
    /// Edit.
    Edit,
    /// View.
    View,
    /// Scene.
    Scene,
    /// Source.
    Source,
    /// Output.
    Output,
    /// Tools.
    Tools,
    /// Window.
    Window,
    /// Help.
    Help,
}

impl Menu {
    /// Every menu, in menu bar order.
    pub const ALL: [Menu; 9] = [
        Menu::File,
        Menu::Edit,
        Menu::View,
        Menu::Scene,
        Menu::Source,
        Menu::Output,
        Menu::Tools,
        Menu::Window,
        Menu::Help,
    ];

    /// The menu's title.
    pub fn title(self) -> String {
        show_entry(match self {
            Menu::File => &t::command_menu_file,
            Menu::Edit => &t::command_menu_edit,
            Menu::View => &t::command_menu_view,
            Menu::Scene => &t::command_menu_scene,
            Menu::Source => &t::command_menu_source,
            Menu::Output => &t::command_menu_output,
            Menu::Tools => &t::command_menu_tools,
            Menu::Window => &t::command_menu_window,
            Menu::Help => &t::command_menu_help,
        })
    }
}

/// The type of a command parameter, used to check an id's parameters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParamType {
    /// Any text.
    Text,
    /// One of these values.
    OneOf(&'static [&'static str]),
}

/// One parameter of an entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Param {
    /// Its key in ids and in the method's parameters.
    pub name: &'static str,
    /// Its type.
    pub ty: ParamType,
    /// An id without it cannot run (it is kept and shown disabled with the reason).
    pub required: bool,
}

/// What an entry runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// One control API method, with the id's parameters.
    Action {
        /// The method.
        method: &'static str,
    },
    /// Two methods, for on and off; the shell's state says which applies
    /// ([`CommandState::checked`]). The off half keeps its confirmation in the UI
    /// (End stream asks while live).
    Toggle {
        /// Runs when the toggle is off.
        on: &'static str,
        /// Runs when the toggle is on.
        off: &'static str,
    },
    /// A list of choices ([`CommandState::choices`]); each runs `method` with
    /// `param` set to the choice's value. The picker's id with that parameter
    /// (`ui.workspace.select?name=Live`) runs the choice directly; without it there is
    /// nothing to run (`ui.command.run` answers `invalid_params`).
    Picker {
        /// The method each choice runs.
        method: &'static str,
        /// The parameter the choice fills.
        param: &'static str,
    },
    /// A toggle whose parameters depend on a profile setting (ADR-0111 decision 5):
    /// the shell resolves them (`rbs-app` `vertical_outputs::toggle_params`), so this
    /// crate needs no knowledge of profiles. On and off as for [`Kind::Toggle`]; the
    /// off half runs with the same resolved parameters.
    ResolvedToggle {
        /// Runs when the toggle is off.
        on: &'static str,
        /// Runs when the toggle is on.
        off: &'static str,
    },
}

impl Kind {
    /// Every control API method the entry can run.
    pub fn methods(self) -> Vec<&'static str> {
        match self {
            Kind::Action { method } | Kind::Picker { method, .. } => vec![method],
            Kind::Toggle { on, off } | Kind::ResolvedToggle { on, off } => vec![on, off],
        }
    }
}

/// One registry entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry {
    /// The id without parameters (grammar of [`CommandId`]).
    pub id: &'static str,
    /// Title in menus, the palette and toolbar buttons with text (`command.<id>`).
    pub title: &'static TextEntry,
    /// Longer text for tooltips and the palette (`command.<id>.tooltip`).
    pub tooltip: &'static TextEntry,
    /// Icon name from the icon set, if any.
    pub icon: Option<&'static str>,
    /// Default shortcut, `Ctrl` meaning Cmd on macOS (for example `Ctrl+Shift+Z`).
    pub shortcut: Option<&'static str>,
    /// The menu it is in. Every entry is in exactly one menu.
    pub menu: Menu,
    /// What it runs.
    pub kind: Kind,
    /// Its parameters; an id may set each once.
    pub params: &'static [Param],
    /// Shows a checkmark: toggles, and actions with an on or off state (area toggles).
    pub checkable: bool,
    /// String parameters merged into every method call the entry runs (ADR-0111
    /// decision 5): `record.vertical.toggle` runs `record.start {canvas: "vertical"}`.
    /// The id's own parameters keep mapping one to one.
    pub fixed: &'static [(&'static str, &'static str)],
}

impl Entry {
    /// The title as the window shows it.
    #[must_use]
    pub fn title_text(&self) -> String {
        show_entry(self.title)
    }

    /// The tooltip as the window shows it.
    #[must_use]
    pub fn tooltip_text(&self) -> String {
        show_entry(self.tooltip)
    }
}

const fn action(method: &'static str) -> Kind {
    Kind::Action { method }
}

/// File, Edit, View, Scene and Source entries; concatenated with
/// [`entries_output::ENTRIES_OUTPUT`] into [`ENTRIES`].
const ENTRIES_MAIN: &[Entry] = &[
    Entry {
        id: "profile.select",
        title: &t::command_profile_select,
        tooltip: &t::command_profile_select_tooltip,
        icon: Some("user"),
        shortcut: None,
        menu: Menu::File,
        kind: Kind::Picker {
            method: "profile.switch",
            param: "id",
        },
        params: &[choice("id")],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "collection.select",
        title: &t::command_collection_select,
        tooltip: &t::command_collection_select_tooltip,
        icon: Some("folder"),
        shortcut: None,
        menu: Menu::File,
        kind: Kind::Picker {
            method: "collection.switch",
            param: "id",
        },
        params: &[choice("id")],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "ui.profile.new",
        title: &t::command_ui_profile_new,
        tooltip: &t::command_ui_profile_new_tooltip,
        icon: Some("plus"),
        shortcut: None,
        menu: Menu::File,
        kind: action("ui.profile.new"),
        params: &[Param {
            name: "name",
            ty: ParamType::Text,
            required: false,
        }],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "ui.profile.duplicate",
        title: &t::command_ui_profile_duplicate,
        tooltip: &t::command_ui_profile_duplicate_tooltip,
        icon: Some("copy"),
        shortcut: None,
        menu: Menu::File,
        kind: action("ui.profile.duplicate"),
        params: &[Param {
            name: "name",
            ty: ParamType::Text,
            required: false,
        }],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "ui.profile.rename",
        title: &t::command_ui_profile_rename,
        tooltip: &t::command_ui_profile_rename_tooltip,
        icon: Some("pencil"),
        shortcut: None,
        menu: Menu::File,
        kind: action("ui.profile.rename"),
        params: &[Param {
            name: "name",
            ty: ParamType::Text,
            required: false,
        }],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "ui.profile.import",
        title: &t::command_ui_profile_import,
        tooltip: &t::command_ui_profile_import_tooltip,
        icon: Some("import"),
        shortcut: None,
        menu: Menu::File,
        kind: action("ui.profile.import"),
        params: &[],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "ui.profile.export",
        title: &t::command_ui_profile_export,
        tooltip: &t::command_ui_profile_export_tooltip,
        icon: Some("export"),
        shortcut: None,
        menu: Menu::File,
        kind: action("ui.profile.export"),
        params: &[],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "ui.profile.delete",
        title: &t::command_ui_profile_delete,
        tooltip: &t::command_ui_profile_delete_tooltip,
        icon: Some("trash"),
        shortcut: None,
        menu: Menu::File,
        kind: action("ui.profile.delete"),
        params: &[],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "ui.collection.new",
        title: &t::command_ui_collection_new,
        tooltip: &t::command_ui_collection_new_tooltip,
        icon: Some("plus"),
        shortcut: None,
        menu: Menu::File,
        kind: action("ui.collection.new"),
        params: &[Param {
            name: "name",
            ty: ParamType::Text,
            required: false,
        }],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "ui.collection.duplicate",
        title: &t::command_ui_collection_duplicate,
        tooltip: &t::command_ui_collection_duplicate_tooltip,
        icon: Some("copy"),
        shortcut: None,
        menu: Menu::File,
        kind: action("ui.collection.duplicate"),
        params: &[Param {
            name: "name",
            ty: ParamType::Text,
            required: false,
        }],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "ui.collection.rename",
        title: &t::command_ui_collection_rename,
        tooltip: &t::command_ui_collection_rename_tooltip,
        icon: Some("pencil"),
        shortcut: None,
        menu: Menu::File,
        kind: action("ui.collection.rename"),
        params: &[Param {
            name: "name",
            ty: ParamType::Text,
            required: false,
        }],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "ui.collection.import",
        title: &t::command_ui_collection_import,
        tooltip: &t::command_ui_collection_import_tooltip,
        icon: Some("import"),
        shortcut: None,
        menu: Menu::File,
        kind: action("ui.collection.import"),
        params: &[],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "ui.collection.import_obs",
        title: &t::command_ui_collection_import_obs,
        tooltip: &t::command_ui_collection_import_obs_tooltip,
        icon: Some("import"),
        shortcut: None,
        menu: Menu::File,
        kind: action("ui.collection.import_obs"),
        params: &[],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "ui.collection.add_samples",
        title: &t::command_ui_collection_add_samples,
        tooltip: &t::command_ui_collection_add_samples_tooltip,
        icon: Some("import"),
        shortcut: None,
        menu: Menu::File,
        kind: action("ui.collection.add_samples"),
        params: &[],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "ui.collection.export",
        title: &t::command_ui_collection_export,
        tooltip: &t::command_ui_collection_export_tooltip,
        icon: Some("export"),
        shortcut: None,
        menu: Menu::File,
        kind: action("ui.collection.export"),
        params: &[],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "ui.collection.delete",
        title: &t::command_ui_collection_delete,
        tooltip: &t::command_ui_collection_delete_tooltip,
        icon: Some("trash"),
        shortcut: None,
        menu: Menu::File,
        kind: action("ui.collection.delete"),
        params: &[],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "filter.add",
        title: &t::command_filter_add,
        tooltip: &t::command_filter_add_tooltip,
        icon: Some("plus"),
        shortcut: None,
        menu: Menu::Source,
        kind: Kind::Picker {
            method: "filter.add",
            param: "type",
        },
        // `bus` instead of `source`: a track's or the master's chain (protocol 1.166).
        params: &[
            target("source"),
            target("bus"),
            target("audio"),
            COLLECTION,
            choice("type"),
        ],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "filter.flip_live",
        title: &t::command_filter_flip_live,
        tooltip: &t::command_filter_flip_live_tooltip,
        icon: Some("eye"),
        shortcut: None,
        menu: Menu::Source,
        // ADR-0202: one row per live toggle of each filter in the collection; the
        // choice value is `<filter id>:<key>`.
        kind: Kind::Picker {
            method: "filter.flip_live",
            param: "filter",
        },
        params: &[COLLECTION, choice("filter")],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "ui.settings.open",
        title: &t::command_ui_settings_open,
        tooltip: &t::command_ui_settings_open_tooltip,
        icon: Some("gear"),
        shortcut: None,
        menu: Menu::File,
        kind: action("ui.settings.open"),
        params: &[SECTION, SETTING, COMMAND],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "edit.undo",
        title: &t::command_edit_undo,
        tooltip: &t::command_edit_undo_tooltip,
        icon: Some("undo"),
        shortcut: Some("Ctrl+Z"),
        menu: Menu::Edit,
        kind: action("edit.undo"),
        params: &[],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "edit.redo",
        title: &t::command_edit_redo,
        tooltip: &t::command_edit_redo_tooltip,
        icon: Some("redo"),
        shortcut: Some("Ctrl+Shift+Z"),
        menu: Menu::Edit,
        kind: action("edit.redo"),
        params: &[],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "ui.workspace.select",
        title: &t::command_ui_workspace_select,
        tooltip: &t::command_ui_workspace_select_tooltip,
        icon: Some("layout"),
        shortcut: None,
        menu: Menu::View,
        kind: Kind::Picker {
            method: "ui.workspace.switch",
            param: "name",
        },
        params: &[choice("name")],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "ui.area.toggle",
        title: &t::command_ui_area_toggle,
        tooltip: &t::command_ui_area_toggle_tooltip,
        icon: Some("panel-left"),
        shortcut: None,
        menu: Menu::View,
        kind: action("ui.area.toggle"),
        params: &[AREA],
        checkable: true,
        fixed: &[],
    },
    Entry {
        id: "ui.area.hide_all",
        title: &t::command_ui_area_hide_all,
        tooltip: &t::command_ui_area_hide_all_tooltip,
        icon: Some("panel-none"),
        shortcut: None,
        menu: Menu::View,
        kind: action("ui.area.hide_all"),
        params: &[],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "ui.area.show_all",
        title: &t::command_ui_area_show_all,
        tooltip: &t::command_ui_area_show_all_tooltip,
        icon: Some("panel-all"),
        shortcut: None,
        menu: Menu::View,
        kind: action("ui.area.show_all"),
        params: &[],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "ui.layout.reset_sizes",
        title: &t::command_ui_layout_reset_sizes,
        tooltip: &t::command_ui_layout_reset_sizes_tooltip,
        icon: Some("reset"),
        shortcut: None,
        menu: Menu::View,
        kind: action("ui.layout.reset_sizes"),
        params: &[],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "ui.workspace.save",
        title: &t::command_ui_workspace_save,
        tooltip: &t::command_ui_workspace_save_tooltip,
        icon: Some("save"),
        shortcut: None,
        menu: Menu::View,
        kind: action("ui.workspace.save"),
        params: &[],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "ui.workspace.save_as",
        title: &t::command_ui_workspace_save_as,
        tooltip: &t::command_ui_workspace_save_as_tooltip,
        icon: Some("save"),
        shortcut: None,
        menu: Menu::View,
        kind: action("ui.workspace.save_as"),
        // Without a name the window asks for one.
        params: &[Param {
            name: "name",
            ty: ParamType::Text,
            required: false,
        }],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "ui.layout.lock",
        title: &t::command_ui_layout_lock,
        tooltip: &t::command_ui_layout_lock_tooltip,
        icon: Some("lock"),
        shortcut: None,
        menu: Menu::View,
        kind: Kind::Toggle {
            on: "ui.layout.set_locked",
            off: "ui.layout.set_locked",
        },
        params: &[],
        checkable: true,
        fixed: &[],
    },
    Entry {
        id: "ui.layout.undo",
        title: &t::command_ui_layout_undo,
        tooltip: &t::command_ui_layout_undo_tooltip,
        icon: Some("undo"),
        shortcut: None,
        menu: Menu::View,
        kind: action("ui.layout.undo"),
        params: &[],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "ui.layout.redo",
        title: &t::command_ui_layout_redo,
        tooltip: &t::command_ui_layout_redo_tooltip,
        icon: Some("redo"),
        shortcut: None,
        menu: Menu::View,
        kind: action("ui.layout.redo"),
        params: &[],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "ui.workspace.reset",
        title: &t::command_ui_workspace_reset,
        tooltip: &t::command_ui_workspace_reset_tooltip,
        icon: Some("reset"),
        shortcut: None,
        menu: Menu::View,
        kind: action("ui.workspace.reset"),
        params: &[],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "ui.layout.rail_size",
        title: &t::command_ui_layout_rail_size,
        tooltip: &t::command_ui_layout_rail_size_tooltip,
        icon: Some("rail-between"),
        shortcut: None,
        menu: Menu::View,
        kind: action("ui.layout.rail_size"),
        params: &[Param {
            name: "px",
            ty: ParamType::Text,
            required: true,
        }],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "ui.layout.studio_rail",
        title: &t::command_ui_layout_studio_rail,
        tooltip: &t::command_ui_layout_studio_rail_tooltip,
        icon: Some("rail-between"),
        shortcut: None,
        menu: Menu::View,
        kind: action("ui.layout.studio_rail"),
        params: &[Param {
            name: "at",
            ty: ParamType::OneOf(&["between", "below"]),
            required: true,
        }],
        checkable: true,
        fixed: &[],
    },
    Entry {
        id: "ui.projector.open",
        title: &t::command_ui_projector_open,
        tooltip: &t::command_ui_projector_open_tooltip,
        icon: Some("monitor"),
        shortcut: None,
        menu: Menu::View,
        // Checked while open; an open projector comes to the front (ADR-0125
        // decision 9), Close projector closes it.
        kind: action("ui.projector.open"),
        params: &[PROJECTOR_CANVAS],
        checkable: true,
        fixed: &[],
    },
    view_picker(
        "ui.projector.size",
        &t::command_ui_projector_size,
        &t::command_ui_projector_size_tooltip,
        "fit",
        "ui.projector.set_size",
        &[PROJECTOR_CANVAS, choice("size")],
    ),
    params::PREVIEW_GUIDE,
    params::PREVIEW_ZOOM,
    Entry {
        id: "ui.projector.shared",
        title: &t::command_ui_projector_shared,
        tooltip: &t::command_ui_projector_shared_tooltip,
        icon: Some("info"),
        shortcut: None,
        menu: Menu::View,
        kind: action("ui.projector.list"),
        params: &[PROJECTOR_CANVAS],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "ui.projector.close",
        title: &t::command_ui_projector_close,
        tooltip: &t::command_ui_projector_close_tooltip,
        icon: Some("close"),
        shortcut: None,
        menu: Menu::View,
        kind: action("ui.projector.close"),
        params: &[PROJECTOR_CANVAS],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "ui.toolbar.reset",
        title: &t::command_ui_toolbar_reset,
        tooltip: &t::command_ui_toolbar_reset_tooltip,
        icon: Some("reset"),
        shortcut: None,
        menu: Menu::View,
        kind: action("ui.toolbar.reset"),
        params: &[],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "ui.theme.select",
        title: &t::command_ui_theme_select,
        tooltip: &t::command_ui_theme_select_tooltip,
        icon: Some("palette"),
        shortcut: None,
        menu: Menu::View,
        kind: Kind::Picker {
            method: "ui.theme.switch",
            param: "id",
        },
        params: &[choice("id")],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "ui.experience.select",
        title: &t::command_ui_experience_select,
        tooltip: &t::command_ui_experience_select_tooltip,
        icon: Some("sliders"),
        shortcut: None,
        menu: Menu::View,
        kind: Kind::Picker {
            method: "ui.experience.switch",
            param: "level",
        },
        params: &[choice("level")],
        checkable: false,
        fixed: &[],
    },
    view_picker(
        "ui.density.select",
        &t::command_ui_density_select,
        &t::command_ui_density_select_tooltip,
        "layout",
        "ui.density.switch",
        &[choice("density")],
    ),
    Entry {
        id: "ui.theme.reload",
        title: &t::command_ui_theme_reload,
        tooltip: &t::command_ui_theme_reload_tooltip,
        icon: Some("refresh"),
        shortcut: None,
        menu: Menu::View,
        kind: action("ui.theme.reload"),
        params: &[],
        checkable: false,
        fixed: &[],
    },
    // The vertical canvas's picture (ADR-0093 decision 7): one click shows or hides its
    // panel, beside the pictures; it applies while a vertical canvas exists.
    Entry {
        id: "canvas.vertical_preview.toggle",
        title: &t::command_canvas_vertical_preview_toggle,
        tooltip: &t::command_canvas_vertical_preview_toggle_tooltip,
        icon: Some("canvas-vertical"),
        shortcut: None,
        menu: Menu::Output,
        kind: Kind::Toggle {
            on: "ui.panel.open",
            off: "ui.panel.close",
        },
        params: &[],
        checkable: true,
        fixed: &[],
    },
    Entry {
        id: "ui.panel.select",
        title: &t::command_ui_panel_select,
        tooltip: &t::command_ui_panel_select_tooltip,
        icon: Some("window"),
        shortcut: None,
        menu: Menu::Window,
        kind: Kind::Picker {
            method: "ui.panel.open",
            param: "id",
        },
        params: &[choice("id")],
        checkable: false,
        fixed: &[],
    },
    // Browser panels (ADR-0278 decision 4): each panel's entry opens or closes it, the
    // last choice (`add`) asks for a new one. Routed `ui.*` methods (no protocol bump).
    Entry {
        id: "ui.browser_panel.select",
        title: &t::command_ui_browser_panel_select,
        tooltip: &t::command_ui_browser_panel_select_tooltip,
        icon: Some("globe"),
        shortcut: None,
        menu: Menu::Window,
        kind: Kind::Picker {
            method: "ui.browser_panel.open",
            param: "id",
        },
        params: &[choice("id")],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "ui.browser_panel.reload",
        title: &t::command_ui_browser_panel_reload,
        tooltip: &t::command_ui_browser_panel_reload_tooltip,
        icon: Some("refresh"),
        shortcut: None,
        menu: Menu::Window,
        kind: action("ui.browser_panel.reload"),
        params: &[PANEL_ID],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "ui.browser_panel.edit",
        title: &t::command_ui_browser_panel_edit,
        tooltip: &t::command_ui_browser_panel_edit_tooltip,
        icon: Some("pencil"),
        shortcut: None,
        menu: Menu::Window,
        kind: action("ui.browser_panel.edit"),
        params: &[PANEL_ID],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "ui.browser_panel.forget_sign_in",
        title: &t::command_ui_browser_panel_forget_sign_in,
        tooltip: &t::command_ui_browser_panel_forget_sign_in_tooltip,
        icon: Some("eraser"),
        shortcut: None,
        menu: Menu::Window,
        kind: action("ui.browser_panel.forget_sign_in"),
        params: &[PANEL_ID],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "ui.browser_panel.remove",
        title: &t::command_ui_browser_panel_remove,
        tooltip: &t::command_ui_browser_panel_remove_tooltip,
        icon: Some("trash"),
        shortcut: None,
        menu: Menu::Window,
        kind: action("ui.browser_panel.remove"),
        params: &[PANEL_ID],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "ui.panel.maximize",
        title: &t::command_ui_panel_maximize,
        tooltip: &t::command_ui_panel_maximize_tooltip,
        icon: Some("expand"),
        shortcut: None,
        menu: Menu::Window,
        kind: Kind::Toggle {
            on: "ui.panel.maximize",
            off: "ui.panel.restore",
        },
        params: &[Param {
            name: "id",
            ty: ParamType::Text,
            required: true,
        }],
        checkable: true,
        fixed: &[],
    },
    Entry {
        id: "ui.panel.collapse",
        title: &t::command_ui_panel_collapse,
        tooltip: &t::command_ui_panel_collapse_tooltip,
        icon: Some("collapse"),
        shortcut: None,
        menu: Menu::Window,
        kind: Kind::Toggle {
            on: "ui.panel.collapse",
            off: "ui.panel.expand",
        },
        params: &[PANEL_ID],
        checkable: true,
        fixed: &[],
    },
    Entry {
        id: "ui.panel.auto_hide",
        title: &t::command_ui_panel_auto_hide,
        tooltip: &t::command_ui_panel_auto_hide_tooltip,
        icon: Some("auto-hide"),
        shortcut: None,
        menu: Menu::Window,
        kind: action("ui.panel.auto_hide"),
        params: &[PANEL_ID],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "ui.panel.full_height",
        title: &t::command_ui_panel_full_height,
        tooltip: &t::command_ui_panel_full_height_tooltip,
        icon: Some("panel-right"),
        shortcut: None,
        menu: Menu::Window,
        kind: action("ui.panel.full_height"),
        params: &[PANEL_ID],
        checkable: true,
        fixed: &[],
    },
    Entry {
        id: "ui.panel.move",
        title: &t::command_ui_panel_move,
        tooltip: &t::command_ui_panel_move_tooltip,
        icon: Some("move"),
        shortcut: None,
        menu: Menu::Window,
        kind: Kind::Picker {
            method: "ui.panel.move",
            param: "to",
        },
        params: &[PANEL_ID, choice("to")],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "ui.panel.float",
        title: &t::command_ui_panel_float,
        tooltip: &t::command_ui_panel_float_tooltip,
        icon: Some("float"),
        shortcut: None,
        menu: Menu::Window,
        kind: Kind::Toggle {
            on: "ui.panel.float",
            off: "ui.panel.dock",
        },
        params: &[PANEL_ID],
        checkable: true,
        fixed: &[],
    },
    Entry {
        id: "ui.panel.close",
        title: &t::command_ui_panel_close,
        tooltip: &t::command_ui_panel_close_tooltip,
        icon: Some("close"),
        shortcut: None,
        menu: Menu::Window,
        kind: action("ui.panel.close"),
        params: &[PANEL_ID],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "scene.select",
        title: &t::command_scene_select,
        tooltip: &t::command_scene_select_tooltip,
        icon: Some("image"),
        shortcut: None,
        menu: Menu::Scene,
        kind: Kind::Picker {
            method: "scene.switch",
            param: "scene",
        },
        params: &[
            choice("scene"),
            // Scene ids are unique only within a collection: a shortcut names its
            // collection and runs nothing while another one is in use (ADR-0060).
            Param {
                name: "collection",
                ty: ParamType::Text,
                required: false,
            },
        ],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "scene.position",
        title: &t::command_scene_position,
        tooltip: &t::command_scene_position_tooltip,
        icon: Some("image"),
        shortcut: None,
        menu: Menu::Scene,
        kind: action("scene.switch"),
        params: &[Param {
            name: "n",
            ty: ParamType::OneOf(&["1", "2", "3", "4", "5", "6", "7", "8", "9"]),
            required: true,
        }],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "scene.next",
        title: &t::command_scene_next,
        tooltip: &t::command_scene_next_tooltip,
        icon: Some("arrow-right"),
        shortcut: None,
        menu: Menu::Scene,
        kind: action("scene.switch"),
        params: &[],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "scene.previous",
        title: &t::command_scene_previous,
        tooltip: &t::command_scene_previous_tooltip,
        icon: Some("arrow-left"),
        shortcut: None,
        menu: Menu::Scene,
        kind: action("scene.switch"),
        params: &[],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "scene.add",
        title: &t::command_scene_add,
        tooltip: &t::command_scene_add_tooltip,
        icon: Some("plus"),
        shortcut: None,
        menu: Menu::Scene,
        kind: action("scene.add"),
        params: &[],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "scene.duplicate",
        title: &t::command_scene_duplicate,
        tooltip: &t::command_scene_duplicate_tooltip,
        icon: Some("copy"),
        shortcut: None,
        menu: Menu::Scene,
        kind: action("scene.duplicate"),
        params: &[target("scene"), COLLECTION, DUPLICATE_SOURCES],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "scene.rename",
        title: &t::command_scene_rename,
        tooltip: &t::command_scene_rename_tooltip,
        icon: Some("pencil"),
        shortcut: None,
        menu: Menu::Scene,
        kind: action("scene.rename"),
        // Without `scene`: the scene on air (in studio mode, the preview scene).
        // Without `name`: the UI asks for it (`ui.command.run` cannot run it).
        params: &[target("scene"), target("name"), COLLECTION],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "ui.scene.transition",
        title: &t::command_ui_scene_transition,
        tooltip: &t::command_ui_scene_transition_tooltip,
        icon: Some("transition"),
        shortcut: None,
        menu: Menu::Scene,
        // ADR-0135 decision 14: opens the scene's card; the card sets it with
        // `scene.set_transition`. Without `scene`: the scene on air.
        kind: action("ui.scene.transition"),
        params: &[target("scene"), COLLECTION],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "scene.move",
        title: &t::command_scene_move,
        tooltip: &t::command_scene_move_tooltip,
        icon: Some("chevron-up"),
        shortcut: None,
        menu: Menu::Scene,
        kind: action("scene.move"),
        params: &[target("scene"), COLLECTION, MOVE_DIRECTION],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "scene.remove",
        title: &t::command_scene_remove,
        tooltip: &t::command_scene_remove_tooltip,
        icon: Some("trash"),
        shortcut: None,
        menu: Menu::Scene,
        kind: action("scene.remove"),
        params: &[target("scene"), COLLECTION],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "scene.active.toggle",
        title: &t::command_scene_active_toggle,
        tooltip: &t::command_scene_active_toggle_tooltip,
        icon: Some("power"),
        shortcut: None,
        menu: Menu::Scene,
        // ADR-0195: both halves are `scene.set_active`, the window passes `active`.
        kind: Kind::Toggle {
            on: "scene.set_active",
            off: "scene.set_active",
        },
        params: &[target("scene"), COLLECTION],
        checkable: true,
        fixed: &[],
    },
    Entry {
        id: "scene.audio.own_levels.toggle",
        title: &t::command_scene_audio_own_levels_toggle,
        tooltip: &t::command_scene_audio_own_levels_toggle_tooltip,
        icon: Some("sliders"),
        shortcut: None,
        menu: Menu::Scene,
        // ADR-0091: on copies what is heard now; off discards the scene's levels (the
        // window asks first; a control surface does not, as for scene.remove).
        kind: Kind::Toggle {
            on: "scene.audio.own",
            off: "scene.audio.shared",
        },
        // Without `scene`: the scene on air, whose levels the Mixer edits.
        params: &[target("scene"), COLLECTION],
        checkable: true,
        fixed: &[],
    },
    Entry {
        id: "scene.audio.reset_source",
        title: &t::command_scene_audio_reset_source,
        tooltip: &t::command_scene_audio_reset_source_tooltip,
        icon: Some("reset"),
        shortcut: None,
        menu: Menu::Scene,
        kind: action("scene.audio.reset_source"),
        params: &[target("scene"), target("source"), COLLECTION],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "source.add",
        title: &t::command_source_add,
        tooltip: &t::command_source_add_tooltip,
        icon: Some("plus"),
        shortcut: None,
        menu: Menu::Source,
        kind: Kind::Picker {
            method: "source.add",
            param: "kind",
        },
        params: &[choice("kind")],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "source.active.toggle",
        title: &t::command_source_active_toggle,
        tooltip: &t::command_source_active_toggle_tooltip,
        icon: Some("bolt"),
        shortcut: None,
        menu: Menu::Source,
        kind: Kind::Toggle {
            on: "source.set_active",
            off: "source.set_active",
        },
        params: &[target("source"), COLLECTION],
        checkable: true,
        fixed: &[],
    },
    Entry {
        id: "item.visible.toggle",
        title: &t::command_item_visible_toggle,
        tooltip: &t::command_item_visible_toggle_tooltip,
        icon: Some("eye"),
        shortcut: None,
        menu: Menu::Source,
        kind: Kind::Toggle {
            on: "item.set_visible",
            off: "item.set_visible",
        },
        // Without `item`: the selected source's item in the scene.
        params: &[target("item"), COLLECTION],
        checkable: true,
        fixed: &[],
    },
    Entry {
        id: "item.show",
        title: &t::command_item_show,
        tooltip: &t::command_item_show_tooltip,
        icon: Some("bolt"),
        shortcut: None,
        menu: Menu::Source,
        kind: action("item.show"),
        params: &[target("item"), COLLECTION],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "item.set_show_for",
        title: &t::command_item_set_show_for,
        tooltip: &t::command_item_set_show_for_tooltip,
        icon: Some("hourglass"),
        shortcut: None,
        menu: Menu::Source,
        kind: action("item.set_show_for"),
        params: &[target("item"), COLLECTION, target("show_for_ms")],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "item.locked.toggle",
        title: &t::command_item_locked_toggle,
        tooltip: &t::command_item_locked_toggle_tooltip,
        icon: Some("lock"),
        shortcut: None,
        menu: Menu::Source,
        kind: Kind::Toggle {
            on: "item.set_locked",
            off: "item.set_locked",
        },
        params: &[target("item"), COLLECTION],
        checkable: true,
        fixed: &[],
    },
    Entry {
        id: "item.flip",
        title: &t::command_item_flip,
        tooltip: &t::command_item_flip_tooltip,
        icon: Some("flip-h"),
        shortcut: None,
        menu: Menu::Source,
        kind: action("item.flip"),
        params: &[target("item"), COLLECTION, FLIP_AXIS, CANVAS],
        checkable: true,
        fixed: &[],
    },
    Entry {
        id: "item.rotate",
        title: &t::command_item_rotate,
        tooltip: &t::command_item_rotate_tooltip,
        icon: Some("rotate-cw"),
        shortcut: None,
        menu: Menu::Source,
        kind: Kind::Picker {
            method: "item.rotate",
            param: "degrees",
        },
        params: &[target("item"), COLLECTION, choice("degrees"), CANVAS],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "item.fit",
        title: &t::command_item_fit,
        tooltip: &t::command_item_fit_tooltip,
        icon: Some("fit"),
        shortcut: None,
        menu: Menu::Source,
        kind: Kind::Picker {
            method: "item.fit",
            param: "mode",
        },
        params: &[target("item"), COLLECTION, choice("mode"), CANVAS],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "item.align",
        title: &t::command_item_align,
        tooltip: &t::command_item_align_tooltip,
        icon: Some("center"),
        shortcut: None,
        menu: Menu::Source,
        kind: Kind::Picker {
            method: "item.align",
            param: "axis",
        },
        params: &[target("item"), COLLECTION, choice("axis"), CANVAS],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "item.reset_transform",
        title: &t::command_item_reset_transform,
        tooltip: &t::command_item_reset_transform_tooltip,
        icon: Some("reset"),
        shortcut: None,
        menu: Menu::Source,
        kind: action("item.reset_transform"),
        params: &[target("item"), COLLECTION, CANVAS],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "source.muted.toggle",
        title: &t::command_source_muted_toggle,
        tooltip: &t::command_source_muted_toggle_tooltip,
        icon: Some("speaker-off"),
        shortcut: None,
        menu: Menu::Source,
        kind: Kind::Toggle {
            on: "source.set_muted",
            off: "source.set_muted",
        },
        params: &[target("source"), COLLECTION],
        checkable: true,
        fixed: &[],
    },
    Entry {
        id: "source.mixer_hidden.toggle",
        title: &t::command_source_mixer_hidden_toggle,
        tooltip: &t::command_source_mixer_hidden_toggle_tooltip,
        icon: Some("eye-off"),
        shortcut: None,
        menu: Menu::Source,
        kind: Kind::Toggle {
            on: "source.set_mixer_hidden",
            off: "source.set_mixer_hidden",
        },
        params: &[target("source"), COLLECTION],
        checkable: true,
        fixed: &[],
    },
    Entry {
        id: "source.monitor",
        title: &t::command_source_monitor,
        tooltip: &t::command_source_monitor_tooltip,
        icon: Some("headphones"),
        shortcut: None,
        menu: Menu::Source,
        kind: Kind::Picker {
            method: "source.set_monitor",
            param: "monitor",
        },
        params: &[target("source"), choice("monitor"), COLLECTION],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "source.monitor_solo.toggle",
        title: &t::command_source_monitor_solo_toggle,
        tooltip: &t::command_source_monitor_solo_toggle_tooltip,
        icon: Some("headphones"),
        shortcut: None,
        menu: Menu::Source,
        kind: Kind::Toggle {
            on: "monitor.set_solo",
            off: "monitor.set_solo",
        },
        params: &[target("source"), COLLECTION],
        checkable: true,
        fixed: &[],
    },
    Entry {
        id: "ui.mixer.orientation",
        title: &t::command_ui_mixer_orientation,
        tooltip: &t::command_ui_mixer_orientation_tooltip,
        icon: Some("layout"),
        shortcut: None,
        menu: Menu::Source,
        kind: Kind::Picker {
            method: "ui.mixer.set_orientation",
            param: "orientation",
        },
        params: &[choice("orientation")],
        checkable: false,
        fixed: &[],
    },
    // The Scenes panel's view options (ADR-0251 decisions 1, 2 and 8): saved with the
    // workspace, not layout history; the last two only while the panel is a grid.
    Entry {
        id: "ui.scenes.view",
        title: &t::command_ui_scenes_view,
        tooltip: &t::command_ui_scenes_view_tooltip,
        icon: Some("grid"),
        shortcut: None,
        menu: Menu::Scene,
        kind: Kind::Picker {
            method: "ui.scenes.set_view",
            param: "view",
        },
        params: &[choice("view")],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "ui.scenes.tile_size",
        title: &t::command_ui_scenes_tile_size,
        tooltip: &t::command_ui_scenes_tile_size_tooltip,
        icon: Some("expand"),
        shortcut: None,
        menu: Menu::Scene,
        kind: Kind::Action {
            method: "ui.scenes.set_view",
        },
        params: &[choice("tile")],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "ui.scenes.double_click_air",
        title: &t::command_ui_scenes_double_click_air,
        tooltip: &t::command_ui_scenes_double_click_air_tooltip,
        icon: Some("broadcast"),
        shortcut: None,
        menu: Menu::Scene,
        kind: Kind::Toggle {
            on: "ui.scenes.set_view",
            off: "ui.scenes.set_view",
        },
        params: &[],
        checkable: true,
        fixed: &[],
    },
    Entry {
        id: "mixer.track.add",
        title: &t::command_mixer_track_add,
        tooltip: &t::command_mixer_track_add_tooltip,
        icon: Some("plus"),
        shortcut: None,
        menu: Menu::Source,
        kind: action("bus.add"),
        // Without `name`: the UI asks for it.
        params: &[target("name")],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "mixer.track.rename",
        title: &t::command_mixer_track_rename,
        tooltip: &t::command_mixer_track_rename_tooltip,
        icon: Some("pencil"),
        shortcut: None,
        menu: Menu::Source,
        kind: action("bus.set"),
        // `track` is the track's place in the Mixer; without `rename` the UI asks.
        params: &[target("track"), target("rename")],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "ui.mixer.bus_filters",
        title: &t::command_ui_mixer_bus_filters,
        tooltip: &t::command_ui_mixer_bus_filters_tooltip,
        icon: Some("filter"),
        shortcut: None,
        menu: Menu::Source,
        // Opens the Filters window of track `track`; without `track`, of the master.
        kind: action("ui.mixer.bus_filters"),
        params: &[target("track")],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "mixer.track.remove",
        title: &t::command_mixer_track_remove,
        tooltip: &t::command_mixer_track_remove_tooltip,
        icon: Some("trash"),
        shortcut: None,
        menu: Menu::Source,
        kind: action("bus.remove"),
        params: &[target("track")],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "source.sends",
        title: &t::command_source_sends,
        tooltip: &t::command_source_sends_tooltip,
        icon: Some("speaker"),
        shortcut: None,
        menu: Menu::Source,
        kind: Kind::Picker {
            method: "source.set_sends",
            param: "bus",
        },
        params: &[target("source"), choice("bus"), COLLECTION],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "ui.mixer.send_levels",
        title: &t::command_ui_mixer_send_levels,
        tooltip: &t::command_ui_mixer_send_levels_tooltip,
        icon: Some("sliders"),
        shortcut: None,
        menu: Menu::Source,
        // ADR-0170 decision 9: opens the source's card under its Mixer strip; the card
        // sets the levels with `source.set_sends`.
        kind: action("ui.mixer.send_levels"),
        params: &[target("source"), COLLECTION],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "mixer.hide_all",
        title: &t::command_mixer_hide_all,
        tooltip: &t::command_mixer_hide_all_tooltip,
        icon: Some("eye-off"),
        shortcut: None,
        menu: Menu::Source,
        kind: action("source.set_mixer_hidden"),
        params: &[],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "mixer.hide_muted",
        title: &t::command_mixer_hide_muted,
        tooltip: &t::command_mixer_hide_muted_tooltip,
        icon: Some("speaker-off"),
        shortcut: None,
        menu: Menu::Source,
        kind: action("source.set_mixer_hidden"),
        params: &[],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "mixer.unhide_all",
        title: &t::command_mixer_unhide_all,
        tooltip: &t::command_mixer_unhide_all_tooltip,
        icon: Some("eye"),
        shortcut: None,
        menu: Menu::Source,
        kind: action("source.set_mixer_hidden"),
        params: &[],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "loudness.shown.toggle",
        title: &t::command_loudness_shown_toggle,
        tooltip: &t::command_loudness_shown_toggle_tooltip,
        icon: Some("sliders"),
        shortcut: None,
        menu: Menu::Source,
        kind: Kind::Toggle {
            on: "loudness.set_enabled",
            off: "loudness.set_enabled",
        },
        params: &[],
        checkable: true,
        fixed: &[],
    },
    Entry {
        id: "loudness.reset",
        title: &t::command_loudness_reset,
        tooltip: &t::command_loudness_reset_tooltip,
        icon: Some("reset"),
        shortcut: None,
        menu: Menu::Source,
        kind: action("loudness.reset"),
        params: &[],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "source.duplicate",
        title: &t::command_source_duplicate,
        tooltip: &t::command_source_duplicate_tooltip,
        icon: Some("copy"),
        shortcut: Some("Ctrl+D"),
        menu: Menu::Source,
        kind: action("source.duplicate"),
        params: &[target("source"), COLLECTION],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "source.copy_attributes",
        title: &t::command_source_copy_attributes,
        tooltip: &t::command_source_copy_attributes_tooltip,
        icon: Some("copy"),
        shortcut: Some("Ctrl+Shift+C"),
        menu: Menu::Source,
        kind: action("source.copy_attributes"),
        params: &[target("source"), COLLECTION],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "ui.source.paste_attributes",
        title: &t::command_ui_source_paste_attributes,
        tooltip: &t::command_ui_source_paste_attributes_tooltip,
        icon: Some("import"),
        shortcut: Some("Ctrl+Shift+V"),
        menu: Menu::Source,
        kind: action("ui.source.paste_attributes"),
        params: &[target("source"), COLLECTION],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "ui.source.reset",
        title: &t::command_ui_source_reset,
        tooltip: &t::command_ui_source_reset_tooltip,
        icon: Some("reset"),
        shortcut: None,
        menu: Menu::Source,
        kind: action("ui.source.reset"),
        params: &[target("source"), COLLECTION],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "source.rename",
        title: &t::command_source_rename,
        tooltip: &t::command_source_rename_tooltip,
        icon: Some("pencil"),
        shortcut: None,
        menu: Menu::Source,
        kind: action("source.rename"),
        // Without `source`: the selected source. Without `name`: the UI asks for it.
        params: &[target("source"), target("name"), COLLECTION],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "source.reload",
        title: &t::command_source_reload,
        tooltip: &t::command_source_reload_tooltip,
        icon: Some("refresh"),
        shortcut: None,
        menu: Menu::Source,
        kind: action("source.reload"),
        params: &[target("source"), COLLECTION],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "media.next",
        title: &t::command_media_next,
        tooltip: &t::command_media_next_tooltip,
        icon: Some("chevron-right"),
        shortcut: None,
        menu: Menu::Source,
        kind: action("media.next"),
        params: &[target("source"), COLLECTION],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "media.previous",
        title: &t::command_media_previous,
        tooltip: &t::command_media_previous_tooltip,
        icon: Some("chevron-left"),
        shortcut: None,
        menu: Menu::Source,
        kind: action("media.previous"),
        params: &[target("source"), COLLECTION],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "item.move",
        title: &t::command_item_move,
        tooltip: &t::command_item_move_tooltip,
        icon: Some("chevron-up"),
        shortcut: None,
        menu: Menu::Source,
        kind: action("item.move"),
        params: &[target("item"), COLLECTION, MOVE_DIRECTION],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "item.group",
        title: &t::command_item_group,
        tooltip: &t::command_item_group_tooltip,
        icon: Some("layout"),
        shortcut: None,
        menu: Menu::Source,
        kind: action("group.create"),
        params: &[COLLECTION],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "ui.group.visible.toggle",
        title: &t::command_ui_group_visible_toggle,
        tooltip: &t::command_ui_group_visible_toggle_tooltip,
        icon: Some("eye"),
        shortcut: None,
        menu: Menu::Source,
        kind: Kind::Toggle {
            on: "ui.group.set_visible",
            off: "ui.group.set_visible",
        },
        params: &[target("group"), COLLECTION],
        checkable: true,
        fixed: &[],
    },
    Entry {
        id: "ui.group.locked.toggle",
        title: &t::command_ui_group_locked_toggle,
        tooltip: &t::command_ui_group_locked_toggle_tooltip,
        icon: Some("lock"),
        shortcut: None,
        menu: Menu::Source,
        kind: Kind::Toggle {
            on: "ui.group.set_locked",
            off: "ui.group.set_locked",
        },
        params: &[target("group"), COLLECTION],
        checkable: true,
        fixed: &[],
    },
    Entry {
        id: "ui.group.rename",
        title: &t::command_ui_group_rename,
        tooltip: &t::command_ui_group_rename_tooltip,
        icon: Some("pencil"),
        shortcut: None,
        menu: Menu::Source,
        kind: action("ui.group.rename"),
        params: &[target("group"), COLLECTION],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "ui.group.remove",
        title: &t::command_ui_group_remove,
        tooltip: &t::command_ui_group_remove_tooltip,
        icon: Some("close"),
        shortcut: None,
        menu: Menu::Source,
        kind: action("ui.group.remove"),
        params: &[target("group"), COLLECTION],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "item.ungroup",
        title: &t::command_item_ungroup,
        tooltip: &t::command_item_ungroup_tooltip,
        icon: Some("expand"),
        shortcut: None,
        menu: Menu::Source,
        kind: action("group.remove"),
        params: &[COLLECTION],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "item.align_items",
        title: &t::command_item_align_items,
        tooltip: &t::command_item_align_items_tooltip,
        icon: Some("center"),
        shortcut: None,
        menu: Menu::Source,
        kind: Kind::Picker {
            method: "item.align_items",
            param: "edge",
        },
        params: &[COLLECTION, choice("edge")],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "item.distribute",
        title: &t::command_item_distribute,
        tooltip: &t::command_item_distribute_tooltip,
        icon: Some("expand"),
        shortcut: None,
        menu: Menu::Source,
        kind: Kind::Picker {
            method: "item.distribute",
            param: "axis",
        },
        params: &[COLLECTION, choice("axis")],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "source.settings",
        title: &t::command_source_settings,
        tooltip: &t::command_source_settings_tooltip,
        icon: Some("gear"),
        shortcut: None,
        menu: Menu::Source,
        kind: action("ui.source.settings"),
        params: &[target("source"), COLLECTION],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "ui.properties.show",
        title: &t::command_ui_properties_show,
        tooltip: &t::command_ui_properties_show_tooltip,
        icon: Some("sliders"),
        shortcut: None,
        menu: Menu::Source,
        kind: action("ui.properties.show"),
        params: &[target("source"), COLLECTION, PROPERTIES_TAB],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "item.remove",
        title: &t::command_item_remove,
        tooltip: &t::command_item_remove_tooltip,
        icon: Some("close"),
        shortcut: None,
        menu: Menu::Source,
        kind: action("item.remove"),
        // Without `item`: the selected source's item in the scene (ADR-0065).
        params: &[target("item"), COLLECTION],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "source.delete",
        title: &t::command_source_delete,
        tooltip: &t::command_source_delete_tooltip,
        icon: Some("trash"),
        shortcut: None,
        menu: Menu::Source,
        kind: action("source.delete"),
        params: &[target("source"), COLLECTION],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "canvas.studio_mode.toggle",
        title: &t::command_canvas_studio_mode_toggle,
        tooltip: &t::command_canvas_studio_mode_toggle_tooltip,
        icon: Some("copy"),
        shortcut: None,
        menu: Menu::Scene,
        kind: Kind::Toggle {
            on: "canvas.set_preview",
            off: "canvas.set_preview",
        },
        params: &[],
        checkable: true,
        fixed: &[],
    },
    Entry {
        id: "collection.direct_transition",
        title: &t::command_collection_direct_transition,
        tooltip: &t::command_collection_direct_transition_tooltip,
        icon: Some("transition"),
        shortcut: None,
        menu: Menu::Scene,
        kind: Kind::Picker {
            method: "collection.set_transition",
            param: "direct_kind",
        },
        params: &[choice("direct_kind")],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "canvas.transition",
        title: &t::command_canvas_transition,
        tooltip: &t::command_canvas_transition_tooltip,
        icon: Some("transition"),
        shortcut: Some("Ctrl+Enter"),
        menu: Menu::Scene,
        kind: action("canvas.transition"),
        params: &[],
        checkable: false,
        fixed: &[],
    },
    Entry {
        id: "ui.transition.rehearse",
        title: &t::command_ui_transition_rehearse,
        tooltip: &t::command_ui_transition_rehearse_tooltip,
        icon: Some("play"),
        shortcut: None,
        menu: Menu::Scene,
        // ADR-0135 decisions 11 and 12: a UI action, no control API method.
        kind: action("ui.transition.rehearse"),
        params: &[],
        checkable: false,
        fixed: &[],
    },
];

const ENTRY_COUNT: usize = ENTRIES_MAIN.len() + entries_output::ENTRIES_OUTPUT.len();

#[allow(clippy::large_const_arrays)] // Referenced once by `ENTRIES` (single promoted slice).
const ALL_ENTRIES: [Entry; ENTRY_COUNT] = {
    let mut out = [ENTRIES_MAIN[0]; ENTRY_COUNT];
    let mut i = 0;
    while i < ENTRIES_MAIN.len() {
        out[i] = ENTRIES_MAIN[i];
        i += 1;
    }
    let mut j = 0;
    while j < entries_output::ENTRIES_OUTPUT.len() {
        out[ENTRIES_MAIN.len() + j] = entries_output::ENTRIES_OUTPUT[j];
        j += 1;
    }
    out
};

/// The built-in entries, by menu. Ids are a public contract: renaming one keeps the
/// old id as an alias for at least one major version (ADR-0050 decision 2).
pub const ENTRIES: &[Entry] = &ALL_ENTRIES;

/// The entry with id `base` (no parameters).
pub fn entry(base: &str) -> Option<&'static Entry> {
    ENTRIES.iter().find(|e| e.id == base)
}

/// A command id with its parameters: `ui.area.toggle?area=left`. The panel id grammar
/// (ADR-0017), with parameter values UTF-8, percent-encoded outside the id characters
/// and ASCII capitals (`ui.workspace.switch?name=Live%20show`; `%` escapes are written
/// in capitals). Parameters are stored sorted
/// by key, so one command has one id.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct CommandId {
    base: String,
    params: Vec<(String, String)>,
}

#[cfg(test)]
mod tests;
