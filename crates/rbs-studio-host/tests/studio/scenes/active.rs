//! `scene.set_active`, `scene.step` and `scene.position` (protocol 1.110, ADR-0195).

use super::*;

fn add_scene(c: &mut Client, name: &str) -> u64 {
    ok(&c.call("scene.add", json!({"name": name})))["scene"]
        .as_u64()
        .unwrap()
}

fn active_of(c: &mut Client, scene: u64) -> bool {
    scenes(c)["scenes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == scene)
        .map(|s| s.get("active").is_none_or(|a| a == true))
        .unwrap()
}

#[test]
fn an_inactive_scene_is_skipped_by_step_and_position_and_refused_on_air() {
    let Some((host, _updates, _api, mut c)) = start() else {
        return;
    };
    ok(&c.call("events.subscribe", json!({"topics": ["scene.changed"]})));
    let one = scenes(&mut c)["program"].as_u64().unwrap();
    let two = add_scene(&mut c, "Two");
    let three = add_scene(&mut c, "Three");

    // The program scene may not become inactive; others may.
    assert_eq!(
        kind(&c.call("scene.set_active", json!({"scene": one, "active": false}))),
        "conflict"
    );
    ok(&c.call("scene.set_active", json!({"scene": two, "active": false})));
    c.event("scene.changed", |d| {
        d["scenes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["id"] == two && s["active"] == false)
    });
    assert!(!active_of(&mut c, two));

    // Step skips the inactive scene.
    ok(&c.call("scene.step", json!({"step": 1})));
    c.event("scene.changed", |d| d["program"] == three);
    ok(&c.call("scene.step", json!({"step": 1})));
    c.event("scene.changed", |d| d["program"] == one);
    // Slots address the full list: slot 2 is inactive, slot 3 is not.
    assert_eq!(kind(&c.call("scene.position", json!({"n": 2}))), "conflict");
    ok(&c.call("scene.position", json!({"n": 3})));
    c.event("scene.changed", |d| d["program"] == three);
    assert_eq!(
        kind(&c.call("scene.position", json!({"n": 4}))),
        "not_found"
    );

    // An inactive scene never goes on air, not even by id (owner, 2026-12-16).
    assert_eq!(
        kind(&c.call("scene.switch", json!({"scene": two}))),
        "conflict"
    );
    assert_eq!(scenes(&mut c)["program"], three);

    // Undo activates it; redoing the deactivation would take the on-air scene off.
    ok(&c.call("edit.undo", json!({})));
    assert!(active_of(&mut c, two));
    ok(&c.call("scene.switch", json!({"scene": two})));
    c.event("scene.changed", |d| d["program"] == two);
    assert_eq!(kind(&c.call("edit.redo", json!({}))), "undo_conflict");
    assert!(active_of(&mut c, two));

    // A switch away allows it.
    ok(&c.call("scene.switch", json!({"scene": one})));
    ok(&c.call("edit.redo", json!({})));
    assert!(!active_of(&mut c, two));
    drop(host);
}

#[test]
fn an_inactive_preview_scene_is_refused_by_transition_and_the_t_bar() {
    let Some((host, _updates, _api, mut c)) = start() else {
        return;
    };
    let one = scenes(&mut c)["program"].as_u64().unwrap();
    let two = add_scene(&mut c, "Two");
    ok(&c.call("scene.set_active", json!({"scene": two, "active": false})));

    // Studio mode: the inactive scene may be previewed, never taken to program.
    ok(&c.call("canvas.set_preview", json!({"scene": two})));
    assert_eq!(scenes(&mut c)["preview"], two);
    assert_eq!(kind(&c.call("canvas.transition", json!({}))), "conflict");
    assert_eq!(
        kind(&c.call("canvas.transition_progress", json!({"t": 0.5}))),
        "conflict"
    );
    assert_eq!(scenes(&mut c)["program"], one);

    // Active again, the same transition goes through.
    ok(&c.call("scene.set_active", json!({"scene": two, "active": true})));
    ok(&c.call("canvas.transition", json!({})));
    assert_eq!(scenes(&mut c)["program"], two);
    drop(host);
}

#[test]
fn removing_the_program_scene_skips_an_inactive_neighbour() {
    let Some((host, _updates, _api, mut c)) = start() else {
        return;
    };
    let one = scenes(&mut c)["program"].as_u64().unwrap();
    let two = add_scene(&mut c, "Two");
    let three = add_scene(&mut c, "Three");
    ok(&c.call("scene.set_active", json!({"scene": two, "active": false})));
    ok(&c.call("scene.switch", json!({"scene": three})));
    ok(&c.call("scene.remove", json!({"scene": three})));
    assert_eq!(scenes(&mut c)["program"], one);
    drop(host);
}
