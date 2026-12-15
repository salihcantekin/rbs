//! Appear and Disappear on the studio (ADR-0252): cue phases, the second Show, the
//! eye hook and the silent eye-off exit. Driven by the test clock; nothing sleeps.

use std::time::Duration;

use rbs_core::time::Clock;
use rbs_record::{CuePhase, Studio, StudioSettings};
use rbs_scene::model::ItemId;
use rbs_scene::{SceneCollection, ShowMotion, ShowStyle};

use crate::support::{engine_at_start, gpu, rig, scene};

fn first_item(col: &SceneCollection, canvas: rbs_scene::model::CanvasId) -> Option<ItemId> {
    let program = col.canvas(canvas)?.program?;
    Some(col.scene(program)?.items.first()?.id)
}

fn style() -> ShowStyle {
    ShowStyle {
        enter: ShowMotion::new("fade", 300),
        exit: ShowMotion::new("slide", 500),
    }
}

#[test]
fn a_timed_cue_plays_its_disappear_after_the_deadline() {
    let Some(gpu) = gpu() else { return };
    let rig = rig();
    let sources = &rig.adapters.sources;
    let (mut col, canvas) = scene();
    let item = first_item(&col, canvas).unwrap();
    col.set_item_visible(item, false).unwrap();
    col.set_item_show_style(item, Some(style())).unwrap();
    let (engine, clock) = engine_at_start();
    let mut studio =
        Studio::start(engine, gpu, &col, sources, &StudioSettings::new(canvas)).unwrap();

    assert!(studio.show_cue(item, false, Some(1_000)));
    assert!(matches!(
        studio.cue_phase(item),
        Some(CuePhase::Shown { exit_ms: 500, .. })
    ));
    studio.update(&col, sources).unwrap();
    clock.advance(Duration::from_millis(1_000));
    assert!(studio.expire_cues(clock.now()));
    assert!(matches!(
        studio.cue_phase(item),
        Some(CuePhase::Leaving {
            from_eye: false,
            ..
        })
    ));
    assert_eq!(studio.cue_remaining_ms(item, clock.now()), None);
    // Still drawn while it leaves.
    assert!(studio.capture_outgoing_cues().contains(&item));
    assert_eq!(
        studio.cue_wait(clock.now()),
        Some(Duration::from_millis(500))
    );
    studio.update(&col, sources).unwrap();
    clock.advance(Duration::from_millis(500));
    assert!(studio.expire_cues(clock.now()));
    assert_eq!(studio.cue_phase(item), None);
    assert!(studio.cue_wait(clock.now()).is_none());
    studio.update(&col, sources).unwrap();
    let (_, errors) = studio.shutdown();
    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
fn a_second_show_leaves_at_once_and_a_cut_style_ends_the_cue() {
    let Some(gpu) = gpu() else { return };
    let rig = rig();
    let sources = &rig.adapters.sources;
    let (mut col, canvas) = scene();
    let item = first_item(&col, canvas).unwrap();
    col.set_item_visible(item, false).unwrap();
    let (engine, clock) = engine_at_start();
    let mut studio =
        Studio::start(engine, gpu, &col, sources, &StudioSettings::new(canvas)).unwrap();

    // No style: cut in and out, a second press hides at once (ADR-0252 decision 14).
    assert!(studio.show_cue(item, false, Some(5_000)));
    assert!(studio.show_cue(item, false, Some(5_000)));
    assert_eq!(studio.cue_phase(item), None);

    let styled = style();
    assert!(studio.show_cue_styled(item, false, Some(5_000), Some(&styled)));
    clock.advance(Duration::from_millis(100));
    assert!(studio.show_cue_styled(item, false, Some(5_000), Some(&styled)));
    assert!(matches!(
        studio.cue_phase(item),
        Some(CuePhase::Leaving { .. })
    ));
    assert_eq!(
        studio.cue_wait(clock.now()),
        Some(Duration::from_millis(500))
    );
    studio.update(&col, sources).unwrap();
    let (_, errors) = studio.shutdown();
    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
fn closing_the_eye_plays_a_silent_disappear_and_opening_it_drops_the_cue() {
    let Some(gpu) = gpu() else { return };
    let rig = rig();
    let sources = &rig.adapters.sources;
    let (mut col, canvas) = scene();
    let item = first_item(&col, canvas).unwrap();
    col.set_item_show_style(item, Some(style())).unwrap();
    let (engine, clock) = engine_at_start();
    let mut studio =
        Studio::start(engine, gpu, &col, sources, &StudioSettings::new(canvas)).unwrap();

    col.set_item_visible(item, false).unwrap();
    studio.update(&col, sources).unwrap();
    assert!(matches!(
        studio.cue_phase(item),
        Some(CuePhase::Leaving { from_eye: true, .. })
    ));
    assert!(studio.capture_outgoing_cues().contains(&item));
    assert_eq!(
        studio.cue_wait(clock.now()),
        Some(Duration::from_millis(500))
    );

    // The eye opens mid-exit: the cue ends, the Appear goes back from where it is.
    clock.advance(Duration::from_millis(200));
    col.set_item_visible(item, true).unwrap();
    studio.update(&col, sources).unwrap();
    assert_eq!(studio.cue_phase(item), None);

    // An update that shows the same picture under another id draws no eye motion.
    let mut other = col.clone();
    other.set_item_visible(item, false).unwrap();
    studio.update_same_picture(&other, sources).unwrap();
    assert_eq!(studio.cue_phase(item), None);
    let (_, errors) = studio.shutdown();
    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
fn an_item_without_a_style_closes_its_eye_at_once() {
    let Some(gpu) = gpu() else { return };
    let rig = rig();
    let sources = &rig.adapters.sources;
    let (mut col, canvas) = scene();
    let item = first_item(&col, canvas).unwrap();
    let (engine, clock) = engine_at_start();
    let mut studio =
        Studio::start(engine, gpu, &col, sources, &StudioSettings::new(canvas)).unwrap();
    col.set_item_visible(item, false).unwrap();
    studio.update(&col, sources).unwrap();
    assert_eq!(studio.cue_phase(item), None);
    assert!(studio.cue_wait(clock.now()).is_none());
    let (_, errors) = studio.shutdown();
    assert!(errors.is_empty(), "{errors:?}");
}
