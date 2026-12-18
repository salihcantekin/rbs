use std::collections::BTreeMap;
use std::time::Duration;

use rbs_core::time::Timestamp;
use rbs_gpu::math::Affine2;
use rbs_gpu::node::NodeLayer;
use rbs_graph::description::NodeId;
use rbs_scene::model::{GroupId, ItemId, SceneId};
use rbs_scene::{GlideEasing, ShowMotion, SwipeDirection};

use super::*;

const CANVAS: [f32; 2] = [1920.0, 1080.0];

fn ms(n: u64) -> Timestamp {
    Timestamp::ZERO + Duration::from_millis(n)
}

fn linear(kind: &str, duration_ms: u32) -> ShowMotion {
    ShowMotion {
        easing: GlideEasing::Linear,
        ..ShowMotion::new(kind, duration_ms)
    }
}

/// A 200x100 box at (100, 50).
fn shown() -> rbs_scene::Affine2 {
    rbs_scene::Affine2::new(200.0, 0.0, 0.0, 100.0, 100.0, 50.0)
}

fn some_node() -> NodeId {
    let mut graph = rbs_graph::description::GraphDescription::new();
    graph
        .add_node(std::sync::Arc::new(rbs_gpu::node::compositor_descriptor()))
        .expect("an empty graph takes a node")
}

fn layer() -> NodeLayer {
    let mut out = NodeLayer::new(some_node(), 0, 0.0, 0.0, 1.0, 1.0);
    out.transform = gpu_affine(shown());
    out.opacity = 0.8;
    out
}

fn item() -> ItemId {
    ItemId::from_raw(5)
}

fn runs(run: ShowMotionRun) -> BTreeMap<ItemId, ShowMotionRun> {
    BTreeMap::from([(item(), run)])
}

fn applied(run: ShowMotionRun, path: &[ItemId], now: Timestamp) -> NodeLayer {
    let runs = runs(run);
    let t = shown();
    let boxes = item_boxes(std::iter::once((path, &t)), &runs, &GroupBoxes::new());
    let mut out = layer();
    apply_one(&mut out, path, &boxes, &runs, CANVAS, now);
    out
}

#[test]
fn no_run_leaves_the_layer_list_identical() {
    let layers = vec![layer()];
    let out = show_motion_layers(
        layers.clone(),
        &[],
        &BTreeMap::new(),
        &GroupBoxes::new(),
        CANVAS,
        ms(0),
    );
    assert_eq!(out, layers);
}

#[test]
fn a_fade_enter_fades_from_zero_to_the_item_opacity() {
    let run = ShowMotionRun::enter(&linear("fade", 300), ms(0), None);
    let out = applied(run, &[item()], ms(100));
    let fade = out.fade.expect("a running fade");
    assert_eq!(fade.from, 0.0);
    assert_eq!(fade.duration, Duration::from_millis(300));
    assert_eq!(out.opacity, 0.8);
    assert!(out.slide.is_none());
    assert_eq!(out.transform, gpu_affine(shown()));
}

#[test]
fn a_fade_exit_ends_at_zero_and_a_finished_one_stays_hidden_without_a_fade() {
    let run = ShowMotionRun::exit(&linear("fade", 300), ms(0), None);
    let out = applied(run.clone(), &[item()], ms(100));
    assert_eq!(out.fade.map(|f| f.from), Some(0.8));
    assert_eq!(out.opacity, 0.0);
    // Finished: drawn hidden, nothing animating, so the compositor stops redrawing.
    let out = applied(run, &[item()], ms(300));
    assert!(out.fade.is_none() && out.slide.is_none());
    assert_eq!(out.opacity, 0.0);
}

#[test]
fn a_slide_enter_comes_from_beyond_the_opposite_edge() {
    // Moving towards the left: in from the right edge.
    let run = ShowMotionRun::enter(&linear("slide", 400), ms(0), None);
    assert_eq!(run.hidden_edge, SwipeDirection::Right);
    let out = applied(run, &[item()], ms(0));
    let slide = out.slide.expect("a running slide");
    assert_eq!(slide.from.tx, 1920.0);
    assert_eq!(slide.from.ty, 50.0);
    assert_eq!(out.transform, gpu_affine(shown()));
    assert!(out.fade.is_none());
}

#[test]
fn a_slide_exit_leaves_past_its_own_edge() {
    let motion = ShowMotion {
        direction: SwipeDirection::Down,
        ..linear("slide", 400)
    };
    let run = ShowMotionRun::exit(&motion, ms(0), None);
    let out = applied(run, &[item()], ms(10));
    assert_eq!(out.transform.ty, 1080.0);
    assert_eq!(out.slide.map(|s| s.from.ty), Some(50.0));
}

