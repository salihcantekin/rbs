//! An item's show style (ADR-0252): ranges, the first Show for default, undo and the
//! Scroll-group rule.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use rbs_core::media::Size;
use rbs_core::timing::FrameRate;
use rbs_graph::node::NodeTypeId;
use rbs_scene::model::{
    GroupScroll, ItemContent, ItemId, Layout, MAX_GLIDE_MS, SHOW_MOTION_FADE, SHOW_MOTION_SLIDE,
    SceneId, SceneScope, ScrollDirection, Settings, ShowMotion, ShowStyle,
};
use rbs_scene::{SceneCollection, SceneError};

fn fixture(n: usize) -> (SceneCollection, SceneId, Vec<ItemId>) {
    let mut col = SceneCollection::new();
    col.add_canvas("Main", Size::new(1920, 1080), FrameRate::FPS_60)
        .unwrap();
    let (scene, _) = col.add_scene("A", SceneScope::Shared).unwrap();
    let mut items = Vec::new();
    for k in 0..n {
        let (src, _) = col
            .add_source(
                &format!("S{k}"),
                NodeTypeId::new("org.rbs.source.colour"),
                Settings::new(),
            )
            .unwrap();
        let (item, _) = col
            .add_item(
                scene,
                ItemContent::Source(src),
                Layout::new([0.0, 0.0], [100.0, 100.0]),
                None,
            )
            .unwrap();
        items.push(item);
    }
    (col, scene, items)
}

fn style_of(col: &SceneCollection, item: ItemId) -> Option<ShowStyle> {
    col.item(item).unwrap().1.show_style.clone()
}

fn slide() -> ShowStyle {
    ShowStyle {
        enter: ShowMotion::new(SHOW_MOTION_SLIDE, 400),
        ..ShowStyle::default_fade()
    }
}

#[test]
fn a_style_is_one_undo_step_and_out_of_range_is_refused() {
    let (mut col, _, it) = fixture(1);
    assert_eq!(style_of(&col, it[0]), None, "a new item cuts");
    let undo = col.set_item_show_style(it[0], Some(slide())).unwrap();
    assert_eq!(style_of(&col, it[0]), Some(slide()));
    col.undo(undo).unwrap();
    assert_eq!(style_of(&col, it[0]), None);
    let long = ShowStyle {
        exit: ShowMotion::new(SHOW_MOTION_FADE, MAX_GLIDE_MS + 1),
        ..ShowStyle::default_fade()
    };
    assert_eq!(
        col.set_item_show_style(it[0], Some(long)),
        Err(SceneError::InvalidShowStyle)
    );
    let blank = ShowStyle {
        enter: ShowMotion::new("  ", 100),
        ..ShowStyle::default_fade()
    };
    assert_eq!(
        col.set_item_show_style(it[0], Some(blank)),
        Err(SceneError::InvalidShowStyle)
    );
}

#[test]
fn the_first_show_for_sets_the_default_fade_in_the_same_undo_step() {
    let (mut col, _, it) = fixture(1);
    let undo = col.set_item_show_for(it[0], Some(5000)).unwrap();
    assert_eq!(style_of(&col, it[0]), Some(ShowStyle::default_fade()));
    col.undo(undo).unwrap();
    assert_eq!(style_of(&col, it[0]), None, "undo takes both back");
    // A style already chosen is kept, and changing or clearing the time keeps it.
    col.set_item_show_style(it[0], Some(slide())).unwrap();
    col.set_item_show_for(it[0], Some(5000)).unwrap();
    col.set_item_show_for(it[0], Some(2000)).unwrap();
    col.set_item_show_for(it[0], None).unwrap();
    assert_eq!(style_of(&col, it[0]), Some(slide()));
}

#[test]
fn a_cut_style_after_a_cleared_style_is_not_replaced_by_a_later_show_for_change() {
    let (mut col, _, it) = fixture(1);
    col.set_item_show_for(it[0], Some(5000)).unwrap();
    col.set_item_show_style(it[0], None).unwrap();
    col.set_item_show_for(it[0], Some(3000)).unwrap();
    assert_eq!(
        style_of(&col, it[0]),
        None,
        "only the first Show for sets it"
    );
}

#[test]
fn a_scroll_group_member_cannot_slide_or_zoom() {
    let (mut col, scene, it) = fixture(2);
    let canvas = col.canvases().next().unwrap().id;
    let (group, _) = col.group_items(scene, &it, None).unwrap();
    let scroll = GroupScroll::new(ScrollDirection::Left, 100.0);
    col.set_group_scroll(scene, group, &it, canvas, Some(scroll))
        .unwrap();
    assert_eq!(
        col.set_item_show_style(it[0], Some(slide())),
        Err(SceneError::InvalidShowStyle)
    );
    col.set_item_show_style(it[0], Some(ShowStyle::default_fade()))
        .unwrap();
    // The other way round: a sliding member keeps the group from scrolling.
    col.set_group_scroll(scene, group, &it, canvas, None)
        .unwrap();
    col.set_item_show_style(it[1], Some(slide())).unwrap();
    assert_eq!(
        col.set_group_scroll(scene, group, &it, canvas, Some(scroll)),
        Err(SceneError::InvalidShowStyle)
    );
}
