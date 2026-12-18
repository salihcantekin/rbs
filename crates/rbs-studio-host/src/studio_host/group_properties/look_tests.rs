//! Group opacity, rotation and Show and hide through `group.apply` (ADR-0272).

#![allow(clippy::unwrap_used)] // Tests fail by panicking.

use rbs_api::request::{ApplyGroup, GetGroup, GroupOperation, GroupScroll as ApiGroupScroll};
use rbs_api::types::{OutputCanvas, ShowMotion as ApiMotion, ShowStyle as ApiStyle};
use rbs_scene::model::GroupId;

use super::super::*;

/// Four items (sound, colour, sound, colour); the two colour items are grouped.
fn grouped() -> Option<(Host, GroupId, Vec<ItemId>)> {
    let mut host = publish_cost::host(4)?;
    let scene = host.scene;
    let all: Vec<_> = host
        .collection
        .scene(scene)
        .unwrap()
        .items
        .iter()
        .map(|i| i.id)
        .collect();
    let items = vec![all[1], all[3]];
    let (group, _) = host.group_items(scene, &items, None).unwrap();
    Some((host, group, items))
}

fn apply(host: &Host, group: GroupId, items: &[ItemId], operation: GroupOperation) -> ApplyGroup {
    ApplyGroup {
        scene: host.scene.get(),
        group: group.get(),
        items: items.iter().map(|i| i.get()).collect(),
        canvas: OutputCanvas::Main,
        operation,
        gesture: 0,
    }
}

fn get(host: &Host, group: GroupId) -> rbs_api::request::GroupState {
    host.group_get(&GetGroup {
        scene: host.scene.get(),
        group: group.get(),
        canvas: OutputCanvas::Main,
    })
    .unwrap()
}

fn slide() -> ApiStyle {
    let motion = ApiMotion {
        kind: "slide".into(),
        duration_ms: 400,
        easing: Default::default(),
        direction: Default::default(),
    };
    ApiStyle {
        enter: motion.clone(),
        exit: motion,
    }
}

#[test]
fn group_opacity_multiplies_into_every_member_in_one_undo_step() {
    let Some((mut host, group, items)) = grouped() else {
        return;
    };
    let mut layout = host.collection.item(items[0]).unwrap().1.layout;
    layout.opacity = 0.8;
    host.collection
        .set_item_layout(items[0], None, layout)
        .unwrap();
    let alpha = |host: &Host| {
        host.collection
            .flatten(host.canvas, host.scene)
            .unwrap()
            .iter()
            .filter(|l| l.path.iter().any(|p| items.contains(p)))
            .map(|l| l.opacity)
            .collect::<Vec<_>>()
    };
    let before = alpha(&host);
    let set = |v| GroupOperation::SetOpacity { opacity: v };
    assert!(
        host.group_apply(&apply(&host, group, &items, set(0.5)))
            .unwrap()
    );
    assert!(
        !host
            .group_apply(&apply(&host, group, &items, set(0.5)))
            .unwrap()
    );
    assert!((get(&host, group).opacity - 0.5).abs() < 1e-6);
    for (a, b) in before.iter().zip(alpha(&host)) {
        assert!((b - a * 0.5).abs() < 1e-6, "{a} -> {b}");
    }
    // The members keep their own values.
    let own = host.collection.item(items[0]).unwrap().1.layout.opacity;
    assert!((own - 0.8).abs() < 1e-6);
    for bad in [-0.1, 1.5, f32::NAN] {
        let r = host.group_apply(&apply(&host, group, &items, set(bad)));
        assert!(matches!(r, Err(Refusal::Invalid(_))), "{bad}");
    }
    host.undo_or_redo(true).unwrap();
    assert_eq!(alpha(&host), before);
    assert!((get(&host, group).opacity - 1.0).abs() < 1e-6);
}

