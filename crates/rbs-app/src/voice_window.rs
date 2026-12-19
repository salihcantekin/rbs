//! The Voice check window (ADR-0236): Settings › Audio › Voice check opens it, centred
//! over the Settings window (or the main window), so the steps of a check are in front
//! of the user. It shows the same `Mixer.voice` state as the card; its Start, Cancel and
//! Apply are the card's calls. Closing it ends a check that still runs.
//!
//! Zero cost when unused (P13): nothing here exists until the window opens.

use std::cell::RefCell;

use slint::ComponentHandle;

use crate::studio_ui::StudioUi;
use crate::ui::{GlobalsOf, Theme, Tokens, VoiceCheckWindow};
use crate::{App, Ctx, UiError, entry, look, window_place};

thread_local! {
    static WINDOW: RefCell<Option<VoiceCheckWindow>> = const { RefCell::new(None) };
}

/// Calls `f` with the window while it is open (theme and capture settings).
pub fn each_window(f: impl Fn(&VoiceCheckWindow)) {
    WINDOW.with(|w| {
        if let Some(w) = w.borrow().as_ref() {
            f(w);
        }
    });
}

/// Whether the window is open.
pub fn count() -> usize {
    WINDOW.with(|w| usize::from(w.borrow().is_some()))
}

/// Pushes the check's state into the open window.
pub fn push(studio: &StudioUi) {
    each_window(|w| studio.push_voice(&w.globals()));
}

/// Opens the window, or brings it forward.
pub fn open(ctx: &Ctx, app: &mut App) {
    if count() > 0 {
        each_window(|w| window_place::raise(w.window()));
        return;
    }
    let Ok(w) = VoiceCheckWindow::new() else {
        app.show_error(UiError::Other(
            rbs_ui::text::show(
                &rbs_ui::text::Message::app_w_the_voice_check_window_cannot_be_opened(),
            )
            .into(),
        ));
        return;
    };
    rbs_app::window_events::install(&w);
    look::apply(
        &w.global::<Theme>(),
        &w.global::<Tokens>(),
        ctx.look.borrow().as_ref(),
    );
    crate::install_studio(&w.globals(), ctx);
    app.studio.attach_models(&w.globals());
    app.studio.voice_window_shown(true);
    app.studio.push_voice(&w.globals());
    let c = ctx.clone();
    entry::on_close_requested(w.window(), move || {
        c.update(close);
        slint::CloseRequestResponse::HideWindow
    });
    let (weak, c) = (w.as_weak(), ctx.clone());
    w.on_dismiss(move || {
        entry::guard(|| {
            if let Some(w) = weak.upgrade() {
                let _ = w.hide();
            }
            c.update(close);
        });
    });
    let t = w.global::<Tokens>();
    let size = slint::LogicalSize::new(t.get_size_voice_check_w(), t.get_size_voice_check_h());
    let _ = match &app.settings {
        Some(s) => window_place::show_centred(&w, s, size, app.hidden),
        None => window_place::show_centred(&w, &app.main, size, app.hidden),
    };
    let _ = crate::exclude_window_from_capture(w.window(), app.bg.exclude_own_window);
    app.capture_applied.1 = usize::MAX;
    app.capture_retry = None;
    WINDOW.with(|x| *x.borrow_mut() = Some(w));
}

/// Closes the window (also before a quit): a check that still runs is cancelled.
pub fn close(app: &mut App) {
    if let Some(w) = WINDOW.with(|x| x.borrow_mut().take()) {
        let _ = w.hide();
    }
    app.studio.voice_window_shown(false);
}
