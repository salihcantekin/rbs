//! Quit (ADR-0056 decision 3, ADR-0156): the question while a stream or a recording
//! runs, taking every window away inside the event loop, and the studio's shutdown on
//! its own thread, each step within a budget.

use std::cell::{Cell, RefCell};

use rbs_app::background::{self, Action, LiveState, Request};
use rbs_app::shutdown;
use slint::ComponentHandle;

#[cfg(any(target_os = "macos", windows))]
use crate::preview;
use crate::studio_ui::{self, VerticalOut, rec_state, st_state};
use crate::ui::*;
use crate::{App, Ctx, entry, interact, projector};

thread_local! {
    /// Quit is decided and the shutdown runs (ADR-0156 decision 3): no window comes
    /// back, no request is decided again and studio updates are dropped.
    static QUITTING: Cell<bool> = const { Cell::new(false) };
    /// Follows the shutdown thread's steps (ADR-0156 decision 5).
    static SHUTDOWN: RefCell<Option<shutdown::Watcher>> = const { RefCell::new(None) };
    /// The shutdown's work when its thread could not start: run after the loop.
    static SHUTDOWN_INLINE: RefCell<Option<Vec<shutdown::Work>>> = const { RefCell::new(None) };
    /// The cursor layer being made now, in whole percent (ADR-0247 decision 9): Quit
    /// asks first while it runs.
    static LAYER: Cell<Option<u32>> = const { Cell::new(None) };
    /// Wait was the answer: RBS quits once the layer is done.
    static QUIT_AFTER_LAYER: Cell<bool> = const { Cell::new(false) };
}

/// `Shell.quit-ending`'s code while the cursor layer is being made.
pub(crate) const LAYER_ENDING: i32 = 4;

/// The cursor layer's progress (`Some`, whole percent) or its end (`None`). A quit
/// question about it that is still open is answered as Wait: its reason is gone.
pub(crate) fn layer(app: &App, percent: Option<u32>) {
    LAYER.with(|l| l.set(percent));
    let shell = app.main.global::<Shell>();
    if let Some(p) = percent {
        shell.set_quit_layer_percent(i32::try_from(p.min(100)).unwrap_or(100));
    } else if shell.get_quit_confirm() && shell.get_quit_ending() == LAYER_ENDING {
        shell.set_quit_confirm(false);
        wait_for_layer();
    }
}

/// Wait: quit once the cursor layer is done.
pub(crate) fn wait_for_layer() {
    QUIT_AFTER_LAYER.with(|q| q.set(true));
}

/// Whether Quit is decided ([`QUITTING`]).
pub(crate) fn quitting() -> bool {
    QUITTING.with(Cell::get)
}

/// Looks at the shutdown's progress: ends the loop when every step has finished, ends
/// the process when a step ran past its budget, and otherwise looks again when the
/// running step's budget is over (ADR-0156 decisions 5 and 6).
fn check_shutdown() {
    let state = SHUTDOWN.with(|s| s.borrow_mut().as_mut().map(shutdown::Watcher::check));
    match state {
        None => {}
        Some(shutdown::State::Finished) => {
            SHUTDOWN.with(|s| s.borrow_mut().take());
            // Every output has ended and its file is closed: the computer may sleep.
            rbs_app::keep_awake::release();
            entry::quit_loop();
        }
        Some(shutdown::State::Running { left, .. }) => entry::single_shot(left, check_shutdown),
        Some(shutdown::State::OverBudget(step)) => {
            rbs_core::error!(
                rbs_core::log::Area::App,
                "shutdown did not finish within its budget: {}",
                step.name()
            );
            rbs_crash::exit_unfinished(step.name());
        }
    }
}

