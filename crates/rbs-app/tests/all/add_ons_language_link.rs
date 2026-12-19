//! Settings › Add-ons leads to the Language row of Settings › General: a downloaded
//! language is picked there (ADR-0273 decision 10; owner, 2026-12-19).

#![allow(clippy::expect_used)] // Tests fail by panicking.

use std::cell::Cell;
use std::ops::ControlFlow;
use std::rc::Rc;

use i_slint_core::accessibility::{AccessibilityAction, AccessibleStringProperty};
use i_slint_core::item_tree::ItemRc;
use i_slint_core::window::WindowInner;
use rbs_app_ui::{SettingsWindow, Studio};
use slint::ComponentHandle;

/// Presses the visible control with this accessible name, as a screen reader does.
fn press(w: &SettingsWindow, name: &str) {
    let root = ItemRc::new_root(WindowInner::from_pub(w.window()).component());
    let found = root.visit_descendants(|item| {
        let label = item.accessible_string_property(AccessibleStringProperty::Label);
        if item.is_visible() && label.is_some_and(|l| l == name) {
            return ControlFlow::Break(item.clone());
        }
        ControlFlow::Continue(())
    });
    found
        .expect("the button")
        .accessible_action(&AccessibilityAction::Default);
}

#[test]
fn choose_language_is_offered_beside_check_for_languages() {
    i_slint_backend_testing::init_no_event_loop();
    let w = SettingsWindow::new().expect("the settings window");
    w.set_section(12);
    w.show().expect("show");
    let chosen = Rc::new(Cell::new(0));
    let checked = Rc::new(Cell::new(0));
    let g = w.global::<Studio>();
    let n = chosen.clone();
    g.on_add_on_choose_language(move || n.set(n.get() + 1));
    let n = checked.clone();
    g.on_add_on_check(move || n.set(n.get() + 1));
    // Also while the list is fetched, when Check for languages is greyed.
    for checking in [false, true] {
        g.set_add_on_checking(checking);
        press(&w, "Choose language…");
    }
    assert_eq!((chosen.get(), checked.get()), (2, 0));
}
