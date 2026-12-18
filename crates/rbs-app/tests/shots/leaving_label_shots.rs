//! Screenshots of the Sources row of a Show cue, counting down and then "Leaving"
//! while its Disappear plays (ADR-0252 decision 4), in Dark at scale factor 2, for the
//! owner's approval of the changed row (CLAUDE.md rule 16). Raw RGBA files go to
//! `RBS_SHOTS_DIR`; it is not a check, so it is ignored and run by hand:
//!
//! `RBS_SHOTS_DIR=/tmp/shots cargo nextest run --workspace --run-ignored only -E 'package(rbs-app) & test(/leaving_label/)'`

#![allow(clippy::expect_used, clippy::unwrap_used)] // A tool run by hand.

use rbs_app_ui::tokens_apply::{apply_tokens, slot};
use rbs_app_ui::{SourceData, Sources, SourcesProbe, Studio, Theme, Tokens};
use rbs_ui::tokens::{Base, ThemeBody, Tokens as TokenFile};
use slint::{ComponentHandle, ModelRc, VecModel};

fn row(id: i32, name: &str, icon: &str) -> SourceData {
    SourceData {
        id,
        item_id: id,
        name: name.into(),
        kind: "Image".into(),
        icon: icon.into(),
        status: "Running".into(),
        ok: true,
        picture: true,
        visible: true,
        perm_kind: -1,
        ..SourceData::default()
    }
}

fn rows(leaving: bool) -> Vec<SourceData> {
    let mut logo = row(1, "Sponsor logo", "image");
    logo.visible = false;
    logo.show_for_ms = 8_000;
    if leaving {
        logo.cue_leaving = true;
    } else {
        logo.cue_remaining_ms = 4_200;
    }
    vec![
        logo,
        row(2, "Camera", "camera"),
        row(3, "Display 1", "display"),
    ]
}

fn shot(file: &TokenFile, leaving: bool, dir: &std::path::Path) {
    let theme = file
        .resolve(&ThemeBody::new(Base::Dark))
        .expect("the theme resolves");
    let s = slot(&theme, "").expect("a slot");
    let w = SourcesProbe::new().expect("the probe");
    apply_tokens(
        &w.global::<Theme>(),
        &w.global::<Tokens>(),
        file,
        [s.clone(), s],
    )
    .expect("the tokens apply");
    w.global::<Studio>().set_state(1);
    w.global::<Sources>()
        .set_sources(ModelRc::new(VecModel::from(rows(leaving))));
    let win = w.window();
    win.dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged { scale_factor: 2.0 });
    win.set_size(slint::PhysicalSize::new(680, 260));
    w.show().expect("show");
    win.take_snapshot().expect("a first frame");
    let px = win.take_snapshot().expect("a snapshot");
    let name = if leaving { "leaving" } else { "counting" };
    let path = dir.join(format!("{name}-dark-{}x{}.rgba", px.width(), px.height()));
    std::fs::write(&path, px.as_bytes()).expect("written");
    w.hide().expect("hide");
}

#[test]
#[ignore = "a tool: writes screenshots for the owner's approval"]
fn leaving_label_screenshots() {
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
    shot(&file, false, &dir);
    shot(&file, true, &dir);
}
