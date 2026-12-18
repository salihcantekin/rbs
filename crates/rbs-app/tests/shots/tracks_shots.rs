//! Screenshots of the tracks (ADR-0170 decision 9) in Dark and Light, for the owner's
//! approval of the visual change (CLAUDE.md rule 16): the Mixer's Tracks group in
//! columns and in rows, and the Recording and Stream settings' track rows. It writes
//! raw RGBA files to `RBS_SHOTS_DIR` with Skia's real pixels; it is not a check, so it
//! is ignored and run by hand:
//!
//! `RBS_SHOTS_DIR=/tmp/shots cargo test -p rbs-app --test tracks_shots -- --ignored`

#![allow(clippy::expect_used, clippy::unwrap_used)] // A tool run by hand.

use rbs_app_ui::tokens_apply::{apply_tokens, slot};
use rbs_app_ui::{
    Experience, MeterRow, Mixer, MixerProbe, Outputs, Overlays, ScaleMark, Sections, SendLevelRow,
    SettingsWindow, Studio, Theme, Tokens,
};
use rbs_ui::tokens::{Base, ThemeBody, Tokens as TokenFile};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

fn save(px: &slint::SharedPixelBuffer<slint::Rgba8Pixel>, dir: &std::path::Path, name: &str) {
    let path = dir.join(format!("{name}-{}x{}.rgba", px.width(), px.height()));
    std::fs::write(&path, px.as_bytes()).expect("written");
}

fn tokens(file: &TokenFile, base: Base, theme: &Theme<'_>, t: &Tokens<'_>) {
    let resolved = file
        .resolve(&ThemeBody::new(base))
        .expect("the theme resolves");
    let s = slot(&resolved, "").expect("a slot");
    apply_tokens(theme, t, file, [s.clone(), s]).expect("the tokens apply");
}

/// A strip lit to `level` (0 to 1 on the meter law), as the meter tick paints it.
fn strip(id: i32, name: &str, icon: &str, db: f32, level: f32) -> MeterRow {
    let lo = level.min(0.7);
    let mi = level.clamp(0.7, 0.9);
    MeterRow {
        id,
        name: name.into(),
        icon: icon.into(),
        volume: rbs_ui::fader::position_of(10f32.powf(db / 20.0)),
        volume_text: rbs_ui::fader::volume_text(10f32.powf(db / 20.0)).into(),
        lo_from: 0.0,
        lo_to: lo,
        mi_from: 0.7,
        mi_to: mi,
        hi_from: 0.9,
        hi_to: level.max(0.9),
        peak: (level + 0.04).min(1.0),
        peak_zone: if level > 0.7 { 1 } else { 0 },
        live: true,
        ..MeterRow::default()
    }
}

fn strings(items: &[&str]) -> ModelRc<SharedString> {
    ModelRc::new(VecModel::from(
        items
            .iter()
            .map(|s| SharedString::from(*s))
            .collect::<Vec<_>>(),
    ))
}

/// The Mixer with Music's Send levels card open, asked as Send levels... asks: the
/// strip that shows source 3 places the card.
fn mixer_send_levels(file: &TokenFile, columns: bool, name: &str, dir: &std::path::Path) {
    mixer_with(file, Base::Dark, columns, name, dir, |w| {
        let row = |bus: &str, title: &str, level: f32| SendLevelRow {
            bus: bus.into(),
            title: title.into(),
            level,
            text: format!("{} %", (level * 100.0).round() as i32).into(),
        };
        let m = w.global::<Mixer>();
        m.set_send_levels(ModelRc::new(VecModel::from(vec![
            row("main", "Master", 1.0),
            row("No music", "No music", 0.0),
            row("Voice only", "Voice only", 0.5),
        ])));
        m.set_send_levels_asked_source(3);
        m.set_send_levels_asked(m.get_send_levels_asked() + 1);
    });
}

fn mixer(file: &TokenFile, base: Base, columns: bool, name: &str, dir: &std::path::Path) {
    mixer_with(file, base, columns, name, dir, |_| {});
}

