//! Presses, drags and nudges on the Program and vertical previews.

use std::cell::RefCell;
use std::rc::Rc;

use crate::entry;
use crate::primary_button_up;
use crate::studio_ui::StudioUi;
use crate::ui::Globals;
use crate::{App, Ctx};

pub(super) fn install(g: &Globals<'_>, ctx: &Ctx) {
    macro_rules! on {
        ($($name:ident).+, |$app:ident $(, $arg:ident : $ty:ty)*| $body:block) => {{
            let ctx = ctx.clone();
            g.$($name).+(move |$($arg: $ty),*| ctx.update(move |$app: &mut App| $body));
        }};
    }
    on!(sources.on_ask_remove_selected, |app| {
        let id = app.studio.selected;
        if id >= 0 {
            app.ask_remove_source(id, false);
        }
    });
    on!(on_preview_press, |app,
                           x: f32,
                           y: f32,
                           w: f32,
                           h: f32,
                           shift: bool,
                           no_snap: bool,
                           crop: bool| {
        app.studio
            .preview_press([x, y], [w, h], shift, no_snap, crop);
    });
    on!(on_preview_drag, |app, x: f32, y: f32| {
        // The click that closes a system menu on Windows can reach the picture without
        // its release (the menu takes it): a drag whose button is no longer down ends
        // here instead of following the pointer.
        if primary_button_up() {
            app.studio.preview_release();
        } else {
            app.studio.preview_drag([x, y]);
        }
    });
    on!(on_preview_release, |app| {
        app.studio.preview_release();
    });
    on!(on_vertical_press, |app,
                            x: f32,
                            y: f32,
                            w: f32,
                            h: f32,
                            shift: bool,
                            no_snap: bool,
                            crop: bool| {
        app.studio
            .vertical_press([x, y], [w, h], shift, no_snap, crop);
    });
    on!(sources.on_set_props_vertical, |app, vertical: bool| {
        app.studio.set_props_vertical(vertical);
    });
    on!(on_vertical_drag, |app, x: f32, y: f32| {
        // As on the main picture: a drag whose button is no longer down ends here.
        if primary_button_up() {
            app.studio.vertical_release();
        } else {
            app.studio.vertical_drag([x, y]);
        }
    });
    on!(on_vertical_release, |app| {
        app.studio.vertical_release();
    });
    on!(on_vertical_nudge, |app, dx: i32, dy: i32| {
        app.studio.vertical_nudge(dx as f32, dy as f32);
    });
    on!(on_preview_nudge, |app, dx: i32, dy: i32| {
        app.studio.preview_nudge(dx as f32, dy as f32);
    });
    // The wheel zooms around the pointer; once it has rested for `ZOOM_SETTLE` the zoom
    // snaps to a preset level near it. The timer exists only while a wheel zoom runs
    // (ADR-0228 decisions 13 and 17).
    {
        let ctx = ctx.clone();
        let settle: Rc<RefCell<Option<slint::Timer>>> = Rc::default();
        g.on_preview_wheel(
            move |dx: f32, dy: f32, zoom: bool, x: f32, y: f32, w: f32, h: f32| {
                let settle = Rc::clone(&settle);
                let after = ctx.clone();
                ctx.update(move |app: &mut App| {
                    if !app.studio.preview_wheel([dx, dy], zoom, [x, y], [w, h]) {
                        return;
                    }
                    let mut slot = settle.borrow_mut();
                    let timer = slot.get_or_insert_with(slint::Timer::default);
                    let done = Rc::clone(&settle);
                    entry::start(
                        timer,
                        slint::TimerMode::SingleShot,
                        StudioUi::ZOOM_SETTLE,
                        move || {
                            // Gone with the gesture; dropping it in its own callback is safe.
                            done.borrow_mut().take();
                            after.update(|app: &mut App| app.studio.settle_zoom());
                        },
                    );
                });
            },
        );
    }
    on!(on_preview_pan, |app, dx: f32, dy: f32, w: f32, h: f32| {
        app.studio.preview_pan([dx, dy], [w, h]);
    });
    on!(on_preview_pinch_start, |app, w: f32, h: f32| {
        app.studio.preview_pinch_start([w, h]);
    });
    on!(on_preview_pinch, |app, scale: f32, x: f32, y: f32| {
        app.studio.preview_pinch(scale, [x, y]);
    });
    on!(on_preview_pinch_end, |app| {
        app.studio.settle_zoom();
    });
    on!(on_preview_deselect, |app| {
        app.studio.selected = -1;
        app.studio.refresh_marks();
    });
}
