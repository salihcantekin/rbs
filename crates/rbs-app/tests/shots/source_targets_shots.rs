//! Screenshots of the Source tab's target list in Properties (a window source and a
//! display source), in Dark, for the owner's approval (CLAUDE.md rule 16). Raw RGBA files
//! go to `RBS_SHOTS_DIR`; this is not a check, so it is ignored and run by hand:
//!
//! `RBS_SHOTS_DIR=/tmp/shots cargo test -p rbs-app --test source_targets_shots -- --ignored`

#![allow(clippy::expect_used, clippy::unwrap_used)] // A tool run by hand.

use rbs_app_ui::tokens_apply::{apply_tokens, slot};
use rbs_app_ui::{PropertiesProbe, SourceData, SourceTargetData, Sources, Theme, Tokens};
use rbs_ui::tokens::{Base, ThemeBody, Tokens as TokenFile};
use slint::{ComponentHandle, ModelRc, VecModel};

/// A stand-in picture (test data).
fn picture(bg: [u8; 3], fg: [u8; 3]) -> slint::Image {
    let (w, h) = (192u32, 108u32);
    let mut px = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(w, h);
    for (i, p) in px.make_mut_slice().iter_mut().enumerate() {
        let (x, y) = (i as u32 % w, i as u32 / w);
        let c = if x > w / 5 && x < w * 3 / 4 && y > h / 5 && y < h * 4 / 5 {
            fg
        } else {
            bg
        };
        *p = slint::Rgba8Pixel {
            r: c[0],
            g: c[1],
            b: c[2],
            a: 255,
        };
    }
    slint::Image::from_rgba8(px)
}

#[allow(clippy::too_many_arguments)]
fn t(
    name: &str,
    detail: &str,
    heading: &str,
    current: bool,
    pic: bool,
    badge: &str,
    note: &str,
) -> SourceTargetData {
    SourceTargetData {
        name: name.into(),
        detail: detail.into(),
        heading: heading.into(),
        current,
        has_picture: pic,
        picture: if pic {
            picture([20, 22, 30], [90, 120, 200])
        } else {
            Default::default()
        },
        wants_picture: true,
        badge: badge.into(),
        note: note.into(),
        ..Default::default()
    }
}

#[test]
#[ignore = "a tool: writes screenshots for the owner's approval"]
fn source_target_screenshots() {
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
    let theme = file
        .resolve(&ThemeBody::new(Base::Dark))
        .expect("the theme resolves");
    let s = slot(&theme, "").expect("a slot");
    let w = PropertiesProbe::new().expect("the probe window");
    apply_tokens(
        &w.global::<Theme>(),
        &w.global::<Tokens>(),
        &file,
        [s.clone(), s.clone()],
    )
    .expect("the tokens apply");
    let g = w.global::<Sources>();
    g.set_sources(ModelRc::new(VecModel::from(vec![SourceData {
        id: 7,
        name: "Finder".into(),
        kind: "Window".into(),
        icon: "window".into(),
        status: "Running".into(),
        ok: true,
        picture: true,
        visible: true,
        kind_code: 1,
        places: 1,
        ..Default::default()
    }])));
    g.set_source_targets(ModelRc::new(VecModel::from(vec![
        t("Finder", "1512 × 982 · Finder", "", true, true, "Not shown",
          "macOS shows this picture only while its desktop is shown. The picture holds until then."),
        t("Discord", "1280 × 800 · Discord", "Recent", false, true, "", ""),
        t("Google Chrome", "1512 × 982 · Google Chrome", "", false, false, "Full screen", ""),
        t("Terminal", "800 × 600 · Terminal", "", false, true, "", ""),
        t("WhatsApp", "900 × 700 · WhatsApp", "Other", false, true, "", ""),
        t("Claude", "1200 × 800 · Claude", "", false, true, "", ""),
    ])));
    g.set_properties_source(7);
    g.set_properties_tab(3);
    w.window().set_size(slint::LogicalSize::new(380.0, 1000.0));
    w.show().expect("show");
    let px = w.window().take_snapshot().expect("a snapshot");
    let path = dir.join(format!(
        "source-targets-dark-{}x{}.rgba",
        px.width(),
        px.height()
    ));
    std::fs::write(&path, px.as_bytes()).expect("written");
    w.hide().expect("hide");
}
