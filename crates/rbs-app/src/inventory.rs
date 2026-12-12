//! The thread and timer inventory line of the diagnostics log (code-health C6; spec
//! `diagnostics-log.md`, "What is logged"): what runs while RBS is idle, answered by a
//! log line instead of a profiler. Once at Info ten seconds after the first studio
//! start, and every minute while `app` lets Debug through (Detailed). At Normal it adds
//! nothing after the first line: no timer runs (P13).

use std::time::Duration;

use rbs_core::log::{Area, Level};

use crate::{CTX, Ctx};

/// The first line waits for the studio and the window to settle.
const FIRST_AFTER: Duration = Duration::from_secs(10);
/// The period while Detailed is on.
const EVERY: Duration = Duration::from_secs(60);

thread_local! {
    static FIRST: slint::Timer = slint::Timer::default();
    static REPEAT: slint::Timer = slint::Timer::default();
}

/// Arms the first line and follows the level (at the first studio start).
pub(crate) fn install() {
    FIRST.with(|t| {
        crate::entry::start(t, slint::TimerMode::SingleShot, FIRST_AFTER, || {
            write(Level::Info);
        });
    });
    follow_level();
}

/// Starts the minute line while `app` lets Debug through and stops it otherwise; call
/// after every change of the levels.
pub(crate) fn follow_level() {
    let on = rbs_core::log::enabled(Area::App, Level::Debug);
    REPEAT.with(|t| {
        if !on {
            t.stop();
        } else if !t.running() {
            crate::entry::start(t, slint::TimerMode::Repeated, EVERY, || {
                write(Level::Debug);
            });
        }
    });
}

fn write(level: Level) {
    let threads = rbs_thread_os::thread_names().map_or_else(
        || "threads not listed on this system".to_owned(),
        |names| rbs_thread_os::summarise(&names),
    );
    let timers = CTX
        .with(|c| c.borrow().as_ref().map(Ctx::timers))
        .unwrap_or_default();
    let timers = if timers.is_empty() {
        "none".to_owned()
    } else {
        timers.join(", ")
    };
    match level {
        Level::Info => rbs_core::info!(Area::App, "inventory: {threads}; UI timers: {timers}"),
        _ => rbs_core::debug!(Area::App, "inventory: {threads}; UI timers: {timers}"),
    }
}

/// `name period` when `timer` runs.
fn running(name: &str, timer: &slint::Timer) -> Option<String> {
    timer
        .running()
        .then(|| format!("{name} {} ms", timer.interval().as_millis()))
}

impl Ctx {
    /// The window's own repeating and pending timers that run now, by name. Timers
    /// declared in `.slint` files are not listed.
    fn timers(&self) -> Vec<String> {
        let mut out: Vec<String> = [
            ("meters", &*self.meter_timer),
            ("live duration", &*self.live_timer),
            ("layout save", &*self.save_timer),
        ]
        .into_iter()
        .filter_map(|(name, t)| running(name, t))
        .collect();
        if let Ok(app) = self.app.try_borrow() {
            out.extend(running("gate meter", &app.meters_ui.gate_timer));
        }
        out.extend(REPEAT.with(|t| running("inventory", t)));
        out
    }
}
