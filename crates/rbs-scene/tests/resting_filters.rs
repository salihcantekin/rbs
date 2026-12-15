//! Resting filter types (ADR-0207 decision 2): a filter of a type the host says rests
//! stays in the collection but has no node, is not in its source's chain and so is
//! never scheduled; when the type wakes the filter is bound again, and resting again
//! removes its node. No test sleeps (ADR-0032).

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use std::collections::BTreeSet;
use std::sync::Arc;

use rbs_core::lifecycle::Lifecycle;
use rbs_core::media::Size;
use rbs_core::timing::FrameRate;
use rbs_graph::description::{GraphDescription, NodeId, PartitionId};
use rbs_graph::node::{LinkKind, NodeDescriptor, NodeKind, NodeTypeId, Pin};
use rbs_scene::SceneCollection;
use rbs_scene::binder::SceneBinder;
use rbs_scene::model::{ItemContent, Layout, SceneScope, Settings};

const AUDIO: PartitionId = PartitionId(7);
const MIC: &str = "org.rbs.source.mic";
const GAIN: &str = "org.rbs.audio-filter.gain";
const ECHO: &str = "org.rbs.audio-filter.echo-cancel";

fn types(id: &NodeTypeId) -> Option<Arc<NodeDescriptor>> {
    let d = |kind, inputs, outputs| {
        Some(Arc::new(NodeDescriptor::new(
            id.clone(),
            kind,
            inputs,
            outputs,
        )))
    };
    match id.as_str() {
        "org.rbs.compositor" => d(
            NodeKind::Compositor,
            vec![Pin::many("layers", LinkKind::Video)],
            vec![Pin::one("video", LinkKind::Video)],
        ),
        "org.rbs.audio.mixer" => d(
            NodeKind::AudioMixer,
            vec![Pin::many("in", LinkKind::Audio)],
            vec![Pin::one("main", LinkKind::Audio)],
        ),
        MIC => d(
            NodeKind::Source,
            vec![],
            vec![Pin::one("audio", LinkKind::Audio)],
        ),
        GAIN | ECHO => d(
            NodeKind::AudioFilter,
            vec![Pin::one("in", LinkKind::Audio)],
            vec![Pin::one("out", LinkKind::Audio)],
        ),
        _ => None,
    }
}

fn ty(s: &str) -> NodeTypeId {
    NodeTypeId::new(s)
}

fn links_into(graph: &GraphDescription, node: NodeId) -> Vec<NodeId> {
    graph
        .links()
        .iter()
        .filter(|l| l.to.node == node)
        .map(|l| l.from.node)
        .collect()
}

/// Attaches an output to the mixer so `plan()` schedules what it hears.
fn attach_output(graph: &mut GraphDescription, mixer: NodeId) {
    let out = graph
        .add_node(Arc::new(NodeDescriptor::new(
            ty("org.rbs.output.audio"),
            NodeKind::Output,
            vec![Pin::one("in", LinkKind::Audio)],
            vec![],
        )))
        .unwrap();
    graph.set_state(out, Lifecycle::Standby).unwrap();
    graph.set_state(out, Lifecycle::Active).unwrap();
    graph.connect(mixer, "main", out, "in").unwrap();
}

#[test]
fn a_resting_filter_type_has_no_node_and_is_not_scheduled_until_it_wakes() {
    let mut col = SceneCollection::new();
    let (wide, _) = col
        .add_canvas("Wide", Size::new(1920, 1080), FrameRate::FPS_60)
        .unwrap();
    let (mic, _) = col.add_source("Mic", ty(MIC), Settings::new()).unwrap();
    let (live, _) = col.add_scene("Live", SceneScope::Shared).unwrap();
    col.add_item(
        live,
        ItemContent::Source(mic),
        Layout::new([0.0, 0.0], [100.0, 100.0]),
        None,
    )
    .unwrap();
    col.set_program(wide, Some(live)).unwrap();
    let (gain, _) = col.add_filter(mic, ty(GAIN), Settings::new()).unwrap();
    let (echo, _) = col.add_filter(mic, ty(ECHO), Settings::new()).unwrap();
    let mut graph = GraphDescription::new();
    let mut binder = SceneBinder::new(types).with_audio(AUDIO);

    // Resting from the first sync: the echo filter is saved but has no node, and the
    // mixer hears the gain filter, the tail of what is left.
    assert!(binder.set_resting_filter_types(BTreeSet::from([ty(ECHO)])));
    assert!(
        !binder.set_resting_filter_types(BTreeSet::from([ty(ECHO)])),
        "a repeat changes nothing"
    );
    let report = binder.sync(&col, &mut graph).unwrap();
    assert!(report.problems.is_empty(), "{:?}", report.problems);
    let mixer = binder.mixer(wide).unwrap();
    attach_output(&mut graph, mixer);
    let gain_node = binder.filter_node(mic, gain).unwrap();
    assert_eq!(binder.filter_node(mic, echo), None, "no node while resting");
    assert_eq!(links_into(&graph, mixer), [gain_node]);
    assert!(
        graph
            .nodes()
            .iter()
            .all(|n| n.descriptor.type_id != ty(ECHO)),
        "nothing of the resting type is in the graph"
    );
    let plan = graph.plan();
    assert!(plan.order.contains(&gain_node));

    // Awake (a return plays): the filter is bound, chained and scheduled.
    assert!(binder.set_resting_filter_types(BTreeSet::new()));
    let report = binder.sync(&col, &mut graph).unwrap();
    let echo_node = binder.filter_node(mic, echo).unwrap();
    assert!(report.created_filters.contains(&(echo, echo_node)));
    assert_eq!(links_into(&graph, echo_node), [gain_node]);
    assert_eq!(links_into(&graph, mixer), [echo_node]);
    assert_eq!(graph.node(echo_node).unwrap().state, Lifecycle::Active);
    assert!(graph.plan().order.contains(&echo_node));

    // The call ends: the node is retired, nothing of it is left scheduled.
    assert!(binder.set_resting_filter_types(BTreeSet::from([ty(ECHO)])));
    let report = binder.sync(&col, &mut graph).unwrap();
    assert!(report.retired_filters.contains(&echo_node));
    assert!(graph.node(echo_node).is_none());
    assert_eq!(binder.filter_node(mic, echo), None);
    assert_eq!(links_into(&graph, mixer), [gain_node]);
    assert!(!graph.plan().order.contains(&echo_node));
    // The collection still has the filter: resting is not a removal.
    let saved = col.source(mic).unwrap();
    assert!(saved.filters.iter().any(|f| f.id == echo && f.enabled));
}
