//! The problem strip on the Program panel (ADR-0237 decision 6): shown only while a
//! problem is set, never on the preview scene's panel, stacked under the audio-only
//! strip, and the picture area is the whole panel again once it clears.

#![allow(clippy::expect_used)] // Tests fail by panicking.

use slint::ComponentHandle;

use rbs_app_ui::{Outputs, ProgramProbe as Probe, Studio, Tokens};

fn setup(panel: &str) -> Probe {
    i_slint_backend_testing::init_no_event_loop();
    let p = Probe::new().expect("the probe window");
    p.set_panel(panel.into());
    p.show().expect("show");
    p
}

fn set_problem(p: &Probe, tone: i32) {
    let s = p.global::<Studio>();
    s.set_problem_text("The stream is losing frames: the encoder cannot keep up.".into());
    s.set_problem_tone(tone);
    s.set_problem_more(0);
    s.set_problem_action_code(1);
}

#[test]
fn no_problem_draws_no_strip_and_keeps_the_whole_picture() {
    let p = setup("rbs.program");
    assert!(!p.get_problem_shown());
    assert_eq!(p.get_strip(), 0.0);
}

#[test]
fn a_problem_shows_the_strip_and_its_end_gives_the_picture_back() {
    let p = setup("rbs.program");
    let step = p.global::<Tokens>().get_size_control_md();
    set_problem(&p, 2);
    assert!(p.get_problem_shown());
    assert_eq!(p.get_strip(), step);
    set_problem(&p, 3);
    assert_eq!(p.get_strip(), step, "critical is the same height");
    set_problem(&p, 0);
    assert!(!p.get_problem_shown());
    assert_eq!(p.get_strip(), 0.0);
}

#[test]
fn the_preview_scene_panel_in_studio_mode_shows_no_strip() {
    let p = setup("rbs.preview");
    p.global::<Studio>().set_studio_mode(true);
    set_problem(&p, 3);
    assert!(!p.get_problem_shown());
    assert_eq!(p.get_strip(), 0.0);
}

#[test]
fn the_audio_only_strip_and_the_problem_strip_stack() {
    let p = setup("rbs.program");
    let step = p.global::<Tokens>().get_size_control_md();
    p.global::<Outputs>().set_rec_audio_only(true);
    assert_eq!(p.get_strip(), step);
    set_problem(&p, 2);
    assert_eq!(p.get_strip(), 2.0 * step);
}

#[test]
fn the_vertical_panel_shows_only_the_vertical_canvas_problem() {
    let p = setup("rbs.program?canvas=vertical");
    set_problem(&p, 2);
    assert!(!p.get_problem_shown(), "the main canvas's problem");
    let s = p.global::<Studio>();
    s.set_vertical_problem_text("Dest lost its connection. RBS is reconnecting.".into());
    s.set_vertical_problem_tone(3);
    assert!(p.get_problem_shown());
}

#[test]
fn a_panel_whose_picture_shows_in_another_window_has_no_strip() {
    // A floating Program panel says the picture is in the main window (state 4); the
    // strip goes with the picture. A closed or folded panel has no ProgramPanel at all,
    // and the app gives it no picture area (`picture_main` is `None`).
    let p = setup("rbs.program");
    set_problem(&p, 3);
    let s = p.global::<Studio>();
    s.set_preview_state(4);
    assert!(!p.get_problem_shown());
    assert_eq!(p.get_strip(), 0.0);
    s.set_preview_state(0);
    assert!(p.get_problem_shown());
}
