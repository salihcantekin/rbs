//! Undo toasts, markers, Record, Go live, destinations and the canvas settings.

use rbs_api::types::OutputKind;

use crate::SECTION_RECORDING;
use crate::SECTION_STREAM;
use crate::SilentStart;
use crate::close_preview;
use crate::entry;
use crate::ui::{Globals, Mixer, Outputs, Sources};
use crate::vcam_page;
use crate::{App, Ctx};

pub(super) fn install(g: &Globals<'_>, ctx: &Ctx) {
    macro_rules! on {
        ($name:ident, |$app:ident $(, $arg:ident : $ty:ty)*| $body:block) => {{
            let ctx = ctx.clone();
            g.$name(move |$($arg: $ty),*| ctx.update(move |$app: &mut App| $body));
        }};
    }
    on!(on_undo_edit, |app, back: bool| {
        app.studio.undo_edit(back);
    });
    {
        let ctx = ctx.clone();
        g.on_open_settings(move || entry::guard(|| ctx.open_settings(SECTION_RECORDING, None)));
    }
    install_sources(&g.sources, ctx);
    if let Some(m) = &g.mixer {
        install_mixer(m, ctx);
    }
    install_outputs(&g.outputs, ctx);
}

/// The `Sources` global's callbacks.
fn install_sources(g: &Sources<'_>, ctx: &Ctx) {
    macro_rules! on {
        ($name:ident, |$app:ident $(, $arg:ident : $ty:ty)*| $body:block) => {{
            let ctx = ctx.clone();
            g.$name(move |$($arg: $ty),*| ctx.update(move |$app: &mut App| $body));
        }};
    }
    on!(on_undo_delete, |app| {
        app.studio.undo_delete();
    });
    on!(on_dismiss_deleted, |app| {
        app.studio.deleted.clear();
    });
}

/// The `Mixer` global's callbacks.
fn install_mixer(g: &Mixer<'_>, ctx: &Ctx) {
    macro_rules! on {
        ($name:ident, |$app:ident $(, $arg:ident : $ty:ty)*| $body:block) => {{
            let ctx = ctx.clone();
            g.$name(move |$($arg: $ty),*| ctx.update(move |$app: &mut App| $body));
        }};
    }
    on!(on_reset_clip, |app, i: i32| {
        app.studio.reset_clip(i);
    });
}

/// The status bar's expiry step (ADR-0254).
fn install_bar_tick(g: &Outputs<'_>, ctx: &Ctx) {
    let ctx = ctx.clone();
    g.on_bar_tick(move |elapsed, expire, crowded, stream_hidden, held| {
        ctx.update(move |app: &mut App| {
            // The views update after every change (`Ctx::update`).
            app.studio.status_tick(
                elapsed.max(0) as u32,
                expire.max(0) as u32,
                crowded,
                stream_hidden,
                held,
            );
        });
    });
}

