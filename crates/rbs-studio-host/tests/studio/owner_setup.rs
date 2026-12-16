//! A scene collection shaped like the owner's own setup (`tests/fixtures/owner-setup.toml`):
//! a global microphone with voice filters heard in every scene, a full camera scene, a
//! full screen scene, the screen with a round camera at the bottom right, and a few more
//! scenes with the other source kinds (image, text, application audio, window, browser,
//! desktop sound, colour, a group, a media file). No device ids, paths or keys: sources
//! take the first target the adapters offer. Fixtures that start from an empty
//! collection missed bugs the owner hit at once, such as a voice check that listed no
//! microphone because his is a global source (2026-12-11). A new end-to-end flow runs
//! once against this collection too (`owner_setup::start`).
//!
//! Reference adapters on a `TestClock`; needs a GPU adapter (software is fine), skipped
//! without one unless `RBS_REQUIRE_GPU` is set (ADR-0032).

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use rbs_api::request::ClientInfo;
use rbs_api::session::ServerConfig;
use rbs_api::thread::ApiOptions;
use rbs_api::transport::{CloseReason, ConnectionHandle, ConnectionSender, PeerInfo, SendError};
use rbs_api::{ApiServer, TokenStore};
use rbs_audio_io_test::TestAudioBackend;
use rbs_capture_test::TestCaptureFactory;
use rbs_core::time::TestClock;
use rbs_engine::{Engine, EngineConfig};
use rbs_record::RecordAdapters;
use rbs_scene::SceneCollection;
use rbs_studio_host::studio_host::{HostConfig, StudioHost, Update};
use rbs_user_data::document;
use serde_json::{Value, json};

/// Hang guard only.
const LIMIT: Duration = Duration::from_secs(30);

/// The global microphone's source id in the fixture.
const MIC: u64 = 0;

/// The fixture's path.
pub(crate) fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/owner-setup.toml")
}

/// The fixture as a collection.
pub(crate) fn collection() -> SceneCollection {
    document::read::<SceneCollection>(&fixture())
        .expect("the owner setup loads")
        .expect("the owner setup exists")
        .document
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

/// A same-user control API session with the host.
pub(crate) struct Client {
    handle: ConnectionHandle,
    rx: Receiver<Value>,
    next: i64,
}

impl Client {
    /// Calls `method` and returns the whole answer.
    pub(crate) fn call(&mut self, method: &str, params: Value) -> Value {
        let id = self.next;
        self.next += 1;
        let text = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        self.handle.push_message(text.to_string());
        loop {
            let v = self.rx.recv_timeout(LIMIT).expect("an answer");
            if v["id"] == id {
                return v;
            }
        }
    }

    /// Calls `method` and returns its result, failing on an error.
    pub(crate) fn ok(&mut self, method: &str, params: Value) -> Value {
        let answer = self.call(method, params);
        assert!(answer.get("error").is_none(), "{method}: {answer}");
        // A read that carries event sequence numbers wraps its answer in `data`.
        let result = &answer["result"];
        result.get("data").unwrap_or(result).clone()
    }
}

/// A host running the owner setup, its updates, the API server and a client; `None`
/// without a GPU adapter.
pub(crate) fn start(
    clock: &TestClock,
) -> Option<(StudioHost, Receiver<Update>, ApiServer, Client)> {
    let gpu = crate::gpu()?;
    let (tx, updates) = mpsc::channel();
    let mut config = HostConfig::desktop();
    config.preview = None;
    config.collection = Some(collection());
    let clock = clock.clone();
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
            Engine::with_clock(
                Arc::new(clock.clone()),
                EngineConfig::default().swap_timeout(LIMIT),
            )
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
    };
    c.ok(
        "session.hello",
        json!({"protocols": ["1.0"], "client": {"name": "test", "version": "1"}}),
    );
    Some((host, updates, api, c))
}

/// The fixture is what this build would save for it, so it follows format bumps:
/// rewrite it with `RBS_REGEN_FIXTURES=1` and this test (as the shipped samples).
#[test]
fn the_owner_setup_is_in_the_format_this_build_saves() {
    let path = fixture();
    let read = document::read::<SceneCollection>(&path).unwrap().unwrap();
    let text = document::render(&read.document, read.name.as_deref()).unwrap();
    if std::env::var_os("RBS_REGEN_FIXTURES").is_some() {
        std::fs::write(&path, &text).unwrap();
    }
    let kept = std::fs::read_to_string(&path)
        .unwrap()
        .replace("\r\n", "\n");
    assert_eq!(kept, text, "{}", path.display());
}

