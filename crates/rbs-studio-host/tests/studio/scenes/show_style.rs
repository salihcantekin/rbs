//! `item.set_show_style` and the `show_style` of source rows (protocol 1.151,
//! ADR-0252).

use super::*;
use groups::rows;

#[test]
fn a_show_style_is_set_listed_refused_out_of_range_and_undone() {
    let Some((host, _updates, _api, mut c)) = start() else {
        return;
    };
    let source = add(&mut c, "screen", "Logo");
    let scene = scenes(&mut c)["program"].as_u64().unwrap();
    let row = |c: &mut Client| {
        rows(c, scene)
            .into_iter()
            .find(|r| r["id"] == source)
            .unwrap()
    };
    let item = row(&mut c)["item"].as_u64().unwrap();
    assert!(row(&mut c).get("show_style").is_none(), "a new item cuts");

    let style = json!({
        "enter": {"kind": "zoom", "duration_ms": 450},
        "exit": {"kind": "slide", "duration_ms": 300, "easing": "linear", "direction": "down"},
    });
    ok(&c.call(
        "item.set_show_style",
        json!({"item": item, "show_style": style}),
    ));
    let listed = row(&mut c)["show_style"].clone();
    assert_eq!(listed["enter"]["kind"], "zoom");
    assert_eq!(
        listed["enter"]["easing"], "ease-in-out",
        "the default easing"
    );
    assert_eq!(listed["exit"]["direction"], "down");

    assert_eq!(
        kind(&c.call(
            "item.set_show_style",
            json!({"item": item, "show_style": {
                "enter": {"kind": "fade", "duration_ms": 5001},
                "exit": {"kind": "fade", "duration_ms": 0},
            }}),
        )),
        "invalid_params",
        "past 5000 ms"
    );
    assert_eq!(
        kind(&c.call(
            "item.set_show_style",
            json!({"item": 999, "show_style": null}),
        )),
        "not_found"
    );
    assert_eq!(
        row(&mut c)["show_style"],
        listed,
        "a refusal changes nothing"
    );

    ok(&c.call("edit.undo", json!({})));
    assert!(row(&mut c).get("show_style").is_none(), "one undo step");
    drop(host);
}

#[test]
fn the_first_show_for_also_sets_the_default_fade() {
    let Some((host, _updates, _api, mut c)) = start() else {
        return;
    };
    let source = add(&mut c, "screen", "Sponsor");
    let scene = scenes(&mut c)["program"].as_u64().unwrap();
    let row = |c: &mut Client| {
        rows(c, scene)
            .into_iter()
            .find(|r| r["id"] == source)
            .unwrap()
    };
    let item = row(&mut c)["item"].as_u64().unwrap();
    ok(&c.call(
        "item.set_show_for",
        json!({"item": item, "show_for_ms": 5000}),
    ));
    let style = row(&mut c)["show_style"].clone();
    assert_eq!(style["enter"]["kind"], "fade");
    assert_eq!(style["enter"]["duration_ms"], 300);
    assert_eq!(style["exit"]["kind"], "fade");
    ok(&c.call("edit.undo", json!({})));
    assert!(
        row(&mut c).get("show_style").is_none(),
        "undone with the duration"
    );
    drop(host);
}
