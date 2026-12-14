//! The device send methods and topic (protocol 1.149, ADR-0246 decision 10), listed
//! with the automation requests to keep `json.rs` short.

use super::*;

pub(super) fn device_send_requests() -> Vec<Request> {
    [
        DeviceSendCommand::List,
        DeviceSendCommand::Set(DeviceSendSet {
            send: 1,
            device: Some("play:cable".into()),
            ..DeviceSendSet::default()
        }),
        DeviceSendCommand::Set(DeviceSendSet {
            send: 2,
            enabled: Some(false),
            device: None,
            bus: Some("call".into()),
            volume: Some(0.5),
            mono: Some(true),
        }),
        DeviceSendCommand::Remove(DeviceSendRef { send: 2 }),
        DeviceSendCommand::SetLeftOut(DeviceSendLeftOut {
            send: 1,
            sources: vec![3, 7],
        }),
    ]
    .into_iter()
    .map(|c| Request::Command(Command::DeviceSend(c)))
    .collect()
}

#[test]
fn device_send_methods_have_their_wire_form_and_scope() {
    let decoded = JsonCodec
        .decode(
            &json!({"jsonrpc": "2.0", "id": 1, "method": "device_send.set",
            "params": {"send": 1, "device": "play:cable", "mono": true}})
            .to_string(),
        )
        .unwrap()
        .request;
    assert_eq!(
        decoded,
        Request::Command(Command::DeviceSend(DeviceSendCommand::Set(DeviceSendSet {
            send: 1,
            device: Some("play:cable".into()),
            mono: Some(true),
            ..DeviceSendSet::default()
        })))
    );
    let unknown = JsonCodec.decode(
        &json!({"jsonrpc": "2.0", "id": 1, "method": "device_send.set",
            "params": {"send": 1, "limiter": true}})
        .to_string(),
    );
    assert!(unknown.is_err());
    for r in device_send_requests() {
        let want = match r.method() {
            "device_send.list" => Scope::Read,
            "device_send.set_left_out" => Scope::Control,
            // The device belongs to the computer, like `monitor.set_device`.
            _ => Scope::Admin,
        };
        assert_eq!(r.scope(), Some(want), "{}", r.method());
    }
}

#[test]
fn a_device_send_list_and_its_topic_round_trip() {
    let status = DeviceSendStatus {
        send: 1,
        enabled: true,
        device: "play:cable".into(),
        bus: "main".into(),
        volume: 0.8,
        mono: false,
        left_out: vec![3],
        playing: true,
        latency_ms: Some(20),
        error: None,
        feedback: vec![9],
        same_as_monitor: false,
    };
    let list = DeviceSendList {
        max: 2,
        sends: vec![status.clone()],
        fields: Vec::new(),
    };
    round_trip(&list);
    let _ = Response::DeviceSends(list);
    let event = Event {
        object: None,
        seq: 2,
        payload: EventPayload::DeviceSendChanged(DeviceSendChanged {
            sends: vec![status],
        }),
    };
    round_trip(&event);
    let v = serde_json::to_value(&event).unwrap();
    assert_eq!(v["topic"], "device_send.changed");
    assert_eq!(v["data"]["sends"][0]["feedback"], json!([9]));
    // Optional parts are left out when empty.
    assert!(v["data"]["sends"][0].get("same_as_monitor").is_none());
    assert!(v["data"]["sends"][0].get("error").is_none());
}
