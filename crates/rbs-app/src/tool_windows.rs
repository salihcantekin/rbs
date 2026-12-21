//! Secondary tool windows: Source settings, Measure sync offset, Attributes, and the
//! Filters window of a track or the master.

use super::*;

pub(crate) mod bus_window;

/// After each update: the Source settings window follows its content, and the Filters
/// window of a track or the master opens or shows its chain.
pub(crate) fn fit_tool_windows(ctx: &Ctx, app: &mut App) {
    fit_source_settings(ctx, app);
    bus_window::sync(ctx, app);
}

/// How the Source settings window follows its content (design system, "Source
/// settings window size").
#[derive(Default)]
pub(crate) struct SourceSettingsFit {
    /// Created, not shown yet: it shows once the settings arrived, at their height.
    pending_show: bool,
    /// The settings arrived; the window shows on the next turn of the event loop,
    /// once the cards they add are built and measured.
    arrived: bool,
    /// The size the window was last given, in logical pixels.
    last: Option<slint::LogicalSize>,
    /// False once the user resized the window: their size stays.
    follow: bool,
}

/// How long a new Source settings window waits for the settings before it shows
/// anyway (with "Loading the settings…").
pub(crate) const SOURCE_SETTINGS_SHOW_WAIT: Duration = Duration::from_millis(250);

/// Shows a new Source settings window at its content's height, centred on the main
/// window, and afterwards follows the content until the user resizes the window.
pub(crate) fn fit_source_settings(ctx: &Ctx, app: &mut App) {
    let Some(w) = &app.source_settings else {
        return;
    };
    if !w.get_loaded() {
        return;
    }
    let fit = w.get_fit_height();
    let fitting = &mut app.source_settings_fit;
    if fitting.pending_show && !fitting.arrived {
        fitting.arrived = true;
        let c = ctx.clone();
        entry::single_shot(Duration::ZERO, move || c.update(|_| {}));
        return;
    }
    if fitting.pending_show {
        fitting.pending_show = false;
        // The size `show_centred` keeps: within the room on the main window's screen.
        let wanted = slint::LogicalSize::new(w.global::<Tokens>().get_size_floating_w(), fit);
        let room = rbs_app::window_fit::screen_of(app.main.window()).map(|s| s.room());
        let size = rbs_app::window_fit::fit(wanted, slint::LogicalSize::new(0.0, 0.0), room);
        let fit = size.height;
        w.window().set_size(size);
        w.set_fitted_height(fit);
        fitting.last = Some(size);
        fitting.follow = true;
        let _ = window_place::show_centred(w, &app.main, size, app.hidden);
        let _ = exclude_window_from_capture(w.window(), app.bg.exclude_own_window);
        app.capture_applied.1 = usize::MAX;
        return;
    }
    let Some(last) = fitting.last else {
        return;
    };
    if !fitting.follow || (fit - last.height).abs() < 0.5 {
        return;
    }
    let now = w.window().size().to_logical(w.window().scale_factor());
    // A size other than the one given last: the user resized the window.
    if (now.width - last.width).abs() > 1.0 || (now.height - last.height).abs() > 1.0 {
        fitting.follow = false;
        return;
    }
    // Never taller than the screen has room for: the content scrolls then.
    let room = rbs_app::window_fit::screen_of(w.window()).map(|s| s.room().height);
    let fit = match room {
        Some(r) if r > 0.0 => fit.min(r),
        _ => fit,
    };
    if (fit - last.height).abs() < 0.5 {
        return;
    }
    // Grow or shrink about the same centre line, as the window was centred when it
    // opened (it may have shown with "Loading the settings…" at the least height).
    let scale = w.window().scale_factor();
    let at = w.window().position();
    let shift = ((fit - last.height) * scale / 2.0).round() as i32;
    w.window()
        .set_position(slint::PhysicalPosition::new(at.x, (at.y - shift).max(0)));
    let size = slint::LogicalSize::new(now.width, fit);
    w.window().set_size(size);
    w.set_fitted_height(fit);
    // Grown near the screen's lower edge: moved up onto the screen.
    rbs_app::window_fit::keep_on_screen(w.window());
    fitting.last = Some(size);
}

