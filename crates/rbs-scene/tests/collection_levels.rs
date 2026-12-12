//! Contract tests for the scene collection, continued: undo of scene items, levels and the shown area.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use std::collections::BTreeSet;

use rbs_core::media::Size;
use rbs_core::timing::FrameRate;
use rbs_graph::node::{NodeDescriptor, NodeTypeId};
use rbs_scene::activity::{ActivityTraits, MAX_LINGER_S, OnReturn, Run, SourceActivity};
use rbs_scene::binder::NodeTypes;
use rbs_scene::model::{
    CanvasId, Crop, ItemContent, ItemId, Layout, SceneScope, Settings, SourceId, SourceRegion,
};
use rbs_scene::{SceneCollection, SceneError};

/// Node types that declare only activity (ADR-0152): media and browser run while a
/// shown scene draws them, as `rbs-sources` declares; every other type while placed.
struct Activity;

impl NodeTypes for Activity {
    fn descriptor(&self, _: &NodeTypeId) -> Option<std::sync::Arc<NodeDescriptor>> {
        None
    }
    fn activity(&self, type_id: &NodeTypeId) -> ActivityTraits {
        match type_id.as_str() {
            "org.rbs.source.media" | "org.rbs.source.browser" => ActivityTraits::new(
                &[Run::Placed, Run::Shown, Run::OnAir],
                &[OnReturn::Resume, OnReturn::Restart],
                Run::Shown,
                Some(OnReturn::Restart),
                false,
            ),
            _ => ActivityTraits::PLACED,
        }
    }
}

fn ty(name: &str) -> NodeTypeId {
    NodeTypeId::new(format!("org.rbs.source.{name}"))
}

fn full(w: f32, h: f32) -> Layout {
    Layout::new([0.0, 0.0], [w, h])
}

struct Studio {
    col: SceneCollection,
    wide: CanvasId,
    tall: CanvasId,
    cam: SourceId,
    screen: SourceId,
}

fn studio() -> Studio {
    let mut col = SceneCollection::new();
    let (wide, _) = col
        .add_canvas("Horizontal", Size::new(1920, 1080), FrameRate::FPS_60)
        .unwrap();
    let (tall, _) = col
        .add_canvas("Vertical", Size::new(1080, 1920), FrameRate::FPS_30)
        .unwrap();
    let (cam, _) = col
        .add_source("Camera", ty("camera"), Settings::new())
        .unwrap();
    let (screen, _) = col
        .add_source("Screen", ty("screen-capture"), Settings::new())
        .unwrap();
    Studio {
        col,
        wide,
        tall,
        cam,
        screen,
    }
}

#[test]
fn a_scene_gets_its_items_back_as_one_undo_step() {
    let mut s = studio();
    let (scene, _) = s.col.add_scene("Talk", SceneScope::Shared).unwrap();
    let (cam, _) = s
        .col
        .add_item(scene, ItemContent::Source(s.cam), full(960.0, 540.0), None)
        .unwrap();
    let (screen, _) = s
        .col
        .add_item(
            scene,
            ItemContent::Source(s.screen),
            full(1920.0, 1080.0),
            None,
        )
        .unwrap();
    let before = s.col.scene(scene).unwrap().items.clone();

    // Edits as in Preview: the camera moves, the screen goes, a new camera comes.
    s.col
        .set_item_layout(cam, Some(s.wide), Layout::new([10.0, 10.0], [400.0, 300.0]))
        .unwrap();
    s.col.remove_item(screen).unwrap();
    s.col
        .add_item(scene, ItemContent::Source(s.cam), full(100.0, 100.0), None)
        .unwrap();
    let edited = s.col.scene(scene).unwrap().items.clone();

    let undo = s.col.set_scene_items(scene, before.clone()).unwrap();
    assert_eq!(s.col.scene(scene).unwrap().items, before);
    assert!(
        s.col.item(screen).is_some(),
        "the removed item keeps its id"
    );

    let redo = s.col.undo(undo).unwrap();
    assert_eq!(s.col.scene(scene).unwrap().items, edited);
    s.col.undo(redo).unwrap();
    assert_eq!(s.col.scene(scene).unwrap().items, before);
}

