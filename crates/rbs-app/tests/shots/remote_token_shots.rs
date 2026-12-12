//! Screenshots of the access token rows with the copy button (ADR-0235), Dark only,
//! for the owner's approval of the visual change (CLAUDE.md rule 16). It writes raw RGBA
//! files to `RBS_SHOTS_DIR` with Skia's real pixels; it is not a check, so it is
//! ignored and run by hand:
//!
//! `RBS_SHOTS_DIR=/tmp/shots cargo test -p rbs-app --test remote_token_shots -- --ignored`

#![allow(clippy::expect_used, clippy::unwrap_used)] // A tool run by hand.

use rbs_app_ui::tokens_apply::{apply_tokens, slot};
use rbs_app_ui::{SettingsWindow, Studio, Theme, TokenRow, Tokens};
use rbs_ui::tokens::{Base, ThemeBody, Tokens as TokenFile};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

fn strings(v: &[&str]) -> ModelRc<SharedString> {
    ModelRc::new(VecModel::from(
        v.iter().map(|s| SharedString::from(*s)).collect::<Vec<_>>(),
    ))
}

#[test]
#[ignore = "a tool: writes screenshots for the owner's approval"]
fn remote_token_screenshots() {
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
    let w = SettingsWindow::new().expect("the settings window");
    apply_tokens(
        &w.global::<Theme>(),
        &w.global::<Tokens>(),
        &file,
        [s.clone(), s],
    )
    .expect("the tokens apply");
    let g = w.global::<Studio>();
    g.set_rc_enabled(true);
    g.set_rc_accesses(strings(&["Control", "View only", "Full"]));
    g.set_rc_access_hints(strings(&["", "", ""]));
    let row = |name: &str, access: &str, copy: bool| TokenRow {
        name: name.into(),
        access: access.into(),
        copy,
    };
    g.set_rc_tokens(ModelRc::new(VecModel::from(vec![
        row("Stream Deck", "Control", true),
        row("OBS bridge", "View only", true),
        row("rbs-cli (made before copying existed)", "Control", true),
    ])));
    g.set_rc_note("The access token of Stream Deck is on the clipboard.".into());
    w.set_section(3);
    w.window().set_size(slint::LogicalSize::new(960.0, 1100.0));
    w.show().expect("show");
    let px = w.window().take_snapshot().expect("a snapshot");
    let path = dir.join(format!(
        "remote-tokens-dark-{}x{}.rgba",
        px.width(),
        px.height()
    ));
    std::fs::write(&path, px.as_bytes()).expect("written");
    w.hide().expect("hide");
}
