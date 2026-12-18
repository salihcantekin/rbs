//! Screenshots of the Zoom row of the Source settings Visible area card (ADR-0242
//! decision 4, Everywhere only), in Dark, for the owner's approval of the visual change
//! (CLAUDE.md rule 16). Writes raw RGBA files to `RBS_SHOTS_DIR`; run by hand:
//!
//! `RBS_SHOTS_DIR=/tmp/shots cargo test -p rbs-app --test shots region_zoom_shots:: -- --ignored`

#![allow(clippy::expect_used, clippy::unwrap_used)] // A tool run by hand.

use rbs_app_ui::tokens_apply::{apply_tokens, slot};
use rbs_app_ui::{
    SourceSettingsData, SourceSettingsWindow, Sources, Theme, Tokens, WindowAreaData,
};
use rbs_ui::tokens::{Base, ThemeBody, Tokens as TokenFile};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

/// A stand-in desktop: a dark background with two lighter windows (test data).
fn desktop() -> slint::Image {
    let (w, h) = (384u32, 216u32);
    let mut px = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(w, h);
    for (i, p) in px.make_mut_slice().iter_mut().enumerate() {
        let (x, y) = (i as u32 % w, i as u32 / w);
        let a = x > 20 && x < 200 && y > 20 && y < 150;
        let b = x > 170 && x < 360 && y > 70 && y < 200;
        let (r, g, bl) = if b {
            (86, 156, 214)
        } else if a {
            (200, 120, 60)
        } else {
            (30, 30, 34)
        };
        *p = slint::Rgba8Pixel {
            r,
            g,
            b: bl,
            a: 255,
        };
    }
    slint::Image::from_rgba8(px)
}

fn install_zoom(s: &Sources<'_>) {
    s.on_area_zoom(|pw, ph, aspect, factor, cx, cy| {
        let (pw, ph) = (pw as u32, ph as u32);
        let base = [0, 0, pw, ph];
        let aspect = if aspect > 0.0 {
            f64::from(aspect)
        } else {
            rbs_scene::zoom_aspect(base, None).unwrap()
        };
        let view = rbs_scene::ZoomView {
            factor,
            centre: [cx, cy],
        };
        let (rect, _) = rbs_scene::zoom_rect(base, aspect, view).unwrap();
        let c = rbs_scene::zoom_insets((pw, ph), base, rect).unwrap_or_default();
        let v = [c.left, c.top, c.right, c.bottom].map(|v| v as i32);
        ModelRc::new(VecModel::from(v.to_vec()))
    });
    s.on_area_zoom_of(|pw, ph, l, t, r, b| {
        let base = [0, 0, pw as u32, ph as u32];
        let rect = [l as u32, t as u32, (pw - l - r) as u32, (ph - t - b) as u32];
        let aspect = rbs_scene::zoom_aspect(base, Some(rect)).unwrap();
        rbs_scene::zoom_of(base, aspect, rect).factor
    });
}

fn shot(file: &TokenFile, dir: &std::path::Path, name: &str, insets: [i32; 4], cap_has: bool) {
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
    install_zoom(&w.global::<Sources>());
    let windows = vec![
        WindowAreaData {
            label: "Notes · Shopping list".into(),
            x: 160,
            y: 160,
            w: 1440,
            h: 1040,
        },
        WindowAreaData {
            label: "Google Chrome · RBS docs".into(),
            x: 1360,
            y: 560,
            w: 1520,
            h: 1040,
        },
    ];
    let labels: Vec<SharedString> = windows.iter().map(|w| w.label.clone()).collect();
    let data = SourceSettingsData {
        id: 3,
        name: "Display 1".into(),
        kind_code: 0,
        load: 1,
        rates: ModelRc::new(VecModel::from(vec![
            SharedString::from("30 fps"),
            "60 fps".into(),
        ])),
        rate_index: 1,
        has_cursor: true,
        cursor: true,
        has_windows: true,
        windows: ModelRc::new(VecModel::from(windows)),
        window_labels: ModelRc::new(VecModel::from(labels)),
        cap_has,
        cap_l: insets[0],
        cap_t: insets[1],
        cap_r: insets[2],
        cap_b: insets[3],
        pic_w: 3072,
        pic_h: 1728,
        has_region_preview: true,
        region_preview: desktop(),
        has_item: true,
        ..Default::default()
    };
    w.global::<Sources>()
        .set_source_settings(ModelRc::new(VecModel::from(vec![data])));
    w.window()
        .dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged { scale_factor: 2.0 });
    w.window().set_size(slint::PhysicalSize::new(920, 3000));
    w.show().expect("show");
    w.window().take_snapshot().expect("a first frame");
    let px = w.window().take_snapshot().expect("a snapshot");
    let path = dir.join(format!("{name}-dark-{}x{}.rgba", px.width(), px.height()));
    std::fs::write(&path, px.as_bytes()).expect("written");
    w.hide().expect("hide");
}

#[test]
#[ignore = "a tool: writes screenshots for the owner's approval"]
fn region_zoom_screenshots() {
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
    // Use a region on, whole picture: Zoom at 1x.
    shot(&file, &dir, "region-zoom-1x", [0, 0, 0, 0], true);
    // 2x around a point right of centre.
    shot(&file, &dir, "region-zoom-2x", [1036, 432, 500, 432], true);
}
