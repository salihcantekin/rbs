//! `edit.apply` against a running studio (protocol 1.164, ADR-0052 decision 7): a list
//! of scene edits is one undo step, references reach earlier answers, and a refused
//! operation leaves the collection and the history as they were. Also `item.set_box`
//! with `scene`.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use serde_json::{Value, json};

use crate::filters::{Client, kind, ok, start, start_full};

fn scene_names(c: &mut Client) -> Vec<String> {
    ok(&c.call("scene.list", json!({})))["data"]["scenes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["name"].as_str().unwrap().to_owned())
        .collect()
}

fn rows(c: &mut Client, scene: &Value) -> Vec<Value> {
    ok(&c.call("scene.sources", json!({"scene": scene})))["sources"]
        .as_array()
        .unwrap()
        .clone()
}

/// The list `scene_build` sends: a new scene, a text source in it, its box there.
fn build(size: [f64; 2]) -> Value {
    json!({
        "label": "Interview",
        "operations": [
            {"method": "scene.add", "params": {"name": "Interview"}},
            {"method": "source.add", "params": {
                "kind": "text", "text": "Hello", "name": "Title",
                "scene": {"$from": 0, "field": "scene"},
            }},
            {"method": "item.set_box", "params": {
                "source": {"$from": 1, "field": "source"},
                "scene": {"$from": 0, "field": "scene"},
                "position": [40.0, 30.0], "size": size,
            }},
        ],
    })
}

#[test]
fn a_list_of_edits_is_one_undo_step_named_by_its_label() {
    let Some((_host, _updates, _api, mut c)) = start() else {
        return;
    };
    let before = scene_names(&mut c);
    let answer = c.call("edit.apply", build([320.0, 90.0]));
    let results = ok(&answer)["results"].as_array().unwrap().clone();
    assert_eq!(results.len(), 3, "{answer}");
    let scene = results[0]["scene"].clone();
    let source = results[1]["source"].clone();
    assert!(scene.is_u64() && source.is_u64(), "{answer}");
    // The source is in the new scene, not on air, with the box asked for.
    let placed = rows(&mut c, &scene);
    let row = placed.iter().find(|r| r["id"] == source).unwrap();
    assert_eq!(row["name"], "Title");
    assert_eq!(row["layout"]["position"], json!([40.0, 30.0]), "{row}");
    assert_eq!(row["layout"]["size"], json!([320.0, 90.0]), "{row}");
    assert!(scene_names(&mut c).contains(&"Interview".to_owned()));

    // One undo takes the scene and its source away; one redo brings both back.
    ok(&c.call("edit.undo", json!({})));
    assert_eq!(scene_names(&mut c), before);
    let all = ok(&c.call("scene.list", json!({})))["data"]["sources"].clone();
    assert!(
        !all.as_array().unwrap().iter().any(|s| s["id"] == source),
        "{all}"
    );
    ok(&c.call("edit.redo", json!({})));
    assert!(scene_names(&mut c).contains(&"Interview".to_owned()));
    assert_eq!(rows(&mut c, &scene).len(), 1);
}

#[test]
fn a_refused_operation_changes_nothing_and_names_itself() {
    let Some((_host, _updates, _api, mut c)) = start() else {
        return;
    };
    // A step of the user's before the call: it must still be the next undo after.
    let added = c.call("scene.add", json!({"name": "Mine"}));
    let mine = ok(&added)["scene"].clone();
    let before = scene_names(&mut c);

    // The third operation is refused (a box of size zero): the first two are undone.
    let answer = c.call("edit.apply", build([0.0, 90.0]));
    assert_eq!(kind(&answer), "invalid_params", "{answer}");
    assert_eq!(answer["error"]["data"]["operation"], 2, "{answer}");
    assert_eq!(scene_names(&mut c), before);

    // A method that is not a scene edit is refused before anything runs.
    let answer = c.call(
        "edit.apply",
        json!({"label": "x", "operations": [
            {"method": "scene.add", "params": {"name": "Never"}},
            {"method": "record.start", "params": {}},
        ]}),
    );
    assert_eq!(kind(&answer), "invalid_params", "{answer}");
    assert_eq!(answer["error"]["data"]["operation"], 1, "{answer}");
    assert_eq!(scene_names(&mut c), before);

    // A reference to a later operation is refused too.
    let answer = c.call(
        "edit.apply",
        json!({"label": "x", "operations": [
            {"method": "scene.rename", "params": {
                "scene": {"$from": 1, "field": "scene"}, "name": "Never"}},
            {"method": "scene.add", "params": {}},
        ]}),
    );
    assert_eq!(kind(&answer), "invalid_params", "{answer}");
    assert_eq!(answer["error"]["data"]["operation"], 0, "{answer}");

    // The user's own step is still next: undoing it removes "Mine".
    ok(&c.call("edit.undo", json!({})));
    let list = ok(&c.call("scene.list", json!({})))["data"]["scenes"].clone();
    assert!(
        !list.as_array().unwrap().iter().any(|s| s["id"] == mine),
        "{list}"
    );
}

#[test]
fn a_box_is_placed_in_the_scene_named_not_the_one_on_air() {
    let Some((_host, _updates, _api, mut c)) = start() else {
        return;
    };
    let added = c.call("scene.add", json!({"name": "Side"}));
    let side = ok(&added)["scene"].clone();
    let added = c.call(
        "source.add",
        json!({"kind": "text", "text": "Hi", "scene": side}),
    );
    let source = ok(&added)["source"].clone();
    // Without `scene` the edited (program) scene is used, which has no item of it.
    let answer = c.call(
        "item.set_box",
        json!({"source": source, "position": [1.0, 2.0], "size": [50.0, 60.0]}),
    );
    assert_eq!(kind(&answer), "not_found", "{answer}");
    let answer = c.call(
        "item.set_box",
        json!({"source": source, "scene": side, "position": [1.0, 2.0], "size": [50.0, 60.0]}),
    );
    ok(&answer);
    let row = rows(&mut c, &side)
        .into_iter()
        .find(|r| r["id"] == source)
        .unwrap();
    assert_eq!(row["layout"]["size"], json!([50.0, 60.0]), "{row}");
    let answer = c.call(
        "item.set_box",
        json!({"source": source, "scene": 999_999, "position": [1.0, 2.0], "size": [5.0, 6.0]}),
    );
    assert_eq!(kind(&answer), "not_found", "{answer}");
    // A scene without an item of the source is `not_found`, never a global item.
    let program = ok(&c.call("scene.list", json!({})))["data"]["program"].clone();
    let answer = c.call(
        "item.set_box",
        json!({"source": source, "scene": program, "position": [1.0, 2.0], "size": [5.0, 6.0]}),
    );
    assert_eq!(kind(&answer), "not_found", "{answer}");
}

/// A studio whose client is an agent token without "Allow actions that cannot be
/// undone".
fn start_agent() -> Option<(impl Sized, Client)> {
    let token = rbs_api::token::Token::from_bytes(&[9; 32]);
    let mut store = rbs_api::TokenStore::new();
    store.insert(rbs_api::token::TokenEntry {
        kind: rbs_api::TokenKind::User,
        irreversible: false,
        name: "agent".into(),
        scopes: rbs_api::ScopeSet::PANEL,
        hash: token.hash(),
    });
    let (host, updates, api, mut c) = start_full(None, store, |_| None, None)?;
    ok(&c.call("session.authenticate", json!({"token": token.expose()})));
    Some(((host, updates, api), c))
}

#[test]
fn an_operation_gets_the_network_check_a_single_call_gets() {
    let Some((_studio, mut c)) = start_agent() else {
        return;
    };
    let before = scene_names(&mut c);
    for add in [
        json!({"kind": "browser", "url": "https://example.com/"}),
        json!({"kind": "image", "path": "\\\\nas\\share\\a.png"}),
        json!({"type_id": "com.example.plugin.source"}),
    ] {
        let mut params = add.clone();
        params["scene"] = json!({"$from": 0, "field": "scene"});
        let answer = c.call(
            "edit.apply",
            json!({"label": "x", "operations": [
                {"method": "scene.add", "params": {"name": "Net"}},
                {"method": "source.add", "params": params},
            ]}),
        );
        assert_eq!(kind(&answer), "not_permitted", "{add}: {answer}");
        assert_eq!(answer["error"]["data"]["reason"], "network", "{answer}");
        assert_eq!(answer["error"]["data"]["operation"], 1, "{answer}");
        assert_eq!(scene_names(&mut c), before, "{add}");
    }
    // A local text source is fine for the same token.
    ok(&c.call("edit.apply", build([320.0, 90.0])));
}

#[test]
fn after_a_refused_list_the_next_edit_is_listed_and_saved() {
    let Some((_host, _updates, _api, mut c)) = start() else {
        return;
    };
    let answer = c.call("edit.apply", build([0.0, 90.0]));
    assert_eq!(kind(&answer), "invalid_params", "{answer}");
    ok(&c.call("scene.add", json!({"name": "Other"})));
    let names = scene_names(&mut c);
    assert!(names.contains(&"Other".to_owned()), "{names:?}");
    assert!(!names.contains(&"Interview".to_owned()), "{names:?}");
}

/// A list cannot make a text show pressed keys either (ADR-0266 decision 6): its
/// `source.set_settings` is refused as the single call is, and nothing it did stays.
#[test]
fn a_list_cannot_make_a_keys_text() {
    let Some((_host, _updates, _api, mut c)) = start() else {
        return;
    };
    let before = scene_names(&mut c);
    let answer = c.call(
        "edit.apply",
        json!({"label": "Keys", "operations": [
            {"method": "scene.add", "params": {"name": "Keys"}},
            {"method": "source.add", "params": {
                "kind": "text", "text": "Hello", "name": "Keys",
                "scene": {"$from": 0, "field": "scene"},
            }},
            {"method": "source.set_settings", "params": {
                "source": {"$from": 1, "field": "source"},
                "settings": {"kind": "keys"},
            }},
        ]}),
    );
    assert_eq!(kind(&answer), "forbidden", "{answer}");
    assert_eq!(answer["error"]["data"]["operation"], 2, "{answer}");
    assert_eq!(scene_names(&mut c), before);
}