#[test]
fn a_scene_never_gets_an_item_id_that_is_unissued_or_used() {
    let mut s = studio();
    let (scene, _) = s.col.add_scene("Talk", SceneScope::Shared).unwrap();
    let (other, _) = s.col.add_scene("Other", SceneScope::Shared).unwrap();
    let (cam, _) = s
        .col
        .add_item(scene, ItemContent::Source(s.cam), full(960.0, 540.0), None)
        .unwrap();
    let (elsewhere, _) = s
        .col
        .add_item(other, ItemContent::Source(s.cam), full(960.0, 540.0), None)
        .unwrap();
    let mut items = s.col.scene(scene).unwrap().items.clone();
    let before = s.col.clone();

    let mut used = items[0].clone();
    used.id = elsewhere;
    items.push(used);
    assert_eq!(
        s.col.set_scene_items(scene, items.clone()),
        Err(SceneError::UndoConflict)
    );
    items.pop();
    let mut twice = items[0].clone();
    twice.id = cam;
    items.push(twice);
    assert_eq!(
        s.col.set_scene_items(scene, items.clone()),
        Err(SceneError::UndoConflict)
    );
    items.pop();
    let mut other_content = items.clone();
    other_content[0].content = ItemContent::Source(s.screen);
    assert_eq!(
        s.col.set_scene_items(scene, other_content),
        Err(SceneError::UndoConflict)
    );
    let mut unissued = items[0].clone();
    unissued.id = ItemId::from_raw(0x0F00_0000);
    items.push(unissued);
    assert_eq!(
        s.col.set_scene_items(scene, items),
        Err(SceneError::UndoConflict)
    );
    assert_eq!(s.col, before, "a refused edit changes nothing");
}

#[test]
fn source_activity_is_one_undo_step_and_linger_is_bounded() {
    let mut col = SceneCollection::new();
    let (cam, _) = col
        .add_source(
            "Camera",
            NodeTypeId::new("org.rbs.source.camera"),
            Default::default(),
        )
        .unwrap();
    let policy = SourceActivity::new(Some(Run::Shown), Some(OnReturn::Resume), Some(10));
    let undo = col.set_source_activity(cam, policy).unwrap();
    assert_eq!(col.source(cam).unwrap().activity, policy);
    col.undo(undo).unwrap();
    assert!(col.source(cam).unwrap().activity.is_default());
    let too_long = SourceActivity::new(None, None, Some(MAX_LINGER_S + 1));
    assert_eq!(
        col.set_source_activity(cam, too_long),
        Err(SceneError::InvalidActivity)
    );
    assert!(col.source(cam).unwrap().activity.is_default());
}

#[test]
fn levels_follow_program_preview_and_placement() {
    let mut col = SceneCollection::new();
    let canvas = col
        .add_canvas("Main", Size::new(1920, 1080), FrameRate::FPS_30)
        .unwrap()
        .0;
    let film = |col: &mut SceneCollection, name: &str| {
        col.add_source(
            name,
            NodeTypeId::new("org.rbs.source.media"),
            Default::default(),
        )
        .unwrap()
        .0
    };
    let (a, b, c) = (
        film(&mut col, "A"),
        film(&mut col, "B"),
        film(&mut col, "C"),
    );
    let scene_with = |col: &mut SceneCollection, name: &str, src| {
        let (scene, _) = col.add_scene(name, SceneScope::Shared).unwrap();
        col.add_item(
            scene,
            ItemContent::Source(src),
            Layout::new([0.0, 0.0], [10.0, 10.0]),
            None,
        )
        .unwrap();
        scene
    };
    let pa = scene_with(&mut col, "Program", a);
    let pb = scene_with(&mut col, "Preview", b);
    scene_with(&mut col, "Shelf", c);
    col.set_program(canvas, Some(pa)).unwrap();
    col.set_preview(canvas, Some(pb)).unwrap();
    let levels = col.source_levels(&BTreeSet::new());
    use rbs_scene::activity::Level;
    assert_eq!(levels.get(&a), Some(&Level::OnAir));
    assert_eq!(levels.get(&b), Some(&Level::Shown));
    assert_eq!(levels.get(&c), Some(&Level::Placed));
    let running = col.running_sources(&Activity);
    assert!(running.contains(&a) && running.contains(&b) && !running.contains(&c));
}

