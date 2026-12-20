//! The view entries of the Preview and projector menus (ADR-0125, ADR-0226): a
//! projector's window size and the preview's view guides.

use super::text::{Message, m, show, show_entry};
use rbs_ui::command::CommandId;
use rbs_ui::projector::ProjectorSize;

use super::{Run, Shown};

/// The `ui.projector.size` value that puts a projector full screen on a display; the
/// display's name follows.
const FULL_SCREEN_ON: &str = "display:";

/// The commands this module answers for.
pub(super) fn owns(base: &str) -> bool {
    matches!(
        base,
        "ui.projector.size" | "ui.preview.guide" | "ui.preview.zoom"
    )
}

/// The choices of `ui.projector.size` and `ui.preview.guide`: title, value, checked.
pub(super) fn choices(state: &Shown<'_>, id: &CommandId) -> Vec<(String, String, bool)> {
    if id.base() == "ui.preview.guide" {
        let g = state.studio.guides();
        return vec![
            (show_entry(&m::menu_safe_areas), "safe".to_owned(), g.safe),
            (show_entry(&m::menu_grid_3x3), "grid".to_owned(), g.grid),
            (
                show_entry(&m::menu_centre_lines),
                "centre".to_owned(),
                g.centre,
            ),
            (
                show_entry(&m::menu_align_to_other_sources),
                "align".to_owned(),
                !g.align_off,
            ),
        ];
    }
    if id.base() == "ui.preview.zoom" {
        let z = state.studio.zoom_choice();
        return [
            (show_entry(&m::menu_fit), "fit"),
            ("50 %".to_owned(), "50"),
            ("100 %".to_owned(), "100"),
            ("200 %".to_owned(), "200"),
        ]
        .into_iter()
        .map(|(t, v)| (t, v.to_owned(), z == v))
        .collect();
    }
    let Ok(p) = state.projector_window(id) else {
        return Vec::new();
    };
    let window = p.fullscreen.is_none();
    let mut out = vec![
        (
            show_entry(&m::menu_window),
            "window".to_owned(),
            window && p.size == ProjectorSize::Window,
        ),
        (
            show_entry(&m::menu_exact_pixels),
            "exact".to_owned(),
            window && p.size == ProjectorSize::Exact,
        ),
    ];
    // Fixed window sizes (ADR-0226): the canvas's shape, cut down to the display.
    for (title, long) in [("720p", 1280), ("1080p", 1920), ("4K", 3840)] {
        out.push((
            title.to_owned(),
            format!("long:{long}"),
            window && p.size == ProjectorSize::Long(long),
        ));
    }
    out.push((
        show_entry(&m::menu_canvas_size),
        "canvas".to_owned(),
        window && p.size == ProjectorSize::Canvas,
    ));
    out.push((
        show_entry(&m::menu_fill_screen),
        "fill".to_owned(),
        window && p.size == ProjectorSize::Fill,
    ));
    out.extend(state.displays.iter().map(|d| {
        (
            show(&Message::menu_full_screen_on(d.as_str())),
            format!("{FULL_SCREEN_ON}{d}"),
            p.fullscreen.as_deref() == Some(d),
        )
    }));
    out
}

/// What a choice of `ui.projector.size` or `ui.preview.guide` runs: a window size
/// (`window`, `exact`, `canvas`, `fill`, `long:<side>`), full screen on a display, or
/// one view guide (`safe`, `grid`, `centre`) or `align`.
pub(super) fn picked(id: &CommandId, value: &str) -> Option<Run> {
    if id.base() == "ui.preview.guide" {
        return matches!(value, "safe" | "grid" | "centre" | "align")
            .then(|| Run::PreviewView(value.to_owned()));
    }
    if id.base() == "ui.preview.zoom" {
        return matches!(value, "fit" | "50" | "100" | "200")
            .then(|| Run::PreviewView(value.to_owned()));
    }
    let canvas = Shown::projector_canvas(id)?;
    let size = |s| Some(Run::ProjectorSize(canvas, s, None));
    match value {
        "window" => size(ProjectorSize::Window),
        "exact" => size(ProjectorSize::Exact),
        "canvas" => size(ProjectorSize::Canvas),
        "fill" => size(ProjectorSize::Fill),
        v if v.starts_with("long:") => {
            let long = v.strip_prefix("long:")?.parse::<u32>().ok()?;
            (2..=7680).contains(&long).then_some(Run::ProjectorSize(
                canvas,
                ProjectorSize::Long(long),
                None,
            ))
        }
        v => Some(Run::ProjectorSize(
            canvas,
            ProjectorSize::Window,
            Some(v.strip_prefix(FULL_SCREEN_ON)?.to_owned()),
        )),
    }
}
