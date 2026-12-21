//! Browser panel definitions through the control API (protocol 1.174, ADR-0278):
//! `browser_panel.add/edit/remove/forget_sign_in/list/view` against a running studio
//! with no config folder (definitions kept in memory). The address is never answered;
//! only its host is. No page runs yet, so `reload` and `input` answer
//! `browser_not_running`. Needs a GPU adapter (software is fine); skipped without one.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use serde_json::{Value, json};

use crate::filters::{Client, kind, ok, start};

fn add(c: &mut Client, name: &str, url: &str) -> Value {
    c.call("browser_panel.add", json!({"name": name, "url": url}))
}

#[test]
fn browser_panels_are_added_listed_by_host_and_never_answer_their_address() {
    let Some((_host, _updates, _api, mut c)) = start() else {
        return;
    };
    let added = add(&mut c, "Chat", "https://www.example.com/chat?token=secret");
    let id = ok(&added)["id"].as_str().unwrap().to_owned();
    assert_eq!(id.len(), 12, "{added}");

    let list = c.call("browser_panel.list", json!({}));
    let text = list.to_string();
    assert!(
        !text.contains("secret"),
        "the address is never answered: {text}"
    );
    let list = ok(&list);
    assert_eq!(list["max"], 8);
    assert_eq!(list["running_max"], 1);
    assert_eq!(list["panels"][0]["id"], id.as_str());
    assert_eq!(list["panels"][0]["name"], "Chat");
    assert_eq!(list["panels"][0]["host"], "www.example.com");
    assert_eq!(list["panels"][0]["keep_signed_in"], true);
    assert_eq!(list["panels"][0]["state"], "stopped");
    assert_eq!(list["fields"].as_array().unwrap().len(), 3);

    let edited = c.call(
        "browser_panel.edit",
        json!({"id": id, "name": "Live chat", "keep_signed_in": false}),
    );
    ok(&edited);
    let list = c.call("browser_panel.list", json!({}));
    assert_eq!(ok(&list)["panels"][0]["name"], "Live chat");
    assert_eq!(ok(&list)["panels"][0]["keep_signed_in"], false);

    // Nothing kept: there is no sign-in to forget.
    let forget = c.call("browser_panel.forget_sign_in", json!({"id": id}));
    assert_eq!(kind(&forget), "invalid_params", "{forget}");

    ok(&c.call("browser_panel.remove", json!({"id": id})));
    let list = c.call("browser_panel.list", json!({}));
    assert!(ok(&list)["panels"].as_array().unwrap().is_empty());
}

#[test]
fn bad_names_addresses_and_a_ninth_panel_are_refused() {
    let Some((_host, _updates, _api, mut c)) = start() else {
        return;
    };
    for (name, url) in [
        ("", "https://example.com"),
        (&"x".repeat(65) as &str, "https://example.com"),
        ("Chat", "file:///etc/passwd"),
        ("Chat", "javascript:alert(1)"),
        ("Chat", "https://"),
        ("Chat", "https://exa mple.com"),
    ] {
        let r = add(&mut c, name, url);
        assert_eq!(kind(&r), "invalid_params", "{name:?} {url:?}: {r}");
        assert!(!r.to_string().contains("passwd"), "{r}");
    }
    let long = format!("https://example.com/{}", "a".repeat(2048));
    assert_eq!(kind(&add(&mut c, "Chat", &long)), "invalid_params");

    for n in 0..8 {
        ok(&add(&mut c, &format!("Chat {n}"), "http://localhost:8080/"));
    }
    let ninth = add(&mut c, "Chat 9", "https://example.com");
    assert_eq!(kind(&ninth), "conflict", "{ninth}");
}

#[test]
fn unknown_ids_are_not_found_and_a_stopped_panel_takes_no_input() {
    let Some((_host, _updates, _api, mut c)) = start() else {
        return;
    };
    for method in [
        "browser_panel.remove",
        "browser_panel.forget_sign_in",
        "browser_panel.reload",
    ] {
        let r = c.call(method, json!({"id": "nosuchpanel1"}));
        assert_eq!(kind(&r), "not_found", "{method}: {r}");
    }
    let r = c.call(
        "browser_panel.edit",
        json!({"id": "nosuchpanel1", "name": "x"}),
    );
    assert_eq!(kind(&r), "not_found", "{r}");

    let id = ok(&add(&mut c, "Chat", "https://example.com"))["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let reload = c.call("browser_panel.reload", json!({"id": id}));
    assert_eq!(kind(&reload), "conflict", "{reload}");
    assert_eq!(reload["error"]["data"]["reason"], "browser_not_running");
    let input = c.call(
        "browser_panel.input",
        json!({"id": id, "events": [{"type": "move", "x": 1, "y": 2}]}),
    );
    assert_eq!(
        input["error"]["data"]["reason"], "browser_not_running",
        "{input}"
    );
    let empty = c.call("browser_panel.input", json!({"id": id, "events": []}));
    assert_eq!(kind(&empty), "invalid_params", "{empty}");

    ok(&c.call(
        "browser_panel.view",
        json!({"id": id, "open": true, "shown": true, "width": 400, "height": 600, "scale": 2.0}),
    ));
    let list = c.call("browser_panel.list", json!({}));
    assert_eq!(ok(&list)["panels"][0]["state"], "engine_missing");
    // The test tree has no helper: the first panel's page holds the one slot while
    // it waits for the engine, so a second open panel waits for the slot.
    let other = ok(&add(&mut c, "Chat 2", "https://example.org"))["id"]
        .as_str()
        .unwrap()
        .to_owned();
    ok(&c.call("browser_panel.view", json!({"id": other, "open": true})));
    let list = c.call("browser_panel.list", json!({}));
    assert_eq!(ok(&list)["panels"][1]["state"], "no_slot", "{list}");
    for bad in [
        json!({"id": id, "open": true, "width": 0}),
        json!({"id": id, "open": true, "height": 5000}),
        json!({"id": id, "open": true, "scale": 0.0}),
    ] {
        let r = c.call("browser_panel.view", bad.clone());
        assert_eq!(kind(&r), "invalid_params", "{bad}: {r}");
    }
    ok(&c.call("browser_panel.view", json!({"id": id, "open": false})));
    let list = c.call("browser_panel.list", json!({}));
    assert_eq!(ok(&list)["panels"][0]["state"], "stopped");
    // Closing the first panel hands the slot to the one that waited.
    assert_eq!(ok(&list)["panels"][1]["state"], "engine_missing", "{list}");
}
