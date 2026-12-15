//! The stream delay through the control API (protocol 1.152, ADR-0250).

use super::*;

/// A delayed stream's state, its refusals and End now: the live state names the delay
/// and starts `filling`; a stream without a delay, or with nothing live, refuses the
/// delay commands; Restore delay is a conflict while the delay is on; the test
/// encoder makes no keyframe on request, so Cut to safe says so; End now ends at once.
#[test]
pub(super) fn a_delayed_stream_reports_its_delay_and_ends_now() {
    let Some(gpu) = gpu() else { return };
    let keys = Arc::new(MemoryKeyStore::new());
    keys.write(ACCOUNT, &rbs_transport::Secret::new("live_abc"))
        .unwrap();
    let server = Arc::new(Server::default());
    let clock = TestClock::new();
    let (host, rx) = host(gpu, keys, Arc::clone(&server), &clock);
    let (api, mut c) = api_client(&host);
    let sub = c.call(
        "events.subscribe",
        serde_json::json!({"topics": ["stream.state"]}),
    );
    assert!(sub["result"].is_object(), "{sub}");
    add_display(&host, &rx);
    let main = serde_json::json!({});
    for method in [
        "stream.safe_cut",
        "stream.safe_return",
        "stream.restore_delay",
        "stream.end_now",
    ] {
        let none = c.call(method, main.clone());
        assert_eq!(
            none["error"]["data"]["kind"], "conflict",
            "{method}: {none}"
        );
    }

    // Without a delay the stream state has no delay fields and the commands refuse.
    host.send(crate::go_live(rbs_api::types::OutputTarget::Main));
    started(&rx);
    let live = c.event("stream.state", |d| d["state"] == "live");
    assert!(live["params"]["data"].get("delay_ms").is_none(), "{live}");
    let plain = c.call("stream.safe_cut", main.clone());
    assert!(plain.to_string().contains("no delay"), "{plain}");
    host.send(crate::window_call(rbs_api::Command::StreamStop(
        rbs_api::request::OnCanvases::default(),
    )));
    c.event("stream.state", |d| d["state"] == "idle");

    let mut delayed = stream_settings();
    delayed.stream_delay = Some(1);
    host.send(Command::SetStreamProfile(delayed));
    host.send(crate::go_live(rbs_api::types::OutputTarget::Main));
    // The stream starts, and the window hears its delay (Live controls, the live
    // indicator), in either order.
    let (mut began, mut window) = (false, None);
    while !began || window.is_none() {
        next_while(
            &rx,
            || {},
            |u| match u {
                Update::Stream(StreamUpdate::Started { .. }) => {
                    began = true;
                    Some(())
                }
                Update::StreamDelay([Some(v), None]) => {
                    window = Some(v);
                    Some(())
                }
                _ => None,
            },
        );
    }
    let window = window.expect("the delay");
    assert_eq!(window.delay_ms, 1000);
    assert_eq!(window.state, rbs_api::types::DelayState::Filling);
    let live = c.event("stream.state", |d| {
        d["state"] == "live" && d["delay_ms"] == 1000
    });
    assert_eq!(live["params"]["data"]["delay_state"], "filling", "{live}");
    let restore = c.call("stream.restore_delay", main.clone());
    assert_eq!(restore["error"]["data"]["kind"], "conflict", "{restore}");
    let cut = c.call("stream.safe_cut", main.clone());
    assert_eq!(cut["error"]["data"]["kind"], "conflict", "{cut}");
    assert!(cut.to_string().contains("keyframe"), "{cut}");
    let back = c.call("stream.safe_return", main.clone());
    assert_eq!(back["error"]["data"]["kind"], "conflict", "{back}");

    let now = c.call("stream.end_now", main.clone());
    assert!(now["result"].is_object(), "{now}");
    c.event("stream.state", |d| d["state"] == "idle");
    drop(api);
}

/// End stream on a delayed stream counts down (decision 6): the state turns
/// `ending` and the stream stops once its queue has drained; constant quality with
/// a delay is refused at Go live.
#[test]
pub(super) fn ending_a_delayed_stream_counts_down_and_constant_quality_is_refused() {
    let Some(gpu) = gpu() else { return };
    let keys = Arc::new(MemoryKeyStore::new());
    keys.write(ACCOUNT, &rbs_transport::Secret::new("live_abc"))
        .unwrap();
    let server = Arc::new(Server::default());
    let clock = TestClock::new();
    let (host, rx) = host(gpu, keys, Arc::clone(&server), &clock);
    let (api, mut c) = api_client(&host);
    c.call(
        "events.subscribe",
        serde_json::json!({"topics": ["stream.state"]}),
    );
    add_display(&host, &rx);

    let mut quality = stream_settings();
    quality.stream_delay = Some(1);
    quality.encoding.rate_control = rbs_studio_host::record_profile::RateMode::ConstantQuality;
    host.send(Command::SetStreamProfile(quality));
    // A round trip through the window's queue: the profile is in before the call.
    crate::listed(&host, &rx, SourceKind::Screen);
    let refused = c.call("stream.start", serde_json::json!({}));
    assert_eq!(
        refused["error"]["data"]["kind"], "invalid_params",
        "{refused}"
    );
    assert!(refused.to_string().contains("CBR or VBR"), "{refused}");

    let mut delayed = stream_settings();
    delayed.stream_delay = Some(1);
    host.send(Command::SetStreamProfile(delayed));
    host.send(crate::go_live(rbs_api::types::OutputTarget::Main));
    started(&rx);
    c.event("stream.state", |d| d["state"] == "live");
    let stop = c.call("stream.stop", serde_json::json!({}));
    assert!(stop["result"].is_object(), "{stop}");
    c.event("stream.state", |d| d["delay_state"] == "ending");
    // The queue holds one second; past it the tail is in and the stream stops.
    let ended = next_while(
        &rx,
        || clock.advance(Duration::from_millis(100)),
        |u| match u {
            Update::Stream(StreamUpdate::Ended { failure, .. }) => Some(failure),
            _ => None,
        },
    );
    assert!(ended.is_none(), "{ended:?}");
    c.event("stream.state", |d| d["state"] == "idle");
    drop(api);
}

