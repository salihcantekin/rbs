//! Video filters and the sync offset through the control API and the host (ADR-0062,
//! protocol 1.8): the catalogue, adding, patching, moving, turning off and removing
//! filters, the refusals, and the sync offset of a source with sound. In-memory
//! transport, reference adapters, an engine on a `TestClock`; waits end when the answer
//! arrives, with a bound only as a hang guard (ADR-0032). Needs a GPU adapter
//! (software is fine); skipped without one unless `RBS_REQUIRE_GPU` is set.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

use rbs_api::request::ClientInfo;
use rbs_api::session::ServerConfig;
use rbs_api::thread::ApiOptions;
use rbs_api::transport::{CloseReason, ConnectionHandle, ConnectionSender, PeerInfo, SendError};
use rbs_api::{ApiServer, TokenStore};
use rbs_audio_io_test::TestAudioBackend;
use rbs_capture_test::TestCaptureFactory;
use rbs_core::time::TestClock;
use rbs_engine::{Engine, EngineConfig};
use rbs_filters::{Value as FilterValue, Values};
use rbs_gpu::GpuContext;
use rbs_record::RecordAdapters;
use rbs_scene::model::SourceId;
use rbs_studio_host::studio_host::{Command, HostConfig, SourceRow, StudioHost, Update};
use serde_json::{Value, json};

/// Hang guard only.
const LIMIT: Duration = Duration::from_secs(20);

fn gpu() -> Option<Arc<GpuContext>> {
    crate::gpu()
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

pub(crate) struct Client {
    handle: ConnectionHandle,
    rx: Receiver<Value>,
    next: i64,
    events: Vec<Value>,
}

impl Client {
    /// Calls a method and returns its answer; events that arrive meanwhile are kept.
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
            self.events.push(v);
        }
    }

    /// The next event of `topic` with data accepted by `ok`.
    pub(crate) fn event(&mut self, topic: &str, ok: impl Fn(&Value) -> bool) -> Value {
        if let Some(i) = self
            .events
            .iter()
            .position(|e| e["params"]["topic"] == topic && ok(&e["params"]["data"]))
        {
            return self.events.remove(i);
        }
        loop {
            let v = self.rx.recv_timeout(LIMIT).expect("an event");
            if v["params"]["topic"] == topic && ok(&v["params"]["data"]) {
                return v;
            }
        }
    }
}

pub(crate) fn next<T>(rx: &Receiver<Update>, mut pick: impl FnMut(Update) -> Option<T>) -> T {
    let deadline = std::time::Instant::now() + LIMIT;
    loop {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        if let Some(t) = pick(rx.recv_timeout(left).expect("the host answered")) {
            return t;
        }
    }
}

pub(crate) fn start() -> Option<(StudioHost, Receiver<Update>, ApiServer, Client)> {
    start_with_input(None)
}

fn start_with_input(
    input: Option<rbs_input::InputMonitor>,
) -> Option<(StudioHost, Receiver<Update>, ApiServer, Client)> {
    start_full(input, TokenStore::new(), |_| None, None)
}

/// A studio whose control API accepts `store`'s tokens and answers `tokens.*` with
/// what `tokens` makes from the running server, with `foreground` as its foreground
/// watch.
pub(crate) fn start_full(
    input: Option<rbs_input::InputMonitor>,
    store: TokenStore,
    tokens: impl FnOnce(&ApiServer) -> Option<rbs_studio_host::api_tokens::ApiTokens>,
    foreground: Option<Arc<dyn rbs_input::ForegroundWatch>>,
) -> Option<(StudioHost, Receiver<Update>, ApiServer, Client)> {
    let capture = Arc::new(TestCaptureFactory::new());
    start_capturing(input, store, tokens, foreground, capture)
}

/// [`start_full`] with `capture` as the capture adapter, so a test can see what the
/// sources asked it for.
pub(crate) fn start_capturing(
    input: Option<rbs_input::InputMonitor>,
    store: TokenStore,
    tokens: impl FnOnce(&ApiServer) -> Option<rbs_studio_host::api_tokens::ApiTokens>,
    foreground: Option<Arc<dyn rbs_input::ForegroundWatch>>,
    capture: Arc<TestCaptureFactory>,
) -> Option<(StudioHost, Receiver<Update>, ApiServer, Client)> {
    start_edited(input, store, tokens, foreground, capture, |_| {})
}

/// [`start_capturing`] with `edit` applied to the host's configuration last.
pub(crate) fn start_edited(
    input: Option<rbs_input::InputMonitor>,
    store: TokenStore,
    tokens: impl FnOnce(&ApiServer) -> Option<rbs_studio_host::api_tokens::ApiTokens>,
    foreground: Option<Arc<dyn rbs_input::ForegroundWatch>>,
    capture: Arc<TestCaptureFactory>,
    edit: impl FnOnce(&mut HostConfig),
) -> Option<(StudioHost, Receiver<Update>, ApiServer, Client)> {
    let gpu = gpu()?;
    let (tx, updates) = mpsc::channel();
    let mut config = HostConfig::desktop();
    config.preview = None;
    config.foreground = foreground;
    edit(&mut config);
    let host = StudioHost::spawn(
        config,
        || {
            let mut a = RecordAdapters::new();
            a.sources.register_capture(capture).unwrap();
            a.sources
                .register_audio(Arc::new(TestAudioBackend::new()))
                .unwrap();
            if let Some(m) = input {
                a.sources.set_input(m);
            }
            (a, Vec::new())
        },
        move || Ok(gpu),
        || {
            Engine::with_clock(
                Arc::new(TestClock::new()),
                EngineConfig::default().swap_timeout(LIMIT),
            )
        },
        crate::watch::forward(tx),
    )
    .unwrap();
    next(&updates, |u| match u {
        Update::Started { .. } => Some(()),
        Update::Failed(e) => panic!("{e}"),
        _ => None,
    });
    let server = ServerConfig::new(ClientInfo::new("rbs", "test")).unwrap();
    let (api, endpoint) =
        ApiServer::start(server, store, ApiOptions::new(host.api_waker())).unwrap();
    host.attach_api(endpoint, tokens(&api));
    let c = connect(&api);
    Some((host, updates, api, c))
}

/// A same-user IPC client of `api` that has said hello.
pub(crate) fn connect(api: &ApiServer) -> Client {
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
    let hello = c.call(
        "session.hello",
        json!({"protocols": ["1.8"], "client": {"name": "test", "version": "1"}}),
    );
    assert_eq!(
        hello["result"]["protocol"],
        rbs_api::session::PROTOCOL_VERSION,
        "{hello}"
    );
    c
}

