//! The master chain in the scene collection document (format 38, ADR-0092 decision
//! 6a) and live values of bus filters (format 33, ADR-0202).

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use rbs_core::media::Size;
use rbs_core::timing::FrameRate;
use rbs_graph::node::NodeTypeId;
use rbs_scene::SceneCollection;
use rbs_scene::model::{BusId, Settings};
use rbs_user_data::DataError;
use rbs_user_data::document::{self, Document};

const CANVAS: &str =
    "[[canvases]]\nid = 0\nname = \"Main\"\nwidth = 1920\nheight = 1080\nframe_rate = [30, 1]\n";

fn limiter() -> NodeTypeId {
    NodeTypeId::new("org.rbs.audio-filter.limiter")
}

fn canvas() -> (SceneCollection, rbs_scene::model::CanvasId) {
    let mut col = SceneCollection::new();
    let (canvas, _) = col
        .add_canvas("Main", Size::new(1920, 1080), FrameRate::FPS_30)
        .unwrap();
    (col, canvas)
}

#[test]
fn a_master_chain_round_trips_as_format_38() {
    let (mut col, canvas) = canvas();
    let (f, _) = col
        .add_bus_filter(canvas, BusId::MAIN, limiter(), Settings::new())
        .unwrap();
    col.set_bus_filter_enabled(canvas, BusId::MAIN, f, false)
        .unwrap();
    assert_eq!(col.write_format(), 38);
    let text = document::render(&col, Some("Show")).unwrap();
    assert!(text.starts_with("format = 38"), "{text}");
    assert!(text.contains("master_filters"), "{text}");
    let back = document::parse::<SceneCollection>(&text).unwrap().document;
    assert_eq!(back, col);
}

#[test]
fn a_collection_without_a_master_chain_keeps_its_older_format() {
    let (mut col, canvas) = canvas();
    let (f, _) = col
        .add_bus_filter(canvas, BusId::MAIN, limiter(), Settings::new())
        .unwrap();
    col.remove_bus_filter(canvas, BusId::MAIN, f).unwrap();
    assert!(col.write_format() < 38);
    let text = document::render(&col, Some("Show")).unwrap();
    assert!(!text.contains("master_filters"), "{text}");
}

#[test]
fn master_filters_in_a_format_before_38_are_refused() {
    let chain = "[[canvases.master_filters]]\nid = 0\ntype = \"org.rbs.audio-filter.limiter\"\n";
    let text =
        format!("format = 37\nkind = \"scene-collection\"\n{CANVAS}{chain}[next]\nfilter = 1\n");
    match document::parse::<SceneCollection>(&text) {
        Err(DataError::Invalid(why)) => {
            assert!(why.to_string().contains("master_filters"), "{why}");
        }
        other => panic!("expected Invalid, got {other:?}"),
    }
}

#[test]
fn a_filter_id_used_by_a_source_and_the_master_is_refused() {
    let source = "[[sources]]\nid = 0\nname = \"Mic\"\ntype = \"org.rbs.source.microphone\"\n\
                  [[sources.filters]]\nid = 0\ntype = \"org.rbs.audio-filter.gain\"\n";
    let chain = "[[canvases.master_filters]]\nid = 0\ntype = \"org.rbs.audio-filter.limiter\"\n";
    let text = format!("format = 38\nkind = \"scene-collection\"\n{CANVAS}{chain}{source}");
    assert!(document::parse::<SceneCollection>(&text).is_err());
}

#[test]
fn a_bus_filters_live_value_is_kept_as_format_33() {
    let (mut col, canvas) = canvas();
    let (vod, _) = col.add_bus(canvas, "VOD safe").unwrap();
    let (f, _) = col
        .add_bus_filter(canvas, vod, limiter(), Settings::new())
        .unwrap();
    col.set_bus_filter_live(canvas, vod, f, "bypass", true)
        .unwrap();
    assert_eq!(col.write_format(), 33);
    let text = document::render(&col, Some("Show")).unwrap();
    let back = document::parse::<SceneCollection>(&text).unwrap().document;
    assert_eq!(back, col);
}
