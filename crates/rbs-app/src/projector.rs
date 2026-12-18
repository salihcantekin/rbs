//! Projector windows (ADR-0125): the program of the main or the vertical canvas in a
//! window of its own, to share in a video call or to put on another display.
//!
//! Spec: `docs/specs/ui-design-system.md`, "Projector window".
//!
//! - The picture is the studio's projector picture at the canvas's size (the host adds
//!   it while the projector is open, decision 2), shown as a native layer over the
//!   whole window, like the Program picture (ADR-0034, ADR-0036). Nothing else is drawn
//!   in the window: a video call captures all of it (decision 5).
//! - The window has no chrome and no minimise button (decisions 5 and 7). A press moves
//!   it; on Windows, where it has no frame, a press near an edge resizes it. Its menu is
//!   the native `CommandMenu` (decision 6). Esc closes it.
//! - Sizes (decision 8): Window, Exact pixels (`canvas / k` physical pixels) and full
//!   screen on a display. A resize by hand turns Exact pixels back to Window.
//! - One projector per canvas; the host knows it by [`host_id`]. With no projector open
//!   nothing here runs (P13): no window, layer, thread or timer.
//!
//! - The guest's Host view (ADR-0233 decision 2) keeps its title bar and has a control
//!   strip under the picture (self-view, Leave); its picture layer stops above the
//!   strip. Its self-view tile is a second layer, the studio's projector [`SELF_VIEW_ID`]
//!   of the guest's own program, in the picture's lower-right corner ([`tile_shown`]).
//!
//! UI thread only. The frame thread of each picture hands frames to the UI thread.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

#[cfg(any(target_os = "macos", windows))]
use rbs_core::time::Clock;
use rbs_core::time::MonotonicClock;
use rbs_gpu::share::PreviewEndpoint;
#[cfg(any(target_os = "macos", windows))]
use rbs_gpu::share::{PreviewFrame, PreviewSubscriber};
use rbs_ui::projector::{
    ProjectorCanvas, ProjectorContent, ProjectorSize, exact_size, fitted_size, shared_size,
    shared_text,
};
use rbs_ui::workspace::Placement;
use slint::ComponentHandle;
use slint::winit_030::winit;
use slint::winit_030::{EventResult, WinitWindowAccessor};
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::keyboard::{Key, NamedKey};

use crate::ui::{ProjectorWindow, Tokens};
use crate::{entry, window_place};
use rbs_ui::text::Message as Msg;

/// `message` in the window's words.
fn t(message: &Msg) -> String {
    rbs_app::host_text::text(message)
}

/// Every projector window's title starts with this.
const TITLE_PREFIX: &str = "RBS Projector";

/// How long connecting to the projector's picture may take before it is given up.
#[cfg(any(target_os = "macos", windows))]
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// How many times a picture that does not answer is asked again (a minute in all).
#[allow(dead_code)] // Linux has no preview service.
const CONNECT_TRIES: u32 = 12;
/// The pause before a picture is asked again.
#[allow(dead_code)] // Linux has no preview service.
const RETRY_PAUSE: Duration = Duration::from_millis(250);

/// The studio's projector of the guest's own program for the Host view's self-view tile.
pub const SELF_VIEW_ID: u32 = 3;

/// Which of a window's layers: its picture, or the Host view's self-view tile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Which {
    Picture,
    Tile,
}

/// The self-view tile shows only while it is on and the window is not minimised (rule
/// 13: a native layer follows its host's visibility) and the picture area can hold it
/// next to the host's picture (at least twice its width).
#[allow(dead_code)] // Placed only where layers exist (macOS, Windows).
pub fn tile_shown(on: bool, minimised: bool, area_w: f64, tile_w: f64) -> bool {
    on && !minimised && area_w >= 2.0 * tile_w
}

/// The id the studio host knows a canvas's projector by: one projector per canvas.
pub fn host_id(canvas: ProjectorCanvas) -> u32 {
    match canvas {
        ProjectorCanvas::Main => 0,
        ProjectorCanvas::Vertical => 1,
        ProjectorCanvas::HostView => 2,
    }
}

/// The canvas of a host id.
pub fn canvas_of(id: u32) -> Option<ProjectorCanvas> {
    match id {
        0 => Some(ProjectorCanvas::Main),
        1 => Some(ProjectorCanvas::Vertical),
        2 => Some(ProjectorCanvas::HostView),
        _ => None,
    }
}

/// Whether the window keeps the OS title bar: only the guest's Host view, which is
/// never shared into a call (ADR-0206 decision 9); a projector of a canvas has none
/// (ADR-0125 decision 5).
pub fn framed(canvas: ProjectorCanvas) -> bool {
    canvas == ProjectorCanvas::HostView
}

/// The window title, which video calls list the window by; the Host view shows it in
/// its title bar.
pub fn title(canvas: ProjectorCanvas) -> String {
    match canvas {
        ProjectorCanvas::Main => t(&Msg::app_pj_program(TITLE_PREFIX)),
        ProjectorCanvas::Vertical => t(&Msg::app_pj_vertical(TITLE_PREFIX)),
        ProjectorCanvas::HostView => t(&Msg::app_pj_host_view()),
    }
}

/// `canvas=main` or `canvas=vertical`: what the registry's projector commands take.
pub fn param(canvas: ProjectorCanvas) -> &'static str {
    match canvas {
        ProjectorCanvas::Main => "main",
        ProjectorCanvas::Vertical => "vertical",
        ProjectorCanvas::HostView => "host",
    }
}

/// The canvas a command's `canvas` parameter names.
pub fn parse_param(value: &str) -> Option<ProjectorCanvas> {
    match value {
        "main" => Some(ProjectorCanvas::Main),
        "vertical" => Some(ProjectorCanvas::Vertical),
        "host" => Some(ProjectorCanvas::HostView),
        _ => None,
    }
}

