//! A filter's live toggle values in the scene collection document (format 33,
//! ADR-0202).

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use rbs_core::media::Size;
use rbs_core::timing::FrameRate;
use rbs_graph::node::NodeTypeId;
use rbs_scene::SceneCollection;
use rbs_scene::model::Settings;
use rbs_user_data::document;

#[test]
fn a_live_value_round_trips_only_in_format_33() {
    let mut col = SceneCollection::new();
    col.add_canvas("Main", Size::new(1920, 1080), FrameRate::FPS_30)
        .unwrap();
    let (source, _) = col
        .add_source(
            "Screen",
            NodeTypeId::new("org.rbs.source.display"),
            Settings::new(),
        )
        .unwrap();
    let (filter, _) = col
        .add_filter(
            source,
            NodeTypeId::new("org.rbs.filter.pointer-zoom"),
            Settings::new(),
        )
        .unwrap();
    let plain = document::render(&col, None).unwrap();
    assert!(!plain.contains("live"), "{plain}");
    assert!(!plain.starts_with("format = 33"), "{plain}");
    col.set_filter_live(source, filter, "zoomed", true).unwrap();
    let text = document::render(&col, None).unwrap();
    assert!(text.starts_with("format = 33"), "{text}");
    let back = document::parse::<SceneCollection>(&text).unwrap().document;
    assert_eq!(back, col);
    assert_eq!(back.filter_live(source, filter, "zoomed"), Some(true));
    // An older format must refuse the key rather than drop it.
    assert!(
        document::parse::<SceneCollection>(&text.replacen("format = 33", "format = 32", 1))
            .is_err()
    );
}
