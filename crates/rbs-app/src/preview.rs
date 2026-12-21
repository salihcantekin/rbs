//! The pictures of the Program and Preview panels: the studio's preview surfaces as a
//! native layer over the panel (a Core Animation layer on macOS, ADR-0034; a
//! DirectComposition visual on Windows, ADR-0036). A new frame changes the layer only;
//! Slint does not redraw. Outside studio mode there is one picture, the program; in
//! studio mode a second one shows the preview scene (ADR-0061), and while its panel shows
//! a third one shows the vertical canvas (ADR-0093), and a fourth the shown browser
//! panel's page (ADR-0278), each with its own connection, area, covers and marks. The
//! first three are in the main window; the browser panel's page is in the window that
//! holds its panel, the main window or a floating one (ADR-0279).
//!
//! UI thread only (the layer is not `Send`); the subscriber receives frames on its own
//! thread and hands each to the UI thread.

use crate::ui::GlobalsOf;
use std::cell::{Cell, RefCell};
use std::sync::Arc;
use std::time::Duration;

use raw_window_handle::HasWindowHandle;
use rbs_app::retire_pace::{DueCell, Idle, Pace};
use rbs_core::time::{Clock, MonotonicClock};
use rbs_gpu::share::{
    LayerRect, MAX_CUTOUTS, MAX_MARKS, Mark, PreviewEndpoint, PreviewFrame, PreviewLayer,
    PreviewSubscriber,
};
use rbs_ui::layout::Rect;
use rbs_ui::transform::{self, MarkKind};
use slint::ComponentHandle;

use crate::ui::{AppMenus, ContextMenus, FloatWindow, MainWindow, Overlays, Shell, Theme};

/// A window a picture layer can be placed in: the main window, and a floating window
/// for the browser panel's page (ADR-0279). It gives what [`covers`] reads.
pub trait LayerHost: ComponentHandle + GlobalsOf {
    fn shell(&self) -> Shell<'_>;
    fn overlays(&self) -> Overlays<'_>;
    fn context_menus(&self) -> ContextMenus<'_>;
    fn app_menus(&self) -> AppMenus<'_>;
    /// Whether this window draws the bottom toast, the error bar, the End stream,
    /// silent output and quit questions over its panels and slides out auto-hide
    /// panels: the main window. A floating window lays its questions out above its
    /// panels, so they cover nothing.
    fn draws_bars(&self) -> bool;
    /// Whether the drop guide of window `index` (`Shell.drop-window`) is drawn here.
    fn drop_here(&self, index: i32) -> bool;
}

impl LayerHost for MainWindow {
    fn shell(&self) -> Shell<'_> {
        self.global::<Shell>()
    }
    fn overlays(&self) -> Overlays<'_> {
        self.global::<Overlays>()
    }
    fn context_menus(&self) -> ContextMenus<'_> {
        self.global::<ContextMenus>()
    }
    fn app_menus(&self) -> AppMenus<'_> {
        self.global::<AppMenus>()
    }
    fn draws_bars(&self) -> bool {
        true
    }
    fn drop_here(&self, index: i32) -> bool {
        index >= 0
    }
}

macro_rules! layer_host {
    ($($window:ty),*) => {
        $(impl LayerHost for $window {
            fn shell(&self) -> Shell<'_> {
                self.global::<Shell>()
            }
            fn overlays(&self) -> Overlays<'_> {
                self.global::<Overlays>()
            }
            fn context_menus(&self) -> ContextMenus<'_> {
                self.global::<ContextMenus>()
            }
            fn app_menus(&self) -> AppMenus<'_> {
                self.global::<AppMenus>()
            }
            fn draws_bars(&self) -> bool {
                false
            }
            fn drop_here(&self, index: i32) -> bool {
                index == self.get_window()
            }
        })*
    };
}

layer_host!(FloatWindow);