/// The window a projector starts as (decisions 5 and 7), from the backend's window
/// attributes hook; every other window passes unchanged. The hook runs when a window
/// component is created, before it has its title, so [`open_slot`] marks the one it
/// creates ([`MAKING`]). Not focused when it opens, no minimise or zoom button; on
/// macOS a hidden, transparent title bar over the full content (so the window still
/// resizes at its edges), on Windows no frame.
pub fn attributes(a: winit::window::WindowAttributes) -> winit::window::WindowAttributes {
    let Some(canvas) = MAKING.with(Cell::get) else {
        return a;
    };
    if framed(canvas) {
        // The Host view is the guest's own window on the host's picture: never shared
        // into a call, so it keeps the OS title bar, which names it and closes it.
        return a.with_active(false).with_enabled_buttons(
            winit::window::WindowButtons::CLOSE | winit::window::WindowButtons::MINIMIZE,
        );
    }
    let a = a
        .with_active(false)
        .with_enabled_buttons(winit::window::WindowButtons::CLOSE);
    #[cfg(target_os = "macos")]
    let a = {
        use winit::platform::macos::WindowAttributesExtMacOS;
        a.with_titlebar_transparent(true)
            .with_title_hidden(true)
            .with_titlebar_buttons_hidden(true)
            .with_fullsize_content_view(true)
    };
    #[cfg(windows)]
    let a = a.with_decorations(false);
    a
}

/// Sets the title of `canvas`'s window, if it is open (the Host view's title says what
/// the host does with its picture).
pub fn retitle(canvas: ProjectorCanvas, text: &str) {
    SLOTS.with(|slots| {
        let Ok(slots) = slots.try_borrow() else {
            return;
        };
        if let Some(s) = slots.iter().find(|s| s.canvas == canvas) {
            s.window.set_window_title(text.into());
        }
    });
}

/// Sets the Host view strip's connection line (ADR-0244 decision 9).
pub fn set_call_line(canvas: ProjectorCanvas, text: &str) {
    SLOTS.with(|slots| {
        let Ok(slots) = slots.try_borrow() else {
            return;
        };
        if let Some(s) = slots.iter().find(|s| s.canvas == canvas) {
            s.window.set_call_line(text.into());
        }
    });
}

/// What a projector tells the shell.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// Esc, or the OS asked to close it: close the projector.
    Close(ProjectorCanvas),
    /// Its size or display changed (a resize by hand turns Exact pixels to Window):
    /// save the content and placement.
    Changed(ProjectorCanvas),
}

/// How the menu and the registry see an open projector.
#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    /// Its canvas.
    pub canvas: ProjectorCanvas,
    /// "Shared at 1920 × 1080", from the window's physical pixels now.
    pub shared: String,
    /// Its size.
    pub size: ProjectorSize,
    /// The display it is full screen on, by name.
    pub fullscreen: Option<String>,
}

// Made only where pictures exist (macOS, Windows).
#[cfg_attr(not(any(target_os = "macos", windows)), allow(dead_code))]
struct Layer {
    #[cfg(any(target_os = "macos", windows))]
    layer: rbs_gpu::share::PreviewLayer,
    attached: bool,
    clock: MonotonicClock,
    timer: slint::Timer,
}

struct Slot {
    canvas: ProjectorCanvas,
    content: ProjectorContent,
    window: ProjectorWindow,
    /// The canvas's size in pixels (Exact pixels and the shared size use it).
    canvas_size: [u32; 2],
    /// The display it is full screen on, by name.
    fullscreen: Option<String>,
    /// The placement the workspace had: kept while its display is missing, so a save
    /// does not lose it (ADR-0125 round 2, N2).
    saved: Option<Placement>,
    /// Exact pixels: the fraction in use.
    exact_k: Option<u32>,
    /// A size this module asked for: its resize event is not a resize by hand.
    asked: Rc<Cell<Option<[u32; 2]>>>,
    /// Opened, its size not applied yet: the OS window exists only once it first draws.
    /// `Some(display)` for full screen on that display.
    pending: Option<Option<String>>,
    cursor: slint::Timer,
    layer: Option<Layer>,
    /// Bumped to end the frame thread of the connection before.
    generation: Arc<AtomicU64>,
    endpoint: Option<PreviewEndpoint>,
    /// The Host view's self-view tile, as `layer`, `generation` and `endpoint`.
    tile: Option<Layer>,
    tile_generation: Arc<AtomicU64>,
    tile_endpoint: Option<PreviewEndpoint>,
}

impl Slot {
    fn layer_of(&mut self, which: Which) -> &mut Option<Layer> {
        match which {
            Which::Picture => &mut self.layer,
            Which::Tile => &mut self.tile,
        }
    }
}

/// Where projector events go.
type Sink = Rc<dyn Fn(Event)>;

thread_local! {
    static SLOTS: RefCell<Vec<Slot>> = const { RefCell::new(Vec::new()) };
    /// Set while [`open_slot`] creates a projector window, for [`attributes`].
    static MAKING: Cell<Option<ProjectorCanvas>> = const { Cell::new(None) };
    /// Where the shell's events go, set once by [`install`].
    static EVENTS: RefCell<Option<Sink>> = const { RefCell::new(None) };
}

/// Where projector events go (the shell's `Ctx::update`).
pub fn install(events: impl Fn(Event) + 'static) {
    EVENTS.with(|e| *e.borrow_mut() = Some(Rc::new(events)));
}

fn emit(event: Event) {
    let sink = EVENTS.with(|e| e.borrow().clone());
    if let Some(sink) = sink {
        sink(event);
    }
}

/// The projectors that should be open, with their placements and the canvas sizes:
/// opens a window for each new one (`make` sets up its globals), closes windows no
/// longer wanted, and applies a changed size.
pub fn sync(
    wanted: &[(ProjectorContent, Option<Placement>, [u32; 2])],
    make: &dyn Fn(ProjectorCanvas, &ProjectorWindow),
    main: &slint::Window,
) {
    SLOTS.with(|slots| {
        let mut slots = slots.borrow_mut();
        slots.retain_mut(|s| {
            let keep = wanted.iter().any(|(c, ..)| c.canvas == s.canvas);
            if !keep {
                close_slot(s);
            }
            keep
        });
        for (content, placement, canvas_size) in wanted {
            if let Some(s) = slots.iter_mut().find(|s| s.canvas == content.canvas) {
                s.canvas_size = *canvas_size;
                if s.content.size != content.size {
                    s.content = content.clone();
                    apply_size(s);
                }
                continue;
            }
            let Some(slot) = open_slot(content, placement.clone(), *canvas_size, make, main) else {
                continue;
            };
            // macOS draws a new window once inside `show`, before the slot is listed,
            // and maybe never again: its size is applied apart from any draw.
            settle(content.canvas, 0);
            let weak = slot.window.as_weak();
            entry::single_shot(Duration::ZERO, move || {
                if let Some(w) = weak.upgrade() {
                    w.window().request_redraw();
                }
            });
            rbs_core::info!(
                rbs_core::log::Area::Ui,
                "projector: {} opened",
                param(content.canvas)
            );
            slots.push(slot);
        }
    });
}

