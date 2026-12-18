//! The status bar's item list (ADR-0254): one registry, a stable order, a pure
//! fit function for the "+N" overflow and a tick-driven expiry for transient items.
//!
//! Toolkit-neutral and clock-free: callers pass elapsed milliseconds, so tests
//! need no sleeping (rule 14). The live state is not an item here: it is pinned
//! by the shell and never counted in "+N".

/// What an item means. Order of the variants is the display order (ADR-0254
/// decision 3); inside a class items keep their registration order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Class {
    /// Red today (`st-bad`, `rec-note-bad`, `rec-unavailable`); never expires.
    Error,
    /// A warning that is not an error.
    Warning,
    /// Information, mostly transient.
    Info,
    /// A button (markers, guests, automation).
    Control,
}

/// One chip of the bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusItem {
    /// Stable id; publishing the same id again replaces the item in place.
    pub id: String,
    /// Display class.
    pub class: Class,
    /// Words, already resolved from the message catalogue by the app.
    pub text: String,
    /// Transient items expire once seen long enough while the bar is crowded.
    pub transient: bool,
    /// What the item is, as the "+N" popover names it ("Recording").
    pub name: String,
    /// The popover's value beside the name; empty: the item's words.
    pub value: String,
    /// The tooltip: the whole words, or what a click does; empty: none.
    pub tip: String,
    /// The accessible name; empty: the words.
    pub spoken: String,
    /// The icon before the words (an `rbs_ui::icon` name); empty: none.
    pub icon: &'static str,
    /// A click does something (the app's action of this id): the item is a chip.
    pub actionable: bool,
}

impl StatusItem {
    /// An item of `class` with words `text` and nothing else.
    pub fn new(id: impl Into<String>, class: Class, text: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            class,
            text: text.into(),
            transient: false,
            name: String::new(),
            value: String::new(),
            tip: String::new(),
            spoken: String::new(),
            icon: "",
            actionable: false,
        }
    }

    /// Expires once seen long enough while the bar is crowded (decision 4).
    #[must_use]
    pub fn transient(mut self, on: bool) -> Self {
        self.transient = on;
        self
    }

    /// Its name in the popover.
    #[must_use]
    pub fn named(mut self, name: impl Into<String>) -> Self {
        self.name = name.into();
        self
    }

    /// The popover's value, when it is not the words.
    #[must_use]
    pub fn value(mut self, value: impl Into<String>) -> Self {
        self.value = value.into();
        self
    }

    /// The tooltip.
    #[must_use]
    pub fn tip(mut self, tip: impl Into<String>) -> Self {
        self.tip = tip.into();
        self
    }

    /// The accessible name.
    #[must_use]
    pub fn spoken(mut self, spoken: impl Into<String>) -> Self {
        self.spoken = spoken.into();
        self
    }

    /// The leading icon.
    #[must_use]
    pub fn icon(mut self, icon: &'static str) -> Self {
        self.icon = icon;
        self
    }

    /// A click runs the app's action for this id.
    #[must_use]
    pub fn actionable(mut self, on: bool) -> Self {
        self.actionable = on;
        self
    }
}

#[derive(Debug, Clone)]
struct Entry {
    item: StatusItem,
    seen_ms: u32,
}

/// The registry.
#[derive(Debug, Default)]
pub struct StatusItems {
    entries: Vec<Entry>,
}

impl StatusItems {
    /// An empty list.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds an item or replaces the one with the same id. A replaced item keeps its
    /// place, restarts its expiry clock, and an error is never demoted to
    /// transient (decision 4).
    pub fn publish(&mut self, mut item: StatusItem) {
        if let Some(e) = self.entries.iter_mut().find(|e| e.item.id == item.id) {
            if e.item.class == Class::Error {
                item.transient = false;
            }
            if e.item == item {
                return; // the same words again: the expiry clock goes on
            }
            e.item = item;
            e.seen_ms = 0;
        } else {
            self.entries.push(Entry { item, seen_ms: 0 });
        }
    }

    /// Removes the item with this id.
    pub fn clear(&mut self, id: &str) {
        self.entries.retain(|e| e.item.id != id);
    }

    /// Record or Go live started: error items go (decision 4).
    pub fn clear_errors(&mut self) {
        self.entries.retain(|e| e.item.class != Class::Error);
    }

