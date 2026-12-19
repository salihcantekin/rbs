//! The Scenes panel's view entries (ADR-0251): List or Grid, the grid's tile size and
//! the opt-in "Double-click puts on air" switch. All three are view state kept in the
//! workspace's `panel_options."rbs.scenes"`, not layout history.

use super::text::{m, show_entry};
use rbs_ui::ScenesView;
use rbs_ui::command::CommandId;

use super::{Run, Shown};

/// The commands this module answers for.
pub(super) fn owns(base: &str) -> bool {
    matches!(
        base,
        "ui.scenes.view" | "ui.scenes.tile_size" | "ui.scenes.double_click_air"
    )
}

/// The choices of `ui.scenes.view`: title, value, checked.
pub(super) fn choices(state: &Shown<'_>) -> Vec<(String, String, bool)> {
    let now = state.workspace.scenes_view();
    [
        (ScenesView::List, show_entry(&m::menu_list)),
        (ScenesView::Grid, show_entry(&m::menu_grid)),
    ]
    .into_iter()
    .map(|(v, title)| (title.to_owned(), v.name().to_owned(), v == now))
    .collect()
}

/// Whether the double-click switch is on; the other two are not toggles.
pub(super) fn checked(state: &Shown<'_>, id: &CommandId) -> bool {
    id.base() == "ui.scenes.double_click_air" && state.workspace.scenes_double_click_air()
}

/// The view picker and the double-click switch always show (the list honours the
/// switch too, owner 2026-12-16); Tile size only while the Scenes panel shows the
/// grid (ADR-0251 decision 1).
pub(super) fn applies(state: &Shown<'_>, id: &CommandId) -> bool {
    id.base() != "ui.scenes.tile_size" || state.workspace.scenes_view() == ScenesView::Grid
}

/// What a pick of `ui.scenes.view` runs.
pub(super) fn picked(value: &str) -> Option<Run> {
    Some(Run::ScenesView {
        view: Some(ScenesView::parse(value)?),
        tile: None,
        double_click_air: None,
    })
}

/// What Tile size and the double-click switch run: `ui.scenes.tile_size?tile=N` sets
/// the size (clamped by the workspace), a bare one opens the slider popover.
pub(super) fn run(id: &CommandId, on: bool) -> Option<Run> {
    match id.base() {
        "ui.scenes.tile_size" => Some(match id.param("tile") {
            Some(t) => Run::ScenesView {
                view: None,
                tile: Some(t.parse().ok()?),
                double_click_air: None,
            },
            None => Run::OpenScenesTileSize,
        }),
        "ui.scenes.double_click_air" => Some(Run::ScenesView {
            view: None,
            tile: None,
            double_click_air: Some(!on),
        }),
        _ => None,
    }
}
