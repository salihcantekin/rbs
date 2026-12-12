//! Listened sources (ADR-0231 decision 4): a source a sound-level rule names is Active
//! and warm whatever its `run` is, is never drawn or delivered a level, never lingers,
//! and Deactivate still wins. No test sleeps (ADR-0032).

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use rbs_core::lifecycle::Lifecycle;
use rbs_core::media::Size;
use rbs_core::timing::FrameRate;
use rbs_graph::description::GraphDescription;
use rbs_graph::node::{LinkKind, NodeDescriptor, NodeKind, NodeTypeId, Pin};
use rbs_scene::STANDBY_HINT;
use rbs_scene::SceneCollection;
use rbs_scene::activity::{ActivityTraits, OnReturn, Run};
use rbs_scene::binder::{NodeTypes, Role, SceneBinder};
use rbs_scene::model::{ItemContent, Layout, SceneScope, Settings, SourceId};

const PAGE: &str = "org.rbs.source.browser";

/// A page that runs only when shown by default (not linked while warm).
struct Types;

impl NodeTypes for Types {
    fn descriptor(&self, id: &NodeTypeId) -> Option<Arc<NodeDescriptor>> {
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
            PAGE => d(
                NodeKind::Source,
                vec![],
                vec![Pin::one("video", LinkKind::Video)],
            ),
            _ => None,
        }
    }

    fn activity(&self, _id: &NodeTypeId) -> ActivityTraits {
        ActivityTraits::new(
            &[Run::Placed, Run::Shown, Run::OnAir],
            &[OnReturn::Continue, OnReturn::Restart],
            Run::Shown,
            Some(OnReturn::Continue),
            false,
        )
    }
}

struct Rig {
    col: SceneCollection,
    graph: GraphDescription,
    binder: SceneBinder,
    page: SourceId,
    canvas: rbs_scene::model::CanvasId,
}

/// A page placed only in the "Shelf" scene while "Live" is on air.
fn rig() -> Rig {
    let mut col = SceneCollection::new();
    let (canvas, _) = col
        .add_canvas("Main", Size::new(1920, 1080), FrameRate::FPS_30)
        .unwrap();
    let (live, _) = col.add_scene("Live", SceneScope::Shared).unwrap();
    let (shelf, _) = col.add_scene("Shelf", SceneScope::Shared).unwrap();
    let (page, _) = col
        .add_source("Page", NodeTypeId::new(PAGE), Settings::new())
        .unwrap();
    col.add_item(
        shelf,
        ItemContent::Source(page),
        Layout::new([0.0, 0.0], [100.0, 100.0]),
        None,
    )
    .unwrap();
    col.set_program(canvas, Some(live)).unwrap();
    let mut r = Rig {
        col,
        graph: GraphDescription::new(),
        binder: SceneBinder::new(Types),
        page,
        canvas,
    };
    r.sync();
    r
}

impl Rig {
    fn sync(&mut self) {
        self.binder.sync(&self.col, &mut self.graph).unwrap();
    }

    fn active(&self) -> bool {
        let node = self.binder.source_node(self.page).unwrap();
        self.graph.node(node).unwrap().state == Lifecycle::Active
    }

    fn drawn(&self) -> bool {
        let comp = self.binder.compositor(self.canvas, Role::Program).unwrap();
        let node = self.binder.source_node(self.page).unwrap();
        self.graph
            .links()
            .iter()
            .any(|l| l.to.node == comp && l.from.node == node)
    }
}

#[test]
fn a_listened_source_off_air_runs_without_being_drawn_or_given_a_level() {
    let mut r = rig();
    assert!(!r.active(), "a page that runs when shown is idle off air");

    r.binder.set_listened(BTreeSet::from([r.page]));
    let report = r.binder.sync(&r.col, &mut r.graph).unwrap();
    assert!(r.active(), "listening makes it Active");
    assert!(!r.drawn(), "it is never linked to a compositor");
    assert!(report.on_air_sources.is_empty(), "it is not on air");
    assert!(
        report.level_changes.iter().all(|c| c.0 != r.page),
        "no level is delivered: {:?}",
        report.level_changes
    );
    assert!(!r.binder.is_lingering(r.page));

    r.binder.set_listened(BTreeSet::new());
    r.sync();
    assert!(!r.active(), "it rests again when nothing listens");
    assert!(!r.binder.is_lingering(r.page), "listening left no linger");
}

#[test]
fn deactivate_wins_over_listening() {
    let mut r = rig();
    let mut hints = BTreeMap::new();
    hints.insert(STANDBY_HINT.to_owned(), "1".to_owned());
    let settings = r.col.source(r.page).unwrap().settings.clone();
    r.col
        .set_source_settings_and_hints(r.page, settings, hints)
        .unwrap();
    r.binder.set_listened(BTreeSet::from([r.page]));
    r.sync();
    assert!(!r.active());
}

#[test]
fn an_unknown_listened_id_is_ignored() {
    let mut r = rig();
    r.binder
        .set_listened(BTreeSet::from([SourceId::from_raw(999)]));
    r.sync();
    assert!(!r.active());
}
