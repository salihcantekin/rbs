//! Screenshots of the frame bar through a recording's start and stop, in Dark at twice
//! the pixels, for the owner's review of the toolbar shift (a viewer's report,
//! 2026-12-17: pressing Stop moves every button left of it, the search pill included).
//! Each state is drawn at the same window width so the frames can be compared one
//! above the other. Raw RGBA files go to `RBS_SHOTS_DIR`; this is not a check, so it is
//! ignored and run by hand:
//!
//! `RBS_SHOTS_DIR=/tmp/shots cargo test --workspace --test shots toolbar_shift -- --ignored`

#![allow(clippy::expect_used, clippy::unwrap_used)] // A tool run by hand.

use rbs_app_ui::tokens_apply::{apply_tokens, slot};
use rbs_app_ui::{MainWindow, Outputs, Shell, Studio, Theme, Tokens, ToolbarData};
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

/// One step of a recording: what the Record button and the live indicator show.
#[derive(Clone, Copy)]
enum Step {
    Idle,
    Recording,
    Stopping,
}

fn shot(file: &TokenFile, width: f32, step: Step, name: &str, dir: &std::path::Path) {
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
    sh.set_toolbar(model(vec![
        item("ui.workspace.select", "Workspace", 1, "", false),
        item(
            "ui.area.toggle?area=left",
            "Left area",
            0,
            "panel-left",
            true,
        ),
        bottom,
        right,
    ]));
    sh.set_toolbar_end(model(vec![]));
    w.global::<Studio>().set_show_settings_button(true);
    let go = item("stream.toggle", "Go live", 0, "broadcast", false);
    let mut rec = item("record.toggle", "Record", 0, "dot", false);
    let out = w.global::<Outputs>();
    match step {
        Step::Idle => sh.set_live_state(0),
        Step::Recording => {
            rec.title = "Stop recording".into();
            rec.icon = "stop".into();
            rec.live = true;
            rec.checked = true;
            out.set_rec_pausable(true);
            sh.set_live_state(2);
        }
        // The file is being closed: the toggle is Record again (not running), and
        // the indicator still says REC until the recording has ended.
        Step::Stopping => {
            rec.enabled = false;
            sh.set_live_state(2);
        }
    }
    sh.set_toolbar_fixed(model(vec![go, rec]));
    // The rest titles the frame measures Go live's and Record's slots with.
    sh.set_go_live_title("Go live".into());
    sh.set_record_title("Record".into());
    w.window()
        .dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged { scale_factor: 2.0 });
    w.window()
        .set_size(slint::PhysicalSize::new((width * 2.0) as u32, 120));
    w.show().expect("show");
    let _ = w.window().take_snapshot(); // a first frame lays the bar out
    let px = w.window().take_snapshot().expect("a snapshot");
    let path = dir.join(format!("{name}-{}x{}.rgba", px.width(), px.height()));
    std::fs::write(path, px.as_bytes()).expect("written");
    w.hide().expect("hide");
}

#[test]
#[ignore = "a tool: writes screenshots for the owner's review"]
fn toolbar_shift_screenshots() {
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
    for width in [1440.0_f32, 1100.0] {
        let wn = width as u32;
        for (step, label) in [
            (Step::Idle, "1-idle"),
            (Step::Recording, "2-recording"),
            (Step::Stopping, "3-stopping"),
            (Step::Idle, "4-stopped"),
        ] {
            shot(&file, width, step, &format!("{wn}-{label}"), &dir);
        }
    }
}
