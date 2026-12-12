//! Dark-theme screenshots of the NDI UI additions (ADR-0229, CLAUDE.md rule 16,
//! owner 2026-11-28 dark-only screenshots):
//! - Settings › General with the Third-party notices card (NDI trademark + ndi.video).
//! - Add source › NDI searchable picker (found sources and empty local-network hint).
//!
//! Run by hand:
//! `RBS_SHOTS_DIR=/tmp/ndi-shots cargo test -p rbs-app --test shots ndi_shots:: -- --ignored`

#![allow(clippy::expect_used, clippy::unwrap_used)]

use rbs_app_ui::tokens_apply::{apply_tokens, slot};
use rbs_app_ui::{Experience, Overlays, PickerProbe, PickerRow, SettingsWindow, Theme, Tokens};
use rbs_ui::tokens::{Base, ThemeBody, Tokens as TokenFile};
use slint::{ComponentHandle, ModelRc, VecModel};

fn apply_dark(file: &TokenFile, theme: &Theme<'_>, t: &Tokens<'_>) {
    let resolved = file
        .resolve(&ThemeBody::new(Base::Dark))
        .expect("the dark theme resolves");
    let s = slot(&resolved, "").expect("a slot");
    apply_tokens(theme, t, file, [s.clone(), s]).expect("the tokens apply");
}

fn save_rgba(px: &slint::SharedPixelBuffer<slint::Rgba8Pixel>, name: &str, dir: &std::path::Path) {
    let path = dir.join(format!("{name}-{}x{}.rgba", px.width(), px.height()));
    std::fs::write(&path, px.as_bytes()).expect("written");
}

fn advanced_settings_shot(file: &TokenFile, dir: &std::path::Path) {
    let w = SettingsWindow::new().expect("the settings window");
    apply_dark(file, &w.global::<Theme>(), &w.global::<Tokens>());
    let e = w.global::<Experience>();
    e.set_advanced(true);
    e.set_expert(false);
    // Section 13 is Advanced; height 1040 fits the full page including NDI Runtime.
    w.set_section(13);
    w.window().set_size(slint::LogicalSize::new(960.0, 1040.0));
    w.window()
        .dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged { scale_factor: 2.0 });
    w.show().expect("show");
    let px = w.window().take_snapshot().expect("settings snapshot");
    save_rgba(&px, "ndi-settings-advanced-dark", dir);
    w.hide().expect("hide");
}

fn picker_shot(
    file: &TokenFile,
    name: &str,
    rows: Vec<PickerRow>,
    empty_title: &str,
    empty_text: &str,
    can_retry: bool,
    dir: &std::path::Path,
) {
    let w = PickerProbe::new().expect("the picker probe window");
    apply_dark(file, &w.global::<Theme>(), &w.global::<Tokens>());
    let o = w.global::<Overlays>();
    o.set_picker_title("Add NDI".into());
    o.set_picker_icon("globe".into());
    o.set_picker_hint("Choose the NDI source on your local network.".into());
    o.set_picker_fonts(false);
    o.set_picker_looking(false);
    o.set_picker_status(if rows.is_empty() {
        "".into()
    } else {
        format!("{} NDI sources", rows.len()).into()
    });
    o.set_picker_empty_title(empty_title.into());
    o.set_picker_empty_text(empty_text.into());
    o.set_picker_can_retry(can_retry);
    o.set_picker_option_label("".into());
    o.set_picker_option(false);
    o.set_picker_rows(ModelRc::new(VecModel::from(rows)));
    w.window()
        .dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged { scale_factor: 2.0 });
    w.show().expect("show");
    o.set_picker_open(true);
    let _ = w.window().take_snapshot().expect("first frame");
    o.set_picker_current(0);
    let px = w.window().take_snapshot().expect("picker snapshot");
    save_rgba(&px, name, dir);
    w.hide().expect("hide");
}

fn ndi_row(index: i32, name: &str, note: &str, badge: &str) -> PickerRow {
    PickerRow {
        name: name.into(),
        note: note.into(),
        index,
        icon: "globe".into(),
        has_picture: false,
        picture: slint::Image::default(),
        badge: badge.into(),
        badge_icon: "".into(),
        badge_accent: false,
        group: "".into(),
        groups_before: 0,
        font: "".into(),
        action: format!("Add {name}").into(),
    }
}

#[test]
#[ignore = "a tool: writes dark-theme NDI screenshots for the owner's approval"]
fn ndi_screenshots() {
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

    advanced_settings_shot(&file, &dir);
    picker_shot(
        &file,
        "ndi-add-picker-dark",
        vec![
            ndi_row(
                0,
                "STUDIO-CAM-1 (Main Camera)",
                "192.168.1.42:5961 · Used recently",
                "",
            ),
            ndi_row(
                1,
                "MACBOOK-PRO (NDI Test Patterns)",
                "192.168.1.18:5961",
                "",
            ),
            ndi_row(2, "IPHONE-16 (NDI HX Camera)", "192.168.1.77:5962", ""),
        ],
        "",
        "",
        true,
        &dir,
    );
    picker_shot(
        &file,
        "ndi-add-picker-empty-dark",
        Vec::new(),
        "No NDI sources found",
        "Check Settings › Privacy › Local Network and allow RBS.",
        true,
        &dir,
    );
}