// Every mark of a selection reaches the layer.
const _: () = assert!(
    transform::MAX_MARKS
        + 4 * transform::MAX_PLACEHOLDERS
        + rbs_ui::transform::Guides::MAX_MARKS
        + rbs_ui::align::MAX_SEGMENTS
        <= MAX_MARKS
);

/// How long connecting to the in-process publisher may take before it is given up.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// The frame thread's longest wait for a frame, so it sees a closed connection soon.
const RECV_LIMIT: Duration = Duration::from_millis(250);
/// How long the frame thread may hold a frame to retire with it (ADR-0216): on macOS
/// the due time is the earliest a frame may go back; on Windows it is only the next
/// `IsAvailable` poll, so a frame is never held there.
#[cfg(target_os = "macos")]
const RETIRE_JOIN: Duration = rbs_app::retire_pace::JOIN;
#[cfg(windows)]
const RETIRE_JOIN: Duration = Duration::ZERO;

struct Preview {
    layer: PreviewLayer,
    /// The window it is attached to (`browser_panel_ui::window_key`), once attached.
    host: Option<usize>,
    /// The marks last given to the layer, in its units.
    marks: Vec<Mark>,
    /// Scratch for what Slint draws over the layer (window logical pixels) and the same in
    /// the layer's units; reused.
    covers: Vec<Rect>,
    cutouts: Vec<LayerRect>,
    attached: bool,
    clock: MonotonicClock,
    /// When the oldest replaced frame may go back; the frame thread keeps the time
    /// (ADR-0216, `rbs_app::retire_pace`).
    due: Arc<DueCell>,
}

/// Which picture: the program (the scene on air), or the preview scene in studio mode
/// (ADR-0061).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Picture {
    /// The scene on air; outside studio mode the only picture.
    Program = 0,
    /// The preview scene, in studio mode only.
    Scene = 1,
    /// The vertical canvas's program, while its panel shows (ADR-0093 decision 7).
    Vertical = 2,
    /// The open browser panel's page (ADR-0278 decision 7), while its panel shows.
    Browser = 3,
}

impl Picture {
    const ALL: [Picture; 4] = [
        Picture::Program,
        Picture::Scene,
        Picture::Vertical,
        Picture::Browser,
    ];

    fn index(self) -> usize {
        self as usize
    }
}

thread_local! {
    static PREVIEW: RefCell<[Option<Preview>; 4]> =
        const { RefCell::new([None, None, None, None]) };
    /// Each picture's panel content in the main window (logical pixels), if shown there.
    static AREA: [Cell<Option<[f32; 4]>>; 4] =
        const { [Cell::new(None), Cell::new(None), Cell::new(None), Cell::new(None)] };
    /// Each picture's zoomed rectangle inside its panel content (ADR-0228), `None` at Fit.
    static VIEW: [Cell<Option<[f32; 4]>>; 4] =
        const { [Cell::new(None), Cell::new(None), Cell::new(None), Cell::new(None)] };
    /// The window the browser panel's page goes in (`browser_panel_ui::window_key`);
    /// its area is in `AREA` (ADR-0279).
    static BROWSER_HOST: Cell<Option<usize>> = const { Cell::new(None) };
    /// The browser panel picture's endpoint, to connect again in another window.
    static BROWSER_ENDPOINT: RefCell<Option<PreviewEndpoint>> = const { RefCell::new(None) };
}

/// Connects `which` to `endpoint` off the UI thread, then makes its layer on the UI
/// thread. `done(true)` once the layer exists, `done(false)` if this session cannot
/// show it.
pub fn connect(
    which: Picture,
    endpoint: PreviewEndpoint,
    done: impl Fn(bool) + Send + Clone + 'static,
) {
    let generation = GENERATION[which.index()].load(std::sync::atomic::Ordering::Relaxed);
    let spawned = std::thread::Builder::new()
        .name("rbs-preview-connect".into())
        .spawn(
            move || match PreviewSubscriber::connect(&endpoint, CONNECT_TIMEOUT) {
                Ok(sub) => {
                    let d = done.clone();
                    let _ = crate::entry::invoke(move || setup(which, sub, d, generation));
                }
                Err(e) => {
                    rbs_core::warn!(rbs_core::log::Area::Ui, "preview: cannot connect: {e}");
                    let _ = crate::entry::invoke(move || done(false));
                }
            },
        );
    if let Err(e) = spawned {
        rbs_core::warn!(rbs_core::log::Area::Ui, "preview: no thread: {e}");
    }
}

