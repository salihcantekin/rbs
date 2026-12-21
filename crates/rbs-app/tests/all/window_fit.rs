//! Every RBS window fits on the smallest screen RBS supports (`rbs_app::window_fit`,
//! design system "Window size and the screen"; owner 2026-12-11): with every card and
//! section open, the most and the least options shown, no window's layout needs more
//! than `SMALLEST_WORK_AREA`. A window that needs more is kept at that size by the
//! system, its lower part below the screen's edge where no scrolling reaches it (the
//! Settings section list did, before it scrolled).
//!
//! A new window (`export component … inherits Window` in `ui/`) must be added here:
//! a test lists them from the files.

#![allow(clippy::expect_used, clippy::panic)] // Tests fail by panicking.

use i_slint_core::item_tree::ItemRc;
use i_slint_core::items::Flickable;
use i_slint_core::window::WindowInner;
use rbs_app::window_fit::{SMALLEST_WORK_AREA, content_sizes};
use rbs_app_ui::tokens_apply::{apply_tokens, slot};
use rbs_app_ui::{
    AttributesWindow, BrowserPanelWindow, BusFiltersWindow, Experience, FloatWindow, GuestWindow,
    InteractWindow, MainWindow, ObsImportWindow, ProjectorWindow, RuleWindow, SettingsWindow,
    SourceSettingsWindow, Studio, SyncMeasureWindow, Theme, Tokens, VoiceCheckWindow,
};
use rbs_ui::tokens::{Base, ThemeBody, Tokens as TokenFile};
use slint::ComponentHandle;
use std::ops::ControlFlow;

/// The windows this test checks, by component name.
const CHECKED: &[&str] = &[
    "AttributesWindow",
    "BrowserPanelWindow",
    "BusFiltersWindow",
    "FloatWindow",
    "GuestWindow",
    "InteractWindow",
    "MainWindow",
    "ObsImportWindow",
    "ProjectorWindow",
    "RuleWindow",
    "SettingsWindow",
    "SourceSettingsWindow",
    "SyncMeasureWindow",
    "VoiceCheckWindow",
];

/// Files whose windows are not RBS windows: the test probes and the empty anchor
/// window of the shared library.
const NOT_WINDOWS: &[&str] = &["overlay_probe.slint", "root.slint"];

/// The platform is per thread, and each test runs on its own.
fn platform() {
    let backend = i_slint_backend_testing::TestingBackend::new(Default::default());
    slint::platform::set_platform(Box::new(backend)).expect("the testing platform");
}

/// Dark tokens, every option level shown, then the window at the smallest size.
/// A macro: each window crate has its own `Global` implementations.
macro_rules! ready {
    ($w:expr, $expert:expr) => {{
        let w = &$w;
        let file = TokenFile::built_in().expect("the built-in tokens");
        let theme = file
            .resolve(&ThemeBody::new(Base::Dark))
            .expect("the theme resolves");
        let s = slot(&theme, "").expect("a slot");
        apply_tokens(
            &w.global::<Theme>(),
            &w.global::<Tokens>(),
            &file,
            [s.clone(), s],
        )
        .expect("the tokens apply");
        let x = w.global::<Experience>();
        x.set_advanced($expert);
        x.set_expert($expert);
        x.set_guests(true);
        w.global::<Studio>().set_ai_ready(true);
        w.window().set_size(SMALLEST_WORK_AREA);
        w.show().expect("show");
    }};
}

/// The bottom edges of the window's visible scroll areas (`Flickable`) that lie below
/// the window's own: content there can never be scrolled into view.
fn scroll_areas_below(window: &slint::Window) -> Vec<f32> {
    let height = window.size().to_logical(window.scale_factor()).height;
    let root = ItemRc::new_root(WindowInner::from_pub(window).component());
    let mut below = Vec::new();
    root.visit_descendants(|item| {
        if item.downcast::<Flickable>().is_some() && item.is_visible() {
            let g = item.geometry();
            let bottom = item.map_to_window(g.origin).y + g.height();
            if bottom > height + 0.5 {
                below.push(bottom);
            }
        }
        ControlFlow::<()>::Continue(())
    });
    below
}

