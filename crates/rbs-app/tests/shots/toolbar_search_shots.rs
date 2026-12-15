//! Screenshots of the frame bar with its centred search pill (owner, 2026-12-15), in Dark
//! at twice the pixels, for the owner's approval (CLAUDE.md rule 16). Raw RGBA files go
//! to `RBS_SHOTS_DIR`; this is not a check, so it is ignored and run by hand:
//!
//! `RBS_SHOTS_DIR=/tmp/shots cargo nextest run --workspace --run-ignored only -E 'test(toolbar_search_screenshots)'`

#![allow(clippy::expect_used, clippy::unwrap_used)] // A tool run by hand.

use rbs_app_ui::tokens_apply::{apply_tokens, slot};
use rbs_app_ui::{MainWindow, Outputs, Shell, Studio, Theme, Tokens, ToolbarData};
use rbs_ui::tokens::{Base, ThemeBody, Tokens as TokenFile};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

fn item(id: &str, title: &str, live: bool, icon: &str) -> ToolbarData {
    ToolbarData {
        id: id.into(),
        title: title.into(),
        kind: 0,
        enabled: true,
        checked: false,
        live,
        icon: icon.into(),
        icon_only: false,
    }
}

fn model(items: Vec<ToolbarData>) -> ModelRc<ToolbarData> {
    ModelRc::new(VecModel::from(items))
}

/// `state`: 0 idle, 1 recording, 2 live and recording with both vertical chips.
fn shot(file: &TokenFile, width: f32, state: u8, name: &str, dir: &std::path::Path) {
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
    sh.set_toolbar_visible(true);
    let ws = ToolbarData {
        kind: 1,
        ..item("workspace", "Workspace", false, "")
    };
    sh.set_toolbar(model(vec![
        ws,
        item("source.add", "Add source", false, "plus"),
    ]));
    sh.set_toolbar_end(model(vec![]));
    let rec = state >= 1;
    let live = state >= 2;
    sh.set_toolbar_fixed(model(vec![
        item(
            "stream.toggle",
            if live { "End stream" } else { "Go live" },
            live,
            "broadcast",
        ),
        item(
            "record.toggle",
            if rec { "Stop recording" } else { "Record" },
            rec,
            "record",
        ),
    ]));
    sh.set_live_state(match state {
        0 => 0,
        1 => 2,
        _ => 3,
    });
    let o = w.global::<Outputs>();
    o.set_rec_pausable(rec);
    o.set_st_holdable(live);
    if state >= 2 {
        sh.set_vertical_outputs(true);
        sh.set_vertical_live_state(3);
        sh.set_vertical_live_time(SharedString::from("01:23:45"));
        sh.set_vertical_rec_state(3);
        sh.set_vertical_rec_time(SharedString::from("01:23:45"));
        w.global::<Studio>().set_rc_network_on(true);
    }
    w.window()
        .dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged { scale_factor: 2.0 });
    w.window()
        .set_size(slint::PhysicalSize::new((width * 2.0) as u32, 1440));
    w.show().expect("show");
    let _ = w.window().take_snapshot(); // a first frame lays the bar out
    let px = w.window().take_snapshot().expect("a snapshot");
    let path = dir.join(format!("{name}-{}x{}.rgba", px.width(), px.height()));
    std::fs::write(path, px.as_bytes()).expect("written");
    w.hide().expect("hide");
}

#[test]
#[ignore = "a tool: writes screenshots for the owner's approval"]
fn toolbar_search_screenshots() {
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
    for width in [1500.0_f32, 1100.0] {
        for (state, label) in [(0, "idle"), (1, "rec"), (2, "live")] {
            shot(
                &file,
                width,
                state,
                &format!("bar-{width}-{label}-dark"),
                &dir,
            );
        }
    }
}
