//! Browser panels in the window (ADR-0278 decisions 3, 8, 9 and 10): what each
//! `rbs.browser?id=<id>` panel shows, what the host is told of it
//! (`browser_panel.view`), where its page's picture layer goes, and the page's
//! keyboard focus and input.
//!
//! - The host's rows (`Update::BrowserPanels`) name each panel and its page's state;
//!   the address never reaches the window.
//! - The page runs while its panel is open in the shown workspace, at the panel's
//!   size in logical pixels and its window's scale factor. A panel that is the active
//!   tab of the main window or of a floating window, on screen, is shown; the picture
//!   layer goes into that window (ADR-0279).
//! - A click on the page gives it the keyboard; a click elsewhere, F6 or its window
//!   losing focus takes it away. Only the window that holds the page passes its events. While it has the keyboard, keys go to the page and no
//!   shortcut of the window runs. Typed text is never logged.
//!
//! UI thread only. With no browser panel in the workspace nothing here runs (P13): no
//! layer, request or timer, and window events return at once.

use std::cell::{Cell, RefCell};
use std::time::Instant;

use rbs_api::request::{
    BrowserPanelCommand, BrowserPanelState, BrowserPanelStatus, BrowserPanelView,
};
use rbs_browser_ipc::input::{Button, EditCommand, InputEvent};
use rbs_ui::panel::PanelId;
use rbs_ui::workspace::Workspace;
use slint::winit_030::EventResult;
use slint::winit_030::winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use slint::winit_030::winit::keyboard::{Key as WKey, ModifiersState, NamedKey as WNamed};

use crate::ui::BrowserPanels;
use crate::{entry, interact};

/// The panel id's base (`rbs.browser?id=<id>`).
pub(crate) const BASE: &str = "rbs.browser";

/// What a browser panel draws (`BrowserPanels.state`).
pub(crate) mod view_state {
    /// Not a browser panel.
    pub const NONE: i32 = -1;
    /// The page (or nothing yet): the layer draws it.
    pub const PAGE: i32 = 0;
    /// The browser engine is not installed.
    pub const ENGINE: i32 = 1;
    /// Another panel's page holds the slot.
    pub const NO_SLOT: i32 = 2;
    // 3 was "the panel floats" before floating windows drew the page (ADR-0279).
    /// Its definition was removed.
    pub const GONE: i32 = 4;
    /// This system draws no picture layers (Linux).
    pub const PLATFORM: i32 = 5;
}

/// Where pictures can be drawn in a panel (macOS, Windows; ADR-0278 decision 14).
pub(crate) const SUPPORTED: bool = crate::picture_area::LAYERS;

/// The size the host is told while a panel is open but nowhere on screen.
const DEFAULT_SIZE: (u32, u32) = (400, 600);

/// What the host was last told of one open panel.
#[derive(Debug, Clone, PartialEq)]
struct Told {
    id: String,
    shown: bool,
    width: u32,
    height: u32,
    scale: f32,
}

/// The page's keyboard focus and the pointer, as the main window last saw them.
#[derive(Default)]
struct Pointer {
    /// The page has the keyboard.
    focused: bool,
    /// Physical pixels in the window.
    at: (f64, f64),
    modifiers: ModifiersState,
    held: u8,
    last: Option<(MouseButton, Instant, (f64, f64), u8)>,
    /// The pointer was over the page at the last move (a leave is sent once).
    over: bool,
}

/// Where an open browser panel's content is: the window that holds it as its active
/// tab, the area there and whether that window shows anything now.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Place {
    /// The window, by [`window_key`].
    pub window: usize,
    /// The panel's content in that window (logical pixels).
    pub area: [f32; 4],
    /// That window's scale factor.
    pub scale: f32,
    /// That window is not hidden, minimised or covered.
    pub visible: bool,
}

/// Where a browser panel is in a floating window: `content` is its content in the
/// window's dock area when it is that window's active tab, `origin` where the dock area
/// is in the window. Shown while the app is not hidden and the window is visible and
/// not minimised (a floating window covered by other apps still counts as shown).
pub(crate) fn float_place(
    content: Option<[f32; 4]>,
    origin: (f32, f32),
    window: usize,
    scale: f32,
    visible: bool,
) -> Option<Place> {
    let [x, y, w, h] = content?;
    Some(Place {
        window,
        area: [x + origin.0, y + origin.1, w, h],
        scale,
        visible,
    })
}

/// [`float_place`] of panel `id` in floating window `f` (`bar` and `border` as
/// `studio_ui::active_content` takes them); `hidden` while the app is hidden.
pub(crate) fn in_float(
    f: &crate::FloatSlot,
    id: &str,
    bar: f32,
    border: f32,
    hidden: bool,
) -> Option<Place> {
    let window = slint::ComponentHandle::window(&f.window);
    float_place(
        crate::studio_ui::active_content(&f.models.stacks, id, bar, border),
        f.origin,
        window_key(window),
        window.scale_factor(),
        !hidden && window.is_visible() && !window.is_minimized(),
    )
}