pub(crate) fn open_source_settings(ctx: &Ctx, app: &mut App, id: i32) {
    app.studio.request_source_settings(id);
    if let Some(w) = &app.source_settings {
        // Already open: bring it forward; keep the place the user left it. Another
        // source's settings size the window again, from where it is.
        window_place::raise(w.window());
        let fitting = &mut app.source_settings_fit;
        if !fitting.pending_show {
            fitting.follow = true;
            fitting.last = Some(w.window().size().to_logical(w.window().scale_factor()));
        }
        return;
    }
    let Ok(w) = SourceSettingsWindow::new() else {
        app.show_error(UiError::Other(rbs_ui::text::show(
            &rbs_ui::text::Message::app_w_the_source_settings_window_cannot_be_opened(),
        )));
        return;
    };
    rbs_app::window_events::install(&w);
    look::apply(
        &w.global::<Theme>(),
        &w.global::<Tokens>(),
        ctx.look.borrow().as_ref(),
    );
    install_studio(&w.globals(), ctx);
    install_experience(&w.global::<Experience>());
    // Its cards fold under their titles like the Settings window's: without this the
    // window never answers which are closed, so a click on a title changed nothing.
    install_sections(&w.global::<Sections>(), ctx);
    app.studio.attach_models(&w.globals());
    let c = ctx.clone();
    entry::on_close_requested(w.window(), move || {
        c.update(|app| {
            app.source_settings = None;
            app.studio.source_settings_closed();
        });
        slint::CloseRequestResponse::HideWindow
    });
    let (weak, c) = (w.as_weak(), ctx.clone());
    w.on_dismiss(move || {
        entry::guard(|| {
            if let Some(w) = weak.upgrade() {
                let _ = w.hide();
            }
            c.update(|app| {
                app.source_settings = None;
                app.studio.source_settings_closed();
            });
        });
    });
    let c = ctx.clone();
    w.on_fit_changed(move || entry::guard(|| c.update(|_| {})));
    // The width first: wrapped text measures against it, so `fit-height` read before
    // the window has a width would be far too tall.
    let t = w.global::<Tokens>();
    w.window().set_size(slint::LogicalSize::new(
        t.get_size_floating_w(),
        t.get_size_floating_min_h(),
    ));
    experience_ui::set_levels(&w.global::<Experience>(), app.bg.experience());
    // Shown by `fit_source_settings` once the settings arrived, at their height.
    app.source_settings_fit = SourceSettingsFit {
        pending_show: true,
        ..SourceSettingsFit::default()
    };
    let c = ctx.clone();
    entry::single_shot(SOURCE_SETTINGS_SHOW_WAIT, move || {
        c.update(|app| {
            let Some(w) = &app.source_settings else {
                return;
            };
            let fitting = &mut app.source_settings_fit;
            if !std::mem::take(&mut fitting.pending_show) {
                return;
            }
            let t = w.global::<Tokens>();
            let size =
                slint::LogicalSize::new(t.get_size_floating_w(), t.get_size_floating_min_h());
            w.window().set_size(size);
            w.set_fitted_height(size.height);
            fitting.last = Some(size);
            fitting.follow = true;
            let _ = window_place::show_centred(w, &app.main, size, app.hidden);
            let _ = exclude_window_from_capture(w.window(), app.bg.exclude_own_window);
            app.capture_applied.1 = usize::MAX;
        });
    });
    app.capture_applied.1 = usize::MAX;
    app.capture_retry = None;
    app.source_settings = Some(w);
}

