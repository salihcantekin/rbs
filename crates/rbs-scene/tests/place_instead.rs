//! One source takes another's placements (`SceneCollection::place_instead`, the
//! empty guest replaced by a connected one, spec `guest-source.md`).

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use rbs_core::media::Size;
use rbs_core::timing::FrameRate;
use rbs_graph::node::NodeTypeId;
use rbs_scene::model::{
    CanvasId, ItemContent, ItemId, Layout, SceneId, SceneItem, SceneScope, Settings, SourceId,
};
use rbs_scene::{SceneCollection, SceneError};

fn guest() -> NodeTypeId {
    NodeTypeId::new("org.rbs.source.guest")
}

struct Fixture {
    col: SceneCollection,
    canvas: CanvasId,
    a: SceneId,
    b: SceneId,
    empty: SourceId,
    live: SourceId,
    colour: SourceId,
}

fn fixture() -> Fixture {
    let mut col = SceneCollection::new();
    let (canvas, _) = col
        .add_canvas("Main", Size::new(1920, 1080), FrameRate::FPS_60)
        .unwrap();
    let (a, _) = col.add_scene("A", SceneScope::Shared).unwrap();
    let (b, _) = col.add_scene("B", SceneScope::Shared).unwrap();
    let (empty, _) = col.add_source("Guest", guest(), Settings::new()).unwrap();
    let (live, _) = col.add_source("Guest 2", guest(), Settings::new()).unwrap();
    let (colour, _) = col
        .add_source(
            "Colour",
            NodeTypeId::new("org.rbs.source.colour"),
            Settings::new(),
        )
        .unwrap();
    Fixture {
        col,
        canvas,
        a,
        b,
        empty,
        live,
        colour,
    }
}

fn place(col: &mut SceneCollection, scene: SceneId, src: SourceId, x: f32) -> ItemId {
    col.add_item(
        scene,
        ItemContent::Source(src),
        Layout::new([x, 0.0], [640.0, 360.0]),
        None,
    )
    .unwrap()
    .0
}

fn items(col: &SceneCollection, scene: SceneId) -> Vec<SceneItem> {
    col.scene(scene).unwrap().items.clone()
}

/// An item as it was, but placing `src` under `id`.
fn as_of(item: &SceneItem, id: ItemId, src: SourceId) -> SceneItem {
    let mut i = item.clone();
    i.id = id;
    i.content = ItemContent::Source(src);
    i
}

#[test]
fn every_placement_moves_in_place_and_undo_restores_the_empty_source() {
    let mut f = fixture();
    let _below = place(&mut f.col, f.a, f.colour, 0.0);
    let first = place(&mut f.col, f.a, f.empty, 10.0);
    let other = place(&mut f.col, f.a, f.colour, 20.0);
    let _ = place(&mut f.col, f.b, f.live, 30.0);
    let second = place(&mut f.col, f.b, f.empty, 40.0);
    // Its own state: hidden, a per-canvas box, a group with the colour above it.
    f.col.set_item_visible(first, false).unwrap();
    f.col
        .set_item_layout(
            second,
            Some(f.canvas),
            Layout::new([5.0, 5.0], [100.0, 100.0]),
        )
        .unwrap();
    let (group, _) = f.col.group_items(f.a, &[first, other], None).unwrap();
    let a_before = items(&f.col, f.a);
    let b_before = items(&f.col, f.b);
    let before = f.col.clone();

    let (placed, undo) = f.col.place_instead(f.empty, f.live).unwrap();

    assert!(
        f.col.source(f.empty).is_none(),
        "the empty source is deleted"
    );
    assert_eq!(placed.len(), 2);
    let (scene_1, new_1) = placed[0];
    let (scene_2, new_2) = placed[1];
    assert_eq!((scene_1, scene_2), (f.a, f.b));
    let a = items(&f.col, f.a);
    let b = items(&f.col, f.b);
    assert_eq!(a.len(), 3);
    assert_eq!(a[0], a_before[0], "the item below is untouched");
    assert_eq!(a[2], a_before[2], "the item above is untouched");
    let old_1 = a_before.iter().find(|i| i.id == first).unwrap();
    assert_eq!(
        a[1],
        as_of(old_1, new_1, f.live),
        "same place, box and group"
    );
    assert_eq!(a[1].group, Some(group));
    assert!(!a[1].visible);
    let old_2 = b_before.iter().find(|i| i.id == second).unwrap();
    assert_eq!(b[1], as_of(old_2, new_2, f.live), "same per-canvas box");
    assert_eq!(b[0], b_before[0]);

    let redo = f.col.undo(undo).unwrap();
    assert_eq!(f.col, before, "one undo step puts everything back");
    f.col.undo(redo).unwrap();
    assert!(f.col.source(f.empty).is_none());
    assert_eq!(items(&f.col, f.a)[1].content, ItemContent::Source(f.live));
}

#[test]
fn a_source_with_no_placement_is_only_deleted() {
    let mut f = fixture();
    let (placed, _) = f.col.place_instead(f.empty, f.live).unwrap();
    assert!(placed.is_empty());
    assert!(f.col.source(f.empty).is_none());
    assert!(f.col.source(f.live).is_some());
}

#[test]
fn the_same_source_or_an_unknown_one_is_refused_and_nothing_changes() {
    let mut f = fixture();
    let _ = place(&mut f.col, f.a, f.empty, 0.0);
    let before = f.col.clone();
    assert_eq!(
        f.col.place_instead(f.empty, f.empty).unwrap_err(),
        SceneError::SameSource(f.empty)
    );
    let gone = SourceId::from_raw(999);
    assert_eq!(
        f.col.place_instead(f.empty, gone).unwrap_err(),
        SceneError::UnknownSource(gone)
    );
    assert_eq!(
        f.col.place_instead(gone, f.live).unwrap_err(),
        SceneError::UnknownSource(gone)
    );
    assert_eq!(f.col, before);
}
