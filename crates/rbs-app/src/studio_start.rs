//! Starting the studio's control thread (ADR-0041 decision 7): once at launch, again on
//! its own after it failed (bounded, ADR-0099 decision 5), and when the user presses
//! Restart the studio
//! ([crash-resilience spec](../../../docs/specs/crash-resilience.md#restart-the-studio)).
//!
//! When the studio fails, the old one is stopped at once off the UI thread (ADR-0156:
//! the UI thread never waits for the studio); a new one then starts on the same canvas
//! with the scene collection as last saved, after a short wait while [`AutoRestart`]
//! allows it, or when the user presses the button. Updates from an older studio are
//! dropped, so nothing it says while it ends reaches the window after the new one
//! started. Nothing here runs while the studio runs (P13): the stop thread, the budget
//! timer and the wait timer exist only after a failure.

use rbs_ui::text::Message as Msg;
use std::cell::{Cell, RefCell};
use std::path::Path;

/// `message` in the window's words.
fn t(message: &Msg) -> String {
    rbs_app::host_text::text(message)
}

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use rbs_app::stream_key::KeyStore;
use rbs_app::studio_host::{self, HostConfig, StudioHost, Update};
use rbs_core::log::Area;
use rbs_scene::SceneCollection;
use slint::ComponentHandle;

use crate::{App, CTX, Ctx, entry, interact, projector, quit, replay_page, vcam_page};

/// How long the old studio may take to stop: the studio step's budget of the
/// shutdown (ADR-0156 decision 5).
pub(crate) const STOP_BUDGET: Duration = Duration::from_secs(8);

/// Shown after "The studio is not running: " when the old studio did not stop in time.
pub(crate) const STUCK: &str = "the studio did not stop. Quit RBS and open it again.";

pub(crate) fn open_user_session(
    config: &Path,
) -> Result<
    (rbs_app::user_session::UserSession, SceneCollection),
    rbs_app::user_session::SessionError,
> {
    rbs_app::user_session::open(
        config,
        Arc::new(|why| deliver(Update::Error(rbs_ui::text::Message::error_detail(&why)))),
    )
    .map_err(|e| {
        rbs_core::error!(Area::App, "The scene collection could not be opened: {e}");
        e
    })
}

/// Which studio may talk to the window: raised by each restart.
static GENERATION: AtomicU64 = AtomicU64::new(0);

/// Where a restart is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Restart {
    /// No restart runs.
    Idle,
    /// The old studio is stopping; the new one starts when it has.
    Stopping,
    /// The old studio did not stop within [`STOP_BUDGET`].
    Stuck,
    /// The old studio stopped; the writer thread reads the collection for the new one.
    Reading,
}

/// Automatic restarts in a row before only the button is left (ADR-0099 decision 5).
const AUTO_LIMIT: u32 = 3;

/// The wait before the first, second and third automatic restart in a row.
const AUTO_WAITS: [Duration; AUTO_LIMIT as usize] = [
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(4),
];

/// How long a studio runs without failing before the count of automatic restarts
/// starts again.
const CALM: Duration = Duration::from_secs(10 * 60);

/// When the window restarts a failed studio on its own (ADR-0099 decision 5): fewer
/// than [`AUTO_LIMIT`] automatic restarts since the count was last reset, which a
/// press of Restart the studio or a studio that ran [`CALM`] without failing does.
/// Pure: the caller passes the time.
#[derive(Debug, Default)]
pub(crate) struct AutoRestart {
    /// Automatic restarts since the last reset.
    done: u32,
    /// When the newest studio started.
    started: Option<Instant>,
}

impl AutoRestart {
    /// A studio started at `now`.
    pub(crate) fn started(&mut self, now: Instant) {
        self.started = Some(now);
    }

    /// The user pressed Restart the studio.
    pub(crate) fn pressed(&mut self) {
        self.done = 0;
    }

    /// The studio failed at `now`: the wait before the next automatic restart, or
    /// `None` when only the button is left.
    pub(crate) fn failed(&mut self, now: Instant) -> Option<Duration> {
        if self
            .started
            .is_some_and(|t| now.saturating_duration_since(t) >= CALM)
        {
            self.done = 0;
        }
        let wait = AUTO_WAITS.get(self.done as usize).copied()?;
        self.done += 1;
        Some(wait)
    }
}

