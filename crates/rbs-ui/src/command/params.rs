//! The parameters the built-in entries take, split out of `command.rs` for its size.

use super::{Entry, Kind, Menu, Param, ParamType};

pub(super) const PANEL_ID: Param = Param {
    name: "id",
    ty: ParamType::Text,
    required: true,
};

/// The canvas whose program a projector shows (ADR-0125 decision 1).
pub(super) const PROJECTOR_CANVAS: Param = Param {
    name: "canvas",
    ty: ParamType::OneOf(&["main", "vertical"]),
    required: true,
};

pub(super) const AREA: Param = Param {
    name: "area",
    ty: ParamType::OneOf(&["left", "right", "bottom"]),
    required: true,
};

/// The Settings section to show; without it the window opens where it was, or General.
pub(super) const SECTION: Param = Param {
    name: "section",
    ty: ParamType::OneOf(&SETTINGS_SECTIONS),
    required: false,
};

/// The place to show in the Settings window (spec `settings-search.md`): a key of the
/// settings index (`crate::settings_index`), shown in `section` when given, else in
/// its first section.
pub(super) const SETTING: Param = Param {
    name: "setting",
    ty: ParamType::Text,
    required: false,
};

/// The command whose row the Shortcuts section shows (spec `settings-search.md`): a
/// registry entry id without parameters.
pub(super) const COMMAND: Param = Param {
    name: "command",
    ty: ParamType::Text,
    required: false,
};

/// The sections of the Settings window, as `ui.settings.open {section}` names them,
/// in the order of the window's section list.
pub const SETTINGS_SECTIONS: [&str; 16] = [
    "general",
    "audio",
    "appearance",
    "shortcuts",
    "permissions",
    "add_ons",
    "advanced",
    "video",
    "global_sources",
    "recording",
    "stream",
    "virtual_camera",
    "remote_control",
    "ai_tools",
    "automation",
    "guests",
];

/// A picker's choice: optional, because the bare picker id opens the list.
pub(super) const fn choice(name: &'static str) -> Param {
    Param {
        name,
        ty: ParamType::Text,
        required: false,
    }
}

/// A parameter that names what the command acts on (or the text it needs); without
/// it the command acts on the selection, or the UI asks.
pub(super) const fn target(name: &'static str) -> Param {
    Param {
        name,
        ty: ParamType::Text,
        required: false,
    }
}

/// The scene collection a targeted id was made in: scene, source and item ids are
/// unique only within one, so an id that names one runs nothing while another
/// collection is in use (as `scene.select`'s, ADR-0060).
pub(super) const COLLECTION: Param = target("collection");

/// The canvas an item edit changes (protocol 1.44): `vertical` edits the item's own
/// layout on the vertical canvas. Without it the menu bar's entries edit the canvas
/// Properties shows; the vertical picture's right-click menu sets it.
pub(super) const CANVAS: Param = Param {
    name: "canvas",
    ty: ParamType::OneOf(&["main", "vertical"]),
    required: false,
};

/// A vertical canvas side in pixels (`canvas.vertical_size`).
pub(super) const fn side(name: &'static str) -> Param {
    Param {
        name,
        ty: ParamType::Text,
        required: true,
    }
}

/// The mirror axis of `item.flip`.
pub(super) const FLIP_AXIS: Param = Param {
    name: "axis",
    ty: ParamType::OneOf(&["horizontal", "vertical"]),
    required: true,
};

/// Whether `scene.duplicate` shares the sources or copies them (ADR-0133 decision 4).
pub(super) const DUPLICATE_SOURCES: Param = Param {
    name: "sources",
    ty: ParamType::OneOf(&["shared", "copied"]),
    required: false,
};

/// Which way `item.move` / `scene.move` steps in order (front/back: protocol 1.36).
pub(super) const MOVE_DIRECTION: Param = Param {
    name: "direction",
    ty: ParamType::OneOf(&["up", "down", "front", "back"]),
    required: true,
};

/// Which Properties tab `ui.properties.show` opens (ADR-0084 Source category).
pub(super) const PROPERTIES_TAB: Param = Param {
    name: "tab",
    ty: ParamType::OneOf(&["transform", "filters", "audio", "source"]),
    required: true,
};

/// The output kind of `output.with_vertical` (ADR-0111).
pub(super) const OUTPUT_KIND: Param = Param {
    name: "kind",
    ty: ParamType::OneOf(&["record", "stream"]),
    required: true,
};

/// A View menu picker whose choices come from the shell's state: the one parameter
/// (`params`' last) takes the choice's value.
pub(super) const fn view_picker(
    id: &'static str,
    title: &'static str,
    tooltip: &'static str,
    icon: &'static str,
    method: &'static str,
    params: &'static [Param],
) -> Entry {
    let param = params[params.len() - 1].name;
    Entry {
        id,
        title,
        tooltip,
        icon: Some(icon),
        shortcut: None,
        menu: Menu::View,
        kind: Kind::Picker { method, param },
        params,
        checkable: false,
        fixed: &[],
    }
}

/// The Preview panel's view picker (ADR-0226, ADR-0228).
pub(super) const PREVIEW_GUIDE: Entry = view_picker(
    "ui.preview.guide",
    "Guides",
    "Draw safe areas, a 3 x 3 grid or centre lines over the preview; they are never in the output",
    "grid",
    "ui.preview.toggle_guide",
    &[choice("guide")],
);

/// The Preview panel's view picker (ADR-0226, ADR-0228).
pub(super) const PREVIEW_ZOOM: Entry = view_picker(
    "ui.preview.zoom",
    "Zoom",
    "Show the picture larger than the panel: 50 %, 100 % or 200 % of the canvas, or fit it whole; Ctrl or Cmd with the wheel zooms, the wheel moves",
    "fit",
    "ui.preview.set_zoom",
    &[choice("zoom")],
);
