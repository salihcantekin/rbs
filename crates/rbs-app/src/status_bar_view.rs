//! The main window's status bar items (ADR-0254): the one registry
//! ([`rbs_ui::status_bar::StatusItems`]) and the bar that draws it.
//!
//! Features set and clear items by id ([`BarView::set`]); [`BarView::flush`] turns the
//! registry into the `Outputs.bar-items` rows, in display order. Slint has no text
//! measure, so each item reports its natural width (`bar-measured`) and the bar its
//! room (`bar-room`); [`rbs_ui::status_bar::place`] decides what shows and where, and
//! only the changed rows are written. Nothing here runs per frame: widths arrive when
//! words or the window width change, and the expiry clock runs only while a transient
//! item exists (P13).

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use rbs_app_ui::{MainWindow, Outputs, Overlays, StatusBarItem};
use rbs_ui::status_bar::{Class, StatusItem, StatusItems, place};
use slint::{ComponentHandle, Model, ModelRc, VecModel};

/// The bar's state, shared by its callbacks.
struct Inner {
    items: StatusItems,
    /// Natural widths by id, as the items reported them.
    widths: HashMap<String, f32>,
    /// The ids whose chip has the keyboard focus.
    focused: HashSet<String>,
    /// The pointer is over the bar or its popover is open.
    held: bool,
    room: f32,
    gap: f32,
    pill: f32,
    /// The ids under the "+N" pill at the last placement.
    hidden: Vec<String>,
}

/// The status bar of one main window.
#[derive(Clone)]
pub struct BarView {
    inner: Rc<RefCell<Inner>>,
    model: Rc<VecModel<StatusBarItem>>,
    window: slint::Weak<MainWindow>,
    /// A placement is due on the next event loop turn.
    due: Rc<std::cell::Cell<bool>>,
}

impl BarView {
    /// Attaches a bar to `window`: its rows model and the measuring callbacks.
    pub fn install(window: &MainWindow) -> Self {
        let bar = Self {
            inner: Rc::new(RefCell::new(Inner {
                items: StatusItems::new(),
                widths: HashMap::new(),
                focused: HashSet::new(),
                held: false,
                room: 0.0,
                gap: 0.0,
                pill: 0.0,
                hidden: Vec::new(),
            })),
            model: Rc::new(VecModel::default()),
            window: window.as_weak(),
            due: Rc::new(std::cell::Cell::new(false)),
        };
        let g = window.global::<Outputs>();
        g.set_bar_items(ModelRc::from(bar.model.clone()));
        let b = bar.clone();
        g.on_bar_measured(move |id, width| {
            let changed = {
                let mut inner = b.inner.borrow_mut();
                let old = inner.widths.insert(id.to_string(), width);
                old != Some(width)
            };
            if changed {
                b.flush_soon();
            }
        });
        let b = bar.clone();
        g.on_bar_room(move |room, gap, pill| {
            {
                let mut inner = b.inner.borrow_mut();
                if (inner.room, inner.gap, inner.pill) == (room, gap, pill) {
                    return;
                }
                (inner.room, inner.gap, inner.pill) = (room, gap, pill);
            }
            b.flush_soon();
        });
        let b = bar.clone();
        g.on_bar_focus(move |id, on| {
            let mut inner = b.inner.borrow_mut();
            if on {
                inner.focused.insert(id.to_string());
            } else {
                inner.focused.remove(id.as_str());
            }
        });
        let b = bar.clone();
        g.on_bar_hold(move |on| b.inner.borrow_mut().held = on);
        bar
    }

    /// Publishes `item` under `id`, or clears `id` for `None`. Call [`Self::flush`]
    /// after a batch.
    pub fn set(&self, id: &str, item: Option<StatusItem>) {
        let mut inner = self.inner.borrow_mut();
        match item {
            Some(item) => inner.items.publish(item),
            None => inner.items.clear(id),
        }
    }

    /// Error items go: Record or Go live started (decision 4).
    pub fn clear_errors(&self) {
        self.inner.borrow_mut().items.clear_errors();
    }

    /// Whether the item `id` is in the registry now.
    pub fn has(&self, id: &str) -> bool {
        self.inner
            .borrow()
            .items
            .ordered()
            .iter()
            .any(|i| i.id == id)
    }

    /// Whether the bar is held now: the pointer over it, its popover open or a chip
    /// with the keyboard focus.
    pub fn held(&self) -> bool {
        let inner = self.inner.borrow();
        inner.held || !inner.focused.is_empty()
    }