thread_local! {
    static RESTART: Cell<Restart> = const { Cell::new(Restart::Idle) };
    static POLICY: RefCell<AutoRestart> = RefCell::new(AutoRestart::default());
    /// What follows once the old studio stopped: `None` waits for the button, a zero
    /// wait starts at once (a press), another one is an automatic restart's wait.
    static NEXT: Cell<Option<Duration>> = const { Cell::new(None) };
    /// Raised by each wait and each cancel; a wait that ends with an older token does
    /// nothing.
    static WAIT: Cell<u64> = const { Cell::new(0) };
    /// The stream-key store the first studio got, handed to every later one (a
    /// memory store on Linux must keep its keys).
    static KEYS: RefCell<Option<Arc<dyn KeyStore>>> = const { RefCell::new(None) };
}

/// Where a restart is (UI thread).
pub(crate) fn restart_state() -> Restart {
    RESTART.with(Cell::get)
}

/// Whether the window offers Restart the studio: it stopped, and no restart is
/// stopping the old one or waits for it.
pub(crate) fn can_restart(state: i32) -> bool {
    state == 2 && restart_state() == Restart::Idle
}

/// Restart the studio in the picture panels (`Studio.restart-studio`).
pub(crate) fn install(g: &crate::Globals<'_>, ctx: &Ctx) {
    let ctx = ctx.clone();
    g.on_restart_studio(move || {
        entry::guard(|| ctx.update(restart));
    });
}

/// Records where a restart is and hides the action while one runs.
fn set_restart(app: &App, to: Restart) {
    RESTART.with(|r| r.set(to));
    app.main
        .global::<crate::Studio>()
        .set_restart_busy(to != Restart::Idle);
}

/// The credential store the studios use, once the first one started.
pub(crate) fn keys() -> Option<Arc<dyn KeyStore>> {
    KEYS.with(|k| k.borrow().clone())
}

/// The first studio, at launch. `keys` is kept for later restarts.
pub(crate) fn first(ctx: &Ctx, keys: Arc<dyn KeyStore>, collection: SceneCollection) {
    crate::inventory::install();
    KEYS.with(|k| *k.borrow_mut() = Some(Arc::clone(&keys)));
    let config = config(&ctx.app.borrow(), keys, collection);
    let started = spawn(config);
    ctx.update(move |app| match started {
        Ok(host) => {
            app.studio.host = Some(host);
            POLICY.with(|p| p.borrow_mut().started(Instant::now()));
            // Recent actions and connected AI tools redraw the page when they change.
            // Runs on the API thread; `entry::invoke` guards the body on the UI thread.
            app.studio.ai_forward.notify_with(|| {
                let _ = entry::invoke(|| {
                    if let Some(ctx) = CTX.with(|c| c.borrow().clone()) {
                        ctx.update(|_| {});
                    }
                });
            });
            running(app);
        }
        Err(e) => {
            app.studio.state = 2;
            app.studio.failure = e.to_string();
            failed(app);
        }
    });
}

/// What follows a studio that runs, at launch and after a restart.
fn running(app: &mut App) {
    // A new host starts with the main pictures wanted and no vertical picture: the
    // next sync tells it what the window shows (ADR-0223).
    app.vertical_picture_sent = crate::pictures_ui::Sent::default();
    // Remote control, if the user turned it on (off by default: nothing starts).
    app.studio.sync_remote();
    // AI tools, if "Start when RBS opens" is on (ADR-0134 decision 2).
    app.studio.ai_autostart();
    vcam_page::studio_started(app);
    replay_page::started(app);
}

/// Hands an update from the studio's control thread to the UI thread.
pub(crate) fn deliver(u: Update) {
    let _ = entry::invoke(move || {
        let ctx = CTX.with(|c| c.borrow().clone());
        if let Some(ctx) = ctx {
            ctx.studio_update(u);
        }
    });
}

