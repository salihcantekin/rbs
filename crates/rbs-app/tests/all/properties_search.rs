//! The Properties search field: a section whose title answers the text opens and is
//! scrolled to. Runs the real Properties panel in a probe window; the match is the
//! rule `section_keys::matches` states (every word of the query is in the title).

#![allow(clippy::expect_used)] // Tests fail by panicking.

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use rbs_app_ui::{PropertiesProbe, Sections, SourceData, Sources};
use slint::{ComponentHandle, ModelRc, VecModel};

/// Runs the timers and lays the window out again, which is when Slint adds and removes
/// the `if` parts of a tab.
fn settle(w: &PropertiesProbe) {
    slint::platform::update_timers_and_animations();
    let size = w.window().size();
    w.window()
        .set_size(slint::PhysicalSize::new(size.width + 1, size.height));
    w.window().set_size(size);
    slint::platform::update_timers_and_animations();
}

fn setup() -> (PropertiesProbe, Rc<RefCell<HashSet<String>>>) {
    i_slint_backend_testing::init_no_event_loop();
    let w = PropertiesProbe::new().expect("the probe window");
    // Every section starts folded.
    let shut: Rc<RefCell<HashSet<String>>> = Rc::default();
    let s = w.global::<Sections>();
    let read = shut.clone();
    s.on_closed(move |id, _| !read.borrow().contains(&format!("open:{id}")));
    let write = shut.clone();
    s.on_set_closed(move |id, closed| {
        let mut set = write.borrow_mut();
        if closed {
            set.remove(&format!("open:{id}"));
        } else {
            set.insert(format!("open:{id}"));
        }
    });
    s.on_props_matches(|_id, title, query| {
        let t = title.to_lowercase();
        let mut words = query.split_whitespace().peekable();
        words.peek().is_some() && words.all(|w| t.contains(&w.to_lowercase()))
    });
    let g = w.global::<Sources>();
    g.set_sources(ModelRc::new(VecModel::from(vec![SourceData {
        id: 7,
        name: "Camera".into(),
        kind: "Camera".into(),
        icon: "camera".into(),
        status: "Running".into(),
        ok: true,
        picture: true,
        visible: true,
        kind_code: -1,
        places: 1,
        ..Default::default()
    }])));
    g.set_properties_source(7);
    g.set_properties_tab(0);
    w.window().set_size(slint::LogicalSize::new(380.0, 600.0));
    w.show().expect("show");
    settle(&w);
    (w, shut)
}

#[test]
fn typing_a_section_name_opens_that_section_and_asks_to_scroll() {
    let (w, open) = setup();
    let g = w.global::<Sources>();
    let before = g.get_look_anchor_serial();
    g.set_props_found_y(100000.0);
    g.set_props_query("crop".into());
    settle(&w);
    assert!(
        open.borrow().contains("open:properties.crop"),
        "the Crop section did not open: {:?}",
        open.borrow()
    );
    assert!(g.get_look_anchor_serial() > before, "no scroll was asked");
}

#[test]
fn typing_shape_opens_shape_and_border() {
    let (w, open) = setup();
    let g = w.global::<Sources>();
    g.set_props_found_y(100000.0);
    for q in ["s", "sh", "sha", "shap", "shape"] {
        g.set_props_query(q.into());
        settle(&w);
    }
    assert!(
        open.borrow().contains("open:properties.shape"),
        "Shape and border did not open: {:?}",
        open.borrow()
    );
}