/// Quits after a measuring run (`measure_ui`): Quit without the question, on the
/// next turn, since nothing goes out while measuring.
pub(crate) fn quit_after_measure() {
    entry::single_shot(std::time::Duration::ZERO, || {
        let ctx = crate::CTX.with(|c| c.borrow().clone());
        match ctx {
            Some(ctx) => match ctx.app.try_borrow_mut() {
                Ok(mut app) => {
                    let started = std::time::Instant::now();
                    ctx.begin_quit(&mut app);
                    crate::measure_ui::report_close(started.elapsed());
                }
                Err(_) => entry::quit_loop(),
            },
            None => entry::quit_loop(),
        }
    });
}

/// What a quit would end now (ADR-0156 decision 1): a stream from Go live until it has
/// ended, a recording from its start until it has stopped, main or vertical.
fn live_state(s: &studio_ui::StudioUi) -> LiveState {
    LiveState {
        streaming: s.st_state != st_state::OFF || s.vertical_st != VerticalOut::Off,
        recording: s.rec_state != rec_state::OFF || s.vertical_rec != VerticalOut::Off,
        problem: false,
        paused: false,
        held: false,
    }
}

/// What Quit asks about (ADR-0269): [`live_state`], except that a recording the user
/// already stopped does not ask again while it finishes; the shutdown closes it.
fn quit_question(s: &studio_ui::StudioUi) -> LiveState {
    LiveState {
        recording: recording_asks(s.rec_state, s.vertical_rec),
        ..live_state(s)
    }
}

/// A main or vertical recording that starts or runs; not one that is stopping.
fn recording_asks(rec: i32, vertical: VerticalOut) -> bool {
    matches!(rec, rec_state::STARTING | rec_state::RECORDING) || vertical.on()
}

/// The outputs that keep the computer awake (ADR-0263 decision 1): what a quit would
/// end ([`live_state`]) and the virtual camera. An armed replay buffer alone does not
/// count: with "arm on start" it would keep the computer awake for as long as RBS runs.
pub(crate) fn outputs(app: &App) -> rbs_app::keep_awake::Outputs {
    let live = live_state(&app.studio);
    rbs_app::keep_awake::Outputs {
        recording: live.recording,
        streaming: live.streaming,
        camera: app.vcam.is_sending(),
    }
}

impl Ctx {
    /// Hides every RBS window and keeps running (ADR-0056 decisions 3 and 5). On macOS
    /// a window hidden in its full-screen Space leaves that Space empty and the app
    /// looks gone, so full screen ends first and the hide follows (ADR-0180).
    pub(crate) fn hide_all(&self, app: &mut App) {
        #[cfg(target_os = "macos")]
        if crate::title_bar::is_full_screen() {
            let ctx = self.clone();
            crate::title_bar::leave_full_screen_then(&app.main, move || {
                let c = ctx.clone();
                ctx.update(move |app| {
                    if !app.hidden {
                        c.hide_now(app);
                    }
                });
            });
            return;
        }
        self.hide_now(app);
    }

    /// [`Self::hide_all`] now: Settings closes as by its own close button, floating
    /// windows hide without a layout change, the preview unsubscribes and the meters
    /// stop.
    fn hide_now(&self, app: &mut App) {
        if let Some(w) = app.settings.take() {
            let _ = w.hide();
            app.studio.settings_closed();
        }
        app.main.global::<Shell>().set_background_notice(0);
        for f in &app.floats {
            let _ = f.window.hide();
        }
        let _ = app.main.hide();
        #[cfg(any(target_os = "macos", windows))]
        {
            preview::close();
            app.studio.preview_ready = false;
            app.studio.scene_preview_ready = false;
            app.studio.vertical_preview_ready = false;
        }
        // The vertical canvas stops making its picture while nothing can show it (P13);
        // the next sync after showing asks for it again and a new endpoint follows.
        crate::pictures_ui::send(app, false, false, false);
        app.vertical_preview_endpoint = None;
        self.meter_timer.stop();
        app.meters_ui.hidden(&app.studio);
        app.studio.set_properties_shown(false);
        app.hidden = true;
        rbs_app::shell::current().set_hidden(true);
    }