    /// Whether no item is registered.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Whether the expiry timer must run: only while a transient item exists (P13).
    pub fn needs_timer(&self) -> bool {
        self.entries.iter().any(|e| e.item.transient)
    }

    /// The items in display order: class first, then registration order.
    pub fn ordered(&self) -> Vec<&StatusItem> {
        let mut v: Vec<&StatusItem> = self.entries.iter().map(|e| &e.item).collect();
        v.sort_by_key(|i| i.class); // stable
        v
    }

    /// Advances the expiry clocks by `elapsed_ms`. With `crowded` false (the bar has
    /// room for everything) nothing expires. A hidden item (`hidden`: ids under the
    /// "+N" pill) has no clock running, and `held` (hover, focus or the popover open)
    /// stops all clocks. Returns the ids that expired.
    pub fn tick(
        &mut self,
        elapsed_ms: u32,
        crowded: bool,
        hidden: &[&str],
        held: bool,
        expire_after_ms: u32,
    ) -> Vec<String> {
        if held || !crowded {
            return Vec::new();
        }
        let mut expired = Vec::new();
        for e in &mut self.entries {
            if e.item.transient
                && e.item.class != Class::Error
                && !hidden.contains(&e.item.id.as_str())
            {
                e.seen_ms = e.seen_ms.saturating_add(elapsed_ms);
                if e.seen_ms >= expire_after_ms {
                    expired.push(e.item.id.clone());
                }
            }
        }
        self.entries.retain(|e| !expired.contains(&e.item.id));
        expired
    }
}

/// How many of the items fit in `available` width, each `gap` apart, with room kept
/// for the "+N" pill (`pill`) whenever some do not fit. Pure; widths come from the
/// chips' preferred widths.
pub fn fit(widths: &[f32], available: f32, gap: f32, pill: f32) -> usize {
    // Items are `gap` apart (no trailing gap); the pill follows after one more.
    let total =
        |n: usize| -> f32 { widths.iter().take(n).sum::<f32>() + gap * n.saturating_sub(1) as f32 };
    if total(widths.len()) <= available {
        return widths.len();
    }
    let mut n = widths.len();
    while n > 0 && total(n) + gap + pill > available {
        n -= 1;
    }
    n
}

/// Where the bar draws its items and the "+N" pill (decision 5).
#[derive(Debug, Clone, PartialEq)]
pub struct Placement {
    /// Per item, in display order: its left edge and width, or `None` under "+N".
    pub spots: Vec<Option<(f32, f32)>>,
    /// The pill's left edge.
    pub pill_x: f32,
    /// How many items are under the pill.
    pub hidden: usize,
}

