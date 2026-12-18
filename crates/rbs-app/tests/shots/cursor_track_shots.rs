//! Screenshots of Cursor as a separate track (ADR-0247 decision 2, ADR-0249) in Dark,
//! for the owner's approval of the changed rows (CLAUDE.md rule 16): the Source
//! settings window's Show the cursor and Pointer halo's Show the cursor, each free
//! and locked, and the new Settings › Recording card off and on. Raw RGBA files go
//! to `RBS_SHOTS_DIR` at scale factor 2; it is not a check, so it is ignored:
//!
//! `RBS_SHOTS_DIR=/tmp/shots cargo test -p rbs-app --test shots cursor_track_shots:: -- --ignored`

#![allow(clippy::expect_used, clippy::unwrap_used)] // A tool run by hand.

use rbs_app_ui::tokens_apply::{apply_tokens, slot};
use rbs_app_ui::{
    Experience, FilterData, FilterFieldData, MainWindow, Outputs, PropertiesProbe, SettingsWindow,
    Shell, SourceData, SourceSettingsData, SourceSettingsWindow, Sources, Studio, Theme, Tokens,
};
use rbs_ui::tokens::{Base, ThemeBody, Tokens as TokenFile};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

fn tokens(file: &TokenFile, theme: &Theme<'_>, t: &Tokens<'_>) {
    let resolved = file
        .resolve(&ThemeBody::new(Base::Dark))
        .expect("the theme resolves");
    let s = slot(&resolved, "").expect("a slot");
    apply_tokens(theme, t, file, [s.clone(), s]).expect("the tokens apply");
}

/// Scale factor 2 (owner, 2026-12-11: 1x makes icons look hand-drawn), then `size`
/// in logical pixels, then shown.
fn show(w: &slint::Window, width: f32, height: f32) {
    w.dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged { scale_factor: 2.0 });
    w.set_size(slint::PhysicalSize::new(
        (width * 2.0) as u32,
        (height * 2.0) as u32,
    ));
}

fn save(w: &slint::Window, dir: &std::path::Path, name: &str) {
    w.take_snapshot().expect("a first frame");
    let px = w.take_snapshot().expect("a snapshot");
    let path = dir.join(format!("{name}-dark-{}x{}.rgba", px.width(), px.height()));
    std::fs::write(&path, px.as_bytes()).expect("written");
}

fn strings(v: &[&str]) -> ModelRc<SharedString> {
    ModelRc::new(VecModel::from(
        v.iter().map(|s| SharedString::from(*s)).collect::<Vec<_>>(),
    ))
}

fn source_settings(file: &TokenFile, dir: &std::path::Path, locked: bool) {
    let w = SourceSettingsWindow::new().expect("the window");
    tokens(file, &w.global::<Theme>(), &w.global::<Tokens>());
    w.global::<Outputs>().set_rec_cursor_on(locked);
    let data = SourceSettingsData {
        id: 5,
        name: "Display 1".into(),
        kind_code: 0,
        rates: strings(&["15 fps", "24 fps", "30 fps", "60 fps"]),
        rate_index: 2,
        has_cursor: true,
        cursor: true,
        ..Default::default()
    };
    w.global::<Sources>()
        .set_source_settings(ModelRc::new(VecModel::from(vec![data])));
    show(w.window(), 460.0, 640.0);
    w.show().expect("show");
    let name = if locked {
        "source-settings-locked"
    } else {
        "source-settings-free"
    };
    save(w.window(), dir, name);
    w.hide().expect("hide");
}

fn halo(file: &TokenFile, dir: &std::path::Path, locked: bool) {
    let w = PropertiesProbe::new().expect("the probe window");
    tokens(file, &w.global::<Theme>(), &w.global::<Tokens>());
    w.global::<Outputs>().set_rec_cursor_on(locked);
    let look = FilterFieldData {
        label: "Look".into(),
        kind: 4,
        options: strings(&["Halo", "Laser"]),
        choice: 0,
        default_text: "Halo".into(),
        ..Default::default()
    };
    let filter = FilterData {
        id: 1,
        name: "Pointer halo".into(),
        enabled: true,
        known: true,
        // The source's own Show the cursor, on (2).
        cursor: 2,
        fields: ModelRc::new(VecModel::from(vec![look])),
        ..Default::default()
    };
    let g = w.global::<Sources>();
    g.set_sources(ModelRc::new(VecModel::from(vec![SourceData {
        id: 7,
        name: "Display 1".into(),
        kind: "Screen capture".into(),
        icon: "display".into(),
        status: "Live".into(),
        ok: true,
        picture: true,
        visible: true,
        places: 1,
        perm_kind: -1,
        filters: ModelRc::new(VecModel::from(vec![filter])),
        selected_filter: 1,
        ..Default::default()
    }])));
    g.set_properties_source(7);
    g.set_properties_tab(1);
    show(w.window(), 380.0, 760.0);
    w.show().expect("show");
    let name = if locked { "halo-locked" } else { "halo-free" };
    save(w.window(), dir, name);
    w.hide().expect("hide");
}