fn open_slot(
    content: &ProjectorContent,
    placement: Option<Placement>,
    canvas_size: [u32; 2],
    make: &dyn Fn(ProjectorCanvas, &ProjectorWindow),
    main: &slint::Window,
) -> Option<Slot> {
    MAKING.with(|m| m.set(Some(content.canvas)));
    let made = ProjectorWindow::new();
    MAKING.with(|m| m.set(None));
    let window = match made {
        Ok(w) => w,
        Err(e) => {
            rbs_core::warn!(rbs_core::log::Area::Ui, "projector: no window: {e}");
            return None;
        }
    };
    let canvas = content.canvas;
    window.set_window_title(title(canvas).into());
    window.set_frameless(cfg!(windows) && !framed(canvas));
    window.set_call(framed(canvas));
    window.set_waiting(true);
    window.set_menu_target(format!("canvas={}", param(canvas)).into());
    make(canvas, &window);
    // A window as wide as a floating window, in the canvas's shape.
    let t = window.global::<Tokens>();
    let w = t.get_size_floating_w();
    let h = if canvas_size[0] > 0 {
        w * canvas_size[1] as f32 / canvas_size[0] as f32
    } else {
        t.get_size_floating_h()
    };
    // The Host view's control strip is under the picture.
    let h = if framed(canvas) {
        h + t.get_size_call_strip_h()
    } else {
        h
    };
    window
        .window()
        .set_size(slint::WindowSize::Logical(slint::LogicalSize::new(w, h)));
    if framed(canvas) && placement.is_none() {
        // The Host view opens by itself: in the main window's top-right corner, so it
        // is on the same screen and leaves the preview's centre free.
        window_place::top_right_on(
            window.window(),
            main,
            slint::LogicalSize::new(w, h),
            t.get_space_8(),
        );
    }
    let asked = Rc::new(Cell::new(None));
    install_events(&window, canvas, Rc::clone(&asked));
    let place = window.as_weak();
    let set = entry::set_rendering_notifier(window.window(), move |state, _| {
        if matches!(state, slint::RenderingState::BeforeRendering)
            && let Some(w) = place.upgrade()
        {
            place_layer(canvas, &w);
        }
    });
    if let Err(e) = set {
        rbs_core::warn!(
            rbs_core::log::Area::Ui,
            "projector: no rendering notifier: {e:?}"
        );
    }
    entry::on_close_requested(window.window(), move || {
        emit(Event::Close(canvas));
        slint::CloseRequestResponse::HideWindow
    });
    if let Err(e) = window.show() {
        rbs_core::warn!(rbs_core::log::Area::Ui, "projector: cannot show: {e}");
        return None;
    }
    #[cfg(windows)]
    keep_visible(&window);
    let fullscreen = placement
        .as_ref()
        .filter(|p| p.fullscreen)
        .and_then(|p| p.connector.clone());
    Some(Slot {
        canvas,
        content: content.clone(),
        window,
        canvas_size,
        fullscreen: None,
        saved: placement,
        exact_k: None,
        asked,
        pending: Some(fullscreen),
        cursor: slint::Timer::default(),
        layer: None,
        generation: Arc::new(AtomicU64::new(0)),
        endpoint: None,
        tile: None,
        tile_generation: Arc::new(AtomicU64::new(0)),
        tile_endpoint: None,
    })
}

/// Applies a new projector's size once its OS window exists: Exact pixels needs the
/// window's display, full screen the window itself. Not tied to a draw (a window whose
/// content never changes may not draw again); it looks again a few times until the
/// window is there.
fn settle(canvas: ProjectorCanvas, tries: u32) {
    let after = if tries == 0 {
        Duration::ZERO
    } else {
        SETTLE_RETRY
    };
    entry::single_shot(after, move || {
        let again = SLOTS.with(|slots| {
            let Ok(mut slots) = slots.try_borrow_mut() else {
                return true;
            };
            let Some(s) = slots.iter_mut().find(|s| s.canvas == canvas) else {
                return false;
            };
            if s.pending.is_none() {
                return false;
            }
            if s.window.window().with_winit_window(|_| ()).is_none() {
                return true;
            }
            match s.pending.take() {
                Some(Some(name)) => set_fullscreen_on(s, Some(name)),
                Some(None) => apply_size(s),
                None => {}
            }
            false
        });
        if again && tries < SETTLE_TRIES {
            settle(canvas, tries + 1);
        } else if again {
            rbs_core::warn!(
                rbs_core::log::Area::Ui,
                "projector: {} has no window to size",
                param(canvas)
            );
        }
    });
}

/// How often and how many times [`settle`] looks for a new window: a second at most.
const SETTLE_RETRY: Duration = Duration::from_millis(20);
const SETTLE_TRIES: u32 = 50;

