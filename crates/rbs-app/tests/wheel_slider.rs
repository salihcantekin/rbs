//! One wheel gesture on a noise gate's slider in Properties moves it a bounded amount
//! and then stops (the "sticky wheel" report of 2026-12-04).

#![allow(clippy::expect_used, clippy::unwrap_used)]

use rbs_app_ui::{FilterData, FilterFieldData, PropertiesProbe, SourceData, Sources};
use slint::platform::WindowEvent;
use slint::{ComponentHandle, LogicalPosition, ModelRc, VecModel};
use std::cell::Cell;
use std::rc::Rc;

fn sources(position: f32) -> ModelRc<SourceData> {
    let field = FilterFieldData {
        label: "Open threshold".into(),
        kind: 0,
        position,
        step: 0.02,
        value_text: "-30 dB".into(),
        min: -60.0,
        max: 0.0,
        at: 0,
        ..Default::default()
    };
    let gate = FilterData {
        id: 3,
        name: "Noise gate".into(),
        enabled: true,
        known: true,
        gate: true,
        bar_label: "Input level".into(),
        close_pos: 0.4,
        open_pos: 0.5,
        fields: ModelRc::new(VecModel::from(vec![field])),
        ..Default::default()
    };
    ModelRc::new(VecModel::from(vec![SourceData {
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
        filters: ModelRc::new(VecModel::from(vec![gate])),
        selected_filter: 3,
        ..Default::default()
    }]))
}

#[test]
fn one_wheel_gesture_on_a_gate_slider_is_bounded() {
    i_slint_backend_testing::init_no_event_loop();
    let w = PropertiesProbe::new().expect("the probe window");
    let g = w.global::<Sources>();
    let previews = Rc::new(Cell::new(0u32));
    let commits = Rc::new(Cell::new(0u32));
    let p = previews.clone();
    g.on_preview_filter(move |_, _, _| p.set(p.get() + 1));
    let c = commits.clone();
    g.on_commit_filter(move |_| c.set(c.get() + 1));
    g.on_filter_levels(|_| Default::default());
    g.set_sources(sources(0.5));
    g.set_properties_source(7);
    g.set_properties_tab(2);
    w.window().set_size(slint::LogicalSize::new(380.0, 1400.0));
    w.show().expect("show");
    for _ in 0..3 {
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(40));
        slint::platform::update_timers_and_animations();
    }
    // Find the slider: scan down the panel for the spot where a wheel makes a preview.
    let mut hit = None;
    for y in (40..1380).step_by(8) {
        let at = LogicalPosition::new(190.0, y as f32);
        w.window()
            .dispatch_event(WindowEvent::PointerMoved { position: at });
        w.window().dispatch_event(WindowEvent::PointerScrolled {
            position: at,
            delta_x: 0.0,
            delta_y: 10.0,
        });
        if previews.get() > 0 {
            hit = Some(at);
            break;
        }
    }
    let _ = hit.expect("a wheel over the slider previews");
    // A burst inside one frame (the rest of a momentum tail): one step out, none yet
    // released.
    let at = hit.unwrap();
    for _ in 0..100 {
        w.window().dispatch_event(WindowEvent::PointerScrolled {
            position: at,
            delta_x: 0.0,
            delta_y: 10.0,
        });
    }
    assert_eq!(previews.get(), 1, "one step goes out at once");
    assert_eq!(commits.get(), 0);
    // Time passes with the pointer still: the burst goes out as one step, is committed
    // once, and then nothing more happens.
    for _ in 0..200 {
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(33));
        slint::platform::update_timers_and_animations();
    }
    assert_eq!(previews.get(), 2, "the burst adds up to one more step");
    assert_eq!(commits.get(), 1, "one release for the whole gesture");
    // A later gesture works again.
    w.window().dispatch_event(WindowEvent::PointerScrolled {
        position: at,
        delta_x: 0.0,
        delta_y: -10.0,
    });
    assert_eq!(previews.get(), 3);
}
