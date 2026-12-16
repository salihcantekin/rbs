//! Contract tests for the scene binder, continued: hold scenes and transitions.
#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.
use rbs_core::lifecycle::Lifecycle;
use rbs_core::media::Size;
use rbs_core::timing::FrameRate;
use rbs_graph::description::{GraphDescription, NodeId, PartitionId};
use rbs_graph::node::{LinkKind, NodeDescriptor, NodeKind, NodeTypeId, Pin};
use rbs_scene::SceneCollection;
use rbs_scene::activity::{ActivityTraits, OnReturn, Run};
use rbs_scene::binder::{HoldScene, NodeTypes, Role, SceneBinder};
use rbs_scene::model::{CanvasId, ItemContent, Layout, SceneId, SceneScope, Settings, SourceId};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

const AUDIO: PartitionId = PartitionId(7);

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
        "org.rbs.source.camera" | "org.rbs.source.screen" | "org.rbs.source.display" => d(
            NodeKind::Source,
            vec![],
            vec![Pin::one("video", LinkKind::Video)],
        ),
        "org.rbs.source.mic" => d(
            NodeKind::Source,
            vec![],
            vec![Pin::one("audio", LinkKind::Audio)],
        ),
        // A node with both outputs and no sound type (ADR-0106 decision 7).
        "org.rbs.source.camera-mic" => d(
            NodeKind::Source,
            vec![],
            vec![
                Pin::one("video", LinkKind::Video),
                Pin::one("audio", LinkKind::Audio),
            ],
        ),
        // Picture nodes of picture-and-sound types (ADR-0106 decision 5).
        "org.rbs.source.media" | "org.rbs.source.browser" => d(
            NodeKind::Source,
            vec![],
            vec![Pin::one("video", LinkKind::Video)],
        ),
        "org.rbs.media.sound" | "org.rbs.browser.sound" => d(
            NodeKind::Source,
            vec![],
            vec![Pin::one("audio", LinkKind::Audio)],
        ),
        "org.rbs.audio.mixer" => d(
            NodeKind::AudioMixer,
            vec![Pin::many("in", LinkKind::Audio)],
            vec![Pin::one("main", LinkKind::Audio)],
        ),
        "org.rbs.filter.lut" | "org.rbs.filter.key" => d(
            NodeKind::VideoFilter,
            vec![Pin::one("in", LinkKind::Video)],
            vec![Pin::one("out", LinkKind::Video)],
        ),
        "org.rbs.audio-filter.gain" | "org.rbs.audio-filter.gate" => d(
            NodeKind::AudioFilter,
            vec![Pin::one("in", LinkKind::Audio)],
            vec![Pin::one("out", LinkKind::Audio)],
        ),
        "org.rbs.audio-filter.ducker" => d(
            NodeKind::AudioFilter,
            vec![
                Pin::one("in", LinkKind::Audio),
                Pin::one("key", LinkKind::Audio),
            ],
            vec![Pin::one("out", LinkKind::Audio)],
        ),
        _ => None,
    }
}

/// The activity traits of the test types (ADR-0152): media and browser run while a
/// shown scene draws them, as `rbs-sources` declares; everything else while placed.
fn activity_of(type_id: &NodeTypeId) -> ActivityTraits {
    match type_id.as_str() {
        "org.rbs.source.media" | "org.rbs.source.browser" => ActivityTraits::new(
            &[Run::Placed, Run::Shown, Run::OnAir],
            &[OnReturn::Resume, OnReturn::Restart],
            Run::Shown,
            Some(OnReturn::Restart),
            false,
        ),
        _ => ActivityTraits::PLACED,
    }
}

/// [`types`] with the sound node types of the picture-and-sound types (ADR-0106).
struct Types;

impl NodeTypes for Types {
    fn descriptor(&self, type_id: &NodeTypeId) -> Option<Arc<NodeDescriptor>> {
        types(type_id)
    }