    /// A Close or a Quit (ADR-0056 decision 3, ADR-0156 decision 1). Returns what the
    /// close handler answers the toolkit.
    pub(crate) fn request(&self, request: Request) -> slint::CloseRequestResponse {
        self.decide(request, true);
        slint::CloseRequestResponse::KeepWindowShown
    }

    /// Decides `request`. When the state is borrowed by a callback in progress, it is
    /// decided once more on the next turn (`retry`), then dropped: never a quit without
    /// asking.
    fn decide(&self, request: Request, retry: bool) {
        if quitting() {
            return;
        }
        let Ok(mut app) = self.app.try_borrow_mut() else {
            if retry {
                let ctx = self.clone();
                entry::single_shot(std::time::Duration::ZERO, move || {
                    ctx.decide(request, false);
                });
            } else {
                rbs_core::warn!(
                    rbs_core::log::Area::App,
                    "a close or quit request was dropped: the app was busy"
                );
            }
            return;
        };
        let live = quit_question(&app.studio);
        match background::on_request(&app.bg, request, live, Self::way_back()) {
            Action::Hide { notice: true } => {
                // Said once, in the frame, before the windows go (OK hides them).
                let kind = if cfg!(target_os = "macos") { 1 } else { 2 };
                app.main.global::<Shell>().set_background_notice(kind);
            }
            Action::Hide { notice: false } => {
                self.hide_all(&mut app);
            }
            // Ending a stream or a recording cannot be undone: the frame asks first (U4).
            Action::AskBeforeQuit(ending) => self.ask(&mut app, ending.code()),
            // A cursor layer being made is lost (ADR-0247 decision 9): Wait or Quit anyway.
            Action::Quit if LAYER.with(Cell::get).is_some() => self.ask(&mut app, LAYER_ENDING),
            Action::Quit => self.begin_quit(&mut app),
        }
    }

    /// The quit question about `ending` (`Shell.quit-ending`), in a window the user can see.
    fn ask(&self, app: &mut App, ending: i32) {
        if app.hidden {
            self.show_all(app);
        }
        app.main.window().set_minimized(false);
        let shell = app.main.global::<Shell>();
        shell.set_quit_ending(ending);
        shell.set_quit_confirm(true);
    }

    /// Wait was the answer and the cursor layer is done: quit now.
    pub(crate) fn quit_after_layer(&self, app: &mut App) {
        if LAYER.with(Cell::get).is_none() && QUIT_AFTER_LAYER.with(|q| q.replace(false)) {
            self.begin_quit(app);
        }
    }