/// Bumped by [`close`]: a frame thread of an earlier connection ends within one receive
/// timeout and drops its subscriber, so the studio's publisher does no preview work
/// while nothing shows it (P13; ADR-0056 decision 5). Its end is then not logged.
static GENERATION: [std::sync::atomic::AtomicU64; 4] = [
    std::sync::atomic::AtomicU64::new(0),
    std::sync::atomic::AtomicU64::new(0),
    std::sync::atomic::AtomicU64::new(0),
    std::sync::atomic::AtomicU64::new(0),
];

fn setup(which: Picture, mut sub: PreviewSubscriber, done: impl Fn(bool), generation: u64) {
    let i = which.index();
    let current = move || GENERATION[i].load(std::sync::atomic::Ordering::Relaxed) == generation;
    // Closed while connecting (the window was hidden): the subscriber goes away unused.
    if !current() {
        return;
    }
    #[cfg(target_os = "macos")]
    let made: Result<PreviewLayer, rbs_gpu::GpuError> = Ok(PreviewLayer::new(&sub));
    #[cfg(windows)]
    let made = PreviewLayer::new(&sub);
    let layer = match made {
        Ok(l) => l,
        Err(e) => {
            rbs_core::warn!(
                rbs_core::log::Area::Ui,
                "preview: no layer in this session: {e}"
            );
            done(false);
            return;
        }
    };
    // One clock for the layer and the frame thread: the due times are compared across.
    let clock = MonotonicClock::new();
    let due = Arc::new(DueCell::new());
    PREVIEW.with(|p| {
        p.borrow_mut()[i] = Some(Preview {
            layer,
            host: None,
            marks: Vec::with_capacity(MAX_MARKS),
            covers: Vec::with_capacity(MAX_CUTOUTS),
            cutouts: Vec::with_capacity(MAX_CUTOUTS),
            attached: false,
            clock,
            due: Arc::clone(&due),
        });
    });
    // Frames arrive on their own thread; only the newest is shown: a frame waiting for
    // a slow UI is replaced, never queued (stability plan WP-J). The thread also keeps
    // the retire time, so a frame and the retirement before it share one hop and the UI
    // keeps no timer (ADR-0216).
    let spawned = std::thread::Builder::new()
        .name("rbs-preview".into())
        .spawn(move || {
            let slot = Arc::new(rbs_app::latest::Latest::new());
            let mut pace = Pace::new(RETIRE_JOIN, RECV_LIMIT);
            while current() {
                let wait = match pace.idle(clock.now(), &due) {
                    Idle::Wait(wait) => wait,
                    Idle::Retire => {
                        // Like a frame, a retire of an earlier connection never
                        // reaches a newer layer.
                        let posted = crate::entry::invoke(move || {
                            if current() {
                                retire(which);
                            }
                        });
                        if posted.is_err() {
                            break;
                        }
                        continue;
                    }
                };
                match sub.recv(wait) {
                    Ok(Some(frame)) => {
                        let held = pace.hold(clock.now(), &due);
                        if !held.is_zero() {
                            // Its own thread, at most `RETIRE_JOIN` (ADR-0216).
                            #[allow(clippy::disallowed_methods)]
                            std::thread::sleep(held);
                        }
                        pace.posting_frame(clock.now(), &due);
                        // A frame of an earlier connection never reaches a newer layer.
                        let shown = crate::entry::invoke_latest(&slot, frame, move |frame| {
                            if current() {
                                show(which, frame);
                            }
                        });
                        if shown.is_err() {
                            break;
                        }
                    }
                    Ok(None) => {}
                    Err(e) => {
                        // At quit the studio stops after `close`, a picture asked to
                        // rest ends (ADR-0223), and the host replaces a browser panel's
                        // picture whenever its page restarts or moves (ADR-0279); those
                        // ends are expected.
                        if which == Picture::Browser {
                            rbs_core::debug!(
                                rbs_core::log::Area::Ui,
                                "browser panel: the page's picture connection ended: {e}"
                            );
                        } else if current() && !(which == Picture::Program && resting()) {
                            rbs_core::warn!(
                                rbs_core::log::Area::Ui,
                                "preview: the studio's preview ended: {e}"
                            );
                        }
                        break;
                    }
                }
            }
        });
    if let Err(e) = spawned {
        rbs_core::warn!(rbs_core::log::Area::Ui, "preview: no thread: {e}");
    }
    done(true);
}

