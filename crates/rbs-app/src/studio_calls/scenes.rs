//! Scenes, transitions, glides and the drag data of the Scenes and Sources lists.

use crate::entry;
use crate::file_pickers::pick_stinger;
use crate::panel;
use crate::text_data;
use crate::ui::Globals;
use crate::{App, Ctx};

pub(super) fn install(g: &Globals<'_>, ctx: &Ctx) {
    macro_rules! on {
        ($($name:ident).+, |$app:ident $(, $arg:ident : $ty:ty)*| $body:block) => {{
            let ctx = ctx.clone();
            g.$($name).+(move |$($arg: $ty),*| ctx.update(move |$app: &mut App| $body));
        }};
    }
    on!(
        sources.on_rename_source,
        |app, id: i32, name: slint::SharedString| {
            app.studio.rename_source(id, &name);
        }
    );
    on!(on_set_glide, |app, duration_ms: i32, easing: i32| {
        app.studio.set_glide(duration_ms, easing);
    });
    on!(on_set_stinger_cut, |app, ms: i32| {
        app.studio.set_stinger_cut(ms);
    });
    on!(on_choose_stinger_file, |_app| {
        pick_stinger();
    });
    on!(on_set_transition_kind, |app, index: i32| {
        app.studio.set_transition_kind(index);
    });
    on!(on_set_transition_duration, |app, duration_ms: i32| {
        app.studio.set_transition_duration(duration_ms);
    });
    on!(
        on_set_fade_options,
        |app, easing: i32, via: bool, color: slint::SharedString| {
            app.studio.set_fade_options(easing, via, &color);
        }
    );
    on!(
        on_set_swipe_options,
        |app, slide: bool, easing: i32, direction: i32| {
            app.studio.set_swipe_options(slide, easing, direction);
        }
    );
    on!(
        sources.on_set_source_glide,
        |app, id: i32, custom: bool, duration_ms: i32, easing: i32| {
            app.studio.set_source_glide(id, custom, duration_ms, easing);
        }
    );
    on!(on_switch_scene, |app, id: i32| {
        app.studio.switch_scene(id);
    });
    on!(on_set_studio_mode, |app, on: bool| {
        app.studio.set_studio_mode(on);
    });
    on!(on_transition, |app| {
        app.studio.transition();
    });
    on!(on_transition_progress, |app, t: f32| {
        app.studio.transition_progress(t);
    });
    on!(on_add_scene, |app| {
        app.studio.add_scene();
    });
    on!(on_remove_scene, |app, id: i32| {
        app.studio.remove_scene(id);
    });
    on!(
        on_rename_scene,
        |app, id: i32, name: slint::SharedString| {
            app.studio.rename_scene(id, &name);
        }
    );
    on!(
        on_set_scene_transition,
        |app, id: i32, kind: i32, duration: i32| {
            app.studio.set_scene_transition(id, kind, duration);
        }
    );
    on!(sources.on_move_source, |app, item: i32, up: bool| {
        use rbs_api::request::LayerDirection::*;
        app.studio.row_move(item, if up { Up } else { Down });
    });
    on!(on_move_scene, |app, id: i32, up: bool| {
        use rbs_api::request::LayerDirection::*;
        app.studio.move_scene(id, if up { Up } else { Down });
    });
    on!(on_move_scene_to, |app, id: i32, to: i32| {
        app.studio.move_scene_to(id, to);
    });
    g.on_scene_data(|id| {
        entry::guard_or(slint::DataTransfer::default, || {
            text_data(id.to_string().into())
        })
    });
    g.sources.on_source_data(|id| {
        entry::guard_or(slint::DataTransfer::default, || {
            text_data(id.to_string().into())
        })
    });
    g.on_is_panel(|data| {
        entry::guard_or(
            || false,
            || data.plain_text().ok().and_then(|t| panel(&t)).is_some(),
        )
    });
    on!(sources.on_move_source_to, |app, item: i32, to: i32| {
        app.studio.row_move_to(item, to);
    });
}
