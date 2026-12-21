//! SRT sources over the control API (ADR-0275, spec `srt-source.md` "Settings",
//! "Secrets" and "Control API"): added by `type_id` with a pasted URL that is parsed
//! and dropped, secrets write-only, overlapping listeners refused, and the network
//! check read from the record's network keys.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use serde_json::{Value, json};

use crate::filters::{Client, connect, kind, ok, start, start_full};

const SRT: &str = "org.rbs.source.srt";

fn settings(c: &mut Client, source: u64) -> Value {
    ok(&c.call("source.get_settings", json!({"source": source})))["settings"].clone()
}

fn add(c: &mut Client, params: Value) -> Value {
    c.call("source.add", params)
}

#[test]
fn a_pasted_url_fills_the_settings_and_its_secrets_never_come_back() {
    let Some((_host, _updates, _api, mut c)) = start() else {
        return;
    };
    let added = add(
        &mut c,
        json!({"type_id": SRT, "name": "Phone",
               "url": "srt://192.0.2.7:7001?mode=caller&latency=300&passphrase=0123456789ab&streamid=cam1"}),
    );
    let source = ok(&added)["source"].as_u64().expect("a source");
    let s = settings(&mut c, source);
    assert_eq!(s["mode"], "caller", "{s}");
    assert_eq!(s["address"], "192.0.2.7", "{s}");
    assert_eq!(s["port"], 7001, "{s}");
    assert_eq!(s["has_passphrase"], true, "{s}");
    assert_eq!(s["has_stream_id"], true, "{s}");
    assert!(s.get("url").is_none(), "{s}");
    let text = s.to_string();
    assert!(
        !text.contains("0123456789ab") && !text.contains("cam1"),
        "{s}"
    );
    // `source.list` carries no secret either.
    let list = c.call("source.list", json!({})).to_string();
    assert!(!list.contains("0123456789ab") && !list.contains("cam1"));

    // A new passphrase is checked; a short one is refused.
    let short = c.call(
        "source.set_settings",
        json!({"source": source, "settings": {"passphrase": "short"}}),
    );
    assert_eq!(kind(&short), "invalid_params", "{short}");
    // Clearing removes the marker.
    ok(&c.call(
        "source.set_settings",
        json!({"source": source, "settings": {"passphrase": null}}),
    ));
    let s = settings(&mut c, source);
    assert!(s.get("has_passphrase").is_none_or(|v| v == false), "{s}");
    assert_eq!(s["has_stream_id"], true, "{s}");
}

#[test]
fn a_second_listener_on_an_overlapping_port_is_refused() {
    let Some((_host, _updates, _api, mut c)) = start() else {
        return;
    };
    ok(&add(
        &mut c,
        json!({"type_id": SRT, "url": "srt://:9000?mode=listener"}),
    ));
    let second = add(
        &mut c,
        json!({"type_id": SRT, "url": "srt://127.0.0.1:9000?mode=listener"}),
    );
    assert_eq!(kind(&second), "conflict", "{second}");
    let other = add(
        &mut c,
        json!({"type_id": SRT, "url": "srt://:9001?mode=listener"}),
    );
    let other = ok(&other)["source"].as_u64().unwrap();
    let moved = c.call(
        "source.set_settings",
        json!({"source": other, "settings": {"port": 9000}}),
    );
    assert_eq!(kind(&moved), "conflict", "{moved}");
    // A listener refuses a host name.
    let named = c.call(
        "source.set_settings",
        json!({"source": other, "settings": {"address": "studio.example.com"}}),
    );
    assert_eq!(kind(&named), "invalid_params", "{named}");
}

#[test]
fn a_token_without_the_permission_cannot_add_or_point_an_srt_source() {
    let token = rbs_api::token::Token::from_bytes(&[11; 32]);
    let mut store = rbs_api::TokenStore::new();
    store.insert(rbs_api::token::TokenEntry {
        kind: rbs_api::TokenKind::User,
        irreversible: false,
        name: "agent".into(),
        scopes: rbs_api::ScopeSet::PANEL,
        hash: token.hash(),
    });
    let Some((_host, _updates, api, mut c)) = start_full(None, store, |_| None, None) else {
        return;
    };
    // A same-user client without a token adds one.
    let source = {
        let mut local = connect(&api);
        ok(&add(&mut local, json!({"type_id": SRT})))["source"]
            .as_u64()
            .unwrap()
    };
    ok(&c.call("session.authenticate", json!({"token": token.expose()})));
    let refused = add(&mut c, json!({"type_id": SRT}));
    assert_eq!(kind(&refused), "not_permitted", "{refused}");
    assert_eq!(refused["error"]["data"]["reason"], "network", "{refused}");
    for (key, value) in [
        ("mode", json!("caller")),
        ("address", json!("192.0.2.9")),
        ("port", json!(9100)),
        ("stream_id", json!("x")),
        ("passphrase", json!("0123456789ab")),
        ("url", json!("srt://192.0.2.9:9100")),
    ] {
        let answer = c.call(
            "source.set_settings",
            json!({"source": source, "settings": {key: value}}),
        );
        assert_eq!(kind(&answer), "not_permitted", "{key}: {answer}");
        assert_eq!(answer["error"]["data"]["reason"], "network", "{answer}");
    }
    ok(&c.call(
        "source.set_settings",
        json!({"source": source, "settings": {"latency": 400}}),
    ));
}

