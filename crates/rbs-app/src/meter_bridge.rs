//! The Mixer's level bars, and a noise gate's bar in Properties, drawn by a native layer
//! (ADR-0035), so a meter update redraws nothing in Slint.
//!
//! There are two bridges ([`Which`]), each over its own viewport in the main window.
//! The Mixer: every level bar (`NativeMeter` in Slint) tells where it is
//! (`Studio.meter-placed`) and the panel tells where its viewport is
//! (`Studio.mixer-placed`). The gate: the `GateBar` of the noise gate whose settings show
//! in Properties tells where its input and gain reduction bars are and where its
//! thresholds sit (`Studio.gate-placed`), and the Properties body tells where its
//! viewport is (`Studio.gate-viewport`). Before every Slint redraw [`place`] puts each
//! bridge over its viewport, gives it the bars, and hides it while Slint draws something
//! over it (a popup, a toast, a menu: ADR-0035 decision 4). While a bridge shows, its
//! Slint flag (`Studio.native-meters`, `Studio.gate-native`) is true and Slint draws only
//! the bars' wells; [`set_view`] then takes each bar's view for the bridge.
//!
//! The master's loudness bar (ADR-0092 decision 7) is one more Mixer bar, key
//! [`LOUDNESS_KEY`], drawn as a fill and the target mark ([`BarKind::Loudness`]). The
//! gate's bars are keys [`GATE_INPUT`] ([`BarKind::Gate`]) and [`GATE_REDUCTION`]
//! ([`BarKind::Fill`]).
//!
//! macOS has the layer `rbs_app::meter_layer::MeterBridgeLayer` (Core Animation), Windows
//! `rbs_gpu::share::SolidLayer` (DirectComposition, on the device the preview layer
//! made). Elsewhere, in a floating window, and while covered, Slint draws the meters as
//! before (decision 6): the gate bar then reads its levels from its own timer.
//! Zero cost when unused (P13): a bridge exists only while its bars show in the main
//! window; it adds no thread and no timer.
//!
//! UI thread only.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use rbs_ui::layout::Rect;
use rbs_ui::meter::{BarKind, MeterView};

use crate::ui::MainWindow;

/// Which bridge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Which {
    /// The Mixer's level bars and the master's loudness bar.
    Mixer,
    /// The bar of the noise gate whose settings show in Properties (spec
    /// `audio-filters.md`, "Noise gate level bar").
    Gate,
}

impl Which {
    const fn index(self) -> usize {
        match self {
            Which::Mixer => 0,
            Which::Gate => 1,
        }
    }
}

/// One bar in window coordinates (logical pixels).
#[derive(Debug, Clone, Copy, PartialEq)]
struct Bar {
    rect: Rect,
    vertical: bool,
    /// What it shows; its mark's thickness is the bridge's ([`State::mark`]).
    kind: BarKind,
}

/// Told when the gate bridge starts or stops drawing a gate bar.
type GateHook = Rc<dyn Fn(bool)>;

#[derive(Default)]
struct State {
    /// The bars show in the main window and the platform has a layer.
    wanted: bool,
    /// The shown bars by key (Mixer: source id, -1 for the master; gate: [`GATE_INPUT`],
    /// [`GATE_REDUCTION`]).
    bars: BTreeMap<i32, Bar>,
    /// The viewport in the window (the Mixer panel, the Properties body).
    viewport: Option<Rect>,
    /// The bars' keys in the bridge's order (ascending), and their views.
    keys: Vec<i32>,
    views: Vec<MeterView>,
    /// The bars or the viewport changed since the bridge last got them.
    dirty: bool,
    /// What the bridge's Slint flag says: the bridge draws the moving parts.
    native: bool,
    /// Where the check for bars that went away stands (see [`relayout`]).
    sweep: Sweep,
    /// The bars that told where they are since the check asked them.
    seen: Vec<i32>,
    /// The thickness of the bars' marks (logical pixels): the loudness target
    /// (`size.meter.target`) on the Mixer, the threshold lines (`size.meter.peak`) on
    /// the gate.
    #[cfg_attr(not(any(target_os = "macos", windows)), allow(dead_code))]
    mark: f32,
    /// The gate filter whose bar shows (gate bridge only).
    filter: i32,
    /// Told when the gate bridge starts or stops drawing (gate bridge only).
    hook: Option<GateHook>,
    /// The main window's size (physical pixels) at the last redraw the bridge saw, or
    /// `None` since it became wanted. Slint does not tell a bar or a viewport that an
    /// ancestor moved it (`changed absolute-position` does not fire then), so a new
    /// window size, a restore or a new show asks every bar and viewport again
    /// ([`State::window_drawn`]).
    size: Option<(u32, u32)>,
    #[cfg(any(target_os = "macos", windows))]
    layer: Option<imp::Layer>,
}

/// The check for bars that went away. Slint tells nothing when it drops a bar (a group
/// folds, a source goes away, a section closes), and a bar about to be dropped can still
/// answer: Slint drops it only when it next lays the window out. So the check asks every
/// bar to tell again after that, and keeps only the bars that did.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Sweep {
    #[default]
    Idle,
    /// Bars may have been made or dropped: ask them after the next redraw.
    Pending,
    /// The bars were asked; `asked` once they have been (the answers come before the
    /// next redraw).
    Asking { asked: bool },
}

thread_local! {
    static STATE: [RefCell<State>; 2] = [RefCell::new(State::default()), RefCell::new(State::default())];
}

/// Runs `f` on `which`'s state.
fn state<R>(which: Which, f: impl FnOnce(&RefCell<State>) -> R) -> R {
    STATE.with(|s| f(&s[which.index()]))
}

