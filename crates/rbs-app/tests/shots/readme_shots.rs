//! Dark-theme README screenshots rendered headlessly with Skia:
//! - `main-window-dark`: main studio window (Preview, Vertical, Properties, Scenes, Sources, Mixer)
//! - `studio-mode-dark`: Studio mode (Preview, Transition rail, Program) + Text properties
//! - `outputs-dark`: Dual canvas (Main + Vertical) + Transform properties
//! - `command-palette-dark`: Floating VS Code-style Command Palette open over the studio
//!
//! Run with:
//! `RBS_SHOTS_DIR=/tmp/readme_shots cargo test -p rbs-app --test shots -- readme_shots:: --ignored`

#![allow(clippy::expect_used, clippy::unwrap_used)] // A tool run by hand.

use rbs_app_ui::tokens_apply::{apply_tokens, slot};
use rbs_app_ui::{
    AppMenuRow, AppMenus, BorderLook, EdgeTabData, FilterData, LoudnessData, MainWindow, MeterRow,
    Mixer, Outputs, SceneData, Shell, SourceData, Sources, StackData, Studio, TabData, TextData,
    Theme, Tokens, ToolbarData,
};
use rbs_ui::tokens::{Base, ThemeBody, Tokens as TokenFile};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

fn tab(id: &str, title: &str) -> TabData {
    TabData {
        id: id.into(),
        title: title.into(),
        known: true,
        icon: "".into(),
    }
}

fn stack(
    stack_id: i32,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    tabs: Vec<TabData>,
    active: i32,
) -> StackData {
    StackData {
        window: 0,
        stack: stack_id,
        x,
        y,
        w,
        h,
        tabs: ModelRc::new(VecModel::from(tabs)),
        active,
        collapsed: false,
        can_collapse: true,
        can_hide: true,
        takes_drop: true,
    }
}

fn colour(hex: u32) -> slint::Color {
    slint::Color::from_argb_encoded(0xff00_0000 | hex)
}

fn meter(id: i32, name: &str, icon: &str, volume_text: &str, hi: f32) -> MeterRow {
    MeterRow {
        id,
        name: name.into(),
        icon: icon.into(),
        volume: 0.84,
        volume_text: volume_text.into(),
        lo_from: 0.0,
        lo_to: hi.min(0.56),
        mi_from: 0.56,
        mi_to: hi.max(0.56),
        peak: (hi + 0.05).min(0.95),
        peak_zone: i32::from(hi > 0.56),
        live: true,
        ..Default::default()
    }
}

fn loudness() -> LoudnessData {
    LoudnessData {
        on: true,
        has: true,
        short_text: "\u{2212}14.2".into(),
        at: 0.60,
        target_at: 0.62,
        target_text: "\u{2212}14 LUFS".into(),
        over: false,
        momentary: "\u{2212}13.8 LUFS".into(),
        integrated: "\u{2212}15.1 LUFS".into(),
        range: "6.3 LU".into(),
        true_peak: "\u{2212}1.2 dBTP".into(),
        limit_text: "\u{2212}1 dBTP".into(),
    }
}

fn sample_sources() -> Vec<SourceData> {
    let mic = SourceData {
        id: 1,
        name: "Shure SM7B Microphone".into(),
        kind: "Audio input".into(),
        icon: "mic".into(),
        ok: true,
        picture: false,
        visible: true,
        kind_code: -1,
        places: 3,
        audio: true,
        volume: 0.84,
        volume_text: "\u{2212}3.2 dB".into(),
        record_separately: true,
        filters: ModelRc::new(VecModel::from(vec![
            FilterData {
                id: 1,
                name: "Noise gate".into(),
                enabled: true,
                known: true,
                gate: true,
                ..Default::default()
            },
            FilterData {
                id: 2,
                name: "Compressor".into(),
                enabled: true,
                known: true,
                ..Default::default()
            },
        ])),
        selected_filter: -1,
        ..Default::default()
    };
    let desktop = SourceData {
        id: 2,
        name: "Desktop audio".into(),
        kind: "System audio".into(),
        icon: "speaker".into(),
        ok: true,
        picture: false,
        visible: true,
        kind_code: -1,
        places: 3,
        audio: true,
        volume: 1.0,
        volume_text: "0 dB".into(),
        ..Default::default()
    };
    let camera = SourceData {
        id: 3,
        name: "Sony A7IV Camera".into(),
        kind: "Camera".into(),
        icon: "camera".into(),
        ok: true,
        picture: true,
        visible: true,
        kind_code: 3,
        places: 3,
        x: 1120.0,
        y: 220.0,
        w: 640.0,
        h: 640.0,
        pic_w: 1920,
        pic_h: 1080,
        border_look: BorderLook {
            color: "#4f8ae6".into(),
            swatch: colour(0x4f8ae6),
            ..Default::default()
        },
        ..Default::default()
    };
    let title = SourceData {
        id: 4,
        name: "Lower Third".into(),
        kind: "Text".into(),
        icon: "text".into(),
        ok: true,
        picture: true,
        visible: true,
        kind_code: -1,
        places: 2,
        x: 140.0,
        y: 820.0,
        w: 760.0,
        h: 120.0,
        pic_w: 760,
        pic_h: 120,
        ..Default::default()
    };
    let bg = SourceData {
        id: 5,
        name: "Studio Backdrop".into(),
        kind: "Image".into(),
        icon: "image".into(),
        ok: true,
        picture: true,
        visible: true,
        locked: true,
        kind_code: -1,
        places: 3,
        x: 0.0,
        y: 0.0,
        w: 1920.0,
        h: 1080.0,
        pic_w: 1920,
        pic_h: 1080,
        ..Default::default()
    };
    let hidden = SourceData {
        id: 6,
        name: "Countdown Overlay".into(),
        kind: "Text".into(),
        icon: "text".into(),
        ok: true,
        picture: true,
        visible: false,
        kind_code: -1,
        places: 1,
        ..Default::default()
    };
    vec![mic, desktop, camera, title, bg, hidden]
}