/// Places the items of `widths` (display order) in `available` width: those that
/// [`fit`] at their own width, then the pill. When not even the first fits, the first
/// still shows, cut to the room left beside the pill (it elides), so the bar is never
/// only a pill.
pub fn place(widths: &[f32], available: f32, gap: f32, pill: f32) -> Placement {
    let mut n = fit(widths, available, gap, pill);
    let mut first_cut = None;
    if n == 0 && !widths.is_empty() {
        n = 1;
        let room = if widths.len() > 1 {
            available - gap - pill
        } else {
            available
        };
        first_cut = Some(room.clamp(0.0, widths[0]));
    }
    let mut spots = Vec::with_capacity(widths.len());
    let mut x = 0.0;
    for (i, w) in widths.iter().enumerate() {
        if i < n {
            let w = if i == 0 { first_cut.unwrap_or(*w) } else { *w };
            spots.push(Some((x, w)));
            x += w + gap;
        } else {
            spots.push(None);
        }
    }
    Placement {
        spots,
        pill_x: x,
        hidden: widths.len() - n,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, class: Class, transient: bool) -> StatusItem {
        StatusItem::new(id, class, id).transient(transient)
    }

    fn ids(s: &StatusItems) -> Vec<String> {
        s.ordered().iter().map(|i| i.id.clone()).collect()
    }

    #[test]
    fn order_is_class_then_registration() {
        let mut s = StatusItems::new();
        s.publish(item("guests", Class::Control, false));
        s.publish(item("saved", Class::Info, true));
        s.publish(item("err", Class::Error, false));
        s.publish(item("markers", Class::Control, false));
        assert_eq!(ids(&s), ["err", "saved", "guests", "markers"]);
    }

    #[test]
    fn republish_keeps_place_and_never_demotes_an_error() {
        let mut s = StatusItems::new();
        s.publish(item("a", Class::Error, false));
        s.publish(item("b", Class::Error, false));
        s.publish(item("a", Class::Error, true));
        assert_eq!(ids(&s), ["a", "b"]);
        assert!(!s.ordered()[0].transient);
    }

    #[test]
    fn publishing_the_same_item_again_keeps_the_clock() {
        let mut s = StatusItems::new();
        s.publish(item("saved", Class::Info, true));
        assert!(s.tick(9_000, true, &[], false, 10_000).is_empty());
        s.publish(item("saved", Class::Info, true));
        assert_eq!(s.tick(1_000, true, &[], false, 10_000), ["saved"]);
    }

    #[test]
    fn nothing_expires_while_all_fit_or_held() {
        let mut s = StatusItems::new();
        s.publish(item("saved", Class::Info, true));
        assert!(s.tick(60_000, false, &[], false, 10_000).is_empty());
        assert!(s.tick(60_000, true, &[], true, 10_000).is_empty());
    }

    #[test]
    fn expires_after_ten_seconds_visible_only() {
        let mut s = StatusItems::new();
        s.publish(item("hidden", Class::Info, true));
        s.publish(item("saved", Class::Info, true));
        assert!(s.tick(9_000, true, &["hidden"], false, 10_000).is_empty());
        assert_eq!(s.tick(1_000, true, &["hidden"], false, 10_000), ["saved"]);
        // The hidden one had no clock running.
        assert!(s.tick(9_000, true, &["hidden"], false, 10_000).is_empty());
    }

    #[test]
    fn errors_clear_on_next_start() {
        let mut s = StatusItems::new();
        s.publish(item("e", Class::Error, false));
        s.publish(item("w", Class::Warning, false));
        s.clear_errors();
        assert_eq!(ids(&s), ["w"]);
        assert!(!s.needs_timer());
    }

    #[test]
    fn fit_keeps_room_for_the_pill() {
        assert_eq!(fit(&[40.0, 40.0, 40.0], 130.0, 5.0, 20.0), 3);
        assert_eq!(fit(&[40.0, 40.0, 40.0], 100.0, 5.0, 20.0), 1);
        assert_eq!(fit(&[40.0, 40.0, 40.0], 10.0, 5.0, 20.0), 0);
        assert_eq!(fit(&[], 0.0, 5.0, 20.0), 0);
    }

    #[test]
    fn place_lines_items_up_then_the_pill() {
        let p = place(&[40.0, 30.0, 50.0], 100.0, 5.0, 20.0);
        assert_eq!(p.spots, [Some((0.0, 40.0)), Some((45.0, 30.0)), None]);
        assert_eq!(p.pill_x, 80.0);
        assert_eq!(p.hidden, 1);
        let all = place(&[40.0, 30.0], 100.0, 5.0, 20.0);
        assert_eq!(all.hidden, 0);
        assert_eq!(all.spots, [Some((0.0, 40.0)), Some((45.0, 30.0))]);
    }

    #[test]
    fn the_first_item_shows_cut_when_nothing_fits() {
        // Beside the pill: 60 - 5 - 20 = 35 of its 200.
        let p = place(&[200.0, 30.0], 60.0, 5.0, 20.0);
        assert_eq!(p.spots, [Some((0.0, 35.0)), None]);
        assert_eq!(p.pill_x, 40.0);
        assert_eq!(p.hidden, 1);
        // Alone: all the room.
        let alone = place(&[200.0], 60.0, 5.0, 20.0);
        assert_eq!(alone.spots, [Some((0.0, 60.0))]);
        assert_eq!(alone.hidden, 0);
        // No room at all: width 0, never negative.
        assert_eq!(
            place(&[200.0, 30.0], 10.0, 5.0, 20.0).spots[0],
            Some((0.0, 0.0))
        );
        assert_eq!(place(&[], 10.0, 5.0, 20.0).hidden, 0);
    }
}
