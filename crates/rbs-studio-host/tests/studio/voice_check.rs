//! The voice check through the host and control API 1.142 (ADR-0236): the refusals,
//! a check from start to suggestion with `voice_check.changed` on the way, Apply as one
//! undo step that a changed chain makes stale, and a cancel. The real recording runs on
//! the reference microphone (a sine); a test seam then hands the analysis a synthetic
//! voice, since a sine has no quiet phase. Reference adapters, an engine on a
//! `TestClock` the test moves; waits end on events, with a bound only as a hang guard
//! (ADR-0032). Needs a GPU adapter (software is fine); skipped without one unless
//! `RBS_REQUIRE_GPU` is set.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::Thread;
use std::time::{Duration, Instant};

use rbs_api::request::ClientInfo;
use rbs_api::session::ServerConfig;
use rbs_api::thread::ApiOptions;
use rbs_api::transport::{CloseReason, ConnectionHandle, ConnectionSender, PeerInfo, SendError};
use rbs_api::{ApiServer, TokenStore};
use rbs_audio_io_test::TestAudioBackend;
use rbs_capture_test::TestCaptureFactory;
use rbs_core::thread::{
    ThreadClass, ThreadGrant, ThreadGuard, ThreadPolicy, ThreadPolicyError, ThreadRequest,
};
use rbs_core::time::TestClock;
use rbs_engine::{Engine, EngineConfig};
use rbs_record::RecordAdapters;
use rbs_studio_host::studio_host::{HostConfig, StudioHost, Update};
use serde_json::{Value, json};

/// Hang guard only.
const LIMIT: Duration = Duration::from_secs(30);
/// The clock's step while a check records: four audio blocks, the audio worker's
/// catch-up.
const STEP: Duration = Duration::from_millis(40);
/// Real time each step waits for the woken workers to run its ticks. The audio worker
/// parks in real time until its next tick and nothing in the engine wakes it when the
/// test clock moves; on macOS CI a parked worker overslept by about 100 ms, fell more
/// than its catch-up behind and dropped blocks, so the 13.5 s check took thousands of
/// steps and hit the hang guard (2026-12-15). [`Wakes`] unparks the periodic workers
/// after every step instead. Speed only: a dropped block costs steps, never the result.
const SETTLE: Duration = Duration::from_millis(12);

/// A thread policy that changes nothing and remembers the periodic workers (render
/// and audio), so the test can wake them after it moves the clock. A worker treats an
/// early wake like a spurious one: it checks the time and parks again.
#[derive(Default)]
struct Wakes(Mutex<Vec<Thread>>);

impl ThreadPolicy for Wakes {
    fn enter(&self, request: &ThreadRequest<'_>) -> Result<ThreadGuard, ThreadPolicyError> {
        if matches!(request.class, ThreadClass::Periodic { .. }) {
            self.0.lock().unwrap().push(std::thread::current());
        }
        Ok(ThreadGuard::new(ThreadGrant::Unchanged))
    }
}

impl Wakes {
    fn wake(&self) {
        for t in self.0.lock().unwrap().iter() {
            t.unpark();
        }
    }
}

struct ChannelSender(Sender<Value>);

impl ConnectionSender for ChannelSender {
    fn try_send(&mut self, text: &Arc<str>) -> Result<(), SendError> {
        self.0
            .send(serde_json::from_str(text).unwrap())
            .map_err(|_| SendError::Closed)
    }

    fn close(&mut self, _reason: CloseReason) {}
}

struct Client {
    handle: ConnectionHandle,
    rx: Receiver<Value>,
    next: i64,
    events: Vec<Value>,
}

impl Client {
    fn call(&mut self, method: &str, params: Value) -> Value {
        let id = self.next;
        self.next += 1;
        let text = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        self.handle.push_message(text.to_string());
        loop {
            let v = self.rx.recv_timeout(LIMIT).expect("an answer");
            if v["id"] == id {
                return v;
            }
            self.events.push(v);
        }
    }
}

fn ok(answer: &Value) -> &Value {
    assert!(answer.get("error").is_none(), "{answer}");
    &answer["result"]
}

