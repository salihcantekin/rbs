//! Whether the window reads levels, told to the control thread (F-15 of the 2026-11
//! resource audit; ADR-0169 decision 6; spec `docs/specs/audio-graph.md`, "Mixer").
//!
//! The window reads them while a Mixer is shown in a window that is not hidden, and
//! while a noise gate's bar in Properties shows its levels: on its native layer in the
//! main window (ADR-0035), fed by the meter tick, or else through its own 30 Hz timer,
//! which exists only while the gate's section is open and Slint draws the bar (a second
//! without a read ends it).
//!
//! It also runs the meter timers: the Mixer's while a Mixer shows meters, and the gate
//! layer's while the gate bar is on its layer and the Mixer's timer does not run (one
//! timer feeds both when it does).
//! With every window hidden (Keep RBS running, ADR-0056) nothing reads them, so the
//! mixer drops them and the audio branch rests unless something else reads it.

use std::cell::Cell;
use std::time::Duration;

use crate::meter_bridge::{self, Which};
use crate::studio_ui::{self, StudioUi};
use crate::ui::MainWindow;
use crate::{App, Ctx, entry};
use rbs_app::studio_host::Command;

/// A gate bar that has not read its levels for this long is gone.
const GATE_QUIET: Duration = Duration::from_secs(1);

/// Who in the window reads levels, and what the control thread was last told.
#[derive(Default)]
pub(crate) struct Readers {
    sent: Cell<bool>,
    mixer: Cell<bool>,
    gate: Cell<bool>,
    quiet: slint::Timer,
    /// The gate bar is on its native layer, fed by the meter tick.
    gate_native: Cell<bool>,
    /// The gate layer's refresh while the Mixer's meter timer does not run.
    pub(crate) gate_timer: slint::Timer,
}

impl Readers {
    /// The Mixer is shown in a window that is not hidden, or not.
    pub(crate) fn mixer(&self, studio: &StudioUi, shown: bool) {
        self.mixer.set(shown);
        self.send(studio);
    }

    /// Every window is hidden: nothing reads.
    pub(crate) fn hidden(&self, studio: &StudioUi) {
        self.mixer.set(false);
        self.gate.set(false);
        self.quiet.stop();
        self.gate_native.set(false);
        self.gate_timer.stop();
        self.send(studio);
    }

    fn send(&self, studio: &StudioUi) {
        let on = self.mixer.get() || self.gate.get() || self.gate_native.get();
        if on != self.sent.get() {
            studio.send(Command::SetMetersUi(on));
            self.sent.set(on);
        }
    }
}

/// The main window's meter layers (ADR-0035) learn where their bars are, and the gate
/// layer tells when it starts or stops drawing.
pub(crate) fn install(main: &MainWindow, ctx: &Ctx) {
    meter_bridge::install(main);
    let ctx = ctx.clone();
    meter_bridge::set_gate_hook(move |native| {
        // Told from inside a sync or a redraw: next turn.
        let ctx = ctx.clone();
        entry::single_shot(Duration::ZERO, move || gate_native(&ctx, native));
    });
}

/// After a layout sync: the meter timers, and what the Mixer and Properties read while
/// shown.
pub(crate) fn sync(ctx: &Ctx, app: &mut App, mixer_shown: bool) {
    if mixer_shown && app.studio.has_meters() {
        if !ctx.meter_timer.running() {
            let c = ctx.clone();
            entry::start(
                &ctx.meter_timer,
                slint::TimerMode::Repeated,
                studio_ui::METER_PERIOD,
                move || c.meter_tick(),
            );
        }
    } else {
        ctx.meter_timer.stop();
    }
    app.meters_ui.mixer(&app.studio, mixer_shown);
    let properties = properties_shown(app);
    app.studio.set_properties_shown(properties);
    // The gate layer serves Properties in the main window only.
    let main = !app.hidden && !crate::pictures_ui::covered() && shown_in(&app.main_models.stacks);
    meter_bridge::set_wanted(&app.main, Which::Gate, main);
    gate_timer(ctx, app);
}

