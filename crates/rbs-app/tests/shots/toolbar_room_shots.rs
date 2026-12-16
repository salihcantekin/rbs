//! Screenshots of the frame bar before and after moving the area toggles and Settings
//! out of the toolbar (owner, 2026-12-16), in Dark at twice the pixels, for the owner's
//! approval (CLAUDE.md rule 16). Raw RGBA files go to `RBS_SHOTS_DIR`; this is not a
//! check, so it is ignored and run by hand:
//!
//! `RBS_SHOTS_DIR=/tmp/shots cargo test --workspace --test shots toolbar_room -- --ignored`

#![allow(clippy::expect_used, clippy::unwrap_used)] // A tool run by hand.

use rbs_app_ui::tokens_apply::{apply_tokens, slot};
use rbs_app_ui::{MainWindow, Shell, Theme, Tokens, ToolbarData};
use rbs_ui::tokens::{Base, ThemeBody, Tokens as TokenFile};
use slint::{ComponentHandle, ModelRc, VecModel};

fn item(id: &str, title: &str, kind: i32, icon: &str, icon_only: bool) -> ToolbarData {
    ToolbarData {
        id: id.into(),
        title: title.into(),
        kind,
        enabled: true,
        checked: false,
        live: false,
        icon: icon.into(),
        icon_only,
    }
}

fn model(items: Vec<ToolbarData>) -> ModelRc<ToolbarData> {
    ModelRc::new(VecModel::from(items))
}

/// `before`: today's default toolbar; otherwise without the area toggles and Settings.
/// `live`: live and recording. `short`: running toggles say "End" and "Stop".
fn shot(
    file: &TokenFile,
    width: f32,
    before: bool,
    live: bool,
    short: bool,
    name: &str,
    dir: &std::path::Path,
) {
    let w = MainWindow::new().expect("the main window");
    let theme = file.resolve(&ThemeBody::new(Base::Dark)).expect("theme");
    let s = slot(&theme, "").expect("a slot");
    apply_tokens(
        &w.global::<Theme>(),
        &w.global::<Tokens>(),
        file,
        [s.clone(), s],
    )
    .expect("the tokens apply");
    let sh = w.global::<Shell>();
    sh.set_custom_caption(true);
    sh.set_workspace_name("Recording".into());
    sh.set_toolbar_visible(true);
    sh.set_toolbar(model(vec![item(
        "ui.workspace.select",
        "Recording",
        1,
        "",
        false,
    )]));
    let end = if before {
        let mut bottom = item(
            "ui.area.toggle?area=bottom",
            "Bottom area",
            0,
            "panel-bottom",
            true,
        );
        bottom.checked = true;
        let mut right = item(
            "ui.area.toggle?area=right",
            "Right area",
            0,
            "panel-right",
            true,
        );
        right.checked = true;
        vec![
            item(
                "ui.area.toggle?area=left",
                "Left area",
                0,
                "panel-left",
                true,
            ),
            bottom,
            right,
            item("", "", 2, "", false),
            item("ui.settings.open", "Settings", 0, "gear", true),
        ]
    } else {
        vec![]
    };
    sh.set_toolbar_end(model(end));
    let mut go = item("stream.toggle", "Go live", 0, "broadcast", false);
    let mut rec = item("record.toggle", "Record", 0, "dot", false);
    if live {
        go.title = if short { "End" } else { "End stream" }.into();
        go.icon = "stop".into();
        go.live = true;
        go.checked = true;
        rec.title = if short { "Stop" } else { "Stop recording" }.into();
        rec.icon = "stop".into();
        rec.live = true;
        rec.checked = true;
    }
    sh.set_toolbar_fixed(model(vec![go, rec]));
    sh.set_live_state(if live { 3 } else { 0 });
    w.window()
        .dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged { scale_factor: 2.0 });
    w.window()
        .set_size(slint::PhysicalSize::new((width * 2.0) as u32, 400));
    w.show().expect("show");
    let _ = w.window().take_snapshot(); // a first frame lays the bar out
    let px = w.window().take_snapshot().expect("a snapshot");
    let path = dir.join(format!("{name}-{}x{}.rgba", px.width(), px.height()));
    std::fs::write(path, px.as_bytes()).expect("written");
    w.hide().expect("hide");
}

#[test]
#[ignore = "a tool: writes screenshots for the owner's approval"]
fn toolbar_room_screenshots() {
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
    for width in [1440.0_f32, 1245.0, 1227.0, 1100.0] {
        let wn = width as u32;
        shot(
            &file,
            width,
            true,
            false,
            false,
            &format!("{wn}-before-idle"),
            &dir,
        );
        shot(
            &file,
            width,
            true,
            true,
            false,
            &format!("{wn}-before-live"),
            &dir,
        );
        shot(
            &file,
            width,
            false,
            false,
            false,
            &format!("{wn}-after-idle"),
            &dir,
        );
        shot(
            &file,
            width,
            false,
            true,
            false,
            &format!("{wn}-after-live"),
            &dir,
        );
        shot(
            &file,
            width,
            false,
            true,
            true,
            &format!("{wn}-after-live-short"),
            &dir,
        );
    }
}