/// A window's identity for [`Place::window`]: the address of its `slint::Window`, which
/// the window's own event callbacks are given too. Compared only, never read.
pub(crate) fn window_key(window: &slint::Window) -> usize {
    std::ptr::from_ref(window) as usize
}

/// The shown panel's page: its definition id, its window, the area there (logical
/// pixels) and the window's scale factor.
#[derive(Debug, Clone, PartialEq)]
struct Shown {
    id: String,
    window: usize,
    area: [f32; 4],
    scale: f32,
}

thread_local! {
    /// The host's rows; `None` until the first arrives.
    static ROWS: RefCell<Option<Vec<BrowserPanelStatus>>> = const { RefCell::new(None) };
    /// What each open browser panel draws, by panel id.
    static STATES: RefCell<Vec<(String, i32)>> = const { RefCell::new(Vec::new()) };
    static REV: Cell<i32> = const { Cell::new(0) };
    static TOLD: RefCell<Vec<Told>> = const { RefCell::new(Vec::new()) };
    static SHOWN: RefCell<Option<Shown>> = const { RefCell::new(None) };
    /// The panel whose page picture is connected, by definition id.
    static PICTURE: RefCell<Option<String>> = const { RefCell::new(None) };
    static POINTER: RefCell<Pointer> = RefCell::new(Pointer::default());
    /// The other site each panel's page shows (decision 11), by definition id.
    static SITES: RefCell<Vec<(String, String)>> = const { RefCell::new(Vec::new()) };
    /// What Slint draws over the page now (menus, popups, toasts), window logical
    /// pixels: a click there is the menu's, not the page's.
    static COVERS: RefCell<Vec<[f32; 4]>> = const { RefCell::new(Vec::new()) };
}

/// The definition id of a browser panel's id.
pub(crate) fn definition(panel: &PanelId) -> Option<&str> {
    (panel.base() == BASE).then(|| panel.param("id")).flatten()
}

/// The panel id of definition `id`.
pub(crate) fn panel_id(id: &str) -> Option<PanelId> {
    PanelId::parse(&format!("{BASE}?id={id}")).ok()
}

/// Takes the host's rows; `true` when the panels' names or states changed.
pub(crate) fn set_rows(rows: Vec<BrowserPanelStatus>) -> bool {
    ROWS.with(|r| {
        let mut r = r.borrow_mut();
        let changed = r.as_ref() != Some(&rows);
        *r = Some(rows);
        changed
    })
}

/// The host's rows, as last sent (empty before the first).
pub(crate) fn rows() -> Vec<BrowserPanelStatus> {
    ROWS.with(|r| r.borrow().clone().unwrap_or_default())
}

/// Panel `id`'s row, by definition id.
pub(crate) fn row(id: &str) -> Option<BrowserPanelStatus> {
    ROWS.with(|r| r.borrow().as_ref()?.iter().find(|p| p.id == id).cloned())
}

/// A browser panel's title: its definition's name, then the site its running page
/// shows when that is not the saved address's, and "Not secure" for an `http` one
/// (ADR-0278 decision 11).
pub(crate) fn name(panel: &PanelId) -> Option<String> {
    let id = definition(panel)?;
    let row = row(id)?;
    let site = SITES.with(|s| {
        s.borrow()
            .iter()
            .find(|(d, _)| d == id)
            .map(|(_, s)| s.clone())
    });
    Some(
        match site.filter(|_| row.state == BrowserPanelState::Running) {
            Some(site) => titled(&row.name, &site),
            None => row.name,
        },
    )
}

/// `name` with another `site` (`scheme://host[:port]`) after it.
fn titled(name: &str, site: &str) -> String {
    use rbs_ui::text::{Message, show};
    let (secure, host) = match site.split_once("://") {
        Some(("https", host)) => (true, host),
        Some((_, host)) => (false, host),
        None => (true, site),
    };
    if secure {
        show(&Message::panel_browser_on_site(name, host))
    } else {
        show(&Message::panel_browser_on_insecure_site(name, host))
    }
}

/// Takes the host's word on the other site panel `id`'s page shows; `None` is its
/// saved site again.
pub(crate) fn set_site(id: &str, site: Option<&str>) {
    SITES.with(|s| {
        let mut s = s.borrow_mut();
        s.retain(|(d, _)| d != id);
        if let Some(site) = site {
            s.push((id.to_owned(), site.to_owned()));
        }
    });
}