/// After an update: when the studio has just stopped, its picture layers close. A
/// native layer draws above the panel, so it would keep the last frame over "The
/// studio is not running" and Restart the studio (found on a Mac, 2026-11-21).
pub(crate) fn after_apply(app: &mut App, was: i32) {
    if was == 2 || app.studio.state != 2 {
        return;
    }
    #[cfg(any(target_os = "macos", windows))]
    crate::preview::close();
    app.preview_endpoint = None;
    app.scene_preview_endpoint = None;
    app.vertical_preview_endpoint = None;
    app.studio.preview_ready = false;
    app.studio.scene_preview_ready = false;
    app.studio.vertical_preview_ready = false;
    failed(app);
}

/// The studio failed (UI thread): the old one stops at once, so its devices are
/// released, and the policy says whether a new one follows on its own.
fn failed(app: &mut App) {
    if quit::quitting() {
        return;
    }
    let wait = POLICY.with(|p| p.borrow_mut().failed(Instant::now()));
    match wait {
        Some(w) => rbs_core::info!(Area::Studio, "the studio restarts on its own in {w:?}"),
        None => rbs_core::warn!(
            Area::Studio,
            "the studio failed {AUTO_LIMIT} times in a row; it waits for Restart the studio"
        ),
    }
    cancel_wait();
    NEXT.with(|n| n.set(wait));
    if app.studio.host.is_some() {
        stop_old(app);
    } else if restart_state() == Restart::Idle {
        after_stop(app);
    }
}

/// Any wait that runs ends without effect.
fn cancel_wait() {
    WAIT.with(|w| w.set(w.get() + 1));
}

/// Restart the studio (the button): only while it is stopped and no restart runs.
pub(crate) fn restart(app: &mut App) {
    if !can_restart(app.studio.state) || quit::quitting() {
        return;
    }
    rbs_core::info!(Area::Studio, "restarting the studio");
    POLICY.with(|p| p.borrow_mut().pressed());
    cancel_wait();
    NEXT.with(|n| n.set(Some(Duration::ZERO)));
    if app.studio.host.is_some() {
        app.studio.state = 0;
        app.studio.failure.clear();
        stop_old(app);
    } else {
        after_stop(app);
    }
}

/// Stops the old studio off the UI thread; [`stopped`] follows when it has, or
/// [`past_budget`] when it takes longer than [`STOP_BUDGET`].
fn stop_old(app: &mut App) {
    // Nothing the old studio says from now on reaches the window.
    GENERATION.fetch_add(1, Ordering::Relaxed);
    // The layers' frames go back before the old studio and its publishers stop.
    #[cfg(any(target_os = "macos", windows))]
    crate::preview::close();
    projector::close_all();
    interact::close_all();
    app.preview_endpoint = None;
    app.scene_preview_endpoint = None;
    app.vertical_preview_endpoint = None;
    let old = app.studio.host.take();
    // Without a studio, remote control and AI tools stop; `running` starts them again.
    app.studio.sync_remote();
    set_restart(app, Restart::Stopping);
    let stopper = std::thread::Builder::new()
        .name("rbs-studio-stop".into())
        .spawn(move || {
            // Joins the old control thread, which closes what it still holds.
            drop(old);
            let _ = entry::invoke(stopped);
        });
    if let Err(e) = stopper {
        // No thread: the old studio was dropped with the closure; go on at once.
        rbs_core::warn!(Area::Studio, "the stop thread did not start ({e})");
        set_restart(app, Restart::Idle);
        after_stop(app);
        return;
    }
    entry::single_shot(STOP_BUDGET, past_budget);
}

/// The old studio has stopped (UI thread): start a new one at once after a press,
/// after its wait for an automatic restart, or leave the button.
fn after_stop(app: &mut App) {
    if quit::quitting() {
        return;
    }
    match NEXT.with(Cell::take) {
        None => {}
        Some(w) if w.is_zero() => start_now(app),
        Some(w) => {
            let token = WAIT.with(|t| {
                t.set(t.get() + 1);
                t.get()
            });
            entry::single_shot(w, move || {
                with_app(move |app| {
                    let now = WAIT.with(Cell::get);
                    if wait_may_start(
                        token,
                        now,
                        restart_state(),
                        app.studio.state,
                        quit::quitting(),
                    ) {
                        rbs_core::info!(Area::Studio, "restarting the studio on its own");
                        start_now(app);
                    }
                });
            });
        }
    }
}