/// The next `stream.state` whose data `ok` accepts, advancing the test clock between
/// looks so the engine draws (bounded: 500 steps of 20 ms of test time).
fn state_while_ticking(
    c: &mut Client,
    clock: &TestClock,
    ok: impl Fn(&serde_json::Value) -> bool,
) -> serde_json::Value {
    for _ in 0..500 {
        let found = c
            .events
            .iter()
            .position(|e| e["params"]["topic"] == "stream.state" && ok(&e["params"]["data"]));
        if let Some(i) = found {
            return c.events.remove(i);
        }
        clock.advance(Duration::from_millis(20));
        while let Ok(v) = c.rx.recv_timeout(Duration::from_millis(5)) {
            c.events.push(v);
        }
    }
    panic!("no stream state as asked: {:?}", c.events);
}

/// The scene target (decision 8): Cut to safe puts the safe scene on air, the stream
/// joins it once the compositor drew it and runs `undelayed`; Back to program is then
/// a conflict and Restore delay needs a keyframe on request. Without a safe scene the still is
/// used and the state says why.
#[test]
pub(super) fn cut_to_safe_goes_to_the_live_safe_scene_and_restore_delay_needs_a_keyframe() {
    let Some(gpu) = gpu() else { return };
    let keys = Arc::new(MemoryKeyStore::new());
    keys.write(ACCOUNT, &rbs_transport::Secret::new("live_abc"))
        .unwrap();
    let server = Arc::new(Server::default());
    let clock = TestClock::new();
    let (host, rx) = host(gpu, keys, Arc::clone(&server), &clock);
    let (api, mut c) = api_client(&host);
    c.call(
        "events.subscribe",
        serde_json::json!({"topics": ["stream.state", "scene.changed"]}),
    );
    add_display(&host, &rx);
    let added = c.call("scene.add", serde_json::json!({"name": "Camera only"}));
    let safe = added["result"]["scene"].as_u64().expect("a scene id");

    // No safe scene set: the still is tried, and the test encoder refuses it with the
    // reason kept for the state.
    let mut delayed = stream_settings();
    delayed.stream_delay = Some(1);
    host.send(Command::SetStreamProfile(delayed.clone()));
    host.send(crate::go_live(rbs_api::types::OutputTarget::Main));
    started(&rx);
    c.event("stream.state", |d| d["state"] == "live");
    let still = c.call("stream.safe_cut", serde_json::json!({}));
    assert!(still.to_string().contains("keyframe"), "{still}");
    host.send(crate::window_call(rbs_api::Command::StreamEndNow(
        rbs_api::request::OnCanvases::default(),
    )));
    c.event("stream.state", |d| d["state"] == "idle");

    delayed.safe_scene = Some(u32::try_from(safe).unwrap());
    host.send(Command::SetStreamProfile(delayed));
    host.send(crate::go_live(rbs_api::types::OutputTarget::Main));
    started(&rx);
    c.event("stream.state", |d| d["state"] == "live");
    let cut = c.call("stream.safe_cut", serde_json::json!({}));
    assert!(cut["result"].is_object(), "{cut}");
    c.event("scene.changed", |d| d["program"] == safe);
    let undelayed = state_while_ticking(&mut c, &clock, |d| d["delay_state"] == "undelayed");
    assert!(
        undelayed["params"]["data"].get("delay_reason").is_none(),
        "{undelayed}"
    );
    let back = c.call("stream.safe_return", serde_json::json!({}));
    assert_eq!(back["error"]["data"]["kind"], "conflict", "{back}");
    let again = c.call("stream.safe_cut", serde_json::json!({}));
    assert_eq!(again["error"]["data"]["kind"], "conflict", "{again}");

    // The rebuild starts at a keyframe made on request, which the test encoder cannot
    // make: Restore delay says so and the stream stays undelayed (the rebuild itself
    // is covered in rbs-record's tests/all/stream_delay.rs).
    let restore = c.call("stream.restore_delay", serde_json::json!({}));
    assert_eq!(restore["error"]["data"]["kind"], "conflict", "{restore}");
    assert!(restore.to_string().contains("keyframe"), "{restore}");
    let status = c.call("stream.status", serde_json::json!({}));
    assert_eq!(
        status["result"]["data"]["delay_state"], "undelayed",
        "{status}"
    );
    drop(api);
}

/// Waits for the next stream start, past the end and link updates of a stream
/// stopped before it.
fn started(rx: &Receiver<Update>) {
    loop {
        match stream(rx) {
            StreamUpdate::Started { .. } => return,
            StreamUpdate::Ended { .. } | StreamUpdate::Link(_) => {}
            other => panic!("expected a start, got {other:?}"),
        }
    }
}
