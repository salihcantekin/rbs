//! Screenshots of the Automation panel and the Rule window in the Dark theme for the
//! owner's approval (CLAUDE.md rule 16). Raw RGBA files go to `RBS_SHOTS_DIR`; not a
//! check, so it is ignored and run by hand:
//!
//! `RBS_SHOTS_DIR=/tmp/shots cargo test -p rbs-app --test automation_shots -- --ignored`

#![allow(clippy::expect_used, clippy::unwrap_used)] // A tool run by hand.

use rbs_app_ui::tokens_apply::{apply_tokens, slot};
use rbs_app_ui::{
    Automation, AutomationRuleRow, MainWindow, Rule, RuleActionData, RulePartData, RuleWindow,
    SettingFieldData, StackData, Studio, TabData, Theme, Tokens,
};
use rbs_ui::tokens::{Base, ThemeBody, Tokens as TokenFile};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

fn model<T: Clone + 'static>(v: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(v))
}

fn strings(v: &[&str]) -> ModelRc<SharedString> {
    model(v.iter().map(|s| SharedString::from(*s)).collect())
}

fn rule(id: i32, name: &str, summary: &str, status: &str) -> AutomationRuleRow {
    AutomationRuleRow {
        id,
        name: name.into(),
        enabled: true,
        summary: summary.into(),
        status: status.into(),
        problem: false,
        author: "".into(),
        can_run: true,
    }
}

fn save(dir: &std::path::Path, name: &str, w: &slint::Window) {
    let px = w.take_snapshot().expect("a snapshot");
    let path = dir.join(format!("{name}-{}x{}.rgba", px.width(), px.height()));
    std::fs::write(path, px.as_bytes()).expect("written");
}

fn panel(file: &TokenFile, dir: &std::path::Path, name: &str, setup: impl Fn(&Automation<'_>)) {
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
    m.global::<Studio>().set_state(1);
    let g = m.global::<Automation>();
    g.set_ready(true);
    setup(&g);
    let tab = TabData {
        id: "rbs.automation".into(),
        title: "Automation".into(),
        known: true,
        icon: "".into(),
    };
    m.set_stacks(model(vec![StackData {
        window: 0,
        stack: 0,
        x: 16.0,
        y: 48.0,
        w: 360.0,
        h: 440.0,
        tabs: model(vec![tab]),
        active: 0,
        collapsed: false,
        can_collapse: true,
        can_hide: true,
        takes_drop: true,
    }]));
    m.window().set_size(slint::LogicalSize::new(392.0, 560.0));
    m.show().expect("show");
    save(dir, name, m.window());
    m.hide().expect("hide");
}

fn field(key: &str, label: &str, control: i32) -> SettingFieldData {
    SettingFieldData {
        key: key.into(),
        label: label.into(),
        control,
        index: -1,
        ..Default::default()
    }
}

fn rule_window(file: &TokenFile, dir: &std::path::Path) {
    let theme = file.resolve(&ThemeBody::new(Base::Dark)).expect("resolves");
    let s = slot(&theme, "").expect("a slot");
    let w = RuleWindow::new().expect("the rule window");
    apply_tokens(
        &w.global::<Theme>(),
        &w.global::<Tokens>(),
        file,
        [s.clone(), s],
    )
    .expect("the tokens apply");
    let g = w.global::<Rule>();
    g.set_title("Edit rule".into());
    g.set_name("Zoom call".into());
    g.set_name_serial(1);
    g.set_trigger_types(strings(&[
        "Run by hand",
        "App comes to the front",
        "Audio level",
        "Stream or recording changes",
        "Time",
    ]));
    g.set_trigger(RulePartData {
        type_index: 1,
        fields: model(vec![
            SettingFieldData {
                text: "us.zoom.xos".into(),
                help: "The program file on Windows, the bundle id on macOS.".into(),
                suggestions: strings(&[
                    "Finder (com.apple.finder)",
                    "Safari (com.apple.Safari)",
                    "Zoom (us.zoom.xos)",
                ]),
                suggest_index: 2,
                suggest_label: "Running apps".into(),
                suggest_placeholder: "Choose a running app".into(),
                ..field("app", "App", 3)
            },
            SettingFieldData {
                options: strings(&["Comes to the front", "Leaves the front"]),
                index: 0,
                ..field("when", "When", 2)
            },
        ]),
    });
    g.set_condition_types(strings(&[
        "Scene on air",
        "Output running",
        "Between times",
    ]));
    g.set_conditions(model(vec![RulePartData {
        type_index: 1,
        fields: model(vec![
            SettingFieldData {
                options: strings(&["Stream", "Recording"]),
                index: 0,
                ..field("output", "Output", 2)
            },
            SettingFieldData {
                on: true,
                ..field("running", "Running", 1)
            },
        ]),
    }]));
    g.set_action_kinds(strings(&[
        "Switch scene",
        "Start recording",
        "Stop recording",
        "Go live",
        "End stream",
        "Mute source",
        "Unmute source",
        "Show source",
        "Hide source",
        "Save replay",
        "Any command",
    ]));
    g.set_any_kind(10);
    g.set_actions(model(vec![
        RuleActionData {
            kind: 0,
            fields: model(vec![SettingFieldData {
                options: strings(&["Game", "Meeting", "BRB"]),
                index: 1,
                placeholder: "Choose a scene".into(),
                dropdown: true,
                ..field("scene", "Scene", 2)
            }]),
            ..Default::default()
        },
        RuleActionData {
            kind: 5,
            fields: model(vec![SettingFieldData {
                options: strings(&["Mic", "Desktop audio", "Music"]),
                index: 2,
                placeholder: "Choose a source".into(),
                dropdown: true,
                ..field("source", "Source", 2)
            }]),
            delay: 1.0,
            ..Default::default()
        },
        RuleActionData {
            kind: 10,
            method: "record.start".into(),
            params: "{\"profile\": \"default\"}".into(),
            ..Default::default()
        },
    ]));
    g.set_advanced(true);
    g.set_cooldown(2.0);
    g.set_priority(0);
    // Scale 2, as the owner sees it on a Retina screen.
    w.window()
        .dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged { scale_factor: 2.0 });
    w.window().set_size(slint::PhysicalSize::new(1280, 2560));
    w.show().expect("show");
    save(dir, "rule-window", w.window());
    w.hide().expect("hide");
}