    fn sound_type(&self, picture: &NodeTypeId) -> Option<NodeTypeId> {
        match picture.as_str() {
            "org.rbs.source.media" => Some(ty("org.rbs.media.sound")),
            "org.rbs.source.browser" => Some(ty("org.rbs.browser.sound")),
            "org.example.unsounded" => Some(ty("org.example.missing-sound")),
            _ => None,
        }
    }

    fn activity(&self, type_id: &NodeTypeId) -> ActivityTraits {
        activity_of(type_id)
    }
}

fn ty(s: &str) -> NodeTypeId {
    NodeTypeId::new(s)
}

fn full() -> Layout {
    Layout::new([0.0, 0.0], [100.0, 100.0])
}

struct Setup {
    col: SceneCollection,
    graph: GraphDescription,
    binder: SceneBinder,
    wide: CanvasId,
    tall: CanvasId,
    cam: SourceId,
    screen: SourceId,
    live: SceneId,
}

fn setup() -> Setup {
    let mut col = SceneCollection::new();
    let (wide, _) = col
        .add_canvas("Wide", Size::new(1920, 1080), FrameRate::FPS_60)
        .unwrap();
    let (tall, _) = col
        .add_canvas("Tall", Size::new(1080, 1920), FrameRate::FPS_30)
        .unwrap();
    let (cam, _) = col
        .add_source("Cam", ty("org.rbs.source.camera"), Settings::new())
        .unwrap();
    let (screen, _) = col
        .add_source("Screen", ty("org.rbs.source.screen"), Settings::new())
        .unwrap();
    let (live, _) = col.add_scene("Live", SceneScope::Shared).unwrap();
    col.add_item(live, ItemContent::Source(screen), full(), None)
        .unwrap();
    col.add_item(live, ItemContent::Source(cam), full(), None)
        .unwrap();
    col.set_program(wide, Some(live)).unwrap();
    Setup {
        col,
        graph: GraphDescription::new(),
        binder: SceneBinder::new(Types),
        wide,
        tall,
        cam,
        screen,
        live,
    }
}

/// Attaches an output to a compositor so `plan()` schedules it.
fn state(s: &Setup, id: NodeId) -> Lifecycle {
    s.graph.node(id).unwrap().state
}

fn audio_setup() -> (Setup, SourceId) {
    let mut s = setup();
    s.binder = SceneBinder::new(Types).with_audio(AUDIO);
    let (mic, _) = s
        .col
        .add_source("Mic", ty("org.rbs.source.mic"), Settings::new())
        .unwrap();
    s.col
        .add_item(s.live, ItemContent::Source(mic), full(), None)
        .unwrap();
    (s, mic)
}

fn links_into(s: &Setup, node: NodeId) -> Vec<NodeId> {
    s.graph
        .links()
        .iter()
        .filter(|l| l.to.node == node)
        .map(|l| l.from.node)
        .collect()
}

fn item_of(s: &Setup, scene: SceneId, source: SourceId) -> rbs_scene::model::ItemId {
    s.col
        .scene(scene)
        .unwrap()
        .items
        .iter()
        .find(|i| i.content == ItemContent::Source(source))
        .unwrap()
        .id
}

fn hold(canvas: CanvasId, scene: SceneId, sound: bool) -> BTreeMap<CanvasId, HoldScene> {
    BTreeMap::from([(canvas, HoldScene::new(scene, sound))])
}