/// What panel `panel` draws.
fn view_state(panel: &PanelId, rows: Option<&[BrowserPanelStatus]>) -> i32 {
    use view_state as v;
    let Some(id) = definition(panel) else {
        return v::NONE;
    };
    if !SUPPORTED {
        return v::PLATFORM;
    }
    // Before the host's first rows nothing is known yet: no notice flashes.
    let Some(rows) = rows else {
        return v::PAGE;
    };
    let Some(row) = rows.iter().find(|p| p.id == id) else {
        return v::GONE;
    };
    match row.state {
        BrowserPanelState::EngineMissing => v::ENGINE,
        BrowserPanelState::NoSlot => v::NO_SLOT,
        _ => v::PAGE,
    }
}

/// Answers `BrowserPanels.state` in every window that draws panels.
pub(crate) fn install(g: &BrowserPanels<'_>, ctx: &crate::Ctx) {
    g.on_state(|id, _rev| {
        entry::guard_or(
            || view_state::NONE,
            || {
                STATES
                    .with(|s| {
                        s.borrow()
                            .iter()
                            .find(|(p, _)| p == id.as_str())
                            .map(|(_, state)| *state)
                    })
                    .unwrap_or_else(|| match PanelId::parse(id.as_str()) {
                        Ok(p) if definition(&p).is_some() => view_state::PAGE,
                        _ => view_state::NONE,
                    })
            },
        )
    });
    let c = ctx.clone();
    g.on_open_engine(move || {
        entry::guard(|| {
            c.update(|app| {
                app.studio.open_add_on = Some(rbs_app::add_ons::BROWSER_ENGINE.to_owned());
            });
        });
    });
}

/// Brings the host, the picture layer and the panels' notices in line with the
/// workspace: `place` is where a panel is the active tab (the main window or a
/// floating one), `None` when it is a hidden tab or not open. `send` takes the
/// `browser_panel.view` calls. Returns whether a notice changed (the windows'
/// `BrowserPanels.rev` is bumped then).
pub(crate) fn sync(
    ws: &Workspace,
    place: &dyn Fn(&str) -> Option<Place>,
    send: &dyn Fn(rbs_api::Command),
) -> bool {
    let open: Vec<(PanelId, String)> = ws
        .panels()
        .into_iter()
        .filter_map(|p| Some((p.clone(), definition(p)?.to_owned())))
        .collect();
    let told_any = TOLD.with(|t| !t.borrow().is_empty());
    let shown_any = SHOWN.with(|s| s.borrow().is_some());
    let states_any = STATES.with(|s| !s.borrow().is_empty());
    if open.is_empty() && !told_any && !shown_any && !states_any {
        return false;
    }
    let rows = ROWS.with(|r| r.borrow().clone());
    // Notices.
    let states: Vec<(String, i32)> = open
        .iter()
        .map(|(p, _)| {
            let state = view_state(p, rows.as_deref());
            (p.as_str().to_owned(), state)
        })
        .collect();
    let changed = STATES.with(|s| {
        let mut s = s.borrow_mut();
        let changed = *s != states;
        *s = states;
        changed
    });
    if changed {
        REV.set(REV.get().wrapping_add(1));
    }
    // What the host is told: open panels with a definition, on a system with layers.
    let known = |id: &str| rows.as_ref().is_some_and(|r| r.iter().any(|p| p.id == id));
    let mut now: Vec<Told> = Vec::new();
    let mut shown: Option<Shown> = None;
    if SUPPORTED {
        let before = TOLD.with(|t| t.borrow().clone());
        for (panel, id) in &open {
            if !known(id) {
                continue;
            }
            let at = place(panel.as_str()).filter(|p| p.area[2] >= 1.0 && p.area[3] >= 1.0);
            let earlier = before.iter().find(|t| &t.id == id);
            let (width, height) = at.map_or_else(
                || earlier.map_or(DEFAULT_SIZE, |t| (t.width, t.height)),
                |p| logical_size(p.area),
            );
            // A panel nowhere on screen keeps the scale its page has.
            let scale = at.map_or_else(|| earlier.map_or(1.0, |t| t.scale), |p| p.scale);
            let on_screen = at.filter(|p| p.visible);
            if let Some(p) = on_screen {
                shown.get_or_insert(Shown {
                    id: id.clone(),
                    window: p.window,
                    area: p.area,
                    scale: p.scale,
                });
            }
            now.push(Told {
                id: id.clone(),
                shown: on_screen.is_some(),
                width,
                height,
                scale: scale.clamp(1.0, BrowserPanelView::MAX_SCALE),
            });
        }
        for t in &before {
            if !now.iter().any(|n| n.id == t.id) {
                send(view_call(t, false));
            }
        }
        for t in &now {
            if !before.contains(t) {
                send(view_call(t, true));
            }
        }
    }
    TOLD.with(|t| *t.borrow_mut() = now);
    if shown.is_none() {
        unfocus();
    }
    SHOWN.with(|s| *s.borrow_mut() = shown);
    changed
}

