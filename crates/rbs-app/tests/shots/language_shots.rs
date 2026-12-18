//! Screenshots of Settings › General with the Language row (ADR-0273 decision 6) in
//! Dark, for the owner's approval of the change to the Experience card (CLAUDE.md
//! rule 16). Raw RGBA files go to `RBS_SHOTS_DIR`; this is not a check, so it is
//! ignored and run by hand:
//! `RBS_SHOTS_DIR=... cargo test --workspace --test shots language_shots:: -- --ignored`

#![allow(clippy::expect_used, clippy::unwrap_used)] // A tool run by hand.

use rbs_app_ui::tokens_apply::{apply_tokens, slot};
use rbs_app_ui::{SettingsWindow, Studio, Theme, Tokens};
use rbs_ui::tokens::{Base, ThemeBody, Tokens as TokenFile};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

fn page(file: &TokenFile, name: &str, index: i32, dir: &std::path::Path) {
    let w = SettingsWindow::new().expect("the settings window");
    let resolved = file
        .resolve(&ThemeBody::new(Base::Dark))
        .expect("the theme resolves");
    let s = slot(&resolved, "").expect("a slot");
    apply_tokens(
        &w.global::<Theme>(),
        &w.global::<Tokens>(),
        file,
        [s.clone(), s],
    )
    .unwrap();
    let g = w.global::<Studio>();
    let options: Vec<SharedString> = [
        "Use the system language (Türkçe)",
        "English",
        "Türkçe",
        "More languages…",
    ]
    .into_iter()
    .map(Into::into)
    .collect();
    g.set_language_options(ModelRc::new(VecModel::from(options)));
    g.set_language_index(index);
    w.set_section(4);
    // Twice the pixels, as on a Retina or 200% screen; the whole page is tall.
    w.window()
        .dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged { scale_factor: 2.0 });
    w.window().set_size(slint::PhysicalSize::new(1920, 5600));
    w.show().expect("show");
    let px = w.window().take_snapshot().expect("a snapshot");
    let path = dir.join(format!("{name}-{}x{}.rgba", px.width(), px.height()));
    std::fs::write(&path, px.as_bytes()).expect("written");
    w.hide().expect("hide");
}

#[test]
#[ignore = "a tool: writes screenshots for the owner's approval"]
fn language_screenshots() {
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
    page(&file, "dark-1-system", 0, &dir);
    page(&file, "dark-2-turkish", 2, &dir);
}
