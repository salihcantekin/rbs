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
    on!(sources.on_set_companion_audio, |app, id: i32, on: bool| {
        app.studio.set_companion_audio(id, on);
    });
    on!(
        sources.on_set_border_motion,
        |app, id: i32, kind: i32, speed: f32, g: i32| {
            app.studio.set_border_motion(id, kind, speed, g);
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
