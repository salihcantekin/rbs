//! The menu bar's words: every disabled reason, choice name and state title is a
//! catalogue entry of the `menu` area (ADR-0273 decision 7), shown through
//! [`rbs_ui::text::show`] so the language switch has one place to change.

pub(super) use rbs_ui::text::catalogue::menu::entry as m;
pub(super) use rbs_ui::text::{Message, show, show_entry};

/// The entry's words as a `Disabled` reason, a `String` or anything built from one.
pub(super) fn txt<T: From<String>>(entry: &'static rbs_ui::text::Entry) -> T {
    T::from(show_entry(entry))
}
