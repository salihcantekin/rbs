//! The Mixer's clip indicator is a thin strip at the end of the level bar, not a box, and a
//! click anywhere on the meter (the bar or the strip) resets it, in rows and in columns.
//! Runs the real Mixer in the main window and clicks where the bar reports itself.

#![allow(clippy::expect_used, clippy::unwrap_used)] // Tests fail by panicking.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use rbs_app_ui::tokens_apply::{apply_tokens, slot};
use rbs_app_ui::{
    MainWindow, MeterRow, Mixer, Sections, StackData, Studio, TabData, Theme, Tokens,
};
use rbs_ui::tokens::{Base, ThemeBody, Tokens as TokenFile};
use slint::platform::{PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, ModelRc, VecModel};

fn row() -> MeterRow {
    MeterRow {
        id: 7,
        name: "Microphone".into(),
        icon: "mic".into(),
        volume: 0.8,
        volume_text: "-3.2 dB".into(),
        lo_from: 0.0,
        lo_to: 0.55,
        live: true,
        clipped: true,
        ..Default::default()
    }
}

/// Where the source's bar reported itself: x, y, width, height.
type Placed = Rc<RefCell<Option<(f32, f32, f32, f32)>>>;

fn open(orientation: i32) -> (MainWindow, Placed, Rc<Cell<usize>>) {
    i_slint_backend_testing::init_no_event_loop();
    let file = TokenFile::built_in().expect("built-in tokens");
    let theme = file
        .resolve(&ThemeBody::new(Base::Dark))
        .expect("the theme resolves");
    let s = slot(&theme, "").expect("a slot");
    let m = MainWindow::new().expect("the main window");
    apply_tokens(
        &m.global::<Theme>(),
        &m.global::<Tokens>(),
        &file,
        [s.clone(), s],
    )
    .expect("the tokens apply");
    m.global::<Sections>().set_mixer_orientation(orientation);
    m.global::<Studio>().set_state(1);
    let mx = m.global::<Mixer>();
    mx.set_meters(ModelRc::new(VecModel::from(vec![row()])));
    mx.set_meter_scenes(1);
    let placed: Placed = Rc::default();
    let seen = placed.clone();
    mx.on_meter_placed(move |key, x, y, w, h, _, shown| {
        if key == 7 && shown {
            *seen.borrow_mut() = Some((x, y, w, h));
        }
    });
    let resets = Rc::new(Cell::new(0));
    let count = resets.clone();
    mx.on_reset_clip(move |id| {
        assert_eq!(id, 7);
        count.set(count.get() + 1);
    });
    m.set_stacks(ModelRc::new(VecModel::from(vec![StackData {
        window: 0,
        stack: 0,
        x: 16.0,
        y: 48.0,
        w: 760.0,
        h: 400.0,
        tabs: ModelRc::new(VecModel::from(vec![TabData {
            id: "rbs.mixer".into(),
            title: "Mixer".into(),
            known: true,
            icon: "".into(),
        }])),
        active: 0,
        collapsed: false,
        can_collapse: true,
        can_hide: true,
        takes_drop: true,
    }])));
    m.window().set_size(slint::LogicalSize::new(820.0, 520.0));
    m.show().expect("show");
    (m, placed, resets)
}

fn click(m: &MainWindow, x: f32, y: f32) {
    let position = LogicalPosition::new(x, y);
    let w = m.window();
    w.dispatch_event(WindowEvent::PointerMoved { position });
    w.dispatch_event(WindowEvent::PointerPressed {
        position,
        button: PointerEventButton::Left,
    });
    w.dispatch_event(WindowEvent::PointerReleased {
        position,
        button: PointerEventButton::Left,
    });
}

#[test]
fn a_click_on_the_bar_or_its_end_strip_resets_the_clip_in_rows() {
    let (m, placed, resets) = open(1);
    let (x, y, w, h) = placed.borrow().expect("the bar reported itself");
    assert!(w > 0.0 && h > 0.0);
    let strip = m.global::<Tokens>().get_size_meter_clip();
    assert!(strip > 0.0, "the strip has a token size");
    click(&m, x + w / 2.0, y + h / 2.0);
    assert_eq!(resets.get(), 1, "the bar");
    // The strip lies past the bar's right end.
    click(&m, x + w + strip / 2.0, y + h / 2.0);
    assert_eq!(resets.get(), 2, "the strip");
}

#[test]
fn a_click_on_the_bar_or_its_end_strip_resets_the_clip_in_columns() {
    let (m, placed, resets) = open(2);
    let (x, y, w, h) = placed.borrow().expect("the bar reported itself");
    assert!(w > 0.0 && h > 0.0);
    let strip = m.global::<Tokens>().get_size_meter_clip();
    click(&m, x + w / 2.0, y + h / 2.0);
    assert_eq!(resets.get(), 1, "the bar");
    // The strip lies above the bar's top end.
    click(&m, x + w / 2.0, y - strip / 2.0);
    assert_eq!(resets.get(), 2, "the strip");
}