/// The key of the master's loudness bar: the master is -1, sources are 0 and up.
pub const LOUDNESS_KEY: i32 = -2;
/// The key of the gate's input bar on the gate bridge.
pub const GATE_INPUT: i32 = 0;
/// The key of the gate's gain reduction bar on the gate bridge.
pub const GATE_REDUCTION: i32 = 1;

/// `kind` with the bridge's mark thickness `mark`.
#[cfg_attr(not(any(target_os = "macos", windows)), allow(dead_code))]
fn with_mark(kind: BarKind, mark: f32) -> BarKind {
    match kind {
        BarKind::Loudness { .. } => BarKind::Loudness { mark },
        BarKind::Gate { close, open, .. } => BarKind::Gate { close, open, mark },
        other => other,
    }
}

/// The main window's Mixer and Properties tell the meter layers where their bars are.
pub fn install(main: &MainWindow) {
    use crate::entry;
    let g = slint::ComponentHandle::global::<crate::ui::Mixer>(main);
    let sources = slint::ComponentHandle::global::<crate::ui::Sources>(main);
    g.on_meter_placed(|key, x, y, w, h, vertical, shown| {
        entry::guard(|| placed(key, Rect { x, y, w, h }, vertical, shown));
    });
    g.on_mixer_placed(|x, y, w, h| entry::guard(|| viewport(Which::Mixer, Rect { x, y, w, h })));
    sources.on_gate_placed(
        |filter, ix, iy, iw, ih, rx, ry, rw, rh, close, open, shown| {
            entry::guard(|| {
                let input = Rect {
                    x: ix,
                    y: iy,
                    w: iw,
                    h: ih,
                };
                let reduction = Rect {
                    x: rx,
                    y: ry,
                    w: rw,
                    h: rh,
                };
                gate_placed(filter, input, reduction, close, open, shown);
            });
        },
    );
    sources
        .on_gate_viewport(|x, y, w, h| entry::guard(|| viewport(Which::Gate, Rect { x, y, w, h })));
    for which in [Which::Mixer, Which::Gate] {
        let weak = slint::ComponentHandle::as_weak(main);
        let relayout_one = move || {
            entry::guard(|| {
                if let Some(w) = weak.upgrade() {
                    relayout(&w, which);
                }
            });
        };
        match which {
            Which::Mixer => g.on_meters_relayout(relayout_one),
            Which::Gate => sources.on_gate_relayout(relayout_one),
        }
    }
}

/// Whether this platform has a meter layer.
const PLATFORM: bool = cfg!(any(target_os = "macos", windows));

/// A bar in the main window's Mixer was placed (or moved). `shown: false` (a zero-wide
/// cell) or an empty size takes it out.
pub fn placed(key: i32, rect: Rect, vertical: bool, shown: bool) {
    let kind = if key == LOUDNESS_KEY {
        BarKind::Loudness { mark: 0.0 }
    } else {
        BarKind::Level
    };
    place_bar(Which::Mixer, key, rect, vertical, kind, shown);
}

/// The gate bar of filter `filter` in the main window's Properties was placed (or moved,
/// or its thresholds changed): its input bar, its gain reduction bar, and the close and
/// open thresholds as positions on the input bar. `shown: false` (an ancestor hides the
/// bar, such as a closed section) takes both bars out: a hidden Slint parent does not hide
/// the native layer.
pub fn gate_placed(filter: i32, input: Rect, reduction: Rect, close: f32, open: f32, shown: bool) {
    with(Which::Gate, move |st| {
        if st.filter != filter {
            st.filter = filter;
            st.dirty = true;
        }
    });
    let gate = BarKind::Gate {
        close,
        open,
        mark: 0.0,
    };
    place_bar(Which::Gate, GATE_INPUT, input, false, gate, shown);
    let fill = BarKind::Fill { zone: 1 };
    place_bar(Which::Gate, GATE_REDUCTION, reduction, false, fill, shown);
}

fn place_bar(which: Which, key: i32, rect: Rect, vertical: bool, kind: BarKind, shown: bool) {
    with(which, move |st| {
        let usable = shown && rect.w > 0.0 && rect.h > 0.0;
        let bar = Bar {
            rect,
            vertical,
            kind,
        };
        let changed = if usable {
            if matches!(st.sweep, Sweep::Asking { .. }) && !st.seen.contains(&key) {
                st.seen.push(key);
            }
            st.bars.insert(key, bar) != Some(bar)
        } else {
            st.bars.remove(&key).is_some()
        };
        st.dirty |= changed;
        if changed {
            st.apply();
        }
    });
}

/// The main window's Mixer panel (or the Properties body, for the gate) was placed.
pub fn viewport(which: Which, rect: Rect) {
    with(which, move |st| {
        if st.viewport != Some(rect) {
            st.viewport = Some(rect);
            st.dirty = true;
            st.apply();
        }
    });
}

/// `which`'s bars may have been made or dropped (Mixer: a group folded or opened, the
/// arrangement or the sources changed; gate: another source, tab, filter or a section
/// opened or closed). Bars that are made tell where they are; a dropped bar tells
/// nothing, so after the next redraw, when Slint has dropped it, every bar is asked again
/// and the bridge keeps only the bars that answer ([`Sweep`]).
pub fn relayout(window: &MainWindow, which: Which) {
    let wanted = state(which, |s| {
        let Ok(mut st) = s.try_borrow_mut() else {
            return false;
        };
        if st.wanted {
            st.sweep = Sweep::Pending;
        }
        st.wanted
    });
    if wanted {
        slint::ComponentHandle::window(window).request_redraw();
    }
}

/// After every redraw of the main window: a pending check asks the bars to tell where
/// they are. Slint has made and dropped the bars by now.
#[cfg_attr(not(any(target_os = "macos", windows)), allow(dead_code))]
pub fn rendered(window: &MainWindow) {
    for which in [Which::Mixer, Which::Gate] {
        rendered_one(window, which);
    }
}

