//! The Visible area editor of the Source settings window (ADR-0204): the rectangle
//! drawn over the preview follows the numbers typed in the boxes below it, in
//! capture pixels, as it follows the mouse. Headless, on the testing backend.

#![allow(clippy::expect_used, clippy::unwrap_used)] // Test code.

use rbs_app_ui::tokens_apply::{apply_tokens, slot};
use rbs_app_ui::{Overlays, SourceSettingsData, SourceSettingsWindow, Sources, Theme, Tokens};
use rbs_ui::tokens::{Base, ThemeBody, Tokens as TokenFile};
use slint::{ComponentHandle, Model, ModelRc, VecModel};

fn display(l: i32, t: i32, r: i32, b: i32) -> SourceSettingsData {
    SourceSettingsData {
        id: 3,
        name: "Display".into(),
        kind_code: 0,
        cursor: true,
        pic_w: 3440,
        pic_h: 1440,
        cap_has: true,
        cap_l: l,
        cap_t: t,
        cap_r: r,
        cap_b: b,
        ..Default::default()
    }
}

fn open(data: SourceSettingsData) -> SourceSettingsWindow {
    let w = SourceSettingsWindow::new().expect("the window");
    let file = TokenFile::built_in().expect("the built-in tokens");
    let theme = file
        .resolve(&ThemeBody::new(Base::Dark))
        .expect("the theme resolves");
    let s = slot(&theme, "").expect("a slot");
    apply_tokens(
        &w.global::<Theme>(),
        &w.global::<Tokens>(),
        &file,
        [s.clone(), s],
    )
    .expect("the tokens apply");
    w.window().set_size(slint::LogicalSize::new(560.0, 1100.0));
    w.show().expect("show");
    // The draft copies the row when it changes, as it does when the host sends it.
    w.global::<Sources>()
        .set_source_settings(ModelRc::new(VecModel::from(vec![data])));
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::ZERO);
    w
}

fn drawn_fraction(w: &SourceSettingsWindow) -> [f32; 2] {
    let (pw, ph) = (w.get_shown_preview_w(), w.get_shown_preview_h());
    let scale = (pw / 3440.0).min(ph / 1440.0);
    [
        w.get_shown_area_w() / (3440.0 * scale),
        w.get_shown_area_h() / (1440.0 * scale),
    ]
}

fn near(got: [f32; 2], want: [f32; 2]) {
    assert!(
        (got[0] - want[0]).abs() < 0.01 && (got[1] - want[1]).abs() < 0.01,
        "drawn {got:?}, expected {want:?} of the picture"
    );
}

/// The platform is per thread, and each test runs on its own.
fn platform() {
    let backend = i_slint_backend_testing::TestingBackend::new(Default::default());
    slint::platform::set_platform(Box::new(backend)).expect("the testing platform");
}

#[test]
fn the_rectangle_shows_the_stored_edges() {
    platform();
    let w = open(display(500, 100, 500, 100));
    near(drawn_fraction(&w), [2440.0 / 3440.0, 1240.0 / 1440.0]);
}

#[test]
fn typed_edges_move_the_rectangle_in_capture_pixels() {
    platform();
    let w = open(display(0, 0, 0, 0));
    near(drawn_fraction(&w), [1.0, 1.0]);
    // What the four boxes do on a commit: one edge at a time.
    w.set_cap_l(860);
    near(drawn_fraction(&w), [2580.0 / 3440.0, 1.0]);
    w.set_cap_r(860);
    w.set_cap_t(360);
    w.set_cap_b(360);
    near(drawn_fraction(&w), [1720.0 / 3440.0, 720.0 / 1440.0]);
}

#[test]
fn a_typed_edge_past_the_picture_stops_short_of_the_opposite_edge() {
    platform();
    let w = open(display(0, 0, 3000, 0));
    // The left edge is asked for more than the picture has left.
    w.invoke_type_edge(0, 3000.0);
    assert_eq!(w.get_cap_l(), 3440 - 3000 - 1);
    near(drawn_fraction(&w), [1.0 / 3440.0, 1.0]);
}