/// The size the host is told for a panel's area: whole logical pixels inside the
/// API's bounds.
fn logical_size(area: [f32; 4]) -> (u32, u32) {
    let w = area[2]
        .round()
        .clamp(1.0, BrowserPanelView::MAX_WIDTH as f32) as u32;
    let h = area[3]
        .round()
        .clamp(1.0, BrowserPanelView::MAX_HEIGHT as f32) as u32;
    (w, h)
}

fn view_call(t: &Told, open: bool) -> rbs_api::Command {
    rbs_api::Command::BrowserPanel(BrowserPanelCommand::View(BrowserPanelView {
        id: t.id.clone(),
        open,
        shown: open && t.shown,
        width: t.width,
        height: t.height,
        scale: t.scale,
    }))
}

/// The windows' `BrowserPanels.rev`: bumped when a notice changed.
pub(crate) fn rev() -> i32 {
    REV.get()
}

/// Where the shown page's picture goes: its window (by [`window_key`]) and the area
/// there (logical pixels), when the connected picture is that panel's.
#[allow(dead_code, reason = "used only where picture layers exist")]
pub(crate) fn picture_area() -> Option<(usize, [f32; 4])> {
    let connected = PICTURE.with(|p| p.borrow().clone())?;
    SHOWN.with(|s| {
        s.borrow()
            .as_ref()
            .filter(|s| s.id == connected)
            .map(|s| (s.window, s.area))
    })
}

/// The host's picture of panel `id` (`Update::BrowserPanel`): connects the layer, or
/// drops it for `None`.
pub(crate) fn picture(id: String, endpoint: Option<rbs_gpu::share::PreviewEndpoint>) {
    PICTURE.with(|p| *p.borrow_mut() = endpoint.is_some().then_some(id));
    #[cfg(any(target_os = "macos", windows))]
    crate::preview::connect_browser(endpoint);
}

// ---- Focus and input -------------------------------------------------------------

fn unfocus() {
    POINTER.with(|p| {
        let mut p = p.borrow_mut();
        if p.focused {
            p.focused = false;
            p.held = 0;
            rbs_app::window_events::set_page_keys(false);
        }
    });
}

/// A point of the window (physical pixels) on the shown page: page pixels, or `None`
/// off the page.
/// Takes what Slint draws over the page now (`preview::covers`).
#[allow(dead_code, reason = "the preview layer calls it; Linux has none")]
pub(crate) fn set_covers(covers: impl Iterator<Item = [f32; 4]>) {
    COVERS.with(|c| {
        let mut c = c.borrow_mut();
        c.clear();
        c.extend(covers);
    });
}

/// Whether physical point `at` is under something Slint draws over the page.
fn covered(at: (f64, f64), scale: f32) -> bool {
    let (x, y) = (at.0 / f64::from(scale), at.1 / f64::from(scale));
    COVERS.with(|c| {
        c.borrow().iter().any(|r| {
            let [rx, ry, rw, rh] = r.map(f64::from);
            x >= rx && y >= ry && x < rx + rw && y < ry + rh
        })
    })
}

fn on_page(at: (f64, f64), s: &Shown) -> Option<(i32, i32)> {
    if covered(at, s.scale) {
        return None;
    }
    let scale = f64::from(s.scale);
    let [x, y, w, h] = s.area.map(f64::from);
    let (px, py) = (at.0 - x * scale, at.1 - y * scale);
    let (pw, ph) = (w * scale, h * scale);
    (px >= 0.0 && py >= 0.0 && px < pw && py < ph).then_some((px as i32, py as i32))
}

/// The same point clamped to the page (a drag that left it).
fn clamped(at: (f64, f64), s: &Shown) -> (i32, i32) {
    let scale = f64::from(s.scale);
    let [x, y, w, h] = s.area.map(f64::from);
    let px = (at.0 - x * scale).clamp(0.0, (w * scale - 1.0).max(0.0));
    let py = (at.1 - y * scale).clamp(0.0, (h * scale - 1.0).max(0.0));
    (px as i32, py as i32)
}

/// The edit command of a Ctrl (Cmd on macOS) chord (ADR-0278 decision 10), so copy,
/// paste and undo work in a chat box whatever the keyboard layout.
fn edit_chord(key: &WKey, m: ModifiersState, mac: bool) -> Option<EditCommand> {
    let command = if mac { m.super_key() } else { m.control_key() };
    if !command || m.alt_key() {
        return None;
    }
    let WKey::Character(c) = key else {
        return None;
    };
    Some(match (c.to_lowercase().as_str(), m.shift_key()) {
        ("c", false) => EditCommand::Copy,
        ("x", false) => EditCommand::Cut,
        ("v", false) => EditCommand::Paste,
        ("a", false) => EditCommand::SelectAll,
        ("z", false) => EditCommand::Undo,
        ("z", true) | ("y", false) => EditCommand::Redo,
        _ => return None,
    })
}