fn kind(answer: &Value) -> &Value {
    &answer["error"]["data"]["kind"]
}

fn reason(answer: &Value) -> &Value {
    &answer["error"]["data"]["reason"]
}

/// A small deterministic noise source.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> f32 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 40) as f32 / (1u64 << 24) as f32) * 2.0 - 1.0
    }
}

/// Three seconds of room noise at -35 dBFS, then a 150 Hz voice with harmonics, four
/// syllables a second, over the same noise.
fn voice(rate: u32, frames: usize) -> Vec<Vec<f32>> {
    let quiet = 3 * rate as usize;
    let mut rng = Lcg(7);
    let n = 10f32.powf(-35.0 / 20.0);
    let samples = (0..frames)
        .map(|i| {
            let noise = n * rng.next();
            if i < quiet {
                return noise;
            }
            let t = (i - quiet) as f32 / rate as f32;
            let syllable = (t * 4.0).fract();
            let env = if syllable < 0.7 {
                (std::f32::consts::PI * syllable / 0.7).sin()
            } else {
                0.0
            };
            let mut v = 0.0;
            for h in 1..=8 {
                v += (2.0 * std::f32::consts::PI * 150.0 * h as f32 * t).sin() / h as f32;
            }
            (env * v / 2.0 + noise).clamp(-1.0, 1.0)
        })
        .collect();
    vec![samples]
}

fn start(
    clock: &TestClock,
    wakes: &Arc<Wakes>,
) -> Option<(StudioHost, Receiver<Update>, ApiServer, Client)> {
    let gpu = crate::gpu()?;
    let (tx, updates) = mpsc::channel();
    let mut config = HostConfig::desktop();
    config.preview = None;
    config.voice_samples = Some(voice);
    let clock = clock.clone();
    let wakes = Arc::clone(wakes);
    let host = StudioHost::spawn(
        config,
        || {
            let mut a = RecordAdapters::new();
            a.sources
                .register_capture(Arc::new(TestCaptureFactory::new()))
                .unwrap();
            a.sources
                .register_audio(Arc::new(TestAudioBackend::new()))
                .unwrap();
            (a, Vec::new())
        },
        move || Ok(gpu),
        move || {
            let mut engine = Engine::with_clock(
                Arc::new(clock.clone()),
                EngineConfig::default().swap_timeout(LIMIT),
            );
            engine.set_thread_policy(Some(Arc::clone(&wakes) as Arc<dyn ThreadPolicy>));
            engine
        },
        crate::watch::forward(tx),
    )
    .unwrap();
    let deadline = Instant::now() + LIMIT;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match updates.recv_timeout(left).expect("the host started") {
            Update::Started { .. } => break,
            Update::Failed(e) => panic!("{e}"),
            _ => {}
        }
    }
    let server = ServerConfig::new(ClientInfo::new("rbs", "test")).unwrap();
    let (api, endpoint) =
        ApiServer::start(server, TokenStore::new(), ApiOptions::new(host.api_waker())).unwrap();
    host.attach_api(endpoint, None);
    let (out_tx, out_rx) = mpsc::channel();
    let handle = api
        .inbox()
        .connect(
            PeerInfo::same_user_ipc(),
            Box::new(ChannelSender(out_tx)),
            Box::new(|| {}),
        )
        .unwrap();
    let mut c = Client {
        handle,
        rx: out_rx,
        next: 1,
        events: Vec::new(),
    };
    ok(&c.call(
        "session.hello",
        json!({"protocols": ["1.142"], "client": {"name": "test", "version": "1"}}),
    ));
    ok(&c.call(
        "events.subscribe",
        json!({"topics": ["voice_check.changed"]}),
    ));
    Some((host, updates, api, c))
}

/// Adds a source of `kind` with its first target and returns its id.
fn add(c: &mut Client, kind: &str, name: &str) -> u64 {
    let targets = c.call("source.targets", json!({"kind": kind}));
    let t = &ok(&targets)["targets"][0];
    let added = c.call(
        "source.add",
        json!({"kind": kind, "adapter": t["adapter"], "target": t["target"], "name": name}),
    );
    ok(&added)["source"].as_u64().unwrap()
}

