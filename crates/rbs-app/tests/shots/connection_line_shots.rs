//! Screenshots of the guest connection line (ADR-0244 decision 9) in the Dark theme at
//! scale 2 for the owner's approval (CLAUDE.md rule 16): the host's Guests panel row,
//! the guest's Host view strip, and Settings › Guests with *Send at most*. Raw RGBA
//! files go to `RBS_SHOTS_DIR`; a tool run by hand:
//!
//! `RBS_SHOTS_DIR=/tmp/shots cargo nextest run --workspace -E 'package(rbs-app) & test(/connection_line_shots/)' --run-ignored only`

#![allow(clippy::expect_used, clippy::unwrap_used)] // A tool run by hand.

use rbs_app_ui::tokens_apply::{apply_tokens, slot};
use rbs_app_ui::{
    Experience, GuestPanelRow, Guests, MainWindow, ProjectorWindow, SettingsWindow, StackData,
    Studio, TabData, Theme, Tokens,
};
use rbs_ui::tokens::{Base, ThemeBody, Tokens as TokenFile};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

macro_rules! dark {
    ($w:expr, $file:expr) => {{
        let theme = $file
            .resolve(&ThemeBody::new(Base::Dark))
            .expect("resolves");
        let s = slot(&theme, "").expect("a slot");
        apply_tokens(
            &$w.global::<Theme>(),
            &$w.global::<Tokens>(),
            $file,
            [s.clone(), s],
        )
        .expect("the tokens apply");
        $w.window()
            .dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged { scale_factor: 2.0 });
    }};
}

fn save(dir: &std::path::Path, name: &str, px: &slint::SharedPixelBuffer<slint::Rgba8Pixel>) {
    let path = dir.join(format!("{name}-{}x{}.rgba", px.width(), px.height()));
    std::fs::write(path, px.as_bytes()).expect("written");
}

fn row(source: i32, name: &str, detail: &str, live: bool) -> GuestPanelRow {
    GuestPanelRow {
        source,
        name: name.into(),
        detail: detail.into(),
        kind: if live { 0 } else { 2 },
        live,
        muted: false,
        can_preview: live,
        can_assign: false,
        leaving: false,
    }
}

#[test]
#[ignore = "a tool: writes screenshots for the owner's approval"]
fn connection_line_shots() {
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

    // Host: the Guests panel rows.
    let m = MainWindow::new().expect("the main window");
    dark!(m, &file);
    m.global::<Experience>().set_guests(true);
    m.global::<Studio>().set_state(1);
    let g = m.global::<Guests>();
    g.set_guests_rows(ModelRc::new(VecModel::from(vec![
        row(1, "Ayse", "1080p30 · 4.8 Mbit/s", true),
        row(2, "Mehmet", "606×1080 · 30 fps · 2.4 Mbit/s", true),
        row(3, "Guest 3", "In 2 scenes", false),
    ])));
    g.set_guests_count("2 of 4 guests".into());
    g.set_guests_can_add(true);
    m.set_stacks(ModelRc::new(VecModel::from(vec![StackData {
        window: 0,
        stack: 0,
        x: 16.0,
        y: 48.0,
        w: 320.0,
        h: 360.0,
        tabs: ModelRc::new(VecModel::from(vec![TabData {
            id: "rbs.guests".into(),
            title: "Guests".into(),
            known: true,
            icon: "".into(),
        }])),
        active: 0,
        collapsed: false,
        can_collapse: true,
        can_hide: true,
        takes_drop: true,
    }])));
    m.window().set_size(slint::PhysicalSize::new(744, 860));
    m.show().expect("show");
    save(
        &dir,
        "guests-panel-connection",
        &m.window().take_snapshot().unwrap(),
    );
    m.hide().expect("hide");

    // Guest: the Host view strip, with and without the host's limit.
    for (name, line) in [
        (
            "host-view-strip-limit",
            "Sending 1280×720 · 30 fps · 2.4 Mbit/s · host asks at most 1280×720, 30 fps",
        ),
        ("host-view-strip", "Sending 960×540 · 30 fps · 1.1 Mbit/s"),
    ] {
        let w = ProjectorWindow::new().expect("the window");
        dark!(w, &file);
        w.set_call(true);
        w.set_waiting(true);
        w.set_call_line(line.into());
        w.window().set_size(slint::PhysicalSize::new(1640, 840));
        w.show().expect("show");
        save(&dir, name, &w.window().take_snapshot().unwrap());
        w.hide().expect("hide");
    }

    // Guest: Settings › Guests while sharing, with Send at most.
    let w = SettingsWindow::new().expect("the settings window");
    dark!(w, &file);
    let labels = |v: Vec<String>| {
        ModelRc::new(VecModel::from(
            v.into_iter().map(SharedString::from).collect::<Vec<_>>(),
        ))
    };
    w.set_guest_lifetimes(labels(rbs_app::guest_settings::lifetime_labels()));
    w.set_guest_send_at_mosts(labels(rbs_app::guest_settings::send_at_most_labels()));
    w.set_guest_send_at_most(2);
    w.set_guest_sharing(true);
    w.set_guest_share_text(
        "Share 1 · Sending 1280×720 · 30 fps · 2.4 Mbit/s · host asks at most 1280×720, 30 fps"
            .into(),
    );
    w.set_guest_share_state("Live".into());
    w.set_guest_share_tone(1);
    w.set_guest_host_picture(true);
    w.global::<Experience>().set_guests(true);
    w.set_section(14);
    w.window().set_size(slint::PhysicalSize::new(1920, 1280));
    w.show().expect("show");
    save(
        &dir,
        "settings-guests-send-at-most",
        &w.window().take_snapshot().unwrap(),
    );
    w.hide().expect("hide");
}
