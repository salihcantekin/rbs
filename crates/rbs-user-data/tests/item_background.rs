//! An item style's background in the scene collection document (format 40, ADR-0274),
//! and the move of a text source's `background` setting into it.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use rbs_core::media::Size;
use rbs_core::timing::FrameRate;
use rbs_graph::node::NodeTypeId;
use rbs_scene::SceneCollection;
use rbs_scene::model::{
    Background, BorderGradient, GradientMotion, ItemContent, ItemStyle, Layout, MotionKind,
    SceneScope, SettingValue, Settings, Shape, SourceId,
};
use rbs_user_data::document;

const TEXT: &str = "org.rbs.source.text";

fn layout() -> Layout {
    Layout::new([0.0, 0.0], [640.0, 120.0])
}

fn with(style: ItemStyle) -> SceneCollection {
    let mut col = SceneCollection::new();
    col.add_canvas("Main", Size::new(1920, 1080), FrameRate::FPS_30)
        .unwrap();
    let (source, _) = col
        .add_source(
            "Logo",
            NodeTypeId::new("org.rbs.source.image"),
            Settings::new(),
        )
        .unwrap();
    let (scene, _) = col.add_scene("Talk", SceneScope::Shared).unwrap();
    col.add_item(
        scene,
        ItemContent::Source(source),
        layout().with_style(style),
        None,
    )
    .unwrap();
    col
}

#[test]
fn a_plain_rectangle_with_only_a_background_round_trips_in_format_40() {
    let style = ItemStyle::default().with_background(Some(Background::new([10, 20, 30, 200])));
    let col = with(style);
    let text = document::render(&col, None).unwrap();
    assert!(text.starts_with("format = 40"), "{text}");
    assert!(
        text.contains("[scenes.items.layout.style.background]"),
        "{text}"
    );
    assert_eq!(
        document::parse::<SceneCollection>(&text).unwrap().document,
        col
    );
}

#[test]
fn a_moving_gradient_background_round_trips() {
    let bg = Background::new([255, 0, 0, 255]).with_gradient(Some(
        BorderGradient::new([0, 0, 255, 255], 90.0)
            .with_motion(Some(GradientMotion::new(MotionKind::Slide, 0.5))),
    ));
    let col = with(ItemStyle::new(Shape::Rectangle { radius: 12.0 }).with_background(Some(bg)));
    let text = document::render(&col, None).unwrap();
    assert!(text.contains("anim = \"slide\""), "{text}");
    assert_eq!(
        document::parse::<SceneCollection>(&text).unwrap().document,
        col
    );
}

#[test]
fn a_file_without_backgrounds_keeps_its_older_format() {
    let col = with(ItemStyle::new(Shape::Circle));
    let text = document::render(&col, None).unwrap();
    assert!(!text.starts_with("format = 40"), "{text}");
}

#[test]
fn an_older_format_refuses_a_background_table() {
    let style = ItemStyle::default().with_background(Some(Background::new([1, 2, 3, 255])));
    let text = document::render(&with(style), None).unwrap();
    let old = text.replacen("format = 40", "format = 39", 1);
    assert!(document::parse::<SceneCollection>(&old).is_err());
}

#[test]
fn angle_without_color2_is_refused() {
    let bg = Background::new([255, 0, 0, 255])
        .with_gradient(Some(BorderGradient::new([0, 0, 255, 255], 90.0)));
    let text =
        document::render(&with(ItemStyle::default().with_background(Some(bg))), None).unwrap();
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

/// A format 39 document: one text source with a background shown in two scenes, one
/// with a per-canvas override, and one text source with a background no item shows.
fn old_text_document() -> (String, SourceId, SourceId) {
    let mut col = SceneCollection::new();
    let (main, _) = col
        .add_canvas("Main", Size::new(1920, 1080), FrameRate::FPS_30)
        .unwrap();
    let mut settings = Settings::new();
    settings.insert("text".into(), SettingValue::Text("News".into()));
    settings.insert("background".into(), SettingValue::Text("#203040ff".into()));
    settings.insert("padding".into(), SettingValue::Float(12.0));
    let (shown, _) = col
        .add_source("Ticker", NodeTypeId::new(TEXT), settings.clone())
        .unwrap();
    let (unshown, _) = col
        .add_source("Spare", NodeTypeId::new(TEXT), settings)
        .unwrap();
    let (a, _) = col.add_scene("A", SceneScope::Shared).unwrap();
    let (b, _) = col.add_scene("B", SceneScope::Shared).unwrap();
    col.add_item(a, ItemContent::Source(shown), layout(), None)
        .unwrap();
    let (item_b, _) = col
        .add_item(
            b,
            ItemContent::Source(shown),
            layout().with_style(ItemStyle::new(Shape::Rectangle { radius: 8.0 })),
            None,
        )
        .unwrap();
    col.set_item_layout(item_b, Some(main), layout()).unwrap();
    let text = document::render(&col, None).unwrap();
    assert!(!text.starts_with("format = 40"), "{text}");
    (text, shown, unshown)
}

#[test]
fn a_format_39_text_background_moves_into_every_item_that_shows_it() {
    let (text, shown, unshown) = old_text_document();
    let col = document::parse::<SceneCollection>(&text).unwrap().document;
    let bg = Some(Background::new([0x20, 0x30, 0x40, 0xff]));
    let mut seen = 0;
    for scene in col.scenes() {
        for item in &scene.items {
            if item.content == ItemContent::Source(shown) {
                seen += 1;
                assert_eq!(item.layout.style.background, bg);
                for over in item.overrides.values() {
                    assert_eq!(over.style.background, bg);
                }
            }
        }
    }
    assert_eq!(seen, 2);
    // The shape of the second item is kept beside its new background.
    assert!(col.scenes().any(|s| {
        s.items.iter().any(|i| {
            i.layout.style.shape == Shape::Rectangle { radius: 8.0 }
                && i.layout.style.background == bg
        })
    }));
    let shown_settings = &col.source(shown).unwrap().settings;
    assert!(!shown_settings.contains_key("background"));
    assert!(shown_settings.contains_key("padding"));
    // A source no item shows keeps the key; the text reader reports and drops it.
    assert!(
        col.source(unshown)
            .unwrap()
            .settings
            .contains_key("background")
    );
    // Written again, the document now needs format 40 and has no text background.
    let again = document::render(&col, None).unwrap();
    assert!(again.starts_with("format = 40"), "{again}");
}