fn rendered_one(window: &MainWindow, which: Which) {
    let size = slint::ComponentHandle::window(window).size();
    let ask = state(which, |s| {
        let Ok(mut st) = s.try_borrow_mut() else {
            return false;
        };
        st.window_drawn((size.width, size.height));
        if st.sweep != Sweep::Pending {
            return false;
        }
        st.sweep = Sweep::Asking { asked: false };
        st.seen.clear();
        true
    });
    if !ask {
        return;
    }
    // Not from inside the rendering notifier: the bars answer from Slint's change
    // handlers, which run right after this timer and before the next redraw.
    let weak = slint::ComponentHandle::as_weak(window);
    let timer = slint::Timer::default();
    crate::entry::start(
        &timer,
        slint::TimerMode::SingleShot,
        std::time::Duration::ZERO,
        move || {
            let Some(w) = weak.upgrade() else { return };
            state(which, |s| {
                if let Ok(mut st) = s.try_borrow_mut()
                    && st.sweep == (Sweep::Asking { asked: false })
                {
                    st.sweep = Sweep::Asking { asked: true };
                }
            });
            match which {
                Which::Mixer => {
                    let g = slint::ComponentHandle::global::<crate::ui::Mixer>(&w);
                    g.set_meter_epoch(g.get_meter_epoch().wrapping_add(1));
                }
                Which::Gate => {
                    let g = slint::ComponentHandle::global::<crate::ui::Sources>(&w);
                    g.set_gate_epoch(g.get_gate_epoch().wrapping_add(1));
                }
            }
            // The redraw that ends the check.
            slint::ComponentHandle::window(&w).request_redraw();
        },
    );
    std::mem::forget(timer);
}

/// The Mixer's strips changed (one came, went or started running): after the next
/// redraw every bar tells where it is again. A bar made inside a strip that the layout
/// moves later reports its first place too early, and Slint's `changed
/// absolute-position` does not fire for an ancestor's move (device test 12-09: a
/// guest strip's bar stayed empty while its clip mark lit).
pub fn strips_changed() {
    state(Which::Mixer, |s| {
        if let Ok(mut st) = s.try_borrow_mut() {
            st.strips_changed();
        }
    });
}

/// Whether `which`'s bars show in the main window. When they stop showing the bridge
/// goes away and Slint draws the meters again.
pub fn set_wanted(window: &MainWindow, which: Which, wanted: bool) {
    let wanted = wanted && PLATFORM;
    let unset = state(which, |s| {
        let Ok(mut st) = s.try_borrow_mut() else {
            return None;
        };
        if st.wanted == wanted {
            return None;
        }
        st.wanted = wanted;
        if !wanted {
            st.bars.clear();
            st.sweep = Sweep::Idle;
            st.seen.clear();
            st.viewport = None;
            st.size = None;
            st.keys.clear();
            st.views.clear();
            #[cfg(any(target_os = "macos", windows))]
            {
                st.layer = None;
            }
        }
        st.dirty = true;
        (!wanted && std::mem::take(&mut st.native)).then(|| st.hook.clone())
    });
    if let Some(hook) = unset {
        set_flag(window, which, false);
        if let Some(hook) = hook {
            hook(false);
        }
    }
}

/// Sets `which`'s Slint flag: the bridge draws the moving parts.
fn set_flag(window: &MainWindow, which: Which, native: bool) {
    match which {
        Which::Mixer => {
            slint::ComponentHandle::global::<crate::ui::Mixer>(window).set_native_meters(native);
        }
        Which::Gate => {
            slint::ComponentHandle::global::<crate::ui::Sources>(window).set_gate_native(native);
        }
    }
}

/// `hook` is told whenever the gate bridge starts (true) or stops (false) drawing a gate
/// bar, after its Slint flag changed: the window then reads the gate's levels for the
/// bridge, or the bar's own timer reads them for Slint.
pub fn set_gate_hook(hook: impl Fn(bool) + 'static) {
    state(Which::Gate, |s| {
        if let Ok(mut st) = s.try_borrow_mut() {
            st.hook = Some(Rc::new(hook));
        }
    });
}

/// The gate filter whose bar the gate bridge draws now, if any.
pub fn gate_filter() -> Option<i32> {
    state(Which::Gate, |s| {
        let st = s.try_borrow().ok()?;
        (st.native && !st.bars.is_empty()).then_some(st.filter)
    })
}

/// Takes `view` for Mixer meter `key` when the bridge draws it, and says so; then the
/// row keeps its zones and peak as they are (Slint does not draw them). Call [`flush`]
/// after the last meter of a tick.
pub fn set_view(key: i32, view: &MeterView) -> bool {
    take_view(Which::Mixer, key, view)
}

fn take_view(which: Which, key: i32, view: &MeterView) -> bool {
    state(which, |s| {
        let Ok(mut st) = s.try_borrow_mut() else {
            return false;
        };
        if !st.native {
            return false;
        }
        let Ok(i) = st.keys.binary_search(&key) else {
            // A bar that has not told where it is yet: Slint does not draw it either
            // while native, so it waits for its place.
            return true;
        };
        // The clip box is Slint's (it changes rarely); the layer has no clip rectangle.
        st.views[i] = MeterView {
            clipped: false,
            ..*view
        };
        true
    })
}

/// Shows the Mixer views [`set_view`] took, in one transaction.
pub fn flush() {
    show(Which::Mixer);
}

