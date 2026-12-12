//! A browser source's Page tab (ADR-0109, ADR-0132, ADR-0149).

use crate::file_pickers::pick_page_file;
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
        sources.on_set_browser_value,
        |app, id: i32, key: slint::SharedString, value: slint::SharedString| {
            app.studio
                .set_browser_value(id, key.as_str(), value.as_str());
        }
    );
    on!(
        sources.on_set_browser_number,
        |app, id: i32, key: slint::SharedString, value: f32| {
            app.studio.set_browser_number(id, key.as_str(), value);
        }
    );
    on!(
        sources.on_set_browser_flag,
        |app, id: i32, key: slint::SharedString, value: bool| {
            app.studio.set_browser_flag(id, key.as_str(), value);
        }
    );
    on!(sources.on_set_browser_local, |app, id: i32, local: bool| {
        app.studio.set_browser_local(id, local);
        if local {
            pick_page_file(id);
        }
    });
    on!(sources.on_choose_browser_file, |_app, id: i32| {
        pick_page_file(id);
    });
    on!(sources.on_browser_reload, |app, id: i32, bypass: bool| {
        app.studio.browser_reload(id, bypass);
    });
    on!(
        sources.on_browser_run_script,
        |app, id: i32, script: slint::SharedString| {
            app.studio.browser_run_script(id, script.as_str());
        }
    );
    on!(sources.on_browser_interact, |app, id: i32| {
        app.studio.browser_interact(id);
    });
    on!(sources.on_browser_forget_sign_in, |app, id: i32| {
        app.studio.browser_forget_sign_in(id);
    });
    on!(sources.on_open_browser_engine, |app| {
        app.studio.open_add_on = Some(rbs_app::add_ons::BROWSER_ENGINE.to_owned());
    });
}
