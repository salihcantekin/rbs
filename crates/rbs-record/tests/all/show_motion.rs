//! Appear and Disappear on the studio (ADR-0252): cue phases, the second Show, the
//! eye hook and the silent eye-off exit. Driven by the test clock; nothing sleeps.

use std::time::Duration;

use rbs_core::media::ContainerId;
use rbs_core::time::Clock;
use rbs_record::{CuePhase, OutputId, OutputSettings, Studio, StudioSettings};
use rbs_scene::model::ItemId;
use rbs_scene::{SceneCollection, ShowMotion, ShowStyle};

use crate::support::{Rig, engine_at_start, gpu, rig, run_until, scene};

fn first_item(col: &SceneCollection, canvas: rbs_scene::model::CanvasId) -> Option<ItemId> {
    let program = col.canvas(canvas)?.program?;
    Some(col.scene(program)?.items.first()?.id)
}

/// A recording to memory, so the render partition runs and the program compositor
/// takes its lists (a studio with nothing to show rests, ADR-0223).
#[allow(clippy::unwrap_used)] // A test helper: a failed start fails the test.
fn rendering(studio: &mut Studio, rig: &Rig) -> OutputId {
    let mut output = OutputSettings::new("mem://show-motion", ContainerId::Matroska);
    output.audio = None;
    studio.start_output(&rig.adapters, &output).unwrap()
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
    let output = rendering(&mut studio, &rig);

    let shown_at = clock.now();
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
    // The exit ends once the compositor drew the list that started it (decision 7).
    assert!(run_until(&mut studio, &clock, |s| {
        s.program_taken(canvas).map(|t| t.0) >= s.program_generation(canvas)
    }));
    clock.set(shown_at + Duration::from_millis(1_500));
    assert!(studio.expire_cues(clock.now()));
    assert_eq!(studio.cue_phase(item), None);
    assert!(studio.cue_wait(clock.now()).is_none());
    studio.update(&col, sources).unwrap();
    studio.stop_output(output).unwrap();
    let (_, errors) = studio.shutdown();
    assert!(errors.is_empty(), "{errors:?}");
}

/// A styled item on a hidden eye, its timed cue past the deadline and leaving, with
/// the list that starts its exit not sent yet. Returns the instant the exit ends.
fn leaving_with_its_list_unsent(
    studio: &mut Studio,
    clock: &rbs_core::time::TestClock,
    item: ItemId,
) -> rbs_core::time::Timestamp {
    let shown_at = clock.now();
    assert!(studio.show_cue(item, false, Some(1_000)));
    clock.advance(Duration::from_millis(1_000));
    assert!(studio.expire_cues(clock.now()));
    // No update: no compositor has the list that starts the exit.
    let end = shown_at + Duration::from_millis(1_500);
    clock.set(end);
    end
}

#[test]
fn an_exit_whose_list_is_not_drawn_yet_keeps_its_layer_until_it_is() {
    // ADR-0252 decision 7: the list that starts a Disappear may wait for another source
    // to come up; ending the cue on time would replace it and the exit would pop.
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
    let output = rendering(&mut studio, &rig);
    studio.update(&col, sources).unwrap();

    leaving_with_its_list_unsent(&mut studio, &clock, item);
    assert!(
        !studio.expire_cues(clock.now()),
        "kept: its list is not drawn"
    );
    assert!(matches!(
        studio.cue_phase(item),
        Some(CuePhase::Leaving { .. })
    ));
    assert_eq!(
        studio.cue_wait(clock.now()),
        Some(Duration::from_millis(20))
    );

    studio.update(&col, sources).unwrap();
    assert!(run_until(&mut studio, &clock, |s| {
        s.program_taken(canvas).map(|t| t.0) >= s.program_generation(canvas)
    }));
    clock.advance(Duration::from_millis(20));
    assert!(studio.expire_cues(clock.now()));
    assert_eq!(studio.cue_phase(item), None);
    studio.stop_output(output).unwrap();
    let (_, errors) = studio.shutdown();
    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
fn an_exit_waits_for_its_list_no_longer_than_the_hold_limit() {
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
    studio.update(&col, sources).unwrap();

    let end = leaving_with_its_list_unsent(&mut studio, &clock, item);
    assert!(!studio.expire_cues(clock.now()));
    clock.set(end + rbs_gpu::node::HOLD_LIMIT);
    assert!(studio.expire_cues(clock.now()));
    assert_eq!(studio.cue_phase(item), None);
    assert!(studio.cue_wait(clock.now()).is_none());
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
