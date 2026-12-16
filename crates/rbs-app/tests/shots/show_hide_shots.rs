//! Screenshots of Show and hide moved out of Timed show (ADR-0252, owner 2026-12-16):
//! the Transform tab with its new Show and hide section, and the pinned Timed show and
//! Source options sections with their stronger headers, in Dark at scale factor 2, for
//! the owner's approval (CLAUDE.md rule 16). Raw RGBA files in `RBS_SHOTS_DIR`:
//!
//! `RBS_SHOTS_DIR=/tmp/shots cargo test --workspace --test shots show_hide_shots:: -- --ignored`

#![allow(clippy::expect_used, clippy::unwrap_used)] // A tool run by hand.

use rbs_app_ui::tokens_apply::{apply_tokens, slot};
use rbs_app_ui::{
    Experience, PropertiesProbe, Sections, SourceData, Sources, Studio, Theme, Tokens,
};
use rbs_ui::tokens::{Base, ThemeBody, Tokens as TokenFile};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

fn strings(v: &[&str]) -> ModelRc<SharedString> {
    ModelRc::new(VecModel::from(
        v.iter().map(|s| SharedString::from(*s)).collect::<Vec<_>>(),
    ))
}

fn camera() -> SourceData {
    SourceData {
        id: 7,
        item_id: 7,
        name: "MacBook Pro Camera".into(),
        kind: "Camera".into(),
        icon: "camera".into(),
        ok: true,
        picture: true,
        visible: true,
        kind_code: -1,
        places: 2,
        w: 1920.0,
        h: 1080.0,
        pic_w: 1920,
        pic_h: 1080,
        show_in_kind: 1,
        show_in_ms: 300,
        show_out_kind: 2,
        show_out_ms: 400,
        show_out_dir: 1,
        ..Default::default()
    }
}

fn shot(file: &TokenFile, name: &str, open: &'static [&'static str], dir: &std::path::Path) {
    let theme = file
        .resolve(&ThemeBody::new(Base::Dark))
        .expect("the theme resolves");
    let s = slot(&theme, "").expect("a slot");
    let w = PropertiesProbe::new().expect("the probe window");
    apply_tokens(
        &w.global::<Theme>(),
        &w.global::<Tokens>(),
        file,
        [s.clone(), s],
    )
    .expect("the tokens apply");
    w.global::<Sections>()
        .on_closed(move |id, _| !open.contains(&id.as_str()));
    // The Standard level, as in the owner's screenshot: no easing rows.
    w.global::<Experience>().set_expert(false);
    let st = w.global::<Studio>();
    st.set_show_motion_options(strings(&["Cut", "Fade", "Slide", "Zoom"]));
    st.set_show_motion_slide(2);
    st.set_swipe_direction_options(strings(&["Left", "Right", "Up", "Down"]));
    st.set_easing_options(strings(&["Linear", "Ease in", "Ease out", "Ease in-out"]));
    let g = w.global::<Sources>();
    g.set_sources(ModelRc::new(VecModel::from(vec![camera()])));
    g.set_properties_source(7);
    g.set_properties_tab(0);
    w.window()
        .dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged { scale_factor: 2.0 });
    w.window().set_size(slint::PhysicalSize::new(680, 1800));
    w.show().expect("show");
    let px = w.window().take_snapshot().expect("a snapshot");
    let path = dir.join(format!("{name}-{}x{}.rgba", px.width(), px.height()));
    std::fs::write(&path, px.as_bytes()).expect("written");
    w.hide().expect("hide");
}

#[test]
#[ignore = "a tool: writes screenshots for the owner's approval"]
fn show_hide_screenshots() {
    let dir = std::path::PathBuf::from(std::env::var_os("RBS_SHOTS_DIR").expect("RBS_SHOTS_DIR"));
    std::fs::create_dir_all(&dir).expect("the shots folder");
    let backend = i_slint_backend_testing::TestingBackend::new(
        i_slint_backend_testing::TestingBackendOptions {
            renderer_name: Some("skia".into()),
            ..Default::default()
        },
    );
    slint::platform::set_platform(Box::new(backend)).expect("the testing platform");
    let file = TokenFile::built_in().expect("the built-in tokens");
    // Show and hide open on the Transform tab, the pinned sections open as in the owner's
    // screenshot.
    shot(
        &file,
        "show-hide-open",
        &[
            "properties.show-hide",
            "properties.timed-show",
            "properties.options",
        ],
        &dir,
    );
    // Everything closed: the headers alone.
    shot(&file, "all-closed", &[], &dir);
}