#[test]
fn a_hold_scene_binds_its_own_compositor_and_plays_its_media() {
    let mut s = setup();
    let (media, _) = s
        .col
        .add_source("Loop", ty("org.rbs.source.media"), Settings::new())
        .unwrap();
    let (brb, _) = s
        .col
        .add_scene("Be right back", SceneScope::Shared)
        .unwrap();
    s.col
        .add_item(brb, ItemContent::Source(media), full(), None)
        .unwrap();
    let (none, quiet) = (BTreeSet::new(), BTreeSet::new());
    s.binder.sync(&s.col, &mut s.graph).unwrap();
    let media_node = s.binder.source_node(media).unwrap();
    assert_eq!(state(&s, media_node), Lifecycle::Standby);
    assert!(s.binder.compositor(s.wide, Role::Hold).is_none());

    let report = s
        .binder
        .sync_held(
            &s.col,
            &mut s.graph,
            &none,
            &quiet,
            &hold(s.wide, brb, false),
        )
        .unwrap();
    assert!(report.problems.is_empty(), "{:?}", report.problems);
    let comp = s.binder.compositor(s.wide, Role::Hold).unwrap();
    assert_ne!(Some(comp), s.binder.compositor(s.wide, Role::Program));
    assert_eq!(links_into(&s, comp), [media_node]);
    assert!(report.compositors.contains_key(&(s.wide, Role::Hold)));
    assert!(!report.compositors.contains_key(&(s.tall, Role::Hold)));
    assert_eq!(state(&s, media_node), Lifecycle::Active);
    // Not on the program compositor.
    let program = s.binder.compositor(s.wide, Role::Program).unwrap();
    assert!(!links_into(&s, program).contains(&media_node));

    // Released: the compositor goes and the film rests again.
    s.binder.sync(&s.col, &mut s.graph).unwrap();
    assert!(s.binder.compositor(s.wide, Role::Hold).is_none());
    assert!(s.graph.node(comp).is_none());
    assert_eq!(state(&s, media_node), Lifecycle::Standby);
}

#[test]
fn a_hold_scene_with_sound_gets_its_own_mixer() {
    let (mut s, mic) = audio_setup();
    let (film, _) = s
        .col
        .add_source("Film", ty("org.rbs.source.media"), Settings::new())
        .unwrap();
    let (brb, _) = s
        .col
        .add_scene("Be right back", SceneScope::Shared)
        .unwrap();
    s.col
        .add_item(brb, ItemContent::Source(film), full(), None)
        .unwrap();
    let (none, quiet) = (BTreeSet::new(), BTreeSet::new());
    // Without its sound: no hold mixer.
    let report = s
        .binder
        .sync_held(
            &s.col,
            &mut s.graph,
            &none,
            &quiet,
            &hold(s.wide, brb, false),
        )
        .unwrap();
    assert!(s.binder.hold_mixer(s.wide).is_none());
    assert!(report.hold_mixers.is_empty());

    let report = s
        .binder
        .sync_held(
            &s.col,
            &mut s.graph,
            &none,
            &quiet,
            &hold(s.wide, brb, true),
        )
        .unwrap();
    assert!(report.problems.is_empty(), "{:?}", report.problems);
    let held = s.binder.hold_mixer(s.wide).unwrap();
    let program = s.binder.mixer(s.wide).unwrap();
    assert_ne!(held, program);
    let film_node = s.binder.sound_node(film).unwrap();
    let mic_node = s.binder.source_node(mic).unwrap();
    assert_eq!(links_into(&s, held), [film_node]);
    assert_eq!(links_into(&s, program), [mic_node]);
    assert_eq!(s.graph.node(held).unwrap().partition, AUDIO);
    assert_eq!(state(&s, held), Lifecycle::Active);
    let bound = report.hold_mixers[&s.wide].clone();
    assert!(bound.created);
    assert_eq!(bound.node, held);
    assert_eq!(bound.inputs.len(), 1);
    assert_eq!(bound.inputs[0].source, film);
    // The hold mixer hears the film's sound node, the same one any program mixer
    // would (ADR-0106 decision 2).
    assert_eq!(bound.inputs[0].producer, film_node);
    assert_eq!(report.mixers[&s.wide].inputs[0].producer, mic_node);

    // A second sync keeps the same mixer.
    let again = s
        .binder
        .sync_held(
            &s.col,
            &mut s.graph,
            &none,
            &quiet,
            &hold(s.wide, brb, true),
        )
        .unwrap();
    assert!(!again.hold_mixers[&s.wide].created);
    assert_eq!(again.picture_sound, report.picture_sound);

    // Released: the hold mixer is retired, the program mixer stays.
    let report = s.binder.sync(&s.col, &mut s.graph).unwrap();
    assert_eq!(report.retired_mixers, [held]);
    assert!(s.graph.node(held).is_none());
    assert!(s.binder.hold_mixer(s.wide).is_none());
    assert_eq!(s.binder.mixer(s.wide), Some(program));
    // The film is not shown any more: its sound node rests, unlinked.
    assert_eq!(state(&s, film_node), Lifecycle::Standby);
    assert!(!s.graph.links().iter().any(|l| l.from.node == film_node));
}