/// Shows the gate's levels (bar positions, see `FilterUi::levels`) on the gate bridge,
/// in one transaction; false when the bridge does not draw them.
pub fn gate_show(input: f32, reduction: f32) -> bool {
    let view = |level: f32| MeterView {
        level,
        peak: 0.0,
        clipped: false,
    };
    let shown = take_view(Which::Gate, GATE_INPUT, &view(input));
    take_view(Which::Gate, GATE_REDUCTION, &view(reduction));
    if shown {
        show(Which::Gate);
    }
    shown
}

fn show(which: Which) {
    #[cfg(any(target_os = "macos", windows))]
    state(which, |s| {
        if let Ok(mut st) = s.try_borrow_mut() {
            let st = &mut *st;
            if st.native
                && let Some(layer) = st.layer.as_mut()
            {
                layer.bridge.show(&st.views);
            }
        }
    });
    #[cfg(not(any(target_os = "macos", windows)))]
    let _ = which;
}

/// Before every redraw of the main window: places the bridges and decides whether they
/// or Slint draw the meters.
#[cfg_attr(not(any(target_os = "macos", windows)), allow(dead_code))]
pub fn place(window: &MainWindow) {
    for which in [Which::Mixer, Which::Gate] {
        place_one(window, which);
    }
}

#[cfg_attr(not(any(target_os = "macos", windows)), allow(unused_variables))]
fn place_one(window: &MainWindow, which: Which) {
    #[cfg(any(target_os = "macos", windows))]
    {
        let changed = state(which, |s| {
            let Ok(mut st) = s.try_borrow_mut() else {
                return None;
            };
            let st = &mut *st;
            st.end_sweep();
            let was = st.native;
            // The gate bridge draws only while a gate bar shows; with none the window
            // reads no levels for it.
            let has_bars = which == Which::Mixer || !st.bars.is_empty();
            let mark = match which {
                Which::Mixer => tokens(window).get_size_meter_target(),
                Which::Gate => tokens(window).get_size_meter_peak(),
            };
            if st.mark != mark {
                st.mark = mark;
                st.dirty = true;
            }
            if !has_bars {
                // A layer that drew a gate bar must not keep it: the visuals stay on
                // screen until the layer is told (another source was selected while
                // Properties stayed open).
                st.leave_layer();
            }
            st.native = st.wanted && has_bars && imp::place(st, window);
            (st.native != was).then(|| (st.native, st.hook.clone()))
        });
        if let Some((native, hook)) = changed {
            // Not from inside the rendering notifier: the change redraws the window.
            let weak = slint::ComponentHandle::as_weak(window);
            let timer = slint::Timer::default();
            crate::entry::start(
                &timer,
                slint::TimerMode::SingleShot,
                std::time::Duration::ZERO,
                move || {
                    if let Some(w) = weak.upgrade() {
                        set_flag(&w, which, native);
                    }
                    if let Some(hook) = &hook {
                        hook(native);
                    }
                },
            );
            std::mem::forget(timer);
        }
    }
}

#[cfg(any(target_os = "macos", windows))]
fn tokens(window: &MainWindow) -> crate::ui::Tokens<'_> {
    slint::ComponentHandle::global::<crate::ui::Tokens>(window)
}

fn with(which: Which, f: impl FnOnce(&mut State) + Send + 'static) {
    let later = state(which, |s| match s.try_borrow_mut() {
        Ok(mut st) => {
            if st.wanted {
                f(&mut st);
            }
            None
        }
        Err(_) => Some(f),
    });
    // Told while the state was in use (a bar made during a meter tick): next turn.
    if let Some(f) = later {
        let _ = crate::entry::invoke(move || {
            state(which, |s| {
                if let Ok(mut st) = s.try_borrow_mut()
                    && st.wanted
                {
                    f(&mut st);
                }
            });
        });
    }
}

impl State {
    /// The main window was drawn at `size`: the first redraw since the bridge became
    /// wanted, or one at another size, asks every bar and the viewport where they are
    /// now. Both bridges use this one path, so neither keeps a place Slint moved
    /// without telling (a resize, a restore, a panel that moved).
    fn window_drawn(&mut self, size: (u32, u32)) {
        if !self.wanted || self.size == Some(size) {
            return;
        }
        self.size = Some(size);
        if self.sweep == Sweep::Idle {
            self.sweep = Sweep::Pending;
        }
    }

    /// The strips changed: the next redraw asks every bar (see [`strips_changed`]).
    fn strips_changed(&mut self) {
        if self.wanted && self.sweep == Sweep::Idle {
            self.sweep = Sweep::Pending;
        }
    }

    /// Ends an asked check: the bars that did not answer went away.
    #[cfg_attr(not(any(target_os = "macos", windows)), allow(dead_code))]
    fn end_sweep(&mut self) {
        if self.sweep != (Sweep::Asking { asked: true }) {
            return;
        }
        self.sweep = Sweep::Idle;
        let before = self.bars.len();
        let seen = &self.seen;
        self.bars.retain(|k, _| seen.contains(k));
        self.seen.clear();
        if self.bars.len() != before {
            self.dirty = true;
        }
    }

    /// The bars relative to the viewport, in key order, and the keys and views to match.
    /// The views of bars that stay keep their last value.
    #[cfg_attr(not(any(target_os = "macos", windows)), allow(dead_code))]
    fn sync_keys(&mut self) {
        if self.keys.iter().copied().eq(self.bars.keys().copied()) {
            return;
        }
        let old_keys = std::mem::take(&mut self.keys);
        let old_views = std::mem::take(&mut self.views);
        for &k in self.bars.keys() {
            self.keys.push(k);
            let v = old_keys
                .binary_search(&k)
                .ok()
                .and_then(|i| old_views.get(i).copied())
                .unwrap_or(MeterView::SILENT);
            self.views.push(v);
        }
    }

