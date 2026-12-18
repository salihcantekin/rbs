//! A scene item's box, crop, text, capture area, style and scroll.

use rbs_app::studio_host;

use crate::file_pickers::pick_text_file;
use crate::ui::Globals;
use crate::{App, Ctx};

pub(super) fn install(g: &Globals<'_>, ctx: &Ctx) {
    macro_rules! on {
        ($($name:ident).+, |$app:ident $(, $arg:ident : $ty:ty)*| $body:block) => {{
            let ctx = ctx.clone();
            g.$($name).+(move |$($arg: $ty),*| ctx.update(move |$app: &mut App| $body));
        }};
    }
    install_transform(g, ctx);
    on!(sources.on_set_source_filled, |app, id: i32, on: bool| {
        app.studio.set_source_filled(id, on);
    });
    on!(sources.on_set_text_kind, |app, id: i32, kind: i32| {
        app.studio.set_text_kind(id, kind);
    });
    on!(
        sources.on_set_text_value,
        |app, id: i32, key: slint::SharedString, value: slint::SharedString| {
            app.studio.set_text_value(id, key.as_str(), value.as_str());
        }
    );
    on!(
        sources.on_set_text_number,
        |app, id: i32, key: slint::SharedString, value: f32, gesture: i32| {
            app.studio.set_text_number(id, key.as_str(), value, gesture);
        }
    );
    on!(
        sources.on_set_text_flag,
        |app, id: i32, key: slint::SharedString, value: bool| {
            app.studio.set_text_flag(id, key.as_str(), value);
        }
    );
    on!(
        sources.on_set_text_effect,
        |app, id: i32, effect: i32, on: bool| {
            app.studio.set_text_effect(id, effect, on);
        }
    );
    on!(
        sources.on_set_text_countdown,
        |app, id: i32, until: bool, target: slint::SharedString, seconds: i32, gesture: i32| {
            app.studio
                .set_text_countdown(id, until, target.as_str(), seconds, gesture);
        }
    );
    on!(sources.on_choose_text_font, |app, id: i32| {
        app.ask_text_font(id);
    });
    on!(sources.on_choose_text_file, |_app, id: i32| {
        pick_text_file(id);
    });
    on!(sources.on_fit_text_box, |app, id: i32| {
        app.studio.fit_text_box(id);
    });
    on!(sources.on_text_timer, |app, id: i32, action: i32| {
        app.studio.text_timer(id, action);
    });
    on!(sources.on_set_source_region, |app, id: i32, region: i32| {
        app.studio.set_source_region(id, region);
    });
    on!(sources.on_list_windows, |app, id: i32| {
        app.studio.list_windows(id);
    });
    on!(
        sources.on_set_source_area,
        |app,
         id: i32,
         clear: bool,
         rl: i32,
         rt: i32,
         rr: i32,
         rb: i32,
         cl: i32,
         ct: i32,
         cr: i32,
         cb: i32| {
            app.studio
                .set_source_area(id, clear, [rl, rt, rr, rb], [cl, ct, cr, cb]);
        }
    );
    on!(
        sources.on_set_source_capture_region,
        |app, id: i32, clear: bool, l: i32, t: i32, r: i32, b: i32| {
            app.studio.set_source_capture_region(id, clear, l, t, r, b);
        }
    );
    on!(
        sources.on_set_display_chrome,
        |app, id: i32, on: bool, top: i32, right: i32, bottom: i32, left: i32, fill: i32| {
            app.studio
                .set_display_chrome(id, on, top, right, bottom, left, fill);
        }
    );
    on!(sources.on_fit_display_chrome, |app, id: i32| {
        app.studio.fit_display_chrome(id);
    });
    on!(sources.on_reset_display_chrome, |app, id: i32| {
        app.studio.reset_display_chrome(id);
    });
    on!(
        sources.on_set_item_show_for,
        |app, item: i32, show_for_ms: i32| {
            app.studio.set_item_show_for(item, show_for_ms);
        }
    );
    on!(
        sources.on_set_item_show_style,
        |app,
         item: i32,
         ik: i32,
         ims: i32,
         idir: i32,
         iease: i32,
         ok: i32,
         oms: i32,
         odir: i32,
         oease: i32| {
            app.studio
                .set_item_show_style(item, [ik, ims, idir, iease], [ok, oms, odir, oease]);
        }
    );
    on!(sources.on_show_item, |app, item: i32| {
        app.studio.show_item(item);
    });
    on!(
        sources.on_set_source_style,
        |app,
         id: i32,
         sh: i32,
         r: f32,
         b: bool,
         w: f32,
         c: slint::SharedString,
         c2: slint::SharedString,
         a: f32,
         g: i32| {
            app.studio
                .set_source_style(id, (sh, r, b, w), (&c, &c2, a), g);
        }
    );
    on!(
        sources.on_set_source_scroll,
        |app,
         id: i32,
         on: bool,
         direction: i32,
         speed: f32,
         gap: f32,
         repeat: i32,
         start: i32,
         fade: f32,
         gesture: i32| {
            app.studio
                .set_source_scroll(id, on, direction, speed, gap, repeat, start, fade, gesture);
        }
    );
    on!(sources.on_scroll_live, |app, id: i32, action: i32| {
        app.studio.scroll_live(id, action);
    });
}