#[test]
fn a_hold_scene_that_is_gone_binds_nothing() {
    let mut s = setup();
    let (brb, _) = s
        .col
        .add_scene("Be right back", SceneScope::Shared)
        .unwrap();
    s.col.remove_scene(brb, &[]).unwrap();
    let (none, quiet) = (BTreeSet::new(), BTreeSet::new());
    let before = s
        .binder
        .sync(&s.col, &mut s.graph)
        .unwrap()
        .compositors
        .len();
    let report = s
        .binder
        .sync_held(
            &s.col,
            &mut s.graph,
            &none,
            &quiet,
            &hold(s.wide, brb, true),
        )
        .unwrap();
    assert!(s.binder.compositor(s.wide, Role::Hold).is_none());
    assert!(report.hold_mixers.is_empty());
    assert_eq!(report.compositors.len(), before);
}

#[test]
fn a_transition_binds_the_incoming_picture_and_keeps_the_outgoing_scene() {
    use rbs_scene::binder::OutgoingScene;
    let (mut s, mic) = audio_setup();
    let (film, _) = s
        .col
        .add_source("Film", ty("org.rbs.source.media"), Settings::new())
        .unwrap();
    s.col
        .add_item(s.live, ItemContent::Source(film), full(), None)
        .unwrap();
    s.binder.sync(&s.col, &mut s.graph).unwrap();
    let film_node = s.binder.source_node(film).unwrap();
    let mic_node = s.binder.source_node(mic).unwrap();
    let comp = s.binder.compositor(s.wide, Role::Program).unwrap();
    let mixer = s.binder.mixer(s.wide).unwrap();

    // The program goes to a scene with only the screen, the camera coming along.
    let (next, _) = s.col.add_scene("Next", SceneScope::Shared).unwrap();
    s.col
        .add_item(next, ItemContent::Source(s.screen), full(), None)
        .unwrap();
    s.col.set_program(s.wide, Some(next)).unwrap();
    let outgoing = BTreeMap::from([(
        s.wide,
        OutgoingScene::new(
            BTreeSet::from([s.screen, s.cam, film]),
            BTreeSet::from([mic]),
        ),
    )]);
    let none = BTreeSet::new();
    let report = s
        .binder
        .sync_transition(
            &s.col,
            &mut s.graph,
            &BTreeSet::new(),
            &none,
            &BTreeMap::new(),
            &outgoing,
        )
        .unwrap();
    let incoming = s.binder.compositor(s.wide, Role::Incoming).unwrap();
    let bound = &report.compositors[&(s.wide, Role::Incoming)];
    assert!(bound.created);
    // The incoming compositor draws the new program scene...
    let screen_node = s.binder.source_node(s.screen).unwrap();
    assert_eq!(links_into(&s, incoming), [screen_node]);
    assert_eq!(bound.layers.len(), 1);
    // ...and is a producer of the program compositor, which keeps the outgoing
    // picture's sources linked; the film keeps playing and the mic is still heard.
    let into_program = links_into(&s, comp);
    assert!(into_program.contains(&incoming));
    assert!(into_program.contains(&film_node));
    assert_eq!(state(&s, film_node), Lifecycle::Active);
    assert!(links_into(&s, mixer).contains(&mic_node));
    // The same call again changes nothing.
    let again = s
        .binder
        .sync_transition(
            &s.col,
            &mut s.graph,
            &BTreeSet::new(),
            &none,
            &BTreeMap::new(),
            &outgoing,
        )
        .unwrap();
    assert!(!again.compositors[&(s.wide, Role::Incoming)].created);
    assert_eq!(s.binder.compositor(s.wide, Role::Incoming), Some(incoming));

    // The end: without the outgoing entry the incoming compositor goes, the film
    // sleeps, and the mic is no longer heard.
    let end = s.binder.sync(&s.col, &mut s.graph).unwrap();
    assert!(end.retired_compositors.contains(&incoming));
    assert_eq!(s.binder.compositor(s.wide, Role::Incoming), None);
    assert!(!links_into(&s, comp).contains(&film_node));
    assert_eq!(state(&s, film_node), Lifecycle::Standby);
    assert!(!links_into(&s, mixer).contains(&mic_node));
}

