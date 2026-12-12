//! Screenshots of a source that is not running, in Dark at scale factor 2, for the
//! owner's approval (CLAUDE.md rule 16): the Source tab's status in a notice and the
//! Sources list row with only its warning mark. Raw RGBA files go to `RBS_SHOTS_DIR`;
//! this is not a check, so it is ignored and run by hand.

#![allow(clippy::expect_used, clippy::unwrap_used)] // A tool run by hand.

use rbs_app_ui::tokens_apply::{apply_tokens, slot};
use rbs_app_ui::{PropertiesProbe, SourceData, Sources, SourcesProbe, Theme, Tokens};
use rbs_ui::tokens::{Base, ThemeBody, Tokens as TokenFile};
use slint::{ComponentHandle, ModelRc, VecModel};

fn source() -> SourceData {
    SourceData {
        id: 7,
        name: "Guest Mac".into(),
        kind: "Guest".into(),
        icon: "window".into(),
        status: "Not connected. Connect it in Properties or Settings › Guests.".into(),
        ok: false,
        picture: true,
        visible: true,
        kind_code: -1,
        places: 1,
        guest: true,
        guest_loose: true,
        ..Default::default()
    }
}

#[test]
#[ignore = "a tool: writes screenshots for the owner's approval"]
fn notice_screenshots() {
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
    let sources = w.global::<Sources>();
    sources.set_sources(ModelRc::new(VecModel::from(vec![source()])));
    sources.set_properties_source(7);
    sources.set_properties_tab(3);
    w.window()
        .dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged { scale_factor: 2.0 });
    w.window().set_size(slint::PhysicalSize::new(760, 600));
    w.show().expect("show");
    let px = w.window().take_snapshot().expect("a snapshot");
    let path = dir.join(format!(
        "source-tab-dark-{}x{}.rgba",
        px.width(),
        px.height()
    ));
    std::fs::write(&path, px.as_bytes()).expect("written");
    w.hide().expect("hide");

    let w = SourcesProbe::new().expect("the probe window");
    apply_tokens(
        &w.global::<Theme>(),
        &w.global::<Tokens>(),
        &file,
        [s.clone(), s],
    )
    .expect("the tokens apply");
    let mut ok = source();
    ok.id = 8;
    ok.name = "Camera".into();
    ok.kind = "Camera".into();
    ok.icon = "camera".into();
    ok.status = "Running".into();
    ok.ok = true;
    w.global::<Sources>()
        .set_sources(ModelRc::new(VecModel::from(vec![ok, source()])));
    w.window()
        .dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged { scale_factor: 2.0 });
    w.window().set_size(slint::PhysicalSize::new(640, 400));
    w.show().expect("show");
    let px = w.window().take_snapshot().expect("a snapshot");
    let path = dir.join(format!(
        "source-row-dark-{}x{}.rgba",
        px.width(),
        px.height()
    ));
    std::fs::write(&path, px.as_bytes()).expect("written");
    w.hide().expect("hide");
}
