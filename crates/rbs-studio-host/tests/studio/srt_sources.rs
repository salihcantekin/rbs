//! SRT sources over the control API (ADR-0275, spec `srt-source.md` "Settings",
//! "Secrets" and "Control API"): added by `type_id` with a pasted URL that is parsed
//! and dropped, secrets write-only, overlapping listeners refused, and the network
//! check read from the record's network keys.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use serde_json::{Value, json};

use crate::filters::{Client, connect, kind, ok, start, start_full};

const SRT: &str = "org.rbs.source.srt";

fn settings(c: &mut Client, source: u64) -> Value {
    ok(&c.call("source.get_settings", json!({"source": source})))["settings"].clone()
}

fn add(c: &mut Client, params: Value) -> Value {
    c.call("source.add", params)
}

#[test]
fn a_pasted_url_fills_the_settings_and_its_secrets_never_come_back() {
    let Some((_host, _updates, _api, mut c)) = start() else {
        return;
    };
    let added = add(
        &mut c,
        json!({"type_id": SRT, "name": "Phone",
               "url": "srt://192.0.2.7:7001?mode=caller&latency=300&passphrase=0123456789ab&streamid=cam1"}),
    );
    let source = ok(&added)["source"].as_u64().expect("a source");
    let s = settings(&mut c, source);
    assert_eq!(s["mode"], "caller", "{s}");
    assert_eq!(s["address"], "192.0.2.7", "{s}");
    assert_eq!(s["port"], 7001, "{s}");
    assert_eq!(s["has_passphrase"], true, "{s}");
    assert_eq!(s["has_stream_id"], true, "{s}");
    assert!(s.get("url").is_none(), "{s}");
    let text = s.to_string();
    assert!(
        !text.contains("0123456789ab") && !text.contains("cam1"),
        "{s}"
    );
    // `source.list` carries no secret either.
    let list = c.call("source.list", json!({})).to_string();
    assert!(!list.contains("0123456789ab") && !list.contains("cam1"));

    // A new passphrase is checked; a short one is refused.
    let short = c.call(
        "source.set_settings",
        json!({"source": source, "settings": {"passphrase": "short"}}),
    );
    assert_eq!(kind(&short), "invalid_params", "{short}");
    // Clearing removes the marker.
    ok(&c.call(
        "source.set_settings",
        json!({"source": source, "settings": {"passphrase": null}}),
    ));
    let s = settings(&mut c, source);
    assert!(s.get("has_passphrase").is_none_or(|v| v == false), "{s}");
    assert_eq!(s["has_stream_id"], true, "{s}");
}

#[test]
fn a_second_listener_on_an_overlapping_port_is_refused() {
    let Some((_host, _updates, _api, mut c)) = start() else {
        return;
    };
    ok(&add(
        &mut c,
        json!({"type_id": SRT, "url": "srt://:9000?mode=listener"}),
    ));
    let second = add(
        &mut c,
        json!({"type_id": SRT, "url": "srt://127.0.0.1:9000?mode=listener"}),
    );
    assert_eq!(kind(&second), "conflict", "{second}");
    let other = add(
        &mut c,
        json!({"type_id": SRT, "url": "srt://:9001?mode=listener"}),
    );
    let other = ok(&other)["source"].as_u64().unwrap();
    let moved = c.call(
        "source.set_settings",
        json!({"source": other, "settings": {"port": 9000}}),
    );
    assert_eq!(kind(&moved), "conflict", "{moved}");
    // A listener refuses a host name.
    let named = c.call(
        "source.set_settings",
        json!({"source": other, "settings": {"address": "studio.example.com"}}),
    );
    assert_eq!(kind(&named), "invalid_params", "{named}");
}

#[test]
fn a_token_without_the_permission_cannot_add_or_point_an_srt_source() {
    let token = rbs_api::token::Token::from_bytes(&[11; 32]);
    let mut store = rbs_api::TokenStore::new();
    store.insert(rbs_api::token::TokenEntry {
        kind: rbs_api::TokenKind::User,
        irreversible: false,
        name: "agent".into(),
        scopes: rbs_api::ScopeSet::PANEL,
        hash: token.hash(),
    });
    let Some((_host, _updates, api, mut c)) = start_full(None, store, |_| None, None) else {
        return;
    };
    // A same-user client without a token adds one.
    let source = {
        let mut local = connect(&api);
        ok(&add(&mut local, json!({"type_id": SRT})))["source"]
            .as_u64()
            .unwrap()
    };
    ok(&c.call("session.authenticate", json!({"token": token.expose()})));
    let refused = add(&mut c, json!({"type_id": SRT}));
    assert_eq!(kind(&refused), "not_permitted", "{refused}");
    assert_eq!(refused["error"]["data"]["reason"], "network", "{refused}");
    for (key, value) in [
        ("mode", json!("caller")),
        ("address", json!("192.0.2.9")),
        ("port", json!(9100)),
        ("stream_id", json!("x")),
        ("passphrase", json!("0123456789ab")),
        ("url", json!("srt://192.0.2.9:9100")),
    ] {
        let answer = c.call(
            "source.set_settings",
            json!({"source": source, "settings": {key: value}}),
        );
        assert_eq!(kind(&answer), "not_permitted", "{key}: {answer}");
        assert_eq!(answer["error"]["data"]["reason"], "network", "{answer}");
    }
    ok(&c.call(
        "source.set_settings",
        json!({"source": source, "settings": {"latency": 400}}),
    ));
}