#[test]
fn a_manual_transition_draws_and_hears_the_preview_scene_while_the_program_stays() {
    use rbs_scene::binder::OutgoingScene;
    let (mut s, mic) = audio_setup();
    s.binder.sync(&s.col, &mut s.graph).unwrap();
    let comp = s.binder.compositor(s.wide, Role::Program).unwrap();
    let mixer = s.binder.mixer(s.wide).unwrap();
    let mic_node = s.binder.source_node(mic).unwrap();

    // A preview scene with the screen and a second microphone of its own.
    let (next, _) = s.col.add_scene("Next", SceneScope::Shared).unwrap();
    s.col
        .add_item(next, ItemContent::Source(s.screen), full(), None)
        .unwrap();
    let (guest, _) = s
        .col
        .add_source("Guest", ty("org.rbs.source.mic"), Settings::new())
        .unwrap();
    s.col
        .add_item(next, ItemContent::Source(guest), full(), None)
        .unwrap();
    s.col.set_preview(s.wide, Some(next)).unwrap();
    let program = s.col.canvas(s.wide).unwrap().program;
    let none = BTreeSet::new();
    let outgoing = BTreeMap::from([(s.wide, OutgoingScene::towards(next))]);
    let report = s
        .binder
        .sync_transition(
            &s.col,
            &mut s.graph,
            &BTreeSet::new(),
            &none,
            &BTreeMap::new(),
            &outgoing,
        )
        .unwrap();
    // The program stays; the incoming compositor draws the preview scene and is a
    // producer of the program compositor.
    assert_eq!(s.col.canvas(s.wide).unwrap().program, program);
    let incoming = s.binder.compositor(s.wide, Role::Incoming).unwrap();
    let screen_node = s.binder.source_node(s.screen).unwrap();
    assert_eq!(links_into(&s, incoming), [screen_node]);
    assert!(report.compositors[&(s.wide, Role::Incoming)].created);
    assert!(links_into(&s, comp).contains(&incoming));
    // The program mixer hears both scenes.
    let guest_node = s.binder.source_node(guest).unwrap();
    let heard = links_into(&s, mixer);
    assert!(heard.contains(&mic_node));
    assert!(heard.contains(&guest_node));

    // At the end the preview goes on air and the same entry keeps the incoming node,
    // now drawing the program scene, with the outgoing sources.
    s.col.set_program(s.wide, Some(next)).unwrap();
    let ended = BTreeMap::from([(
        s.wide,
        OutgoingScene::towards(next).with_program(BTreeSet::new(), BTreeSet::from([mic])),
    )]);
    let report = s
        .binder
        .sync_transition(
            &s.col,
            &mut s.graph,
            &BTreeSet::new(),
            &none,
            &BTreeMap::new(),
            &ended,
        )
        .unwrap();
    assert_eq!(s.binder.compositor(s.wide, Role::Incoming), Some(incoming));
    assert!(!report.compositors[&(s.wide, Role::Incoming)].created);
    assert!(links_into(&s, mixer).contains(&mic_node));
    // The settle drops it and the old microphone.
    s.binder.sync(&s.col, &mut s.graph).unwrap();
    assert_eq!(s.binder.compositor(s.wide, Role::Incoming), None);
    assert!(!links_into(&s, mixer).contains(&mic_node));
}