// ADR-0204 step 1b: `shown_area` is the crop of the first layer `flatten` emits.
#[test]
fn shown_area_follows_the_first_drawn_layer() {
    let mut s = studio();
    let (outer, _) = s.col.add_scene("Outer", SceneScope::Shared).unwrap();
    s.col.set_program(s.wide, Some(outer)).unwrap();
    s.col
        .set_source_region(s.cam, Some(SourceRegion::new(0, 5, 0, 0)))
        .unwrap();

    // Not drawn at all: the region alone.
    assert_eq!(s.col.shown_area(s.cam, s.wide), Crop::new(0, 5, 0, 0));
    // Not in the picture and without a region: the whole picture.
    assert_eq!(s.col.shown_area(s.screen, s.wide), Crop::default());

    // Drawn once: the item's crop merged with the region.
    s.col
        .add_item(
            outer,
            ItemContent::Source(s.cam),
            full(1.0, 1.0).with_crop(Crop::new(10, 0, 10, 0)),
            None,
        )
        .unwrap();
    assert_eq!(s.col.shown_area(s.cam, s.wide), Crop::new(10, 5, 10, 0));

    // A hidden first item and a fully transparent one are not drawn: the next is.
    let (hidden, _) = s
        .col
        .add_item(
            outer,
            ItemContent::Source(s.screen),
            full(1.0, 1.0).with_crop(Crop::new(1, 1, 1, 1)),
            None,
        )
        .unwrap();
    s.col.set_item_visible(hidden, false).unwrap();
    s.col
        .add_item(
            outer,
            ItemContent::Source(s.screen),
            full(1.0, 1.0)
                .with_crop(Crop::new(2, 2, 2, 2))
                .with_opacity(0.0),
            None,
        )
        .unwrap();
    s.col
        .add_item(
            outer,
            ItemContent::Source(s.screen),
            full(1.0, 1.0).with_crop(Crop::new(3, 3, 3, 3)),
            None,
        )
        .unwrap();
    assert_eq!(s.col.shown_area(s.screen, s.wide), Crop::new(3, 3, 3, 3));

    // One flatten serves every source.
    let all = s.col.shown_areas(s.wide);
    assert_eq!(all.len(), 2);
    assert_eq!(s.col.shown_area_in(&all, s.cam), Crop::new(10, 5, 10, 0));
}

#[test]
fn shown_area_reads_the_global_scene_and_the_asked_canvas() {
    let mut s = studio();
    let (scene, _) = s.col.add_scene("Talk", SceneScope::Shared).unwrap();
    let (globals, _) = s
        .col
        .add_scene("Always", SceneScope::Canvas(s.wide))
        .unwrap();
    s.col
        .add_item(
            globals,
            ItemContent::Source(s.cam),
            full(1.0, 1.0).with_crop(Crop::new(7, 0, 0, 0)),
            None,
        )
        .unwrap();
    s.col.set_globals(s.wide, Some(globals)).unwrap();
    let (item, _) = s
        .col
        .add_item(
            scene,
            ItemContent::Source(s.screen),
            full(1.0, 1.0).with_crop(Crop::new(1, 0, 0, 0)),
            None,
        )
        .unwrap();
    s.col
        .set_item_layout(
            item,
            Some(s.tall),
            full(1.0, 1.0).with_crop(Crop::new(0, 9, 0, 0)),
        )
        .unwrap();
    s.col.set_program(s.wide, Some(scene)).unwrap();
    s.col.set_program(s.tall, Some(scene)).unwrap();
    // The global scene's item counts; each canvas reads its own layout.
    assert_eq!(s.col.shown_area(s.cam, s.wide), Crop::new(7, 0, 0, 0));
    assert_eq!(s.col.shown_area(s.screen, s.wide), Crop::new(1, 0, 0, 0));
    assert_eq!(s.col.shown_area(s.screen, s.tall), Crop::new(0, 9, 0, 0));
}