fn palette_sample_rows() -> Vec<AppMenuRow> {
    let entries = [
        ("Start recording", "record", "⇧⌘R", "record.toggle"),
        ("Go live", "stream", "⇧⌘L", "stream.toggle"),
        ("Add marker", "flag", "M", "record.marker"),
        ("Studio mode", "studio", "⇧⌘S", "canvas.studio_mode.toggle"),
        ("Delete source", "trash", "⌫", "source.delete"),
        ("Hide source", "eye-off", "H", "source.visibility.toggle"),
        ("Lock source", "lock", "L", "source.lock.toggle"),
        ("Delete scene", "trash", "", "scene.remove"),
        ("Add source", "plus", "⌘N", "source.add"),
        ("Open Settings", "gear", "⌘,", "ui.settings.open"),
    ];
    let n = entries.len() as i32;
    entries
        .into_iter()
        .enumerate()
        .map(|(i, (title, icon, shortcut, id))| {
            let idx = i as i32;
            AppMenuRow {
                kind: 1,
                title: title.into(),
                icon: icon.into(),
                shortcut: shortcut.into(),
                value: "".into(),
                id: id.into(),
                enabled: true,
                checkable: false,
                checked: false,
                reason: "".into(),
                up: if idx > 0 { idx - 1 } else { -1 },
                down: if idx + 1 < n { idx + 1 } else { -1 },
            }
        })
        .collect()
}