#[test]
fn four_quarter_turns_bring_every_member_back() {
    let Some((mut host, group, items)) = grouped() else {
        return;
    };
    // Members of different sizes, so a pivot that moved would drift.
    let mut layout = host.collection.item(items[0]).unwrap().1.layout;
    layout.position = [100.0, 50.0];
    layout.size = [300.0, 40.0];
    host.collection
        .set_item_layout(items[0], None, layout)
        .unwrap();
    let at = |host: &Host| {
        items
            .iter()
            .map(|&i| host.crop_target_on(i, OutputCanvas::Main).ok().unwrap().1)
            .collect::<Vec<_>>()
    };
    let start = at(&host);
    let turn = |d| GroupOperation::Rotate { degrees: d };
    assert!(
        host.group_apply(&apply(&host, group, &items, turn(90.0)))
            .unwrap()
    );
    let turned = at(&host);
    for (a, b) in start.iter().zip(&turned) {
        let d = (b.rotation - a.rotation).rem_euclid(360.0);
        assert!((d - 90.0).abs() < 1e-3, "{} -> {}", a.rotation, b.rotation);
    }
    for _ in 0..3 {
        assert!(
            host.group_apply(&apply(&host, group, &items, turn(90.0)))
                .unwrap()
        );
    }
    for (a, b) in start.iter().zip(at(&host)) {
        let c = (a.centre(), b.centre());
        assert!((c.0[0] - c.1[0]).abs() < 1e-2 && (c.0[1] - c.1[1]).abs() < 1e-2);
    }
    for bad in [400.0, -361.0, f32::INFINITY] {
        let r = host.group_apply(&apply(&host, group, &items, turn(bad)));
        assert!(matches!(r, Err(Refusal::Invalid(_))), "{bad}");
    }
    // One undo step per turn.
    for _ in 0..3 {
        host.undo_or_redo(true).unwrap();
    }
    assert_eq!(at(&host)[0].rotation, turned[0].rotation);
}

#[test]
fn a_locked_member_refuses_the_whole_turn() {
    let Some((mut host, group, items)) = grouped() else {
        return;
    };
    host.set_item_locked(items[1], true, 0).unwrap();
    let before = host.collection.clone();
    let r = host.group_apply(&apply(
        &host,
        group,
        &items,
        GroupOperation::Rotate { degrees: 30.0 },
    ));
    assert!(matches!(r, Err(Refusal::Conflict(_))));
    assert!(host.collection == before);
}

#[test]
fn a_group_style_is_every_members_style_and_refuses_scroll() {
    let Some((mut host, group, items)) = grouped() else {
        return;
    };
    let set = |s| GroupOperation::SetShowStyle { show_style: s };
    assert!(
        host.group_apply(&apply(&host, group, &items, set(Some(slide()))))
            .unwrap()
    );
    assert_eq!(get(&host, group).show_style, Some(slide()));
    for &i in &items {
        assert_eq!(
            host.collection
                .effective_show_style(i)
                .map(api_convert::api_show_style),
            Some(slide())
        );
        assert_eq!(host.collection.show_group(i), Some((host.scene, group)));
    }
    let scroll = GroupOperation::SetScroll {
        scroll: Some(ApiGroupScroll {
            speed: 80.0,
            direction: Default::default(),
            gap: 0.0,
            repeat: Default::default(),
            start: Default::default(),
            fade: 0.0,
            ramp_ms: 300,
        }),
    };
    let r = host.group_apply(&apply(&host, group, &items, scroll.clone()));
    assert!(matches!(r, Err(Refusal::Conflict(_))));
    // Cleared: the members use their own styles again, and Scroll is allowed.
    assert!(
        host.group_apply(&apply(&host, group, &items, set(None)))
            .unwrap()
    );
    assert_eq!(host.collection.show_group(items[0]), None);
    assert!(
        host.group_apply(&apply(&host, group, &items, scroll))
            .unwrap()
    );
    let r = host.group_apply(&apply(&host, group, &items, set(Some(slide()))));
    assert!(matches!(r, Err(Refusal::Conflict(_))));
}
