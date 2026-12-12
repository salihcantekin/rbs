//! The noise gate's bar in Properties tells the native meter layer (ADR-0035) that it is
//! not shown while a closed section hides it. A hidden Slint parent does not hide a
//! native layer, so without this the layer kept drawing the bars over the panel when the
//! filter's settings were folded (owner, 2026-12-04). Runs the real Properties panel in a
//! probe window and reads what the bar reports through `Sources.gate-placed`.

#![allow(clippy::expect_used)] // Tests fail by panicking.

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use rbs_app_ui::{FilterData, PropertiesProbe, Sections, SourceData, Sources};
use slint::{ComponentHandle, ModelRc, VecModel};

fn settle() {
    slint::platform::update_timers_and_animations();
}

/// The last `shown` the gate bar reported, how many reports came, and the input bar's
/// last reported y.
type Seen = Rc<RefCell<(Option<bool>, usize, f32)>>;

fn setup(audio_only: bool) -> (PropertiesProbe, Rc<RefCell<HashSet<String>>>, Seen) {
    i_slint_backend_testing::init_no_event_loop();
    let w = PropertiesProbe::new().expect("the probe window");
    let shut: Rc<RefCell<HashSet<String>>> = Rc::default();
    let s = w.global::<Sections>();
    let read = shut.clone();
    s.on_closed(move |id, _| read.borrow().contains(id.as_str()));
    let write = shut.clone();
    s.on_set_closed(move |id, closed| {
        let mut set = write.borrow_mut();
        if closed {
            set.insert(id.to_string());
        } else {
            set.remove(id.as_str());
        }
    });
    let g = w.global::<Sources>();
    let seen: Seen = Rc::default();
    let log = seen.clone();
    g.on_gate_placed(move |_, _, y, _, _, _, _, _, _, _, _, shown| {
        let mut l = log.borrow_mut();
        l.0 = Some(shown);
        l.1 += 1;
        l.2 = y;
    });
    // The main window's layer draws the bar, so Slint does not.
    g.set_gate_native(true);
    let gate = FilterData {
        id: 3,
        name: "Noise gate".into(),
        enabled: true,
        known: true,
        gate: true,
        bar_label: "Input level".into(),
        close_pos: 0.4,
        open_pos: 0.5,
        ..Default::default()
    };
    g.set_sources(ModelRc::new(VecModel::from(vec![SourceData {
        id: 7,
        name: "Mic".into(),
        kind: "Microphone".into(),
        icon: "mic".into(),
        status: "Running".into(),
        ok: true,
        audio: true,
        visible: true,
        kind_code: -1,
        places: 1,
        picture: !audio_only,
        filters: ModelRc::new(VecModel::from(vec![gate])),
        selected_filter: 3,
        ..Default::default()
    }])));
    g.set_properties_source(7);
    // Audio tab (its Filters section) for a sound-only source, Filters tab otherwise.
    g.set_properties_tab(if audio_only { 2 } else { 1 });
    w.window().set_size(slint::LogicalSize::new(380.0, 600.0));
    w.show().expect("show");
    settle();
    (w, shut, seen)
}

fn fold(w: &PropertiesProbe, id: &str, closed: bool) {
    let s = w.global::<Sections>();
    s.invoke_set_closed(id.into(), closed);
    s.set_rev(s.get_rev() + 1);
    settle();
}

#[test]
fn the_gate_bar_is_not_shown_while_its_filter_settings_are_folded() {
    let (w, _shut, seen) = setup(true);
    assert_eq!(seen.borrow().0, Some(true), "an open section shows the bar");
    fold(&w, "properties.filter-settings", true);
    assert_eq!(
        seen.borrow().0,
        Some(false),
        "a folded filter section takes the bar off the layer"
    );
    fold(&w, "properties.filter-settings", false);
    assert_eq!(
        seen.borrow().0,
        Some(true),
        "opening it brings the bar back"
    );
}

#[test]
fn the_gate_bar_is_not_shown_while_the_audio_filters_section_is_folded() {
    let (w, _shut, seen) = setup(true);
    assert_eq!(seen.borrow().0, Some(true));
    fold(&w, "properties.audio-filters", true);
    assert_eq!(
        seen.borrow().0,
        Some(false),
        "a folded outer section hides the bar too"
    );
    fold(&w, "properties.audio-filters", false);
    assert_eq!(seen.borrow().0, Some(true));
}

#[test]
fn the_gate_bar_on_the_filters_tab_follows_its_section_too() {
    let (w, _shut, seen) = setup(false);
    assert_eq!(seen.borrow().0, Some(true));
    fold(&w, "properties.filter-settings", true);
    assert_eq!(seen.borrow().0, Some(false));
}

#[test]
fn the_gate_bar_tells_its_new_place_when_properties_scrolls() {
    let (w, _shut, seen) = setup(true);
    let before = seen.borrow().2;
    // Scroll the Properties body down with the wheel, over the panel.
    w.window()
        .dispatch_event(slint::platform::WindowEvent::PointerScrolled {
            position: slint::LogicalPosition::new(190.0, 300.0),
            delta_x: 0.0,
            delta_y: -120.0,
        });
    settle();
    let after = seen.borrow().2;
    assert!(
        after < before,
        "the layer must get the bar's new place after a scroll: {before} -> {after}"
    );
}

#[test]
fn the_gate_viewport_and_bar_answer_when_asked_again_as_the_mixer_does() {
    let (w, _shut, seen) = setup(true);
    let g = w.global::<Sources>();
    let viewports: Rc<RefCell<usize>> = Rc::default();
    let count = viewports.clone();
    g.on_gate_viewport(move |_, _, _, _| *count.borrow_mut() += 1);
    let bars_before = seen.borrow().1;
    // What the bridge does after a resize, a restore or a new show (`window_drawn`).
    g.set_gate_epoch(g.get_gate_epoch().wrapping_add(1));
    settle();
    assert!(
        *viewports.borrow() > 0,
        "the Properties body tells its viewport again, as the Mixer panel does"
    );
    assert!(
        seen.borrow().1 > bars_before,
        "the bar tells its place again"
    );
}
