//! Screenshots of the Shape and border card with a solid and a gradient border (ADR-0214),
//! in Dark, for the owner's approval of the visual change (CLAUDE.md rule 16). It writes
//! raw RGBA files to `RBS_SHOTS_DIR` with Skia's real pixels; it is not a check, so it
//! is ignored and run by hand:
//!
//! `RBS_SHOTS_DIR=/tmp/shots cargo test -p rbs-app --test border_gradient_shots -- --ignored`

#![allow(clippy::expect_used, clippy::unwrap_used)] // A tool run by hand.

use rbs_app_ui::tokens_apply::{apply_tokens, slot};
use rbs_app_ui::{
    BorderLook, FilterData, FilterFieldData, PropertiesProbe, Sections, SourceData, Sources, Theme,
    Tokens,
};
use rbs_ui::tokens::{Base, ThemeBody, Tokens as TokenFile};
use slint::{ComponentHandle, ModelRc, VecModel};

fn colour(hex: u32) -> slint::Color {
    slint::Color::from_argb_encoded(0xff00_0000 | hex)
}

fn source(text: bool) -> SourceData {
    SourceData {
        id: 7,
        name: if text { "Ticker" } else { "Sunset 2" }.into(),
        kind: if text { "Text" } else { "Image" }.into(),
        icon: if text { "text" } else { "image" }.into(),
        ok: true,
        picture: true,
        visible: true,
        kind_code: -1,
        places: 2,
        x: 0.0,
        y: 0.0,
        w: 2560.0,
        h: 1440.0,
        pic_w: 2560,
        pic_h: 1440,
        record_separately: !text,
        audio: !text,
        volume: 0.7,
        volume_text: "-6.0 dB".into(),
        filters: ModelRc::new(VecModel::from(vec![FilterData {
            id: 3,
            name: "Colour correction".into(),
            enabled: true,
            known: true,
            fields: ModelRc::new(VecModel::from(vec![
                FilterFieldData {
                    label: "Brightness".into(),
                    kind: 0,
                    position: 0.5,
                    value_text: "0.00".into(),
                    ..Default::default()
                },
                FilterFieldData {
                    label: "Mode".into(),
                    kind: 1,
                    dropdown: true,
                    options: ModelRc::new(VecModel::from(vec!["Soft".into(), "Hard".into()])),
                    ..Default::default()
                },
            ])),
            ..Default::default()
        }])),
        selected_filter: 0,
        show_for_ms: 5000,
        item_id: 7,
        border_look: BorderLook {
            color: "#ffffff".into(),
            swatch: colour(0xffffff),
            ..Default::default()
        },
        border_width: 4.0,
        ..Default::default()
    }
}

fn shot(file: &TokenFile, name: &str, gradient: bool, dir: &std::path::Path) {
    let body = ThemeBody::new(Base::Dark);
    let theme = file.resolve(&body).expect("the theme resolves");
    let s = slot(&theme, "").expect("a slot");
    let w = PropertiesProbe::new().expect("the probe window");
    apply_tokens(
        &w.global::<Theme>(),
        &w.global::<Tokens>(),
        file,
        [s.clone(), s],
    )
    .expect("the tokens apply");
    w.global::<Sections>().on_closed(|_, _| false);
    let g = w.global::<Sources>();
    let mut src = source(false);
    src.border = true;
    src.border_look = BorderLook {
        color: "#ffffff".into(),
        swatch: colour(0xffffff),
        gradient,
        color2: "#1a8cff".into(),
        swatch2: colour(0x1a8cff),
        angle: 90.0,
        motion: if gradient { 1 } else { 0 },
        speed: 15.0,
    };
    g.set_sources(ModelRc::new(VecModel::from(vec![src])));
    g.set_properties_source(7);
    g.set_properties_tab(0);
    w.window().set_size(slint::LogicalSize::new(260.0, 1500.0));
    w.show().expect("show");
    let px = w.window().take_snapshot().expect("a snapshot");
    let path = dir.join(format!("{name}-{}x{}.rgba", px.width(), px.height()));
    std::fs::write(&path, px.as_bytes()).expect("written");
    w.hide().expect("hide");
}

#[test]
#[ignore = "a tool: writes screenshots for the owner's approval"]
fn border_gradient_screenshots() {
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
    shot(&file, "border-solid-dark", false, &dir);
    shot(&file, "border-gradient-dark", true, &dir);
}
