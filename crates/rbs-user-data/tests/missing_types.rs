//! A scene collection that names source and filter types nobody registered (a plugin
//! was removed) loads, keeps those items and their settings, and saves them back
//! unchanged (ADR-0162 decision 5, pinned in step 1).

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use rbs_core::media::Size;
use rbs_core::timing::FrameRate;
use rbs_graph::node::NodeTypeId;
use rbs_scene::SceneCollection;
use rbs_scene::model::{SettingValue, Settings};
use rbs_user_data::document;

fn settings(pairs: &[(&str, SettingValue)]) -> Settings {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), v.clone()))
        .collect()
}

#[test]
fn unknown_source_and_filter_types_load_and_save_back_unchanged() {
    let mut col = SceneCollection::new();
    col.add_canvas("Main", Size::new(1920, 1080), FrameRate::FPS_30)
        .unwrap();
    let source_settings = settings(&[
        ("mode", SettingValue::Text("glow".to_owned())),
        ("level", SettingValue::Float(0.25)),
        ("count", SettingValue::Int(3)),
        ("on", SettingValue::Bool(true)),
    ]);
    let (source, _) = col
        .add_source(
            "Plugin picture",
            NodeTypeId::new("com.example.plugin.source"),
            source_settings.clone(),
        )
        .unwrap();
    let filter_settings = settings(&[
        ("amount", SettingValue::Float(0.5)),
        ("tint", SettingValue::Text("#ff8800".to_owned())),
    ]);
    let (filter, _) = col
        .add_filter(
            source,
            NodeTypeId::new("com.example.plugin.fx"),
            filter_settings.clone(),
        )
        .unwrap();
    // A built-in filter after the missing one keeps its place.
    let (blur, _) = col
        .add_filter(
            source,
            NodeTypeId::new("org.rbs.filter.blur"),
            Settings::new(),
        )
        .unwrap();

    let text = document::render(&col, None).unwrap();
    let back = document::parse::<SceneCollection>(&text).unwrap().document;
    assert_eq!(back, col);
    let kept = back.sources().find(|s| s.id == source).unwrap();
    assert_eq!(kept.type_id.as_str(), "com.example.plugin.source");
    assert_eq!(kept.settings, source_settings);
    let ids: Vec<_> = kept.filters.iter().map(|f| f.id).collect();
    assert_eq!(ids, [filter, blur]);
    assert_eq!(kept.filters[0].type_id.as_str(), "com.example.plugin.fx");
    assert_eq!(kept.filters[0].settings, filter_settings);
    // Saved again, byte for byte the same.
    assert_eq!(document::render(&back, None).unwrap(), text);
}

/// Replaces `from` with `to` exactly once in `text`.
fn once(text: &str, from: &str, to: &str) -> String {
    assert_eq!(text.matches(from).count(), 1, "{from} in\n{text}");
    text.replacen(from, to, 1)
}

