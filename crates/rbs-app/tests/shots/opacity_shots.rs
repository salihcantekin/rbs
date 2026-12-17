//! Screenshots of the Opacity row under Position and size in Properties' Transform tab
//! (protocol 1.155), in Dark at scale factor 2, for the owner's approval (CLAUDE.md
//! rule 16). Raw RGBA files in `RBS_SHOTS_DIR`:
//!
//! `RBS_SHOTS_DIR=/tmp/shots cargo test --workspace --test shots opacity_shots:: -- --ignored`

#![allow(clippy::expect_used, clippy::unwrap_used)] // A tool run by hand.

use rbs_app_ui::tokens_apply::{apply_tokens, slot};
use rbs_app_ui::{PropertiesProbe, Sections, SourceData, Sources, Theme, Tokens};
use rbs_ui::tokens::{Base, ThemeBody, Tokens as TokenFile};
use slint::{ComponentHandle, ModelRc, VecModel};

fn camera(opacity: f32) -> SourceData {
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
        places: 1,
        x: 1280.0,
        y: 640.0,
        w: 576.0,
        h: 324.0,
        pic_w: 1920,
        pic_h: 1080,
        opacity,
        ..Default::default()
    }
}

fn shot(file: &TokenFile, name: &str, opacity: f32, dir: &std::path::Path) {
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
    // The pinned Timed show and Source options folded, as they start.
    w.global::<Sections>()
        .on_closed(|id, _| id == "properties.timed-show" || id == "properties.options");
    let g = w.global::<Sources>();
    g.set_sources(ModelRc::new(VecModel::from(vec![camera(opacity)])));
    g.set_properties_source(7);
    g.set_properties_tab(0);
    w.window()
        .dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged { scale_factor: 2.0 });
    w.window().set_size(slint::PhysicalSize::new(680, 1400));
    w.show().expect("show");
    let px = w.window().take_snapshot().expect("a snapshot");
    let path = dir.join(format!("{name}-{}x{}.rgba", px.width(), px.height()));
    std::fs::write(&path, px.as_bytes()).expect("written");
    w.hide().expect("hide");
}

#[test]
#[ignore = "a tool: writes screenshots for the owner's approval"]
fn opacity_screenshots() {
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
    shot(&file, "opacity-full", 1.0, &dir);
    shot(&file, "opacity-60", 0.6, &dir);
}