    /// Quit (ADR-0156 decisions 3 to 5): saves the layout, takes every window, layer
    /// and the tray away inside the event loop, then stops the studio on the shutdown
    /// thread. The loop runs on until the last step has finished.
    pub(crate) fn begin_quit(&self, app: &mut App) {
        QUITTING.with(|q| q.set(true));
        self.queue.borrow_mut().clear();
        app.exiting = true;
        if app.save_due {
            app.persist_now();
        }
        self.save_timer.stop();
        self.meter_timer.stop();
        self.live_timer.stop();
        // macOS: App Nap must not slow the hidden app's shutdown (ADR-0156 d. 3).
        let _ = rbs_app::shell::current().begin_quit_activity();
        // A second launch now waits for this RBS to end (ADR-0181 decision 2).
        crate::single::closing();
        app.main.global::<Shell>().set_quit_confirm(false);
        if let Some(w) = app.settings.take() {
            let _ = w.hide();
            app.studio.settings_closed();
        }
        for w in [
            app.source_settings.as_ref().map(|w| w.window()),
            app.sync_measure.as_ref().map(|w| w.window()),
            app.obs_import.as_ref().map(|i| i.window.window()),
            app.attributes.as_ref().map(|w| w.window()),
        ]
        .into_iter()
        .flatten()
        {
            let _ = w.hide();
        }
        for f in &app.floats {
            let _ = f.window.hide();
        }
        let _ = app.main.hide();
        // The layers' frames go back before the studio and its publisher stop.
        #[cfg(any(target_os = "macos", windows))]
        preview::close();
        projector::close_all();
        interact::close_all();
        crate::voice_window::close(app);
        crate::tool_windows::bus_window::close(app);
        // No tray icon while closing (ADR-0156 decision 7); the single-instance event
        // went with `single::closing` above.
        #[cfg(windows)]
        {
            app.tray = None;
        }
        // What stops off this thread, in `shutdown::STEPS` order.
        let remote = app.studio.stop_remote();
        let host = app.studio.host.take();
        let saver = app.studio.user.take_saver();
        let work: Vec<shutdown::Work> = vec![
            Box::new(move || drop(remote)),
            Box::new(move || drop(host)),
            Box::new(move || {
                if let Some(saver) = saver {
                    saver.flush();
                    drop(saver);
                }
            }),
        ];
        let clock = std::sync::Arc::new(rbs_core::time::MonotonicClock::new());
        match shutdown::start(work, clock, || {
            let _ = entry::invoke(check_shutdown);
        }) {
            Ok(watcher) => {
                SHUTDOWN.with(|s| *s.borrow_mut() = Some(watcher));
                check_shutdown();
            }
            Err(not_started) => {
                rbs_core::error!(
                    rbs_core::log::Area::App,
                    "the shutdown thread did not start ({}); stopping after the loop",
                    not_started.error
                );
                SHUTDOWN_INLINE.with(|s| *s.borrow_mut() = Some(not_started.work));
                entry::quit_loop();
            }
        }
    }

    /// After the event loop: Quit did all of it inside the loop (ADR-0156 decisions 3
    /// to 5), unless the shutdown thread could not start, whose work runs here; a loop
    /// that ended some other way stops as before ADR-0156.
    pub(crate) fn after_loop(&self, main: &MainWindow) {
        let ctx = self;
        if let Some(work) = SHUTDOWN_INLINE.with(|s| s.borrow_mut().take()) {
            for step in work {
                let _ = rbs_crash::contain(step);
            }
        } else if !quitting() {
            // The loop ended some other way: stop as before ADR-0156.
            let _ = main.hide();
            // The layer's frames go back before the studio and its publisher stop.
            #[cfg(any(target_os = "macos", windows))]
            preview::close();
            projector::close_all();
            interact::close_all();
            if let Ok(mut app) = ctx.app.try_borrow_mut() {
                if app.save_due {
                    app.persist_now();
                }
                // Disconnects remote control apps, then stops the studio and joins its thread.
                app.studio.stop_remote();
                app.studio.host = None;
                // The last changes reach the disk before the app ends.
                app.studio.user.flush();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ADR-0269 (owner, 2026-12-18): once Stop is pressed, Quit no longer asks
    /// "Stop recording and quit?" (SC-PC: the first quit after a stop seemed ignored).
    #[test]
    fn a_stopping_recording_does_not_ask_before_quitting() {
        assert!(!recording_asks(rec_state::STOPPING, VerticalOut::Off));
        assert!(!recording_asks(rec_state::OFF, VerticalOut::Off));
        assert!(!recording_asks(rec_state::OFF, VerticalOut::Ending));
        assert!(!recording_asks(rec_state::STOPPING, VerticalOut::Ending));
    }

    #[test]
    fn a_starting_or_running_recording_still_asks() {
        for rec in [rec_state::STARTING, rec_state::RECORDING] {
            assert!(recording_asks(rec, VerticalOut::Off), "{rec}");
        }
        for vertical in [VerticalOut::Starting, VerticalOut::On] {
            assert!(recording_asks(rec_state::OFF, vertical), "{vertical:?}");
            assert!(
                recording_asks(rec_state::STOPPING, vertical),
                "{vertical:?}"
            );
        }
    }
}
