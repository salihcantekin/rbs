//! Sources left out of device sends in the scene collection document (format 36,
//! ADR-0246 decision 7).

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use rbs_core::media::Size;
use rbs_core::timing::FrameRate;
use rbs_graph::node::NodeTypeId;
use rbs_scene::SceneCollection;
use rbs_scene::model::{LeftOut, Settings};
use rbs_user_data::DataError;
use rbs_user_data::document::{self, Document};

const CANVAS: &str =
    "[[canvases]]\nid = 0\nname = \"Main\"\nwidth = 1920\nheight = 1080\nframe_rate = [30, 1]\n";
const SOURCE: &str = "[[sources]]\nid = 0\nname = \"Call\"\ntype = \"org.rbs.source.microphone\"\n";

fn with_left_out() -> SceneCollection {
    let mut col = SceneCollection::new();
    let (canvas, _) = col
        .add_canvas("Main", Size::new(1920, 1080), FrameRate::FPS_30)
        .unwrap();
    let ty = || NodeTypeId::new("org.rbs.source.microphone");
    let (call, _) = col.add_source("Call", ty(), Settings::new()).unwrap();
    col.add_source("Mic", ty(), Settings::new()).unwrap();
    col.set_left_out(canvas, call, LeftOut::of([1]).unwrap())
        .unwrap();
    col
}

#[test]
fn left_out_sources_round_trip_as_format_36() {
    let col = with_left_out();
    assert_eq!(col.write_format(), 36);
    let text = document::render(&col, Some("Show")).unwrap();
    assert!(text.starts_with("format = 36"), "{text}");
    assert!(text.contains("left_out"), "{text}");
    let back = document::parse::<SceneCollection>(&text).unwrap().document;
    assert_eq!(back, col);
    let canvas = back.canvases().next().unwrap().id;
    assert_eq!(back.left_out_of(canvas, 1).len(), 1);
    assert!(back.left_out_of(canvas, 2).is_empty());
}

#[test]
fn a_collection_that_leaves_nothing_out_keeps_its_older_format() {
    let mut col = with_left_out();
    let canvas = col.canvases().next().unwrap().id;
    let call = col.sources().next().unwrap().id;
    col.set_left_out(canvas, call, LeftOut::NONE).unwrap();
    assert!(col.write_format() < 36);
    let text = document::render(&col, Some("Show")).unwrap();
    assert!(!text.contains("left_out"), "{text}");
}

#[test]
fn a_format_35_file_loads_with_nothing_left_out() {
    let text = format!("format = 35\nkind = \"scene-collection\"\n{CANVAS}{SOURCE}");
    let col = document::parse::<SceneCollection>(&text).unwrap().document;
    let canvas = col.canvases().next().unwrap().id;
    assert!(col.left_out_of(canvas, 1).is_empty());
}

#[test]
fn left_out_in_a_format_before_36_is_refused() {
    let left = "[[canvases.left_out]]\nsource = 0\nsends = [1]\n";
    let text = format!("format = 35\nkind = \"scene-collection\"\n{CANVAS}{left}{SOURCE}");
    match document::parse::<SceneCollection>(&text) {
        Err(DataError::Invalid(why)) => assert!(why.to_string().contains("left_out"), "{why}"),
        other => panic!("expected Invalid, got {other:?}"),
    }
}

#[test]
fn a_send_number_other_than_1_or_2_is_refused() {
    let left = "[[canvases.left_out]]\nsource = 0\nsends = [3]\n";
    let text = format!("format = 36\nkind = \"scene-collection\"\n{CANVAS}{left}{SOURCE}");
    assert!(matches!(
        document::parse::<SceneCollection>(&text),
        Err(DataError::Invalid(_))
    ));
}

#[test]
fn a_newer_file_is_refused() {
    let text = format!(
        "format = {}\nkind = \"scene-collection\"\n{CANVAS}{SOURCE}",
        SceneCollection::FORMAT + 1
    );
    assert!(document::parse::<SceneCollection>(&text).is_err());
}