pub(crate) fn ok(answer: &Value) -> &Value {
    assert!(answer.get("error").is_none(), "{answer}");
    &answer["result"]
}

pub(crate) fn kind(answer: &Value) -> &Value {
    &answer["error"]["data"]["kind"]
}

/// Adds a source of `kind` with its first target and returns its id.
pub(crate) fn add(c: &mut Client, kind: &str, name: &str) -> u64 {
    let targets = c.call("source.targets", json!({"kind": kind}));
    let t = &ok(&targets)["targets"][0];
    let added = c.call(
        "source.add",
        json!({"kind": kind, "adapter": t["adapter"], "target": t["target"], "name": name}),
    );
    ok(&added)["source"].as_u64().unwrap()
}

fn sources(c: &mut Client) -> Vec<Value> {
    ok(&c.call("source.list", json!({})))["data"]
        .as_array()
        .unwrap()
        .clone()
}

fn filters_of(c: &mut Client, source: u64) -> Vec<Value> {
    // Absent when the chain is empty.
    let row = sources(c).into_iter().find(|s| s["id"] == source).unwrap();
    row["filters"].as_array().cloned().unwrap_or_default()
}

#[test]
fn filters_are_listed_added_patched_moved_and_removed() {
    let Some((_host, _updates, _api, mut c)) = start() else {
        return;
    };
    let types = c.call("filter.types", json!({}));
    let types = ok(&types)["types"].as_array().unwrap().clone();
    let ids: Vec<_> = types.iter().map(|t| t["type"].as_str().unwrap()).collect();
    assert_eq!(
        ids,
        [
            "org.rbs.filter.color-correction",
            "org.rbs.filter.chroma-key",
            "org.rbs.filter.blur",
            "org.rbs.filter.sharpen"
        ]
    );
    let key = &types[1]["fields"][0];
    assert_eq!(key["kind"], "color");
    assert_eq!(key["default"], "#00ff00");

    let screen = add(&mut c, "screen", "Screen");
    ok(&c.call("events.subscribe", json!({"topics": ["source.changed"]})));
    let blur = c.call(
        "filter.add",
        json!({"source": screen, "type": "org.rbs.filter.blur", "settings": {"radius": 12}}),
    );
    let blur = ok(&blur)["filter"].as_u64().unwrap();
    let cc = c.call(
        "filter.add",
        json!({"source": screen, "type": "org.rbs.filter.color-correction"}),
    );
    let cc = ok(&cc)["filter"].as_u64().unwrap();
    // Subscribers see the chain change.
    c.event("source.changed", |d| {
        d[0]["filters"].as_array().is_some_and(|f| f.len() == 2)
    });
    let rows = filters_of(&mut c, screen);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["id"], blur);
    assert_eq!(rows[0]["settings"]["radius"], 12.0);
    assert_eq!(rows[1]["settings"]["saturation"], 1.0);

    // A patch changes only what it sends.
    ok(&c.call(
        "filter.set_settings",
        json!({"filter": cc, "settings": {"brightness": 0.25}}),
    ));
    let rows = filters_of(&mut c, screen);
    assert_eq!(rows[1]["settings"]["brightness"], 0.25);
    assert_eq!(rows[1]["settings"]["saturation"], 1.0);
    assert_eq!(rows[1]["settings"]["gamma"], 1.0);

    ok(&c.call("filter.move", json!({"filter": cc, "index": 0})));
    ok(&c.call(
        "filter.set_enabled",
        json!({"filter": blur, "enabled": false}),
    ));
    let rows = filters_of(&mut c, screen);
    assert_eq!(rows[0]["id"], cc);
    assert_eq!(rows[1]["enabled"], false);

    for (method, params, want) in [
        (
            "filter.add",
            json!({"source": screen, "type": "org.rbs.filter.none"}),
            "invalid_params",
        ),
        (
            "filter.add",
            json!({"source": 999, "type": "org.rbs.filter.blur"}),
            "not_found",
        ),
        (
            "filter.set_settings",
            json!({"filter": blur, "settings": {"radius": 500}}),
            "invalid_params",
        ),
        (
            "filter.set_settings",
            json!({"filter": blur, "settings": {"strength": 1}}),
            "invalid_params",
        ),
        (
            "filter.set_settings",
            json!({"filter": cc, "settings": {"brightness": "#ffffff"}}),
            "invalid_params",
        ),
        (
            "filter.move",
            json!({"filter": cc, "index": 5}),
            "invalid_params",
        ),
        ("filter.remove", json!({"filter": 999}), "not_found"),
    ] {
        let bad = c.call(method, params.clone());
        assert_eq!(kind(&bad), want, "{method} {params}: {bad}");
    }
    // A refused patch changed nothing.
    assert_eq!(filters_of(&mut c, screen)[1]["settings"]["radius"], 12.0);

    ok(&c.call("filter.remove", json!({"filter": blur})));
    ok(&c.call("filter.remove", json!({"filter": cc})));
    assert!(filters_of(&mut c, screen).is_empty());
}

#[test]
fn the_sync_offset_is_set_on_sources_with_sound_only() {
    let Some((_host, _updates, _api, mut c)) = start() else {
        return;
    };
    let mic = add(&mut c, "audio_input", "Mic");
    let screen = add(&mut c, "screen", "Screen");
    ok(&c.call(
        "source.set_sync_offset",
        json!({"source": mic, "offset_ms": -120}),
    ));
    let row = sources(&mut c)
        .into_iter()
        .find(|s| s["id"] == mic)
        .unwrap();
    assert_eq!(row["sync_offset_ms"], -120);

    for (params, want) in [
        (json!({"source": mic, "offset_ms": 201}), "invalid_params"),
        (json!({"source": screen, "offset_ms": 10}), "invalid_params"),
        (json!({"source": 999, "offset_ms": 10}), "not_found"),
    ] {
        let bad = c.call("source.set_sync_offset", params.clone());
        assert_eq!(kind(&bad), want, "{params}: {bad}");
    }
    // A microphone has no picture to filter.
    let bad = c.call(
        "filter.add",
        json!({"source": mic, "type": "org.rbs.filter.blur"}),
    );
    assert_eq!(kind(&bad), "invalid_params", "{bad}");
}

