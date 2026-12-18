//! Screenshots of the adaptive bitrate switch (ADR-0090 decision 5) in Dark for the
//! owner's review: Settings › Stream with the "While live" card, the switch off and
//! on. Raw RGBA files go to `RBS_SHOTS_DIR`; this is not a check, so it is ignored and
//! run by hand:
//!
//! `RBS_SHOTS_DIR=/tmp/shots cargo nextest run --workspace -E 'package(rbs-app) & test(/adaptive_bitrate_shots/)' --run-ignored only`

#![allow(clippy::expect_used, clippy::unwrap_used)] // A tool run by hand.

use rbs_app_ui::tokens_apply::{apply_tokens, slot};
use rbs_app_ui::{Outputs, SettingsWindow, Theme, Tokens};
use rbs_ui::tokens::{Base, ThemeBody, Tokens as TokenFile};
use slint::ComponentHandle;

fn settings(file: &TokenFile, dir: &std::path::Path, on: bool, name: &str) {
    let w = SettingsWindow::new().expect("the settings window");
    let theme = file
        .resolve(&ThemeBody::new(Base::Dark))
        .expect("the theme resolves");
    let s = slot(&theme, "").expect("a slot");
    apply_tokens(
        &w.global::<Theme>(),
        &w.global::<Tokens>(),
        file,
        [s.clone(), s],
    )
    .expect("the tokens apply");
    let g = w.global::<Outputs>();
    g.set_st_form_idle(true);
    g.set_st_available(true);
    g.set_st_server("rtmp://live.example.com/app".into());
    g.set_st_key_saved(true);
    g.set_st_adaptive_bitrate(on);
    w.set_section(2);
    w.window()
        .dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged { scale_factor: 2.0 });
    w.window().set_size(slint::PhysicalSize::new(1920, 8400));
    w.show().expect("show");
    let px = w.window().take_snapshot().expect("a snapshot");
    let path = dir.join(format!("{name}-{}x{}.rgba", px.width(), px.height()));
    std::fs::write(&path, px.as_bytes()).expect("written");
    w.hide().expect("hide");
}

#[test]
#[ignore = "a tool: writes screenshots for the owner's approval"]
fn adaptive_bitrate_screenshots() {
    let dir = std::path::PathBuf::from(std::env::var_os("RBS_SHOTS_DIR").expect("RBS_SHOTS_DIR"));
    std::fs::create_dir_all(&dir).unwrap();
    let backend = i_slint_backend_testing::TestingBackend::new(
        i_slint_backend_testing::TestingBackendOptions {
            renderer_name: Some("skia".into()),
            ..Default::default()
        },
    );
    slint::platform::set_platform(Box::new(backend)).expect("the testing platform");
    let file = TokenFile::built_in().unwrap();
    settings(&file, &dir, false, "adaptive-off-dark");
    settings(&file, &dir, true, "adaptive-on-dark");
}
