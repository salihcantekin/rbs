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

    /// Advances the expiry clocks by `elapsed_ms`. `visible` is how many of
    /// [`ordered`](Self::ordered)'s first items the bar shows; with room for all of
    /// them nothing expires, and a hidden item's clock does not run. `held` (hover,
    /// focus or the popover open) stops all clocks. Returns the ids that expired.
    pub fn tick(
        &mut self,
        elapsed_ms: u32,
        visible: usize,
        held: bool,
        expire_after_ms: u32,
    ) -> Vec<String> {
        if held || visible >= self.entries.len() {
            return Vec::new();
        }
        let order: Vec<String> = self.ordered().iter().map(|i| i.id.clone()).collect();
        let mut expired = Vec::new();
        for id in order.iter().take(visible) {
            if let Some(e) = self.entries.iter_mut().find(|e| &e.item.id == id) {
                if e.item.transient && e.item.class != Class::Error {
                    e.seen_ms = e.seen_ms.saturating_add(elapsed_ms);
                    if e.seen_ms >= expire_after_ms {
                        expired.push(id.clone());
                    }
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
pub fn fit(widths: &[u32], available: u32, gap: u32, pill: u32) -> usize {
    // Items are `gap` apart (no trailing gap); the pill follows after one more.
    let total = |n: usize| -> u32 {
        widths.iter().take(n).sum::<u32>() + gap * (n as u32).saturating_sub(1)
    };
    if total(widths.len()) <= available {
        return widths.len();
    }
    let mut n = widths.len();
    while n > 0 && total(n) + gap + pill > available {
        n -= 1;
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, class: Class, transient: bool) -> StatusItem {
        StatusItem {
            id: id.into(),
            class,
            text: id.into(),
            transient,
        }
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
        s.publish(item("x", Class::Control, false));
        assert!(s.tick(9_000, 1, false, 10_000).is_empty());
        s.publish(item("saved", Class::Info, true));
        assert_eq!(s.tick(1_000, 1, false, 10_000), ["saved"]);
    }

    #[test]
    fn nothing_expires_while_all_fit_or_held() {
        let mut s = StatusItems::new();
        s.publish(item("saved", Class::Info, true));
        assert!(s.tick(60_000, 1, false, 10_000).is_empty());
        s.publish(item("x", Class::Control, false));
        assert!(s.tick(60_000, 1, true, 10_000).is_empty());
    }

    #[test]
    fn expires_after_ten_seconds_visible_only() {
        let mut s = StatusItems::new();
        s.publish(item("hidden", Class::Control, true));
        s.publish(item("saved", Class::Info, true));
        // Order: saved (Info), hidden (Control); one visible.
        assert!(s.tick(9_000, 1, false, 10_000).is_empty());
        assert_eq!(s.tick(1_000, 1, false, 10_000), ["saved"]);
        // The hidden one had no clock running.
        assert!(s.tick(9_000, 1, false, 10_000).is_empty());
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
        assert_eq!(fit(&[40, 40, 40], 130, 5, 20), 3);
        assert_eq!(fit(&[40, 40, 40], 100, 5, 20), 1);
        assert_eq!(fit(&[40, 40, 40], 10, 5, 20), 0);
        assert_eq!(fit(&[], 0, 5, 20), 0);
    }
}