/// The window asked the main pictures to rest (ADR-0223): the end of the Program
/// picture's connection is expected then.
static RESTING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Notes whether the window asked the main pictures to rest.
pub fn set_resting(resting: bool) {
    RESTING.store(resting, std::sync::atomic::Ordering::Relaxed);
}

fn resting() -> bool {
    RESTING.load(std::sync::atomic::Ordering::Relaxed)
}

/// Sets where `which` picture's panel content is in the main window (`None`: not shown
/// there).
pub fn set_area(which: Picture, area: Option<[f32; 4]>) {
    AREA.with(|a| a[which.index()].set(area));
}

/// Sets the three pictures' panel content (program, scene, vertical) and, for the two
/// that carry the marks, the zoomed picture inside it (ADR-0228). 100 % follows the
/// display the main window is on, and a closed picture panel returns to Fit
/// (decisions 13 and 14).
pub fn set_areas(app: &mut crate::App, areas: [Option<[f32; 4]>; 3]) {
    let studio = &mut app.studio;
    studio.set_display_scale(app.main.window().scale_factor());
    if areas[0].is_none() && areas[1].is_none() {
        studio.reset_zoom();
    }
    for (which, area) in Picture::ALL.into_iter().zip(areas) {
        set_area(which, area);
        let zoomed = which != Picture::Vertical;
        let view = area
            .filter(|_| zoomed)
            .and_then(|a| studio.zoom_view([a[2], a[3]]));
        set_view(which, view);
    }
}

/// Sets where the whole picture of `which` is inside its panel content while it is
/// zoomed (x, y, width, height); `None` fits it (ADR-0228).
pub fn set_view(which: Picture, view: Option<[f32; 4]>) {
    VIEW.with(|v| v[which.index()].set(view));
}

/// Attaches the layer once the window exists, places it over the Program panel and
/// gives it what Slint draws over the window (in-window popups, the bottom toast, the
/// error bar and the first-close notice in its place), which the layer leaves out of the
/// picture and the marks (ADR-0054). The picture never hides for them. Called after
/// every view sync and before every redraw of the main window (popups open, move and
/// close with a redraw); unchanged placement and covers make no layer call.
pub fn place(window: &MainWindow) {
    for which in Picture::ALL {
        place_one(window, which);
    }
}

/// [`place`] for a floating window: only the browser panel's page goes there
/// (ADR-0279). Called after every view sync and before every redraw of that window.
pub fn place_float(window: &FloatWindow) {
    place_one(window, Picture::Browser);
}

/// Places a floating window's browser panel page before every redraw of that window,
/// as [`place`] does for the main window: its menus and popups open, move and close
/// with a redraw (ADR-0279).
pub fn follow_float(fw: &FloatWindow) {
    let weak = fw.as_weak();
    let set = crate::entry::set_rendering_notifier(fw.window(), move |state, _| {
        if matches!(state, slint::RenderingState::BeforeRendering)
            && let Some(fw) = weak.upgrade()
        {
            place_float(&fw);
        }
    });
    if let Err(e) = set {
        rbs_core::warn!(
            rbs_core::log::Area::Ui,
            "floating window: no rendering notifier: {e:?}"
        );
    }
}