#[test]
fn a_move_keeps_the_outgoing_scene_without_an_incoming_compositor() {
    use rbs_scene::binder::OutgoingScene;
    let (mut s, mic) = audio_setup();
    let (film, _) = s
        .col
        .add_source("Film", ty("org.rbs.source.media"), Settings::new())
        .unwrap();
    s.col
        .add_item(s.live, ItemContent::Source(film), full(), None)
        .unwrap();
    s.binder.sync(&s.col, &mut s.graph).unwrap();
    let film_node = s.binder.source_node(film).unwrap();
    let comp = s.binder.compositor(s.wide, Role::Program).unwrap();
    let (next, _) = s.col.add_scene("Next", SceneScope::Shared).unwrap();
    s.col
        .add_item(next, ItemContent::Source(s.screen), full(), None)
        .unwrap();
    s.col.set_program(s.wide, Some(next)).unwrap();
    let outgoing = BTreeMap::from([(
        s.wide,
        OutgoingScene::without_incoming(BTreeSet::from([film]), BTreeSet::from([mic])),
    )]);
    let none = BTreeSet::new();
    let report = s
        .binder
        .sync_transition(
            &s.col,
            &mut s.graph,
            &BTreeSet::new(),
            &none,
            &BTreeMap::new(),
            &outgoing,
        )
        .unwrap();
    // No incoming compositor; the program compositor draws the new scene and keeps
    // the leaving film linked and playing so it can fade out.
    assert!(!report.compositors.contains_key(&(s.wide, Role::Incoming)));
    assert_eq!(s.binder.compositor(s.wide, Role::Incoming), None);
    let screen_node = s.binder.source_node(s.screen).unwrap();
    let into_program = links_into(&s, comp);
    assert!(into_program.contains(&screen_node));
    assert!(into_program.contains(&film_node));
    assert_eq!(state(&s, film_node), Lifecycle::Active);
    // The end: the film sleeps.
    s.binder.sync(&s.col, &mut s.graph).unwrap();
    assert!(!links_into(&s, comp).contains(&film_node));
    assert_eq!(state(&s, film_node), Lifecycle::Standby);
}

#[test]
fn a_transition_on_a_canvas_without_a_program_binds_nothing() {
    use rbs_scene::binder::OutgoingScene;
    let mut s = setup();
    let outgoing = BTreeMap::from([(s.tall, OutgoingScene::default())]);
    let none = BTreeSet::new();
    let report = s
        .binder
        .sync_transition(
            &s.col,
            &mut s.graph,
            &BTreeSet::new(),
            &none,
            &BTreeMap::new(),
            &outgoing,
        )
        .unwrap();
    assert!(!report.compositors.contains_key(&(s.tall, Role::Incoming)));
}

#[test]
fn the_on_air_set_holds_temporal_sources_a_program_scene_draws() {
    let (mut s, mic) = audio_setup();
    let (film, _) = s
        .col
        .add_source("Film", ty("org.rbs.source.media"), Settings::new())
        .unwrap();
    let (next, _) = s.col.add_scene("Next", SceneScope::Shared).unwrap();
    s.col
        .add_item(next, ItemContent::Source(film), full(), None)
        .unwrap();
    // Only the preview scene draws the film: Active, not on air (cued).
    s.col.set_preview(s.wide, Some(next)).unwrap();
    let report = s.binder.sync(&s.col, &mut s.graph).unwrap();
    let picture = s.binder.source_node(film).unwrap();
    assert_eq!(state(&s, picture), Lifecycle::Active);
    assert!(report.on_air_sources.is_empty());
    // The take: program draws it.
    s.col.set_program(s.wide, Some(next)).unwrap();
    s.col.set_preview(s.wide, Some(s.live)).unwrap();
    let report = s.binder.sync(&s.col, &mut s.graph).unwrap();
    assert_eq!(report.on_air_sources, BTreeSet::from([film]));
    // A capture source is never in the set.
    assert!(!report.on_air_sources.contains(&mic));
    // Hidden in program and drawn by no other scene: Standby, not on air.
    let item = item_of(&s, next, film);
    s.col.set_item_visible(item, false).unwrap();
    let report = s.binder.sync(&s.col, &mut s.graph).unwrap();
    assert_eq!(state(&s, picture), Lifecycle::Standby);
    assert!(report.on_air_sources.is_empty());
}
