//! The status bar draws the app's one item registry (ADR-0254): the items report their
//! widths, the bar places those that fit and puts the rest under "+N", which lists
//! them in its popover; the pointer over the bar or the open popover holds the expiry
//! clock; an error item is dismissed by its own button. The main window is laid out
//! with the testing backend (no pixels compared), at two widths.

#![allow(clippy::expect_used, clippy::unwrap_used)] // Tests fail by panicking.

use std::cell::RefCell;
use std::rc::Rc;

use rbs_app::status_bar_view::BarView;
use rbs_app_ui::tokens_apply::{apply_tokens, slot};
use rbs_app_ui::{MainWindow, Outputs, Overlays, StatusBarItem, Theme, Tokens};
use rbs_ui::status_bar::{Class, StatusItem};
use rbs_ui::tokens::{Base, ThemeBody, Tokens as TokenFile};
use slint::platform::WindowEvent;
use slint::{ComponentHandle, LogicalPosition, Model};

use crate::effects_render::on_the_platform_thread;

const H: f32 = 720.0;

/// The main window `width` wide with `items` in its bar, laid out and placed.
fn window(width: f32, items: Vec<StatusItem>) -> (MainWindow, BarView) {
    let w = MainWindow::new().expect("the main window");
    let file = TokenFile::built_in().unwrap();
    let theme = file.resolve(&ThemeBody::new(Base::Dark)).expect("theme");
    let s = slot(&theme, "").expect("a slot");
    apply_tokens(
        &w.global::<Theme>(),
        &w.global::<Tokens>(),
        &file,
        [s.clone(), s],
    )
    .expect("the tokens apply");
    let bar = BarView::install(&w);
    for it in items {
        bar.set(&it.id.clone(), Some(it));
    }
    bar.flush();
    w.window().set_size(slint::LogicalSize::new(width, H));
    w.show().expect("show");
    settle(&w);
    (w, bar)
}

/// Lays the window out, lets the bar place what its items reported, and lays it out
/// again with the places.
fn settle(w: &MainWindow) {
    for _ in 0..2 {
        let _ = w.window().take_snapshot();
        slint::platform::update_timers_and_animations();
    }
}

fn rows(w: &MainWindow) -> Vec<StatusBarItem> {
    w.global::<Outputs>().get_bar_items().iter().collect()
}

fn items() -> Vec<StatusItem> {
    let words = |id: &str, class, text: &str| StatusItem::new(id, class, text).named(id);
    vec![
        words("guests", Class::Control, "Sharing to 2 guests")
            .icon("link")
            .actionable(true),
        words(
            "stream",
            Class::Info,
            "The stream ended before it reached the server.",
        )
        .transient(true),
        words(
            "rec-note",
            Class::Error,
            "The recording did not start: the disk is full.",
        ),
        words(
            "vcam",
            Class::Info,
            "Virtual camera on: 1920 x 1080 at 30 fps.",
        ),
    ]
}

#[test]
fn a_wide_bar_shows_every_item_in_class_order_one_after_another() {
    on_the_platform_thread(|| {
        let (w, _bar) = window(1900.0, items());
        let r = rows(&w);
        let ids: Vec<_> = r.iter().map(|i| i.id.to_string()).collect();
        assert_eq!(
            ids,
            ["rec-note", "stream", "vcam", "guests"],
            "errors first, then info, then controls"
        );
        assert!(r.iter().all(|i| i.shown), "everything fits");
        assert!(
            r.iter().all(|i| i.width > 0.0),
            "every item reported its width"
        );
        for pair in r.windows(2) {
            assert!(
                pair[1].x > pair[0].x + pair[0].width,
                "{} overlaps {}",
                pair[1].id,
                pair[0].id
            );
        }
        assert_eq!(w.global::<Outputs>().get_bar_hidden(), 0);
        assert_eq!(r[0].tone, 2, "the error is red");
        w.hide().expect("hide");
    });
}