#[test]
fn a_zoom_scales_about_the_box_centre_and_fades() {
    let run = ShowMotionRun::enter(&linear("zoom", 400), ms(0), None);
    let out = applied(run, &[item()], ms(0));
    let from = out.slide.expect("a running zoom").from;
    assert!((from.a - 120.0).abs() < 1e-3 && (from.d - 60.0).abs() < 1e-3);
    // The centre (200, 100) stays put.
    assert!((from.tx + from.a * 0.5 - 200.0).abs() < 1e-3);
    assert!((from.ty + from.d * 0.5 - 100.0).abs() < 1e-3);
    assert_eq!(out.fade.map(|f| f.from), Some(0.0));
}

#[test]
fn a_cut_or_an_unknown_kind_changes_nothing() {
    for motion in [
        linear("cut", 300),
        linear("sparkle", 300),
        linear("fade", 0),
    ] {
        let run = ShowMotionRun::enter(&motion, ms(0), None);
        assert_eq!(applied(run, &[item()], ms(10)), layer(), "{motion:?}");
    }
}

#[test]
fn a_layer_nested_under_the_item_moves_with_it() {
    let run = ShowMotionRun::enter(&linear("fade", 300), ms(0), None);
    let out = applied(run, &[item(), ItemId::from_raw(77)], ms(10));
    assert!(out.fade.is_some());
    let run = ShowMotionRun::enter(&linear("fade", 300), ms(0), None);
    assert_eq!(applied(run, &[ItemId::from_raw(77)], ms(10)), layer());
}

#[test]
fn an_enter_that_interrupts_an_exit_goes_back_from_where_it_is() {
    let exit = ShowMotionRun::exit(&linear("slide", 400), ms(0), None);
    // Halfway out, towards the left edge.
    assert!((exit.shown_at(ms(200)) - 0.5).abs() < 1e-6);
    let enter = ShowMotionRun::enter(&linear("slide", 400), ms(200), Some(&exit));
    assert!((enter.p_from - 0.5).abs() < 1e-6);
    assert_eq!(enter.hidden_edge, SwipeDirection::Left);
    // Half the way left to go: half the time.
    assert_eq!(enter.duration(), Duration::from_millis(200));
    assert_eq!(enter.end(), ms(400));
    let out = applied(enter, &[item()], ms(200));
    // Starts where the exit was: halfway between the shown box and past the left edge.
    let from = out.slide.expect("a running slide").from;
    assert!((from.tx - (100.0 - 300.0 * 0.5)).abs() < 1e-3);
}

#[test]
fn freezing_takes_the_value_drawn_at_that_instant() {
    let run = ShowMotionRun::enter(&linear("zoom", 400), ms(0), None);
    let runs = runs(run);
    let t0 = shown();
    let boxes = item_boxes(
        std::iter::once((&[item()][..], &t0)),
        &runs,
        &GroupBoxes::new(),
    );
    let mut t = shown();
    let mut opacity = 1.0;
    freeze_one(
        &mut t,
        &mut opacity,
        &[item()],
        &boxes,
        &runs,
        CANVAS,
        ms(200),
    );
    assert!((opacity - 0.5).abs() < 1e-6);
    // Halfway from 0.6 to 1.0 scale: 0.8.
    assert!((t.a - 160.0).abs() < 1e-3);
}

#[test]
fn a_rotated_box_uses_its_canvas_bounding_box() {
    // 90 degrees: unit x goes down, unit y goes left; box spans x 0..100, y 0..200.
    let t = rbs_scene::Affine2::new(0.0, 200.0, -100.0, 0.0, 100.0, 0.0);
    assert_eq!(layer_box(&t), [0.0, 0.0, 100.0, 200.0]);
    let _ = Affine2::IDENTITY;
}

fn slide_towards(direction: SwipeDirection) -> ShowMotion {
    ShowMotion {
        direction,
        ..linear("slide", 400)
    }
}

#[test]
fn an_exit_after_a_finished_appear_leaves_towards_its_own_direction() {
    // Device bug (main 87a72de): Disappear slide always left to the right, because
    // the finished Appear's hidden edge was inherited.
    let directions = [
        SwipeDirection::Up,
        SwipeDirection::Down,
        SwipeDirection::Left,
        SwipeDirection::Right,
    ];
    for appear in [linear("fade", 300), slide_towards(SwipeDirection::Left)] {
        let enter = ShowMotionRun::enter(&appear, ms(0), None);
        for direction in directions {
            let exit = ShowMotionRun::exit(&slide_towards(direction), ms(1000), Some(&enter));
            assert_eq!(exit.hidden_edge, direction, "after {}", appear.kind);
            assert!((exit.p_from - 1.0).abs() < 1e-6);
        }
    }
}

