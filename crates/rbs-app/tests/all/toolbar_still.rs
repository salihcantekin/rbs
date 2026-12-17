//! Go live, Record and everything right of them keep their places when a recording or
//! stream starts, pauses or stops (a viewer's report, 2026-12-17: pressing Stop moved
//! every button left of it, the search pill included; owner's choice the same day).
//! The main window is rendered with Skia through a recording's steps; Go live is the
//! only accent-filled control right of the window's middle, so its left and right
//! edges are the columns where the accent shows on the toolbar row's middle line. The
//! row's right end (Settings and the window buttons) must not change at all, and the
//! search pill keeps its width.

#![allow(clippy::expect_used, clippy::unwrap_used)] // Tests fail by panicking.

use rbs_app_ui::tokens_apply::{apply_tokens, slot};
use rbs_app_ui::{MainWindow, Outputs, Shell, Studio, Theme, Tokens, ToolbarData};
use rbs_ui::tokens::{Base, ThemeBody, Tokens as TokenFile};
use slint::{ComponentHandle, ModelRc, VecModel};

use crate::effects_render::on_the_platform_thread;

const W: u32 = 1280;
const H: u32 = 720;

#[derive(Clone, Copy, Debug)]
enum Step {
    Idle,
    Starting,
    Recording,
    Paused,
    Stopping,
    LiveAndRecording,
}

fn item(id: &str, title: &str, icon: &str) -> ToolbarData {
    ToolbarData {
        id: id.into(),
        title: title.into(),
        kind: 0,
        enabled: true,
        checked: false,
        live: false,
        icon: icon.into(),
        icon_only: false,
    }
}

/// The toolbar row's middle line, as RGBA pixels, and the search pill's width.
fn row(step: Step, vertical: bool) -> (Vec<[u8; 4]>, f32, slint::Color) {
    let w = MainWindow::new().expect("the main window");
    let file = TokenFile::built_in().unwrap();
    let theme = file.resolve(&ThemeBody::new(Base::Dark)).expect("theme");
    let s = slot(&theme, "").expect("a slot");
    apply_tokens(
        &w.global::<Theme>(),
        &w.global::<Tokens>(),
        &file,
        [s.clone(), s],
    )
    .expect("the tokens apply");
    let sh = w.global::<Shell>();
    sh.set_custom_caption(true);
    sh.set_toolbar_visible(true);
    sh.set_vertical_outputs(vertical);
    w.global::<Studio>().set_show_settings_button(true);
    let out = w.global::<Outputs>();
    let mut go = item("stream.toggle", "Go live", "bolt");
    let mut rec = item("record.toggle", "Record", "dot");
    let running = |t: &mut ToolbarData, title: &str| {
        t.title = title.into();
        t.icon = "stop".into();
        t.live = true;
        t.checked = true;
    };
    match step {
        Step::Idle => sh.set_live_state(0),
        Step::Starting => {
            running(&mut rec, "Stop recording");
            sh.set_live_state(2);
        }
        Step::Recording | Step::Paused => {
            running(&mut rec, "Stop recording");
            out.set_rec_pausable(true);
            out.set_rec_paused(matches!(step, Step::Paused));
            sh.set_live_state(2);
        }
        Step::Stopping => {
            rec.enabled = false;
            sh.set_live_state(2);
        }
        Step::LiveAndRecording => {
            running(&mut go, "End stream");
            running(&mut rec, "Stop recording");
            out.set_rec_pausable(true);
            out.set_st_holdable(true);
            sh.set_live_state(3);
        }
    }
    sh.set_toolbar_fixed(ModelRc::new(VecModel::from(vec![go, rec])));
    w.window().set_size(slint::PhysicalSize::new(W, H));
    w.show().expect("show");
    let _ = w.window().take_snapshot(); // a first frame lays the bar out
    let px = w.window().take_snapshot().expect("a snapshot");
    let width = px.width() as usize;
    let mid = (w.get_frame_bar_height() / 2.0) as usize;
    let line = px.as_slice()[mid * width..(mid + 1) * width]
        .iter()
        .map(|p| [p.r, p.g, p.b, p.a])
        .collect();
    let pill = w.get_frame_pill_width();
    let accent = w.global::<Theme>().get_accent();
    w.hide().expect("hide");
    (line, pill, accent)
}

/// Go live's left and right edge: the first and last column right of the middle
/// whose pixel is near the accent colour.
fn go_live(line: &[[u8; 4]], accent: slint::Color) -> (usize, usize) {
    let near = |p: &[u8; 4]| {
        (i32::from(p[0]) - i32::from(accent.red())).abs() < 40
            && (i32::from(p[1]) - i32::from(accent.green())).abs() < 40
            && (i32::from(p[2]) - i32::from(accent.blue())).abs() < 40
    };
    let start = line.len() / 2;
    let cols: Vec<usize> = (start..line.len()).filter(|x| near(&line[*x])).collect();
    assert!(
        !cols.is_empty(),
        "Go live's accent fill is right of the middle"
    );
    (cols[0], cols[cols.len() - 1])
}

#[test]
fn starting_pausing_and_stopping_moves_no_toolbar_button() {
    on_the_platform_thread(|| {
        for vertical in [false, true] {
            let (idle, idle_pill, accent) = row(Step::Idle, vertical);
            let at = go_live(&idle, accent);
            // Settings and the window buttons: the last 176 columns.
            let tail = idle.len() - 176;
            for step in [
                Step::Starting,
                Step::Recording,
                Step::Paused,
                Step::Stopping,
                Step::LiveAndRecording,
                Step::Idle,
            ] {
                let (line, pill, _) = row(step, vertical);
                // Running, Go live says End and has no accent; the row's end shows it stayed.
                if !matches!(step, Step::LiveAndRecording) {
                    assert_eq!(
                        go_live(&line, accent),
                        at,
                        "Go live moved: {step:?}, vertical {vertical}"
                    );
                }
                assert!(
                    line[tail..] == idle[tail..],
                    "the row's right end changed: {step:?}, vertical {vertical}"
                );
                assert!(
                    (pill - idle_pill).abs() < 0.5,
                    "the search pill changed width: {step:?}, vertical {vertical}"
                );
            }
        }
    });
}