/// Moves the clock until check `check` leaves the recording states; every state seen,
/// from the window's updates.
fn run_check(
    updates: &Receiver<Update>,
    clock: &TestClock,
    wakes: &Wakes,
    check: &Value,
) -> Vec<Value> {
    let deadline = Instant::now() + LIMIT;
    let mut seen: Vec<Value> = Vec::new();
    assert!(!wakes.0.lock().unwrap().is_empty(), "no worker to wake");
    loop {
        assert!(Instant::now() < deadline, "the check ended: {seen:?}");
        clock.advance(STEP);
        wakes.wake();
        let settle = Instant::now() + SETTLE;
        while let Ok(u) = updates.recv_timeout(settle.saturating_duration_since(Instant::now())) {
            if let Update::VoiceCheck(v) = u {
                let v = serde_json::to_value(v).unwrap();
                assert_eq!(&v["check"], check, "{v}");
                seen.push(v);
            }
        }
        let last = seen.last().map(|s| s["state"].clone());
        if matches!(last, Some(ref l) if l == "done" || l == "failed") {
            return seen;
        }
    }
}

fn filters_of(c: &mut Client, source: u64) -> Vec<Value> {
    // Absent when the chain is empty.
    let list = c.call("source.list", json!({}));
    let row = ok(&list)["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == source)
        .unwrap()
        .clone();
    row["filters"].as_array().cloned().unwrap_or_default()
}

#[test]
fn a_voice_check_is_refused_with_a_reason() {
    let clock = TestClock::new();
    let wakes = Arc::default();
    let Some((_host, _updates, _api, mut c)) = start(&clock, &wakes) else {
        return;
    };
    let screen = add(&mut c, "screen", "Screen");
    let mic = add(&mut c, "audio_input", "Mic");
    let bad = c.call("voice_check.start", json!({"source": 999}));
    assert_eq!(kind(&bad), "not_found", "{bad}");
    let bad = c.call("voice_check.start", json!({"source": screen}));
    assert_eq!(reason(&bad), "not_audio", "{bad}");
    let bad = c.call(
        "voice_check.start",
        json!({"source": mic, "goals": {"target": -3.0}}),
    );
    assert_eq!(reason(&bad), "goals", "{bad}");
    for method in ["voice_check.apply", "voice_check.cancel"] {
        let bad = c.call(method, json!({"check": "1"}));
        assert_eq!(kind(&bad), "not_found", "{method}: {bad}");
    }
    let none = c.call("voice_check.status", json!({}));
    assert_eq!(ok(&none)["last"], Value::Null);
    // Every microphone of the collection is offered, the screen is not.
    assert_eq!(
        ok(&none)["sources"],
        json!([{"source": mic, "name": "Mic"}])
    );
    // A global microphone is offered too: it is in no scene, so `source.list` leaves it
    // out (the Settings card once showed an empty list for it, 2026-12-11).
    let desk = add(&mut c, "audio_input", "Desk mic");
    ok(&c.call("global.add", json!({"source": desk})));
    let both = c.call("voice_check.status", json!({}));
    assert_eq!(
        ok(&both)["sources"],
        json!([{"source": mic, "name": "Mic"}, {"source": desk, "name": "Desk mic"}])
    );

    // One at a time; a cancel ends it and says so.
    let started = c.call("voice_check.start", json!({"source": mic}));
    let check = ok(&started)["check"].clone();
    let again = c.call("voice_check.start", json!({"source": mic}));
    assert_eq!(reason(&again), "busy", "{again}");
    let early = c.call("voice_check.apply", json!({"check": check}));
    assert_eq!(reason(&early), "busy", "{early}");
    ok(&c.call("voice_check.cancel", json!({"check": check})));
    let status = c.call("voice_check.status", json!({}));
    let last = &ok(&status)["last"];
    assert_eq!(last["state"], "failed", "{last}");
    assert_eq!(last["reason"], "cancelled", "{last}");
    assert!(ok(&c.call("voice_check.start", json!({"source": mic})))["check"] != check);
}

#[test]
fn a_voice_check_suggests_filters_and_apply_is_one_undo_step() {
    let clock = TestClock::new();
    let wakes = Arc::default();
    let Some((_host, updates, _api, mut c)) = start(&clock, &wakes) else {
        return;
    };
    let mic = add(&mut c, "audio_input", "Mic");
    let started = c.call(
        "voice_check.start",
        json!({"source": mic, "goals": {"target": -16.0, "noise": "auto"}}),
    );
    let check = ok(&started)["check"].clone();
    let seen = run_check(&updates, &clock, &wakes, &check);
    let names: Vec<&str> = seen.iter().map(|s| s["state"].as_str().unwrap()).collect();
    assert_eq!(names.first(), Some(&"waiting"), "{names:?}");
    for want in ["quiet", "speak", "analysing", "done"] {
        assert!(names.contains(&want), "{want} in {seen:?}");
    }
    let done = seen.last().unwrap();
    assert_eq!(done["source"], mic);
    let measured = &done["measured"];
    assert!(
        measured["noise_lufs"].is_number(),
        "audible noise: {measured}"
    );
    let suggestion = &done["suggestion"];
    assert_eq!(suggestion["goals"]["target"], -16.0);
    let types: Vec<&str> = suggestion["filters"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["type_id"].as_str().unwrap())
        .collect();
    use rbs_audio_filters::{compressor, equaliser, gain, limiter, noise};
    assert_eq!(
        types,
        [
            noise::NOISE_SUPPRESSION,
            equaliser::EQUALISER,
            gain::GAIN,
            compressor::COMPRESSOR,
            limiter::LIMITER
        ],
        "{suggestion}"
    );
    let predicted = suggestion["predicted"]["speech_lufs"].as_f64().unwrap();
    assert!((predicted + 16.0).abs() < 1.5, "{suggestion}");

    // Apply adds the chain in the managed order as one undo step.
    assert!(filters_of(&mut c, mic).is_empty());
    let applied = c.call("voice_check.apply", json!({"check": check}));
    assert_eq!(ok(&applied)["changed"], true, "{applied}");
    let after: Vec<Value> = filters_of(&mut c, mic);
    let order: Vec<&str> = after.iter().map(|f| f["type"].as_str().unwrap()).collect();
    assert_eq!(order, types);
    assert!(after.iter().all(|f| f["enabled"] == true));
    // A second Apply finds nothing to change.
    let again = c.call("voice_check.apply", json!({"check": check}));
    assert_eq!(ok(&again)["changed"], false, "{again}");
    ok(&c.call("edit.undo", json!({})));
    assert!(filters_of(&mut c, mic).is_empty(), "one undo step");

    // The chain changed after the suggestion: Apply refuses until checked again.
    let stale = c.call("voice_check.apply", json!({"check": check}));
    assert_eq!(reason(&stale), "stale", "{stale}");
    // New goals compute again from the kept recording, for the chain as it is.
    ok(&c.call(
        "voice_check.set_goals",
        json!({"check": check, "goals": {"target": -16.0, "noise": "off", "speech": "even"}}),
    ));
    let deadline = Instant::now() + LIMIT;
    let redone = loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if let Update::VoiceCheck(v) = updates.recv_timeout(left).expect("made again") {
            let v = serde_json::to_value(v).unwrap();
            if v["state"] == "done" {
                break v;
            }
        }
    };
    let off = redone["suggestion"]["off"].as_array().unwrap();
    assert!(
        off.iter().any(|o| o["type_id"] == noise::NOISE_SUPPRESSION),
        "{redone}"
    );
    let applied = c.call("voice_check.apply", json!({"check": check}));
    assert_eq!(ok(&applied)["changed"], true, "{applied}");
    let types: Vec<Value> = filters_of(&mut c, mic)
        .iter()
        .map(|f| f["type"].clone())
        .collect();
    assert!(
        !types.contains(&json!(noise::NOISE_SUPPRESSION)),
        "{types:?}"
    );
}