/// Connects main-window picture `which` (0 Program, 1 the preview scene, 2 the
/// vertical canvas) and notes on the app whether it is ready.
pub(crate) fn connect_main(which: usize, endpoint: PreviewEndpoint) {
    let picture = match which {
        0 => Picture::Program,
        1 => Picture::Scene,
        _ => Picture::Vertical,
    };
    connect(picture, endpoint, move |ok| {
        let ctx = crate::CTX.with(|c| c.borrow().clone());
        if let Some(ctx) = ctx {
            ctx.update(move |app| {
                let s = &mut app.studio;
                let (ready, failed) = match picture {
                    Picture::Program => (&mut s.preview_ready, &mut s.preview_failed),
                    Picture::Scene => (&mut s.scene_preview_ready, &mut s.scene_preview_failed),
                    _ => (
                        &mut s.vertical_preview_ready,
                        &mut s.vertical_preview_failed,
                    ),
                };
                *ready = ok;
                *failed = !ok;
            });
        }
    });
}

/// [`place`] in the main window and every floating window.
pub(crate) fn place_all(app: &crate::App) {
    place(&app.main);
    for f in &app.floats {
        place_float(&f.window);
    }
}

/// Where the browser panel's page goes: its window (`browser_panel_ui::window_key`) and
/// the area there (logical pixels), `None` while it shows nowhere. When the layer is
/// attached to another window, the picture connects again rather than moving the layer:
/// a moved layer on Windows waits for a new frame, which a still page does not send,
/// while a new connection gets the last picture again from the preview node; the new
/// layer attaches to this window as soon as it connects (ADR-0279 decision 2).
pub fn set_browser(at: Option<(usize, [f32; 4])>) {
    set_area(Picture::Browser, at.map(|(_, area)| area));
    let Some((host, _)) = at else {
        return;
    };
    BROWSER_HOST.set(Some(host));
    let elsewhere = PREVIEW.with(|p| {
        p.borrow()[Picture::Browser.index()]
            .as_ref()
            .and_then(|st| st.host)
            .is_some_and(|attached| attached != host)
    });
    if elsewhere {
        let endpoint = BROWSER_ENDPOINT.with(|e| e.borrow().clone());
        connect_browser(endpoint);
    }
}

fn place_one<W: LayerHost>(window: &W, which: Picture) {
    let i = which.index();
    let key = crate::browser_panel_ui::window_key(window.window());
    // The browser panel's page goes only in the window that holds its panel.
    if which == Picture::Browser && BROWSER_HOST.get() != Some(key) {
        return;
    }
    PREVIEW.with(|p| {
        // Never nested in practice; a redraw inside a layer call would skip one placement.
        let Ok(mut p) = p.try_borrow_mut() else {
            return;
        };
        let Some(st) = p[i].as_mut() else { return };
        // Attached to another window: `set_browser` connects it again for this one.
        if st.host.is_some_and(|host| host != key) {
            return;
        }
        if !st.attached {
            let window_handle = window.window().window_handle();
            let Ok(handle) = window_handle.window_handle() else {
                return;
            };
            let attach = st.layer.attach(handle);
            if let Err(e) = attach {
                rbs_core::warn!(
                    rbs_core::log::Area::Ui,
                    "preview: cannot attach the layer: {e}"
                );
                return;
            }
            st.attached = true;
            st.host = Some(key);
        }
        let Some([x, y, w, h]) = AREA
            .with(|a| a[i].get())
            .filter(|a| a[2] > 0.0 && a[3] > 0.0)
        else {
            st.layer.set_hidden(true);
            return;
        };
        // Core Animation places in points (logical pixels); DirectComposition in
        // physical pixels.
        #[cfg(target_os = "macos")]
        let scale = 1.0f32;
        #[cfg(windows)]
        let scale = window.window().scale_factor();
        let in_layer = |r: Rect| LayerRect {
            x: f64::from(r.x * scale),
            y: f64::from(r.y * scale),
            width: f64::from(r.w * scale),
            height: f64::from(r.h * scale),
        };
        covers(window, &mut st.covers);
        // The page takes no click under a menu or popup drawn over it.
        if which == Picture::Browser {
            crate::browser_panel_ui::set_covers(st.covers.iter().map(|r| [r.x, r.y, r.w, r.h]));
        }
        st.cutouts.clear();
        st.cutouts.extend(st.covers.iter().map(|&c| in_layer(c)));
        st.layer.set_rect(in_layer(Rect { x, y, w, h }));
        let view = VIEW.with(|v| v[i].get()).map(|[vx, vy, vw, vh]| {
            in_layer(Rect {
                x: x + vx,
                y: y + vy,
                w: vw,
                h: vh,
            })
        });
        st.layer.set_view(view);
        st.layer.set_cutouts(&st.cutouts);
        st.layer.set_hidden(false);
    });
}

