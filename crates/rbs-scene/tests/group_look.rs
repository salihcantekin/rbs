//! Group opacity and the group Show and hide style (ADR-0272): flattening, the one
//! style resolver, ranges, the Scroll rule and copies.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use rbs_core::media::Size;
use rbs_core::timing::FrameRate;
use rbs_graph::node::NodeTypeId;
use rbs_scene::model::{
    CanvasId, GroupId, GroupScroll, ItemContent, ItemId, Layout, SHOW_MOTION_SLIDE, SceneId,
    SceneScope, ScrollDirection, Settings, ShowMotion, ShowStyle,
};
use rbs_scene::{SceneCollection, SceneError};

struct Fixture {
    col: SceneCollection,
    canvases: [CanvasId; 2],
    scene: SceneId,
    group: GroupId,
    members: Vec<ItemId>,
    outside: ItemId,
}

/// A shared scene on two canvases with three colour items; the first two are a group.
fn fixture(scope: Option<usize>) -> Fixture {
    let mut col = SceneCollection::new();
    let (main, _) = col
        .add_canvas("Main", Size::new(1920, 1080), FrameRate::FPS_60)
        .unwrap();
    let (vertical, _) = col
        .add_canvas("Vertical", Size::new(1080, 1920), FrameRate::FPS_60)
        .unwrap();
    let canvases = [main, vertical];
    let scope = scope.map_or(SceneScope::Shared, |n| SceneScope::Canvas(canvases[n]));
    let (scene, _) = col.add_scene("A", scope).unwrap();
    let mut items = Vec::new();
    for k in 0..3 {
        let (src, _) = col
            .add_source(
                &format!("S{k}"),
                NodeTypeId::new("org.rbs.source.colour"),
                Settings::new(),
            )
            .unwrap();
        let mut layout = Layout::new([100.0 * k as f32, 0.0], [100.0, 100.0]);
        layout.opacity = 0.8;
        let (item, _) = col
            .add_item(scene, ItemContent::Source(src), layout, None)
            .unwrap();
        items.push(item);
    }
    let (group, _) = col.group_items(scene, &items[..2], None).unwrap();
    Fixture {
        col,
        canvases,
        scene,
        group,
        members: items[..2].to_vec(),
        outside: items[2],
    }
}

fn alpha(col: &SceneCollection, canvas: CanvasId, scene: SceneId, item: ItemId) -> f32 {
    col.flatten(canvas, scene)
        .unwrap()
        .iter()
        .find(|l| l.path.contains(&item))
        .map(|l| l.opacity)
        .unwrap()
}

fn slide() -> ShowStyle {
    ShowStyle {
        enter: ShowMotion::new(SHOW_MOTION_SLIDE, 400),
        ..ShowStyle::default_fade()
    }
}

#[test]
fn group_opacity_multiplies_into_members_on_every_canvas_and_undoes() {
    let mut f = fixture(None);
    let undo = f
        .col
        .set_group_opacity(f.scene, f.group, &f.members, 0.5)
        .unwrap();
    for canvas in f.canvases {
        for &m in &f.members {
            assert!((alpha(&f.col, canvas, f.scene, m) - 0.4).abs() < 1e-6);
        }
        assert!((alpha(&f.col, canvas, f.scene, f.outside) - 0.8).abs() < 1e-6);
    }
    f.col.undo(undo).unwrap();
    assert!((alpha(&f.col, f.canvases[0], f.scene, f.members[0]) - 0.8).abs() < 1e-6);
}

#[test]
fn group_opacity_applies_in_a_global_scene() {
    let mut f = fixture(Some(0));
    f.col.set_globals(f.canvases[0], Some(f.scene)).unwrap();
    f.col
        .set_group_opacity(f.scene, f.group, &f.members, 0.25)
        .unwrap();
    assert!((alpha(&f.col, f.canvases[0], f.scene, f.members[1]) - 0.2).abs() < 1e-6);
}

#[test]
fn out_of_range_opacity_and_stale_members_are_refused() {
    let mut f = fixture(None);
    for bad in [-0.01, 1.01, f32::NAN] {
        assert_eq!(
            f.col.set_group_opacity(f.scene, f.group, &f.members, bad),
            Err(SceneError::InvalidLayout),
            "{bad}"
        );
    }
    assert!(
        f.col
            .set_group_opacity(f.scene, f.group, &f.members[..1], 0.5)
            .is_err()
    );
}

#[test]
fn a_group_style_wins_for_every_member_until_cleared() {
    let mut f = fixture(None);
    let own = ShowStyle::default_fade();
    f.col
        .set_item_show_style(f.members[0], Some(own.clone()))
        .unwrap();
    assert_eq!(f.col.effective_show_style(f.members[0]), Some(&own));
    assert_eq!(f.col.show_group(f.members[0]), None);
    f.col
        .set_group_show_style(f.scene, f.group, &f.members, Some(slide()))
        .unwrap();
    for &m in &f.members {
        assert_eq!(f.col.effective_show_style(m), Some(&slide()));
        assert_eq!(f.col.show_group(m), Some((f.scene, f.group)));
    }
    assert_eq!(f.col.effective_show_style(f.outside), None);
    assert!(f.col.any_show_style());
    f.col
        .set_group_show_style(f.scene, f.group, &f.members, None)
        .unwrap();
    // The member's own style was kept.
    assert_eq!(f.col.effective_show_style(f.members[0]), Some(&own));
}

#[test]
fn a_group_style_and_a_group_scroll_refuse_each_other() {
    let mut f = fixture(None);
    let scroll = Some(GroupScroll::new(ScrollDirection::Left, 100.0));
    f.col
        .set_group_scroll(f.scene, f.group, &f.members, f.canvases[0], scroll)
        .unwrap();
    assert_eq!(
        f.col.set_group_show_style(
            f.scene,
            f.group,
            &f.members,
            Some(ShowStyle::default_fade())
        ),
        Err(SceneError::InvalidShowStyle)
    );
    f.col
        .set_group_scroll(f.scene, f.group, &f.members, f.canvases[0], None)
        .unwrap();
    f.col
        .set_group_show_style(f.scene, f.group, &f.members, Some(slide()))
        .unwrap();
    assert_eq!(
        f.col
            .set_group_scroll(f.scene, f.group, &f.members, f.canvases[0], scroll),
        Err(SceneError::InvalidShowStyle)
    );
}

#[test]
fn a_duplicated_scene_copies_the_group_opacity_and_style() {
    let mut f = fixture(None);
    f.col
        .set_group_opacity(f.scene, f.group, &f.members, 0.3)
        .unwrap();
    f.col
        .set_group_show_style(f.scene, f.group, &f.members, Some(slide()))
        .unwrap();
    let (copy, _) = f.col.duplicate_scene(f.scene, "B").unwrap();
    let g = &f.col.groups(copy).unwrap()[0];
    assert_ne!(g.id, f.group);
    assert!((g.opacity - 0.3).abs() < 1e-6);
    assert_eq!(g.show_style, Some(slide()));
}
