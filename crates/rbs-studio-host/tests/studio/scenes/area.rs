//! `area.get` and `area.set` (protocol 1.126, ADR-0204): one read and one write over
//! the source region and the item crop, through the same host functions as
//! `source.set_region`, `item.set_crop` and `item.set_shown_region`.

use super::*;

fn item_of(c: &mut Client, source: u64) -> u64 {
    sources(c)
        .iter()
        .find(|s| s["id"] == source)
        .and_then(|s| s["item"].as_u64())
        .unwrap()
}

fn region(c: &mut Client, source: u64) -> Value {
    ok(&c.call("source.get_region", json!({"source": source})))["region"].clone()
}

#[test]
fn area_get_reads_the_stored_values_and_set_writes_the_region_as_set_region_does() {
    let Some((host, _updates, _api, mut c)) = start() else {
        return;
    };
    let screen = add(&mut c, "screen", "Screen");
    let item = item_of(&mut c, screen);

    let got = c.call("area.get", json!({"item": item}));
    let info = ok(&got);
    assert_eq!(info["region"], Value::Null, "{info}");
    assert_eq!(info["crop"], json!([0, 0, 0, 0]));
    // No picture has been seen without a running source: the size and the part are null.
    assert_eq!(info["picture_size"], Value::Null);
    assert_eq!(info["visible"], Value::Null);

    // The source scope is `source.set_region` with the item named, one undo step.
    ok(&c.call(
        "area.set",
        json!({"item": item, "scope": "source", "insets": [10, 20, 30, 40]}),
    ));
    assert_eq!(region(&mut c, screen), json!([10, 20, 30, 40]));
    assert_eq!(
        ok(&c.call("area.get", json!({"item": item})))["region"],
        json!([10, 20, 30, 40])
    );
    ok(&c.call("edit.undo", json!({})));
    assert_eq!(region(&mut c, screen), Value::Null);

    // `null` clears.
    ok(&c.call(
        "area.set",
        json!({"item": item, "scope": "source", "insets": [1, 2, 3, 4]}),
    ));
    ok(&c.call(
        "area.set",
        json!({"item": item, "scope": "source", "insets": null}),
    ));
    assert_eq!(region(&mut c, screen), Value::Null);
    drop(host);
}

#[test]
fn area_set_checks_its_parameters_before_it_writes() {
    let Some((host, _updates, _api, mut c)) = start() else {
        return;
    };
    let screen = add(&mut c, "screen", "Screen");
    let item = item_of(&mut c, screen);
    for params in [
        // Neither a scope nor parts.
        json!({"item": item}),
        // A scope without insets or a preset.
        json!({"item": item, "scope": "source"}),
        // Both insets and a preset.
        json!({"item": item, "scope": "scene", "insets": [0, 0, 0, 0], "preset": "left_half"}),
        // The scene scope's options on the source scope.
        json!({"item": item, "scope": "source", "insets": [1, 1, 1, 1], "keep_scale": false}),
        json!({"item": item, "scope": "source", "insets": [1, 1, 1, 1], "canvas": "vertical"}),
        // A shorthand mixed with parts.
        json!({"item": item, "scope": "source", "insets": [1, 1, 1, 1],
               "source_part": {"insets": [1, 1, 1, 1]}}),
        // A preset in the scene part.
        json!({"item": item, "scene_part": {"preset": "left_half"}}),
        // A part with nothing in it.
        json!({"item": item, "source_part": {}}),
        // A zoom with insets or a preset (exactly one of the three), in the scene part,
        // and with the scene scope's options on the source scope (ADR-0242).
        json!({"item": item, "scope": "scene", "insets": [0, 0, 0, 0],
               "zoom": {"factor": 2.0, "centre": [0.5, 0.5]}}),
        json!({"item": item, "scope": "scene", "preset": "full",
               "zoom": {"factor": 2.0, "centre": [0.5, 0.5]}}),
        json!({"item": item, "scene_part": {"zoom": {"factor": 2.0, "centre": [0.5, 0.5]}}}),
        json!({"item": item, "scope": "source", "gesture": 3,
               "zoom": {"factor": 2.0, "centre": [0.5, 0.5]}}),
    ] {
        let answer = c.call("area.set", params.clone());
        assert_eq!(kind(&answer), "invalid_params", "{params} -> {answer}");
    }
    assert_eq!(region(&mut c, screen), Value::Null);
    // An unknown item.
    let gone = c.call(
        "area.set",
        json!({"item": 999, "scope": "source", "insets": [1, 1, 1, 1]}),
    );
    assert_eq!(kind(&gone), "not_found", "{gone}");
    assert_eq!(kind(&c.call("area.get", json!({"item": 999}))), "not_found");
    drop(host);
}

/// Without a picture size the crop cannot keep its scale, so the both-scopes form is
/// refused after its region part: nothing stays written and no undo step is left.
#[test]
fn a_refused_both_scopes_call_writes_nothing() {
    let Some((host, _updates, _api, mut c)) = start() else {
        return;
    };
    let screen = add(&mut c, "screen", "Screen");
    let item = item_of(&mut c, screen);
    let answer = c.call(
        "area.set",
        json!({"item": item,
               "source_part": {"insets": [5, 5, 5, 5]},
               "scene_part": {"insets": [10, 10, 10, 10]}}),
    );
    assert!(answer.get("error").is_some(), "{answer}");
    assert_eq!(region(&mut c, screen), Value::Null);
    let got = ok(&c.call("area.get", json!({"item": item}))).clone();
    assert_eq!(got["crop"], json!([0, 0, 0, 0]), "{got}");
    drop(host);
}

/// A zoom needs the picture size (ADR-0242): without a running source it is refused
/// with `failed`, nothing is written, and `area.get` has no zoom to report.
#[test]
fn a_zoom_without_a_picture_size_is_refused_and_reads_back_nothing() {
    let Some((host, _updates, _api, mut c)) = start() else {
        return;
    };
    let screen = add(&mut c, "screen", "Screen");
    let item = item_of(&mut c, screen);
    for scope in ["source", "scene"] {
        let answer = c.call(
            "area.set",
            json!({"item": item, "scope": scope, "zoom": {"factor": 2.0, "centre": [0.5, 0.5]}}),
        );
        assert_eq!(kind(&answer), "failed", "{scope}: {answer}");
    }
    assert_eq!(region(&mut c, screen), Value::Null);
    let got = c.call("area.get", json!({"item": item}));
    let info = ok(&got);
    assert!(info.get("source_zoom").is_none(), "{info}");
    assert!(info.get("scene_zoom").is_none(), "{info}");
    drop(host);
}