fn mixer_with(
    file: &TokenFile,
    base: Base,
    columns: bool,
    name: &str,
    dir: &std::path::Path,
    more: impl FnOnce(&MixerProbe),
) {
    let w = MixerProbe::new().expect("the probe");
    tokens(file, base, &w.global::<Theme>(), &w.global::<Tokens>());
    w.global::<Experience>().set_advanced(true);
    let g = w.global::<Studio>();
    g.set_state(1);
    let sources = vec![
        strip(1, "Mic", "mic", 0.0, 0.62),
        strip(2, "Game audio", "speaker", -6.0, 0.55),
        strip(3, "Music", "speaker", -12.0, 0.4),
    ];
    let values = strings(&["-12 dB", "-16 dB", "-24 dB"]);
    w.global::<Mixer>()
        .set_meters(ModelRc::new(VecModel::from(sources)));
    w.global::<Mixer>().set_meter_values(values);
    w.global::<Mixer>().set_meter_scenes(3);
    w.global::<Mixer>()
        .set_master_meter(ModelRc::new(VecModel::from(vec![strip(
            -1, "Master", "speaker", 0.0, 0.68,
        )])));
    w.global::<Mixer>()
        .set_master_meter_values(strings(&["-10 dB"]));
    let mut muted = strip(1, "Voice only", "speaker", 0.0, 0.0);
    muted.muted = true;
    w.global::<Mixer>()
        .set_track_meters(ModelRc::new(VecModel::from(vec![
            strip(0, "No music", "speaker", 0.0, 0.64),
            muted,
        ])));
    w.global::<Mixer>()
        .set_track_meter_values(strings(&["-11 dB", "silent"]));
    let scale: Vec<ScaleMark> = [("-60", 0.0), ("-40", 0.33), ("-20", 0.67), ("0", 1.0)]
        .into_iter()
        .map(|(l, at)| ScaleMark {
            label: l.into(),
            at,
        })
        .collect();
    w.global::<Mixer>()
        .set_scale(ModelRc::new(VecModel::from(scale)));
    w.global::<Sections>()
        .set_mixer_orientation(if columns { 2 } else { 1 });
    let size = if columns {
        slint::LogicalSize::new(820.0, 320.0)
    } else {
        slint::LogicalSize::new(360.0, 620.0)
    };
    if name.contains("send-levels") {
        // The owner reviews at scale factor 2 (1x makes icons look hand-drawn).
        w.window()
            .dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged { scale_factor: 2.0 });
        w.window().set_size(slint::PhysicalSize::new(
            (size.width * 2.0) as u32,
            (size.height * 2.0) as u32,
        ));
    } else {
        w.window().set_size(size);
    }
    w.show().expect("show");
    more(&w);
    // The card is placed after the strips are laid out: one more frame.
    let _ = w.window().take_snapshot();
    let open = w.global::<Overlays>().get_send_levels_open();
    save(&w.window().take_snapshot().expect("a snapshot"), dir, name);
    if name.contains("send-levels") {
        assert!(open, "the strip of source 3 opened the card");
    }
    w.hide().expect("hide");
}

fn settings(file: &TokenFile, base: Base, section: i32, name: &str, dir: &std::path::Path) {
    let w = SettingsWindow::new().expect("the settings window");
    tokens(file, base, &w.global::<Theme>(), &w.global::<Tokens>());
    w.global::<Experience>().set_advanced(true);
    let g = w.global::<Studio>();
    g.set_state(1);
    w.global::<Outputs>().set_rec_form_idle(true);
    w.global::<Outputs>().set_st_form_idle(true);
    w.global::<Outputs>().set_out_folder("~/Movies".into());
    w.global::<Outputs>()
        .set_out_containers(strings(&["MKV", "MP4", "MOV"]));
    w.global::<Outputs>().set_out_container(0);
    w.global::<Outputs>()
        .set_out_tracks(strings(&["Master", "No music", "Voice only"]));
    w.global::<Outputs>()
        .set_out_tracks_on(ModelRc::new(VecModel::from(vec![true, true, false])));
    w.global::<Outputs>()
        .set_st_audio_buses(strings(&["Master", "No music", "Voice only"]));
    w.global::<Outputs>().set_st_audio_bus(1);
    w.set_section(section);
    w.window().set_size(slint::LogicalSize::new(960.0, 900.0));
    w.show().expect("show");
    save(&w.window().take_snapshot().expect("a snapshot"), dir, name);
    w.hide().expect("hide");
}

#[test]
#[ignore = "a tool: writes screenshots for the owner's approval"]
fn tracks_screenshots() {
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
    mixer_send_levels(&file, true, "send-levels-columns-dark", &dir);
    mixer_send_levels(&file, false, "send-levels-rows-dark", &dir);
    for (base, b) in [(Base::Dark, "dark"), (Base::Light, "light")] {
        mixer(&file, base, true, &format!("mixer-columns-{b}"), &dir);
        mixer(&file, base, false, &format!("mixer-rows-{b}"), &dir);
        settings(&file, base, 1, &format!("recording-{b}"), &dir);
        settings(&file, base, 2, &format!("stream-{b}"), &dir);
    }
}