    /// No bar is left: takes the bars off the layer and hides it, so nothing stays drawn
    /// over whatever Slint shows there now. Does nothing while there is no layer.
    fn leave_layer(&mut self) {
        #[cfg(any(target_os = "macos", windows))]
        if self.layer.is_some() {
            if self.dirty {
                self.apply();
            }
            imp::hide(self);
        }
    }

    /// Gives a changed layout to the bridge at once (it redraws without Slint).
    fn apply(&mut self) {
        #[cfg(any(target_os = "macos", windows))]
        if self.dirty && self.layer.is_some() {
            imp::apply(self);
        }
    }
}

#[cfg(target_os = "macos")]
use mac as imp;
#[cfg(windows)]
use win as imp;

#[cfg(target_os = "macos")]
mod mac {
    use raw_window_handle::HasWindowHandle;
    use rbs_app::meter_layer::{MeterBridgeLayer, MeterColors, MeterGeometry};
    use rbs_ui::layout::Rect;
    use rbs_ui::meter::Orientation;
    use slint::ComponentHandle;

    use super::{State, overlaps};
    use crate::ui::{MainWindow, Theme, Tokens};

    pub(super) struct Layer {
        pub(super) bridge: MeterBridgeLayer,
        attached: bool,
        colors: MeterColors,
        geometry: Vec<MeterGeometry>,
        covers: Vec<Rect>,
    }

    fn colors(window: &MainWindow) -> MeterColors {
        let theme = window.global::<Theme>();
        let c = |c: slint::Color| {
            let c = c.to_argb_u8();
            rbs_ui::tokens::Color {
                r: c.red,
                g: c.green,
                b: c.blue,
                a: c.alpha,
            }
        };
        MeterColors {
            low: c(theme.get_meter_low()),
            mid: c(theme.get_meter_mid()),
            high: c(theme.get_meter_high()),
            clip: c(theme.get_meter_clip()),
            loudness_fill: c(theme.get_loudness_fill()),
            loudness_target: c(theme.get_loudness_target()),
            gate_close: c(theme.get_text_secondary()),
            gate_open: c(theme.get_accent()),
        }
    }

    /// Places the bridge; true when it shows (attached, over a viewport, not covered).
    pub(super) fn place(st: &mut State, window: &MainWindow) -> bool {
        let Some(viewport) = st.viewport.filter(|v| v.w > 0.0 && v.h > 0.0) else {
            if let Some(l) = st.layer.as_ref() {
                l.bridge.set_hidden(true);
            }
            return false;
        };
        let colors = colors(window);
        let layer = st.layer.get_or_insert_with(|| Layer {
            bridge: MeterBridgeLayer::new(&colors),
            attached: false,
            colors,
            geometry: Vec::new(),
            covers: Vec::new(),
        });
        if !layer.attached {
            let window_handle = window.window().window_handle();
            let Ok(handle) = window_handle.window_handle() else {
                return false;
            };
            if let Err(e) = layer.bridge.attach(handle) {
                rbs_core::warn!(
                    rbs_core::log::Area::Ui,
                    "meters: cannot attach the layer: {e}"
                );
                return false;
            }
            layer.attached = true;
            st.dirty = true;
        }
        if layer.colors != colors {
            layer.colors = colors;
            layer.bridge.set_colors(&colors);
        }
        // The well's rounded ends (`radius.sm`, as `NativeMeter` in Slint); does nothing
        // when unchanged.
        layer
            .bridge
            .set_corner_radius(window.global::<Tokens>().get_radius_sm());
        crate::preview::covers(window, &mut layer.covers);
        let covered = layer.covers.iter().any(|c| overlaps(*c, viewport));
        layer.bridge.set_hidden(covered);
        if covered {
            return false;
        }
        if st.dirty {
            apply(st);
        }
        true
    }

    /// Hides the layer: no bar shows.
    pub(super) fn hide(st: &mut State) {
        if let Some(l) = st.layer.as_ref() {
            l.bridge.set_hidden(true);
        }
    }

    /// Gives the viewport and the bars to the bridge.
    pub(super) fn apply(st: &mut State) {
        st.sync_keys();
        let Some(viewport) = st.viewport else { return };
        let Some(layer) = st.layer.as_mut() else {
            return;
        };
        st.dirty = false;
        let mark = st.mark;
        layer.bridge.set_rect(viewport);
        layer.geometry.clear();
        layer
            .geometry
            .extend(st.bars.values().map(|b| MeterGeometry {
                bar: Rect {
                    x: b.rect.x - viewport.x,
                    y: b.rect.y - viewport.y,
                    w: b.rect.w,
                    h: b.rect.h,
                },
                // The clip box stays Slint's.
                clip: Rect {
                    x: 0.0,
                    y: 0.0,
                    w: 0.0,
                    h: 0.0,
                },
                orientation: if b.vertical {
                    Orientation::Vertical
                } else {
                    Orientation::Horizontal
                },
                kind: super::with_mark(b.kind, mark),
            }));
        layer.bridge.set_meters(&layer.geometry);
        layer.bridge.show(&st.views);
    }
}

/// Whether `a` (not empty) overlaps `b`.
#[cfg(any(target_os = "macos", windows))]
fn overlaps(a: Rect, b: Rect) -> bool {
    a.w > 0.0
        && a.h > 0.0
        && a.x < b.x + b.w
        && b.x < a.x + a.w
        && a.y < b.y + b.h
        && b.y < a.y + a.h
}

/// Windows: the moving parts as DirectComposition visuals in the window's one topmost
/// target, on the composition device the preview layer made (ADR-0036); while there is
/// none, Slint draws.
#[cfg(windows)]
mod win {

    use raw_window_handle::HasWindowHandle;
    use rbs_gpu::share::{LayerRect, Solid, SolidGroup, SolidLayer};
    use rbs_ui::layout::Rect;
    use rbs_ui::meter::{BarKind, MeterView, Orientation};
    use slint::ComponentHandle;

