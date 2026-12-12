//! A source's Source settings, sync measure, Copy attributes and media controls.

use slint::ComponentHandle as _;

use crate::entry;
use crate::obs_import_page;
use crate::open_source_settings;
use crate::open_sync_measure;
use crate::studio_ui;
use crate::ui::Globals;
use crate::{App, Ctx};

pub(super) fn install(g: &Globals<'_>, ctx: &Ctx) {
    macro_rules! on {
        ($($name:ident).+, |$app:ident $(, $arg:ident : $ty:ty)*| $body:block) => {{
            let ctx = ctx.clone();
            g.$($name).+(move |$($arg: $ty),*| ctx.update(move |$app: &mut App| $body));
        }};
    }
    {
        let c = ctx.clone();
        g.sources.on_open_source_settings(move |id| {
            let ctx = c.clone();
            c.update(move |app| open_source_settings(&ctx, app, id));
        });
    }
    {
        let c = ctx.clone();
        g.sources.on_open_sync_measure(move |id| {
            let ctx = c.clone();
            c.update(move |app| open_sync_measure(&ctx, app, id));
        });
    }
    {
        let c = ctx.clone();
        g.on_open_obs_import(move || {
            entry::guard(|| {
                let ctx = c.clone();
                c.update(move |app| obs_import_page::open(&ctx, app));
            });
        });
    }
    on!(
        sources.on_apply_source_settings,
        |app, id: i32, mode: i32, f: i32, c: bool, m: i32, r: i32, b: bool, s: bool| {
            app.studio.apply_capture(id, mode, f, c, (m, r, b, s));
        }
    );
    on!(sources.on_start_sync_measure, |app, reference: i32| {
        app.studio.start_sync_measure(reference);
    });
    on!(sources.on_close_sync_measure, |app| {
        if let Some(w) = app.sync_measure.take() {
            let _ = w.hide();
        }
        app.studio.sync_measure_closed();
    });
    on!(sources.on_attributes_group, |app, i: i32, on: bool| {
        app.studio
            .attributes_edit(|d| d.set_group(i.max(0) as usize, on));
    });
    on!(sources.on_attributes_target, |app, i: i32, on: bool| {
        app.studio
            .attributes_edit(|d| d.set_target(i.max(0) as usize, on));
    });
    on!(sources.on_attributes_same_type, |app, on: bool| {
        app.studio.attributes_edit(|d| d.set_same_type(on));
    });
    on!(sources.on_attributes_append, |app, on: bool| {
        app.studio.attributes_edit(|d| d.set_append(on));
    });
    on!(sources.on_attributes_apply, |app| {
        app.studio.attributes_apply();
    });
    on!(sources.on_apply_sync_to_device_sources, |app, id: i32| {
        app.studio.apply_sync_to_device_sources(id);
    });
    on!(sources.on_list_targets, |app, kind: i32| {
        app.studio.list_targets(kind);
    });
    on!(sources.on_list_source_targets, |app, id: i32| {
        app.studio.list_source_targets(id);
    });
    on!(
        sources.on_filter_source_targets,
        |app, query: slint::SharedString| {
            app.studio.filter_source_targets(query.as_str());
        }
    );
    on!(sources.on_retarget_source, |app, id: i32, index: i32| {
        app.studio.retarget_source(id, index);
    });
    on!(sources.on_reload_source, |app, id: i32| {
        app.studio.reload_source(id);
    });
    on!(sources.on_media_play_pause, |app, id: i32| {
        app.studio.media_play_pause(id);
    });
    on!(sources.on_media_restart, |app, id: i32| {
        app.studio.media_restart(id);
    });
    on!(sources.on_media_seek, |app, id: i32, ms: i32| {
        app.studio.media_seek(id, ms);
    });
    on!(sources.on_set_media_loop, |app, id: i32, on: bool| {
        app.studio
            .set_media_setting(id, "loop", serde_json::Value::Bool(on));
    });
    on!(
        sources.on_set_media_range_mark,
        |app, id: i32, mark: i32, at: i32| {
            app.studio
                .set_media_range_mark(id, studio_ui::RangeMark::from_code(mark), at);
        }
    );
}