#[test]
fn an_enter_after_a_finished_disappear_comes_from_its_own_side() {
    let exit = ShowMotionRun::exit(&slide_towards(SwipeDirection::Right), ms(0), None);
    let enter = ShowMotionRun::enter(&slide_towards(SwipeDirection::Down), ms(1000), Some(&exit));
    assert_eq!(enter.hidden_edge, SwipeDirection::Up);
    assert!(enter.p_from.abs() < 1e-6);
}

#[test]
fn a_slide_exit_that_interrupts_a_fade_uses_its_own_direction() {
    let enter = ShowMotionRun::enter(&linear("fade", 300), ms(0), None);
    let exit = ShowMotionRun::exit(&slide_towards(SwipeDirection::Up), ms(150), Some(&enter));
    assert_eq!(exit.hidden_edge, SwipeDirection::Up);
    assert!((exit.p_from - 0.5).abs() < 1e-6);
}

/// Two members of one group: a 200x100 box at (100, 50) and a 100x100 box at
/// (400, 50); their group box spans x 100..500 (ADR-0272 decision 4).
fn group_members() -> (Vec<(Vec<ItemId>, rbs_scene::Affine2)>, GroupBoxes) {
    let key = (SceneId::from_raw(1), GroupId::from_raw(1));
    let layers = vec![
        (vec![ItemId::from_raw(5)], shown()),
        (
            vec![ItemId::from_raw(6)],
            rbs_scene::Affine2::new(100.0, 0.0, 0.0, 100.0, 400.0, 50.0),
        ),
    ];
    (
        layers,
        GroupBoxes::from([(key, [100.0, 50.0, 500.0, 150.0])]),
    )
}

fn group_runs(motion: &ShowMotion) -> BTreeMap<ItemId, ShowMotionRun> {
    let key = Some((SceneId::from_raw(1), GroupId::from_raw(1)));
    [5, 6]
        .into_iter()
        .map(|n| {
            (
                ItemId::from_raw(n),
                ShowMotionRun::exit(motion, ms(0), None).in_group(key),
            )
        })
        .collect()
}

#[test]
fn group_members_slide_by_the_same_offset_at_every_time() {
    let (layers, groups) = group_members();
    let runs = group_runs(&slide_towards(SwipeDirection::Right));
    let boxes = item_boxes(
        layers.iter().map(|(p, t)| (p.as_slice(), t)),
        &runs,
        &groups,
    );
    for now in [0, 100, 250, 400] {
        let offsets: Vec<f32> = layers
            .iter()
            .map(|(path, t)| {
                let mut moved = *t;
                let mut opacity = 1.0;
                freeze_one(
                    &mut moved,
                    &mut opacity,
                    path,
                    &boxes,
                    &runs,
                    CANVAS,
                    ms(now),
                );
                moved.tx - t.tx
            })
            .collect();
        assert!((offsets[0] - offsets[1]).abs() < 1e-3, "{now}: {offsets:?}");
    }
    // At the end the group box's left edge (100) is past the right edge: 1920 - 100.
    let end = ms(10_000);
    let (path, t) = &layers[1];
    let (mut moved, mut opacity) = (*t, 1.0);
    freeze_one(&mut moved, &mut opacity, path, &boxes, &runs, CANVAS, end);
    assert!((moved.tx - t.tx - 1820.0).abs() < 1e-3);
}

#[test]
fn group_members_zoom_about_the_group_centre() {
    let (layers, groups) = group_members();
    let runs = group_runs(&linear("zoom", 400));
    let boxes = item_boxes(
        layers.iter().map(|(p, t)| (p.as_slice(), t)),
        &runs,
        &groups,
    );
    // Both members scale about (300, 100), the group box's centre.
    for (path, t) in &layers {
        let (mut moved, mut opacity) = (*t, 1.0);
        freeze_one(
            &mut moved,
            &mut opacity,
            path,
            &boxes,
            &runs,
            CANVAS,
            ms(10_000),
        );
        let s = SHOW_ZOOM_FROM;
        assert!((moved.tx - ((t.tx - 300.0) * s + 300.0)).abs() < 1e-3);
        assert!((moved.ty - ((t.ty - 100.0) * s + 100.0)).abs() < 1e-3);
    }
}

#[test]
fn a_run_without_a_group_box_keeps_its_own_box() {
    let (layers, _) = group_members();
    let runs = group_runs(&slide_towards(SwipeDirection::Right));
    let boxes = item_boxes(
        layers.iter().map(|(p, t)| (p.as_slice(), t)),
        &runs,
        &GroupBoxes::new(),
    );
    assert_eq!(boxes[&ItemId::from_raw(6)], [400.0, 50.0, 500.0, 150.0]);
}