    use super::{State, overlaps};
    use crate::ui::{MainWindow, Theme, Tokens};

    /// The bar colours: `color.meter.low`, `.mid`, `.high`, then `color.loudness.fill`
    /// and `color.loudness.target`, then the gate bar's threshold lines
    /// (`color.text.secondary`, `color.accent`).
    type Colors = [[u8; 4]; 7];

    /// One bar: where it is relative to the viewport (logical pixels), which way it grows
    /// and what it shows now.
    struct Meter {
        bar: Rect,
        orientation: Orientation,
        kind: BarKind,
        shown: Option<MeterView>,
    }

    /// The bars on a [`SolidLayer`], one clipped group each: the three zones and the
    /// peak line.
    pub(super) struct Bridge {
        solids: SolidLayer,
        meters: Vec<Meter>,
        /// The bar colours ([`Colors`]).
        zones: Colors,
        /// Window scale factor: logical to physical pixels.
        scale: f32,
        /// The bar's rounded ends (`radius.sm`, logical pixels).
        radius: f32,
        groups: Vec<SolidGroup>,
        scratch: Vec<Solid>,
    }

    impl Bridge {
        /// Shows one update: `views[i]` on bar `i`, in one commit; bars whose view did
        /// not change cost nothing. No heap allocation once the visuals exist.
        pub(super) fn show(&mut self, views: &[MeterView]) {
            let mut changed = false;
            for (i, (m, v)) in self.meters.iter_mut().zip(views).enumerate() {
                if m.shown == Some(*v) {
                    continue;
                }
                m.shown = Some(*v);
                changed = true;
                draw(
                    &mut self.solids,
                    &mut self.scratch,
                    i,
                    m,
                    *v,
                    self.zones,
                    self.scale,
                );
            }
            if changed {
                self.solids.commit();
            }
        }

        /// Draws every bar again (geometry, scale or colour change).
        fn redraw(&mut self) {
            for (i, m) in self.meters.iter().enumerate() {
                if let Some(v) = m.shown {
                    draw(
                        &mut self.solids,
                        &mut self.scratch,
                        i,
                        m,
                        v,
                        self.zones,
                        self.scale,
                    );
                }
            }
        }
    }

    fn physical(r: Rect, scale: f32) -> LayerRect {
        LayerRect {
            x: f64::from(r.x * scale),
            y: f64::from(r.y * scale),
            width: f64::from(r.w * scale),
            height: f64::from(r.h * scale),
        }
    }

    fn draw(
        solids: &mut SolidLayer,
        scratch: &mut Vec<Solid>,
        i: usize,
        m: &Meter,
        v: MeterView,
        colors: Colors,
        scale: f32,
    ) {
        let f = m.kind.frames(&v, m.bar, m.orientation);
        let [low, mid, high, fill, target, close, open] = colors;
        let (zones, peak) = match m.kind {
            BarKind::Level => ([low, mid, high], [low, mid, high][f.peak_zone.min(2)]),
            BarKind::Loudness { .. } => ([fill, fill, fill], target),
            // The fill, then the threshold lines over it; no peak line.
            BarKind::Gate { .. } => ([low, close, open], low),
            BarKind::Fill { zone } => {
                let c = [low, mid, high][usize::from(zone).min(2)];
                ([c, c, c], c)
            }
        };
        scratch.clear();
        for (r, rgba) in f.zones.iter().zip(zones) {
            scratch.push(Solid {
                rect: physical(*r, scale),
                rgba,
            });
        }
        if let Some(p) = f.peak {
            scratch.push(Solid {
                rect: physical(p, scale),
                rgba: peak,
            });
        }
        solids.set_solids(i, scratch);
    }

    pub(super) struct Layer {
        pub(super) bridge: Bridge,
        attached: bool,
        covers: Vec<Rect>,
    }

    fn zone_colors(window: &MainWindow) -> Colors {
        let theme = window.global::<Theme>();
        let c = |c: slint::Color| {
            let c = c.to_argb_u8();
            [c.red, c.green, c.blue, c.alpha]
        };
        [
            c(theme.get_meter_low()),
            c(theme.get_meter_mid()),
            c(theme.get_meter_high()),
            c(theme.get_loudness_fill()),
            c(theme.get_loudness_target()),
            c(theme.get_text_secondary()),
            c(theme.get_accent()),
        ]
    }

    /// Places the bridge; true when it shows (attached, over a viewport, not covered).
    pub(super) fn place(st: &mut State, window: &MainWindow) -> bool {
        if st.layer.as_ref().is_some_and(|l| l.bridge.solids.lost()) {
            // The device went away: Slint draws until the preview makes a new one.
            st.layer = None;
        }
        let Some(viewport) = st.viewport.filter(|v| v.w > 0.0 && v.h > 0.0) else {
            if let Some(l) = st.layer.as_ref() {
                l.bridge.solids.set_hidden(true);
            }
            return false;
        };
        if st.layer.is_none() {
            // No composition device yet (the preview makes it): Slint draws for now.
            let Ok(solids) = SolidLayer::new() else {
                return false;
            };
            st.layer = Some(Layer {
                bridge: Bridge {
                    solids,
                    meters: Vec::new(),
                    zones: zone_colors(window),
                    scale: 1.0,
                    radius: 0.0,
                    groups: Vec::new(),
                    scratch: Vec::with_capacity(4),
                },
                attached: false,
                covers: Vec::new(),
            });
        }
        let Some(layer) = st.layer.as_mut() else {
            return false;
        };
        if !layer.attached {
            let window_handle = window.window().window_handle();
            let Ok(handle) = window_handle.window_handle() else {
                return false;
            };
            if let Err(e) = layer.bridge.solids.attach(handle) {
                rbs_core::warn!(
                    rbs_core::log::Area::Ui,
                    "meters: cannot attach the layer: {e}"
                );
                st.layer = None;
                return false;
            }
            layer.attached = true;
            st.dirty = true;
        }
        let zones = zone_colors(window);
        let scale = window.window().scale_factor();
        let radius = window.global::<Tokens>().get_radius_sm();
        let bridge = &mut layer.bridge;
        if bridge.zones != zones {
            bridge.zones = zones;
            for m in &mut bridge.meters {
                m.shown = None;
            }
            st.dirty = true;
        }
        if bridge.scale != scale || bridge.radius != radius {
            bridge.scale = scale;
            bridge.radius = radius;
            st.dirty = true;
        }
        crate::preview::covers(window, &mut layer.covers);
        let covered = layer.covers.iter().any(|c| overlaps(*c, viewport));
        layer.bridge.solids.set_hidden(covered);
        if covered {
            return false;
        }
        if st.dirty {
            apply(st);
        }
        true
    }

