//! Screenshots of a noise gate's bar in Properties (spec `audio-filters.md`, "Noise gate
//! level bar"), in Dark, for the owner's approval (CLAUDE.md rule 16): the bar as Slint
//! draws it, which is also the geometry of its native layer (ADR-0035,
//! `rbs_ui::meter::BarKind::Gate`). Raw RGBA files go to `RBS_SHOTS_DIR`; this is not a
//! check, so it is ignored and run by hand:
//!
//! `RBS_SHOTS_DIR=/tmp/shots cargo test -p rbs-app --test gate_bar_shots -- --ignored`

#![allow(clippy::expect_used, clippy::unwrap_used)] // A tool run by hand.

use rbs_app_ui::tokens_apply::{apply_tokens, slot};
use rbs_app_ui::{FilterData, FilterLevels, PropertiesProbe, SourceData, Sources, Theme, Tokens};
use rbs_ui::tokens::{Base, ThemeBody, Tokens as TokenFile};
use slint::{ComponentHandle, ModelRc, VecModel};

#[test]
#[ignore = "a tool: writes screenshots for the owner's approval"]
fn gate_bar_screenshots() {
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
    let theme = file
        .resolve(&ThemeBody::new(Base::Dark))
        .expect("the theme resolves");
    let s = slot(&theme, "").expect("a slot");
    for (name, input, reduction) in [("quiet", 0.2, 0.6), ("speaking", 0.75, 0.0)] {
        let w = PropertiesProbe::new().expect("the probe window");
        apply_tokens(
            &w.global::<Theme>(),
            &w.global::<Tokens>(),
            &file,
            [s.clone(), s.clone()],
        )
        .expect("the tokens apply");
        let g = w.global::<Sources>();
        g.on_filter_levels(move |_| FilterLevels { input, reduction });
        let gate = FilterData {
            id: 3,
            name: "Noise gate".into(),
            enabled: true,
            known: true,
            gate: true,
            bar_label: "Input level".into(),
            close_pos: 0.4,
            open_pos: 0.5,
            ..Default::default()
        };
        g.set_sources(ModelRc::new(VecModel::from(vec![SourceData {
            id: 7,
            name: "Mic".into(),
            kind: "Microphone".into(),
            icon: "mic".into(),
            status: "Running".into(),
            ok: true,
            audio: true,
            visible: true,
            kind_code: -1,
            places: 1,
            filters: ModelRc::new(VecModel::from(vec![gate])),
            selected_filter: 3,
            ..Default::default()
        }])));
        g.set_properties_source(7);
        g.set_properties_tab(2);
        w.window().set_size(slint::LogicalSize::new(380.0, 720.0));
        w.show().expect("show");
        // The bar's timer reads the levels after its first period.
        for _ in 0..3 {
            i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(40));
        }
        let px = w.window().take_snapshot().expect("a snapshot");
        let path = dir.join(format!(
            "gate-{name}-dark-{}x{}.rgba",
            px.width(),
            px.height()
        ));
        std::fs::write(&path, px.as_bytes()).expect("written");
        w.hide().expect("hide");
    }
}
