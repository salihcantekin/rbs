//! Dark-theme screenshot of the RBS menu's Help menu with "What's new in this version"
//! below "Search commands", for the owner's review (CLAUDE.md rule 16).
//!
//! Run with:
//! `RBS_SHOTS_DIR=/tmp/whats_new cargo nextest run --workspace -E 'package(rbs-app) & test(/whats_new_shots::/)' --run-ignored only`

#![allow(clippy::expect_used, clippy::unwrap_used)] // A tool run by hand.

use rbs_app_ui::{AppMenuRow, AppMenus};
use rbs_ui::tokens::Tokens as TokenFile;
use slint::{ComponentHandle, ModelRc, VecModel};

use crate::readme_shots::{build_window, snap};

fn row(kind: i32, title: &str, icon: &str, shortcut: &str, id: &str) -> AppMenuRow {
    AppMenuRow {
        kind,
        title: title.into(),
        icon: icon.into(),
        shortcut: shortcut.into(),
        value: "".into(),
        id: id.into(),
        enabled: true,
        checkable: false,
        checked: false,
        reason: "".into(),
        up: -1,
        down: -1,
    }
}

/// The Help menu's rows as `app_menu::rows` builds them from the registry.
fn help_rows() -> Vec<AppMenuRow> {
    let mut search = row(
        1,
        "Search commands",
        "search",
        "\u{2318}K",
        "ui.app_menu.open",
    );
    search.down = 2;
    let mut new = row(
        1,
        "What's new in this version",
        "info",
        "",
        "ui.help.whats_new",
    );
    new.up = 0;
    vec![search, row(3, "", "", "", ""), new]
}

#[test]
#[ignore = "a tool: writes the Help menu screenshot"]
fn help_menu() {
    let dir = std::path::PathBuf::from(std::env::var_os("RBS_SHOTS_DIR").expect("RBS_SHOTS_DIR"));
    std::fs::create_dir_all(&dir).unwrap();
    let backend = i_slint_backend_testing::TestingBackend::new(
        i_slint_backend_testing::TestingBackendOptions {
            renderer_name: Some("skia".into()),
            ..Default::default()
        },
    );
    slint::platform::set_platform(Box::new(backend)).expect("testing platform");
    let file = TokenFile::built_in().unwrap();
    let m = build_window(&file, false);
    let menus = m.global::<AppMenus>();
    let names = [
        "Output", "Source", "Scene", "Edit", "View", "File", "Window", "Help",
    ];
    menus.set_categories(ModelRc::new(VecModel::from(
        names
            .iter()
            .map(|n| (*n).into())
            .collect::<Vec<slint::SharedString>>(),
    )));
    menus.set_category(7);
    menus.on_rows(|_, _, _| ModelRc::new(VecModel::from(help_rows())));
    menus.on_prepare(|| {});
    menus.set_open(true);
    snap(&m, &dir, "help-menu-dark");
}
