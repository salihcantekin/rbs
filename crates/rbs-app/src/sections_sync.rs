//! The view state every window's `Sections` global carries: open and closed sections,
//! the Mixer's layout (ADR-0083) and the Scenes panel's view (ADR-0251). Split from
//! `main.rs`.

use slint::ComponentHandle;

use crate::section_keys::section_key;
use crate::settings_sections::SETTINGS_SECTIONS;
use crate::ui::Sections;
use crate::{App, Ctx};

/// Pushes the open/closed sections, the Mixer's layout and the Scenes panel's view to
/// every window that shows them.
pub(crate) fn sync(app: &mut App) {
    // A window made since the last sync may have asked while the app was busy and
    // kept a default: a new number makes every window ask again.
    let windows = 1
        + app.floats.len()
        + usize::from(app.settings.is_some())
        + usize::from(app.source_settings.is_some());
    if app.sections_shown != app.session.workspace().closed_sections
        || app.sections_windows != windows
    {
        app.sections_shown = app.session.workspace().closed_sections.clone();
        app.sections_windows = windows;
        app.sections_rev += 1;
    }
    let rev = app.sections_rev;
    let view = View::of(app);
    view.push(&app.main.global::<Sections>(), rev);
    for f in &app.floats {
        view.push(&f.window.global::<Sections>(), rev);
    }
    if let Some(w) = &app.settings {
        w.global::<Sections>().set_rev(rev);
    }
    if let Some(w) = &app.source_settings {
        w.global::<Sections>().set_rev(rev);
    }
}

/// Asks the Scenes grid to open its Tile size slider (`ui.scenes.tile_size`): a new
/// number opens it in the window that shows the panel.
pub(crate) fn ask_scenes_tile(app: &App) {
    let ask = |g: Sections<'_>| g.set_scenes_tile_ask(g.get_scenes_tile_ask().wrapping_add(1));
    ask(app.main.global::<Sections>());
    for f in &app.floats {
        ask(f.window.global::<Sections>());
    }
}

/// The grid's slider and Ctrl/Cmd+wheel set the tile size (ADR-0251 decision 1).
pub(crate) fn install(g: &Sections<'_>, ctx: &Ctx) {
    let c = ctx.clone();
    g.on_set_scenes_tile(move |tile| {
        let Ok(tile) = u32::try_from(tile) else {
            return;
        };
        c.update(move |app: &mut App| {
            if app.session.workspace().scenes_tile() != tile {
                app.session.set_scenes_view(None, Some(tile), None);
                app.changed();
            }
        });
    });
}

/// The view values one window's `Sections` global shows.
struct View {
    /// 0 auto (by the panel's shape), 1 rows, 2 columns.
    orientation: i32,
    scene_share: f32,
    /// 0 list, 1 grid.
    scenes: i32,
    tile: f32,
    double_click_air: bool,
}

impl View {
    fn of(app: &App) -> Self {
        let ws = app.session.workspace();
        Self {
            orientation: match ws.mixer_orientation() {
                rbs_ui::MixerOrientation::Auto => 0,
                rbs_ui::MixerOrientation::Rows => 1,
                rbs_ui::MixerOrientation::Columns => 2,
            },
            scene_share: ws.mixer_scene_share(),
            scenes: match ws.scenes_view() {
                rbs_ui::ScenesView::List => 0,
                rbs_ui::ScenesView::Grid => 1,
            },
            // A tile size is a whole number of logical pixels, at most 400.
            tile: u16::try_from(ws.scenes_tile()).map_or(0.0, f32::from),
            double_click_air: ws.scenes_double_click_air(),
        }
    }

    fn push(&self, g: &Sections<'_>, rev: i32) {
        g.set_rev(rev);
        g.set_mixer_orientation(self.orientation);
        g.set_mixer_scene_share(self.scene_share);
        g.set_scenes_view(self.scenes);
        g.set_scenes_tile(self.tile);
        g.set_scenes_double_click_air(self.double_click_air);
    }
}

/// The ids in a comma-separated list of sections (Properties' Collapse all).
pub(crate) fn fold_ids(ids: &str) -> impl Iterator<Item = &str> {
    ids.split(',').map(str::trim).filter(|id| !id.is_empty())
}

/// A list of sections for Collapse all / Expand all: 0 none, 1 some are open, 2 all
/// are closed.
pub(crate) fn fold_state(ids: &str, closed: impl Fn(&str) -> bool) -> i32 {
    let mut any = false;
    for id in fold_ids(ids) {
        if !closed(id) {
            return 1;
        }
        any = true;
    }
    if any { 2 } else { 0 }
}

/// Connects one window's `Sections` global to the workspace's closed sections.
pub(crate) fn install_sections(g: &Sections<'_>, ctx: &Ctx) {
    // Pure: Slint asks again when `rev` changes; while the app is busy the section is open.
    let c = ctx.clone();
    g.on_closed(move |id, _rev| {
        let (key, listed_is_closed) = section_key(id.as_str());
        c.app
            .try_borrow()
            // Busy (never at render time): the section's default.
            .map_or(!listed_is_closed, |app| {
                app.session.workspace().section_closed(&key) == listed_is_closed
            })
    });
    let c = ctx.clone();
    g.on_group_state(move |prefix, _rev| {
        c.app.try_borrow().map_or(0, |app| {
            let ws = app.session.workspace();
            let mut cards = SETTINGS_SECTIONS
                .iter()
                .filter(|id| id.starts_with(prefix.as_str()));
            match cards.next() {
                None => 0,
                Some(_)
                    if SETTINGS_SECTIONS
                        .iter()
                        .filter(|id| id.starts_with(prefix.as_str()))
                        .all(|id| ws.section_closed(id)) =>
                {
                    2
                }
                Some(_) => 1,
            }
        })
    });
    let c = ctx.clone();
    g.on_set_group(move |prefix, closed| {
        c.update(move |app: &mut App| {
            let mut changed = false;
            for id in SETTINGS_SECTIONS
                .iter()
                .filter(|id| id.starts_with(prefix.as_str()))
            {
                changed |= app.session.set_section_closed(id, closed).is_ok();
            }
            if changed {
                app.changed();
            }
        });
    });
    crate::section_keys::install_search(g);
    // Properties' Collapse all / Expand all: the sections it draws now, by id.
    let c = ctx.clone();
    g.on_list_state(move |ids, _rev| {
        c.app.try_borrow().map_or(0, |app| {
            let ws = app.session.workspace();
            fold_state(ids.as_str(), |id| {
                let (key, listed_is_closed) = section_key(id);
                ws.section_closed(&key) == listed_is_closed
            })
        })
    });
    let c = ctx.clone();
    g.on_set_list(move |ids, closed| {
        c.update(move |app: &mut App| {
            let mut changed = false;
            for id in fold_ids(ids.as_str()) {
                let (key, listed_is_closed) = section_key(id);
                changed |= app
                    .session
                    .set_section_closed(&key, closed == listed_is_closed)
                    .is_ok();
            }
            if changed {
                app.changed();
            }
        });
    });
    let c = ctx.clone();
    g.on_set_closed(move |id, closed| {
        let (key, listed_is_closed) = section_key(id.as_str());
        c.update(move |app: &mut App| {
            if app
                .session
                .set_section_closed(&key, closed == listed_is_closed)
                .is_ok()
            {
                app.changed();
            }
        });
    });
    let c = ctx.clone();
    g.on_set_mixer_scene_share(move |share| {
        c.update(move |app: &mut App| {
            app.session.set_mixer_scene_share(share);
            app.changed();
        });
    });
    install(g, ctx);
}