/// A collection whose transitions name kinds nobody installed (a plugin was removed)
/// loads with Cut stand-ins, keeps the ids through save and reload and through edits
/// that leave the kind alone, and drops one only when the kind changes; undo brings
/// it back (ADR-0162 decision 5, ADR-0221 decisions 9 and 10).
#[test]
fn unknown_transition_kinds_load_as_cut_and_keep_their_ids() {
    use rbs_scene::model::{SceneScope, SceneTransition, TransitionKind};
    let mut col = SceneCollection::new();
    col.add_canvas("Main", Size::new(1920, 1080), FrameRate::FPS_30)
        .unwrap();
    let (scene, _) = col.add_scene("Intro", SceneScope::Shared).unwrap();
    let mut t = col.transition();
    t.kind = TransitionKind::Fade;
    t.direct = TransitionKind::Swipe;
    col.set_transition(t).unwrap();
    col.set_scene_transition(
        scene,
        Some(SceneTransition {
            kind: Some(TransitionKind::Slide),
            duration_ms: Some(400),
        }),
    )
    .unwrap();
    let text = document::render(&col, None).unwrap();
    let text = once(&text, "kind = \"fade\"", "kind = \"com.example.wipe\"");
    let text = once(&text, "direct = \"swipe\"", "direct = \"com.example.iris\"");
    let text = once(&text, "kind = \"slide\"", "kind = \"com.example.zoom\"");

    let mut back = document::parse::<SceneCollection>(&text).unwrap().document;
    assert_eq!(back.transition().kind, TransitionKind::Cut);
    assert_eq!(back.transition().direct, TransitionKind::Cut);
    let missing = back.missing_transitions().clone();
    assert_eq!(missing.kind.as_deref(), Some("com.example.wipe"));
    assert_eq!(missing.direct.as_deref(), Some("com.example.iris"));
    let intro = back.scene(scene).unwrap();
    assert_eq!(
        intro.transition_in.and_then(|t| t.kind),
        Some(TransitionKind::Cut)
    );
    assert_eq!(intro.transition_in.and_then(|t| t.duration_ms), Some(400));
    assert_eq!(
        intro.transition_in_missing.as_deref(),
        Some("com.example.zoom")
    );

    // Saved again: the same ids under the same keys, and a stable text.
    let again = document::render(&back, None).unwrap();
    assert!(again.contains("kind = \"com.example.wipe\""), "{again}");
    assert!(again.contains("direct = \"com.example.iris\""), "{again}");
    assert!(again.contains("kind = \"com.example.zoom\""), "{again}");
    let reread = document::parse::<SceneCollection>(&again).unwrap().document;
    assert_eq!(reread, back);
    assert_eq!(document::render(&reread, None).unwrap(), again);

    // A duplicate keeps the scene's id.
    let (copy, _) = back.duplicate_scene(scene, "Intro 2").unwrap();
    assert_eq!(
        back.scene(copy).unwrap().transition_in_missing.as_deref(),
        Some("com.example.zoom")
    );

    // An edit that leaves the kind as Cut keeps the id.
    let mut t = back.transition();
    t.fade.duration_ms += 100;
    back.set_transition(t).unwrap();
    assert_eq!(back.missing_transitions(), &missing);

    // A real kind drops it, in the same undo step.
    let mut t = back.transition();
    t.kind = TransitionKind::Fade;
    let undo = back.set_transition(t).unwrap();
    assert_eq!(back.missing_transitions().kind, None);
    assert_eq!(
        back.missing_transitions().direct.as_deref(),
        Some("com.example.iris")
    );
    back.undo(undo).unwrap();
    assert_eq!(back.missing_transitions(), &missing);

    // Naming a real Cut drops the id too (`kind_id`, ADR-0221 decision 10).
    let t = back.transition();
    let undo = back
        .set_transition_with(
            t,
            rbs_scene::MissingTransitions {
                kind: None,
                ..missing.clone()
            },
        )
        .unwrap();
    assert_eq!(back.missing_transitions().kind, None);
    back.undo(undo).unwrap();

    // The scene's id: kept while Cut, dropped by another kind, back with undo, and a
    // removed scene comes back with it.
    let keep = SceneTransition {
        kind: Some(TransitionKind::Cut),
        duration_ms: None,
    };
    back.set_scene_transition(scene, Some(keep)).unwrap();
    assert!(back.scene(scene).unwrap().transition_in_missing.is_some());
    let undo = back
        .set_scene_transition(
            scene,
            Some(SceneTransition {
                kind: Some(TransitionKind::Fade),
                duration_ms: None,
            }),
        )
        .unwrap();
    assert_eq!(back.scene(scene).unwrap().transition_in_missing, None);
    back.undo(undo).unwrap();
    assert_eq!(
        back.scene(scene).unwrap().transition_in_missing.as_deref(),
        Some("com.example.zoom")
    );
    let (_, undo) = back.remove_scene(scene, &[]).unwrap();
    back.undo(undo).unwrap();
    assert_eq!(
        back.scene(scene).unwrap().transition_in_missing.as_deref(),
        Some("com.example.zoom")
    );
}