/// Opens the Measure sync offset window for a source (ADR-0126 step 6), or brings it
/// forward with that source's content.
pub(crate) fn open_sync_measure(ctx: &Ctx, app: &mut App, id: i32) {
    app.studio.open_sync_measure(id);
    if let Some(w) = &app.sync_measure {
        w.set_ref_index(-1);
        window_place::raise(w.window());
        return;
    }
    let Ok(w) = SyncMeasureWindow::new() else {
        app.show_error(UiError::Other(rbs_ui::text::show(
            &rbs_ui::text::Message::app_w_the_measure_sync_offset_window_cannot_be(),
        )));
        return;
    };
    rbs_app::window_events::install(&w);
    look::apply(
        &w.global::<Theme>(),
        &w.global::<Tokens>(),
        ctx.look.borrow().as_ref(),
    );
    install_studio(&w.globals(), ctx);
    app.studio.attach_models(&w.globals());
    let c = ctx.clone();
    entry::on_close_requested(w.window(), move || {
        c.update(|app| {
            app.sync_measure = None;
            app.studio.sync_measure_closed();
        });
        slint::CloseRequestResponse::HideWindow
    });
    let (weak, c) = (w.as_weak(), ctx.clone());
    w.on_dismiss(move || {
        entry::guard(|| {
            if let Some(w) = weak.upgrade() {
                let _ = w.hide();
            }
            c.update(|app| {
                app.sync_measure = None;
                app.studio.sync_measure_closed();
            });
        });
    });
    let t = w.global::<Tokens>();
    let size = slint::LogicalSize::new(
        t.get_size_menu_md() + t.get_space_8() * 3.0,
        t.get_size_floating_h() / 2.0,
    );
    let _ = window_place::show_centred(&w, &app.main, size, app.hidden);
    let _ = exclude_window_from_capture(w.window(), app.bg.exclude_own_window);
    app.capture_applied.1 = usize::MAX;
    app.capture_retry = None;
    app.sync_measure = Some(w);
}

/// Opens the Paste attributes (`paste`) or Reset source window for a source (ADR-0133
/// decision 8), or brings it forward with that content.
pub(crate) fn open_attributes(ctx: &Ctx, app: &mut App, id: i32, paste: bool) {
    app.studio.open_attributes(id, paste);
    if let Some(w) = &app.attributes {
        window_place::raise(w.window());
        return;
    }
    let Ok(w) = AttributesWindow::new() else {
        app.show_error(UiError::Other(rbs_ui::text::show(
            &rbs_ui::text::Message::app_w_this_window_cannot_be_opened(),
        )));
        return;
    };
    rbs_app::window_events::install(&w);
    look::apply(
        &w.global::<Theme>(),
        &w.global::<Tokens>(),
        ctx.look.borrow().as_ref(),
    );
    install_studio(&w.globals(), ctx);
    app.studio.attach_models(&w.globals());
    let c = ctx.clone();
    entry::on_close_requested(w.window(), move || {
        c.update(|app| {
            app.attributes = None;
            app.studio.attributes_closed();
        });
        slint::CloseRequestResponse::HideWindow
    });
    let (weak, c) = (w.as_weak(), ctx.clone());
    w.on_dismiss(move || {
        entry::guard(|| {
            if let Some(w) = weak.upgrade() {
                let _ = w.hide();
            }
            c.update(|app| {
                app.attributes = None;
                app.studio.attributes_closed();
            });
        });
    });
    let t = w.global::<Tokens>();
    let width = if paste {
        t.get_size_menu_md() * 2.0 + t.get_space_8() * 2.0
    } else {
        t.get_size_menu_md() + t.get_space_8() * 2.0
    };
    let size = slint::LogicalSize::new(width, t.get_size_floating_h() * 1.6);
    let _ = window_place::show_centred(&w, &app.main, size, app.hidden);
    let _ = exclude_window_from_capture(w.window(), app.bg.exclude_own_window);
    app.capture_applied.1 = usize::MAX;
    app.capture_retry = None;
    app.attributes = Some(w);
}

/// Leaves the windows their own modules keep (Rule, Interact, Voice check) out of a
/// screen capture, or puts them back; `false` when one refused. Only the projector
/// stays capturable, because sharing apps take it (ADR-0125).
pub(crate) fn exclude_module_windows(exclude: bool) -> bool {
    let ok = Cell::new(true);
    let one = |w: &slint::Window| ok.set(exclude_window_from_capture(w, exclude) && ok.get());
    automation_rule::each_window(|w| one(w.window()));
    crate::browser_panel_dialog::each_window(|w| one(w.window()));
    interact::each_window(|w| one(w.window()));
    voice_window::each_window(|w| one(w.window()));
    bus_window::each_window(|w| one(w.window()));
    ok.get()
}

/// How many windows their own modules keep open (Rule, Interact, Voice check).
pub(crate) fn module_window_count() -> usize {
    automation_rule::count()
        + interact::count()
        + voice_window::count()
        + bus_window::count()
        + crate::browser_panel_dialog::count()
}
