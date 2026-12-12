//! Screenshots of the Settings window at its first size and on a short screen, scrolled
//! to the end of a long section, for the window-fit change (owner 2026-12-11, design
//! system "Window size and the screen"). It writes raw RGBA files to `RBS_SHOTS_DIR`
//! with Skia's real pixels; it is not a check, so it is ignored and run by hand:
//!
//! `RBS_SHOTS_DIR=/tmp/shots cargo test -p rbs-app --test shots window_fit_shots:: -- --ignored`

#![allow(clippy::expect_used, clippy::unwrap_used)] // A tool run by hand.

use rbs_app_ui::tokens_apply::{apply_tokens, slot};
use rbs_app_ui::{Experience, SettingsWindow, Theme, Tokens};
use rbs_ui::tokens::{Base, ThemeBody, Tokens as TokenFile};
use slint::ComponentHandle;
use slint::platform::WindowEvent;

fn save(w: &slint::Window, dir: &std::path::Path, name: &str) {
    let px = w.take_snapshot().expect("a snapshot");
    let path = dir.join(format!("{name}-{}x{}.rgba", px.width(), px.height()));
    std::fs::write(&path, px.as_bytes()).expect("written");
}

/// Wheel turns over `(x, y)`, enough to reach the end of any page.
fn scroll_to_end(w: &slint::Window, x: f32, y: f32) {
    for _ in 0..200 {
        w.dispatch_event(WindowEvent::PointerScrolled {
            position: slint::LogicalPosition::new(x, y),
            delta_x: 0.0,
            delta_y: -120.0,
        });
    }
}

#[test]
#[ignore = "a screenshot tool run by hand"]
fn settings_window_fit_screenshots() {
    let dir = std::path::PathBuf::from(std::env::var("RBS_SHOTS_DIR").expect("RBS_SHOTS_DIR"));
    std::fs::create_dir_all(&dir).expect("the folder");
    let backend = i_slint_backend_testing::TestingBackend::new(
        i_slint_backend_testing::TestingBackendOptions {
            renderer_name: Some("skia".into()),
            ..Default::default()
        },
    );
    slint::platform::set_platform(Box::new(backend)).expect("the testing platform");
    let file = TokenFile::built_in().expect("the built-in tokens");
    let theme = file
        .resolve(&ThemeBody::new(Base::Dark))
        .expect("the theme resolves");
    let s = slot(&theme, "").expect("a slot");
    for (name, section, h) in [
        ("recording-end", 1, 680.0),
        ("general-end", 4, 680.0),
        ("audio-end-short", 9, 520.0),
    ] {
        let w = SettingsWindow::new().expect("the window");
        apply_tokens(
            &w.global::<Theme>(),
            &w.global::<Tokens>(),
            &file,
            [s.clone(), s.clone()],
        )
        .expect("the tokens apply");
        w.global::<Experience>().set_guests(true);
        w.set_section(section);
        w.window().set_size(slint::LogicalSize::new(920.0, h));
        w.show().expect("show");
        scroll_to_end(w.window(), 600.0, h / 2.0);
        // The section list too, on the short window.
        scroll_to_end(w.window(), 100.0, h - 40.0);
        save(w.window(), &dir, &format!("settings-{name}-dark"));
        w.hide().expect("hide");
    }
}