pub(crate) fn build_window(file: &TokenFile, studio_mode: bool) -> MainWindow {
    let theme = file
        .resolve(&ThemeBody::new(Base::Dark))
        .expect("dark theme resolves");
    let s = slot(&theme, "").expect("slot");
    let m = MainWindow::new().expect("main window");
    apply_tokens(
        &m.global::<Theme>(),
        &m.global::<Tokens>(),
        file,
        [s.clone(), s],
    )
    .expect("tokens apply");

    let shell = m.global::<Shell>();
    shell.set_workspace_name("Edit".into());
    shell.set_toolbar_visible(true);
    shell.set_toolbar(ModelRc::new(VecModel::from(vec![ToolbarData {
        id: "workspace".into(),
        title: "Edit".into(),
        kind: 1,
        enabled: true,
        checked: false,
        live: false,
        icon: "".into(),
        icon_only: false,
    }])));
    shell.set_toolbar_fixed(ModelRc::new(VecModel::from(vec![
        ToolbarData {
            id: "stream.toggle".into(),
            title: "Go live".into(),
            kind: 0,
            enabled: true,
            checked: false,
            live: false,
            icon: "stream".into(),
            icon_only: false,
        },
        ToolbarData {
            id: "record.toggle".into(),
            title: "Record".into(),
            kind: 0,
            enabled: true,
            checked: false,
            live: false,
            icon: "record".into(),
            icon_only: false,
        },
    ])));
    shell.set_streaming(true);
    shell.set_left_tabs(ModelRc::new(VecModel::from(vec![EdgeTabData {
        id: "rbs.library".into(),
        title: "Library".into(),
        icon: "library".into(),
        size: 260.0,
    }])));
    shell.set_right_tabs(ModelRc::new(VecModel::from(vec![
        EdgeTabData {
            id: "rbs.stats".into(),
            title: "Stats".into(),
            icon: "stats".into(),
            size: 260.0,
        },
        EdgeTabData {
            id: "rbs.outputs".into(),
            title: "Outputs".into(),
            icon: "stream".into(),
            size: 280.0,
        },
    ])));

    let app_menus = m.global::<AppMenus>();
    app_menus.set_search_shortcut("\u{2318}K".into());
    app_menus.on_rows(|_, _, _| ModelRc::new(VecModel::from(palette_sample_rows())));

    let studio = m.global::<Studio>();
    studio.set_state(1);
    studio.set_studio_mode(studio_mode);
    studio.set_profile_name("Default".into());
    studio.set_collection_name("Studio".into());
    studio.set_scenes(ModelRc::new(VecModel::from(vec![
        SceneData {
            id: 1,
            name: "Live".into(),
            live: true,
            preview: !studio_mode,
            number: 1,
            own_levels: false,
            active: true,
            transition_kind: 1,
            transition_ms: 300,
            ..SceneData::default()
        },
        SceneData {
            id: 2,
            name: "Coding + Cam".into(),
            live: false,
            preview: studio_mode,
            number: 2,
            own_levels: false,
            active: true,
            transition_kind: 1,
            transition_ms: 300,
            ..SceneData::default()
        },
        SceneData {
            id: 3,
            name: "Interview".into(),
            live: false,
            preview: false,
            number: 3,
            own_levels: false,
            active: true,
            transition_kind: 1,
            transition_ms: 300,
            ..SceneData::default()
        },
        SceneData {
            id: 4,
            name: "BRB".into(),
            live: false,
            preview: false,
            number: 4,
            own_levels: false,
            active: true,
            transition_kind: 1,
            transition_ms: 300,
            ..SceneData::default()
        },
    ])));
    studio.set_program_scene(1);
    studio.set_picture_panel("rbs.preview".into());
    studio.set_preview_state(0);
    studio.set_scene_preview_state(0);
    studio.set_vertical_preview_state(0);

    let sources = m.global::<Sources>();
    sources.set_sources(ModelRc::new(VecModel::from(sample_sources())));
    sources.set_selected_source(1);
    sources.set_properties_source(1);
    sources.set_properties_tab(2);

    let outputs = m.global::<Outputs>();
    outputs.set_canvas_label("1920 \u{00d7} 1080".into());
    outputs.set_canvas_rates(ModelRc::new(VecModel::from(vec![
        SharedString::from("30"),
        SharedString::from("60"),
    ])));
    outputs.set_canvas_rate(1);

    let mixer = m.global::<Mixer>();
    mixer.set_meters(ModelRc::new(VecModel::from(vec![
        meter(1, "Shure SM7B Microphone", "mic", "\u{2212}3.2 dB", 0.64),
        meter(2, "Desktop audio", "speaker", "0 dB", 0.42),
    ])));
    mixer.set_meter_scenes(2);
    mixer.set_master_meter(ModelRc::new(VecModel::from(vec![meter(
        -1,
        "Master",
        "speaker",
        "\u{2212}1.5 dB",
        0.60,
    )])));
    mixer.set_loudness_rows(ModelRc::new(VecModel::from(vec![loudness()])));

    m
}

pub(crate) fn snap(m: &MainWindow, dir: &std::path::Path, name: &str) {
    m.window()
        .dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged { scale_factor: 1.5 });
    // 2160x1350 physical at 1.5x scale = exact 1440x900 logical workspace.
    m.window().set_size(slint::PhysicalSize::new(2160, 1350));
    m.show().expect("show");
    let px = m.window().take_snapshot().expect("snapshot");
    let path = dir.join(format!("{name}-{}x{}.rgba", px.width(), px.height()));
    std::fs::write(&path, px.as_bytes()).expect("written");
    m.hide().expect("hide");
}

fn dual_canvas_stacks() -> ModelRc<StackData> {
    let left_x = 6.0;
    let top_y = 6.0;
    let top_h = 500.0;
    let bot_y = top_y + top_h + 8.0;
    let bot_h = 268.0;
    let props_w = 296.0;
    let total_w = 1364.0;
    let props_x = left_x + total_w - props_w;
    let main_area_w = total_w - props_w - 8.0;
    let vert_w = 270.0;
    let prev_w = main_area_w - vert_w - 8.0;
    let scenes_w = 240.0;
    let sources_w = 290.0;
    let mixer_w = main_area_w - scenes_w - sources_w - 16.0;
    ModelRc::new(VecModel::from(vec![
        stack(
            0,
            left_x,
            top_y,
            prev_w,
            top_h,
            vec![tab("rbs.preview", "Preview")],
            0,
        ),
        stack(
            1,
            left_x + prev_w + 8.0,
            top_y,
            vert_w,
            top_h,
            vec![tab("rbs.program?canvas=vertical", "Vertical")],
            0,
        ),
        stack(
            2,
            props_x,
            top_y,
            props_w,
            top_h + bot_h + 8.0,
            vec![
                tab("rbs.properties", "Properties"),
                tab("rbs.guests", "Guests"),
                tab("rbs.automation", "Automation"),
            ],
            0,
        ),
        stack(
            3,
            left_x,
            bot_y,
            scenes_w,
            bot_h,
            vec![tab("rbs.scenes", "Scenes")],
            0,
        ),
        stack(
            4,
            left_x + scenes_w + 8.0,
            bot_y,
            sources_w,
            bot_h,
            vec![tab("rbs.sources", "Sources")],
            0,
        ),
        stack(
            5,
            left_x + scenes_w + sources_w + 16.0,
            bot_y,
            mixer_w,
            bot_h,
            vec![tab("rbs.mixer", "Mixer")],
            0,
        ),
    ]))
}