    /// Hides the layer: no bar shows.
    pub(super) fn hide(st: &mut State) {
        if let Some(l) = st.layer.as_ref() {
            l.bridge.solids.set_hidden(true);
        }
    }

    /// Gives the viewport and the bars to the bridge.
    pub(super) fn apply(st: &mut State) {
        st.sync_keys();
        let Some(viewport) = st.viewport else { return };
        let Some(layer) = st.layer.as_mut() else {
            return;
        };
        st.dirty = false;
        let mark = st.mark;
        let b = &mut layer.bridge;
        let scale = b.scale;
        b.solids.set_rect(physical(viewport, scale));
        b.meters.clear();
        b.meters.extend(st.bars.values().map(|bar| {
            let rel = Rect {
                x: bar.rect.x - viewport.x,
                y: bar.rect.y - viewport.y,
                w: bar.rect.w,
                h: bar.rect.h,
            };
            Meter {
                bar: rel,
                orientation: if bar.vertical {
                    Orientation::Vertical
                } else {
                    Orientation::Horizontal
                },
                kind: super::with_mark(bar.kind, mark),
                shown: None,
            }
        }));
        b.groups.clear();
        b.groups.extend(b.meters.iter().map(|m| SolidGroup {
            clip: physical(m.bar, scale),
            radius: f64::from(b.radius * scale),
        }));
        b.solids.set_groups(&b.groups);
        for (m, v) in b.meters.iter_mut().zip(&st.views) {
            m.shown = Some(*v);
        }
        b.redraw();
        b.solids.commit();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f32) -> Rect {
        Rect {
            x,
            y: 0.0,
            w: 10.0,
            h: 100.0,
        }
    }

    #[test]
    fn keys_follow_the_bars_and_keep_the_views_of_bars_that_stay() {
        let mut st = State::default();
        let lit = MeterView {
            level: 0.5,
            peak: 0.6,
            clipped: false,
        };
        st.bars.insert(
            3,
            Bar {
                rect: rect(0.0),
                vertical: true,
                kind: BarKind::Level,
            },
        );
        st.bars.insert(
            -1,
            Bar {
                rect: rect(20.0),
                vertical: true,
                kind: BarKind::Level,
            },
        );
        st.sync_keys();
        assert_eq!(st.keys, vec![-1, 3], "the master first, then by id");
        st.views[1] = lit;
        st.bars.insert(
            7,
            Bar {
                rect: rect(40.0),
                vertical: true,
                kind: BarKind::Level,
            },
        );
        st.sync_keys();
        assert_eq!(st.keys, vec![-1, 3, 7]);
        assert_eq!(st.views[1], lit, "source 3 keeps its view");
        assert_eq!(st.views[2], MeterView::SILENT, "a new bar starts silent");
    }

    #[test]
    fn nothing_is_drawn_natively_until_the_bridge_shows() {
        state(Which::Mixer, |s| *s.borrow_mut() = State::default());
        let view = MeterView {
            level: 0.5,
            peak: 0.5,
            clipped: false,
        };
        assert!(
            !set_view(3, &view),
            "Slint draws while the bridge is not shown"
        );
        placed(3, rect(0.0), true, true);
        assert!(
            state(Which::Mixer, |s| s.borrow().bars.is_empty()),
            "bars are not kept while the Mixer is not wanted (P13)"
        );
    }

    #[test]
    fn the_gate_bar_is_two_bars_on_its_own_bridge_and_feeds_only_while_drawn() {
        state(Which::Gate, |s| {
            *s.borrow_mut() = State {
                wanted: true,
                ..State::default()
            }
        });
        let input = Rect {
            x: 10.0,
            y: 40.0,
            w: 200.0,
            h: 12.0,
        };
        let reduction = Rect {
            y: 60.0,
            h: 4.0,
            ..input
        };
        gate_placed(9, input, reduction, 0.4, 0.5, true);
        state(Which::Gate, |s| {
            let st = s.borrow();
            assert_eq!(st.filter, 9);
            let kinds: Vec<_> = st
                .bars
                .iter()
                .map(|(k, b)| (*k, b.kind, b.vertical))
                .collect();
            assert_eq!(
                kinds,
                vec![
                    (
                        GATE_INPUT,
                        BarKind::Gate {
                            close: 0.4,
                            open: 0.5,
                            mark: 0.0
                        },
                        false
                    ),
                    (GATE_REDUCTION, BarKind::Fill { zone: 1 }, false),
                ]
            );
        });
        assert!(
            state(Which::Mixer, |s| s.borrow().bars.is_empty()),
            "the Mixer's bridge is apart"
        );
        assert_eq!(gate_filter(), None, "not drawn natively yet");
        assert!(
            !gate_show(0.5, 0.25),
            "Slint's timer feeds the bar meanwhile"
        );
        state(Which::Gate, |s| {
            let mut st = s.borrow_mut();
            st.native = true;
            st.sync_keys();
        });
        assert_eq!(gate_filter(), Some(9));
        assert!(gate_show(0.5, 0.25));
        state(Which::Gate, |s| {
            let st = s.borrow();
            assert_eq!(st.views[0].level, 0.5);
            assert_eq!(st.views[1].level, 0.25);
        });
        assert_eq!(
            with_mark(
                BarKind::Gate {
                    close: 0.4,
                    open: 0.5,
                    mark: 0.0
                },
                2.0
            ),
            BarKind::Gate {
                close: 0.4,
                open: 0.5,
                mark: 2.0
            }
        );
        state(Which::Gate, |s| *s.borrow_mut() = State::default());
    }