/// Every scene goes on air, and the global microphone stays a global source that the
/// voice check offers whichever scene is on air.
#[test]
fn every_scene_of_the_owner_setup_goes_on_air_with_the_global_microphone() {
    let clock = TestClock::new();
    let Some((_host, _updates, _api, mut c)) = start(&clock) else {
        return;
    };
    let globals = c.ok("global.list", json!({}));
    let rows = globals["sources"].as_array().expect("global rows");
    assert!(
        rows.iter()
            .any(|r| r["id"] == MIC && r["name"] == "Microphone"),
        "{globals}"
    );
    let list = c.ok("scene.list", json!({}));
    let scenes: Vec<(u64, String)> = list["scenes"]
        .as_array()
        .unwrap_or_else(|| panic!("scenes: {list}"))
        .iter()
        .map(|s| {
            (
                s["id"].as_u64().unwrap(),
                s["name"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    let names: Vec<&str> = scenes.iter().map(|(_, n)| n.as_str()).collect();
    for wanted in ["Camera", "Screen", "Screen and camera"] {
        assert!(names.contains(&wanted), "{wanted} in {names:?}");
    }
    assert!(
        !names.contains(&"Global"),
        "the global scene is not listed: {names:?}"
    );
    for (id, name) in &scenes {
        c.ok("scene.switch", json!({"scene": id, "kind": "cut"}));
        let now = c.ok("scene.list", json!({}));
        assert_eq!(now["program"], *id, "{name}: {now}");
        let check = c.ok("voice_check.status", json!({}));
        let offered = check["sources"].as_array().expect("voice check sources");
        assert!(
            offered.iter().any(|s| s["source"] == MIC),
            "{name}: the global microphone is offered: {check}"
        );
    }
}

/// Removing a scene deletes the sources it leaves placed nowhere (ADR-0260), and undo
/// brings them back; sources other scenes place stay. Before, they stayed placed
/// nowhere and "Add existing source" offered them (owner, 2026-12-16: many windows no
/// scene had, which added a "Window closed" picture).
#[test]
fn removing_a_scene_deletes_the_sources_it_leaves_placed_nowhere() {
    let clock = TestClock::new();
    let Some((_host, updates, _api, mut c)) = start(&clock) else {
        return;
    };
    let list = c.ok("scene.list", json!({}));
    let scenes = list["scenes"].as_array().expect("scenes");
    let count = scenes.len();
    let removed = scenes
        .iter()
        .find(|s| s["name"] == "Window and overlay")
        .unwrap_or_else(|| panic!("the window scene: {list}"))["id"]
        .clone();
    let answer = c.ok("scene.remove", json!({"scene": removed}));
    // The fixture's window scene places sources 6, 7 and 8, and only it does.
    assert_eq!(answer["deleted_sources"], json!([6, 7, 8]), "{answer}");
    let wait = |want: usize| {
        let deadline = Instant::now() + LIMIT;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match updates.recv_timeout(left).expect("the scene list") {
                Update::Scenes(l) if l.scenes.len() == want => break l,
                _ => {}
            }
        }
    };
    let list = wait(count - 1);
    let has = |l: &rbs_studio_host::studio_host::SceneList, raw: u32| {
        l.sources
            .iter()
            .find(|s| s.id.get() == raw)
            .map(|s| s.placed)
    };
    for raw in [6, 7, 8] {
        assert_eq!(has(&list, raw), None, "source {raw} is deleted");
    }
    // The camera is in other scenes; the global microphone in the global scene.
    assert_eq!(has(&list, 1), Some(true), "the camera stays");
    assert_eq!(
        has(&list, MIC as u32),
        Some(true),
        "the global microphone stays"
    );
    c.ok("edit.undo", json!({}));
    let list = wait(count);
    for raw in [6, 7, 8] {
        assert_eq!(has(&list, raw), Some(true), "undo brings source {raw} back");
    }
}
