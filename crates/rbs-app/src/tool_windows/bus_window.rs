//! The Filters window of a track or the master (recording spec, "Bus filter chains";
//! protocol 1.166): Filters… in a track strip's menu or the master strip's menu opens
//! it, centred over the main window; a second Filters… raises it on the other chain.
//! Its rows, Add filter menu and settings are a source's Audio tab's (`FiltersFields`),
//! and every edit goes through the control API's `filter.*` methods.
//!
//! Zero cost when unused (P13): nothing here exists until the window opens.

use std::cell::RefCell;

use slint::ComponentHandle;

use crate::ui::{BusFiltersWindow, GlobalsOf, Theme, Tokens};
use crate::{App, Ctx, UiError, entry, look, window_place};

thread_local! {
    /// The open window and the chain it shows (0 the master, `i + 1` track `i`).
    static WINDOW: RefCell<Option<(BusFiltersWindow, usize)>> = const { RefCell::new(None) };
}

/// Calls `f` with the window while it is open (theme and capture settings).
pub fn each_window(f: impl Fn(&BusFiltersWindow)) {
    WINDOW.with(|w| {
        if let Some((w, _)) = w.borrow().as_ref() {
            f(w);
        }
    });
}

/// Whether the window is open.
pub fn count() -> usize {
    WINDOW.with(|w| usize::from(w.borrow().is_some()))
}

/// After each update: opens the window a Filters… asked for, and puts the chain it
/// shows into it; closes it once its track is gone.
pub fn sync(ctx: &Ctx, app: &mut App) {
    if let Some(index) = app.studio.take_bus_wanted() {
        open(ctx, app, index);
    }
    let Some(index) = WINDOW.with(|w| w.borrow().as_ref().map(|(_, i)| *i)) else {
        return;
    };
    match app.studio.bus_filters_view(index) {
        Some(view) => each_window(|w| show(w, &view)),
        None => close(app),
    }
}

fn show(w: &BusFiltersWindow, view: &crate::studio_ui::filters::BusFiltersView) {
    w.set_data(view.data.clone());
    w.set_bus(view.bus.as_str().into());
    w.set_bus_label(view.label.as_str().into());
    w.set_master(view.master);
    w.set_latency_text(view.latency.as_str().into());
}

fn open(ctx: &Ctx, app: &mut App, index: usize) {
    let raised = WINDOW.with(|w| match w.borrow_mut().as_mut() {
        Some((w, shown)) => {
            *shown = index;
            window_place::raise(w.window());
            true
        }
        None => false,
    });
    if raised {
        return;
    }
    let Ok(w) = BusFiltersWindow::new() else {
        app.show_error(UiError::Other(
            rbs_ui::text::show(&rbs_ui::text::Message::app_w_the_filters_window_cannot_be_opened())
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
    if let Some(view) = app.studio.bus_filters_view(index) {
        show(&w, &view);
    }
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
    let size = slint::LogicalSize::new(t.get_size_bus_filters_w(), t.get_size_bus_filters_h());
    let _ = window_place::show_centred(&w, &app.main, size, app.hidden);
    let _ = crate::exclude_window_from_capture(w.window(), app.bg.exclude_own_window);
    app.capture_applied.1 = usize::MAX;
    app.capture_retry = None;
    WINDOW.with(|x| *x.borrow_mut() = Some((w, index)));
}

/// Closes the window (also before a quit).
pub fn close(_app: &mut App) {
    if let Some((w, _)) = WINDOW.with(|x| x.borrow_mut().take()) {
        let _ = w.hide();
    }
}
