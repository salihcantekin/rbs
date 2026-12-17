//! The pinned sections under Properties (Timed show, Source options) open and close
//! when their header row is clicked, as every other Properties section does (owner,
//! 2026-12-17: only their chevron answered). Runs the real Properties panel in a probe
//! window and clicks the header beside the chevron, on its "Nothing on" summary.

#![allow(clippy::expect_used)] // Tests fail by panicking.

use std::cell::RefCell;
use std::rc::Rc;

use rbs_app_ui::{PropertiesProbe, Sections, SourceData, Sources};
use slint::platform::{PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, ModelRc, VecModel};

fn click(w: &PropertiesProbe, position: LogicalPosition) {
    let button = PointerEventButton::Left;
    w.window()
        .dispatch_event(WindowEvent::PointerMoved { position });
    w.window()
        .dispatch_event(WindowEvent::PointerPressed { position, button });
    w.window()
        .dispatch_event(WindowEvent::PointerReleased { position, button });
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_secs(1));
}

/// The `set-closed` calls, as `(key, closed)`.
type Calls = Rc<RefCell<Vec<(String, bool)>>>;

/// The probe with one picture source; every section starts closed, and each
/// `set-closed` call is recorded as `(key, closed)`.
fn setup() -> (PropertiesProbe, Calls) {
    i_slint_backend_testing::init_no_event_loop();
    let w = PropertiesProbe::new().expect("the probe window");
    let calls: Calls = Rc::default();
    let s = w.global::<Sections>();
    s.on_closed(|_, _| true);
    let write = calls.clone();
    s.on_set_closed(move |id, closed| write.borrow_mut().push((id.to_string(), closed)));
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
    w.window().set_size(slint::LogicalSize::new(380.0, 700.0));
    w.show().expect("show");
    slint::platform::update_timers_and_animations();
    (w, calls)
}

#[test]
fn clicking_a_pinned_section_header_opens_it() {
    let (w, calls) = setup();
    // Up the left side of the panel from the bottom, where the pinned sections are, where a header shows its title, never its
    // chevron: some click must open each pinned section.
    let size = w.window().size();
    let (width, height) = (size.width as f32, size.height as f32);
    for key in ["properties.timed-show", "properties.options"] {
        let opened = (0..(height as i32 / 4))
            .map(|i| LogicalPosition::new(width / 8.0, height - i as f32 * 4.0))
            .any(|at| {
                calls.borrow_mut().clear();
                click(&w, at);
                calls.borrow().iter().any(|(k, closed)| k == key && !closed)
            });
        assert!(opened, "no click on the {key} header opened it");
    }
}