/// What Slint draws over native layers in `window` (window logical pixels): its in-window
/// popups, the bottom toast, the error bar, a slid-out auto-hide panel (ADR-0054 decision
/// 2), overlays and drawn menus. Fills `out` (cleared first by `open_in`); the preview
/// layer cuts them out and the meter bridge hides under them (ADR-0035 decision 4).
pub fn covers<W: LayerHost>(window: &W, out: &mut Vec<Rect>) {
    // What Slint draws over the layer: its in-window popups, the bottom toast, the
    // error bar and a slid-out auto-hide panel (ADR-0054 decision 2). The layer cuts them out.
    rbs_app::popups::open_in(window.window(), out);
    let shell = window.shell();
    let toast = |c: crate::ui::Cover| Rect {
        x: c.x,
        y: c.y,
        w: c.width,
        h: c.height,
    };
    let studio = window.globals();
    let bars = window.draws_bars();
    if bars
        && (shell.get_toast_kind() != 0
            || !studio.sources.get_deleted().is_empty()
            || !studio.outputs.get_marker_note().is_empty())
    {
        out.push(toast(shell.get_bottom_toast()));
    }
    // The error bar's place also holds the first-close notice (ADR-0056).
    if bars && (shell.get_error_kind() != 0 || shell.get_background_notice() != 0) {
        out.push(toast(shell.get_top_toast()));
    }
    // The End stream, silent output and quit questions (U4), under Go live and Record.
    if bars
        && (shell.get_end_stream_confirm()
            || shell.get_end_vertical_confirm()
            || shell.get_silent_confirm() != 0
            || shell.get_quit_confirm())
    {
        out.push(toast(shell.get_confirm_cover()));
    }
    // A slid-out auto-hide panel (ADR-0049) is drawn over the dock area too.
    if bars && shell.get_flyout_open() {
        out.push(toast(shell.get_flyout()));
    }
    // The drop guide while a tab is dragged (ADR-0049 decision 5).
    if shell.get_drop_open() && window.drop_here(shell.get_drop_window()) {
        out.push(toast(shell.get_drop_cover()));
    }
    // The info hint popover and the tooltip are layers of the window, not popups
    // (ADR-0094): they count themselves.
    let overlays = window.overlays();
    let overlay = |c: crate::ui::OverlayCover| Rect {
        x: c.x,
        y: c.y,
        w: c.width,
        h: c.height,
    };
    if overlays.get_hint_open() {
        out.push(overlay(overlays.get_hint_cover()));
    }
    if overlays.get_name_open() {
        out.push(overlay(overlays.get_name_cover()));
    }
    if overlays.get_first_run_open() {
        out.push(overlay(overlays.get_first_run_cover()));
    }
    if overlays.get_vertical_open() {
        out.push(overlay(overlays.get_vertical_cover()));
    }
    if overlays.get_transition_open() {
        out.push(overlay(overlays.get_transition_cover()));
    }
    if overlays.get_scene_transition_open() {
        out.push(overlay(overlays.get_scene_transition_cover()));
    }
    // Drawn only while it has rows (`main_window.slint`).
    if overlays.get_send_levels_open()
        && studio
            .mixer
            .as_ref()
            .is_some_and(|m| slint::Model::row_count(&m.get_send_levels()) > 0)
    {
        out.push(overlay(overlays.get_send_levels_cover()));
    }
    if overlays.get_live_open() {
        out.push(overlay(overlays.get_live_cover()));
    }
    if overlays.get_more_open() && overlays.get_more_count() > 0 {
        out.push(overlay(overlays.get_more_cover()));
    }
    if overlays.get_color_open() {
        out.push(overlay(overlays.get_color_cover()));
    }
    if overlays.get_select_open() {
        out.push(overlay(overlays.get_select_cover()));
    }
    if overlays.get_picker_open() {
        out.push(overlay(overlays.get_picker_cover()));
    }
    // The drawn context menu, its submenu and a group's submenu inside it (ADR-0137
    // decision 9).
    let menus = window.context_menus();
    if menus.get_open() {
        out.push(overlay(menus.get_cover()));
        if menus.get_sub_open() {
            out.push(overlay(menus.get_sub_cover()));
        }
        if menus.get_sub2_open() {
            out.push(overlay(menus.get_sub2_cover()));
        }
    }
    let app_menu = window.app_menus();
    if app_menu.get_open() || app_menu.get_palette_open() {
        out.push(overlay(app_menu.get_cover()));
    }
    if overlays.get_tip_shown() {
        out.push(overlay(overlays.get_tip_cover()));
    }
}

