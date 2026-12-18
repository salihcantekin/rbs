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
//! Not yet: titles and tooltips are English text until the UI has Fluent messages
//! (ADR-0050 decision 1). Icons name the design system's icon set; an area toggle's
//! icon depends on its area (see [`icon`]).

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
    MAX_SEARCH_RESULTS, SETTINGS_SEARCH_ROOM, search, settings_hit_title, settings_section_title,
};
pub use state::CommandState;

use crate::panel::{PanelId, built_in};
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
    pub fn title(self) -> &'static str {
        match self {
            Menu::File => "File",
            Menu::Edit => "Edit",
            Menu::View => "View",
            Menu::Scene => "Scene",
            Menu::Source => "Source",
            Menu::Output => "Output",
            Menu::Tools => "Tools",
            Menu::Window => "Window",
            Menu::Help => "Help",
        }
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
    /// Title in menus, the palette and toolbar buttons with text.
    pub title: &'static str,
    /// Longer text for tooltips and the palette.
    pub tooltip: &'static str,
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

const fn action(method: &'static str) -> Kind {
    Kind::Action { method }
}

/// File, Edit, View, Scene and Source entries; concatenated with
/// [`entries_output::ENTRIES_OUTPUT`] into [`ENTRIES`].
const ENTRIES_MAIN: &[Entry] = &[
    Entry {
        id: "profile.select",
        title: "Output profile",
        tooltip: "Use another output profile: its recording and stream settings",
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
        title: "Scene collection",
        tooltip: "Run another scene collection: its canvases, scenes and sources",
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
        title: "New output profile...",
        tooltip: "Make a output profile with default settings and use it",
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
        title: "Duplicate output profile...",
        tooltip: "Make a copy of the output profile in use and use the copy",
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
        title: "Rename output profile...",
        tooltip: "Rename the output profile in use",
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
        title: "Import output profile...",
        tooltip: "Read a output profile from a file",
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
        title: "Export output profile...",
        tooltip: "Write the output profile in use to a file",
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
        title: "Delete output profile...",
        tooltip: "Delete the output profile in use; it cannot be undone",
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
        title: "New scene collection...",
        tooltip: "Make a scene collection with default settings and use it",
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
        title: "Duplicate scene collection...",
        tooltip: "Make a copy of the scene collection in use and use the copy",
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
        title: "Rename scene collection...",
        tooltip: "Rename the scene collection in use",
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
        title: "Import scene collection...",
        tooltip: "Read a scene collection from a file",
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
        title: "Import from OBS...",
        tooltip: "Bring an OBS scene collection and profile in as new ones (ADR-0131)",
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
        title: "Add sample scenes...",
        tooltip: "Add the sample scene collections and output profiles that came with RBS (ADR-0227)",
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
        title: "Export scene collection...",
        tooltip: "Write the scene collection in use to a file",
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
        title: "Delete scene collection...",
        tooltip: "Delete the scene collection in use; it cannot be undone",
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
        title: "Add filter",
        tooltip: "Add a filter to a source: a picture filter, or for a source with only sound an audio filter",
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
        title: "Live filter",
        tooltip: "Turn a live setting of a filter on or off, such as the zoom of Pointer zoom",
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
        title: "Settings",
        tooltip: "Open the Settings window",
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
        title: "Undo",
        tooltip: "Undo the last change to the scenes",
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
        title: "Redo",
        tooltip: "Redo the last undone change to the scenes",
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
        title: "Workspace",
        tooltip: "Switch to another workspace",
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
        title: "Area",
        tooltip: "Show or hide an area of the window",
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
        title: "Hide side panels",
        tooltip: "Hide the left, right and bottom areas",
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
        title: "Show side panels",
        tooltip: "Show the left, right and bottom areas",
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
        title: "Reset panel sizes",
        tooltip: "Give every area and panel its default size",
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
        title: "Save changes",
        tooltip: "Write this workspace's layout and toolbar to its file now",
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
        title: "Save as new...",
        tooltip: "Save this layout and toolbar as a new workspace and switch to it",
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
        title: "Lock layout",
        tooltip: "Refuse layout changes made with the pointer until it is unlocked",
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
        title: "Undo layout change",
        tooltip: "Undo the last change to the layout",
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
        title: "Redo layout change",
        tooltip: "Redo the layout change that was undone",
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
        title: "Reset workspace",
        tooltip: "Put this workspace's default layout and toolbar back",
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
        title: "Transition rail width",
        tooltip: "Set the width in pixels of the Transition rail between Preview and Program",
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
        title: "Transition rail",
        tooltip: "Put the Transition rail between or below Preview and Program",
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
        title: "Open projector",
        tooltip: "Show the program in a window of its own, to share in a video call or put on another display",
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
        "Window size",
        "Size the projector freely, to a fixed size, to the canvas or the screen, or full screen on a display",
        "fit",
        "ui.projector.set_size",
        &[PROJECTOR_CANVAS, choice("size")],
    ),
    params::PREVIEW_GUIDE,
    params::PREVIEW_ZOOM,
    Entry {
        id: "ui.projector.shared",
        title: "Shared size",
        tooltip: "The size a video call or screen recorder receives from the projector",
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
        title: "Close projector",
        tooltip: "Close the projector window",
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
        title: "Reset toolbar",
        tooltip: "Put the workspace's default toolbar back",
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
        title: "Theme",
        tooltip: "Switch to another theme",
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
        title: "Settings shown",
        tooltip: "Show the settings of Simple, Standard or Pro",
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
        "Spacing",
        "Use regular, compact or roomy spacing",
        "layout",
        "ui.density.switch",
        &[choice("density")],
    ),
    Entry {
        id: "ui.theme.reload",
        title: "Reload themes",
        tooltip: "Read the theme files again and apply them",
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
        title: "Vertical preview",
        tooltip: "Show or hide the vertical canvas's picture",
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
        title: "Panels",
        tooltip: "Open a panel, or close it if it is open",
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
    Entry {
        id: "ui.panel.maximize",
        title: "Maximize",
        tooltip: "Show a panel over the whole window, or restore the layout",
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
        title: "Collapse",
        tooltip: "Fold the tab stack that holds a panel to its tab row, or unfold it",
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
        title: "Auto-hide to the edge",
        tooltip: "Hide the tab stack that holds a panel at the edge until it is needed",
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
        title: "Full window height",
        tooltip: "Let the side area that holds a panel run the whole height of the window, down beside the bottom area",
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
        title: "Move to",
        tooltip: "Move a panel to an edge of its window or to the next tab stack",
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
        title: "Float in its own window",
        tooltip: "Show a panel in its own window, or dock its window back",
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
        title: "Close",
        tooltip: "Close a panel",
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
        title: "Scene",
        tooltip: "Put a scene on air",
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
        title: "Scene at position",
        tooltip: "Put the scene at this position in the Scenes panel on air",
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
        title: "Next scene",
        tooltip: "Put the scene after the one on air on air",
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
        title: "Previous scene",
        tooltip: "Put the scene before the one on air on air",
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
        title: "Add scene",
        tooltip: "Add an empty scene after the others",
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
        title: "Duplicate scene",
        tooltip: "Copy the scene with the same sources and layouts",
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
        title: "Rename scene",
        tooltip: "Give the scene another name",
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
        title: "Transition into this scene…",
        tooltip: "Choose how the program changes to this scene; Default uses the scene collection's transition",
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
        title: "Move",
        tooltip: "Move the scene up or down in the scene list",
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
        title: "Delete scene",
        tooltip: "Remove the scene; its sources stay in the scene collection",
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
        title: "Active",
        tooltip: "An inactive scene is skipped by Next, Previous and the number keys; it can still be chosen",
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
        title: "Own levels",
        tooltip: "Let the scene keep its own volumes and mutes; off goes back to the sources' own",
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
        title: "Use the source's level",
        tooltip: "Remove the scene's own level for the source; the source's own level is heard",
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
        title: "Add source",
        tooltip: "Add a screen, window, camera or audio source to the scene",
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
        title: "Active",
        tooltip: "Deactivate releases the device. Hide only takes the picture off the scene, and showing it again is immediate",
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
        title: "Visible",
        tooltip: "Show or hide the source in the scene",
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
        title: "Show now",
        tooltip: "Draw a hidden source for its show duration, without changing the eye or undo",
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
        title: "Show duration",
        tooltip: "How long Show draws this source while it is hidden, from 1 ms to 10 minutes",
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
        title: "Locked",
        tooltip: "Lock the source's picture so the preview does not select, move or resize it",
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
        title: "Flip",
        tooltip: "Mirror the source's picture on the canvas, as you see it",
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
        title: "Rotate",
        tooltip: "Turn the source's picture by a quarter or half circle",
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
        title: "Fit to canvas",
        tooltip: "Fit, fill or stretch the source's picture to the canvas",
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
        title: "Center",
        tooltip: "Center the source's picture on the canvas",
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
        title: "Reset transform",
        tooltip: "Undo flips and rotation and show the picture at its own size",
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
        title: "Muted",
        tooltip: "Mute or unmute the source's sound",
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
        title: "Hidden from Mixer",
        tooltip: "Keep the source out of the Mixer; it is still heard",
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
        title: "Monitor",
        tooltip: "Hear the source on the monitor: off, with the outputs, or on the monitor only",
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
        title: "Solo in monitor",
        tooltip: "While any source is soloed, the monitor plays only soloed sources; the outputs are unchanged",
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
        title: "Mixer layout",
        tooltip: "Arrange the Mixer in rows, in columns, or by the panel's shape",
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
        title: "Scenes view",
        tooltip: "Show the scenes as a list, or as a grid of large pictures",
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
        title: "Tile size…",
        tooltip: "How large the scenes grid draws each scene",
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
        title: "Double-click puts on air",
        tooltip: "In the Scenes panel, a double-click on a scene puts it on air at once (in studio mode it runs the transition); off, a double-click renames it",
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
        title: "Add track",
        tooltip: "Add a mix beside Master that sources can send to, for a recording's extra audio tracks or the stream",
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
        title: "Rename track",
        tooltip: "Give the track another name; the recording and stream settings follow",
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
        title: "Filters…",
        tooltip: "Compressor, limiter, EQ and other audio filters on this mix; Master's change everything that hears the main mix",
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
        title: "Remove track",
        tooltip: "Remove the track and the sends to it; refused while a recording or stream setting uses it",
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
        title: "Send to tracks",
        tooltip: "Which mixes the source is heard in: Master and each track",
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
        title: "Send levels…",
        tooltip: "How loud the source is in Master and in each track",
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
        title: "Hide all in Mixer",
        tooltip: "Keep every source out of the Mixer; they are still heard",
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
        title: "Hide muted in Mixer",
        tooltip: "Keep the muted sources out of the Mixer",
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
        title: "Show all in Mixer",
        tooltip: "Bring every hidden source back into the Mixer",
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
        title: "Show loudness",
        tooltip: "Measure the master mix in LUFS and show it on the Master strip",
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
        title: "Reset loudness",
        tooltip: "Start the integrated loudness, range and true peak again from now",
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
        title: "Duplicate source",
        tooltip: "Make an independent copy of the source above it, with its own settings",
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
        title: "Copy attributes",
        tooltip: "Remember the source's settings to paste chosen parts onto other sources",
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
        title: "Paste attributes…",
        tooltip: "Choose which copied settings to paste onto which sources",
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
        title: "Reset source…",
        tooltip: "Choose which of the source's settings go back to their defaults",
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
        title: "Rename source",
        tooltip: "Give the source another name",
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
        title: "Reload source",
        tooltip: "Open the source again, for a window that was closed and opened again or a device that came back",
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
        title: "Next picture",
        tooltip: "Show the slide show's next picture with its transition",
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
        title: "Previous picture",
        tooltip: "Show the slide show's previous picture with its transition",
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
        title: "Move",
        tooltip: "Move the source among the layers: forward, back, to the front or to the back",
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
        title: "Group",
        tooltip: "Group the selected sources so they move, resize, hide and lock together",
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
        title: "Visible",
        tooltip: "Show or hide every source of the group in the scene",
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
        title: "Locked",
        tooltip: "Lock the pictures of the whole group so the preview does not select, move or resize them",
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
        title: "Rename group",
        tooltip: "Give the group another name",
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
        title: "Remove from scene",
        tooltip: "Remove every source of the group from this scene; a source is deleted only when no other scene has it",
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
        title: "Ungroup",
        tooltip: "Dissolve the group of the selected source; its sources stay where they are",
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
        title: "Align",
        tooltip: "Line the selected sources up on their left, right, top or bottom edge or on a centre line",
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
        title: "Distribute",
        tooltip: "Spread three or more selected sources so the gaps between them are equal",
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
        title: "Source settings…",
        tooltip: "Open the Source settings window for this source (mode, frame rate, cursor)",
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
        title: "Properties",
        tooltip: "Open the Properties panel on a tab of the selected source",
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
        title: "Remove from scene",
        tooltip: "Remove the source from this scene; it is deleted only when no other scene has it",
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
        title: "Delete source",
        tooltip: "Delete the source from the scene collection",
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
        title: "Studio mode",
        tooltip: "Prepare the next scene in Preview while Program stays on air",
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
        title: "Transition outside studio mode",
        tooltip: "How the picture changes when you switch scenes while studio mode is off",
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
        title: "Transition",
        tooltip: "Put the preview scene on air (studio mode)",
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
        title: "Rehearse on Preview",
        tooltip: "Play the transition on the Preview picture only; nothing goes on air",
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