/// Whether a wait started with `token` may start a studio when it ends: no press,
/// failure or cancel came after it (`now` is the newest token), no restart runs, the
/// studio is still stopped, and RBS is not quitting.
fn wait_may_start(token: u64, now: u64, restart: Restart, state: i32, quitting: bool) -> bool {
    token == now && restart == Restart::Idle && state == 2 && !quitting
}

/// The panels say the program is starting, and the collection is read for a new
/// studio.
fn start_now(app: &mut App) {
    app.studio.state = 0;
    app.studio.failure.clear();
    // A restarted studio shows its picture at Fit (ADR-0228 decision 14).
    app.studio.reset_zoom();
    start_again(app);
}

/// The stop budget ended (UI thread).
fn past_budget() {
    with_app(|app| {
        if restart_state() != Restart::Stopping {
            return;
        }
        rbs_core::error!(
            Area::Studio,
            "the old studio did not stop in {STOP_BUDGET:?}"
        );
        set_restart(app, Restart::Stuck);
        // No restart follows on its own; the button comes back if it stops later.
        NEXT.with(|n| n.set(None));
        cancel_wait();
        app.studio.state = 2;
        app.studio.failure = STUCK.to_owned();
    });
}

/// The old studio stopped (UI thread): go on as [`after_stop`] says, or, past the
/// budget, offer the restart again.
fn stopped() {
    with_app(|app| match restart_state() {
        Restart::Idle | Restart::Reading => {}
        Restart::Stopping => {
            set_restart(app, Restart::Idle);
            after_stop(app);
        }
        Restart::Stuck => {
            rbs_core::info!(Area::Studio, "the old studio stopped late");
            set_restart(app, Restart::Idle);
            app.studio.failure = "the studio stopped.".to_owned();
        }
    });
}

/// A new studio on the same canvas, with the collection in use as last saved. The
/// writer thread reads it behind the saves asked for so far, so the UI thread never
/// waits on the disk (docs/architecture/threads.md); [`read`] starts the studio.
fn start_again(app: &mut App) {
    set_restart(app, Restart::Reading);
    let id = app.studio.user.collection_id.clone();
    entry::when_done(app.studio.user.load_collection_later(&id), |loaded| {
        with_app(move |app| read(app, loaded.map(|l| l.collection)));
    });
}

/// The collection for the new studio was read (UI thread).
fn read(app: &mut App, collection: Result<SceneCollection, String>) {
    if restart_state() != Restart::Reading {
        return;
    }
    set_restart(app, Restart::Idle);
    // No studio starts while RBS quits; its saver may already be gone.
    if quit::quitting() {
        return;
    }
    let collection = match collection {
        Ok(collection) => collection,
        Err(e) => {
            app.studio.state = 2;
            app.studio.failure = t(&Msg::app_sm_scenes_unread(e.to_string()));
            failed(app);
            return;
        }
    };
    let Some(keys) = KEYS.with(|k| k.borrow().clone()) else {
        return;
    };
    match spawn(config(app, keys, collection)) {
        Ok(host) => {
            app.studio.host = Some(host);
            POLICY.with(|p| p.borrow_mut().started(Instant::now()));
            running(app);
        }
        Err(e) => {
            app.studio.state = 2;
            app.studio.failure = e.to_string();
            failed(app);
        }
    }
}

fn with_app(f: impl FnOnce(&mut App) + 'static) {
    if let Some(ctx) = CTX.with(|c| c.borrow().clone()) {
        ctx.update(f);
    }
}