    #[test]
    fn a_hidden_gate_bar_leaves_the_layer() {
        state(Which::Gate, |s| {
            *s.borrow_mut() = State {
                wanted: true,
                native: true,
                ..State::default()
            }
        });
        let input = rect(0.0);
        let reduction = rect(20.0);
        gate_placed(4, input, reduction, 0.3, 0.6, true);
        assert_eq!(state(Which::Gate, |s| s.borrow().bars.len()), 2);
        assert_eq!(gate_filter(), Some(4));
        // A closed section hides the bar in Slint; the layer must not draw it on.
        gate_placed(4, input, reduction, 0.3, 0.6, false);
        state(Which::Gate, |s| {
            let st = s.borrow();
            assert!(st.bars.is_empty(), "both bars leave the layer");
            assert!(st.dirty, "the bridge is told");
        });
        assert_eq!(gate_filter(), None, "Slint's timer takes over");
        state(Which::Gate, |s| *s.borrow_mut() = State::default());
    }

    #[test]
    fn a_new_window_size_or_a_new_show_asks_every_bar_again() {
        let mut st = State {
            wanted: true,
            ..State::default()
        };
        st.window_drawn((800, 600));
        assert_eq!(
            st.sweep,
            Sweep::Pending,
            "the first redraw after a show asks"
        );
        st.sweep = Sweep::Idle;
        st.window_drawn((800, 600));
        assert_eq!(st.sweep, Sweep::Idle, "the same size asks nothing");
        st.window_drawn((1024, 600));
        assert_eq!(st.sweep, Sweep::Pending, "a resize asks");
        // A check already running is left alone.
        st.sweep = Sweep::Asking { asked: true };
        st.window_drawn((640, 480));
        assert_eq!(st.sweep, Sweep::Asking { asked: true });
        // Not wanted (minimised): nothing; shown again: asks.
        let mut hidden = State::default();
        hidden.window_drawn((800, 600));
        assert_eq!(hidden.sweep, Sweep::Idle);
    }

    #[test]
    fn a_strip_that_comes_or_starts_running_asks_every_bar_again() {
        let mut st = State {
            wanted: true,
            ..State::default()
        };
        st.strips_changed();
        assert_eq!(st.sweep, Sweep::Pending, "the next redraw asks");
        st.sweep = Sweep::Asking { asked: true };
        st.strips_changed();
        assert_eq!(
            st.sweep,
            Sweep::Asking { asked: true },
            "a running check is kept"
        );
        let mut hidden = State::default();
        hidden.strips_changed();
        assert_eq!(
            hidden.sweep,
            Sweep::Idle,
            "nothing while the Mixer is not shown"
        );
    }

    #[test]
    fn a_gate_bar_of_another_source_leaves_nothing_for_the_layer_to_draw() {
        // Another source is selected while Properties stays open: the old gate bar
        // does not answer the check, the bridge has no bar left, and leaving the layer
        // (which hides what it drew) must be safe with and without a layer.
        let mut st = State {
            wanted: true,
            ..State::default()
        };
        let gate = BarKind::Gate {
            close: 0.2,
            open: 0.4,
            mark: 0.0,
        };
        for key in [GATE_INPUT, GATE_REDUCTION] {
            st.bars.insert(
                key,
                Bar {
                    rect: rect(0.0),
                    vertical: false,
                    kind: gate,
                },
            );
        }
        st.sweep = Sweep::Asking { asked: true };
        st.end_sweep();
        assert!(st.bars.is_empty(), "no gate bar answered, so none is left");
        assert!(st.dirty, "the layer is told to drop them");
        st.leave_layer();
    }

    #[test]
    fn bars_that_do_not_answer_the_check_go_away() {
        state(Which::Mixer, |s| {
            *s.borrow_mut() = State {
                wanted: true,
                ..State::default()
            }
        });
        placed(3, rect(0.0), false, true);
        placed(7, rect(20.0), false, true);
        // A group folds: the check is asked for, and nothing goes before it is asked.
        state(Which::Mixer, |s| {
            let mut st = s.borrow_mut();
            st.sweep = Sweep::Asking { asked: false };
            st.end_sweep();
            assert_eq!(st.bars.len(), 2, "no bar goes before the bars are asked");
            st.sweep = Sweep::Asking { asked: true };
            st.dirty = false;
        });
        // Only bar 7 still exists, so only it answers.
        placed(7, rect(20.0), false, true);
        state(Which::Mixer, |s| {
            let mut st = s.borrow_mut();
            st.end_sweep();
            assert_eq!(st.bars.keys().copied().collect::<Vec<_>>(), vec![7]);
            assert!(st.dirty, "the bridge is told the bar went away");
            assert_eq!(st.sweep, Sweep::Idle);
            assert!(st.seen.is_empty());
        });
        state(Which::Mixer, |s| *s.borrow_mut() = State::default());
    }
}
