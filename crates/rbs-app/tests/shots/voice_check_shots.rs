//! Screenshots of the Voice check window (ADR-0236) before a check, in the quiet
//! phase and while the text is read, in Dark at scale factor 2, for the owner's approval of the change that
//! shows the goals before Start and one step at a time (CLAUDE.md rule 16, owner
//! 2026-12-19). Raw RGBA files in `RBS_SHOTS_DIR`:
//!
//! `RBS_SHOTS_DIR=/tmp/shots cargo test --workspace --test shots voice_check_shots:: -- --ignored`

#![allow(clippy::expect_used, clippy::unwrap_used)] // A tool run by hand.

use rbs_app_ui::tokens_apply::{apply_tokens, slot};
use rbs_app_ui::{Mixer, Theme, Tokens, VoiceCheckData, VoiceCheckWindow};
use rbs_ui::tokens::{Base, ThemeBody, Tokens as TokenFile};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

fn shot(file: &TokenFile, name: &str, phase: i32, seconds: i32, dir: &std::path::Path) {
    let theme = file
        .resolve(&ThemeBody::new(Base::Dark))
        .expect("the theme resolves");
    let s = slot(&theme, "").expect("a slot");
    let w = VoiceCheckWindow::new().expect("the window");
    apply_tokens(
        &w.global::<Theme>(),
        &w.global::<Tokens>(),
        file,
        [s.clone(), s],
    )
    .expect("the tokens apply");
    let sources: Vec<SharedString> = vec!["Shure MV7+".into()];
    let targets: Vec<SharedString> = vec![
        "As the Loudness card (−14 LUFS)".into(),
        "Streaming (−14 LUFS)".into(),
        "Podcast (−16 LUFS)".into(),
        "Broadcast (−23 LUFS)".into(),
    ];
    w.global::<Mixer>().set_voice(VoiceCheckData {
        sources: ModelRc::new(VecModel::from(sources)),
        source: 0,
        targets: ModelRc::new(VecModel::from(targets)),
        can_start: true,
        phase,
        seconds,
        ..Default::default()
    });
    let t = w.global::<Tokens>();
    let (lw, lh) = (t.get_size_voice_check_w(), t.get_size_voice_check_h());
    w.window()
        .dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged { scale_factor: 2.0 });
    w.window().set_size(slint::PhysicalSize::new(
        (lw * 2.0) as u32,
        (lh * 2.0) as u32,
    ));
    w.show().expect("show");
    let px = w.window().take_snapshot().expect("a snapshot");
    let path = dir.join(format!("{name}-{}x{}.rgba", px.width(), px.height()));
    std::fs::write(&path, px.as_bytes()).expect("written");
    w.hide().expect("hide");
}

#[test]
#[ignore = "a tool: writes screenshots for the owner's approval"]
fn voice_check_screenshots() {
    let dir = std::path::PathBuf::from(std::env::var_os("RBS_SHOTS_DIR").expect("RBS_SHOTS_DIR"));
    std::fs::create_dir_all(&dir).expect("the shots folder");
    let backend = i_slint_backend_testing::TestingBackend::new(
        i_slint_backend_testing::TestingBackendOptions {
            renderer_name: Some("skia".into()),
            ..Default::default()
        },
    );
    slint::platform::set_platform(Box::new(backend)).expect("the testing platform");
    let file = TokenFile::built_in().expect("the built-in tokens");
    shot(&file, "0-before-start", 0, 0, &dir);
    shot(&file, "1-stay-quiet", 1, 2, &dir);
    shot(&file, "2-read-aloud", 2, 7, &dir);
}
