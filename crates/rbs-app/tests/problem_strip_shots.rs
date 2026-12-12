//! Screenshots of the Program panel's problem strip (ADR-0237), in Dark, for the owner
//! (CLAUDE.md rule 16): a warning, a critical problem with more behind it, and the strip
//! under the audio-only strip. The picture itself is a native layer the testing backend
//! does not draw, so the panel shows its ground and the toned line round the picture.
//! Raw RGBA files go to `RBS_SHOTS_DIR`; this is not a check, so it is ignored and run
//! by hand:
//!
//! `RBS_SHOTS_DIR=/tmp/shots cargo test -p rbs-app --test problem_strip_shots -- --ignored`

#![allow(clippy::expect_used, clippy::unwrap_used)] // A tool run by hand.

use rbs_app_ui::tokens_apply::{apply_tokens, slot};
use rbs_app_ui::{Outputs, ProgramProbe, Studio, Theme, Tokens};
use rbs_ui::tokens::{Base, ThemeBody, Tokens as TokenFile};
use slint::{ComponentHandle, ModelRc, VecModel};

#[test]
#[ignore = "a tool: writes screenshots for the owner's approval"]
fn problem_strip_screenshots() {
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
    let shots = [
        (
            "warning",
            "The recording is losing frames: the encoder cannot keep up.",
            2,
            0,
            1,
            false,
        ),
        (
            "critical",
            "YouTube lost its connection. RBS is reconnecting.",
            3,
            2,
            3,
            false,
        ),
        (
            "audio-only",
            "Camera stopped working while on air.",
            2,
            0,
            6,
            true,
        ),
    ];
    for (name, text, tone, more, action, audio) in shots {
        let w = ProgramProbe::new().expect("the probe window");
        apply_tokens(
            &w.global::<Theme>(),
            &w.global::<Tokens>(),
            &file,
            [s.clone(), s.clone()],
        )
        .expect("the tokens apply");
        let g = w.global::<Studio>();
        g.set_preview_state(0);
        g.set_canvas_sizes(ModelRc::new(VecModel::from(vec![1920, 1080, 0, 0])));
        g.set_problem_text(text.into());
        g.set_problem_tone(tone);
        g.set_problem_more(more);
        g.set_problem_action_code(action);
        w.global::<Outputs>().set_rec_audio_only(audio);
        // Twice the pixels, as on a Retina or 200% screen, so icons and text are drawn
        // as the owner sees them rather than at one pixel per point.
        w.window()
            .dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged { scale_factor: 2.0 });
        w.window().set_size(slint::PhysicalSize::new(1280, 800));
        w.show().expect("show");
        let px = w.window().take_snapshot().expect("a snapshot");
        let path = dir.join(format!(
            "problem-{name}-dark-{}x{}.rgba",
            px.width(),
            px.height()
        ));
        std::fs::write(&path, px.as_bytes()).expect("written");
        w.hide().expect("hide");
    }
}