#[test]
fn a_narrow_bar_folds_the_last_items_under_the_pill_and_its_popover_lists_them() {
    on_the_platform_thread(|| {
        let (w, _bar) = window(900.0, items());
        let r = rows(&w);
        let hidden = r.iter().filter(|i| !i.shown).count();
        assert!(hidden > 0, "something is under +N at 900 px");
        assert!(r[0].shown, "the first item always shows");
        // Shown items come first: the order decides what folds.
        let first_hidden = r.iter().position(|i| !i.shown).unwrap();
        assert!(r[first_hidden..].iter().all(|i| !i.shown));
        let o = w.global::<Outputs>();
        assert_eq!(o.get_bar_hidden() as usize, hidden);
        assert_eq!(w.global::<Overlays>().get_more_count() as usize, hidden);
        let last = &r[first_hidden - 1];
        assert!(
            o.get_bar_pill_x() >= last.x + last.width,
            "the pill follows the last shown item"
        );
        w.hide().expect("hide");
    });
}

#[test]
fn the_pointer_over_the_bar_and_the_open_popover_hold_the_clock() {
    on_the_platform_thread(|| {
        let (w, bar) = window(900.0, items());
        assert!(
            w.global::<Outputs>().get_bar_timer(),
            "a transient item runs the timer"
        );
        let y = bar_middle(&w);
        // Over the items: held (`chips_left` finds where that starts).
        let left = chips_left(&w, &bar, y);
        assert!(
            held_at(&w, &bar, left + 8.0, y),
            "over the items the clock stops"
        );
        // Over the preview: it runs.
        assert!(
            !held_at(&w, &bar, left + 8.0, H / 2.0),
            "away from the bar the clock runs"
        );
        // The popover open: held wherever the pointer is.
        w.global::<Overlays>().set_more_open(true);
        assert!(
            held_at(&w, &bar, left + 8.0, H / 2.0),
            "the open popover stops the clock"
        );
        // The expiry step does nothing while held.
        assert!(bar.tick(60_000, 10_000).is_empty());
        w.hide().expect("hide");
    });
}

#[test]
fn an_error_item_is_dismissed_by_its_button() {
    on_the_platform_thread(|| {
        let (w, bar) = window(1900.0, items());
        let dismissed = Rc::new(RefCell::new(Vec::new()));
        let d = dismissed.clone();
        w.global::<Outputs>()
            .on_bar_dismiss(move |id| d.borrow_mut().push(id.to_string()));
        // The error's Dismiss is at the end of its words, inside its place.
        let err = &rows(&w)[0];
        let t = w.global::<Tokens>();
        let bar_mid = bar_middle(&w);
        let left = chips_left(&w, &bar, bar_mid);
        let x = left + err.x + err.width - t.get_size_control_sm() / 2.0;
        for e in [
            WindowEvent::PointerMoved {
                position: LogicalPosition::new(x, bar_mid),
            },
            WindowEvent::PointerPressed {
                position: LogicalPosition::new(x, bar_mid),
                button: slint::platform::PointerEventButton::Left,
            },
            WindowEvent::PointerReleased {
                position: LogicalPosition::new(x, bar_mid),
                button: slint::platform::PointerEventButton::Left,
            },
        ] {
            w.window().dispatch_event(e);
        }
        assert_eq!(*dismissed.borrow(), ["rec-note"]);
        w.hide().expect("hide");
    });
}

/// The bar's middle, from the top of the window.
fn bar_middle(w: &MainWindow) -> f32 {
    let t = w.global::<Tokens>();
    H - (t.get_size_control_sm() + t.get_space_1()) / 2.0
}

/// Whether the bar is held with the pointer at `(x, y)`.
fn held_at(w: &MainWindow, bar: &BarView, x: f32, y: f32) -> bool {
    w.window().dispatch_event(WindowEvent::PointerMoved {
        position: LogicalPosition::new(x, y),
    });
    // The bar says it on its next change round.
    slint::platform::update_timers_and_animations();
    bar.held()
}

/// Where the items' box starts, just after the live state words: where the pointer
/// starts to hold the bar (the box's hover area), found by halving between the
/// window's left edge and the box's middle, to a pixel.
fn chips_left(w: &MainWindow, bar: &BarView, y: f32) -> f32 {
    let width = w
        .window()
        .size()
        .to_logical(w.window().scale_factor())
        .width;
    let (mut out, mut inn) = (0.0, width / 2.0);
    assert!(
        held_at(w, bar, inn, y),
        "the items' box spans the bar's middle"
    );
    assert!(!held_at(w, bar, out, y), "the live state words come first");
    while inn - out > 1.0 {
        let mid = (inn + out) / 2.0;
        if held_at(w, bar, mid, y) {
            inn = mid;
        } else {
            out = mid;
        }
    }
    inn
}
