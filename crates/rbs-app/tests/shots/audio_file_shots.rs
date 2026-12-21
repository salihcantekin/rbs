//! Screenshots of an Audio file source (ADR-0277) in the Sources list and on the
//! Properties Source tab, in Dark at scale factor 2, for the owner's check of the new
//! source (CLAUDE.md rule 16). It writes raw RGBA files to `RBS_SHOTS_DIR` with Skia's
//! real pixels; it is not a check, so it is ignored and run by hand:
//!
//! `RBS_SHOTS_DIR=/tmp/shots cargo nextest run --workspace -E 'package(rbs-app) & test(/audio_file_shots/)' --run-ignored only`

#![allow(clippy::expect_used, clippy::unwrap_used)] // A tool run by hand.

use rbs_app_ui::tokens_apply::{apply_tokens, slot};
use rbs_app_ui::{PropertiesProbe, SourceData, Sources, SourcesProbe, Studio, Theme, Tokens};
use rbs_ui::tokens::{Base, ThemeBody, Tokens as TokenFile};
use slint::{ComponentHandle, ModelRc, VecModel};

fn save(px: &slint::SharedPixelBuffer<slint::Rgba8Pixel>, dir: &std::path::Path, name: &str) {
    let path = dir.join(format!("{name}-{}x{}.rgba", px.width(), px.height()));
    std::fs::write(&path, px.as_bytes()).expect("written");
}

/// A sound file as the app shows it: sound only, the media play row, the `music` icon.
fn music() -> SourceData {
    SourceData {
        id: 7,
        name: "Background music".into(),
        kind: "Audio file".into(),
        icon: "music".into(),
        status: "Running".into(),
        ok: true,
        picture: false,
        audio: true,
        visible: true,
        kind_code: -1,
        places: 1,
        volume_text: "-12.0 dB".into(),
        media: true,
        media_path: "/Users/me/Music/lofi.mp3".into(),
        media_loop: true,
        act_on: true,
        media_start_ms: 0,
        media_end_ms: -1,
        media_state: 1,
        media_pos_ms: 74_300,
        media_len_ms: 182_000,
        ..Default::default()
    }
}

fn row(id: i32, name: &str, kind: &str, icon: &str, picture: bool) -> SourceData {
    SourceData {
        id,
        name: name.into(),
        kind: kind.into(),
        icon: icon.into(),
        status: "Running".into(),
        ok: true,
        picture,
        audio: !picture,
        visible: true,
        volume_text: "0.0 dB".into(),
        ..SourceData::default()
    }
}

fn themed(theme: &Theme<'_>, tokens: &Tokens<'_>, window: &slint::Window, file: &TokenFile) {
    let resolved = file
        .resolve(&ThemeBody::new(Base::Dark))
        .expect("the theme resolves");
    let s = slot(&resolved, "").expect("a slot");
    apply_tokens(theme, tokens, file, [s.clone(), s]).expect("the tokens apply");
    window.dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged { scale_factor: 2.0 });
}

fn properties(file: &TokenFile, dir: &std::path::Path) {
    let w = PropertiesProbe::new().expect("the probe window");
    themed(
        &w.global::<Theme>(),
        &w.global::<Tokens>(),
        w.window(),
        file,
    );
    let g = w.global::<Sources>();
    g.set_sources(ModelRc::new(VecModel::from(vec![music()])));
    g.set_properties_source(7);
    g.set_properties_tab(3);
    w.window().set_size(slint::PhysicalSize::new(760, 1120));
    w.show().expect("show");
    save(
        &w.window().take_snapshot().expect("a snapshot"),
        dir,
        "audio-file-properties-dark",
    );
    w.hide().expect("hide");
}

fn list(file: &TokenFile, dir: &std::path::Path) {
    let w = SourcesProbe::new().expect("the probe");
    themed(
        &w.global::<Theme>(),
        &w.global::<Tokens>(),
        w.window(),
        file,
    );
    w.global::<Studio>().set_state(1);
    let mut rows = vec![
        row(1, "Camera", "Camera", "camera", true),
        row(2, "Game sound", "Application audio", "speaker", false),
        music(),
        row(4, "Mic", "Audio input", "mic", false),
    ];
    rows[2].id = 3;
    w.global::<Sources>().set_selected_source(3);
    w.global::<Sources>()
        .set_sources(ModelRc::new(VecModel::from(rows)));
    w.window().set_size(slint::PhysicalSize::new(680, 360));
    w.show().expect("show");
    save(
        &w.window().take_snapshot().expect("a snapshot"),
        dir,
        "audio-file-list-dark",
    );
    w.hide().expect("hide");
}

#[test]
#[ignore = "a tool: writes screenshots for the owner's check"]
fn audio_file_screenshots() {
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
    properties(&file, &dir);
    list(&file, &dir);
}
