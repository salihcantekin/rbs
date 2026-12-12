//! A new guest starts muted (ADR-0208 rule 3c): nobody on air hears a guest until the
//! host unmutes it. Needs a GPU like its neighbours; without one it returns at once.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use std::sync::Arc;
use std::sync::mpsc;
use std::time::Duration;

use rbs_audio_io_test::TestAudioBackend;
use rbs_core::time::TestClock;
use rbs_engine::{Engine, EngineConfig};
use rbs_record::RecordAdapters;
use rbs_studio_host::studio_host::{HostConfig, StudioHost, Update};
use serde_json::json;

/// Hang guard only.
const LIMIT: Duration = Duration::from_secs(20);

#[test]
fn an_added_guest_starts_muted_and_the_host_can_unmute_it() {
    let Some(gpu) = crate::gpu() else { return };
    let (tx, rx) = mpsc::channel();
    let mut config = HostConfig::desktop();
    config.preview = None;
    config.guests = true;
    let host = StudioHost::spawn(
        config,
        move || {
            let mut a = RecordAdapters::new();
            a.sources
                .register_audio(Arc::new(TestAudioBackend::new()))
                .unwrap();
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
    loop {
        match rx.recv_timeout(LIMIT).expect("the host started") {
            Update::Started { .. } => break,
            Update::Failed(e) => panic!("{e}"),
            _ => {}
        }
    }
    let mut c = crate::record::ApiClient::attach(&host);
    // An empty guest (a placeholder) is a guest source too.
    let added = c.call("guest.source.add", json!({}));
    let source = added["result"]["source"].as_u64().expect("a source id");
    let row = |c: &mut crate::record::ApiClient| {
        let list = c.call("source.list", json!({}));
        list["result"]["data"]
            .as_array()
            .expect("sources")
            .iter()
            .find(|s| s["id"].as_u64() == Some(source))
            .cloned()
            .expect("the guest is listed")
    };
    assert_eq!(row(&mut c)["muted"], json!(true), "a new guest is muted");
    let unmuted = c.call(
        "source.set_muted",
        json!({"source": source, "muted": false}),
    );
    assert!(unmuted.get("result").is_some(), "{unmuted}");
    assert!(row(&mut c).get("muted").is_none_or(|m| m == &json!(false)));
    drop(host);
    while rx.recv_timeout(LIMIT).is_ok() {}
}
