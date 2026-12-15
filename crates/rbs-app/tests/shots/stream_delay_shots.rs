//! Screenshots of the stream delay (ADR-0250) in Dark for the owner's review: the
//! Stream delay card of Settings › Stream (off, on with a safe scene, constant
//! quality), and the frame with Live controls while a delayed stream fills, runs, is
//! cut to the safe scene and ends. Raw RGBA files go to `RBS_SHOTS_DIR`; this is not
//! a check, so it is ignored and run by hand:
//!
//! `RBS_SHOTS_DIR=/tmp/shots cargo test -p rbs-app --test shots stream_delay_shots:: -- --ignored`

#![allow(clippy::expect_used, clippy::unwrap_used)] // A tool run by hand.

use rbs_app_ui::tokens_apply::{apply_tokens, slot};
use rbs_app_ui::{
    MainWindow, Outputs, SettingsWindow, Shell, StackData, Studio, TabData, Theme, Tokens,
    ToolbarData,
};
use rbs_ui::tokens::{Base, ThemeBody, Tokens as TokenFile};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

macro_rules! dark {
    ($w:expr, $file:expr) => {{
        let theme = $file
            .resolve(&ThemeBody::new(Base::Dark))
            .expect("the theme resolves");
        let s = slot(&theme, "").expect("a slot");
        apply_tokens(
            &$w.global::<Theme>(),
            &$w.global::<Tokens>(),
            $file,
            [s.clone(), s],
        )
        .expect("the tokens apply");
    }};
}

fn write(px: &slint::SharedPixelBuffer<slint::Rgba8Pixel>, dir: &std::path::Path, name: &str) {
    let path = dir.join(format!("{name}-{}x{}.rgba", px.width(), px.height()));
    std::fs::write(&path, px.as_bytes()).expect("written");
}

fn strings(items: &[&str]) -> ModelRc<SharedString> {
    ModelRc::new(VecModel::from(
        items
            .iter()
            .map(|s| SharedString::from(*s))
            .collect::<Vec<_>>(),
    ))
}

/// The card's states.
#[derive(Clone, Copy)]
enum Card {
    Off,
    On,
    Still,
    Quality,
}

fn settings(file: &TokenFile, dir: &std::path::Path, card: Card, name: &str) {
    let w = SettingsWindow::new().expect("the settings window");
    dark!(w, file);
    let g = w.global::<Outputs>();
    g.set_st_form_idle(true);
    g.set_st_available(true);
    g.set_st_server("rtmp://live.example.com/app".into());
    g.set_st_key_saved(true);
    g.set_st_hold_scenes(strings(&["Live", "Coding + Cam", "Camera only", "BRB"]));
    g.set_st_delay_secs(10);
    g.set_st_delay_mb(8);
    match card {
        Card::Off => {}
        Card::On => {
            g.set_st_delay_on(true);
            g.set_st_safe_scene(2);
        }
        Card::Still => {
            g.set_st_delay_on(true);
            g.set_st_safe_target(1);
        }
        Card::Quality => g.set_st_delay_quality(true),
    }
    w.set_section(2);
    w.window()
        .dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged { scale_factor: 2.0 });
    w.window().set_size(slint::PhysicalSize::new(1920, 8400));
    w.show().expect("show");
    write(&w.window().take_snapshot().expect("a snapshot"), dir, name);
    w.hide().expect("hide");
}

fn tab(id: &str, title: &str) -> TabData {
    TabData {
        id: id.into(),
        title: title.into(),
        known: true,
        icon: "".into(),
    }
}

fn stack(stack: i32, x: f32, w: f32, tabs: Vec<TabData>) -> StackData {
    StackData {
        window: 0,
        stack,
        x,
        y: 6.0,
        w,
        h: 300.0,
        tabs: ModelRc::new(VecModel::from(tabs)),
        active: 0,
        collapsed: false,
        can_collapse: true,
        can_hide: true,
        takes_drop: true,
    }
}

/// The frame with Live controls, live with the delay in `code` (as `Outputs.st-delay`)
/// and `left` as the countdown.
fn live(file: &TokenFile, dir: &std::path::Path, code: i32, left: &str, reason: &str, name: &str) {
    let m = MainWindow::new().expect("the main window");
    dark!(m, file);
    let shell = m.global::<Shell>();
    shell.set_toolbar_visible(true);
    shell.set_workspace_name("Edit".into());
    shell.set_toolbar_fixed(ModelRc::new(VecModel::from(vec![
        ToolbarData {
            id: "stream.toggle".into(),
            title: "End stream".into(),
            kind: 0,
            enabled: true,
            checked: true,
            live: true,
            icon: "stop".into(),
            icon_only: false,
        },
        ToolbarData {
            id: "record.toggle".into(),
            title: "Record".into(),
            kind: 0,
            enabled: true,
            checked: false,
            live: false,
            icon: "dot".into(),
            icon_only: false,
        },
    ])));
    shell.set_streaming(true);
    shell.set_live_state(1);
    shell.set_live_duration("0:12:31".into());
    shell.set_live_outputs("rtmp://live.example.com/app".into());
    shell.set_st_delay(code);
    shell.set_st_delay_secs(10);
    shell.set_st_delay_left(left.into());
    let studio = m.global::<Studio>();
    studio.set_state(1);
    studio.set_profile_name("Default".into());
    studio.set_collection_name("Studio".into());
    let g = m.global::<Outputs>();
    g.set_st_state(if code == 6 { 3 } else { 2 });
    g.set_st_connected(true);
    g.set_st_main_shows(true);
    g.set_st_holdable(true);
    g.set_st_delay(code);
    g.set_st_delay_reason(reason.into());
    g.set_st_text("Live on rtmp://live.example.com/app".into());
    m.set_stacks(ModelRc::new(VecModel::from(vec![
        stack(
            0,
            6.0,
            480.0,
            vec![tab("rbs.live-controls", "Live controls")],
        ),
        stack(1, 494.0, 700.0, vec![tab("rbs.outputs", "Outputs")]),
    ])));
    m.window()
        .dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged { scale_factor: 2.0 });
    m.window().set_size(slint::PhysicalSize::new(2400, 760));
    m.show().expect("show");
    write(&m.window().take_snapshot().expect("a snapshot"), dir, name);
    m.hide().expect("hide");
}

#[test]
#[ignore = "a tool: writes screenshots for the owner's approval"]
fn stream_delay_screenshots() {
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
    settings(&file, &dir, Card::Off, "settings-off-dark");
    settings(&file, &dir, Card::On, "settings-scene-dark");
    settings(&file, &dir, Card::Still, "settings-still-dark");
    settings(&file, &dir, Card::Quality, "settings-quality-dark");
    live(&file, &dir, 1, "0:08", "", "live-filling-dark");
    live(&file, &dir, 2, "", "", "live-full-dark");
    live(&file, &dir, 4, "", "", "live-safe-scene-dark");
    live(
        &file,
        &dir,
        3,
        "",
        "the safe scene was not ready in time: the still picture was used",
        "live-safe-still-dark",
    );
    live(&file, &dir, 6, "0:07", "", "live-ending-dark");
}
