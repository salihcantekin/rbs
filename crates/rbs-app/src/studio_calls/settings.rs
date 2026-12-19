//! Settings pages General, Remote control and AI tools.

use crate::ui::GlobalsOf;
use rbs_app::background;
use rbs_ui::text::Message as Msg;

/// `message` in the window's words.
fn t(message: &Msg) -> String {
    rbs_app::host_text::text(message)
}

use rbs_app::background::OnClose;

use crate::UiError;
use crate::swap_setting;
use crate::ui::Globals;
use crate::{App, Ctx};

pub(super) fn install(g: &Globals<'_>, ctx: &Ctx) {
    macro_rules! on {
        ($name:ident, |$app:ident $(, $arg:ident : $ty:ty)*| $body:block) => {{
            let ctx = ctx.clone();
            g.$name(move |$($arg: $ty),*| ctx.update(move |$app: &mut App| $body));
        }};
    }
    // Settings, General (ADR-0113 decision 2): takes effect at once.
    on!(on_set_experience, |app, i: i32| {
        Ctx::set_experience(app, background::Experience::from_index(i));
    });
    // Settings, General, Language (ADR-0273 decision 6): shows at once.
    on!(on_set_language, |app, i: i32| {
        crate::language_page::picked(app, i);
    });
    // Settings, General (ADR-0056 decision 1): takes effect at once.
    on!(on_set_on_close, |app, i: i32| {
        let on_close = if i == 1 {
            OnClose::KeepRunning
        } else {
            OnClose::Quit
        };
        if on_close.supported() && app.bg.on_close != on_close {
            app.bg.on_close = on_close;
            if let Err(e) = background::save(&app.config, &app.bg) {
                app.show_error(UiError::Other(t(&Msg::app_setting_not_saved(
                    e.to_string(),
                ))));
            }
        }
    });
    // Settings, General (ADR-0098): the next transition follows it.
    on!(on_set_exclude_own_window, |app, on: bool| {
        if app.bg.exclude_own_window != on {
            app.bg.exclude_own_window = on;
            if let Err(e) = background::save(&app.config, &app.bg) {
                app.show_error(UiError::Other(t(&Msg::app_setting_not_saved(
                    e.to_string(),
                ))));
            }
            let exclude = app.bg.exclude_own_window;
            app.main.globals().set_exclude_own_window(exclude);
            if let Some(w) = &app.settings {
                w.globals().set_exclude_own_window(exclude);
            }
        }
    });
    // Settings › Audio, Silence check: Record and Go live ask first without a microphone.
    on!(on_set_warn_silent, |app, on: bool| {
        app.set_warn_silent(on);
        let warn = app.bg.warn_silent;
        app.main.globals().set_warn_silent(warn);
        if let Some(w) = &app.settings {
            w.globals().set_warn_silent(warn);
        }
    });
    // Settings › General, Problems: the strip on the Program panel (ADR-0237).
    on!(on_set_automation_on, |app, on: bool| {
        app.set_automation_on(on);
    });
    on!(on_set_show_problems, |app, on: bool| {
        app.set_show_problems(on);
    });
    on!(on_set_swap_after_transition, |app, on: bool| {
        swap_setting::set(app, on);
    });
    on!(on_set_show_tbar, |app, on: bool| {
        if app.bg.show_tbar != on {
            app.bg.show_tbar = on;
            let g = app.main.globals();
            // A T-bar held part way is cancelled with it (ADR-0135 decision 6).
            if !on && g.get_tbar() > 0.0 {
                g.set_tbar(0.0);
                app.studio.transition_progress(0.0);
            }
            g.set_show_tbar(on);
            if let Some(w) = &app.settings {
                w.globals().set_show_tbar(on);
            }
            if let Err(e) = background::save(&app.config, &app.bg) {
                app.show_error(UiError::Other(t(&Msg::app_setting_not_saved(
                    e.to_string(),
                ))));
            }
        }
    });
    // Settings › General › Toolbar: the Settings button (owner, 2026-12-16).
    on!(on_set_show_settings_button, |app, on: bool| {
        if app.bg.settings_button != on {
            app.bg.settings_button = on;
            app.main.globals().set_show_settings_button(on);
            if let Some(w) = &app.settings {
                w.globals().set_show_settings_button(on);
            }
            if let Err(e) = background::save(&app.config, &app.bg) {
                app.show_error(UiError::Other(t(&Msg::app_setting_not_saved(
                    e.to_string(),
                ))));
            }
        }
    });
    on!(on_set_rc_enabled, |app, on: bool| {
        app.studio.set_remote_enabled(on);
    });
    on!(on_set_rc_port, |app, text: slint::SharedString| {
        app.studio.set_remote_port(&text);
    });
    // Output profile and Scene collection menus (ADR-0051).
    on!(on_create_token, |app,
                          name: slint::SharedString,
                          access: i32| {
        app.studio.create_token(&name, access);
    });
    on!(on_revoke_token, |app, i: i32| {
        app.studio.revoke_token(i);
    });
    on!(on_dismiss_new_token, |app| {
        app.studio.dismiss_new_token();
    });
    on!(on_copy_token, |app, i: i32| {
        app.studio.copy_token(i);
    });
    on!(on_copy_done, |app| {
        app.studio.copy_done();
    });
    on!(on_undo_revoke, |app| {
        app.studio.undo_revoke();
    });
    on!(on_set_rc_network, |app, on: bool| {
        app.studio.set_network(on);
    });
    on!(on_set_rc_remote_admin, |app, on: bool| {
        app.studio.set_remote_admin(on);
    });
    on!(
        on_rc_use_own,
        |app, cert: slint::SharedString, key: slint::SharedString| {
            app.studio.use_own_certificate(&cert, &key);
        }
    );
    on!(on_rc_use_generated, |app| {
        app.studio.use_generated_certificate();
    });
    on!(on_rc_new_key, |app| {
        app.studio.new_key();
    });
    // Settings, AI tools (ADR-0134).
    on!(on_ai_start, |app| {
        app.studio.ai_start();
    });
    on!(on_ai_stop, |app| {
        app.studio.ai_stop();
    });
    on!(on_set_ai_autostart, |app, on: bool| {
        app.studio.set_ai_autostart(on);
    });
    on!(on_set_ai_access, |app, i: i32| {
        app.studio.set_ai_access(i);
    });
    on!(on_set_ai_irreversible, |app, on: bool| {
        app.studio.set_ai_irreversible(on);
    });
    on!(on_ai_new_token, |app| {
        app.studio.ai_new_token();
    });
    on!(on_pick_ai_tool, |app, i: i32| {
        app.studio.pick_ai_tool(i);
    });
    on!(on_ai_show_config, |app| {
        app.studio.ai_show_config();
    });
}
