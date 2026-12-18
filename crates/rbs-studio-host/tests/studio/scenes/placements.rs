//! Two placements of one source in one scene are edited apart (protocol 1.160,
//! ADR-0189): `item` on `item.set_box`, `look.apply`, `source.duplicate`,
//! `source.copy_attributes`, `source.reset` and `source.fit_chrome`, and `item.move`
//! moving the named item.

use super::*;

/// The items placing `source` in the program scene, in list order (top first).
fn items_of(c: &mut Client, source: u64) -> Vec<u64> {
    sources(c)
        .iter()
        .filter(|s| s["id"] == source)
        .filter_map(|s| s["item"].as_u64())
        .collect()
}

/// The row of placement `item`.
fn placement(c: &mut Client, item: u64) -> Value {
    sources(c)
        .into_iter()
        .find(|s| s["item"] == item)
        .expect("the placement's row")
}

/// A screen placed twice in the program scene: `(source, first item, second item)`,
/// the first being the one a call without `item` acts on.
fn placed_twice(c: &mut Client) -> (u64, u64, u64) {
    let screen = add(c, "screen", "Screen");
    let first = items_of(c, screen)[0];
    ok(&c.call("item.add", json!({"source": screen})));
    let second = items_of(c, screen)
        .into_iter()
        .find(|i| *i != first)
        .expect("a second placement");
    (screen, first, second)
}

#[test]
fn a_box_and_a_look_with_an_item_change_only_that_placement() {
    let Some((host, _updates, _api, mut c)) = start() else {
        return;
    };
    let (screen, first, second) = placed_twice(&mut c);
    let first_box = placement(&mut c, first)["layout"]["position"].clone();

    ok(&c.call(
        "item.set_box",
        json!({"source": screen, "item": second, "position": [12.0, 24.0], "size": [320.0, 180.0]}),
    ));
    assert_eq!(
        placement(&mut c, second)["layout"]["position"],
        json!([12.0, 24.0])
    );
    assert_eq!(
        placement(&mut c, first)["layout"]["position"],
        first_box,
        "the other placement keeps its box"
    );

    ok(&c.call(
        "look.apply",
        json!({"source": screen, "item": second, "look": "builtin:circle"}),
    ));
    let shape = |c: &mut Client, item| placement(c, item)["layout"]["style"]["shape"].clone();
    assert_eq!(shape(&mut c, second), "circle");
    assert_ne!(
        shape(&mut c, first),
        "circle",
        "the style is the placement's"
    );

    // Without `item` the first placement is edited, as before 1.160.
    ok(&c.call(
        "item.set_box",
        json!({"source": screen, "position": [40.0, 50.0], "size": [320.0, 180.0]}),
    ));
    assert_eq!(
        placement(&mut c, first)["layout"]["position"],
        json!([40.0, 50.0])
    );
    assert_eq!(
        placement(&mut c, second)["layout"]["position"],
        json!([12.0, 24.0])
    );
    drop(host);
}

#[test]
fn an_item_of_another_source_or_none_is_refused_and_changes_nothing() {
    let Some((host, _updates, _api, mut c)) = start() else {
        return;
    };
    let (screen, _first, second) = placed_twice(&mut c);
    let other = add(&mut c, "screen", "Other");
    let other_item = items_of(&mut c, other)[0];
    let before = sources(&mut c);
    for (params, method) in [
        (
            json!({"source": screen, "item": other_item, "position": [1.0, 1.0], "size": [10.0, 10.0]}),
            "item.set_box",
        ),
        (
            json!({"source": screen, "item": other_item, "look": "builtin:circle"}),
            "look.apply",
        ),
        (
            json!({"source": screen, "item": other_item}),
            "source.duplicate",
        ),
        (
            json!({"source": screen, "item": other_item}),
            "source.copy_attributes",
        ),
        (
            json!({"source": screen, "item": other_item}),
            "source.reset",
        ),
        (
            json!({"source": screen, "item": other_item}),
            "source.fit_chrome",
        ),
    ] {
        let answer = c.call(method, params);
        assert_eq!(kind(&answer), "invalid_params", "{method}: {answer}");
    }
    let unknown = c.call(
        "item.set_box",
        json!({"source": screen, "item": 9_999_999, "position": [1.0, 1.0], "size": [10.0, 10.0]}),
    );
    assert_eq!(kind(&unknown), "not_found", "{unknown}");
    let stray = c.call(
        "source.fit_chrome",
        json!({"source": screen, "item": second, "extra": 1}),
    );
    assert_eq!(kind(&stray), "invalid_params", "{stray}");
    assert_eq!(sources(&mut c), before, "a refusal changes nothing");
    drop(host);
}

#[test]
fn reset_duplicate_and_copy_read_the_named_placement() {
    let Some((host, _updates, _api, mut c)) = start() else {
        return;
    };
    let (screen, first, second) = placed_twice(&mut c);
    ok(&c.call(
        "item.set_box",
        json!({"source": screen, "item": second, "position": [12.0, 24.0], "size": [320.0, 180.0]}),
    ));
    ok(&c.call(
        "item.set_box",
        json!({"source": screen, "item": first, "position": [40.0, 50.0], "size": [320.0, 180.0]}),
    ));

    // The duplicate is placed with the named placement's box.
    let made = ok(&c.call(
        "source.duplicate",
        json!({"source": screen, "item": second}),
    ))
    .clone();
    let copy_item = made["item"].as_u64().unwrap();
    assert_eq!(
        placement(&mut c, copy_item)["layout"]["position"],
        json!([12.0, 24.0])
    );
    ok(&c.call("edit.undo", json!({})));

    // Copy attributes reads the named placement.
    let copied = ok(&c.call(
        "source.copy_attributes",
        json!({"source": screen, "item": second}),
    ))
    .clone();
    assert!(copied.is_object(), "{copied}");

    // An opacity reset of the second placement leaves the first's opacity alone.
    for item in [first, second] {
        ok(&c.call("item.set_opacity", json!({"item": item, "opacity": 0.5})));
    }
    let reset = ok(&c.call(
        "source.reset",
        json!({"source": screen, "item": second, "groups": ["opacity"]}),
    ))
    .clone();
    assert_eq!(reset["targets"][0]["item"], second, "{reset}");
    let opacity = |c: &mut Client, item| placement(c, item)["layout"]["opacity"].as_f64();
    assert_eq!(opacity(&mut c, second), Some(1.0));
    assert_eq!(opacity(&mut c, first), Some(0.5));
    drop(host);
}

#[test]
fn item_move_moves_the_named_placement_not_the_first() {
    let Some((host, _updates, _api, mut c)) = start() else {
        return;
    };
    let (screen, first, second) = placed_twice(&mut c);
    add(&mut c, "screen", "Top");
    let order = |c: &mut Client| -> Vec<u64> {
        sources(c)
            .iter()
            .filter_map(|s| s["item"].as_u64())
            .collect()
    };
    let before = order(&mut c);
    let at = |list: &[u64], item| list.iter().position(|i| *i == item).unwrap();
    // Move whichever placement is lower up one layer; the other stays put.
    let lower = if at(&before, first) > at(&before, second) {
        first
    } else {
        second
    };
    ok(&c.call("item.move", json!({"item": lower, "direction": "up"})));
    let after = order(&mut c);
    assert_eq!(
        at(&after, lower) + 1,
        at(&before, lower),
        "{before:?} -> {after:?}"
    );
    assert_eq!(
        items_of(&mut c, screen).len(),
        2,
        "both placements are still there"
    );
    drop(host);
}