#[test]
#[ignore = "a tool: writes screenshots for the owner's approval"]
fn automation_screenshots() {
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
        model(vec![
            rule(
                1,
                "Zoom call",
                "When zoom.exe comes to the front, switch to Meeting and 1 more",
                "Ran 2 min ago",
            ),
            AutomationRuleRow {
                author: "Deck".into(),
                ..rule(
                    2,
                    "Start recording",
                    "When the stream starts, start recording",
                    "",
                )
            },
            AutomationRuleRow {
                problem: true,
                can_run: false,
                ..rule(
                    3,
                    "BRB on silence",
                    "When a missing source goes quiet, switch to BRB",
                    "The source 7 no longer exists",
                )
            },
            AutomationRuleRow {
                enabled: false,
                can_run: false,
                ..rule(
                    4,
                    "Intro at 20:00",
                    "Every day at 20:00, switch to Intro",
                    "",
                )
            },
        ])
    };
    panel(&file, &dir, "automation-panel", |g| {
        g.set_state_text("Automation on · 4 rules".into());
        g.set_rules(rows());
    });
    panel(&file, &dir, "automation-panel-limit", |g| {
        g.set_state_text("Paused: too many actions in a short time".into());
        g.set_paused(true);
        g.set_by_limit(true);
        g.set_rules(rows());
    });
    panel(&file, &dir, "automation-panel-empty", |g| {
        g.set_rules(model(Vec::new()));
    });
    rule_window(&file, &dir);
    media_ended(&file, &dir);
    studio_event_scene(&file, &dir);
}