fn show(which: Picture, frame: PreviewFrame) {
    PREVIEW.with(|p| {
        if let Some(st) = p.borrow_mut()[which.index()].as_mut() {
            let now = st.clock.now();
            st.layer.show(frame, now);
        }
    });
    retire(which);
}

/// Releases replaced frames the compositor no longer reads. Never waits; while frames
/// wait, the frame thread holds the next frame to the oldest one's due time, or posts a
/// retire-only call at that time when no frame comes (ADR-0216).
fn retire(which: Picture) {
    PREVIEW.with(|p| {
        let mut p = p.borrow_mut();
        let Some(st) = p[which.index()].as_mut() else {
            return;
        };
        st.layer.retire(st.clock.now());
        st.due.set(st.layer.next_retire());
    });
}

/// True when a turned mark's bounds touch the panel area `[x, y, w, h]`.
fn turned_touches(m: &transform::Mark, area: [f32; 4]) -> bool {
    let (s, c) = m.angle.to_radians().sin_cos();
    let (hw, hh) = (m.rect.w / 2.0, m.rect.h / 2.0);
    let ex = hw * c.abs() + hh * s.abs();
    let ey = hw * s.abs() + hh * c.abs();
    let (cx, cy) = (m.rect.x + hw, m.rect.y + hh);
    cx + ex > 0.0 && cy + ey > 0.0 && cx - ex < area[2] && cy - ey < area[3]
}

