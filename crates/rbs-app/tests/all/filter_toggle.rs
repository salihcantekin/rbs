//! Turning a filter off in Properties' Filters tab closes its open settings, and turning
//! it on opens them (owner, 2026-12-17). Runs the real Properties panel in a probe
//! window and clicks the rows' checkboxes.

#![allow(clippy::expect_used, clippy::unwrap_used)] // Tests fail by panicking.

use std::cell::RefCell;
use std::rc::Rc;

use rbs_app_ui::{FilterData, PropertiesProbe, SourceData, Sources};
use slint::platform::{PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, Model, ModelRc, VecModel};

fn filter(id: i32, name: &str) -> FilterData {
    FilterData {
        id,
        name: name.into(),
        enabled: true,
        known: true,
        ..Default::default()
    }
}

/// The calls the panel made: `select <source> <filter>` and `enable <filter> <on>`.
fn probe(selected: i32) -> (PropertiesProbe, Rc<RefCell<Vec<String>>>) {
    i_slint_backend_testing::init_no_event_loop();
    let w = PropertiesProbe::new().expect("the probe window");
    let g = w.global::<Sources>();
    let calls: Rc<RefCell<Vec<String>>> = Rc::default();
    let c = calls.clone();
    g.on_select_filter(move |s, f| c.borrow_mut().push(format!("select {s} {f}")));
    let c = calls.clone();
    g.on_set_filter_enabled(move |f, on| c.borrow_mut().push(format!("enable {f} {on}")));
    g.on_filter_levels(|_| Default::default());
    g.set_sources(ModelRc::new(VecModel::from(vec![SourceData {
        id: 7,
        name: "Camera".into(),
        kind: "Camera".into(),
        icon: "camera".into(),
        ok: true,
        picture: true,
        visible: true,
        kind_code: -1,
        places: 1,
        filters: ModelRc::new(VecModel::from(vec![
            filter(3, "Blur"),
            filter(4, "Sharpen"),
        ])),
        selected_filter: selected,
        ..Default::default()
    }])));
    g.set_properties_source(7);
    g.set_properties_tab(1);
    w.window().set_size(slint::LogicalSize::new(380.0, 900.0));
    w.show().expect("show");
    settle(&w);
    (w, calls)
}

/// Runs the timers and lays the window out again, which is when Slint adds the `if`
/// parts of a tab (as in `properties_search`).
fn settle(w: &PropertiesProbe) {
    slint::platform::update_timers_and_animations();
    let size = w.window().size();
    w.window()
        .set_size(slint::PhysicalSize::new(size.width + 1, size.height));
    w.window().set_size(size);
    slint::platform::update_timers_and_animations();
}

/// Clicks down the left edge of the Filters tab below the tabs and the search field
/// (a click on a tab would switch tabs), where each row's checkbox sits, and
/// returns the calls of the `nth` (0 first) click that turned a filter on or off. Calls
/// of other clicks (a row's name selects it) are dropped.
fn toggle(w: &PropertiesProbe, calls: &Rc<RefCell<Vec<String>>>, nth: usize) -> Vec<String> {
    let mut hits = 0;
    let mut y = 140.0_f32;
    while y < 600.0 {
        for x in (16..48).step_by(4) {
            calls.borrow_mut().clear();
            let at = LogicalPosition::new(x as f32, y);
            let window = w.window();
            window.dispatch_event(WindowEvent::PointerMoved { position: at });
            window.dispatch_event(WindowEvent::PointerPressed {
                position: at,
                button: PointerEventButton::Left,
            });
            window.dispatch_event(WindowEvent::PointerReleased {
                position: at,
                button: PointerEventButton::Left,
            });
            if calls.borrow().iter().any(|c| c.starts_with("enable")) {
                if hits == nth {
                    return calls.borrow().clone();
                }
                hits += 1;
                // Past this checkbox, on to the next row.
                y += 24.0;
                break;
            }
        }
        y += 4.0;
    }
    panic!("no checkbox number {nth} on the Filters tab");
}

#[test]
fn turning_the_open_filter_off_closes_its_settings() {
    let (w, calls) = probe(3);
    assert_eq!(toggle(&w, &calls, 0), ["select 7 -1", "enable 3 false"]);
}

#[test]
fn turning_another_filter_off_leaves_the_open_settings() {
    let (w, calls) = probe(3);
    assert_eq!(toggle(&w, &calls, 1), ["enable 4 false"]);
}

#[test]
fn turning_a_filter_on_opens_its_settings() {
    let (w, calls) = probe(-1);
    // The probe's rows say enabled; set Sharpen off first so the toggle turns it on.
    let g = w.global::<Sources>();
    let mut s = g.get_sources().row_data(0).unwrap();
    s.filters = ModelRc::new(VecModel::from(vec![
        filter(3, "Blur"),
        FilterData {
            enabled: false,
            ..filter(4, "Sharpen")
        },
    ]));
    g.set_sources(ModelRc::new(VecModel::from(vec![s])));
    settle(&w);
    assert_eq!(toggle(&w, &calls, 1), ["select 7 4", "enable 4 true"]);
}