/// Places the layer for a window of `size` physical pixels now, in the resize event
/// itself: the toolkit learns the new size only after this event, so the size comes
/// from the event. Inside a borrow of the projectors (a size this module asked for is
/// applied synchronously by some systems) it is placed after this event instead.
#[cfg(any(target_os = "macos", windows))]
fn place_now(
    canvas: ProjectorCanvas,
    pw: &ProjectorWindow,
    size: winit::dpi::PhysicalSize<u32>,
    scale: f64,
) {
    if !place_layer_at(canvas, pw, size, scale) {
        place_soon(canvas, pw);
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
fn place_now(_: ProjectorCanvas, _: &ProjectorWindow, _: winit::dpi::PhysicalSize<u32>, _: f64) {}

/// Places the layer after this event, outside any borrow of the projectors.
#[cfg(any(target_os = "macos", windows))]
fn place_soon(canvas: ProjectorCanvas, pw: &ProjectorWindow) {
    let weak = pw.as_weak();
    entry::single_shot(Duration::ZERO, move || {
        if let Some(w) = weak.upgrade() {
            place_layer(canvas, &w);
        }
    });
}

#[cfg(not(any(target_os = "macos", windows)))]
fn place_soon(_: ProjectorCanvas, _: &ProjectorWindow) {}

fn close_slot(s: &mut Slot) {
    s.generation.fetch_add(1, Ordering::Relaxed);
    s.layer = None;
    s.tile_generation.fetch_add(1, Ordering::Relaxed);
    *s.layer_of(Which::Tile) = None;
    s.cursor.stop();
    let _ = s.window.hide();
}

/// Closes every projector window and drops its layer (the frames go back before the
/// studio stops). The workspace keeps them.
pub fn close_all() {
    SLOTS.with(|slots| {
        for mut s in slots.borrow_mut().drain(..) {
            close_slot(&mut s);
        }
    });
}

/// Drops every projector's layer (its frames go back) before the studio stops; the
/// windows stay black until the host sends the new pictures after the restart.
pub fn drop_pictures() {
    SLOTS.with(|slots| {
        for s in slots.borrow_mut().iter_mut() {
            s.generation.fetch_add(1, Ordering::Relaxed);
            s.layer = None;
            s.endpoint = None;
            s.tile_generation.fetch_add(1, Ordering::Relaxed);
            s.tile = None;
            s.tile_endpoint = None;
        }
    });
}

/// The host's news of a projector's picture: connect to a new endpoint, or drop the
/// layer while there is none (suspended).
pub fn picture(canvas: ProjectorCanvas, endpoint: Option<PreviewEndpoint>) {
    SLOTS.with(|slots| {
        let mut slots = slots.borrow_mut();
        let Some(s) = slots.iter_mut().find(|s| s.canvas == canvas) else {
            return;
        };
        if s.endpoint == endpoint {
            return;
        }
        rbs_core::info!(
            rbs_core::log::Area::Ui,
            "projector: {} {}",
            param(canvas),
            if endpoint.is_some() {
                "has a picture"
            } else {
                "has no picture"
            }
        );
        s.generation.fetch_add(1, Ordering::Relaxed);
        s.layer = None;
        s.endpoint.clone_from(&endpoint);
        s.window.set_waiting(true);
        if let Some(endpoint) = endpoint {
            connect(canvas, Which::Picture, endpoint, Arc::clone(&s.generation));
        }
    });
}

/// The host's news of the self-view picture ([`SELF_VIEW_ID`]) for the Host view.
pub fn tile_picture(endpoint: Option<PreviewEndpoint>) {
    SLOTS.with(|slots| {
        let mut slots = slots.borrow_mut();
        let Some(s) = slots.iter_mut().find(|s| framed(s.canvas)) else {
            return;
        };
        if s.tile_endpoint == endpoint {
            return;
        }
        s.tile_generation.fetch_add(1, Ordering::Relaxed);
        s.tile = None;
        s.tile_endpoint.clone_from(&endpoint);
        if let Some(endpoint) = endpoint {
            connect(
                s.canvas,
                Which::Tile,
                endpoint,
                Arc::clone(&s.tile_generation),
            );
        }
    });
}

/// The canvas of a host projector id; the self-view picture goes to the Host view's
/// tile here (and has no canvas of its own).
pub fn canvas_or_tile(
    id: u32,
    picture: &Option<PreviewEndpoint>,
    state: &rbs_app::studio_host::ProjectorState,
) -> Option<ProjectorCanvas> {
    if id == SELF_VIEW_ID {
        let closed = matches!(state, rbs_app::studio_host::ProjectorState::Closed(_));
        tile_picture(if closed { None } else { picture.clone() });
        return None;
    }
    canvas_of(id)
}

/// Places the Host view's layers again (self-view turned on or off).
pub fn replace_host_view() {
    let window = SLOTS.with(|slots| {
        let slots = slots.try_borrow().ok()?;
        slots
            .iter()
            .find(|s| framed(s.canvas))
            .map(|s| (s.canvas, s.window.as_weak()))
    });
    if let Some((canvas, w)) = window
        && let Some(w) = w.upgrade()
    {
        place_soon(canvas, &w);
    }
}

/// The canvases whose projector window is open.
pub fn open_canvases() -> Vec<ProjectorCanvas> {
    SLOTS.with(|slots| slots.borrow().iter().map(|s| s.canvas).collect())
}

/// Runs `f` on every open projector window (to give each the look again after a theme
/// change, themes spec "Applying").
pub fn each_window(f: impl Fn(&ProjectorWindow)) {
    SLOTS.with(|slots| {
        for s in slots.borrow().iter() {
            f(&s.window);
        }
    });
}

/// The open projectors as the menu shows them.
pub fn shown() -> Vec<Shown> {
    SLOTS.with(|slots| {
        slots
            .borrow()
            .iter()
            .map(|s| {
                let size = s.window.window().size();
                let shared = shared_size([size.width, size.height], s.canvas_size);
                Shown {
                    canvas: s.canvas,
                    shared: shared_text(shared, s.canvas_size, s.exact_k),
                    size: s.content.size,
                    fullscreen: s.fullscreen.clone(),
                }
            })
            .collect()
    })
}

/// The names of the connected displays, for Full screen on a display.
pub fn displays() -> Vec<String> {
    SLOTS.with(|slots| {
        let slots = slots.borrow();
        let Some(s) = slots.first() else {
            return Vec::new();
        };
        s.window
            .window()
            .with_winit_window(|w| {
                w.available_monitors()
                    .filter_map(|m| m.name())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
    })
}

/// The content and placement to save for a projector now.
pub fn saved(canvas: ProjectorCanvas) -> Option<(ProjectorContent, Option<Placement>)> {
    SLOTS.with(|slots| {
        let slots = slots.borrow();
        let s = slots.iter().find(|s| s.canvas == canvas)?;
        let placement = match &s.fullscreen {
            Some(name) => Some(Placement {
                connector: Some(name.clone()),
                fullscreen: true,
                ..Placement::default()
            }),
            None => s.saved.clone().filter(|p| !p.fullscreen),
        };
        Some((s.content.clone(), placement))
    })
}

/// Sets a projector's size from its menu: Window, Exact pixels, or full screen on the
/// display named `display`.
pub fn set_size(canvas: ProjectorCanvas, size: ProjectorSize, display: Option<String>) {
    SLOTS.with(|slots| {
        let mut slots = slots.borrow_mut();
        let Some(s) = slots.iter_mut().find(|s| s.canvas == canvas) else {
            return;
        };
        s.saved = None;
        match display {
            Some(name) => set_fullscreen_on(s, Some(name)),
            None => {
                if s.fullscreen.is_some() {
                    set_fullscreen_on(s, None);
                }
                s.content = s.content.clone().with_size(size);
                apply_size(s);
            }
        }
    });
    emit(Event::Changed(canvas));
}

/// Brings a projector to the front (a second open of the same canvas, decision 9).
pub fn raise(canvas: ProjectorCanvas) {
    SLOTS.with(|slots| {
        if let Some(s) = slots.borrow().iter().find(|s| s.canvas == canvas) {
            s.window.window().with_winit_window(|w| w.focus_window());
        }
    });
}

/// Exact pixels: the window's content becomes `canvas / k` physical pixels on its
/// display (decision 8). Window size leaves the window as it is.
fn apply_size(s: &mut Slot) {
    if s.content.size == ProjectorSize::Window || s.fullscreen.is_some() {
        s.exact_k = None;
        return;
    }
    let canvas = s.canvas_size;
    let asked = Rc::clone(&s.asked);
    let kind = s.content.size;
    let k = s.window.window().with_winit_window(|w| {
        let visible = visible_area(w).unwrap_or([canvas[0], canvas[1]]);
        // Exact pixels keeps a whole fraction of the canvas; the fixed sizes keep the
        // canvas's shape and are cut down to the display (ADR-0226).
        let (size, k) = match kind {
            ProjectorSize::Long(n) => (fitted_size(canvas, Some(n), visible), 0),
            ProjectorSize::Canvas => (
                fitted_size(canvas, Some(canvas[0].max(canvas[1])), visible),
                0,
            ),
            ProjectorSize::Fill => (fitted_size(canvas, None, visible), 0),
            _ => exact_size(canvas, visible),
        };
        asked.set(Some(size));
        let _ = w.request_inner_size(winit::dpi::PhysicalSize::new(size[0], size[1]));
        if kind == ProjectorSize::Fill {
            centre_on_display(w, size);
        }
        k
    });
    rbs_core::debug!(
        rbs_core::log::Area::Ui,
        "projector: {} exact pixels, a fraction of 1/{}",
        param(s.canvas),
        k.unwrap_or(0)
    );
    // Only Exact pixels is "1/k of the canvas"; the fixed sizes have no fraction.
    s.exact_k = k.filter(|_| kind == ProjectorSize::Exact);
}

/// Moves the window, of content `size` physical pixels, to the middle of its display:
/// Fill screen makes it as large as the display allows, wherever it was before.
fn centre_on_display(w: &winit::window::Window, size: [u32; 2]) {
    let Some(m) = w.current_monitor() else {
        return;
    };
    let (outer, inner) = (w.outer_size(), w.inner_size());
    let total = [
        f64::from(size[0] + outer.width.saturating_sub(inner.width)),
        f64::from(size[1] + outer.height.saturating_sub(inner.height)),
    ];
    let (at, area) = (m.position(), m.size());
    let to = winit::dpi::PhysicalPosition::new(
        f64::from(at.x) + (f64::from(area.width) - total[0]) / 2.0,
        f64::from(at.y) + (f64::from(area.height) - total[1]) / 2.0,
    );
    // Logical units of the display's scale: macOS reads a physical position with the
    // scale of the display the window is on, which differs while it is moving.
    w.set_outer_position(to.to_logical::<f64>(m.scale_factor()));
}

/// Full screen on the display named `name` (macOS: a borderless window over the whole
/// display, not a Space; Windows: borderless over the monitor), or back to a window.
fn set_fullscreen_on(s: &mut Slot, name: Option<String>) {
    let found = s.window.window().with_winit_window(|w| {
        let monitor = name.as_ref().and_then(|n| {
            w.available_monitors()
                .find(|m| m.name().as_ref() == Some(n))
        });
        match (&name, monitor) {
            (Some(_), Some(m)) => {
                #[cfg(target_os = "macos")]
                {
                    use winit::platform::macos::WindowExtMacOS;
                    // Onto the display first, at its size: simple full screen covers the
                    // display the window is on, and a window moved elsewhere would
                    // otherwise end up the display's size but off it. Logical units of
                    // the display's own scale: a physical position would be read with
                    // the scale of the display the window is on now.
                    let scale = m.scale_factor();
                    let at = m.position().to_logical::<f64>(scale);
                    w.set_outer_position(at);
                    let _ = w.request_inner_size(m.size().to_logical::<f64>(scale));
                    w.set_simple_fullscreen(true);
                    w.set_outer_position(at);
                }
                #[cfg(not(target_os = "macos"))]
                w.set_fullscreen(Some(winit::window::Fullscreen::Borderless(Some(m))));
                true
            }
            _ => {
                #[cfg(target_os = "macos")]
                {
                    use winit::platform::macos::WindowExtMacOS;
                    w.set_simple_fullscreen(false);
                }
                #[cfg(not(target_os = "macos"))]
                w.set_fullscreen(None);
                false
            }
        }
    });
    s.fullscreen = if found == Some(true) { name } else { None };
    s.exact_k = None;
}

/// The display's area windows may use, in physical pixels (without the menu bar, Dock
/// or taskbar): the shell's answer for the window's display, else the whole display
/// (Linux, or a system that cannot say).
fn visible_area(w: &winit::window::Window) -> Option<[u32; 2]> {
    use raw_window_handle::HasWindowHandle;
    let shell = w
        .window_handle()
        .ok()
        .and_then(|h| rbs_app::shell::current().screen_work_area(h).ok());
    shell.or_else(|| {
        let s = w.current_monitor()?.size();
        Some([s.width, s.height])
    })
}

/// The window's own events, before Slint handles them: a press moves the window (on
/// Windows near an edge it resizes it), a right click opens the menu, Esc closes, the
/// pointer hides after a rest, and a resize by hand leaves Exact pixels.
fn install_events(
    window: &ProjectorWindow,
    canvas: ProjectorCanvas,
    asked: Rc<Cell<Option<[u32; 2]>>>,
) {
    let weak = window.as_weak();
    let at = Rc::new(Cell::new((0.0f64, 0.0f64)));
    window.window().on_winit_window_event(move |sw, event| {
        let Some(pw) = weak.upgrade() else {
            return EventResult::Propagate;
        };
        let _ = rbs_crash::contain(|| {
            sw.with_winit_window(|w| on_event(w, event, canvas, &pw, &at, &asked))
        });
        // On Windows the pointer shows a resize arrow at the frameless edges; the
        // toolkit, which has nothing to point at in this window, would set it back.
        if cfg!(windows) && !framed(canvas) && matches!(event, WindowEvent::CursorMoved { .. }) {
            return EventResult::PreventDefault;
        }
        EventResult::Propagate
    });
}

fn on_event(
    w: &winit::window::Window,
    event: &WindowEvent,
    canvas: ProjectorCanvas,
    pw: &ProjectorWindow,
    at: &Cell<(f64, f64)>,
    asked: &Cell<Option<[u32; 2]>>,
) {
    // The Host view is an ordinary window with a title bar: its pointer works the
    // strip's controls, it never hides, and a press does not move the window.
    if framed(canvas)
        && matches!(
            event,
            WindowEvent::CursorMoved { .. } | WindowEvent::MouseInput { .. }
        )
    {
        return;
    }
    match event {
        WindowEvent::CursorMoved { position, .. } => {
            at.set((position.x, position.y));
            #[cfg(windows)]
            w.set_cursor(edge_cursor(edge_at(w, at.get(), pw)));
            w.set_cursor_visible(true);
            rest_cursor(canvas, pw);
        }
        WindowEvent::MouseInput {
            state: ElementState::Pressed,
            button: MouseButton::Left,
            ..
        } => {
            #[cfg(windows)]
            if let Some(dir) = edge_at(w, at.get(), pw) {
                let _ = w.drag_resize_window(dir);
                return;
            }
            // It opens without focus (decision 5); a press gives it focus, so Esc
            // and the Menu key reach it after one click.
            w.focus_window();
            let _ = w.drag_window();
        }
        WindowEvent::MouseInput {
            state: ElementState::Pressed,
            button: MouseButton::Right,
            ..
        } => {
            w.focus_window();
            let scale = w.scale_factor();
            let (x, y) = at.get();
            open_menu(pw, (x / scale) as f32, (y / scale) as f32);
        }
        WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
            match &event.logical_key {
                Key::Named(NamedKey::Escape) => emit(Event::Close(canvas)),
                Key::Named(NamedKey::ContextMenu) => {
                    let size = pw.window().size().to_logical(pw.window().scale_factor());
                    open_menu(pw, size.width / 2.0, size.height / 2.0);
                }
                _ => {}
            }
        }
        WindowEvent::Resized(size) => {
            // The OS may round a size asked in physical pixels by a pixel or two.
            let mine = asked
                .get()
                .is_some_and(|[w, h]| w.abs_diff(size.width) <= 2 && h.abs_diff(size.height) <= 2);
            asked.set(None);
            if !mine {
                resized_by_hand(canvas);
            }
            // The layer follows the window at once, also when nothing in it draws
            // again. A live resize on Windows runs in the OS's own sizing loop, where
            // posted work (`place_soon`) waits until the mouse is released or the loop
            // happens to run it: the picture then stayed at its old size and place,
            // and a video call sharing the window saw it jump or half black.
            place_now(canvas, pw, *size, w.scale_factor());
        }
        WindowEvent::ScaleFactorChanged { .. } => {
            rescale(canvas);
            place_soon(canvas, pw);
        }
        _ => {}
    }
}

/// Opens the projector's menu after this event: the native menu runs its own loop,
/// which must not start inside the window's event handler. Nor inside a timer: on
/// macOS that loop runs the toolkit's timers again, and timers started while timers
/// run abort the app ("Recursion in timer code"). So it is posted to the event loop.
/// The menu's loop runs inside that entry until the user is done, so it runs under
/// `os_loop`: the stall watch does not count the time in the menu, and still times
/// what that loop runs.
fn open_menu(pw: &ProjectorWindow, x: f32, y: f32) {
    let weak = pw.as_weak();
    let posted = entry::invoke(move || {
        if let Some(pw) = weak.upgrade() {
            rbs_app::ui_thread::os_loop(|| pw.invoke_open_menu(x, y));
        }
    });
    if let Err(e) = posted {
        rbs_core::warn!(
            rbs_core::log::Area::Ui,
            "projector: cannot open the menu: {e}"
        );
    }
}

/// The pointer hides after `delay.projector-cursor` without moving over the picture.
fn rest_cursor(canvas: ProjectorCanvas, pw: &ProjectorWindow) {
    let delay = pw.global::<Tokens>().get_delay_projector_cursor();
    let after = Duration::from_millis(u64::try_from(delay).unwrap_or(0));
    SLOTS.with(|slots| {
        let Ok(slots) = slots.try_borrow() else {
            return;
        };
        let Some(s) = slots.iter().find(|s| s.canvas == canvas) else {
            return;
        };
        let weak = s.window.as_weak();
        entry::start(&s.cursor, slint::TimerMode::SingleShot, after, move || {
            if let Some(w) = weak.upgrade() {
                w.window()
                    .with_winit_window(|w| w.set_cursor_visible(false));
            }
        });
    });
}

/// A resize the user made: Exact pixels becomes Window (decision 8).
fn resized_by_hand(canvas: ProjectorCanvas) {
    let changed = SLOTS.with(|slots| {
        let Ok(mut slots) = slots.try_borrow_mut() else {
            return false;
        };
        let Some(s) = slots.iter_mut().find(|s| s.canvas == canvas) else {
            return false;
        };
        // The OS sizes a new window itself before its own size is applied.
        if s.content.size == ProjectorSize::Window || s.fullscreen.is_some() || s.pending.is_some()
        {
            return false;
        }
        rbs_core::debug!(
            rbs_core::log::Area::Ui,
            "projector: {} resized by hand, now Window size",
            param(canvas)
        );
        s.content = s.content.clone().with_size(ProjectorSize::Window);
        s.exact_k = None;
        true
    });
    if changed {
        emit(Event::Changed(canvas));
    }
}

/// The window moved to a display of another scale: Exact pixels is computed again.
fn rescale(canvas: ProjectorCanvas) {
    // After this event: the window's monitor is the new one then.
    entry::single_shot(Duration::ZERO, move || {
        SLOTS.with(|slots| {
            if let Ok(mut slots) = slots.try_borrow_mut()
                && let Some(s) = slots.iter_mut().find(|s| s.canvas == canvas)
            {
                apply_size(s);
            }
        });
    });
}

/// Which edge of a frameless window (Windows) the pointer is on, within
/// `size.projector.resize-edge`.
#[cfg(windows)]
fn edge_at(
    w: &winit::window::Window,
    at: (f64, f64),
    pw: &ProjectorWindow,
) -> Option<winit::window::ResizeDirection> {
    use winit::window::ResizeDirection as D;
    let edge = f64::from(pw.global::<Tokens>().get_size_projector_resize_edge()) * w.scale_factor();
    let size = w.inner_size();
    let (x, y) = at;
    let left = x < edge;
    let right = x > f64::from(size.width) - edge;
    let top = y < edge;
    let bottom = y > f64::from(size.height) - edge;
    Some(match (left, right, top, bottom) {
        (true, _, true, _) => D::NorthWest,
        (_, true, true, _) => D::NorthEast,
        (true, _, _, true) => D::SouthWest,
        (_, true, _, true) => D::SouthEast,
        (true, ..) => D::West,
        (_, true, ..) => D::East,
        (_, _, true, _) => D::North,
        (_, _, _, true) => D::South,
        _ => return None,
    })
}

/// The pointer over a frameless window's edge (Windows): the resize arrow of that
/// edge, so the user sees where a press resizes it; the plain arrow elsewhere.
#[cfg(windows)]
fn edge_cursor(edge: Option<winit::window::ResizeDirection>) -> winit::window::CursorIcon {
    use winit::window::{CursorIcon as C, ResizeDirection as D};
    match edge {
        None => C::Default,
        Some(D::East | D::West) => C::EwResize,
        Some(D::North | D::South) => C::NsResize,
        Some(D::NorthWest | D::SouthEast) => C::NwseResize,
        Some(D::NorthEast | D::SouthWest) => C::NeswResize,
    }
}

/// Building a native menu must not drop the window out of the compositor: that would
/// be a missing frame in the share (`win::redraw`, ADR-0125 decision 6).
#[cfg(windows)]
fn keep_visible(window: &ProjectorWindow) {
    use raw_window_handle::HasWindowHandle;
    let handle = window.window().window_handle();
    if let Ok(handle) = handle.window_handle() {
        let _ = rbs_app::shell::current().keep_visible(handle);
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
fn connect(_: ProjectorCanvas, _: Which, _: PreviewEndpoint, _: Arc<AtomicU64>) {}

/// Connects a projector to its picture off the UI thread, then makes its layer on the
/// UI thread; frames follow on a thread of their own until the generation changes.
#[cfg(any(target_os = "macos", windows))]
fn connect(
    canvas: ProjectorCanvas,
    which: Which,
    endpoint: PreviewEndpoint,
    generation: Arc<AtomicU64>,
) {
    let at = generation.load(Ordering::Relaxed);
    let spawned = std::thread::Builder::new()
        .name("rbs-projector-connect".into())
        .spawn(move || {
            // A picture whose service waits for its first frame (the guest's Host view
            // waits for the host's first key frame) may not answer in time: it is asked
            // again while it is still the one wanted (device test 2026-12-09, black view).
            for attempt in 1..=CONNECT_TRIES {
                if generation.load(Ordering::Relaxed) != at {
                    return;
                }
                match PreviewSubscriber::connect(&endpoint, CONNECT_TIMEOUT) {
                    Ok(sub) => {
                        rbs_core::info!(
                            rbs_core::log::Area::Ui,
                            "projector: {} {which:?} connected (try {attempt})",
                            param(canvas)
                        );
                        let _ = entry::invoke(move || setup(canvas, which, sub, generation, at));
                        return;
                    }
                    Err(e) => rbs_core::warn!(
                        rbs_core::log::Area::Ui,
                        "projector: {} {which:?} cannot connect (try {attempt}): {e}",
                        param(canvas)
                    ),
                }
                // A refusal can come at once: ask again a little later, not in a spin.
                #[allow(clippy::disallowed_methods)] // Its own connect thread, between tries.
                std::thread::sleep(RETRY_PAUSE);
            }
        });
    if let Err(e) = spawned {
        rbs_core::warn!(rbs_core::log::Area::Ui, "projector: no thread: {e}");
    }
}

#[cfg(any(target_os = "macos", windows))]
fn setup(
    canvas: ProjectorCanvas,
    which: Which,
    mut sub: PreviewSubscriber,
    generation: Arc<AtomicU64>,
    at: u64,
) {
    let current = {
        let generation = Arc::clone(&generation);
        move || generation.load(Ordering::Relaxed) == at
    };
    if !current() {
        return;
    }
    #[cfg(target_os = "macos")]
    let made: Result<rbs_gpu::share::PreviewLayer, rbs_gpu::GpuError> =
        Ok(rbs_gpu::share::PreviewLayer::new(&sub));
    #[cfg(windows)]
    let made = rbs_gpu::share::PreviewLayer::new(&sub);
    let layer = match made {
        Ok(l) => l,
        Err(e) => {
            rbs_core::warn!(
                rbs_core::log::Area::Ui,
                "projector: no layer in this session: {e}"
            );
            return;
        }
    };
    let window = SLOTS.with(|slots| {
        let mut slots = slots.borrow_mut();
        let s = slots.iter_mut().find(|s| s.canvas == canvas)?;
        *s.layer_of(which) = Some(Layer {
            layer,
            attached: false,
            clock: MonotonicClock::new(),
            timer: slint::Timer::default(),
        });
        // The tile sits over the picture: a new picture layer attaches above it, so
        // the tile connects again and attaches after it.
        if which == Which::Picture
            && let Some(endpoint) = s.tile_endpoint.clone()
        {
            s.tile_generation.fetch_add(1, Ordering::Relaxed);
            s.tile = None;
            connect(
                canvas,
                Which::Tile,
                endpoint,
                Arc::clone(&s.tile_generation),
            );
        }
        Some(s.window.as_weak())
    });
    // Placed now, and again on every draw (the window may not draw on its own).
    if let Some(w) = window.and_then(|w| w.upgrade()) {
        rbs_core::debug!(
            rbs_core::log::Area::Ui,
            "projector: {} picture connected",
            param(canvas)
        );
        place_layer(canvas, &w);
        w.window().request_redraw();
    }
    let spawned = std::thread::Builder::new()
        .name("rbs-projector".into())
        .spawn(move || {
            // Latest-only: a slow UI shows the newest frame, never a queue (WP-J).
            let slot = Arc::new(rbs_app::latest::Latest::new());
            while current() {
                match sub.recv(Duration::from_millis(250)) {
                    Ok(Some(frame)) => {
                        let current = current.clone();
                        let shown = entry::invoke_latest(&slot, frame, move |frame| {
                            if current() {
                                show(canvas, which, frame);
                            }
                        });
                        if shown.is_err() {
                            break;
                        }
                    }
                    Ok(None) => {}
                    Err(e) => {
                        if current() {
                            rbs_core::warn!(
                                rbs_core::log::Area::Ui,
                                "projector: {} {which:?} picture ended: {e}",
                                param(canvas)
                            );
                        }
                        break;
                    }
                }
            }
        });
    if let Err(e) = spawned {
        rbs_core::warn!(rbs_core::log::Area::Ui, "projector: no thread: {e}");
    }
}

/// Attaches the layer once the window exists and covers the whole window with it; the
/// layer keeps the canvas's aspect (resize-aspect), the backdrop shows around it.
#[cfg(any(target_os = "macos", windows))]
fn place_layer(canvas: ProjectorCanvas, window: &ProjectorWindow) {
    let w = window.window();
    let size = w.size();
    let size = winit::dpi::PhysicalSize::new(size.width, size.height);
    place_layer_at(canvas, window, size, f64::from(w.scale_factor()));
}

/// [`place_layer`] for a window of `size` physical pixels at `scale`. False only when
/// the projectors are borrowed now (nothing placed; the caller places it later).
#[cfg(any(target_os = "macos", windows))]
fn place_layer_at(
    canvas: ProjectorCanvas,
    window: &ProjectorWindow,
    size: winit::dpi::PhysicalSize<u32>,
    scale: f64,
) -> bool {
    use rbs_gpu::share::LayerRect;
    // Core Animation places in points; DirectComposition in physical pixels.
    #[cfg(target_os = "macos")]
    let (w, h, k) = {
        let l = size.to_logical::<f64>(scale);
        (l.width, l.height, 1.0)
    };
    #[cfg(windows)]
    let (w, h, k) = (f64::from(size.width), f64::from(size.height), scale);
    let t = window.global::<Tokens>();
    // The Host view's picture stops above its control strip.
    let h = if framed(canvas) {
        (h - f64::from(t.get_size_call_strip_h()) * k).max(0.0)
    } else {
        h
    };
    let tile_w = f64::from(t.get_size_call_self_view_w()) * k;
    let inset = f64::from(t.get_space_3()) * k;
    let tile_on = tile_shown(
        window.get_self_view(),
        window.window().is_minimized(),
        w,
        tile_w,
    );
    SLOTS.with(|slots| {
        let Ok(mut slots) = slots.try_borrow_mut() else {
            return false;
        };
        let Some(s) = slots.iter_mut().find(|s| s.canvas == canvas) else {
            return true;
        };
        if let Some(st) = s.layer.as_mut() {
            if !attach(st, window, canvas) {
                return true;
            }
            st.layer.set_rect(LayerRect {
                x: 0.0,
                y: 0.0,
                width: w,
                height: h,
            });
            st.layer.set_hidden(false);
        }
        if let Some(st) = s.tile.as_mut()
            && attach(st, window, canvas)
        {
            let tile_h = tile_w * 9.0 / 16.0;
            st.layer.set_rect(LayerRect {
                x: (w - tile_w - inset).max(0.0),
                y: (h - tile_h - inset).max(0.0),
                width: tile_w,
                height: tile_h,
            });
            st.layer.set_hidden(!tile_on);
        }
        true
    })
}

/// Attaches a layer to the window once; false when it cannot be attached now.
#[cfg(any(target_os = "macos", windows))]
fn attach(st: &mut Layer, window: &ProjectorWindow, canvas: ProjectorCanvas) -> bool {
    use raw_window_handle::HasWindowHandle;
    {
        if !st.attached {
            let handle = window.window().window_handle();
            let Ok(handle) = handle.window_handle() else {
                return false;
            };
            let attach = st.layer.attach(handle);
            if let Err(e) = attach {
                rbs_core::warn!(
                    rbs_core::log::Area::Ui,
                    "projector: cannot attach the layer: {e}"
                );
                return false;
            }
            st.attached = true;
            rbs_core::debug!(
                rbs_core::log::Area::Ui,
                "projector: {} layer attached",
                param(canvas)
            );
        }
        true
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
fn place_layer(_: ProjectorCanvas, _: &ProjectorWindow) {}

#[cfg(any(target_os = "macos", windows))]
fn show(canvas: ProjectorCanvas, which: Which, frame: PreviewFrame) {
    SLOTS.with(|slots| {
        let Ok(mut slots) = slots.try_borrow_mut() else {
            return;
        };
        let Some(s) = slots.iter_mut().find(|s| s.canvas == canvas) else {
            return;
        };
        // The first frame of the picture ends the waiting words (set only on change).
        if which == Which::Picture && s.window.get_waiting() {
            s.window.set_waiting(false);
        }
        if let Some(st) = s.layer_of(which).as_mut() {
            let now = st.clock.now();
            st.layer.show(frame, now);
        }
    });
    retire(canvas, which);
}

/// Releases replaced frames the compositor no longer reads; while frames wait, a
/// one-shot timer comes back at the oldest one's due time (as the Program picture).
#[cfg(any(target_os = "macos", windows))]
fn retire(canvas: ProjectorCanvas, which: Which) {
    SLOTS.with(|slots| {
        let Ok(mut slots) = slots.try_borrow_mut() else {
            return;
        };
        let Some(st) = slots
            .iter_mut()
            .find(|s| s.canvas == canvas)
            .and_then(|s| s.layer_of(which).as_mut())
        else {
            return;
        };
        let now = st.clock.now();
        st.layer.retire(now);
        match st.layer.next_retire() {
            None => st.timer.stop(),
            Some(due) => {
                if !st.timer.running() {
                    let after = due.saturating_since(now).max(Duration::from_millis(1));
                    entry::start(&st.timer, slint::TimerMode::SingleShot, after, move || {
                        retire(canvas, which);
                    });
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::tile_shown;

    #[test]
    fn the_self_view_tile_follows_its_switch_the_minimised_window_and_the_room() {
        assert!(tile_shown(true, false, 960.0, 200.0));
        assert!(!tile_shown(false, false, 960.0, 200.0), "turned off");
        assert!(!tile_shown(true, true, 960.0, 200.0), "minimised");
        assert!(
            !tile_shown(true, false, 300.0, 200.0),
            "no room beside the picture"
        );
    }
}