type Sink = Box<dyn Fn(String, InputEvent)>;

thread_local! {
    static SINK: RefCell<Option<Sink>> = const { RefCell::new(None) };
}

/// Where input for a page goes (the shell sends it as `browser_panel.input`).
pub(crate) fn set_input(sink: impl Fn(String, InputEvent) + 'static) {
    SINK.with(|s| *s.borrow_mut() = Some(Box::new(sink)));
}

fn send_input(id: &str, event: InputEvent) {
    SINK.with(|s| {
        if let Some(sink) = s.borrow().as_ref() {
            sink(id.to_owned(), event);
        }
    });
}

/// A window's events (the main window's and each floating window's), seen first by
/// the shown page when that window holds it: [`on_event`].
pub(crate) fn watch(
    mut inner: impl FnMut(&slint::Window, &WindowEvent) -> EventResult + 'static,
) -> impl FnMut(&slint::Window, &WindowEvent) -> EventResult + 'static {
    move |window, event| match on_event(window_key(window), event) {
        Some(result) => result,
        None => inner(window, event),
    }
}

/// Takes `event` of window `window` for the shown page when it is the page's; `None`
/// lets the window have it. With no page shown, or the page in another window, it
/// returns at once.
fn on_event(window: usize, event: &WindowEvent) -> Option<EventResult> {
    let s = SHOWN.with(|s| s.borrow().as_ref().filter(|s| s.window == window).cloned())?;
    POINTER.with(|p| {
        let mut p = p.borrow_mut();
        on_page_event(&mut p, &s, event)
    })
}

fn on_page_event(p: &mut Pointer, s: &Shown, event: &WindowEvent) -> Option<EventResult> {
    match event {
        WindowEvent::Focused(false) => {
            if p.focused {
                p.focused = false;
                p.held = 0;
                rbs_app::window_events::set_page_keys(false);
            }
            return None;
        }
        WindowEvent::ModifiersChanged(m) => {
            p.modifiers = m.state();
            return None;
        }
        WindowEvent::CursorMoved { position, .. } => p.at = (position.x, position.y),
        _ => {}
    }
    let modifiers = interact::modifier_bits(p.modifiers, p.held);
    match event {
        WindowEvent::CursorMoved { .. } => {
            let at = on_page(p.at, s);
            if p.focused {
                match at {
                    Some((x, y)) => send_input(&s.id, InputEvent::Move { x, y, modifiers }),
                    // A drag that left the page keeps its buttons on the page.
                    None if p.held != 0 => {
                        let (x, y) = clamped(p.at, s);
                        send_input(&s.id, InputEvent::Move { x, y, modifiers });
                    }
                    None if p.over => send_input(&s.id, InputEvent::Leave { modifiers }),
                    None => {}
                }
            }
            p.over = at.is_some();
            None
        }
        WindowEvent::MouseInput { state, button, .. } => {
            let wire = match button {
                MouseButton::Left => Button::Left,
                MouseButton::Middle => Button::Middle,
                MouseButton::Right => Button::Right,
                _ => return None,
            };
            let down = *state == ElementState::Pressed;
            if down {
                let Some((x, y)) = on_page(p.at, s) else {
                    // A press elsewhere in RBS takes the keyboard back.
                    if p.focused {
                        p.focused = false;
                        p.held = 0;
                        rbs_app::window_events::set_page_keys(false);
                    }
                    return None;
                };
                if !p.focused {
                    p.focused = true;
                    rbs_app::window_events::set_page_keys(true);
                    rbs_core::debug!(rbs_core::log::Area::Browser, "browser panel: focused");
                }
                let clicks = clicks(p, *button);
                p.held |= interact::held_bit(wire);
                send_input(
                    &s.id,
                    InputEvent::Button {
                        x,
                        y,
                        button: wire,
                        down,
                        clicks,
                        modifiers,
                    },
                );
                return Some(EventResult::PreventDefault);
            }
            if !p.focused || p.held & interact::held_bit(wire) == 0 {
                return None;
            }
            p.held &= !interact::held_bit(wire);
            let (x, y) = clamped(p.at, s);
            let clicks = p.last.map_or(1, |(.., n)| n);
            send_input(
                &s.id,
                InputEvent::Button {
                    x,
                    y,
                    button: wire,
                    down,
                    clicks,
                    modifiers,
                },
            );
            Some(EventResult::PreventDefault)
        }
        WindowEvent::MouseWheel { delta, .. } if p.focused => {
            let (x, y) = on_page(p.at, s)?;
            let (dx, dy) = match delta {
                MouseScrollDelta::LineDelta(dx, dy) => (
                    f64::from(*dx) * interact::LINE_PX,
                    f64::from(*dy) * interact::LINE_PX,
                ),
                MouseScrollDelta::PixelDelta(d) => (d.x, d.y),
            };
            send_input(
                &s.id,
                InputEvent::Wheel {
                    x,
                    y,
                    dx: dx.round() as i32,
                    dy: dy.round() as i32,
                    modifiers,
                },
            );
            Some(EventResult::PreventDefault)
        }
        WindowEvent::KeyboardInput { event, .. } if p.focused => {
            let down = event.state == ElementState::Pressed;
            // F6 moves the keyboard back to RBS (ADR-0278 decision 10).
            if event.logical_key == WKey::Named(WNamed::F6) {
                if down {
                    p.focused = false;
                    p.held = 0;
                    rbs_app::window_events::set_page_keys(false);
                }
                return None;
            }
            let mac = std::env::consts::OS == "macos";
            if let Some(command) = edit_chord(&event.logical_key, p.modifiers, mac) {
                if down {
                    send_input(&s.id, InputEvent::Edit(command));
                }
                return Some(EventResult::PreventDefault);
            }
            if let Some(key) = interact::wire_key(&event.logical_key) {
                send_input(
                    &s.id,
                    InputEvent::Key {
                        key,
                        down,
                        modifiers,
                    },
                );
            }
            if down
                && let Some(text) =
                    interact::typed_text(&event.logical_key, event.text.as_deref(), p.modifiers)
            {
                send_input(&s.id, InputEvent::Text(text));
            }
            Some(EventResult::PreventDefault)
        }
        // Committed text of an input method (composition itself is not sent, decision 10).
        WindowEvent::Ime(slint::winit_030::winit::event::Ime::Commit(text)) if p.focused => {
            let text: String = text.chars().filter(|c| !c.is_control()).collect();
            if !text.is_empty() {
                send_input(&s.id, InputEvent::Text(text));
            }
            Some(EventResult::PreventDefault)
        }
        _ => None,
    }
}

