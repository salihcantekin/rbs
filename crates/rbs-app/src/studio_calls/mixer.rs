//! The Sources list's toggles, the Mixer's strips, monitoring and loudness.

use crate::entry;
use crate::ui::{Globals, Mixer};
use crate::{App, Ctx};
use slint::SharedString;

pub(super) fn install(g: &Globals<'_>, ctx: &Ctx) {
    macro_rules! on {
        ($($name:ident).+, |$app:ident $(, $arg:ident : $ty:ty)*| $body:block) => {{
            let ctx = ctx.clone();
            g.$($name).+(move |$($arg: $ty),*| ctx.update(move |$app: &mut App| $body));
        }};
    }
    on!(
        sources.on_set_source_visible,
        |app, id: i32, visible: bool| {
            app.studio.set_source_visible(id, visible);
        }
    );
    on!(
        sources.on_set_source_locked,
        |app, id: i32, locked: bool| {
            app.studio.set_source_locked(id, locked);
        }
    );
    on!(sources.on_set_show_hidden_sources, |app, show: bool| {
        app.studio.set_show_hidden_sources(show);
    });
    on!(
        sources.on_set_source_category,
        |app, index: i32, shown: bool| {
            app.studio.set_source_category(index, shown);
        }
    );
    on!(sources.on_set_all_source_categories, |app, shown: bool| {
        app.studio.set_all_source_categories(shown);
    });
    on!(on_set_show_inactive_scenes, |app, show: bool| {
        app.studio.set_show_inactive_scenes(show);
    });
    on!(on_set_scene_active, |app, scene: i32, active: bool| {
        app.studio.set_scene_active(scene, active);
    });
    on!(
        sources.on_set_source_record_separately,
        |app, id: i32, enabled: bool| {
            app.studio.set_source_record_separately(id, enabled);
        }
    );
    on!(
        sources.on_set_source_record_form,
        |app, id: i32, form: i32| {
            app.studio.set_source_record_form(id, form);
        }
    );
    on!(outputs.on_set_separate_files, |app, on: bool| {
        app.studio.set_separate_files(on);
    });
    on!(outputs.on_set_cursor_track, |app, on: bool| {
        app.studio.set_cursor_track(on);
    });
    on!(outputs.on_set_cursor_render, |app, on: bool| {
        app.studio.set_cursor_render(on);
    });
    on!(outputs.on_set_cursor_size, |app, index: i32| {
        app.studio.set_cursor_size(index);
    });
    on!(outputs.on_test_computer, |app| {
        app.studio.test_computer();
    });
    on!(outputs.on_cancel_test, |app| {
        app.studio.cancel_test();
    });
    on!(on_open_permission_settings, |app| {
        app.run_command("ui.settings.open?section=permissions");
    });
    on!(
        sources.on_set_source_sync_offset,
        |app, id: i32, ms: i32| {
            app.studio.set_source_sync_offset(id, ms);
        }
    );
    if let Some(m) = &g.mixer {
        install_mixer(m, ctx);
    }
}

/// The Mixer global's callbacks (only windows that have the Mixer global).
fn install_mixer(g: &Mixer<'_>, ctx: &Ctx) {
    macro_rules! on {
        ($($name:ident).+, |$app:ident $(, $arg:ident : $ty:ty)*| $body:block) => {{
            let ctx = ctx.clone();
            g.$($name).+(move |$($arg: $ty),*| ctx.update(move |$app: &mut App| $body));
        }};
    }
    on!(on_set_source_muted, |app, id: i32, muted: bool| {
        app.studio.set_source_muted(id, muted);
    });
    on!(on_reset_scene_level, |app, source: i32| {
        if let Some(scene) = app.studio.levels_scene() {
            app.studio.reset_scene_level(scene, source);
        }
    });
    on!(on_shared_levels_toast, |app, undo: bool| {
        app.studio.shared_levels_toast(undo);
    });
    on!(on_set_source_mixer_hidden, |app, id: i32, hidden: bool| {
        app.studio.set_source_mixer_hidden(id, hidden);
    });
    on!(on_set_source_monitor, |app, id: i32, mode: i32| {
        app.studio.set_source_monitor(id, mode);
    });
    on!(on_set_source_solo, |app, id: i32, on: bool| {
        app.studio.set_source_solo(id, on);
    });
    on!(on_end_monitor_solo, |app| {
        app.studio.end_monitor_solo();
    });
    on!(on_preview_monitor_volume, |app, position: f32| {
        app.studio.preview_monitor_volume(position);
    });
    on!(on_set_monitor_volume, |app, position: f32| {
        app.studio.set_monitor_volume(position);
    });
    on!(on_set_monitor_device, |app, index: i32| {
        app.studio.set_monitor_device(index);
    });
    on!(on_list_monitor_devices, |app| {
        app.studio.list_monitor_devices();
    });
    g.on_level_position(|text| {
        entry::guard_or(
            || -1.0,
            || rbs_ui::fader::parse_position(text.as_str()).unwrap_or(-1.0),
        )
    });
    on!(on_set_loudness_shown, |app, on: bool| {
        app.studio.set_loudness_shown(on);
    });
    on!(on_reset_loudness, |app| {
        app.studio.reset_loudness();
    });
    on!(on_open_loudness_settings, |app| {
        app.run_command("ui.settings.open?setting=settings.audio.loudness");
    });
    on!(on_set_loudness_target, |app, index: i32| {
        app.studio.set_loudness_target(index);
    });
    on!(on_set_loudness_target_lufs, |app, lufs: f32| {
        app.studio.set_loudness_target_lufs(lufs);
    });
    on!(on_set_loudness_limit, |app, dbtp: f32| {
        app.studio.set_loudness_limit(dbtp);
    });
    on!(on_voice_source, |app, index: i32| {
        app.studio.voice_source(index);
    });
    on!(on_voice_target, |app, index: i32| {
        app.studio.voice_target(index);
    });
    on!(on_voice_noise, |app, index: i32| {
        app.studio.voice_noise(index);
    });
    on!(on_voice_speech, |app, index: i32| {
        app.studio.voice_speech(index);
    });
    on!(on_voice_start, |app| {
        app.studio.voice_start();
    });
    on!(on_voice_cancel, |app| {
        app.studio.voice_cancel();
    });
    on!(on_voice_apply, |app| {
        app.studio.voice_apply();
    });
    on!(
        on_device_send_toggled,
        |app, send: i32, key: SharedString, on: bool| {
            app.studio.device_send_toggled(send, key.as_str(), on);
        }
    );
    on!(
        on_device_send_chose,
        |app, send: i32, key: SharedString, index: i32| {
            app.studio.device_send_chose(send, key.as_str(), index);
        }
    );
    on!(on_device_send_volume, |app, send: i32, position: f32| {
        app.studio.device_send_volume(send, position);
    });
    on!(
        on_device_send_leave_out,
        |app, send: i32, index: i32, on: bool| {
            app.studio.device_send_leave_out(send, index, on);
        }
    );
    let c = ctx.clone();
    g.on_voice_open(move || {
        let ctx = c.clone();
        c.update(move |app| crate::voice_window::open(&ctx, app));
    });
    on!(on_set_source_volume, |app, id: i32, position: f32| {
        app.studio.set_source_volume(id, position);
    });
}