fn click(w: &SourceSettingsWindow, x: f32, y: f32) {
    use slint::platform::{PointerEventButton, WindowEvent};
    let position = slint::LogicalPosition::new(x, y);
    w.window()
        .dispatch_event(WindowEvent::PointerMoved { position });
    w.window().dispatch_event(WindowEvent::PointerPressed {
        position,
        button: PointerEventButton::Left,
    });
    w.window().dispatch_event(WindowEvent::PointerReleased {
        position,
        button: PointerEventButton::Left,
    });
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::ZERO);
}

#[test]
fn a_dropdown_in_source_settings_closes_on_a_click_outside_and_on_a_choice() {
    platform();
    let w = open(display(0, 0, 0, 0));
    let overlays = w.global::<Overlays>();
    let tokens = w.global::<Tokens>();
    let options = ModelRc::new(VecModel::from(vec!["30 fps".into(), "60 fps".into()]));
    let open_list = || {
        overlays.invoke_open_select(
            "Frame rate".into(),
            options.clone(),
            0,
            100.0,
            100.0,
            200.0,
            30.0,
        );
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::ZERO);
    };
    open_list();
    assert!(overlays.get_select_open(), "the list opens");
    // A click far from the list and the field closes it.
    click(&w, 5.0, 5.0);
    assert!(
        !overlays.get_select_open(),
        "a click outside closes the list"
    );
    // A click on the second row chooses it and closes the list.
    open_list();
    let (pad, row) = (tokens.get_space_1(), tokens.get_size_control_md());
    click(&w, 120.0, 100.0 + 30.0 + pad + row * 1.5);
    assert!(!overlays.get_select_open(), "a choice closes the list");
    assert_eq!(overlays.get_select_result(), 1);
}

/// A picture, window list or hidden note that arrives for the same answer of the host
/// keeps the user's unsaved edits; a new answer resets them (owner, 2026-12-03: the
/// region switch turned off when "Show it and take a picture" answered).
#[test]
fn a_later_picture_keeps_the_draft_and_a_new_answer_resets_it() {
    let row = |load: i32, picture: bool| SourceSettingsData {
        cap_has: false,
        load,
        hidden: true,
        has_region_preview: picture,
        ..display(0, 0, 0, 0)
    };
    platform();
    let w = open(row(1, false));
    assert!(!w.get_cap_has());
    w.set_cap_has(true);
    let model = ModelRc::new(VecModel::from(vec![row(1, false)]));
    // The same answer, now with a picture: the switch stays on.
    w.global::<Sources>().set_source_settings(model.clone());
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::ZERO);
    model.set_row_data(0, row(1, true));
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::ZERO);
    assert!(w.get_cap_has(), "a later picture kept the draft");
    // A new answer of the host starts a new draft.
    model.set_row_data(0, row(2, true));
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::ZERO);
    assert!(!w.get_cap_has(), "a new answer resets the draft");
}

/// Everything about the area sits under the switch (owner, 2026-12-03), so choosing
/// "This scene" under it keeps the switch on: a crop starts at the whole picture,
/// and a region turned on only to get there goes back off.
#[test]
fn choosing_this_scene_under_the_switch_keeps_it_on() {
    platform();
    let w = open(SourceSettingsData {
        cap_has: false,
        has_item: true,
        load: 1,
        ..display(0, 0, 0, 0)
    });
    w.set_cap_has(true);
    w.invoke_switch_scope(1);
    assert_eq!(w.get_scope(), 1);
    assert!(
        w.get_cap_has(),
        "the crop is on, so its controls stay shown"
    );
    assert!(!w.get_alt_has(), "the empty region went back off");
    // A stored region stays when the crop is chosen.
    w.invoke_switch_scope(0);
    w.set_cap_l(100);
    w.invoke_switch_scope(1);
    assert!(w.get_cap_has() && w.get_alt_has());
}

/// A source with only this scene's crop opens on "This scene", so the switch shows
/// it on and its controls are reachable.
#[test]
fn a_crop_alone_opens_on_this_scene() {
    platform();
    let w = open(SourceSettingsData {
        cap_has: false,
        has_item: true,
        crop_l: 40,
        load: 1,
        ..display(0, 0, 0, 0)
    });
    assert_eq!(w.get_scope(), 1);
    assert!(w.get_cap_has(), "the switch shows the crop");
    assert_eq!(w.get_cap_l(), 40);
}