fn recording_card(file: &TokenFile, dir: &std::path::Path, on: bool) {
    let w = SettingsWindow::new().expect("the settings window");
    tokens(file, &w.global::<Theme>(), &w.global::<Tokens>());
    w.global::<Experience>().set_advanced(false);
    w.global::<Studio>().set_state(1);
    let o = w.global::<Outputs>();
    o.set_rec_form_idle(true);
    o.set_out_folder("~/Movies".into());
    o.set_out_containers(strings(&["MKV", "MP4", "MOV"]));
    o.set_out_container(0);
    o.set_rec_separate_on(true);
    o.set_rec_separate_limit(4);
    o.set_rec_cursor_on(on);
    o.set_rec_cursor_render(true);
    o.set_rec_cursor_sizes(strings(&[
        "50 %", "75 %", "100 %", "150 %", "200 %", "300 %",
    ]));
    o.set_rec_cursor_size(if on { 3 } else { 2 });
    w.set_section(1);
    // Tall enough for the whole Recording page, so the card is in the picture.
    show(w.window(), 900.0, 3200.0);
    w.show().expect("show");
    let name = if on {
        "recording-cursor-on"
    } else {
        "recording-cursor-off"
    };
    save(w.window(), dir, name);
    w.hide().expect("hide");
}

/// The quit question while the cursor layer is being made (ADR-0247 decision 9).
fn quit_layer(file: &TokenFile, dir: &std::path::Path) {
    let w = MainWindow::new().expect("the main window");
    tokens(file, &w.global::<Theme>(), &w.global::<Tokens>());
    let g = w.global::<Shell>();
    g.set_quit_ending(4);
    g.set_quit_layer_percent(42);
    g.set_quit_confirm(true);
    show(w.window(), 1280.0, 240.0);
    w.show().expect("show");
    save(w.window(), dir, "quit-cursor-layer");
    w.hide().expect("hide");
}

/// The status bar while a cursor layer is made (`waiting`: an output is live) with
/// two owed layers offered (ADR-0247 decision 9), as the studio publishes them.
fn status_bar(file: &TokenFile, dir: &std::path::Path, waiting: bool) {
    use rbs_app::status_bar_view::BarView;
    use rbs_ui::status_bar::{Class, StatusItem};
    let w = MainWindow::new().expect("the main window");
    tokens(file, &w.global::<Theme>(), &w.global::<Tokens>());
    let o = w.global::<Outputs>();
    o.set_canvas_label("1920 × 1080".into());
    w.global::<Studio>().set_profile_name("Default".into());
    w.global::<Studio>().set_collection_name("Show".into());
    if waiting {
        w.global::<Shell>().set_live_state(1);
        w.global::<Shell>().set_streaming(true);
        w.global::<Shell>().set_live_duration("0:12:31".into());
    }
    let layer = if waiting {
        "Cursor layer waits while live · 42 %"
    } else {
        "Cursor layer 42 %"
    };
    let bar = BarView::install(&w);
    for item in [
        StatusItem::new("rec-note", Class::Info, "Saved RBS 2026-12-18 14-30-06.mkv")
            .icon("folder")
            .actionable(true),
        StatusItem::new("cursor-layer", Class::Info, layer).named("Cursor layer"),
        StatusItem::new("cursor-owed", Class::Control, "2 cursor layers not made")
            .named("Cursor layers")
            .icon("play")
            .tip("Make the owed cursor layers")
            .actionable(true),
    ] {
        bar.set(&item.id.clone(), Some(item));
    }
    bar.flush();
    show(w.window(), 1600.0, 240.0);
    w.show().expect("show");
    let _ = w.window().take_snapshot(); // a first frame lays the bar out
    slint::platform::update_timers_and_animations(); // the items are placed
    let name = if waiting {
        "status-layer-waiting"
    } else {
        "status-layer"
    };
    save(w.window(), dir, name);
    w.hide().expect("hide");
}

#[test]
#[ignore = "a tool: writes screenshots for the owner's approval"]
fn cursor_track_screenshots() {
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
    for locked in [false, true] {
        source_settings(&file, &dir, locked);
        halo(&file, &dir, locked);
        recording_card(&file, &dir, locked);
    }
    quit_layer(&file, &dir);
    status_bar(&file, &dir, false);
    status_bar(&file, &dir, true);
}
