//! An item's show style in the scene collection document (format 37, ADR-0252).

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use rbs_core::media::Size;
use rbs_core::timing::FrameRate;
use rbs_graph::node::NodeTypeId;
use rbs_scene::SceneCollection;
use rbs_scene::model::{
    ItemContent, ItemId, Layout, SHOW_MOTION_ZOOM, SceneScope, Settings, ShowMotion, ShowStyle,
};
use rbs_user_data::document;

fn one_item() -> (SceneCollection, ItemId) {
    let mut col = SceneCollection::new();
    let (canvas, _) = col
        .add_canvas("Main", Size::new(1920, 1080), FrameRate::FPS_30)
        .unwrap();
    let (scene, _) = col.add_scene("Show", SceneScope::Canvas(canvas)).unwrap();
    let (logo, _) = col
        .add_source(
            "Logo",
            NodeTypeId::new("org.rbs.source.image"),
            Settings::new(),
        )
        .unwrap();
    let (item, _) = col
        .add_item(
            scene,
            ItemContent::Source(logo),
            Layout::new([0.0, 0.0], [100.0, 100.0]),
            None,
        )
        .unwrap();
    (col, item)
}

#[test]
fn a_show_style_round_trips_only_in_format_37() {
    let (mut col, item) = one_item();
    let plain = document::render(&col, None).unwrap();
    assert!(!plain.contains("show_style"), "{plain}");
    assert!(!plain.starts_with("format = 37"), "{plain}");
    let style = ShowStyle {
        enter: ShowMotion::new(SHOW_MOTION_ZOOM, 450),
        ..ShowStyle::default_fade()
    };
    col.set_item_show_style(item, Some(style.clone())).unwrap();
    let text = document::render(&col, None).unwrap();
    assert!(text.starts_with("format = 37"), "{text}");
    let back = document::parse::<SceneCollection>(&text).unwrap().document;
    assert_eq!(back, col);
    assert_eq!(back.item(item).unwrap().1.show_style, Some(style));
    // An older format must refuse the key rather than drop it.
    assert!(
        document::parse::<SceneCollection>(&text.replacen("format = 37", "format = 36", 1))
            .is_err()
    );
}

#[test]
fn an_unknown_kind_is_kept_as_written() {
    let (mut col, item) = one_item();
    let style = ShowStyle {
        enter: ShowMotion::new("org.example.spin", 700),
        ..ShowStyle::default_fade()
    };
    assert!(
        style.enter.is_cut(),
        "an id this build does not know draws as a cut"
    );
    col.set_item_show_style(item, Some(style.clone())).unwrap();
    let text = document::render(&col, None).unwrap();
    let back = document::parse::<SceneCollection>(&text).unwrap().document;
    assert_eq!(back.item(item).unwrap().1.show_style, Some(style));
}

#[test]
fn an_unknown_direction_is_refused() {
    let (mut col, item) = one_item();
    col.set_item_show_style(item, Some(ShowStyle::default_fade()))
        .unwrap();
    let text = document::render(&col, None).unwrap();
    let bad = text.replacen(
        "kind = \"fade\"",
        "direction = \"sideways\"\nkind = \"fade\"",
        1,
    );
    assert!(document::parse::<SceneCollection>(&bad).is_err(), "{bad}");
}
