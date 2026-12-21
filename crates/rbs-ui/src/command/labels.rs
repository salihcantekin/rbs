//! The icon and title an id shows: the entry's, or one that depends on a parameter.

use super::*;

/// The icon an id shows, from the design system's icon set: the entry's, or for an
/// area toggle the panel icon of its area.
pub fn icon(id: &CommandId, e: &Entry) -> Option<&'static str> {
    if let ("ui.layout.studio_rail", Some("below")) = (e.id, id.param("at")) {
        return Some("rail-below");
    }
    if let ("item.flip", Some("vertical")) = (e.id, id.param("axis")) {
        return Some("flip-v");
    }
    if let ("item.move" | "scene.move", Some(direction)) = (e.id, id.param("direction")) {
        return Some(match direction {
            "down" | "back" => "chevron-down",
            "front" => "export",
            _ => "chevron-up",
        });
    }
    if let ("ui.properties.show", Some(tab)) = (e.id, id.param("tab")) {
        return Some(match tab {
            "filters" => "sliders",
            "source" => "search",
            "audio" => "speaker",
            _ => "move",
        });
    }
    match (e.id, id.param("area")) {
        ("ui.area.toggle", Some("left")) => Some("panel-left"),
        ("ui.area.toggle", Some("right")) => Some("panel-right"),
        ("ui.area.toggle", Some("bottom")) => Some("panel-bottom"),
        _ => e.icon,
    }
}

/// The icon a picker's choice shows. Empty while the choice is the current one, so
/// the checkmark takes the icon's place (spec, "Icons").
pub fn choice_icon(id: &CommandId, checked: bool) -> Option<&'static str> {
    if checked {
        return None;
    }
    let name = match id.base() {
        "source.add" => match id.param("kind") {
            Some("screen") => "monitor",
            Some("window") => "window",
            Some("application") => "windows",
            Some("camera") => "camera",
            Some("audio_input") => "mic",
            Some("system_audio") | Some("application_audio") => "speaker",
            // As the Sources rows show them (`source_icon`).
            Some("image") | Some("slideshow") => "image",
            Some("media") => "film",
            Some("color") => "palette",
            Some("browser") => "window",
            Some("text") => "text",
            Some("existing") => "copy",
            // Network receivers (ADR-0229, ADR-0275); SRT is added by its type id.
            Some("ndi") | Some("org.rbs.source.srt") => "globe",
            _ => "plus",
        },
        "source.monitor" => match id.param("monitor") {
            Some("off") => "headphones-off",
            _ => "headphones",
        },
        "ui.mixer.orientation" => "layout",
        "ui.scenes.view" => match id.param("view") {
            Some("grid") => "grid",
            _ => "menu",
        },
        "ui.theme.select" => "palette",
        "ui.experience.select" => "sliders",
        "ui.density.select" => "layout",
        "ui.workspace.select" => "layout",
        "ui.panel.select" => "window",
        "ui.panel.move" => "move",
        "scene.select" => "image",
        "profile.select" => "sliders",
        "collection.select" => "folder",
        "item.rotate" => match id.param("degrees") {
            Some("-90") => "rotate-ccw",
            _ => "rotate-cw",
        },
        "item.fit" => "fit",
        "item.align" => "center",
        "item.flip" => match id.param("axis") {
            Some("vertical") => "flip-v",
            _ => "flip-h",
        },
        "item.reset_transform" => "reset",
        "filter.add" => "plus",
        _ => {
            return entry(id.base()).and_then(|e| icon(id, e));
        }
    };
    Some(name)
}

/// Whether a toolbar shows the id as its icon alone in every style: the area toggles
/// and Settings, whose icons say what they are (the title stays the accessible name
/// and tooltip).
pub fn icon_only(id: &CommandId) -> bool {
    matches!(
        id.base(),
        "ui.area.toggle" | "ui.settings.open" | "canvas.vertical_preview.toggle"
    )
}

/// The title an id shows: the entry's, with the area named for area toggles, the
/// panel for maximize and the position for `scene.position`.
pub fn title(id: &CommandId, e: &Entry) -> String {
    use crate::text::catalogue::command::entry as t;
    use crate::text::{Message, show, show_entry};
    if let ("item.move", Some(direction)) = (e.id, id.param("direction")) {
        return match direction {
            "front" => show_entry(&t::command_item_move_front),
            "up" => show_entry(&t::command_item_move_up),
            "down" => show_entry(&t::command_item_move_down),
            "back" => show_entry(&t::command_item_move_back),
            _ => e.title_text(),
        };
    }
    if let ("scene.move", Some(direction)) = (e.id, id.param("direction")) {
        return match direction {
            "front" => show_entry(&t::command_scene_move_front),
            "up" => show_entry(&t::command_scene_move_up),
            "down" => show_entry(&t::command_scene_move_down),
            "back" => show_entry(&t::command_scene_move_back),
            _ => e.title_text(),
        };
    }
    if let ("scene.duplicate", Some("copied")) = (e.id, id.param("sources")) {
        return show_entry(&t::command_scene_duplicate_copied);
    }
    if let ("ui.properties.show", Some(tab)) = (e.id, id.param("tab")) {
        return match tab {
            "filters" => show_entry(&t::command_properties_show_filters),
            "source" => show_entry(&t::command_properties_show_source),
            "audio" => show_entry(&t::command_properties_show_audio),
            "transform" => show_entry(&t::command_properties_show_transform),
            _ => e.title_text(),
        };
    }
    if let ("ui.settings.open", Some("settings.audio.loudness")) = (e.id, id.param("setting")) {
        return show_entry(&t::command_settings_open_loudness);
    }
    // The vertical picture's panel: closing it only hides the picture, the vertical
    // output stays (its own item, Remove vertical output, follows in the panel menu).
    if let ("ui.panel.close", Some(VERTICAL_PANEL)) = (e.id, id.param("id")) {
        return show_entry(&t::command_panel_close_vertical);
    }
    if let ("scene.position", Some(n)) = (e.id, id.param("n")) {
        return show(&Message::command_scene_position_at(n));
    }
    if let ("output.with_vertical", Some(kind)) = (e.id, id.param("kind")) {
        return match kind {
            "record" => show_entry(&t::command_output_with_vertical_record),
            "stream" => show_entry(&t::command_output_with_vertical_stream),
            _ => e.title_text(),
        };
    }
    match (e.id, id.param("at")) {
        ("ui.layout.studio_rail", Some("between")) => {
            return show_entry(&t::command_studio_rail_between);
        }
        ("ui.layout.studio_rail", Some("below")) => {
            return show_entry(&t::command_studio_rail_below);
        }
        _ => {}
    }
    match (e.id, id.param("area")) {
        ("ui.area.toggle", Some("left")) => show_entry(&t::command_area_toggle_left),
        ("ui.area.toggle", Some("right")) => show_entry(&t::command_area_toggle_right),
        ("ui.area.toggle", Some("bottom")) => show_entry(&t::command_area_toggle_bottom),
        _ => match (e.id, id.param("id").and_then(|p| PanelId::parse(p).ok())) {
            ("ui.panel.maximize", Some(p)) => {
                let name = built_in(&p).map_or_else(|| p.as_str().to_owned(), |i| i.title_text());
                show(&Message::command_panel_maximize(name))
            }
            // One panel of the Panels picker, as a context menu offers it.
            ("ui.panel.select", Some(p)) => {
                built_in(&p).map_or_else(|| p.as_str().to_owned(), |i| i.title_text())
            }
            _ => e.title_text(),
        },
    }
}
