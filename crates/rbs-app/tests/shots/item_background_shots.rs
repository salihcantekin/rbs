//! Screenshots of the item Background in the Style card (solid, and a moving gradient)
//! and of the Text tab's Padding row that replaces its Background section (ADR-0274), in
//! Dark at scale 2, for the owner's approval of the visual change (CLAUDE.md rule 16).
//! It writes raw RGBA files to `RBS_SHOTS_DIR` with Skia's real pixels; it is not a
//! check, so it is ignored and run by hand:
//!
//! `RBS_SHOTS_DIR=/tmp/shots cargo nextest run --workspace --run-ignored all -E 'package(rbs-app) & test(item_background_screenshots)'`

#![allow(clippy::expect_used, clippy::unwrap_used)] // A tool run by hand.

use rbs_app_ui::tokens_apply::{apply_tokens, slot};
use rbs_app_ui::{
    BorderLook, PropertiesProbe, Sections, SourceData, Sources, Studio, TextData, Theme, Tokens,
};
use rbs_ui::tokens::{Base, ThemeBody, Tokens as TokenFile};
use slint::{ComponentHandle, ModelRc, VecModel};

const SCALE: f32 = 2.0;

fn colour(hex: u32) -> slint::Color {
    slint::Color::from_argb_encoded(0xff00_0000 | hex)
}

fn ticker(gradient: bool) -> SourceData {
    SourceData {
        id: 7,
        name: "Ticker".into(),
        kind: "Text".into(),
        icon: "text".into(),
        ok: true,
        picture: true,
        visible: true,
        kind_code: -1,
        places: 1,
        w: 1920.0,
        h: 96.0,
        pic_w: 1920,
        pic_h: 96,
        item_id: 7,
        border_look: BorderLook {
            color: "#ffffff".into(),
            swatch: colour(0xffffff),
            ..Default::default()
        },
        border_width: 4.0,
        background: true,
        background_look: BorderLook {
            color: "#0b1d3a".into(),
            swatch: colour(0x0b1d3a),
            gradient,
            color2: "#7a1fa8".into(),
            swatch2: colour(0x7a1fa8),
            angle: 90.0,
            motion: if gradient { 1 } else { 0 },
            speed: 30.0, // Slide, in cycles per minute as the Speed field shows it.
        },
        ..Default::default()
    }
}

fn shot(file: &TokenFile, name: &str, src: SourceData, tab: i32, dir: &std::path::Path) {
    let theme = file
        .resolve(&ThemeBody::new(Base::Dark))
        .expect("the theme resolves");
    let s = slot(&theme, "").expect("a slot");
    let w = PropertiesProbe::new().expect("the probe window");
    apply_tokens(
        &w.global::<Theme>(),
        &w.global::<Tokens>(),
        file,
        [s.clone(), s],
    )
    .expect("the tokens apply");
    // Only the card being shown is open, so it fits the window.
    let open = if tab == 0 { "properties.shape" } else { "" };
    w.global::<Sections>()
        .on_closed(move |id, _| tab == 0 && id.as_str() != open);
    let g = w.global::<Sources>();
    g.set_sources(ModelRc::new(VecModel::from(vec![src])));
    g.set_properties_source(7);
    g.set_properties_tab(tab);
    g.set_text_props(TextData {
        on: true,
        id: 7,
        text: "Breaking news: markets close higher".into(),
        size: 48.0,
        color: "#ffffff".into(),
        swatch: colour(0xffffff),
        align: 1,
        padding: 16.0,
        ..Default::default()
    });
    let kinds: Vec<slint::SharedString> = rbs_sources::text::KINDS
        .iter()
        .map(|(_, label)| (*label).into())
        .collect();
    w.global::<Studio>()
        .set_text_kind_options(ModelRc::new(VecModel::from(kinds)));
    w.window()
        .dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged {
            scale_factor: SCALE,
        });
    w.window().set_size(slint::PhysicalSize::new(
        (300.0 * SCALE) as u32,
        (1500.0 * SCALE) as u32,
    ));
    w.show().expect("show");
    let px = w.window().take_snapshot().expect("a snapshot");
    let path = dir.join(format!("{name}-{}x{}.rgba", px.width(), px.height()));
    std::fs::write(&path, px.as_bytes()).expect("written");
    w.hide().expect("hide");
}

#[test]
#[ignore = "a tool: writes screenshots for the owner's approval"]
fn item_background_screenshots() {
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
    shot(&file, "background-solid-dark", ticker(false), 0, &dir);
    shot(&file, "background-gradient-dark", ticker(true), 0, &dir);
    shot(&file, "text-padding-dark", ticker(false), 4, &dir);
}