/// Draws the selection over `which` picture (ADR-0048): `marks` in its panel's
/// coordinates, placed into the window like the layer, in the theme's colours. Does
/// nothing when they did not change.
pub fn set_marks(window: &MainWindow, which: Picture, marks: &[transform::Mark]) {
    let i = which.index();
    let theme = window.global::<Theme>();
    let rgba = |c: slint::Color| {
        let c = c.to_argb_u8();
        [c.red, c.green, c.blue, c.alpha]
    };
    let accent = rgba(theme.get_accent());
    let fill = rgba(theme.get_surface_raised());
    let placeholder = rgba(theme.get_border_strong());
    let guide = rgba(theme.get_text_secondary());
    let align = rgba(theme.get_guide_align());
    #[cfg(target_os = "macos")]
    let scale = 1.0;
    #[cfg(windows)]
    let scale = f64::from(window.window().scale_factor());
    // Marks are clipped to the panel's picture area: past it they would cover other
    // panels, which the layer sits above.
    let Some(area) = AREA.with(|a| a[i].get()) else {
        return;
    };
    PREVIEW.with(|p| {
        let mut p = p.borrow_mut();
        let Some(st) = p[i].as_mut() else { return };
        let mut changed = false;
        let mut n = 0;
        for m in marks {
            // A turned mark cannot be clipped to the panel as a rectangle: it is drawn
            // whole while any of it is inside, and left out when it is wholly outside.
            let turned = m.angle != 0.0;
            let x0 = if turned { m.rect.x } else { m.rect.x.max(0.0) };
            let y0 = if turned { m.rect.y } else { m.rect.y.max(0.0) };
            let (x1, y1) = if turned {
                (m.rect.x + m.rect.w, m.rect.y + m.rect.h)
            } else {
                (
                    (m.rect.x + m.rect.w).min(area[2]),
                    (m.rect.y + m.rect.h).min(area[3]),
                )
            };
            if turned && !turned_touches(m, area) {
                continue;
            }
            if x1 <= x0 || y1 <= y0 || n == MAX_MARKS {
                continue;
            }
            let mark = Mark {
                x: f64::from(area[0] + x0) * scale,
                y: f64::from(area[1] + y0) * scale,
                width: f64::from(x1 - x0) * scale,
                height: f64::from(y1 - y0) * scale,
                angle: f64::from(m.angle),
                rgba: match m.kind {
                    MarkKind::HandleFill => fill,
                    MarkKind::Placeholder => placeholder,
                    MarkKind::Guide => guide,
                    MarkKind::Align => align,
                    MarkKind::Outline | MarkKind::HandleBorder => accent,
                },
            };
            match st.marks.get_mut(n) {
                Some(old) if *old == mark => {}
                Some(old) => {
                    *old = mark;
                    changed = true;
                }
                None => {
                    st.marks.push(mark);
                    changed = true;
                }
            }
            n += 1;
        }
        if st.marks.len() != n {
            st.marks.truncate(n);
            changed = true;
        }
        if changed {
            st.layer.set_marks(&st.marks);
        }
    });
}

/// Drops the layer (its frames go back) before the studio stops, or while the main
/// window is hidden; the frame thread ends and unsubscribes. [`connect`] starts again.
pub fn close() {
    for which in Picture::ALL {
        close_one(which);
    }
}

/// The shown browser panel's page picture (ADR-0278 decision 7): the old one goes,
/// and `endpoint`, when given, connects.
pub fn connect_browser(endpoint: Option<PreviewEndpoint>) {
    BROWSER_ENDPOINT.with(|e| e.borrow_mut().clone_from(&endpoint));
    close_one(Picture::Browser);
    if let Some(endpoint) = endpoint {
        let generation =
            GENERATION[Picture::Browser.index()].load(std::sync::atomic::Ordering::Relaxed);
        connect(Picture::Browser, endpoint, move |ok| {
            // A newer connection (or none) replaced this one: nothing to say or place.
            if GENERATION[Picture::Browser.index()].load(std::sync::atomic::Ordering::Relaxed)
                != generation
            {
                return;
            }
            if !ok {
                rbs_core::warn!(
                    rbs_core::log::Area::Ui,
                    "browser panel: the page's picture did not connect"
                );
                return;
            }
            // Attach the new layer before its first frame, which is posted after this:
            // a still page sends one frame, and a layer without a window loses it
            // (SC-PC, 2026-12-21: blank panel after a resize until the next redraw).
            let ctx = crate::CTX.with(|c| c.borrow().clone());
            if let Some(ctx) = ctx {
                ctx.update(|app| place_all(app));
            }
        });
    }
}

/// [`close`] for one picture: the preview scene's when studio mode ends (ADR-0061).
pub fn close_one(which: Picture) {
    let i = which.index();
    GENERATION[i].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    PREVIEW.with(|p| p.borrow_mut()[i].take());
}
