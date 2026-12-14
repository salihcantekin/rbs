//! Device sends through the host and control API 1.149 (ADR-0246): `device_send.*`
//! opens a send's device on the control thread, the feedback guard names a source
//! that captures the send's own device, left-out sources and volume reach the mixer
//! without a rebuild, and turning the send off lets the audio branch rest. Reference
//! adapters, an engine on a `TestClock`; waits end on a state, with a bound only as a
//! hang guard (ADR-0032). Needs a GPU adapter (software is fine); skipped without one.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use rbs_core::media::Size;
use rbs_core::time::TestClock;
use rbs_core::timing::FrameRate;
use rbs_graph::node::NodeTypeId;
use rbs_scene::SceneCollection;
use rbs_scene::model::{ItemContent, Layout, SceneScope, SettingValue, Settings};
use rbs_sources::types::{self, keys};
use serde_json::{Value, json};

use crate::monitor::{connect, kind, ok, start_with, streams_reach};

/// The program scene has the default microphone and the loopback of the test output,
/// the device the send plays on.
fn collection() -> SceneCollection {
    let mut col = SceneCollection::new();
    let (canvas, _) = col
        .add_canvas("Main", Size::new(1920, 1080), FrameRate::FPS_30)
        .unwrap();
    let (scene, _) = col.add_scene("Live", SceneScope::Shared).unwrap();
    let (mic, _) = col
        .add_source(
            "Microphone",
            NodeTypeId::new_static(types::AUDIO_INPUT_SOURCE),
            Settings::new(),
        )
        .unwrap();
    let loopback_settings: Settings = [
        (
            keys::ADAPTER.to_owned(),
            SettingValue::Text(rbs_audio_io_test::ADAPTER_ID.into()),
        ),
        (
            keys::TARGET.to_owned(),
            SettingValue::Text(rbs_audio_io_test::LOOPBACK.into()),
        ),
    ]
    .into_iter()
    .collect();
    let (desktop, _) = col
        .add_source(
            "Desktop audio",
            NodeTypeId::new_static(types::AUDIO_OUTPUT_SOURCE),
            loopback_settings,
        )
        .unwrap();
    for s in [mic, desktop] {
        col.add_item(
            scene,
            ItemContent::Source(s),
            Layout::new([0.0, 0.0], [1.0, 1.0]),
            None,
        )
        .unwrap();
    }
    col.set_program(canvas, Some(scene)).unwrap();
    col
}

fn first(d: &Value) -> &Value {
    &d["sends"][0]
}

#[test]
fn a_device_send_plays_leaves_out_its_own_device_and_rests_when_off() {
    let Some((host, _updates, audio)) = start_with(collection(), TestClock::new()) else {
        return;
    };
    let (_api, mut c) = connect(&host);
    let list = c.call("device_send.list", json!({}));
    let list = ok(&list);
    assert_eq!(list["max"], 2);
    assert_eq!(list["sends"], json!([]));
    let keys: Vec<_> = list["fields"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["key"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(keys, ["enabled", "device", "bus", "volume", "mono"]);
    assert_eq!(list["fields"][1]["list"], "playback_devices");
    assert_eq!(
        list["fields"][1]["options"][0]["key"],
        rbs_audio_io_test::OUTPUT
    );
    assert_eq!(list["fields"][2]["options"][0]["key"], "main");
    // Nothing is set: nothing reads the mixer, so every input rests (ADR-0169).
    assert!(streams_reach(&audio, 0));

    let rows = c.call("source.list", json!({}));
    let id_of = |name: &str| {
        ok(&rows)["data"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["name"] == name)
            .and_then(|r| r["id"].as_u64())
            .unwrap()
    };
    let (mic, desktop) = (id_of("Microphone"), id_of("Desktop audio"));
    ok(&c.call(
        "events.subscribe",
        json!({"topics": ["device_send.changed"]}),
    ));

    // Refusals: a new send needs a device, numbers stop at 2, devices and buses are
    // checked.
    let out = rbs_audio_io_test::OUTPUT;
    for (params, want) in [
        (json!({"send": 1}), "invalid_params"),
        (json!({"send": 3, "device": out}), "invalid_params"),
        (json!({"send": 1, "device": "gone"}), "not_found"),
        (
            json!({"send": 1, "device": out, "bus": "nope"}),
            "not_found",
        ),
    ] {
        assert_eq!(
            kind(&c.call("device_send.set", params.clone())),
            want,
            "{params}"
        );
    }

    // The send plays on the test output; the loopback of that device is left out of
    // it on its own (it would play the send back into itself).
    ok(&c.call("device_send.set", json!({"send": 1, "device": out})));
    let e = c.event("device_send.changed", |d| first(d)["playing"] == true);
    let s = first(&e["params"]["data"]);
    assert_eq!(s["feedback"], json!([desktop]), "{s}");
    assert_eq!(s["bus"], "main");
    assert!(
        s.get("same_as_monitor").is_none(),
        "the monitor follows the default"
    );
    // The microphone, the loopback and the send's device.
    assert!(
        streams_reach(&audio, 3),
        "{} streams",
        audio.active_streams()
    );

    // Mix-minus: the microphone is left out; volume ramps without a rebuild.
    ok(&c.call(
        "device_send.set_left_out",
        json!({"send": 1, "sources": [mic]}),
    ));
    c.event("device_send.changed", |d| {
        first(d)["left_out"] == json!([mic])
    });
    assert_eq!(
        kind(&c.call(
            "device_send.set_left_out",
            json!({"send": 1, "sources": [999]})
        )),
        "not_found"
    );
    ok(&c.call("device_send.set", json!({"send": 1, "volume": 0.5})));
    c.event("device_send.changed", |d| {
        first(d)["volume"] == 0.5 && first(d)["playing"] == true
    });
    assert_eq!(
        kind(&c.call("device_send.set", json!({"send": 1, "volume": 2.0}))),
        "invalid_params"
    );
    // Mono rebuilds the send on the same device.
    ok(&c.call("device_send.set", json!({"send": 1, "mono": true})));
    c.event("device_send.changed", |d| {
        first(d)["mono"] == true && first(d)["playing"] == true
    });

    // Off: the device closes and, with no other reader, the inputs rest.
    ok(&c.call("device_send.set", json!({"send": 1, "enabled": false})));
    c.event("device_send.changed", |d| {
        first(d)["enabled"] == false && first(d)["playing"] == false
    });
    assert!(
        streams_reach(&audio, 0),
        "{} streams",
        audio.active_streams()
    );
    let list = c.call("device_send.list", json!({}));
    assert_eq!(ok(&list)["sends"][0]["left_out"], json!([mic]));

    ok(&c.call("device_send.remove", json!({"send": 1})));
    c.event("device_send.changed", |d| d["sends"] == json!([]));
    assert_eq!(
        kind(&c.call("device_send.remove", json!({"send": 1}))),
        "not_found"
    );
    drop(host);
}
