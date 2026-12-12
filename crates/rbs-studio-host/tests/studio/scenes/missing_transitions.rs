//! Transition kinds nobody installed (a plugin was removed): they play as Cut, the
//! API shows their ids, edits keep or drop them as ADR-0221 decisions 10 and 11 say,
//! and undo brings a dropped id back.

use super::*;

/// `text` with `from` (found exactly once) replaced by `to`.
fn once(text: &str, from: &str, to: &str) -> String {
    assert_eq!(text.matches(from).count(), 1, "{from} in\n{text}");
    text.replacen(from, to, 1)
}

/// A collection whose collection kind, direct kind and second scene's kind are
/// `com.example.wipe`, `com.example.iris` and `com.example.zoom`, as RBS loads it.
fn collection_with_missing_kinds() -> rbs_scene::SceneCollection {
    use rbs_core::media::Size;
    use rbs_core::timing::FrameRate;
    use rbs_scene::model::{SceneScope, SceneTransition, TransitionKind};
    let mut col = rbs_scene::SceneCollection::default();
    let fps = FrameRate::new(30, 1).unwrap();
    let (main, _) = col.add_canvas("Main", Size::new(1280, 720), fps).unwrap();
    let (one, _) = col.add_scene("Intro", SceneScope::Shared).unwrap();
    col.set_program(main, Some(one)).unwrap();
    let (two, _) = col.add_scene("Game", SceneScope::Shared).unwrap();
    let mut t = col.transition();
    t.kind = TransitionKind::Fade;
    t.direct = TransitionKind::Swipe;
    col.set_transition(t).unwrap();
    col.set_scene_transition(
        two,
        Some(SceneTransition {
            kind: Some(TransitionKind::Slide),
            duration_ms: Some(400),
        }),
    )
    .unwrap();
    let text = rbs_user_data::document::render(&col, None).unwrap();
    let text = once(&text, "kind = \"fade\"", "kind = \"com.example.wipe\"");
    let text = once(&text, "direct = \"swipe\"", "direct = \"com.example.iris\"");
    let text = once(&text, "kind = \"slide\"", "kind = \"com.example.zoom\"");
    rbs_user_data::document::parse::<rbs_scene::SceneCollection>(&text)
        .unwrap()
        .document
}

#[test]
pub(super) fn a_missing_transition_kind_plays_as_cut_and_is_kept_until_a_request_names_a_kind() {
    let Some((_host, _updates, _api, mut c)) = start_with(Some(collection_with_missing_kinds()))
    else {
        return;
    };
    ok(&c.call("events.subscribe", json!({"topics": ["transition.state"]})));
    let list = scenes(&mut c);
    let t = list["transition"].clone();
    // `kind` names what plays, so an older client stays correct.
    assert_eq!(
        (&t["kind"], &t["kind_id"], &t["kind_missing"]),
        (&json!("cut"), &json!("com.example.wipe"), &json!(true)),
        "{t}"
    );
    assert_eq!(
        (
            &t["direct_kind"],
            &t["direct_kind_id"],
            &t["direct_kind_missing"]
        ),
        (&json!("cut"), &json!("com.example.iris"), &json!(true)),
        "{t}"
    );
    let two = list["scenes"][1].clone();
    assert_eq!(
        two["transition_in"],
        json!({"kind": "cut", "duration_ms": 400})
    );
    assert_eq!(two["transition_in_kind_id"], "com.example.zoom");
    assert_eq!(two["transition_in_missing"], true);
    assert!(list["scenes"][0].get("transition_in_missing").is_none());
    let two = two["id"].as_u64().unwrap();

    // The short name `cut` (what an older client sends back) and settings that leave
    // the kind alone keep the ids.
    ok(&c.call("collection.set_transition", json!({"kind": "cut"})));
    ok(&c.call(
        "collection.set_transition",
        json!({"fade": {"duration_ms": 700, "easing": "linear"}}),
    ));
    let t = scenes(&mut c)["transition"].clone();
    assert_eq!(t["kind_id"], "com.example.wipe", "{t}");
    assert_eq!(t["direct_kind_id"], "com.example.iris", "{t}");

    // Naming the Cut by id replaces the missing kind with a real Cut; undo restores it.
    ok(&c.call(
        "collection.set_transition",
        json!({"kind_id": "org.rbs.transition.cut"}),
    ));
    let t = scenes(&mut c)["transition"].clone();
    assert_eq!(t["kind_id"], "org.rbs.transition.cut", "{t}");
    assert!(t.get("kind_missing").is_none(), "{t}");
    assert_eq!(
        t["direct_kind_missing"], true,
        "the other slot keeps its id"
    );
    ok(&c.call("edit.undo", json!({})));
    assert_eq!(scenes(&mut c)["transition"]["kind_id"], "com.example.wipe");

    // Another kind by short name drops the slot's id too.
    ok(&c.call("collection.set_transition", json!({"direct_kind": "fade"})));
    let t = scenes(&mut c)["transition"].clone();
    assert_eq!(
        (&t["direct_kind"], &t["direct_kind_id"]),
        (&json!("fade"), &json!("org.rbs.transition.fade")),
        "{t}"
    );
    ok(&c.call("edit.undo", json!({})));
    assert_eq!(
        scenes(&mut c)["transition"]["direct_kind_id"],
        "com.example.iris"
    );

    // A scene's override: the same override keeps its id, `kind_id` drops it.
    let same = json!({"scene": two, "transition": {"kind": "cut", "duration_ms": 400}});
    ok(&c.call("scene.set_transition", same));
    assert_eq!(
        scenes(&mut c)["scenes"][1]["transition_in_kind_id"],
        "com.example.zoom"
    );
    ok(&c.call(
        "scene.set_transition",
        json!({"scene": two, "transition": {"duration_ms": 400},
               "kind_id": "org.rbs.transition.cut"}),
    ));
    let row = scenes(&mut c)["scenes"][1].clone();
    assert_eq!(
        row["transition_in"],
        json!({"kind": "cut", "duration_ms": 400})
    );
    assert_eq!(
        row["transition_in_kind_id"], "org.rbs.transition.cut",
        "{row}"
    );
    assert!(row.get("transition_in_missing").is_none(), "{row}");
    ok(&c.call("edit.undo", json!({})));
    assert_eq!(scenes(&mut c)["scenes"][1]["transition_in_missing"], true);

    // A client cannot create a missing kind, and the two forms must agree.
    for (method, bad) in [
        (
            "collection.set_transition",
            json!({"kind_id": "com.example.wipe"}),
        ),
        (
            "collection.set_transition",
            json!({"kind": "fade", "kind_id": "org.rbs.transition.cut"}),
        ),
        (
            "scene.set_transition",
            json!({"scene": two, "transition": null, "kind_id": "org.rbs.transition.fade"}),
        ),
        (
            "scene.switch",
            json!({"scene": two, "kind_id": "com.example.zoom"}),
        ),
    ] {
        assert_eq!(
            kind(&c.call(method, bad.clone())),
            "invalid_params",
            "{bad}"
        );
    }
    assert_eq!(scenes(&mut c)["transition"]["kind_id"], "com.example.wipe");

    // A one-off kind by id; the event names it by id too.
    ok(&c.call(
        "scene.switch",
        json!({"scene": two, "kind_id": "org.rbs.transition.cut"}),
    ));
    let e = c.event("transition.state", |d| d["state"] == "ended");
    let d = &e["params"]["data"];
    assert_eq!(
        (&d["kind"], &d["kind_id"]),
        (&json!("cut"), &json!("org.rbs.transition.cut")),
        "{e}"
    );
}