/// The studio's configuration from the window's settings and this computer's files.
fn config(app: &App, keys: Arc<dyn KeyStore>, collection: SceneCollection) -> HostConfig {
    let c = app.studio.canvas;
    let mut config = HostConfig::canvas(c.size(), c.frame_rate());
    config.keys = keys;
    config.collection = Some(collection);
    config.autosave = app.studio.user.collection_saver();
    config.key_account = rbs_app::stream_key::account(app.studio.user.profile_id.as_str());
    config.virtual_camera = app.vcam.factory();
    rbs_app::platform::host_seams(&mut config);
    config.config_dir = Some(app.config.clone());
    config.guest_relay = crate::guest_page::relay::slot(&app.config);
    config.swap_after_transition = app.bg.swap_after_transition;
    config.media_pause_release = app.bg.pause_release();
    // The monitor device belongs to this computer (ADR-0097); a file that cannot be
    // read gives System default at full volume and is left as it is.
    let (monitor, note) = rbs_app::monitor_settings::load(&app.config);
    if let Some(why) = note {
        rbs_core::warn!(Area::App, "monitor settings: {why}");
    }
    config.monitor = monitor;
    // The device sends belong to this computer too (ADR-0246 decision 6); a file that
    // cannot be read gives no sends and is left as it is.
    let (sends, note) = rbs_app::device_send_settings::load(&app.config);
    if let Some(why) = note {
        rbs_core::warn!(Area::App, "device sends: {why}");
    }
    config.device_sends = sends;
    // The browser panels belong to this computer too (ADR-0278 decision 2); a file
    // that cannot be read gives no panels and is left as it is.
    let panels = rbs_app::browser_panel_settings::load(&app.config);
    if let Some(why) = panels.problem {
        rbs_core::warn!(Area::App, "browser panels: {why}");
    }
    config.browser_panels = panels.panels;
    // Show loudness, the target and the true-peak limit (ADR-0092; `loudness.toml`).
    let (loudness, note) = rbs_app::loudness_settings::load(&app.config);
    if let Some(why) = note {
        rbs_core::warn!(Area::App, "loudness settings: {why}");
    }
    config.loudness = loudness;
    // This computer's calibration (ADR-0087 decision 4), read with `app.toml`
    // before the control thread serves anything.
    let (calibration, note) = rbs_app::calibration_file::load(&app.config);
    if let Some(why) = note {
        rbs_core::warn!(Area::App, "calibration: {why}");
    }
    config.calibration = calibration;
    config.read_free_space = Some(studio_host::FreeSpaceReader(Arc::new(
        |folder: &std::path::Path| {
            rbs_system_probe::volume_space(folder)
                .map(|s| s.free_bytes)
                .map_err(|e| e.to_string())
        },
    )));
    // The built-in add-on catalog (ADR-0145); nothing is read until asked.
    config.add_ons = rbs_app::add_ons::system_setup();
    config.browser_profiles_dir = app.browser_profiles_dir.clone();
    config
}

