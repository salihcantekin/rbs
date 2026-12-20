//! The Sources list's callbacks: select, remove and delete a source, the "Capture
//! audio too" companion and its row under the picture (ADR-0096, ADR-0173), global
//! sources (ADR-0065), and the Properties of a selected whole group (ADR-0184).

use super::{App, Ctx};
use crate::entry;
use crate::ui::Globals;

/// What a field with no declared range accepts.
const WIDE: f32 = 1_000_000_000.0;

/// The range behind a key the .slint asks for: `text.<key>` and `browser.<key>` are
/// numeric settings of that source type's `rbs-params` schema (ADR-0213); any other key
/// is declared in `rbs_scene::limits`. One place per limit, shared with the model, the
/// control API and file load.
pub(crate) fn range_of(key: &str) -> Option<(f32, f32)> {
    use rbs_sources::types::{BROWSER_SOURCE, TEXT_SOURCE};
    match key.split_once('.') {
        Some(("text", field)) => rbs_sources::schema::field_range(TEXT_SOURCE, field),
        Some(("browser", field)) => rbs_sources::schema::field_range(BROWSER_SOURCE, field),
        // An automation rule's numbers, in seconds as the dialog shows them.
        Some(("rule", "cooldown_s")) => {
            Some((0.0, rbs_automation::rule::MAX_COOLDOWN_MS as f32 / 1000.0))
        }
        Some(("rule", "delay_s")) => {
            Some((0.0, rbs_automation::rule::MAX_DELAY_MS as f32 / 1000.0))
        }
        Some(("rule", "priority")) => Some((
            rbs_automation::rule::MIN_PRIORITY as f32,
            rbs_automation::rule::MAX_PRIORITY as f32,
        )),
        // Settings pages whose host module declares the range.
        Some(("settings", "loudness_target")) => {
            Some(rbs_studio_host::loudness_settings::TARGET_RANGE)
        }
        Some(("settings", "loudness_limit")) => {
            Some(rbs_studio_host::loudness_settings::LIMIT_RANGE)
        }
        Some(("settings", "stream_delay_s")) => Some((
            1.0,
            f32::from(rbs_studio_host::stream_profile::MAX_STREAM_DELAY_S),
        )),
        Some(("settings", "marker_lead_s")) => Some((
            0.0,
            rbs_studio_host::record_profile::MAX_MARKER_LEAD_MS as f32 / 1000.0,
        )),
        Some(_) => None,
        None => rbs_scene::limits::range(key).map(|r| (r.min, r.max)),
    }
}

/// The insets `[left, top, right, bottom]` of a draft region at `factor` (ADR-0242
/// decision 4): the rectangle of `aspect` (0 or less: the picture's) zoomed around
/// `centre` (0..1 of the picture), by the shared `rbs_scene::zoom` maths. `None` while
/// the picture size is unknown.
fn area_zoom(pic: (i32, i32), aspect: f32, factor: f32, centre: [f32; 2]) -> Option<[i32; 4]> {
    let (w, h) = (u32::try_from(pic.0).ok()?, u32::try_from(pic.1).ok()?);
    let base = [0, 0, w, h];
    let aspect = if aspect.is_finite() && aspect > 0.0 {
        f64::from(aspect)
    } else {
        rbs_scene::zoom_aspect(base, None)?
    };
    let view = rbs_scene::ZoomView { factor, centre };
    let (rect, _) = rbs_scene::zoom_rect(base, aspect, view)?;
    let c = rbs_scene::zoom_insets((w, h), base, rect).unwrap_or_default();
    let px = |v: u32| i32::try_from(v).unwrap_or(i32::MAX);
    Some([px(c.left), px(c.top), px(c.right), px(c.bottom)])
}

/// The zoom factor a draft region shows (ADR-0242): its rectangle against the largest
/// one of its own shape; 1 for no region or an unknown picture size.
fn area_zoom_of(pic: (i32, i32), insets: [i32; 4]) -> f32 {
    let (Ok(w), Ok(h)) = (u32::try_from(pic.0), u32::try_from(pic.1)) else {
        return 1.0;
    };
    let [l, t, r, b] = insets.map(|v| u32::try_from(v).unwrap_or(0));
    let (rw, rh) = (w.saturating_sub(l + r), h.saturating_sub(t + b));
    let base = [0, 0, w, h];
    let rect = [l, t, rw, rh];
    match rbs_scene::zoom_aspect(base, Some(rect)) {
        Some(aspect) if rw > 0 && rh > 0 => rbs_scene::zoom_of(base, aspect, rect).factor,
        _ => 1.0,
    }
}

