//! A border's gradient in the scene collection document (format 34, ADR-0214).

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use rbs_core::media::Size;
use rbs_core::timing::FrameRate;
use rbs_graph::node::NodeTypeId;
use rbs_scene::SceneCollection;
use rbs_scene::model::{
    Border, BorderGradient, GradientMotion, ItemContent, ItemId, ItemStyle, Layout, MotionKind,
    SceneScope, Settings, Shape,
};
use rbs_user_data::document;

fn collection(border: Option<Border>, canvas_override: bool) -> (SceneCollection, ItemId) {
    let mut col = SceneCollection::new();
    let (canvas, _) = col
        .add_canvas("Main", Size::new(1920, 1080), FrameRate::FPS_30)
        .unwrap();
    let (source, _) = col
        .add_source(
            "Cam",
            NodeTypeId::new("org.rbs.source.camera"),
            Settings::new(),
        )
        .unwrap();
    let (scene, _) = col.add_scene("Talk", SceneScope::Shared).unwrap();
    let style = ItemStyle::new(Shape::Circle).with_border(border);
    let layout = Layout::new([0.0, 0.0], [640.0, 360.0]).with_style(style);
    let (item, _) = col
        .add_item(scene, ItemContent::Source(source), layout, None)
        .unwrap();
    if canvas_override {
        col.set_item_layout(item, Some(canvas), layout).unwrap();
    }
    (col, item)
}

fn gradient() -> Border {
    Border::new(8.0, [255, 122, 26, 255])
        .with_gradient(Some(BorderGradient::new([180, 60, 255, 255], 135.0)))
}

#[test]
fn a_solid_border_still_writes_the_old_format_and_no_gradient_keys() {
    let (col, _) = collection(Some(Border::new(8.0, [255, 0, 0, 255])), false);
    let text = document::render(&col, None).unwrap();
    assert!(!text.starts_with("format = 34"), "{text}");
    assert!(
        !text.contains("color2") && !text.contains("angle"),
        "{text}"
    );
}

#[test]
fn a_gradient_round_trips_in_format_34() {
    let (col, _) = collection(Some(gradient()), false);
    let text = document::render(&col, None).unwrap();
    assert!(text.starts_with("format = 34"), "{text}");
    assert!(text.contains("color2") && text.contains("angle"), "{text}");
    let back = document::parse::<SceneCollection>(&text).unwrap().document;
    assert_eq!(back, col);
}

#[test]
fn a_gradient_in_a_canvas_override_also_needs_format_34() {
    let mut col = SceneCollection::new();
    let (canvas, _) = col
        .add_canvas("Main", Size::new(1920, 1080), FrameRate::FPS_30)
        .unwrap();
    let (source, _) = col
        .add_source(
            "Cam",
            NodeTypeId::new("org.rbs.source.camera"),
            Settings::new(),
        )
        .unwrap();
    let (scene, _) = col.add_scene("Talk", SceneScope::Shared).unwrap();
    let (item, _) = col
        .add_item(
            scene,
            ItemContent::Source(source),
            Layout::new([0.0, 0.0], [640.0, 360.0]),
            None,
        )
        .unwrap();
    let styled = Layout::new([0.0, 0.0], [640.0, 360.0])
        .with_style(ItemStyle::new(Shape::Circle).with_border(Some(gradient())));
    col.set_item_layout(item, Some(canvas), styled).unwrap();
    let text = document::render(&col, None).unwrap();
    assert!(text.starts_with("format = 34"), "{text}");
    assert_eq!(
        document::parse::<SceneCollection>(&text).unwrap().document,
        col
    );
}

#[test]
fn an_older_format_refuses_the_keys_instead_of_dropping_them() {
    let (col, _) = collection(Some(gradient()), false);
    let text = document::render(&col, None).unwrap();
    assert!(
        document::parse::<SceneCollection>(&text.replacen("format = 34", "format = 33", 1))
            .is_err()
    );
}

#[test]
fn angle_without_color2_is_refused() {
    let (col, _) = collection(Some(gradient()), false);
    let text = document::render(&col, None).unwrap();
    let no_end: String = text
        .lines()
        .filter(|l| !l.trim_start().starts_with("color2"))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        document::parse::<SceneCollection>(&no_end).is_err(),
        "{no_end}"
    );
}

fn moving(kind: MotionKind, speed: f32) -> Border {
    Border::new(8.0, [255, 122, 26, 255]).with_gradient(Some(
        BorderGradient::new([180, 60, 255, 255], 135.0)
            .with_motion(Some(GradientMotion::new(kind, speed))),
    ))
}

#[test]
fn a_still_gradient_keeps_format_34_and_a_moving_one_writes_35() {
    let (col, _) = collection(Some(gradient()), false);
    let text = document::render(&col, None).unwrap();
    assert!(
        text.starts_with("format = 34") && !text.contains("anim"),
        "{text}"
    );
    for (kind, speed) in [(MotionKind::Slide, 0.5), (MotionKind::Rotate, 90.0)] {
        let (col, _) = collection(Some(moving(kind, speed)), false);
        let text = document::render(&col, None).unwrap();
        assert!(text.starts_with("format = 35"), "{text}");
        assert!(text.contains("anim_speed"), "{text}");
        assert_eq!(
            document::parse::<SceneCollection>(&text).unwrap().document,
            col
        );
    }
}

#[test]
fn an_older_format_refuses_the_motion_keys() {
    let (col, _) = collection(Some(moving(MotionKind::Slide, 0.5)), false);
    let text = document::render(&col, None).unwrap();
    assert!(
        document::parse::<SceneCollection>(&text.replacen("format = 35", "format = 34", 1))
            .is_err()
    );
}

#[test]
fn a_speed_without_a_motion_or_an_unknown_motion_is_refused() {
    let (col, _) = collection(Some(moving(MotionKind::Slide, 0.5)), false);
    let text = document::render(&col, None).unwrap();
    let no_anim: String = text
        .lines()
        .filter(|l| !l.trim_start().starts_with("anim ="))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        document::parse::<SceneCollection>(&no_anim).is_err(),
        "{no_anim}"
    );
    let odd = text.replace("anim = \"slide\"", "anim = \"spin\"");
    assert!(document::parse::<SceneCollection>(&odd).is_err(), "{odd}");
}
