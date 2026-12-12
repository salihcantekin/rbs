//! Screenshots of Application capture (ADR-0212): the Add source picker for
//! applications, the window picker with its Full screen and Not shown badges, and an
//! application's Source settings window, in Dark, for the owner's approval of the
//! visual change (CLAUDE.md rule 16). It writes raw RGBA files to `RBS_SHOTS_DIR` with
//! Skia's real pixels; it is not a check, so it is ignored and run by hand:
//!
//! `RBS_SHOTS_DIR=/tmp/shots cargo test -p rbs-app --test app_capture_shots -- --ignored`

#![allow(clippy::expect_used, clippy::unwrap_used)] // A tool run by hand.

use rbs_app_ui::tokens_apply::{apply_tokens, slot};
use rbs_app_ui::{
    Overlays, PickerProbe, PickerRow, SourceSettingsData, SourceSettingsWindow, Sources, Theme,
    Tokens,
};
use rbs_ui::tokens::{Base, ThemeBody, Tokens as TokenFile};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

/// A stand-in picture: a background in `bg` with a block of `fg` (test data).
fn picture(bg: [u8; 4], fg: [u8; 3]) -> slint::Image {
    let (w, h) = (192u32, 108u32);
    let mut px = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(w, h);
    for (i, p) in px.make_mut_slice().iter_mut().enumerate() {
        let (x, y) = (i as u32 % w, i as u32 / w);
        let inside = x > w / 5 && x < w * 3 / 4 && y > h / 5 && y < h * 4 / 5;
        *p = if inside {
            slint::Rgba8Pixel {
                r: fg[0],
                g: fg[1],
                b: fg[2],
                a: 255,
            }
        } else {
            slint::Rgba8Pixel {
                r: bg[0],
                g: bg[1],
                b: bg[2],
                a: bg[3],
            }
        };
    }
    slint::Image::from_rgba8(px)
}

/// One row: name, note, icon, picture, badge, group, action.
type Row = (
    &'static str,
    &'static str,
    &'static str,
    Option<slint::Image>,
    &'static str,
    &'static str,
    &'static str,
);

fn rows(list: Vec<Row>) -> ModelRc<PickerRow> {
    let mut bands = 0;
    let rows: Vec<PickerRow> = list
        .into_iter()
        .enumerate()
        .map(|(i, (name, note, icon, pic, badge, group, action))| {
            let row = PickerRow {
                name: name.into(),
                note: note.into(),
                index: i as i32,
                icon: icon.into(),
                has_picture: pic.is_some(),
                picture: pic.unwrap_or_default(),
                badge: badge.into(),
                badge_icon: "".into(),
                badge_accent: false,
                group: group.into(),
                groups_before: bands,
                font: "".into(),
                action: action.into(),
            };
            if !group.is_empty() {
                bands += 1;
            }
            row
        })
        .collect();
    ModelRc::new(VecModel::from(rows))
}

fn applications() -> Vec<Row> {
    // Transparent around the windows, as an application's picture is (D9).
    vec![
        (
            "Google Chrome",
            "On Studio Display",
            "windows",
            None,
            "Full screen",
            "",
            "Add Google Chrome",
        ),
        (
            "Code",
            "On Built-in Retina Display",
            "windows",
            Some(picture([0, 0, 0, 0], [86, 156, 214])),
            "",
            "",
            "Add Code",
        ),
        (
            "Notes",
            "On Built-in Retina Display",
            "windows",
            None,
            "Not shown",
            "",
            "Add Notes",
        ),
        (
            "Terminal",
            "On Studio Display",
            "windows",
            Some(picture([0, 0, 0, 0], [40, 40, 40])),
            "",
            "",
            "Add Terminal",
        ),
    ]
}

fn windows() -> Vec<Row> {
    vec![
        (
            "RBS docs",
            "1512 × 982 · Google Chrome",
            "window",
            None,
            "Full screen",
            "Google Chrome",
            "Add RBS docs",
        ),
        (
            "YouTube Studio",
            "1280 × 800 · Google Chrome",
            "window",
            Some(picture([15, 15, 15, 255], [221, 36, 118])),
            "",
            "",
            "Add window",
        ),
        (
            "Shopping list",
            "640 × 720 · Notes",
            "window",
            None,
            "Not shown",
            "Notes",
            "Add window",
        ),
    ]
}

