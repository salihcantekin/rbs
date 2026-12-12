//! Screenshots of a source's Filters tab with a Pointer zoom filter (ADR-0202): the live
//! "Zoomed in" switch, the Zoom slider with its "stays sharp" note and the timing
//! sliders, in Dark and Light, for the owner's approval of the visual change (CLAUDE.md
//! rule 16). It writes raw RGBA files to `RBS_SHOTS_DIR` with Skia's real pixels; it is
//! not a check, so it is ignored and run by hand:
//!
//! `RBS_SHOTS_DIR=/tmp/shots cargo test -p rbs-app --test pointer_zoom_shots -- --ignored`

#![allow(clippy::expect_used, clippy::unwrap_used)] // A tool run by hand.

use rbs_app_ui::tokens_apply::{apply_tokens, slot};
use rbs_app_ui::{
    FilterData, FilterFieldData, PropertiesProbe, SourceData, Sources, Theme, Tokens,
};
use rbs_ui::tokens::{Base, ThemeBody, Tokens as TokenFile};
use slint::{ComponentHandle, ModelRc, VecModel};

fn toggle(label: &str, on: bool, help: &str) -> FilterFieldData {
    FilterFieldData {
        label: label.into(),
        help: help.into(),
        kind: 5,
        choice: i32::from(on),
        ..Default::default()
    }
}

fn number(label: &str, position: f32, text: &str, note: &str, changed: bool) -> FilterFieldData {
    FilterFieldData {
        label: label.into(),
        kind: 0,
        position,
        step: 0.01,
        value_text: text.into(),
        changed,
        default_text: "default".into(),
        note: note.into(),
        ..Default::default()
    }
}

fn source(on: bool) -> SourceData {
    let fields = vec![
        toggle(
            "Zoomed in",
            on,
            "Zoom in and follow the pointer. A shortcut can flip it live.",
        ),
        number(
            "Zoom",
            0.31,
            "2.0\u{d7}",
            "Stays sharp up to 3.0\u{d7} here.",
            false,
        ),
        number("Follow time", 0.16, "0.35 s", "", false),
        number("Dead zone", 0.38, "30 px", "", false),
        number("Zoom time", 0.2, "0.4 s", "", false),
    ];
    let filter = FilterData {
        id: 1,
        name: "Pointer zoom".into(),
        enabled: true,
        known: true,
        cursor: -1,
        fields: ModelRc::new(VecModel::from(fields)),
        ..Default::default()
    };
    SourceData {
        id: 7,
        name: "Display 1".into(),
        kind: "Screen".into(),
        icon: "image".into(),
        status: "Running".into(),
        ok: true,
        picture: true,
        visible: true,
        kind_code: -1,
        places: 1,
        filters: ModelRc::new(VecModel::from(vec![filter])),
        selected_filter: 1,
        ..Default::default()
    }
}

fn shot(file: &TokenFile, base: Base, name: &str, on: bool, dir: &std::path::Path) {
    let theme = file
        .resolve(&ThemeBody::new(base))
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
    let g = w.global::<Sources>();
    g.set_sources(ModelRc::new(VecModel::from(vec![source(on)])));
    g.set_properties_source(7);
    g.set_properties_tab(1);
    w.window().set_size(slint::LogicalSize::new(320.0, 1000.0));
    w.show().expect("show");
    let px = w.window().take_snapshot().expect("a snapshot");
    let path = dir.join(format!("{name}-{}x{}.rgba", px.width(), px.height()));
    std::fs::write(&path, px.as_bytes()).expect("written");
    w.hide().expect("hide");
}

#[test]
#[ignore = "a tool: writes screenshots for the owner's approval"]
fn pointer_zoom_screenshots() {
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
    for (base, b) in [(Base::Dark, "dark"), (Base::Light, "light")] {
        shot(&file, base, &format!("pointer-zoom-{b}"), true, &dir);
    }
}