/// An installed video decoder that never makes one: the SRT type only needs one to be
/// registered (`SrtDecoding::is_complete`).
struct NoVideo;

impl rbs_core::registry::AdapterFactory for NoVideo {
    fn id(&self) -> rbs_core::registry::AdapterId {
        rbs_core::registry::AdapterId::new("test.video-decode")
    }
    fn display_name(&self) -> &str {
        "Test video decoder"
    }
    fn probe(&self) -> Result<rbs_core::capability::CapabilitySet, rbs_core::registry::ProbeError> {
        Ok(rbs_core::capability::CapabilitySet::new())
    }
}

impl rbs_codec::VideoDecoderFactory for NoVideo {
    fn create(
        &self,
        _: &rbs_codec::VideoDecoderConfig,
    ) -> Result<Box<dyn rbs_codec::VideoDecoder>, rbs_codec::CreateError> {
        Err(rbs_codec::CreateError::ResourceExhausted)
    }
}

/// An AAC decoder factory that never makes one either.
struct NoAac;

impl rbs_core::registry::AdapterFactory for NoAac {
    fn id(&self) -> rbs_core::registry::AdapterId {
        rbs_core::registry::AdapterId::new("test.aac-decode")
    }
    fn display_name(&self) -> &str {
        "Test AAC decoder"
    }
    fn probe(&self) -> Result<rbs_core::capability::CapabilitySet, rbs_core::registry::ProbeError> {
        Ok(rbs_core::capability::CapabilitySet::new())
    }
}

impl rbs_codec::AudioDecoderFactory for NoAac {
    fn create(
        &self,
        _: &rbs_codec::AudioDecoderConfig,
    ) -> Result<Box<dyn rbs_codec::AudioDecoder>, rbs_codec::CreateError> {
        Err(rbs_codec::CreateError::ResourceExhausted)
    }
}

/// A collection whose program scene shows one SRT listener.
fn listener_collection() -> rbs_scene::SceneCollection {
    use rbs_core::media::Size;
    use rbs_core::timing::FrameRate;
    use rbs_scene::model::{ItemContent, Layout, SceneScope, Settings};
    let mut col = rbs_scene::SceneCollection::new();
    let (canvas, _) = col
        .add_canvas("Main", Size::new(1280, 720), FrameRate::FPS_30)
        .unwrap();
    let (scene, _) = col.add_scene("Live", SceneScope::Shared).unwrap();
    let (srt, _) = col
        .add_source(
            "SRT",
            rbs_graph::node::NodeTypeId::new_static(SRT),
            Settings::new(),
        )
        .unwrap();
    col.add_item(
        scene,
        ItemContent::Source(srt),
        Layout::new([0.0, 0.0], [1.0, 1.0]),
        None,
    )
    .unwrap();
    col.set_program(canvas, Some(scene)).unwrap();
    col
}

/// Owner, Mac 2026-12-20: after the app opened, an SRT source on air said
/// "Connecting…" and accepted no sender until another scene was picked. Its worker
/// now starts with the host, without a scene change.
#[test]
fn an_srt_source_on_air_listens_when_the_host_starts() {
    use rbs_capture_test::TestCaptureFactory;
    use rbs_engine::{Engine, EngineConfig};
    use rbs_studio_host::studio_host::{HostConfig, StudioHost, Update};
    use std::sync::{Arc, mpsc};
    use std::time::{Duration, Instant};
    // Hang guard only.
    const LIMIT: Duration = Duration::from_secs(20);
    let Some(gpu) = crate::gpu() else {
        return;
    };
    let fake = rbs_ingest_test::FakeIngest::new();
    let control = fake.control();
    let (tx, updates) = mpsc::channel();
    let mut config = HostConfig::desktop();
    config.preview = None;
    config.collection = Some(listener_collection());
    let _host = StudioHost::spawn(
        config,
        move || {
            let mut a = rbs_record::RecordAdapters::new();
            a.sources
                .register_capture(Arc::new(TestCaptureFactory::new()))
                .unwrap();
            a.sources.guest_decoding().add_video(Arc::new(NoVideo));
            let srt = a.sources.srt_decoding();
            srt.add_ingest(Arc::new(fake));
            srt.set_aac(Arc::new(NoAac));
            (a, Vec::new())
        },
        move || Ok(gpu),
        || {
            Engine::with_clock(
                Arc::new(rbs_core::time::TestClock::new()),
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
    // No scene change: the start alone runs the worker (on a thread that reads the
    // secrets first).
    rbs_test_support::wait::wait_until("the SRT session started", LIMIT, || control.starts() >= 1);
    assert_eq!(control.configs()[0].port, 9000, "the default listener");
}
