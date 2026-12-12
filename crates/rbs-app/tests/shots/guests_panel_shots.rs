//! Screenshots of the Guests panel in the Dark theme for the owner's approval
//! (CLAUDE.md rule 16). Raw RGBA files go to `RBS_SHOTS_DIR`; not a check, so it is
//! ignored and run by hand:
//!
//! `RBS_SHOTS_DIR=/tmp/shots cargo test -p rbs-app --test guests_panel_shots -- --ignored`

#![allow(clippy::expect_used, clippy::unwrap_used)] // A tool run by hand.

use rbs_app_ui::tokens_apply::{apply_tokens, slot};
use rbs_app_ui::{
    Experience, GuestPanelChoice, GuestPanelRow, Guests, MainWindow, StackData, Studio, TabData,
    Theme, Tokens,
};
use rbs_ui::tokens::{Base, ThemeBody, Tokens as TokenFile};
use slint::{ComponentHandle, ModelRc, VecModel};

fn row(source: i32, name: &str, detail: &str, kind: i32) -> GuestPanelRow {
    GuestPanelRow {
        source,
        name: name.into(),
        detail: detail.into(),
        kind,
        live: kind == 0,
        muted: false,
        can_preview: kind == 0,
        can_assign: kind == 0,
        leaving: false,
    }
}

fn shot(file: &TokenFile, dir: &std::path::Path, name: &str, setup: impl Fn(&Guests<'_>)) {
    let theme = file.resolve(&ThemeBody::new(Base::Dark)).expect("resolves");
    let s = slot(&theme, "").expect("a slot");
    let m = MainWindow::new().expect("the main window");
    apply_tokens(
        &m.global::<Theme>(),
        &m.global::<Tokens>(),
        file,
        [s.clone(), s],
    )
    .expect("the tokens apply");
    m.global::<Experience>().set_guests(true);
    m.global::<Studio>().set_state(1);
    setup(&m.global::<Guests>());
    let tab = TabData {
        id: "rbs.guests".into(),
        title: "Guests".into(),
        known: true,
        icon: "".into(),
    };
    m.set_stacks(ModelRc::new(VecModel::from(vec![StackData {
        window: 0,
        stack: 0,
        x: 16.0,
        y: 48.0,
        w: 320.0,
        h: 420.0,
        tabs: ModelRc::new(VecModel::from(vec![tab])),
        active: 0,
        collapsed: false,
        can_collapse: true,
        can_hide: true,
        takes_drop: true,
    }])));
    m.window().set_size(slint::LogicalSize::new(352.0, 540.0));
    m.show().expect("show");
    let px = m.window().take_snapshot().expect("a snapshot");
    let path = dir.join(format!("{name}-{}x{}.rgba", px.width(), px.height()));
    std::fs::write(path, px.as_bytes()).expect("written");
    m.hide().expect("hide");
}

#[test]
#[ignore = "a tool: writes screenshots for the owner's approval"]
fn guests_panel_screenshots() {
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
    let rows = || {
        ModelRc::new(VecModel::from(vec![
            GuestPanelRow {
                muted: true,
                ..row(1, "Ayse", "Live · 1920×1080", 0)
            },
            row(2, "Mehmet", "Live · 1280×720", 0),
            row(3, "Guest 3", "Disconnected", 1),
            row(4, "Guest 4", "In 3 scenes", 2),
        ]))
    };
    shot(&file, &dir, "guests-list", |g| {
        g.set_guests_rows(rows());
        g.set_guests_sending("Sending your program to 2 guests".into());
        g.set_guests_count("2 of 4 guests".into());
        g.set_guests_can_add(true);
    });
    shot(&file, &dir, "guests-choose-slot", |g| {
        g.set_guests_rows(rows());
        g.set_guests_count("2 of 4 guests".into());
        g.set_guests_can_add(true);
        g.set_guests_choosing(1);
        g.set_guests_choosing_source(2);
        g.set_guests_choices(ModelRc::new(VecModel::from(vec![
            GuestPanelChoice {
                id: 4,
                name: "Guest 4".into(),
            },
            GuestPanelChoice {
                id: 5,
                name: "Guest 5".into(),
            },
        ])));
    });
    shot(&file, &dir, "guests-confirm", |g| {
        g.set_guests_rows(rows());
        g.set_guests_count("2 of 4 guests".into());
        g.set_guests_can_add(true);
        g.set_guests_choosing_source(2);
        g.set_guests_confirm("Guest 4 is on air. Replace it with this guest now?".into());
    });
    shot(&file, &dir, "guests-disconnecting", |g| {
        g.set_guests_rows(ModelRc::new(VecModel::from(vec![
            row(1, "Ayse", "Live · 1920×1080", 0),
            GuestPanelRow {
                leaving: true,
                ..row(2, "Mehmet", "Disconnecting…", 0)
            },
        ])));
        g.set_guests_count("2 of 4 guests".into());
        g.set_guests_can_add(true);
    });
    shot(&file, &dir, "guests-studio-mode-off", |g| {
        g.set_guests_need_studio_mode(true);
    });
}
