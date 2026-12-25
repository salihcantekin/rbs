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
    // The Filters tab, for a sound-only source as for a picture source.
    g.set_properties_tab(1);
    w.window().set_size(slint::LogicalSize::new(380.0, 600.0));
    w.show().expect("show");
    settle();
    (w, shut, seen)
}

/// Walks the item tree over the Properties body, as a redraw does: Slint makes and drops
/// the elements of an `if` only when the tree is visited.
fn walk(w: &PropertiesProbe) {
    w.window()
        .dispatch_event(slint::platform::WindowEvent::PointerMoved {
            position: slint::LogicalPosition::new(190.0, 500.0),
        });
    settle();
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

/// A sound-only source's audio filters are on the Filters tab (owner, 2026-12-25), not in
/// a section of the Audio tab. Going to the Audio tab drops the bar: the layer is told to
/// look again, and when the bridge asks every bar for its place no gate bar answers, so
/// the layer stops drawing it (`meter_bridge::relayout`). Coming back brings it again.
#[test]
fn a_sound_source_gate_bar_leaves_the_layer_with_the_filters_tab() {
    let (w, _shut, seen) = setup(true);
    assert_eq!(seen.borrow().0, Some(true), "the Filters tab shows the bar");
    let g = w.global::<Sources>();
    let relayouts: Rc<RefCell<usize>> = Rc::default();
    let count = relayouts.clone();
    g.on_gate_relayout(move || *count.borrow_mut() += 1);
    g.set_properties_tab(2);
    settle();
    assert!(
        *relayouts.borrow() > 0,
        "leaving the Filters tab asks the layer to look again"
    );
    // A redraw walks the tree, which drops the bar Slint no longer shows.
    walk(&w);
    // What the bridge does after the redraw: every bar still there tells its place.
    let before = seen.borrow().1;
    g.set_gate_epoch(g.get_gate_epoch().wrapping_add(1));
    settle();
    assert_eq!(
        seen.borrow().1,
        before,
        "no gate bar is left on the Audio tab to answer"
    );
    g.set_properties_tab(1);
    settle();
    walk(&w);
    g.set_gate_epoch(g.get_gate_epoch().wrapping_add(1));
    settle();
    assert!(
        seen.borrow().1 > before,
        "the Filters tab brings the bar back"
    );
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
    // Short enough that the Filters tab's body scrolls.
    w.window().set_size(slint::LogicalSize::new(380.0, 480.0));
    settle();
    let before = seen.borrow().2;
    // Scroll the Properties body down with the wheel, over the panel.
    w.window()
        .dispatch_event(slint::platform::WindowEvent::PointerScrolled {
            position: slint::LogicalPosition::new(190.0, 250.0),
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
