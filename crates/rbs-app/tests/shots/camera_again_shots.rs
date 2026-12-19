//! Screenshot of the notice after Add source placed a camera's source again ("one
//! running source per camera"), in Dark, for the owner's approval (CLAUDE.md rule 16).
//! Raw RGBA files go to `RBS_SHOTS_DIR`; this is not a check, so it is ignored and run
//! by hand.

#![allow(clippy::expect_used, clippy::unwrap_used)] // A tool run by hand.

use rbs_app_ui::tokens_apply::{apply_tokens, slot};
use rbs_app_ui::{MainWindow, Shell, Theme, Tokens};
use rbs_ui::text::{Message, show};
use rbs_ui::tokens::{Base, ThemeBody, Tokens as TokenFile};
use slint::ComponentHandle;

fn save(px: &slint::SharedPixelBuffer<slint::Rgba8Pixel>, dir: &std::path::Path, name: &str) {
    let path = dir.join(format!("{name}-dark-{}x{}.rgba", px.width(), px.height()));
    std::fs::write(&path, px.as_bytes()).expect("written");
}

#[test]
#[ignore = "a tool: writes screenshots for the owner's approval"]
fn camera_again_screenshots() {
    let dir = std::path::PathBuf::from(std::env::var_os("RBS_SHOTS_DIR").expect("RBS_SHOTS_DIR"));
    std::fs::create_dir_all(&dir).unwrap();
    let backend = i_slint_backend_testing::TestingBackend::new(
        i_slint_backend_testing::TestingBackendOptions {
            renderer_name: Some("skia".into()),
            mock_time: true,
            ..Default::default()
        },
    );
    slint::platform::set_platform(Box::new(backend)).expect("the testing platform");
    let file = TokenFile::built_in().unwrap();
    let theme = file.resolve(&ThemeBody::new(Base::Dark)).unwrap();
    let s = slot(&theme, "").unwrap();

    // The notice on the error bar (its notice kind, 3).
    let w = MainWindow::new().unwrap();
    apply_tokens(
        &w.global::<Theme>(),
        &w.global::<Tokens>(),
        &file,
        [s.clone(), s],
    )
    .unwrap();
    let g = w.global::<Shell>();
    g.set_error_detail(show(&Message::app_sn_camera_placed_again("BRIO")).into());
    g.set_error_kind(3);
    g.set_error_generation(1);
    w.window()
        .dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged { scale_factor: 2.0 });
    w.window().set_size(slint::LogicalSize::new(1280.0, 200.0));
    w.show().unwrap();
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(1000));
    save(
        &w.window().take_snapshot().unwrap(),
        &dir,
        "placed-again-notice",
    );
    w.hide().unwrap();
}
