//! Stream state fixtures and its wire form (split from `json.rs`, size limit).

use super::*;

/// A live stream with two destinations, one failed.
pub(super) fn live() -> StreamState {
    StreamState::Live {
        available: true,
        protocol: StreamProtocol::Srt,
        connected: true,
        connects: 1,
        reconnect_attempts: 0,
        video_encoder: "NVENC".into(),
        audio_encoder: Some("MF AAC".into()),
        held: true,
        held_ms: 1500,
        hold_picture: None,
        hold_scene: None,
        hold_sound: None,
        hold_fallback: false,
        hold_sound_fallback: false,
        hold_fallback_reason: None,
        delay_ms: None,
        delay_state: None,
        delay_held_ms: 0,
        delay_shrunk: 0,
        delay_reason: None,
        destinations: vec![
            LiveDestination {
                id: 0,
                name: "Twitch".into(),
                service: "twitch".into(),
                state: DestinationState::Live,
                connects: 1,
                reconnect_attempts: 0,
                dropped: 0,
                on_air_ms: 9_000,
                error: None,
            },
            LiveDestination {
                id: 2,
                name: "YouTube".into(),
                service: "youtube".into(),
                state: DestinationState::Failed,
                connects: 0,
                reconnect_attempts: 3,
                dropped: 4,
                on_air_ms: 0,
                error: Some("the server closed the connection".into()),
            },
        ],
    }
}

#[test]
fn stream_state_has_a_stable_wire_form() {
    let live = StreamState::Live {
        available: true,
        protocol: StreamProtocol::Rtmp,
        connected: false,
        connects: 0,
        reconnect_attempts: 1,
        video_encoder: "VT".into(),
        audio_encoder: None,
        held: false,
        held_ms: 0,
        hold_picture: None,
        hold_scene: None,
        hold_sound: None,
        hold_fallback: false,
        hold_sound_fallback: false,
        hold_fallback_reason: None,
        delay_ms: None,
        delay_state: None,
        delay_held_ms: 0,
        delay_shrunk: 0,
        delay_reason: None,
        destinations: Vec::new(),
    };
    // Without destinations (a stream the host tracks as one) the 1.68 form.
    assert_eq!(
        serde_json::to_value(&live).unwrap(),
        json!({
            "state": "live",
            "available": true,
            "protocol": "rtmp",
            "connected": false,
            "connects": 0,
            "reconnect_attempts": 1,
            "video_encoder": "VT",
            "audio_encoder": null,
            "held": false,
            "held_ms": 0,
            "hold_picture": null,
            "hold_scene": null,
            "hold_sound": null,
            "hold_fallback": false,
            "hold_sound_fallback": false,
            "hold_fallback_reason": null,
        })
    );
    // Streaming off (protocol 1.93): `available` false in the idle form; a 1.92
    // server's idle state, without it, reads as available.
    assert_eq!(
        serde_json::to_value(StreamState::idle().with_available(false)).unwrap(),
        json!({"state": "idle", "last": null, "available": false})
    );
    let older: StreamState =
        serde_json::from_value(json!({"state": "idle", "last": null})).unwrap();
    assert!(older.available());
    // A 1.63 server's live state, without the hold fields, reads as not held.
    let old: StreamState = serde_json::from_value(json!({
        "state": "live", "protocol": "rtmp", "connected": true, "connects": 1,
        "reconnect_attempts": 0, "video_encoder": "VT", "audio_encoder": null,
    }))
    .unwrap();
    assert!(matches!(
        old,
        StreamState::Live {
            held: false,
            held_ms: 0,
            hold_picture: None,
            hold_fallback: false,
            ..
        }
    ));
    let event = Event {
        object: None,
        seq: 3,
        payload: EventPayload::StreamState(StreamState::idle()),
    };
    let v: Value = serde_json::from_str(&JsonCodec.encode_event(&event)).unwrap();
    assert_eq!(
        v["params"],
        json!({"topic": "stream.state", "seq": 3, "data": {"state": "idle", "last": null, "available": true}})
    );
    assert_eq!(
        rbs_api::request::method_scope("stream.start"),
        Some(Some(Scope::Control))
    );
    assert_eq!(
        rbs_api::request::method_scope("stream.stop"),
        Some(Some(Scope::Control))
    );
    assert_eq!(
        rbs_api::request::method_scope("stream.status"),
        Some(Some(Scope::Read))
    );
    assert_eq!(
        rbs_api::request::topic_scope(Topic::StreamState),
        Scope::Read
    );
}

#[test]
fn a_delayed_stream_state_names_its_delay_and_others_leave_it_out() {
    let plain = serde_json::to_value(live()).unwrap();
    for key in ["delay_ms", "delay_state", "delay_held_ms", "delay_shrunk"] {
        assert!(plain.get(key).is_none(), "{key} in {plain}");
    }
    let mut delayed = live();
    if let StreamState::Live {
        delay_ms,
        delay_state,
        delay_shrunk,
        ..
    } = &mut delayed
    {
        *delay_ms = Some(10_000);
        *delay_state = Some(DelayState::Safe);
        *delay_shrunk = 2;
    }
    let v = serde_json::to_value(&delayed).unwrap();
    assert_eq!(v["delay_ms"], json!(10_000));
    assert_eq!(v["delay_state"], json!("safe"));
    assert_eq!(v["delay_shrunk"], json!(2));
    assert!(v.get("delay_held_ms").is_none(), "{v}");
    assert_eq!(serde_json::from_value::<StreamState>(v).unwrap(), delayed);
}