/// The `Outputs` global's callbacks.
fn install_outputs(g: &Outputs<'_>, ctx: &Ctx) {
    macro_rules! on {
        ($name:ident, |$app:ident $(, $arg:ident : $ty:ty)*| $body:block) => {{
            let ctx = ctx.clone();
            g.$name(move |$($arg: $ty),*| ctx.update(move |$app: &mut App| $body));
        }};
    }
    on!(on_add_marker, |app| {
        app.studio.add_marker();
    });
    // The status bar's saved note: its file in the file manager (owner, 2026-12-17).
    on!(on_show_rec_file, |app| {
        if let Some(file) = app.studio.bar_rec_file() {
            crate::reveal::show_in_folder(file);
        }
    });
    install_bar_tick(g, ctx);
    // The status bar's owed cursor layers: make them all (ADR-0247 decision 9).
    on!(on_make_owed_layers, |app| {
        app.studio.make_owed_layers();
    });
    on!(on_hold_stream, |app| {
        app.studio.hold_stream();
    });
    on!(on_pause_recording, |app| {
        app.studio.pause_recording();
    });
    on!(on_undo_marker, |app| {
        app.studio.undo_marker();
    });
    on!(on_dismiss_marker, |app| {
        app.studio.dismiss_marker();
    });
    {
        let ctx = ctx.clone();
        g.on_open_stream_settings(move || entry::guard(|| ctx.open_settings(SECTION_STREAM, None)));
    }
    // Record and Go live in the frame are `record.toggle` and `stream.toggle`: with
    // "Main + vertical" they also act on the vertical canvas (ADR-0111).
    on!(on_record, |app| {
        let all = app.studio.with_vertical(OutputKind::Record);
        app.start_output(SilentStart::Record(all), true);
    });
    on!(on_stop_recording, |app| {
        let all = app.studio.with_vertical(OutputKind::Record);
        app.studio.stop_recording_all(all);
        app.main_stopped(OutputKind::Record, all);
    });
    on!(on_set_folder, |app, text: slint::SharedString| {
        app.studio.set_folder(&text);
    });
    on!(on_set_media, |app, i: i32| {
        app.studio.set_media(i);
    });
    on!(on_set_container, |app, i: i32| {
        app.studio.set_container(i);
    });
    on!(on_set_bit_depth, |app, i: i32| {
        app.studio.set_bit_depth(i);
    });
    on!(on_set_editor_project, |app, i: i32| {
        app.studio.set_editor_project(i);
    });
    on!(on_set_marker_lead, |app, seconds: f32| {
        app.studio.set_marker_lead(seconds);
    });
    on!(on_set_marker_option, |app, which: i32, on: bool| {
        app.studio.set_marker_option(which, on);
    });
    on!(on_set_settings_canvas, |app, i: i32| {
        app.studio.set_settings_canvas(i);
    });
    on!(on_set_encoding, |app, out: i32, field: i32, value: i32| {
        app.studio.set_encoding(out, field, value);
    });
    on!(on_set_output_size, |app, out: i32, index: i32| {
        app.studio.set_output_size(out, index);
    });
    on!(on_set_output_long_side, |app, out: i32, long: f32| {
        app.studio.set_output_long_side(out, long);
    });
    on!(on_set_output_same, |app, out: i32, on: bool| {
        app.studio.set_output_same(out, on);
    });
    on!(on_go_live, |app| {
        // Only the vertical canvas streams: Go live is its own (ADR-0148 decision 8).
        if app.studio.go_live_is_vertical() {
            app.start_output(SilentStart::GoLiveVertical, true);
            return;
        }
        let all = app.studio.with_vertical(OutputKind::Stream);
        app.start_output(SilentStart::GoLive(all), true);
    });
    on!(on_end_stream, |app| {
        let all = app.studio.with_vertical(OutputKind::Stream);
        app.studio.end_stream_all(all);
        app.main_stopped(OutputKind::Stream, all);
    });
    on!(on_vcam_toggle, |app, on: bool| {
        vcam_page::send(app, on);
    });
    on!(on_set_server, |app, text: slint::SharedString| {
        app.studio.set_server(&text);
    });
    on!(on_server_edited, |app, text: slint::SharedString| {
        app.studio.server_edited(&text);
    });
    on!(on_save_key, |app, text: slint::SharedString| {
        app.studio.save_key(&text);
    });
    on!(on_remove_key, |app| {
        app.studio.remove_key();
    });
    on!(on_set_auto_record, |app, on: bool| {
        app.studio.set_auto_record(on);
    });
    on!(on_set_hold_picture, |app, i: i32| {
        app.studio.set_hold_picture(i);
    });
    on!(on_set_hold_scene, |app, i: i32| {
        app.studio.set_hold_scene(i);
    });
    on!(on_set_hold_sound, |app, i: i32| {
        app.studio.set_hold_sound(i);
    });
    on!(on_set_stream_delay, |app, on: bool| {
        app.studio.set_stream_delay(on);
    });
    on!(on_set_stream_delay_secs, |app, secs: f32| {
        app.studio.set_stream_delay_secs(secs);
    });
    on!(on_set_safe_target, |app, i: i32| {
        app.studio.set_safe_target(i);
    });
    on!(on_set_safe_scene, |app, i: i32| {
        app.studio.set_safe_scene(i);
    });
    on!(on_safe_step, |app| {
        app.studio.safe_step();
    });
    on!(on_set_reconnect, |app, on: bool| {
        app.studio.set_reconnect(on);
    });
    on!(on_set_latency, |app, i: i32| {
        app.studio.set_latency(i);
    });
    on!(on_dest_set_enabled, |app, id: i32, on: bool| {
        app.studio.dest_set_enabled(id, on);
    });
    on!(on_dest_edit, |app, id: i32| {
        app.studio.dest_edit(id);
    });
    on!(on_dest_add, |app| {
        app.studio.dest_add();
    });
    on!(on_dest_set_service, |app, i: i32| {
        app.studio.dest_set_service(i);
    });
    on!(on_dest_set_name, |app, text: slint::SharedString| {
        app.studio.dest_set_name(&text);
    });
    on!(on_dest_set_server, |app, text: slint::SharedString| {
        app.studio.dest_set_server(&text);
    });
    on!(on_dest_save_key, |app, text: slint::SharedString| {
        app.studio.dest_save_key(Some(&text));
    });
    on!(on_dest_remove_key, |app| {
        app.studio.dest_save_key(None);
    });
    on!(on_dest_set_own, |app, own: bool| {
        app.studio.dest_set_own(own);
    });
    on!(on_dest_set_reconnect, |app, on: bool| {
        app.studio.dest_set_reconnect(on);
    });
    on!(on_dest_save, |app| {
        app.studio.dest_save();
    });
    on!(on_dest_cancel, |app| {
        app.studio.dest_cancel();
    });
    on!(on_dest_remove, |app| {
        app.studio.dest_remove();
    });
    on!(on_dest_remove_id, |app, id: i32| {
        app.studio.dest_remove_id(id);
    });
    on!(on_set_canvas_sides, |app, width: f32, height: f32| {
        app.studio.set_canvas_sides(width, height, close_preview);
    });
    on!(on_set_canvas_portrait, |app, on: bool| {
        app.studio.set_canvas_portrait(on, close_preview);
    });
    on!(on_set_canvas_rate, |app, i: i32| {
        app.studio.set_canvas_rate(i, close_preview);
    });
}
