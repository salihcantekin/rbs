//! Removing a scene deletes the sources it leaves placed nowhere, except what the
//! host keeps (ADR-0260 decision 3).

use super::*;

/// In studio mode with the program scene also in preview, the program shows a held
/// copy (ADR-0063). A source removed from the edited scene stays on air through that
/// copy; removing the other scene that placed it must not delete it.
#[test]
fn a_source_the_held_program_still_has_is_kept_when_its_last_scene_goes() {
    let Some((host, _updates, _api, mut c)) = start() else {
        return;
    };
    let one = scenes(&mut c)["program"].as_u64().unwrap();
    let mic = add(&mut c, "audio_input", "Mic");
    let mic_in_one = sources(&mut c)
        .iter()
        .find(|r| r["id"] == mic)
        .map(|r| r["item"].clone())
        .unwrap();
    let two = ok(&c.call("scene.add", json!({"name": "Game"})))["scene"]
        .as_u64()
        .unwrap();
    ok(&c.call("scene.switch", json!({"scene": two})));
    ok(&c.call("item.add", json!({"source": mic})));
    ok(&c.call("scene.switch", json!({"scene": one})));
    // The program scene goes into preview too: the program holds a copy of it.
    ok(&c.call("canvas.set_preview", json!({"scene": one})));
    let removed = ok(&c.call("item.remove", json!({"item": mic_in_one}))).clone();
    assert_eq!(removed["source_deleted"], false, "{removed}");
    let answer = ok(&c.call("scene.remove", json!({"scene": two}))).clone();
    assert_eq!(answer["deleted_sources"], json!([]), "{answer}");
    let list = scenes(&mut c);
    assert!(
        list["sources"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["id"] == mic),
        "the held program still hears the microphone: {list}"
    );
    drop(host);
}