/// The window's layout needs no more than the smallest screen has, and at that size
/// and at its own least size every scroll area ends inside the window.
fn fits(name: &str, window: &slint::Window) {
    let (least, _) = content_sizes(window);
    assert!(
        least.width <= SMALLEST_WORK_AREA.width && least.height <= SMALLEST_WORK_AREA.height,
        "{name} needs at least {} x {} points, more than the smallest screen's {} x {}: \
         put what may not fit in a ScrollArea",
        least.width,
        least.height,
        SMALLEST_WORK_AREA.width,
        SMALLEST_WORK_AREA.height,
    );
    for size in [SMALLEST_WORK_AREA, least] {
        if size.width <= 0.0 || size.height <= 0.0 {
            continue;
        }
        window.set_size(size);
        let below = scroll_areas_below(window);
        assert!(
            below.is_empty(),
            "{name} at {} x {}: a scroll area ends at {below:?}, below the window, so its \
             end cannot be reached (something beside it needs more height: give that a \
             ScrollArea too)",
            size.width,
            size.height,
        );
    }
}

macro_rules! check {
    ($name:expr, $make:expr) => {{
        for expert in [false, true] {
            let w = $make;
            ready!(w, expert);
            fits($name, w.window());
            w.hide().expect("hide");
        }
    }};
}

#[test]
fn every_window_is_checked() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/ui");
    let mut found = Vec::new();
    let mut stack = vec![std::path::PathBuf::from(dir)];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).expect("the ui folder") {
            let p = e.expect("an entry").path();
            if p.is_dir() {
                stack.push(p);
                continue;
            }
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if !name.ends_with(".slint") || NOT_WINDOWS.contains(&name) {
                continue;
            }
            let text = std::fs::read_to_string(&p).expect("a .slint file");
            for line in text.lines() {
                let Some(rest) = line.trim().strip_prefix("export component ") else {
                    continue;
                };
                if let Some((component, _)) = rest.split_once(" inherits Window") {
                    found.push(component.trim().to_owned());
                }
            }
        }
    }
    found.sort();
    assert_eq!(
        found, CHECKED,
        "every window in ui/ is checked by window_fit (add a new one to CHECKED and a test)"
    );
}

#[test]
fn settings_fits_in_every_section_with_the_list_open() {
    platform();
    // 0 Video, 1 Recording, 2 Stream, 3 Remote control, 4 General, 5 Appearance,
    // 6 Shortcuts, 7 Global sources, 8 Virtual camera, 9 Audio, 10 AI tools,
    // 11 Permissions, 12 Add-ons, 13 Advanced, 14 Guests.
    for section in 0..=14 {
        // Pro shows the most rows; the list open and as a rail.
        for collapsed in [false, true] {
            let w = SettingsWindow::new().expect("the window");
            w.set_section(section);
            w.set_nav_collapsed(collapsed);
            ready!(w, true);
            fits(&format!("Settings, section {section}"), w.window());
            w.hide().expect("hide");
        }
    }
}

/// Settings opens tall enough for its whole section list where the screen has room:
/// the window's preferred height holds the list without scrolling.
#[test]
fn settings_prefers_the_whole_section_list() {
    platform();
    let w = SettingsWindow::new().expect("the window");
    ready!(w, true);
    let t = w.global::<Tokens>();
    let (_, preferred) = content_sizes(w.window());
    assert!(preferred.height >= t.get_size_settings_h());
    assert!(
        preferred.height <= SMALLEST_WORK_AREA.height * 2.0,
        "a preferred height of {} is not a section list",
        preferred.height
    );
}

#[test]
fn main_and_floating_windows_fit() {
    platform();
    check!("MainWindow", MainWindow::new().expect("the window"));
    check!("FloatWindow", FloatWindow::new().expect("the window"));
}

#[test]
fn dialog_windows_fit() {
    platform();
    check!(
        "AttributesWindow",
        AttributesWindow::new().expect("the window")
    );
    check!(
        "BusFiltersWindow",
        BusFiltersWindow::new().expect("the window")
    );
    check!("GuestWindow", GuestWindow::new().expect("the window"));
    check!("InteractWindow", InteractWindow::new().expect("the window"));
    check!(
        "ObsImportWindow",
        ObsImportWindow::new().expect("the window")
    );
    check!(
        "ProjectorWindow",
        ProjectorWindow::new().expect("the window")
    );
    check!("RuleWindow", RuleWindow::new().expect("the window"));
    check!(
        "BrowserPanelWindow",
        BrowserPanelWindow::new().expect("the window")
    );
    check!(
        "SourceSettingsWindow",
        SourceSettingsWindow::new().expect("the window")
    );
    check!(
        "SyncMeasureWindow",
        SyncMeasureWindow::new().expect("the window")
    );
    check!(
        "VoiceCheckWindow",
        VoiceCheckWindow::new().expect("the window")
    );
}
