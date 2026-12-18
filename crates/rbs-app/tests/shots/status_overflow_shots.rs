//! Screenshots of the status bar's "+N" overflow pill and its popover (ADR-0254), in
//! Dark at twice the pixels, for the owner's approval (CLAUDE.md rule 16). Raw RGBA
//! files go to `RBS_SHOTS_DIR`; this is not a check, so it is ignored and run by hand:
//!
//! `RBS_SHOTS_DIR=/tmp/shots cargo nextest run --workspace --run-ignored only -E 'test(status_overflow_screenshots)'`

#![allow(clippy::expect_used, clippy::unwrap_used)] // A tool run by hand.

use rbs_app::status_bar_view::BarView;
use rbs_app_ui::tokens_apply::{apply_tokens, slot};
use rbs_app_ui::{MainWindow, Outputs, Overlays, Shell, Studio, Theme, Tokens};
use rbs_ui::status_bar::{Class, StatusItem};
use rbs_ui::tokens::{Base, ThemeBody, Tokens as TokenFile};
use slint::ComponentHandle;

/// The bar's items as the app publishes them: a saved note (or a failed recording's
/// error), the stream's note, the guest chip, Automation paused and the virtual camera.
fn items(error: bool) -> Vec<StatusItem> {
    let rec = if error {
        StatusItem::new(
            "rec-note",
            Class::Error,
            "The recording did not start: the disk is full.",
        )
        .named("Recording")
    } else {
        StatusItem::new(
            "rec-note",
            Class::Info,
            "Saved Recording 2026-12-15 15-40-02.mp4",
        )
        .named("Recording")
        .icon("folder")
        .tip("/Users/macsc/Movies/RBS/Recording 2026-12-15 15-40-02.mp4")
        .actionable(true)
        .transient(true)
    };
    vec![
        rec,
        StatusItem::new(
            "stream",
            Class::Info,
            "The stream ended before it reached the server.",
        )
        .named("Stream")
        .transient(true),
        StatusItem::new("guests", Class::Control, "2 guests")
            .named("Guests")
            .icon("link")
            .tip("Open the guest settings")
            .actionable(true),
        StatusItem::new("automation", Class::Control, "Automation paused")
            .named("Automation")
            .value("Paused")
            .icon("pause")
            .tip("Resume the rules in the Automation panel")
            .actionable(true),
        StatusItem::new(
            "vcam",
            Class::Info,
            "Virtual camera on: 1920 x 1080 at 30 fps.",
        )
        .named("Virtual camera")
        .value("On")
        .icon("camera"),
    ]
}

fn shot(
    file: &TokenFile,
    width: f32,
    popover: bool,
    error: bool,
    name: &str,
    dir: &std::path::Path,
) {
    let w = MainWindow::new().expect("the main window");
    let theme = file.resolve(&ThemeBody::new(Base::Dark)).expect("theme");
    let s = slot(&theme, "").expect("a slot");
    apply_tokens(
        &w.global::<Theme>(),
        &w.global::<Tokens>(),
        file,
        [s.clone(), s],
    )
    .expect("the tokens apply");
    // A recording that just failed, a stream that ended, and the usual extras.
    let sh = w.global::<Shell>();
    sh.set_streaming(true);
    let o = w.global::<Outputs>();
    o.set_vcam_shown(true);
    o.set_vcam_on(true);
    o.set_canvas_label("1920 × 1080".into());
    let bar = BarView::install(&w);
    for item in items(error) {
        bar.set(&item.id.clone(), Some(item));
    }
    bar.flush();
    w.global::<Studio>().set_profile_name("Default".into());
    w.global::<Studio>().set_collection_name("Show".into());
    w.window()
        .dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged { scale_factor: 2.0 });
    w.window()
        .set_size(slint::PhysicalSize::new((width * 2.0) as u32, 1440));
    w.show().expect("show");
    let _ = w.window().take_snapshot(); // a first frame lays the bar out
    slint::platform::update_timers_and_animations(); // the items are placed
    let _ = w.window().take_snapshot();
    if popover {
        let ov = w.global::<Overlays>();
        ov.set_more_x(width - 420.0);
        ov.set_more_y(720.0 - 28.0);
        ov.set_more_w(40.0);
        ov.set_more_h(24.0);
        ov.set_more_open(true);
    }
    let px = w.window().take_snapshot().expect("a snapshot");
    let path = dir.join(format!("{name}-{}x{}.rgba", px.width(), px.height()));
    std::fs::write(path, px.as_bytes()).expect("written");
    w.hide().expect("hide");
}

#[test]
#[ignore = "a tool: writes screenshots for the owner's approval"]
fn status_overflow_screenshots() {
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
    shot(&file, 1900.0, false, false, "status-wide-dark", &dir);
    shot(&file, 1000.0, false, false, "status-narrow-dark", &dir);
    shot(&file, 1000.0, true, false, "status-popover-dark", &dir);
    shot(&file, 1900.0, false, true, "status-error-dark", &dir);
}
