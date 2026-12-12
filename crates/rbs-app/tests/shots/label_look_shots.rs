//! Screenshots of the field labels in Properties > Transform, in Dark at scale 2, for
//! the owner's approval (CLAUDE.md rule 16).
//! Raw RGBA files go to `RBS_SHOTS_DIR`; this is not a check, so it is ignored.

#![allow(clippy::expect_used, clippy::unwrap_used)] // A tool run by hand.

use rbs_app_ui::tokens_apply::{apply_tokens, slot};
use rbs_app_ui::{PropertiesProbe, Sections, SourceData, Sources, Theme, Tokens};
use rbs_ui::tokens::{Base, ThemeBody, Tokens as TokenFile};
use slint::{ComponentHandle, ModelRc, VecModel};

fn source(crop_x: i32, crop_y: i32) -> SourceData {
    SourceData {
        id: 7,
        name: "Camera".into(),
        kind: "Camera".into(),
        icon: "camera".into(),
        ok: true,
        picture: true,
        visible: true,
        kind_code: -1,
        places: 1,
        w: 1920.0,
        h: 1080.0,
        pic_w: 1920,
        pic_h: 1080,
        crop_l: crop_x,
        crop_r: crop_x,
        crop_t: crop_y,
        crop_b: crop_y,
        item_id: 7,
        ..Default::default()
    }
}

#[test]
#[ignore = "a tool: writes screenshots for the owner's approval"]
fn label_look_screenshots() {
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
    let theme = file.resolve(&ThemeBody::new(Base::Dark)).unwrap();
    let s = slot(&theme, "").expect("a slot");
    let tag = std::env::var("RBS_SHOTS_TAG").unwrap_or_else(|_| "before".into());
    {
        let (name, src) = (tag.as_str(), source(0, 0));
        let w = PropertiesProbe::new().expect("the probe window");
        apply_tokens(
            &w.global::<Theme>(),
            &w.global::<Tokens>(),
            &file,
            [s.clone(), s.clone()],
        )
        .expect("the tokens apply");
        w.global::<Sections>().on_closed(|_, _| false);
        let g = w.global::<Sources>();
        g.set_sources(ModelRc::new(VecModel::from(vec![src])));
        g.set_properties_source(7);
        g.set_properties_tab(0);
        w.window()
            .dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged { scale_factor: 2.0 });
        w.window().set_size(slint::PhysicalSize::new(760, 2200));
        w.show().expect("show");
        let px = w.window().take_snapshot().expect("a snapshot");
        let path = dir.join(format!(
            "labels-{name}-dark-{}x{}.rgba",
            px.width(),
            px.height()
        ));
        std::fs::write(&path, px.as_bytes()).expect("written");
        w.hide().expect("hide");
    }
}