/// The box, crop, zoom, transform, angle and opacity of Properties' Transform tab.
fn install_transform(g: &Globals<'_>, ctx: &Ctx) {
    macro_rules! on {
        ($($name:ident).+, |$app:ident $(, $arg:ident : $ty:ty)*| $body:block) => {{
            let ctx = ctx.clone();
            g.$($name).+(move |$($arg: $ty),*| ctx.update(move |$app: &mut App| $body));
        }};
    }
    on!(
        sources.on_set_source_box,
        |app, id: i32, x: f32, y: f32, w: f32, h: f32, gesture: i32| {
            app.studio.set_source_box(id, x, y, w, h, gesture);
        }
    );
    on!(
        sources.on_set_source_crop,
        |app, id: i32, l: i32, t: i32, r: i32, b: i32, gesture: i32| {
            app.studio.set_source_crop(id, [l, t, r, b], gesture);
        }
    );
    on!(
        sources.on_set_settings_crop,
        |app, id: i32, l: i32, t: i32, r: i32, b: i32| {
            app.studio.set_settings_crop(id, [l, t, r, b]);
        }
    );
    on!(
        sources.on_set_source_zoom,
        |app, id: i32, factor: f32, cx: f32, cy: f32, gesture: i32| {
            app.studio.set_source_zoom(id, factor, cx, cy, gesture);
        }
    );
    on!(sources.on_transform_source, |app, id: i32, op: i32| {
        use rbs_scene::{CenterAxis, FitMode};
        let op = match op {
            0 => studio_host::TransformOp::FlipHorizontal,
            1 => studio_host::TransformOp::FlipVertical,
            2 => studio_host::TransformOp::Turn(90.0),
            3 => studio_host::TransformOp::Turn(-90.0),
            4 => studio_host::TransformOp::Turn(180.0),
            5 => studio_host::TransformOp::Fit(FitMode::Fit),
            6 => studio_host::TransformOp::Fit(FitMode::Fill),
            7 => studio_host::TransformOp::Fit(FitMode::Stretch),
            8 => studio_host::TransformOp::Center(CenterAxis::Both),
            9 => studio_host::TransformOp::Reset,
            _ => return,
        };
        app.studio.transform_source(id, op, None);
    });
    on!(
        sources.on_set_source_rotation,
        |app, id: i32, degrees: f32, gesture: i32| {
            app.studio.set_source_rotation(id, degrees, gesture);
        }
    );
    on!(
        sources.on_set_source_opacity,
        |app, id: i32, opacity: f32, gesture: i32| {
            app.studio.set_source_opacity(id, opacity, gesture);
        }
    );
}
