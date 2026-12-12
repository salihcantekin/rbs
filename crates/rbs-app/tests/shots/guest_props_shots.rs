//! Screenshots of an empty guest's Source tab in Properties (Connect and Use a connected
//! guest), in Dark, for the owner's approval (CLAUDE.md rule 16). Raw RGBA files go to
//! `RBS_SHOTS_DIR`; this is not a check, so it is ignored and run by hand:
//!
//! `RBS_SHOTS_DIR=/tmp/shots cargo test -p rbs-app --test guest_props_shots -- --ignored`

#![allow(clippy::expect_used, clippy::unwrap_used)] // A tool run by hand.

use rbs_app_ui::tokens_apply::{apply_tokens, slot};
use rbs_app_ui::{Guests, PropertiesProbe, SourceData, Sources, Theme, Tokens};
use rbs_ui::tokens::{Base, ThemeBody, Tokens as TokenFile};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

#[test]
#[ignore = "a tool: writes screenshots for the owner's approval"]
fn guest_properties_screenshots() {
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
    for (name, choices) in [
        ("empty-guest", vec!["Guest 1"]),
        ("empty-guest-alone", vec![]),
    ] {
        let w = PropertiesProbe::new().expect("the probe window");
        apply_tokens(
            &w.global::<Theme>(),
            &w.global::<Tokens>(),
            &file,
            [s.clone(), s.clone()],
        )
        .expect("the tokens apply");
        let guests = w.global::<Guests>();
        let sources = w.global::<Sources>();
        sources.set_sources(ModelRc::new(VecModel::from(vec![SourceData {
            id: 7,
            name: "Guest 2".into(),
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
        }])));
        guests.set_guest_choices(ModelRc::new(VecModel::from(
            choices
                .iter()
                .map(|c| SharedString::from(*c))
                .collect::<Vec<_>>(),
        )));
        sources.set_properties_source(7);
        sources.set_properties_tab(3);
        w.window().set_size(slint::LogicalSize::new(380.0, 420.0));
        w.show().expect("show");
        let px = w.window().take_snapshot().expect("a snapshot");
        let path = dir.join(format!("{name}-dark-{}x{}.rgba", px.width(), px.height()));
        std::fs::write(&path, px.as_bytes()).expect("written");
        w.hide().expect("hide");
    }
}
