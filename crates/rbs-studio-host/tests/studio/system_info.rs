//! `system.info` against a running studio (protocol 1.154, ADR-0262): the root's OS
//! release and memory, this process's CPU and the adapter the studio renders on, and
//! nothing that names the machine. Needs a GPU adapter (software is fine); skipped
//! without one unless `RBS_REQUIRE_GPU` is set.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use std::sync::Arc;

use rbs_api::TokenStore;
use rbs_capture_test::TestCaptureFactory;
use rbs_studio_host::studio_host::SystemFacts;
use serde_json::json;

use crate::filters::{ok, start, start_edited};

#[test]
fn system_info_answers_the_roots_facts_and_the_live_adapter() {
    let facts = SystemFacts {
        os_release: Some("10.0.26100".into()),
        total_memory: Some(64 << 30),
    };
    let Some((_host, _updates, _api, mut c)) = start_edited(
        None,
        TokenStore::new(),
        |_| None,
        None,
        Arc::new(TestCaptureFactory::new()),
        |config| config.system = facts,
    ) else {
        return;
    };
    let answer = c.call("system.info", json!({}));
    let info = ok(&answer);
    assert_eq!(info["os"]["version"], "10.0.26100", "{answer}");
    assert_eq!(info["os"]["family"], std::env::consts::OS, "{answer}");
    assert_eq!(info["cpu"]["arch"], std::env::consts::ARCH, "{answer}");
    assert!(
        info["cpu"]["logical_cores"].as_u64().unwrap() >= 1,
        "{answer}"
    );
    assert_eq!(info["memory"]["total_bytes"], 64_u64 << 30, "{answer}");
    let gpu = &info["gpu"];
    assert!(!gpu["name"].as_str().unwrap().is_empty(), "{answer}");
    for key in ["vendor_id", "device_id", "kind", "backend"] {
        assert!(!gpu[key].is_null(), "{key} in {answer}");
    }
    // ADR-0262 decision 3: no driver string, bus id or anything naming the machine.
    let text = answer.to_string();
    for word in ["driver", "pci_bus", "host", "user", "serial"] {
        assert!(!text.contains(word), "{word} in {answer}");
    }
}

#[test]
fn facts_the_root_could_not_read_are_left_out() {
    let Some((_host, _updates, _api, mut c)) = start() else {
        return;
    };
    let answer = c.call("system.info", json!({}));
    let info = ok(&answer);
    assert!(info["os"].get("version").is_none(), "{answer}");
    assert!(info.get("memory").is_none(), "{answer}");
    assert!(info["gpu"].is_object(), "{answer}");
}