/// The Sources list callbacks, on one window's global.
pub fn install(g: &Globals<'_>, ctx: &Ctx) {
    macro_rules! on {
        ($($name:ident).+, |$app:ident $(, $arg:ident : $ty:ty)*| $body:block) => {{
            let ctx = ctx.clone();
            g.$($name).+(move |$($arg: $ty),*| ctx.update(move |$app: &mut App| $body));
        }};
    }
    // A limit the .slint asks for by key; an undeclared key is a bug caught by the
    // `slint_limit_keys_are_declared` test, and the field then keeps its wide default.
    g.sources
        .on_limit_min(|key| entry::guard_or(|| -WIDE, || range_of(&key).map_or(-WIDE, |r| r.0)));
    g.sources
        .on_limit_max(|key| entry::guard_or(|| WIDE, || range_of(&key).map_or(WIDE, |r| r.1)));
    g.sources.on_area_zoom(|w, h, aspect, factor, cx, cy| {
        entry::guard_or(slint::ModelRc::default, || {
            let insets = area_zoom((w, h), aspect, factor, [cx, cy]).map_or(Vec::new(), Vec::from);
            slint::ModelRc::new(slint::VecModel::from(insets))
        })
    });
    g.sources.on_area_zoom_of(|w, h, l, t, r, b| {
        entry::guard_or(|| 1.0, || area_zoom_of((w, h), [l, t, r, b]))
    });
    on!(sources.on_set_companion_audio, |app, id: i32, on: bool| {
        app.studio.set_companion_audio(id, on);
    });
    on!(
        sources.on_set_border_motion,
        |app, id: i32, kind: i32, speed: f32, g: i32| {
            app.studio.set_border_motion(id, kind, speed, g);
        }
    );
    on!(
        sources.on_set_background_motion,
        |app, id: i32, kind: i32, speed: f32, g: i32| {
            app.studio.set_background_motion(id, kind, speed, g);
        }
    );
    on!(
        sources.on_set_source_background,
        |app,
         id: i32,
         on: bool,
         c: slint::SharedString,
         c2: slint::SharedString,
         angle: f32,
         g: i32| {
            app.studio
                .set_source_background(id, on, (&c, &c2, angle), g);
        }
    );
    on!(sources.on_open_sound, |app, id: i32, open: bool| {
        app.studio.open_sound(id, open);
    });
    on!(sources.on_open_group, |app, group: i32, open: bool| {
        app.studio.open_group(group, open);
    });
    on!(sources.on_select_group, |app, group: i32| {
        app.studio.select_group(group);
    });
    on!(
        sources.on_rename_group,
        |app, group: i32, name: slint::SharedString| {
            app.studio.rename_group(group, &name);
        }
    );
    on!(sources.on_set_group_visible, |app, group: i32, on: bool| {
        app.studio.set_group_visible(group, on);
    });
    on!(sources.on_show_group, |app, group: i32| {
        app.studio.show_group(group);
    });
    on!(sources.on_set_group_locked, |app, group: i32, on: bool| {
        app.studio.set_group_locked(group, on);
    });
    on!(sources.on_remove_group, |app, group: i32| {
        app.studio.remove_group(group);
    });
    on!(sources.on_group_set_show_for, |app, ms: i32| {
        app.studio.group_set_show_for(ms);
    });
    on!(sources.on_group_show, |app| {
        app.studio.group_show();
    });
    on!(sources.on_group_set_opacity, |app, v: f32, gesture: i32| {
        app.studio.group_set_opacity(v, gesture);
    });
    on!(sources.on_group_rotate, |app, degrees: f32| {
        app.studio.group_rotate(degrees);
    });
    on!(sources.on_group_flip, |app, horizontal: bool| {
        app.studio.group_flip(horizontal);
    });
    on!(
        sources.on_group_set_show_style,
        |app,
         ik: i32,
         ims: i32,
         idir: i32,
         iease: i32,
         ok: i32,
         oms: i32,
         odir: i32,
         oease: i32| {
            app.studio
                .group_set_show_style([ik, ims, idir, iease], [ok, oms, odir, oease]);
        }
    );
    on!(
        sources.on_group_set_box,
        |app, x: f32, y: f32, w: f32, h: f32, gesture: i32| {
            app.studio.group_set_box(x, y, w, h, gesture);
        }
    );
    on!(
        sources.on_group_set_scroll,
        |app,
         on: bool,
         dir: i32,
         speed: f32,
         gap: f32,
         repeat: i32,
         start: i32,
         fade: f32,
         gesture: i32| {
            app.studio
                .group_set_scroll(on, dir, speed, gap, repeat, start, fade, gesture);
        }
    );
    on!(
        sources.on_group_scroll_live,
        |app, action: i32, speed: f32| {
            app.studio.group_scroll_live(action, speed);
        }
    );
    on!(sources.on_delete_source, |app, id: i32| {
        app.studio.delete_source(id);
    });
    on!(sources.on_remove_from_scene, |app, item: i32| {
        app.studio.row_remove(item);
    });
    on!(sources.on_set_global, |app, id: i32, global: bool| {
        app.studio.set_global(id, global);
    });
    on!(sources.on_remove_global, |app, id: i32| {
        app.studio.remove_global(id);
    });
    on!(sources.on_pick_global_kind, |app, index: i32| {
        app.studio.pick_global_kind(index);
    });
    on!(sources.on_add_global, |app, option: i32| {
        app.studio.add_global(option);
    });
    on!(sources.on_select_source, |app, item: i32| {
        app.studio.select_placement(item);
        app.studio.reveal_sound();
        app.studio.refresh_marks();
    });
    on!(
        sources.on_select_source_with,
        |app, item: i32, ctrl: bool, shift: bool| {
            let id = app.studio.source_of_item(item);
            app.studio.select_with(id, ctrl, shift);
            if app.studio.selected == id {
                app.studio.picked.set_item(item);
            }
        }
    );
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{area_zoom, area_zoom_of};

    #[test]
    fn region_zoom_two_x_at_the_centre_halves_each_side() {
        let insets = area_zoom((1920, 1080), 0.0, 2.0, [0.5, 0.5]);
        assert_eq!(insets, Some([480, 270, 480, 270]));
        assert!((area_zoom_of((1920, 1080), [480, 270, 480, 270]) - 2.0).abs() < 0.01);
    }

    #[test]
    fn region_zoom_one_x_is_the_whole_picture_and_unknown_size_is_none() {
        assert_eq!(
            area_zoom((1920, 1080), 0.0, 1.0, [0.2, 0.8]),
            Some([0, 0, 0, 0])
        );
        assert_eq!(area_zoom((0, 1080), 0.0, 2.0, [0.5, 0.5]), None);
        assert_eq!(area_zoom_of((1920, 1080), [0, 0, 0, 0]), 1.0);
        assert_eq!(area_zoom_of((0, 0), [10, 10, 10, 10]), 1.0);
    }

    #[test]
    fn region_zoom_keeps_a_window_frame_shape_and_stays_inside_near_an_edge() {
        // A 4:3 window frame on a 16:9 display: 1x is the largest 4:3 frame, and a
        // centre near the left edge is moved the least needed.
        let at_one = area_zoom((1920, 1080), 4.0 / 3.0, 1.0, [0.05, 0.5]).expect("insets");
        assert_eq!(at_one, [0, 0, 480, 0]);
        let at_two = area_zoom((1920, 1080), 4.0 / 3.0, 2.0, [0.05, 0.5]).expect("insets");
        assert_eq!(at_two, [0, 270, 1200, 270]);
        assert!((area_zoom_of((1920, 1080), at_two) - 2.0).abs() < 0.01);
    }

    /// Every `Sources.limit-min("key")` or `limit-max("key")` in a .slint file names a
    /// key `rbs_scene::limits` declares, and every declared key is used.
    #[test]
    fn slint_limit_keys_are_declared() {
        let ui = Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
        let mut used = std::collections::BTreeSet::new();
        let mut dirs = vec![ui];
        while let Some(dir) = dirs.pop() {
            for entry in std::fs::read_dir(dir).expect("the ui folder reads") {
                let path = entry.expect("an entry").path();
                if path.is_dir() {
                    dirs.push(path);
                } else if path.extension().is_some_and(|e| e == "slint") {
                    let text = std::fs::read_to_string(&path).expect("a .slint file reads");
                    for call in ["limit-min(", "limit-max("] {
                        for part in text.split(call).skip(1) {
                            let args = part.split(')').next().unwrap_or("");
                            // Only the string literals in the call are keys.
                            for key in args.split('"').skip(1).step_by(2) {
                                used.insert(key.to_string());
                            }
                        }
                    }
                }
            }
        }
        for key in &used {
            assert!(
                super::range_of(key).is_some(),
                "{key:?} is not declared in rbs_scene::limits or a source schema"
            );
        }
        for key in rbs_scene::limits::KEYS {
            assert!(
                used.contains(key),
                "{key:?} is declared but no field uses it"
            );
        }
    }
}