/// The Studio event trigger's Scene filter (owner, 2026-12-20; protocol 1.173): hidden
/// for Recording started, shown for Scene on air changed with Any scene first.
fn studio_event_scene(file: &TokenFile, dir: &std::path::Path) {
    let events = [
        "Stream started",
        "Stream stopped",
        "Recording started",
        "Recording stopped",
        "Scene on air changed",
        "Transition finished",
    ];
    let shot = |name: &str, event: i32, scene: Option<SettingFieldData>| {
        let theme = file.resolve(&ThemeBody::new(Base::Dark)).expect("resolves");
        let s = slot(&theme, "").expect("a slot");
        let w = RuleWindow::new().expect("the rule window");
        apply_tokens(
            &w.global::<Theme>(),
            &w.global::<Tokens>(),
            file,
            [s.clone(), s],
        )
        .expect("the tokens apply");
        let g = w.global::<Rule>();
        g.set_title("New rule".into());
        g.set_name("Intro when recording starts".into());
        g.set_name_serial(1);
        g.set_trigger_types(strings(&[
            "Run by hand",
            "App comes to the front",
            "Audio level",
            "Studio event",
            "Time",
            "Media ended",
        ]));
        let mut fields = vec![SettingFieldData {
            options: strings(&events),
            index: event,
            dropdown: true,
            ..field("event", "Event", 2)
        }];
        fields.extend(scene);
        g.set_trigger(RulePartData {
            type_index: 3,
            fields: model(fields),
        });
        g.set_condition_types(strings(&[
            "Scene on air",
            "Output running",
            "Between times",
        ]));
        g.set_action_kinds(strings(&["Switch scene", "Start recording", "Any command"]));
        g.set_any_kind(2);
        g.set_actions(model(vec![RuleActionData {
            kind: 0,
            fields: model(vec![SettingFieldData {
                options: strings(&["Scene", "Intro", "Main"]),
                index: 1,
                placeholder: "Choose a scene".into(),
                dropdown: true,
                ..field("scene", "Scene", 2)
            }]),
            ..Default::default()
        }]));
        // Scale 2, as the owner sees it on a Retina screen.
        w.window()
            .dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged { scale_factor: 2.0 });
        w.window().set_size(slint::PhysicalSize::new(1280, 1640));
        w.show().expect("show");
        save(dir, name, w.window());
        w.hide().expect("hide");
    };
    shot("rule-recording-started-no-scene", 2, None);
    shot(
        "rule-scene-changed-any-scene",
        4,
        Some(SettingFieldData {
            options: strings(&["Any scene", "Scene", "Intro", "Main"]),
            index: 0,
            placeholder: "Choose a scene".into(),
            dropdown: true,
            help: "Only when this scene goes on air. For a scene change or a finished transition."
                .into(),
            ..field("scene", "Scene", 2)
        }),
    );
}

/// The Media ended trigger (ADR-0200 decision 13): the panel row and the Rule window
/// with the trigger chosen, as the registry lists the trigger types.
fn media_ended(file: &TokenFile, dir: &std::path::Path) {
    panel(file, dir, "automation-panel-media-ended", |g| {
        g.set_state_text("Automation on · 2 rules".into());
        g.set_rules(model(vec![
            rule(
                1,
                "After the intro",
                "When Intro video ends, switch to Live",
                "Ran 2 min ago",
            ),
            rule(
                2,
                "Zoom call",
                "When zoom.exe comes to the front, switch to Meeting",
                "",
            ),
        ]));
    });
    let theme = file.resolve(&ThemeBody::new(Base::Dark)).expect("resolves");
    let s = slot(&theme, "").expect("a slot");
    let w = RuleWindow::new().expect("the rule window");
    apply_tokens(
        &w.global::<Theme>(),
        &w.global::<Tokens>(),
        file,
        [s.clone(), s],
    )
    .expect("the tokens apply");
    let g = w.global::<Rule>();
    g.set_title("Edit rule".into());
    g.set_name("After the intro".into());
    g.set_name_serial(1);
    g.set_trigger_types(strings(&[
        "Run by hand",
        "App in front",
        "Sound level",
        "Studio event",
        "Time",
        "Media ended",
    ]));
    g.set_trigger(RulePartData {
        type_index: 5,
        fields: model(vec![SettingFieldData {
            // Only media files and slide shows (2026-12-18).
            options: strings(&["Intro video", "Slides"]),
            index: 0,
            placeholder: "Choose a source".into(),
            help: "A media file or slide show. Fires when it plays to its end with Loop off."
                .into(),
            dropdown: true,
            ..field("source", "Source", 2)
        }]),
    });
    g.set_condition_types(strings(&[
        "Scene on air",
        "Stream or recording",
        "Time window",
    ]));
    g.set_conditions(model(Vec::new()));
    g.set_action_kinds(strings(&["Switch scene", "Any command"]));
    g.set_any_kind(1);
    g.set_actions(model(vec![RuleActionData {
        kind: 0,
        fields: model(vec![SettingFieldData {
            options: strings(&["Intro", "Live", "BRB"]),
            index: 1,
            placeholder: "Choose a scene".into(),
            dropdown: true,
            ..field("scene", "Scene", 2)
        }]),
        ..Default::default()
    }]));
    // The source loops, so the note with Turn off Loop shows.
    g.set_loop_note(true);
    // Scale 2, as the owner sees it on a Retina screen.
    w.window()
        .dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged { scale_factor: 2.0 });
    w.window().set_size(slint::PhysicalSize::new(1280, 1700));
    w.show().expect("show");
    save(dir, "rule-window-media-ended", w.window());
    w.hide().expect("hide");
}