fn studio_mode_stacks() -> ModelRc<StackData> {
    let left_x = 6.0;
    let top_y = 6.0;
    let top_h = 500.0;
    let bot_y = top_y + top_h + 8.0;
    let bot_h = 268.0;
    let props_w = 296.0;
    let total_w = 1364.0;
    let props_x = left_x + total_w - props_w;
    let main_area_w = total_w - props_w - 8.0;
    let rail_w = 96.0;
    let mon_w = (main_area_w - rail_w - 16.0) / 2.0;
    let scenes_w = 240.0;
    let sources_w = 290.0;
    let mixer_w = main_area_w - scenes_w - sources_w - 16.0;
    ModelRc::new(VecModel::from(vec![
        stack(
            0,
            left_x,
            top_y,
            mon_w,
            top_h,
            vec![tab("rbs.preview", "Preview")],
            0,
        ),
        stack(
            1,
            left_x + mon_w + 8.0,
            top_y,
            rail_w,
            top_h,
            vec![tab("rbs.transition", "Transition")],
            0,
        ),
        stack(
            2,
            left_x + mon_w + rail_w + 16.0,
            top_y,
            mon_w,
            top_h,
            vec![tab("rbs.program", "Program")],
            0,
        ),
        stack(
            3,
            props_x,
            top_y,
            props_w,
            top_h + bot_h + 8.0,
            vec![
                tab("rbs.properties", "Properties"),
                tab("rbs.guests", "Guests"),
                tab("rbs.automation", "Automation"),
            ],
            0,
        ),
        stack(
            4,
            left_x,
            bot_y,
            scenes_w,
            bot_h,
            vec![tab("rbs.scenes", "Scenes")],
            0,
        ),
        stack(
            5,
            left_x + scenes_w + 8.0,
            bot_y,
            sources_w,
            bot_h,
            vec![tab("rbs.sources", "Sources")],
            0,
        ),
        stack(
            6,
            left_x + scenes_w + sources_w + 16.0,
            bot_y,
            mixer_w,
            bot_h,
            vec![tab("rbs.mixer", "Mixer")],
            0,
        ),
    ]))
}

#[test]
#[ignore = "a tool: writes README dark-theme screenshots"]
fn readme_screenshots() {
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

    // 1. main-window-dark: Preview + Vertical + Properties (Audio) + Scenes + Sources + Mixer
    {
        let m = build_window(&file, false);
        m.set_stacks(dual_canvas_stacks());
        snap(&m, &dir, "main-window-dark");
    }

    // 2. outputs-dark: Dual Canvas + Transform Properties
    {
        let m = build_window(&file, false);
        m.global::<Sources>().set_selected_source(3);
        m.global::<Sources>().set_properties_source(3);
        m.global::<Sources>().set_properties_tab(0);
        m.set_stacks(dual_canvas_stacks());
        snap(&m, &dir, "outputs-dark");
    }

    // 3. source-settings-dark: Studio mode (Preview | Transition | Program) + Text Properties
    {
        let m = build_window(&file, true);
        let sources = m.global::<Sources>();
        sources.set_selected_source(4);
        sources.set_properties_source(4);
        sources.set_properties_tab(4);
        sources.set_text_props(TextData {
            on: true,
            id: 4,
            text: "Live Production Studio".into(),
            size: 96.0,
            color: "#ffffff".into(),
            swatch: colour(0xffffff),
            align: 2,
            outline_color: "#000000".into(),
            outline_swatch: colour(0x000000),
            shadow: true,
            shadow_color: "#4f8ae6b3".into(),
            shadow_swatch: colour(0x4f8ae6),
            shadow_x: 8.0,
            shadow_y: 12.0,
            shadow_blur: 4.0,
            background_color: "#00000099".into(),
            padding: 16.0,
            ..Default::default()
        });
        m.set_stacks(studio_mode_stacks());
        snap(&m, &dir, "source-settings-dark");
    }

    // 4. command-palette-dark: Floating Command Palette open over the studio
    {
        let m = build_window(&file, false);
        m.set_stacks(dual_canvas_stacks());
        m.global::<AppMenus>().set_palette_open(true);
        snap(&m, &dir, "command-palette-dark");
    }
}