/// The click count of a press: 1, 2 or 3 for presses close in time and place.
fn clicks(p: &mut Pointer, button: MouseButton) -> u8 {
    let now = Instant::now();
    let at = p.at;
    let n = match p.last {
        Some((b, t, (lx, ly), n))
            if b == button
                && now.duration_since(t).as_millis() < interact::CLICK_GAP_MS
                && (lx - at.0).abs() <= interact::CLICK_SLOP
                && (ly - at.1).abs() <= interact::CLICK_SLOP =>
        {
            (n % 3) + 1
        }
        _ => 1,
    };
    p.last = Some((button, now, at, n));
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_under_a_menu_is_not_the_page_s() {
        let s = Shown {
            id: "a".into(),
            window: 1,
            area: [10.0, 10.0, 100.0, 100.0],
            scale: 2.0,
        };
        assert_eq!(on_page((40.0, 40.0), &s), Some((20, 20)));
        set_covers([[15.0, 15.0, 30.0, 30.0]].into_iter());
        assert_eq!(on_page((40.0, 40.0), &s), None, "under the menu");
        assert_eq!(on_page((120.0, 120.0), &s), Some((100, 100)));
        set_covers(std::iter::empty());
        assert_eq!(on_page((40.0, 40.0), &s), Some((20, 20)));
    }

    #[test]
    fn another_site_follows_the_name_and_http_says_not_secure() {
        assert_eq!(
            titled("Chat", "https://accounts.example.com"),
            "Chat · accounts.example.com"
        );
        assert_eq!(
            titled("Chat", "http://example.com:8080"),
            "Chat · example.com:8080 · Not secure"
        );
    }

    fn status(id: &str, state: BrowserPanelState) -> BrowserPanelStatus {
        BrowserPanelStatus {
            id: id.into(),
            name: "Chat".into(),
            host: "example.com".into(),
            keep_signed_in: true,
            state,
        }
    }

    #[test]
    fn a_panel_id_names_its_definition() {
        let p = panel_id("abcdefghijkl").unwrap();
        assert_eq!(p.as_str(), "rbs.browser?id=abcdefghijkl");
        assert_eq!(definition(&p), Some("abcdefghijkl"));
        assert_eq!(definition(&PanelId::parse("rbs.mixer").unwrap()), None);
    }

    #[test]
    fn a_panel_says_why_its_page_does_not_show() {
        use view_state as v;
        let p = panel_id("abcdefghijkl").unwrap();
        let mixer = PanelId::parse("rbs.mixer").unwrap();
        assert_eq!(view_state(&mixer, None), v::NONE);
        if !SUPPORTED {
            assert_eq!(view_state(&p, Some(&[])), v::PLATFORM);
            return;
        }
        // Before the host's first rows: no notice.
        assert_eq!(view_state(&p, None), v::PAGE);
        assert_eq!(view_state(&p, Some(&[])), v::GONE);
        let rows = |s| vec![status("abcdefghijkl", s)];
        assert_eq!(
            view_state(&p, Some(&rows(BrowserPanelState::Running))),
            v::PAGE
        );
        assert_eq!(
            view_state(&p, Some(&rows(BrowserPanelState::NoSlot))),
            v::NO_SLOT
        );
        assert_eq!(
            view_state(&p, Some(&rows(BrowserPanelState::EngineMissing))),
            v::ENGINE
        );
        // A floating panel shows its page too (ADR-0279): no notice for where it is.
    }

    #[test]
    fn a_point_maps_onto_the_page_in_physical_pixels() {
        let s = Shown {
            id: "abcdefghijkl".into(),
            window: 1,
            area: [100.0, 50.0, 300.0, 400.0],
            scale: 2.0,
        };
        assert_eq!(on_page((200.0, 100.0), &s), Some((0, 0)));
        assert_eq!(on_page((799.0, 899.0), &s), Some((599, 799)));
        assert_eq!(on_page((800.0, 100.0), &s), None);
        assert_eq!(on_page((199.0, 100.0), &s), None);
        assert_eq!(clamped((2000.0, -5.0), &s), (599, 0));
        assert_eq!(logical_size([0.0, 0.0, 300.4, 9000.0]), (300, 2160));
    }

    #[test]
    fn edit_chords_follow_the_platform_command_key() {
        use slint::winit_030::winit::keyboard::SmolStr;
        let k = |c: &str| WKey::Character(SmolStr::new(c));
        let ctrl = ModifiersState::CONTROL;
        let cmd = ModifiersState::SUPER;
        assert_eq!(edit_chord(&k("c"), ctrl, false), Some(EditCommand::Copy));
        assert_eq!(edit_chord(&k("V"), cmd, true), Some(EditCommand::Paste));
        assert_eq!(edit_chord(&k("c"), ctrl, true), None);
        assert_eq!(
            edit_chord(&k("z"), cmd | ModifiersState::SHIFT, true),
            Some(EditCommand::Redo)
        );
        assert_eq!(
            edit_chord(&k("a"), ctrl, false),
            Some(EditCommand::SelectAll)
        );
        assert_eq!(edit_chord(&k("k"), ctrl, false), None);
        assert_eq!(edit_chord(&k("c"), ctrl | ModifiersState::ALT, false), None);
    }

    #[test]
    fn keys_reach_the_page_only_while_it_has_the_keyboard() {
        let s = Shown {
            id: "abcdefghijkl".into(),
            window: 1,
            area: [0.0, 0.0, 100.0, 100.0],
            scale: 1.0,
        };
        let sent = std::rc::Rc::new(RefCell::new(Vec::new()));
        let log = sent.clone();
        set_input(move |id, e| log.borrow_mut().push((id, e)));
        let mut p = Pointer::default();
        let moved = |x: f64, y: f64| WindowEvent::CursorMoved {
            device_id: slint::winit_030::winit::event::DeviceId::dummy(),
            position: slint::winit_030::winit::dpi::PhysicalPosition::new(x, y),
        };
        let press = |state| WindowEvent::MouseInput {
            device_id: slint::winit_030::winit::event::DeviceId::dummy(),
            state,
            button: MouseButton::Left,
        };
        // Not focused: a move goes to RBS only.
        assert!(on_page_event(&mut p, &s, &moved(10.0, 10.0)).is_none());
        assert!(sent.borrow().is_empty());
        // A press on the page focuses it and reaches it.
        let r = on_page_event(&mut p, &s, &press(ElementState::Pressed));
        assert!(matches!(r, Some(EventResult::PreventDefault)));
        assert!(p.focused);
        on_page_event(&mut p, &s, &press(ElementState::Released));
        assert_eq!(sent.borrow().len(), 2);
        // A press elsewhere takes the keyboard back and sends nothing.
        on_page_event(&mut p, &s, &moved(500.0, 10.0));
        let before = sent.borrow().len();
        assert!(on_page_event(&mut p, &s, &press(ElementState::Pressed)).is_none());
        assert!(!p.focused);
        // The leave went out with the move; the press did not.
        assert_eq!(sent.borrow().len(), before);
        rbs_app::window_events::set_page_keys(false);
    }

    /// A floating panel's page is shown in its own window, at that window's scale
    /// (ADR-0279), and only that window's events reach it.
    #[test]
    fn a_floating_panel_shows_its_page_in_its_own_window() {
        if !SUPPORTED {
            return;
        }
        let p = panel_id("abcdefghijkl").unwrap();
        let ws = Workspace::new("w", rbs_ui::layout::Node::tabs(vec![p.clone()]));
        set_rows(vec![status("abcdefghijkl", BrowserPanelState::Running)]);
        let sent = RefCell::new(Vec::new());
        let float = Place {
            window: 7,
            area: [10.0, 20.0, 300.0, 400.0],
            scale: 1.5,
            visible: true,
        };
        let place = |id: &str| (id == p.as_str()).then_some(float);
        sync(&ws, &place, &|c| sent.borrow_mut().push(c));
        let told = sent.borrow().clone();
        let [rbs_api::Command::BrowserPanel(BrowserPanelCommand::View(v))] = &told[..] else {
            panic!("one view call: {told:?}");
        };
        assert!(v.open && v.shown);
        assert_eq!((v.width, v.height), (300, 400));
        assert!((v.scale - 1.5).abs() < f32::EPSILON);
        assert_eq!(picture_area(), None, "no picture connected yet");
        PICTURE.with(|c| *c.borrow_mut() = Some("abcdefghijkl".into()));
        assert_eq!(picture_area(), Some((7, [10.0, 20.0, 300.0, 400.0])));
        // A press in the main window (another window) is not the page's.
        let press = WindowEvent::MouseInput {
            device_id: slint::winit_030::winit::event::DeviceId::dummy(),
            state: ElementState::Pressed,
            button: MouseButton::Left,
        };
        let moved = WindowEvent::CursorMoved {
            device_id: slint::winit_030::winit::event::DeviceId::dummy(),
            position: slint::winit_030::winit::dpi::PhysicalPosition::new(30.0, 60.0),
        };
        assert!(on_event(1, &moved).is_none());
        assert!(on_event(1, &press).is_none());
        assert!(!POINTER.with(|p| p.borrow().focused));
        // The floating window's press focuses the page.
        assert!(on_event(7, &moved).is_none());
        assert!(matches!(
            on_event(7, &press),
            Some(EventResult::PreventDefault)
        ));
        assert!(POINTER.with(|p| p.borrow().focused));
        // Hidden (the app hidden): told not shown, and the keyboard goes back.
        sent.borrow_mut().clear();
        let hidden = |id: &str| {
            (id == p.as_str()).then_some(Place {
                visible: false,
                ..float
            })
        };
        sync(&ws, &hidden, &|c| sent.borrow_mut().push(c));
        let told = sent.borrow().clone();
        let [rbs_api::Command::BrowserPanel(BrowserPanelCommand::View(v))] = &told[..] else {
            panic!("one view call: {told:?}");
        };
        assert!(v.open && !v.shown);
        assert!(!POINTER.with(|p| p.borrow().focused));
        assert_eq!(picture_area(), None);
    }

    #[test]
    fn a_floating_window_places_its_active_browser_tab_below_its_toolbar() {
        // Not its active tab (or not there): nowhere.
        assert_eq!(float_place(None, (0.0, 40.0), 7, 2.0, true), None);
        let p = float_place(Some([5.0, 6.0, 300.0, 200.0]), (0.0, 40.0), 7, 2.0, true).unwrap();
        assert_eq!(p.window, 7);
        assert_eq!(p.area, [5.0, 46.0, 300.0, 200.0]);
        assert!((p.scale - 2.0).abs() < f32::EPSILON);
        assert!(p.visible);
        // Minimised, not yet shown or the app hidden: placed but not shown.
        let hidden = float_place(Some([5.0, 6.0, 300.0, 200.0]), (0.0, 40.0), 7, 2.0, false);
        assert!(!hidden.unwrap().visible);
    }

    /// A still page sends one frame after a restart at a new size. The window must
    /// attach the new picture's layer as soon as it connects, before that frame
    /// arrives, or the frame lands on a layer without a window and the panel stays
    /// blank until the next redraw (SC-PC, 2026-12-21). The preview layer exists only
    /// on Windows and macOS, so this reads the source the way `window_place` does.
    #[test]
    fn the_browser_panel_picture_is_attached_when_it_connects() {
        let src = include_str!("preview.rs");
        let start = src
            .find("pub fn connect_browser(")
            .expect("connect_browser exists");
        let body = &src[start..];
        let end = body.find("\n}\n").expect("connect_browser ends");
        let body = &body[..end];
        let placed = body
            .find("place_all(app)")
            .expect("connect_browser places the new layer on connect");
        let failed = body
            .find("return;")
            .expect("a failed connect returns first");
        assert!(failed < placed, "only a connected layer is placed");
    }
}