fn picker_shot(
    file: &TokenFile,
    name: &str,
    title: &str,
    icon: &str,
    hint: &str,
    list: Vec<Row>,
    dir: &std::path::Path,
) {
    let theme = file
        .resolve(&ThemeBody::new(Base::Dark))
        .expect("the theme resolves");
    let sl = slot(&theme, "").expect("a slot");
    let w = PickerProbe::new().expect("the window");
    apply_tokens(
        &w.global::<Theme>(),
        &w.global::<Tokens>(),
        file,
        [sl.clone(), sl],
    )
    .expect("the tokens apply");
    let o = w.global::<Overlays>();
    o.set_picker_title(title.into());
    o.set_picker_icon(icon.into());
    o.set_picker_hint(hint.into());
    o.set_picker_option_label("Capture audio too".into());
    o.set_picker_option(false);
    o.set_picker_rows(rows(list));
    w.window()
        .dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged { scale_factor: 2.0 });
    w.show().expect("show");
    o.set_picker_open(true);
    w.window().take_snapshot().expect("a first frame");
    o.set_picker_current(1);
    let px = w.window().take_snapshot().expect("a snapshot");
    let path = dir.join(format!("{name}-dark-{}x{}.rgba", px.width(), px.height()));
    std::fs::write(&path, px.as_bytes()).expect("written");
    w.hide().expect("hide");
}

fn strings(v: &[&str]) -> ModelRc<SharedString> {
    ModelRc::new(VecModel::from(
        v.iter().map(|s| SharedString::from(*s)).collect::<Vec<_>>(),
    ))
}

fn settings_shot(file: &TokenFile, dir: &std::path::Path, name: &str, hidden: bool, region: bool) {
    let theme = file
        .resolve(&ThemeBody::new(Base::Dark))
        .expect("the theme resolves");
    let s = slot(&theme, "").expect("a slot");
    let w = SourceSettingsWindow::new().expect("the window");
    apply_tokens(
        &w.global::<Theme>(),
        &w.global::<Tokens>(),
        file,
        [s.clone(), s],
    )
    .expect("the tokens apply");
    let data = SourceSettingsData {
        id: 5,
        name: "Google Chrome".into(),
        // `SourceKind::ALL` order: Screen, Window, Application, Camera.
        kind_code: 2,
        rates: strings(&["15 fps", "20 fps", "24 fps", "25 fps", "30 fps", "60 fps"]),
        rate_index: 4,
        has_cursor: true,
        cursor: true,
        has_menu_bar: true,
        menu_bar: false,
        has_window_shadows: true,
        window_shadows: true,
        // On a desktop that is not shown: the note and the Show button (ADR-0212).
        hidden,
        can_show: hidden,
        // Started at the app's windows; the picture the Show button took.
        cap_has: region,
        cap_l: 200,
        cap_t: 120,
        cap_r: 400,
        cap_b: 200,
        pic_w: 1920,
        pic_h: 1080,
        has_region_preview: region,
        has_item: true,
        region_preview: picture([30, 30, 34, 255], [86, 156, 214]),
        ..Default::default()
    };
    w.global::<Sources>()
        .set_source_settings(ModelRc::new(VecModel::from(vec![data])));
    w.window().set_size(slint::LogicalSize::new(460.0, 1000.0));
    w.show().expect("show");
    let px = w.window().take_snapshot().expect("a snapshot");
    let path = dir.join(format!("{name}-dark-{}x{}.rgba", px.width(), px.height()));
    std::fs::write(&path, px.as_bytes()).expect("written");
    w.hide().expect("hide");
}

#[test]
#[ignore = "a tool: writes screenshots for the owner's approval"]
fn app_capture_screenshots() {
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
    picker_shot(
        &file,
        "picker-application",
        "Add application capture",
        "windows",
        "Choose the application to capture: all its windows, menus and pop-ups. For a single window, Window capture is lighter.",
        applications(),
        &dir,
    );
    picker_shot(
        &file,
        "picker-window-badges",
        "Add window capture",
        "window",
        "Choose the window to capture.",
        windows(),
        &dir,
    );
    settings_shot(&file, &dir, "app-settings", false, false);
    // The Show button only with Use a region on.
    settings_shot(&file, &dir, "app-settings-hidden-off", true, false);
    settings_shot(&file, &dir, "app-settings-hidden", true, true);
}