/// One meter refresh: the Mixer's meters, then the gate bar on its layer.
pub(crate) fn tick(app: &mut App) {
    app.studio.tick_meters();
    gate_tick(app);
}

/// The gate bar's levels to its layer, while it draws them.
fn gate_tick(app: &App) {
    if let Some(filter) = meter_bridge::gate_filter() {
        let (input, reduction) = app.studio.filter_levels(filter);
        meter_bridge::gate_show(input, reduction);
    }
}

/// The gate layer started or stopped drawing the gate bar. Stopped, the bar's own timer
/// reads through [`gate_levels`] while it still shows.
fn gate_native(ctx: &Ctx, native: bool) {
    let Ok(app) = ctx.app.try_borrow() else {
        // In use: once it is free.
        let ctx = ctx.clone();
        entry::single_shot(Duration::ZERO, move || gate_native(&ctx, native));
        return;
    };
    let r = &app.meters_ui;
    if r.gate_native.replace(native) == native {
        return;
    }
    r.send(&app.studio);
    gate_timer(ctx, &app);
    if native {
        gate_tick(&app);
    }
}

/// The gate layer's own refresh runs while the gate bar is on its layer and the Mixer's
/// meter timer (whose tick feeds it too) does not.
fn gate_timer(ctx: &Ctx, app: &App) {
    let r = &app.meters_ui;
    if !r.gate_native.get() || ctx.meter_timer.running() {
        r.gate_timer.stop();
        return;
    }
    if !r.gate_timer.running() {
        let c = ctx.clone();
        entry::start(
            &r.gate_timer,
            slint::TimerMode::Repeated,
            studio_ui::METER_PERIOD,
            move || {
                if let Ok(app) = c.app.try_borrow() {
                    gate_tick(&app);
                }
            },
        );
    }
}

/// A gate bar's read of `filter`'s levels: the window reads levels until a read is
/// [`GATE_QUIET`] late.
pub(crate) fn gate_levels(ctx: &Ctx, app: &App, filter: i32) -> (f32, f32) {
    let r = &app.meters_ui;
    // A bar in a Properties panel that is not on screen (a hidden window, a stack
    // showing another tab) still reads: it does not count, so its quiet time runs.
    if !properties_shown(app) {
        return app.studio.filter_levels(filter);
    }
    if r.gate.get() {
        r.quiet.restart();
    } else {
        r.gate.set(true);
        r.send(&app.studio);
        let ctx = ctx.clone();
        crate::entry::start(
            &r.quiet,
            slint::TimerMode::SingleShot,
            GATE_QUIET,
            move || {
                if let Ok(app) = ctx.app.try_borrow() {
                    app.meters_ui.gate.set(false);
                    app.meters_ui.send(&app.studio);
                }
            },
        );
    }
    app.studio.filter_levels(filter)
}

/// Properties is the shown tab of a stack in the main window or a floating one, and
/// not every window is hidden.
fn properties_shown(app: &App) -> bool {
    !app.hidden
        && (shown_in(&app.main_models.stacks)
            || app.floats.iter().any(|f| shown_in(&f.models.stacks)))
}

/// Properties is the shown tab of a stack among `stacks`.
fn shown_in(stacks: &slint::VecModel<crate::ui::StackData>) -> bool {
    studio_ui::active_content(stacks, "rbs.properties", 0.0, 0.0).is_some()
}

impl Ctx {
    /// One meter refresh (the timer runs only while the Mixer shows meters): the Mixer,
    /// then the gate bar on its layer ([`tick`]), then the timer's pace: slower while
    /// every meter rests (`studio_ui::meter_pace`) and no gate bar is on its layer.
    pub(crate) fn meter_tick(&self) {
        if let Ok(mut app) = self.app.try_borrow_mut() {
            tick(&mut app);
            // The gate bar on its layer keeps the full rate: its input shows the noise
            // floor, which the Mixer's rest test does not see.
            let period = if meter_bridge::gate_filter().is_some() {
                studio_ui::METER_PERIOD
            } else {
                app.studio.meter_period()
            };
            if self.meter_timer.interval() != period {
                self.meter_timer.set_interval(period);
            }
        }
    }
}