    /// One step of the expiry clock: `elapsed_ms` since the last, items stay
    /// `expire_ms` once seen while the bar is crowded; while the bar is [held](Self::held)
    /// no clock runs. Returns the ids that expired; their owners clear them at the
    /// source.
    pub fn tick(&self, elapsed_ms: u32, expire_ms: u32) -> Vec<String> {
        let held = self.held();
        let gone = {
            let mut inner = self.inner.borrow_mut();
            let crowded = !inner.hidden.is_empty();
            let hidden = inner.hidden.clone();
            let hidden: Vec<&str> = hidden.iter().map(String::as_str).collect();
            inner
                .items
                .tick(elapsed_ms, crowded, &hidden, held, expire_ms)
        };
        if !gone.is_empty() {
            self.flush();
        }
        gone
    }

    /// A [`Self::flush`] on the next event loop turn, once however often it is asked:
    /// the widths arrive from inside the bar's own layout, where its rows must not
    /// change.
    fn flush_soon(&self) {
        if self.due.replace(true) {
            return;
        }
        let b = self.clone();
        // `entry::single_shot` lives in the binary, not this library; the body runs
        // under the same panic boundary through `rbs_crash::contain` (ADR-0055).
        #[allow(clippy::disallowed_methods)]
        slint::Timer::single_shot(std::time::Duration::ZERO, move || {
            let _ = rbs_crash::contain(|| {
                b.due.set(false);
                b.flush();
            });
        });
    }

    /// Writes the registry to the bar: the rows in display order with their places,
    /// the pill, and whether the expiry timer runs. Unchanged rows are not touched.
    pub fn flush(&self) {
        let (rows, pill_x, hidden, timer) = {
            let mut inner = self.inner.borrow_mut();
            let ordered: Vec<StatusItem> = inner.items.ordered().into_iter().cloned().collect();
            // An item not measured yet counts as nothing wide; its width follows at once.
            let widths: Vec<f32> = ordered
                .iter()
                .map(|i| inner.widths.get(&i.id).copied().unwrap_or(0.0))
                .collect();
            let p = place(&widths, inner.room, inner.gap, inner.pill);
            inner.hidden = ordered
                .iter()
                .zip(&p.spots)
                .filter(|(_, s)| s.is_none())
                .map(|(i, _)| i.id.clone())
                .collect();
            let ids: HashSet<&str> = ordered.iter().map(|i| i.id.as_str()).collect();
            inner.widths.retain(|id, _| ids.contains(id.as_str()));
            inner
                .focused
                .retain(|id| id == "+" || ids.contains(id.as_str()));
            let rows: Vec<StatusBarItem> = ordered
                .iter()
                .zip(&p.spots)
                .map(|(i, spot)| row(i, *spot))
                .collect();
            (rows, p.pill_x, p.hidden, inner.items.needs_timer())
        };
        self.write_rows(rows);
        if let Some(w) = self.window.upgrade() {
            let g = w.global::<Outputs>();
            g.set_bar_pill_x(pill_x);
            g.set_bar_hidden(hidden as i32);
            g.set_bar_timer(timer);
            let o = w.global::<Overlays>();
            o.set_more_count(hidden as i32);
            if hidden == 0 && o.get_more_open() {
                o.set_more_open(false);
            }
        }
    }

    /// Replaces the rows, keeping the repeated items where the ids did not change, so
    /// a width or place change does not make them again.
    fn write_rows(&self, rows: Vec<StatusBarItem>) {
        let same_ids = self.model.row_count() == rows.len()
            && rows
                .iter()
                .enumerate()
                .all(|(n, r)| self.model.row_data(n).is_some_and(|old| old.id == r.id));
        if !same_ids {
            self.model.set_vec(rows);
            return;
        }
        for (n, r) in rows.into_iter().enumerate() {
            if self.model.row_data(n).as_ref() != Some(&r) {
                self.model.set_row_data(n, r);
            }
        }
    }
}

/// One row of the bar: the item's words and its place, or `None` under the pill.
fn row(item: &StatusItem, spot: Option<(f32, f32)>) -> StatusBarItem {
    let (x, width) = spot.unwrap_or((0.0, 0.0));
    StatusBarItem {
        id: item.id.as_str().into(),
        text: item.text.as_str().into(),
        name: item.name.as_str().into(),
        value: item.value.as_str().into(),
        tip: item.tip.as_str().into(),
        spoken: item.spoken.as_str().into(),
        icon: item.icon.into(),
        tone: match item.class {
            Class::Error => 2,
            Class::Warning => 1,
            Class::Info | Class::Control => 0,
        },
        actionable: item.actionable,
        shown: spot.is_some(),
        x,
        width,
    }
}
