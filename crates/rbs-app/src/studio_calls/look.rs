//! The look library, stamps, fills, filter levels and the settings they open.

use crate::entry;
use crate::file_pickers::pick_png;
use crate::meters_ui;
use crate::studio_ui;
use crate::ui::FilterLevels;
use crate::ui::Globals;
use crate::{App, Ctx};

pub(super) fn install(g: &Globals<'_>, ctx: &Ctx) {
    macro_rules! on {
        ($($name:ident).+, |$app:ident $(, $arg:ident : $ty:ty)*| $body:block) => {{
            let ctx = ctx.clone();
            g.$($name).+(move |$($arg: $ty),*| ctx.update(move |$app: &mut App| $body));
        }};
    }
    on!(sources.on_library_shown, |app, picture_px: i32| {
        app.studio.library_shown(picture_px);
    });
    on!(sources.on_apply_look, |app, id: slint::SharedString| {
        app.studio.apply_look(id.as_str());
    });
    on!(sources.on_add_sample, |app, id: slint::SharedString| {
        app.studio.add_sample(id.as_str());
    });
    on!(sources.on_apply_look_at, |app, index: i32| {
        app.studio.apply_look_at(index);
    });
    on!(sources.on_add_stamp, |app, kind: i32| {
        app.studio.add_stamp(kind);
    });
    on!(sources.on_add_image, |_app| {
        pick_png();
    });
    on!(
        sources.on_set_source_fill,
        |app, id: i32, color: slint::SharedString| {
            app.studio.set_source_fill(id, color.as_str());
        }
    );
    on!(
        sources.on_open_filter_settings,
        |app, source: i32, filter: i32| {
            app.studio.select_filter(source, filter);
            app.show_source_properties(source, 1);
            app.bump_look_reveal();
        }
    );
    on!(sources.on_open_shape_settings, |app, source: i32| {
        let _ = app.session.set_section_closed("properties.shape", false);
        app.show_source_properties(source, 0);
        app.bump_look_reveal();
    });
    on!(
        sources.on_open_look_settings,
        |app, id: slint::SharedString| {
            let Some((source, tab, filter)) = app.studio.look_target(id.as_str()) else {
                return;
            };
            if tab == 0 {
                let _ = app.session.set_section_closed("properties.shape", false);
            }
            if let Some(filter) = filter {
                app.studio.select_filter(source, filter);
            }
            app.show_source_properties(source, tab);
            app.bump_look_reveal();
        }
    );
    {
        let ctx = ctx.clone();
        g.sources.on_filter_levels(move |filter: i32| {
            entry::guard_or(FilterLevels::default, || {
                let (input, reduction) = ctx
                    .app
                    .try_borrow()
                    .map_or((0.0, 0.0), |app| meters_ui::gate_levels(&ctx, &app, filter));
                FilterLevels { input, reduction }
            })
        });
    }
    g.on_fit_path(|commands, vb_w, vb_h, w, h| {
        entry::guard_or(slint::SharedString::default, || {
            studio_ui::filters::fit_path(&commands, vb_w, vb_h, w, h).into()
        })
    });
}