/// Starts a control thread whose updates reach the window while it is the newest.
fn spawn(config: HostConfig) -> std::io::Result<StudioHost> {
    let generation = GENERATION.load(Ordering::Relaxed);
    // Background removal and its backends join the filter catalogue before it is read.
    if let Some(dir) = config.config_dir.as_deref() {
        rbs_app::segment::install_in(dir);
    } else {
        rbs_app::segment::install();
    }
    // One master clock for the engine and the input monitor, so pointer events and
    // capture frames (stamped on the engine's clock) share one time line (ADR-0165).
    let clock: Arc<dyn rbs_core::time::Clock> = Arc::new(rbs_core::time::MonotonicClock::new());
    let input_clock = Arc::clone(&clock);
    StudioHost::spawn(
        config,
        move || {
            let (adapters, errors) = rbs_app::platform::adapters_on(input_clock);
            // Add filter offers only the picture types this platform can run.
            crate::studio_ui::filters::set_served(adapters.sources.serves());
            (adapters, errors)
        },
        || {
            // A hardware adapter, else a software one (a virtual machine, for example):
            // slow, but the app still works.
            let ctx = match rbs_gpu::GpuContext::new(&rbs_gpu::GpuRequest::default()) {
                Err(rbs_gpu::GpuError::NoAdapter) => {
                    rbs_gpu::GpuContext::new(&rbs_gpu::GpuRequest {
                        allow_software: true,
                        ..rbs_gpu::GpuRequest::default()
                    })
                }
                other => other,
            };
            if let Ok(ctx) = &ctx {
                // Background removal runs on the GPU that composes (Windows, DirectML).
                rbs_app::segment::use_gpu(ctx.dxgi_adapter_index());
            }
            ctx.map(Arc::new).map_err(|e| format!("no usable GPU: {e}"))
        },
        move || {
            let mut engine = rbs_engine::Engine::with_clock(
                Arc::clone(&clock),
                rbs_engine::EngineConfig::default(),
            );
            engine.set_thread_policy(Some(rbs_app::platform::thread_policy()));
            engine
        },
        move |u: Update| {
            let _ = entry::invoke(move || {
                if GENERATION.load(Ordering::Relaxed) != generation {
                    return;
                }
                if let Some(ctx) = CTX.with(|c| c.borrow().clone()) {
                    ctx.studio_update(u);
                }
            });
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(r: Restart) {
        RESTART.with(|c| c.set(r));
    }

    #[test]
    fn offered_only_while_stopped_and_no_restart_runs() {
        at(Restart::Idle);
        assert!(can_restart(2));
        assert!(!can_restart(0), "starting");
        assert!(!can_restart(1), "running");
        at(Restart::Stopping);
        assert!(!can_restart(2));
        at(Restart::Stuck);
        assert!(!can_restart(2));
        at(Restart::Reading);
        assert!(!can_restart(2), "reading the collection");
        at(Restart::Idle);
    }

    #[test]
    fn automatic_restarts_wait_one_two_four_seconds_then_only_the_button_is_left() {
        let t0 = Instant::now();
        let mut p = AutoRestart::default();
        p.started(t0);
        let s = Duration::from_secs;
        assert_eq!(p.failed(t0 + s(5)), Some(s(1)));
        p.started(t0 + s(7));
        assert_eq!(p.failed(t0 + s(60)), Some(s(2)));
        p.started(t0 + s(63));
        assert_eq!(p.failed(t0 + s(300)), Some(s(4)));
        p.started(t0 + s(305));
        // A fault every few minutes stops after three tries.
        assert_eq!(p.failed(t0 + s(500)), None);
        assert_eq!(
            p.failed(t0 + s(501)),
            None,
            "the limit holds without a start"
        );
    }

    #[test]
    fn a_press_or_a_calm_studio_resets_the_count() {
        let t0 = Instant::now();
        let s = Duration::from_secs;
        let mut p = AutoRestart::default();
        for _ in 0..AUTO_LIMIT {
            assert!(p.failed(t0).is_some());
        }
        assert_eq!(p.failed(t0), None);
        p.pressed();
        p.started(t0 + s(1));
        assert_eq!(p.failed(t0 + s(2)), Some(s(1)), "a press resets");

        let mut q = AutoRestart::default();
        for _ in 0..AUTO_LIMIT {
            assert!(q.failed(t0).is_some());
        }
        q.started(t0 + s(10));
        assert_eq!(
            q.failed(t0 + s(10) + CALM - s(1)),
            None,
            "not calm long enough"
        );
        q.started(t0 + s(1000));
        assert_eq!(
            q.failed(t0 + s(1000) + CALM),
            Some(s(1)),
            "ten calm minutes reset"
        );
    }

    #[test]
    fn a_wait_starts_nothing_once_stale_quitting_or_already_restarting() {
        assert!(wait_may_start(4, 4, Restart::Idle, 2, false));
        assert!(
            !wait_may_start(4, 5, Restart::Idle, 2, false),
            "a press or a later failure"
        );
        assert!(!wait_may_start(4, 4, Restart::Idle, 2, true), "quitting");
        assert!(!wait_may_start(4, 4, Restart::Stopping, 2, false));
        assert!(!wait_may_start(4, 4, Restart::Stuck, 2, false));
        assert!(
            !wait_may_start(4, 4, Restart::Idle, 0, false),
            "already starting"
        );
    }

    #[test]
    fn a_failed_start_counts_like_a_failure() {
        // No studio ever started (the first start failed): the count still applies.
        let t0 = Instant::now();
        let mut p = AutoRestart::default();
        assert_eq!(p.failed(t0), Some(Duration::from_secs(1)));
        assert_eq!(p.failed(t0), Some(Duration::from_secs(2)));
        assert_eq!(p.failed(t0), Some(Duration::from_secs(4)));
        assert_eq!(p.failed(t0), None);
    }
}