#[test]
fn audio_filters_are_listed_by_domain_and_edited_on_sound_sources_only() {
    let Some((_host, _updates, _api, mut c)) = start() else {
        return;
    };
    // The default domain is video: what a 1.15 client always saw.
    let video = c.call("filter.types", json!({}));
    assert!(
        ok(&video)["types"]
            .as_array()
            .unwrap()
            .iter()
            .all(|t| t["domain"] == "video")
    );
    // No input monitor in this host: the pointer types are not offered.
    assert!(
        ok(&video)["types"]
            .as_array()
            .unwrap()
            .iter()
            .all(
                |t| t["type"] != rbs_filters::CLICK_RINGS && t["type"] != rbs_filters::POINTER_HALO
            )
    );
    let audio = c.call("filter.types", json!({"domain": "audio"}));
    let types = ok(&audio)["types"].as_array().unwrap().clone();
    let ids: Vec<_> = types.iter().map(|t| t["type"].as_str().unwrap()).collect();
    assert_eq!(
        ids,
        [
            "org.rbs.audio-filter.gain",
            "org.rbs.audio-filter.noise-gate",
            "org.rbs.audio-filter.ducker",
            "org.rbs.audio-filter.noise-suppression",
            "org.rbs.audio-filter.compressor",
            "org.rbs.audio-filter.limiter",
            "org.rbs.audio-filter.equaliser",
            "org.rbs.audio-filter.leveler"
        ]
    );
    let attack = types[1]["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["key"] == "attack")
        .unwrap();
    assert_eq!(attack["curve"], "log");
    assert_eq!(attack["unit"], "ms");
    assert!(attack["help"].as_str().is_some_and(|h| !h.is_empty()));
    let all = c.call("filter.types", json!({"domain": "all"}));
    assert_eq!(ok(&all)["types"].as_array().unwrap().len(), 12);

    let mic = add(&mut c, "audio_input", "Mic");
    let screen = add(&mut c, "screen", "Screen");
    let gain = c.call(
        "filter.add",
        json!({"source": mic, "type": "org.rbs.audio-filter.gain", "settings": {"gain": 6}}),
    );
    let gain = ok(&gain)["filter"].as_u64().unwrap();
    let rows = filters_of(&mut c, mic);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["type"], "org.rbs.audio-filter.gain");
    assert_eq!(rows[0]["settings"]["gain"], 6.0);
    ok(&c.call(
        "filter.set_settings",
        json!({"filter": gain, "settings": {"gain": -3.5}}),
    ));
    assert_eq!(filters_of(&mut c, mic)[0]["settings"]["gain"], -3.5);

    // The wrong domain is refused in both directions; ranges are checked.
    for (params, want) in [
        (
            json!({"source": screen, "type": "org.rbs.audio-filter.gain"}),
            "invalid_params",
        ),
        (
            json!({"source": mic, "type": "org.rbs.filter.blur"}),
            "invalid_params",
        ),
        (
            json!({"source": mic, "type": "org.rbs.audio-filter.gain", "settings": {"gain": 31}}),
            "invalid_params",
        ),
    ] {
        let bad = c.call("filter.add", params.clone());
        assert_eq!(kind(&bad), want, "{params}: {bad}");
    }
    ok(&c.call("filter.remove", json!({"filter": gain})));
    assert!(filters_of(&mut c, mic).is_empty());
}

#[test]
fn filter_latency_and_input_counters_are_reported() {
    // Protocol 1.77 (ADR-0130 decision 9).
    let Some((_host, _updates, _api, mut c)) = start() else {
        return;
    };
    let audio = c.call("filter.types", json!({"domain": "all"}));
    let types = ok(&audio)["types"].as_array().unwrap().clone();
    let latency = |id: &str| {
        types
            .iter()
            .find(|t| t["type"] == id)
            .map(|t| t.get("latency_ms").cloned())
            .unwrap()
    };
    // 96 frames at 48 kHz: 2 ms; a zero-latency audio type says 0; video types have none.
    assert_eq!(latency("org.rbs.audio-filter.limiter"), Some(json!(2.0)));
    assert_eq!(latency("org.rbs.audio-filter.gain"), Some(json!(0.0)));
    // RNNoise frames of 480 at the default 480-frame blocks: 10 ms.
    assert_eq!(
        latency("org.rbs.audio-filter.noise-suppression"),
        Some(json!(10.0))
    );
    assert_eq!(latency("org.rbs.filter.blur"), None);

    let mic = add(&mut c, "audio_input", "Mic");
    ok(&c.call(
        "source.set_sync_offset",
        json!({"source": mic, "offset_ms": 40}),
    ));
    let row = |c: &mut Client| sources(c).into_iter().find(|s| s["id"] == mic).unwrap();
    let before = row(&mut c);
    assert!(before.get("filter_latency_ms").is_none(), "{before}");
    assert_eq!(before["effective_offset_ms"], 40.0, "{before}");
    assert!(before.get("uncompensated_ms").is_none(), "{before}");

    let limiter = c.call(
        "filter.add",
        json!({"source": mic, "type": "org.rbs.audio-filter.limiter"}),
    );
    let limiter = ok(&limiter)["filter"].as_u64().unwrap();
    let after = row(&mut c);
    // Compensated: the program still hears the mic at its stored offset.
    assert_eq!(after["filter_latency_ms"], 2.0, "{after}");
    assert_eq!(after["effective_offset_ms"], 40.0, "{after}");
    assert!(after.get("uncompensated_ms").is_none(), "{after}");
    assert_eq!(after["sync_offset_ms"], 40, "{after}");

    // A disabled filter is Standby and adds nothing.
    ok(&c.call(
        "filter.set_enabled",
        json!({"filter": limiter, "enabled": false}),
    ));
    let off = row(&mut c);
    assert!(off.get("filter_latency_ms").is_none(), "{off}");
    // A running input reports its counters in `source.list` only.
    if after.get("input_resyncs").is_some() {
        assert!(after["input_late_frames"].is_u64(), "{after}");
    }
}

#[test]
fn a_ducker_takes_a_sound_source_as_its_key() {
    let Some((_host, _updates, _api, mut c)) = start() else {
        return;
    };
    let audio = c.call("filter.types", json!({"domain": "audio"}));
    let types = ok(&audio)["types"].as_array().unwrap().clone();
    let ducker = types
        .iter()
        .find(|t| t["type"] == "org.rbs.audio-filter.ducker")
        .unwrap();
    let key = ducker["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["key"] == "key_source")
        .unwrap();
    assert_eq!(key["kind"], "source");
    assert!(key["default"].is_null());

    let voice = add(&mut c, "audio_input", "Voice");
    let music = add(&mut c, "audio_input", "Music");
    let screen = add(&mut c, "screen", "Screen");
    let added = c.call(
        "filter.add",
        json!({"source": music, "type": "org.rbs.audio-filter.ducker",
               "settings": {"key_source": voice, "amount": 18}}),
    );
    let duck = ok(&added)["filter"].as_u64().unwrap();
    let rows = filters_of(&mut c, music);
    assert_eq!(rows[0]["settings"]["key_source"], voice);
    assert_eq!(rows[0]["settings"]["amount"], 18.0);

    // Unknown, own and picture sources cannot be the key.
    for (id, want) in [
        (json!(9999), "not_found"),
        (json!(music), "invalid_params"),
        (json!(screen), "invalid_params"),
    ] {
        let bad = c.call(
            "filter.set_settings",
            json!({"filter": duck, "settings": {"key_source": id}}),
        );
        assert_eq!(kind(&bad), want, "{id}: {bad}");
    }
    // null clears the key.
    ok(&c.call(
        "filter.set_settings",
        json!({"filter": duck, "settings": {"key_source": null}}),
    ));
    let rows = filters_of(&mut c, music);
    assert!(
        rows[0]["settings"]
            .get("key_source")
            .is_none_or(|v| v.is_null())
    );
}

#[test]
fn the_properties_tabs_commands_edit_filters_and_the_sync_offset() {
    let Some((host, updates, _api, mut c)) = start() else {
        return;
    };
    let screen = add(&mut c, "screen", "Screen") as u32;
    let mic = add(&mut c, "audio_input", "Mic") as u32;
    let screen = SourceId::from_raw(screen);
    let rows = |pick: &dyn Fn(&[SourceRow]) -> bool| {
        next(&updates, |u| match u {
            Update::Sources(rows) if pick(&rows) => Some(rows),
            _ => None,
        })
    };
    let chain = |rows: &[SourceRow]| {
        rows.iter()
            .find(|r| r.id == screen)
            .map(|r| r.filters.clone())
            .unwrap_or_default()
    };

    host.send(Command::Api {
        call: Box::new(rbs_api::Command::FilterAdd(rbs_api::request::AddFilter {
            source: Some(screen.get()),
            bus: None,
            type_id: "org.rbs.filter.sharpen".into(),
            settings: None,
        })),
        reply: rbs_studio_host::studio_host::ApiReply::Shown,
    });
    let got = rows(&|r| chain(r).len() == 1);
    let filter = chain(&got)[0].id;
    let ty = rbs_filters::registry()
        .find("org.rbs.filter.sharpen")
        .unwrap();

    // A drag shows values without storing them; the release stores them.
    let dragged = Values::from_pairs(ty, [("amount", FilterValue::Number(1.5))]).unwrap();
    host.send(Command::PreviewFilter {
        filter,
        values: dragged,
    });
    host.send(Command::RestoreFilter(filter));
    host.send(Command::Api {
        call: Box::new(rbs_api::Command::FilterSetSettings(
            rbs_api::request::SetFilterSettings {
                filter: filter.get(),
                settings: rbs_studio_host::studio_host::filters::api_settings(
                    &rbs_studio_host::studio_host::filters::AnyFilter::find(
                        "org.rbs.filter.sharpen",
                    )
                    .unwrap(),
                    &dragged,
                ),
            },
        )),
        reply: rbs_studio_host::studio_host::ApiReply::Shown,
    });
    let got = rows(&|r| chain(r).first().and_then(|f| f.values) == Some(dragged));
    assert_eq!(chain(&got)[0].name, "Sharpen");

    host.send(Command::Api {
        call: Box::new(rbs_api::Command::FilterSetEnabled(
            rbs_api::request::SetFilterEnabled {
                filter: filter.get(),
                enabled: false,
            },
        )),
        reply: rbs_studio_host::studio_host::ApiReply::Shown,
    });
    rows(&|r| chain(r).first().is_some_and(|f| !f.enabled));
    host.send(Command::Api {
        call: Box::new(rbs_api::Command::FilterRemove(
            rbs_api::request::FilterRef {
                filter: filter.get(),
            },
        )),
        reply: rbs_studio_host::studio_host::ApiReply::Shown,
    });
    rows(&|r| chain(r).is_empty());

    host.send(Command::Api {
        call: Box::new(rbs_api::Command::SourceSetSyncOffset(
            rbs_api::request::SetSourceSyncOffset {
                source: mic,
                offset_ms: 80,
            },
        )),
        reply: rbs_studio_host::studio_host::ApiReply::Shown,
    });
    rows(&|r| {
        r.iter()
            .any(|s| s.id.get() == mic && s.audio.sync_offset_ms == 80)
    });
}

#[test]
fn looks_and_sample_pictures_from_the_library_are_one_undo_step_each() {
    let Some((host, updates, _api, mut c)) = start() else {
        return;
    };
    let screen = SourceId::from_raw(add(&mut c, "screen", "Screen") as u32);
    let rows = |pick: &dyn Fn(&[SourceRow]) -> bool| {
        next(&updates, |u| match u {
            Update::Sources(rows) if pick(&rows) => Some(rows),
            _ => None,
        })
    };
    let chain = |rows: &[SourceRow], id: SourceId| {
        rows.iter()
            .find(|r| r.id == id)
            .map(|r| r.filters.clone())
            .unwrap_or_default()
    };

    // A sample background is an image source below everything (rows list the top first).
    host.send(Command::AddSample {
        sample: "aurora".into(),
    });
    let got = rows(&|r| r.len() == 2);
    assert_eq!(got.last().unwrap().name, "Aurora");
    assert_eq!(
        got.last().unwrap().kind,
        Some(rbs_studio_host::studio_host::SourceKind::Image)
    );
    host.send(Command::AddSample {
        sample: "frame-thin".into(),
    });
    let got = rows(&|r| r.len() == 3);
    assert_eq!(
        got.first().unwrap().name,
        "Thin frame",
        "a frame goes on top"
    );
    assert_eq!(
        got.first().unwrap().kind,
        Some(rbs_studio_host::studio_host::SourceKind::Color),
        "a plain frame is a colour with a border, so its thickness stays editable"
    );
    assert_eq!(
        got.first()
            .unwrap()
            .layout
            .unwrap()
            .style
            .border
            .unwrap()
            .width,
        4.0
    );
    host.send(Command::AddSample {
        sample: "no-such-sample".into(),
    });
    host.send(Command::ApplyLook {
        source: screen,
        item: None,
        look: "builtin:no-such-look".into(),
    });

    // A colour look adds a colour correction; the same kind of look replaces it.
    host.send(Command::ApplyLook {
        source: screen,
        item: None,
        look: "builtin:warm".into(),
    });
    let got = rows(&|r| chain(r, screen).len() == 1);
    let warm = chain(&got, screen)[0].clone();
    assert_eq!(warm.type_id, "org.rbs.filter.color-correction");
    host.send(Command::ApplyLook {
        source: screen,
        item: None,
        look: "builtin:vivid".into(),
    });
    let got = rows(&|r| {
        chain(r, screen)
            .first()
            .is_some_and(|f| f.stored != warm.stored)
    });
    let vivid = chain(&got, screen);
    assert_eq!(vivid.len(), 1, "replaced, not stacked");
    assert_eq!(vivid[0].id, warm.id);

    // A shape look sets the item's style.
    host.send(Command::ApplyLook {
        source: screen,
        item: None,
        look: "builtin:circle".into(),
    });
    rows(&|r| {
        r.iter().any(|s| {
            s.id == screen
                && s.layout
                    .is_some_and(|l| l.style.shape == rbs_scene::model::Shape::Circle)
        })
    });

    // Undo takes the shape look back, then the colour look's change.
    host.send(Command::Api {
        call: Box::new(rbs_api::Command::EditUndo),
        reply: rbs_studio_host::studio_host::ApiReply::QuietIf(rbs_api::ErrorKind::Conflict),
    });
    rows(&|r| {
        r.iter().any(|s| {
            s.id == screen
                && s.layout
                    .is_some_and(|l| l.style.shape != rbs_scene::model::Shape::Circle)
        })
    });
    host.send(Command::Api {
        call: Box::new(rbs_api::Command::EditUndo),
        reply: rbs_studio_host::studio_host::ApiReply::QuietIf(rbs_api::ErrorKind::Conflict),
    });
    let got = rows(&|r| {
        chain(r, screen)
            .first()
            .is_some_and(|f| f.stored == warm.stored)
    });
    assert_eq!(chain(&got, screen).len(), 1);
}

#[test]
fn looks_samples_and_boxes_go_through_the_control_api() {
    let Some((_host, _updates, _api, mut c)) = start() else {
        return;
    };
    let looks = ok(&c.call("look.list", json!({})))["looks"]
        .as_array()
        .unwrap()
        .clone();
    assert!(
        looks
            .iter()
            .any(|l| { l["id"] == "builtin:warm" && l["name"] == "Warm" && l["group"] == "color" })
    );
    assert!(
        looks
            .iter()
            .any(|l| l["id"] == "builtin:circle" && l["group"] == "shape")
    );

    let screen = add(&mut c, "screen", "Screen");
    let voice = add(&mut c, "audio_input", "Voice");

    assert_eq!(
        kind(&c.call("source.add_sample", json!({"sample": "no-such-sample"}))),
        "not_found"
    );
    let background = ok(&c.call("source.add_sample", json!({"sample": "aurora"})))["source"]
        .as_u64()
        .unwrap();
    let rows = sources(&mut c);
    assert_eq!(
        rows.last().unwrap()["id"],
        background,
        "a background is below"
    );
    assert_eq!(rows.last().unwrap()["kind"], "image");
    assert_eq!(rows.last().unwrap()["name"], "Aurora");
    assert!(rows.last().unwrap()["layout"]["scroll"].is_null());
    let animated = ok(&c.call("source.add_sample", json!({"sample": "drift-aurora"})))["source"]
        .as_u64()
        .unwrap();
    let rows = sources(&mut c);
    assert_eq!(
        rows.last().unwrap()["id"],
        animated,
        "an animated background is below"
    );
    assert_eq!(rows.last().unwrap()["name"], "Drifting aurora");
    assert_eq!(rows.last().unwrap()["layout"]["scroll"]["speed"], 48.0);
    assert_eq!(
        rows.last().unwrap()["layout"]["scroll"]["on_return"],
        "continue"
    );
    let frame = ok(&c.call("source.add_sample", json!({"sample": "frame-thin"})))["source"]
        .as_u64()
        .unwrap();
    let rows = sources(&mut c);
    assert_eq!(rows.first().unwrap()["id"], frame, "a frame goes on top");
    assert_eq!(rows.first().unwrap()["name"], "Thin frame");
    assert_eq!(rows.first().unwrap()["kind"], "color");
    assert_eq!(
        rows.first().unwrap()["layout"]["style"]["border"]["width"],
        4.0
    );

    assert_eq!(
        kind(&c.call(
            "look.apply",
            json!({"source": screen, "look": "builtin:no-such-look"})
        )),
        "not_found"
    );
    assert_eq!(
        kind(&c.call(
            "look.apply",
            json!({"source": 9_999_999, "look": "builtin:warm"})
        )),
        "not_found"
    );
    assert_eq!(
        kind(&c.call(
            "look.apply",
            json!({"source": voice, "look": "builtin:warm"})
        )),
        "invalid_params",
    );

    ok(&c.call(
        "look.apply",
        json!({"source": screen, "look": "builtin:warm"}),
    ));
    let warm = filters_of(&mut c, screen);
    assert_eq!(warm.len(), 1);
    assert_eq!(warm[0]["type"], "org.rbs.filter.color-correction");
    let warm_settings = warm[0]["settings"].clone();
    ok(&c.call(
        "look.apply",
        json!({"source": screen, "look": "builtin:vivid"}),
    ));
    let vivid = filters_of(&mut c, screen);
    assert_eq!(vivid.len(), 1, "replaced, not stacked");
    assert_eq!(vivid[0]["id"], warm[0]["id"]);
    assert_ne!(vivid[0]["settings"], warm_settings);
    ok(&c.call(
        "look.apply",
        json!({"source": screen, "look": "builtin:circle"}),
    ));
    let shape = |rows: &[Value]| {
        rows.iter().find(|s| s["id"] == screen).unwrap()["layout"]["style"]["shape"].clone()
    };
    assert_eq!(shape(&sources(&mut c)), "circle");
    ok(&c.call("edit.undo", json!({})));
    assert_ne!(shape(&sources(&mut c)), "circle");

    let before = sources(&mut c)
        .into_iter()
        .find(|s| s["id"] == screen)
        .unwrap()["layout"]["position"]
        .clone();
    let placed = c.call(
        "item.set_box",
        json!({
            "source": screen,
            "position": [12.0, 24.0],
            "size": [320.0, 180.0],
            "gesture": 4,
            "seq": 9
        }),
    );
    assert_eq!(ok(&placed)["seq"].as_u64(), Some(9));
    assert_eq!(ok(&placed)["ok"], true);
    ok(&c.call(
        "item.set_box",
        json!({
            "source": screen,
            "position": [40.0, 24.0],
            "size": [320.0, 180.0],
            "gesture": 4,
            "seq": 10
        }),
    ));
    ok(&c.call("edit.undo", json!({})));
    let row = sources(&mut c)
        .into_iter()
        .find(|s| s["id"] == screen)
        .unwrap();
    assert_eq!(
        row["layout"]["position"], before,
        "one gesture is one undo step"
    );
    assert_eq!(
        kind(&c.call(
            "item.set_box",
            json!({"source": screen, "position": [0.0, 0.0], "size": [0.0, 10.0]})
        )),
        "invalid_params"
    );
    assert_eq!(
        kind(&c.call(
            "item.set_box",
            json!({"source": 9_999_999, "position": [1.0, 1.0], "size": [10.0, 10.0]})
        )),
        "not_found"
    );
}

#[test]
fn a_display_can_capture_the_system_sound_too() {
    let Some((_host, _updates, _api, mut c)) = start() else {
        return;
    };
    let targets = c.call("source.targets", json!({"kind": "screen"}));
    let t = ok(&targets)["targets"][0].clone();
    let added = c.call(
        "source.add",
        json!({"kind": "screen", "adapter": t["adapter"], "target": t["target"],
               "name": "Screen", "with_audio": true}),
    );
    let screen = ok(&added)["source"].as_u64().unwrap();
    let rows = sources(&mut c);
    let sound = rows
        .iter()
        .find(|s| s["companion_of"] == screen)
        .expect("a companion sound");
    assert_eq!(sound["name"], "System sound");
    let sound_id = sound["id"].as_u64().unwrap();

    // One undo step removes both; redo brings both back.
    assert!(ok(&c.call("edit.undo", json!({}))).is_object());
    assert!(
        sources(&mut c)
            .iter()
            .all(|s| s["id"] != screen && s["id"] != sound_id)
    );
    c.call("edit.redo", json!({}));
    assert!(sources(&mut c).iter().any(|s| s["id"] == sound_id));

    // Removing and adding it again by command.
    c.call(
        "source.set_companion_audio",
        json!({"source": screen, "enabled": false}),
    );
    assert!(sources(&mut c).iter().all(|s| s["companion_of"].is_null()));
    c.call(
        "source.set_companion_audio",
        json!({"source": screen, "enabled": true}),
    );
    assert!(sources(&mut c).iter().any(|s| s["companion_of"] == screen));

    // Deleting the picture deletes the sound; a sound source has no companion.
    let voice = add(&mut c, "audio_input", "Voice");
    let bad = c.call(
        "source.set_companion_audio",
        json!({"source": voice, "enabled": true}),
    );
    assert_eq!(kind(&bad), "invalid_params", "{bad}");
    c.call("source.delete", json!({"source": screen}));
    assert!(sources(&mut c).iter().all(|s| s["companion_of"].is_null()));
}

/// A camera lists its sound only when its own microphone is there to add (SC-PC
/// 2026-12-18: every camera said it had sound, and "with its sound" then failed with
/// "No microphone belongs with this camera").
#[test]
fn a_camera_offers_its_sound_only_while_its_microphone_can_be_added() {
    let Some((_host, _updates, _api, mut c)) = start() else {
        return;
    };
    let camera = |c: &mut Client| {
        ok(&c.call("source.targets", json!({"kind": "camera"})))["targets"][0].clone()
    };
    let cam = camera(&mut c);
    assert!(cam["mic"].is_string(), "{cam}");
    assert_eq!(cam["sound"], true, "{cam}");
    let added = c.call(
        "source.add",
        json!({"kind": "camera", "adapter": cam["adapter"], "target": cam["target"],
               "name": "Cam", "with_audio": true}),
    );
    let picture = ok(&added)["source"].as_u64().unwrap();
    assert!(sources(&mut c).iter().any(|s| s["companion_of"] == picture));

    // Its microphone is a source now: the camera lists no sound, and asking for it
    // anyway is refused without adding anything.
    let again = camera(&mut c);
    assert!(again["mic"].is_null(), "{again}");
    assert!(
        again["sound"].is_null() || again["sound"] == false,
        "{again}"
    );
    let before = sources(&mut c);
    let refused = c.call(
        "source.add",
        json!({"kind": "camera", "adapter": again["adapter"], "target": again["target"],
               "name": "Cam 2", "with_audio": true}),
    );
    assert!(refused.get("error").is_some(), "{refused}");
    assert_eq!(sources(&mut c), before);
}

#[test]
fn refused_source_add_with_audio_preserves_history_ids_and_recent_targets() {
    let Some((_host, _updates, _api, mut c)) = start() else {
        return;
    };
    let first_scene = ok(&c.call("scene.add", json!({"name": "Before"})))["scene"]
        .as_u64()
        .unwrap();
    let picture = add(&mut c, "screen", "Before");
    ok(&c.call("edit.undo", json!({})));
    let before = sources(&mut c);
    let targets = ok(&c.call("source.targets", json!({"kind": "audio_input"})))["targets"].clone();
    let target = targets[0].clone();
    for global in [false, true] {
        let response = c.call(
            "source.add",
            json!({"kind": "audio_input", "adapter": target["adapter"], "target": target["target"],
                   "name": "Refused", "with_audio": true, "global": global}),
        );
        assert_eq!(kind(&response), "invalid_params", "{response}");
        assert_eq!(sources(&mut c), before);
        assert_eq!(
            ok(&c.call("source.targets", json!({"kind": "audio_input"})))["targets"],
            targets
        );
    }
    ok(&c.call("edit.redo", json!({})));
    assert!(sources(&mut c).iter().any(|s| s["id"] == picture));
    let next_picture = add(&mut c, "screen", "After");
    assert_eq!(next_picture, picture + 1);
    let next_scene = ok(&c.call("scene.add", json!({"name": "After"})))["scene"]
        .as_u64()
        .unwrap();
    assert_eq!(next_scene, first_scene + 1);
}

#[test]
fn global_picture_and_companion_add_and_undo_together() {
    let Some((_host, _updates, _api, mut c)) = start() else {
        return;
    };
    let target = ok(&c.call("source.targets", json!({"kind": "screen"})))["targets"][0].clone();
    let picture = ok(&c.call(
        "source.add",
        json!({"kind": "screen", "adapter": target["adapter"], "target": target["target"],
               "name": "Global picture", "with_audio": true, "global": true}),
    ))["source"]
        .as_u64()
        .unwrap();
    let globals = |c: &mut Client| {
        ok(&c.call("global.list", json!({})))["sources"]
            .as_array()
            .unwrap()
            .clone()
    };
    let before = globals(&mut c);
    assert_eq!(before.len(), 2);
    assert!(before.iter().any(|r| r["companion_of"] == picture));
    ok(&c.call("edit.undo", json!({})));
    assert!(globals(&mut c).is_empty());
    ok(&c.call("edit.redo", json!({})));
    assert_eq!(globals(&mut c), before);
}

#[test]
fn companion_add_inherits_group_and_refuses_multiple_placements() {
    let Some((_host, _updates, _api, mut c)) = start() else {
        return;
    };
    let picture = add(&mut c, "screen", "Picture");
    let other = add(&mut c, "screen", "Other");
    let scene = ok(&c.call("scene.list", json!({})))["data"]["program"]
        .as_u64()
        .unwrap();
    let rows = |c: &mut Client| {
        ok(&c.call("scene.sources", json!({"scene": scene})))["sources"]
            .as_array()
            .unwrap()
            .clone()
    };
    let before = rows(&mut c);
    let item = |id| {
        before.iter().find(|r| r["id"] == id).unwrap()["item"]
            .as_u64()
            .unwrap()
    };
    let group = ok(&c.call(
        "group.create",
        json!({"scene": scene, "items": [item(picture), item(other)]}),
    ))["group"]
        .as_u64()
        .unwrap();
    ok(&c.call(
        "source.set_companion_audio",
        json!({"source": picture, "enabled": true}),
    ));
    let added = rows(&mut c);
    let sound = added.iter().find(|r| r["companion_of"] == picture).unwrap();
    assert_eq!(sound["group"], group);
    let picture_at = added.iter().position(|r| r["id"] == picture).unwrap();
    let sound_at = added.iter().position(|r| r["id"] == sound["id"]).unwrap();
    assert_eq!(sound_at + 1, picture_at);
    ok(&c.call("edit.undo", json!({})));
    assert!(rows(&mut c).iter().all(|r| r["companion_of"] != picture));
    ok(&c.call("edit.redo", json!({})));
    assert!(
        rows(&mut c)
            .iter()
            .any(|r| r["companion_of"] == picture && r["group"] == group)
    );
    ok(&c.call("edit.undo", json!({})));
    ok(&c.call("item.add", json!({"source": picture, "scene": scene})));
    let before = rows(&mut c);
    let refused = c.call(
        "source.set_companion_audio",
        json!({"source": picture, "enabled": true}),
    );
    assert_eq!(kind(&refused), "conflict", "{refused}");
    assert_eq!(rows(&mut c), before);
    ok(&c.call("edit.undo", json!({})));
    assert_eq!(rows(&mut c).len(), before.len() - 1);
    let another = ok(&c.call("scene.add", json!({"name": "Second"})))["scene"]
        .as_u64()
        .unwrap();
    ok(&c.call("item.add", json!({"source": picture, "scene": another})));
    let refused = c.call(
        "source.set_companion_audio",
        json!({"source": picture, "enabled": true}),
    );
    assert_eq!(kind(&refused), "conflict", "{refused}");
    ok(&c.call("edit.undo", json!({})));
    assert!(
        ok(&c.call("scene.sources", json!({"scene": another})))["sources"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn pointer_filters_stay_first_and_go_only_on_sources_with_a_mapping() {
    let Some((_host, _updates, _api, mut c)) = start() else {
        return;
    };
    let screen = add(&mut c, "screen", "Screen");
    let blur = c.call(
        "filter.add",
        json!({"source": screen, "type": "org.rbs.filter.blur"}),
    );
    let blur = ok(&blur)["filter"].as_u64().unwrap();
    // Added after blur, it goes before it.
    let rings = c.call(
        "filter.add",
        json!({"source": screen, "type": rbs_filters::CLICK_RINGS}),
    );
    let rings = ok(&rings)["filter"].as_u64().unwrap();
    let order = |c: &mut Client| -> Vec<Value> {
        filters_of(c, screen)
            .iter()
            .map(|f| f["id"].clone())
            .collect()
    };
    assert_eq!(order(&mut c), [json!(rings), json!(blur)]);
    // Neither can move past the other: refused with the reason.
    for (filter, index) in [(rings, 1), (blur, 0)] {
        let moved = c.call("filter.move", json!({"filter": filter, "index": index}));
        assert_eq!(kind(&moved), "invalid_params", "{moved}");
    }
    assert_eq!(order(&mut c), [json!(rings), json!(blur)]);
    // One undo removes the added filter and its move together.
    ok(&c.call("edit.undo", json!({})));
    assert_eq!(order(&mut c), [json!(blur)]);

    // A camera publishes no picture mapping.
    let cam = add(&mut c, "camera", "Camera");
    let refused = c.call(
        "filter.add",
        json!({"source": cam, "type": rbs_filters::CLICK_RINGS}),
    );
    assert_eq!(kind(&refused), "invalid_params", "{refused}");
}

#[test]
fn pointer_zoom_is_the_last_pointer_filter_one_per_source_and_its_toggle_is_live() {
    let Some((_host, _updates, _api, mut c)) = start() else {
        return;
    };
    let screen = add(&mut c, "screen", "Screen");
    let add_filter = |c: &mut Client, ty: &str| {
        let r = c.call("filter.add", json!({"source": screen, "type": ty}));
        ok(&r)["filter"].as_u64().unwrap()
    };
    let blur = add_filter(&mut c, "org.rbs.filter.blur");
    let zoom = add_filter(&mut c, rbs_filters::POINTER_ZOOM);
    let rings = add_filter(&mut c, rbs_filters::CLICK_RINGS);
    let order = |c: &mut Client| -> Vec<Value> {
        filters_of(c, screen)
            .iter()
            .map(|f| f["id"].clone())
            .collect()
    };
    // Drawing pointer filters, then the zoom, then the rest.
    assert_eq!(order(&mut c), [json!(rings), json!(zoom), json!(blur)]);
    // A second zoom is refused, with the reason.
    let second = c.call(
        "filter.add",
        json!({"source": screen, "type": rbs_filters::POINTER_ZOOM}),
    );
    assert_eq!(kind(&second), "invalid_params", "{second}");
    assert!(second.to_string().contains("one Pointer zoom"), "{second}");
    // The zoom cannot move before the rings, nor the rings after the zoom.
    for (filter, index) in [(zoom, 0), (rings, 1), (blur, 1)] {
        let moved = c.call("filter.move", json!({"filter": filter, "index": index}));
        assert_eq!(kind(&moved), "invalid_params", "{moved}");
    }
    assert_eq!(order(&mut c), [json!(rings), json!(zoom), json!(blur)]);

    // `filter.types` marks the toggle live; `set_settings` refuses it; the flip works,
    // is shown in the rows, is no undo step and flips back without a value.
    let answer = c.call("filter.types", json!({"domain": "video"}));
    let types = ok(&answer);
    let field = types["types"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["type"] == rbs_filters::POINTER_ZOOM)
        .map(|t| t["fields"][0].clone());
    // The host serves the pointer here, or the type would not be offered.
    if let Some(field) = field {
        assert_eq!(field["key"], "zoomed");
        assert_eq!(field["live"], true);
    }
    let patch = c.call(
        "filter.set_settings",
        json!({"filter": zoom, "settings": {"zoomed": true}}),
    );
    assert_eq!(kind(&patch), "invalid_params", "{patch}");
    let zoomed = |c: &mut Client| {
        filters_of(c, screen)
            .iter()
            .find(|f| f["id"] == zoom)
            .map(|f| f["settings"]["zoomed"].clone())
            .unwrap()
    };
    assert_eq!(zoomed(&mut c), json!(false));
    ok(&c.call("filter.flip_live", json!({"filter": zoom, "key": "zoomed"})));
    assert_eq!(zoomed(&mut c), json!(true));
    // A full write of another setting leaves the live value alone, and an undo of it
    // neither flips the zoom nor conflicts.
    ok(&c.call(
        "filter.set_settings",
        json!({"filter": zoom, "settings": {"zoom": 3.0}}),
    ));
    assert_eq!(zoomed(&mut c), json!(true));
    ok(&c.call("edit.undo", json!({})));
    assert_eq!(zoomed(&mut c), json!(true));
    ok(&c.call(
        "filter.flip_live",
        json!({"filter": zoom, "key": "zoomed", "value": false}),
    ));
    assert_eq!(zoomed(&mut c), json!(false));
    let bad = c.call("filter.flip_live", json!({"filter": zoom, "key": "zoom"}));
    assert_eq!(kind(&bad), "invalid_params", "{bad}");
    let gone = c.call("filter.flip_live", json!({"filter": 9999, "key": "zoomed"}));
    assert_eq!(kind(&gone), "not_found", "{gone}");
}

/// An input backend whose Input monitoring was not asked yet; asking counts and
/// refuses (a grant on macOS applies only after a restart).
struct Unasked(Arc<std::sync::atomic::AtomicU32>);

impl rbs_input::InputBackend for Unasked {
    fn name(&self) -> &'static str {
        "unasked"
    }
    fn capabilities(&self) -> rbs_core::capability::CapabilitySet {
        use rbs_core::capability::{CapabilitySet, CapabilityValue::Flag};
        use rbs_input::caps;
        CapabilitySet::new()
            .with(caps::POINTER, Flag(true))
            .with(caps::BUTTONS, Flag(true))
            .with(caps::PERMISSION, Flag(true))
            .with(caps::PERMISSION_PROMPT, Flag(true))
            .with(caps::PERMISSION_RESTART, Flag(true))
    }
    fn start(
        &self,
        _: rbs_input::EventMask,
        _: rbs_input::InputSink,
    ) -> Result<Box<dyn rbs_input::RunningInput>, rbs_input::InputError> {
        Err(rbs_input::InputError::PermissionDenied)
    }
    fn permission(&self) -> rbs_input::Permission {
        if self.0.load(std::sync::atomic::Ordering::Acquire) == 0 {
            rbs_input::Permission::NotDetermined
        } else {
            rbs_input::Permission::Denied
        }
    }
    fn request_permission(&self) -> rbs_input::Permission {
        self.0.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        rbs_input::Permission::Denied
    }
}

#[test]
fn the_first_pointer_filter_from_the_window_asks_for_input_monitoring_once() {
    use rbs_sources::permissions::{PermissionKind, PermissionStatus};
    let asked = Arc::new(std::sync::atomic::AtomicU32::new(0));
    let monitor = rbs_input::InputMonitor::new(Box::new(Unasked(Arc::clone(&asked))));
    let Some((host, updates, _api, mut c)) = start_with_input(Some(monitor)) else {
        return;
    };
    let screen = add(&mut c, "screen", "Screen");
    let add_rings = || {
        crate::window_call(rbs_api::Command::FilterAdd(rbs_api::request::AddFilter {
            source: Some(screen as u32),
            bus: None,
            type_id: rbs_filters::CLICK_RINGS.to_owned(),
            settings: None,
        }))
    };
    host.send(add_rings());
    // The answer comes back as the statuses: refused, the grant needs a restart.
    next(&updates, |u| match u {
        Update::Permissions {
            rows,
            waiting: None,
        } => rows
            .iter()
            .find(|(k, i)| {
                *k == PermissionKind::InputMonitoring && i.status == PermissionStatus::Blocked
            })
            .map(|(_, i)| assert!(i.restart)),
        _ => None,
    });
    // The filter is added whatever the answer, and a second one asks nothing.
    let count = |c: &mut Client| filters_of(c, screen).len();
    while count(&mut c) < 1 {
        next(&updates, |u| matches!(u, Update::Sources(_)).then_some(()));
    }
    host.send(add_rings());
    while count(&mut c) < 2 {
        next(&updates, |u| matches!(u, Update::Sources(_)).then_some(()));
    }
    assert_eq!(asked.load(std::sync::atomic::Ordering::Acquire), 1);
}
