//! `system.info` (protocol 1.154, ADR-0262): its wire form, its scope and effect, a
//! View token's refusal, and an answer whose unknown values read as `other` and whose
//! unreadable members are left out.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

mod support;

use rbs_api::request::{Effect, method_effect, method_scope};
use rbs_api::token::TokenStore;
use rbs_api::transport::PeerInfo;
use rbs_api::types::{
    GpuBackend, GpuKind, OsFamily, SystemCpu, SystemGpu, SystemInfo, SystemMemory, SystemOs,
};
use rbs_api::{Codec, Command, JsonCodec, Request, Scope, ScopeSet};
use serde_json::json;
use support::*;

const VIEW_SEED: u8 = 9;

#[test]
fn system_info_is_a_control_read() {
    assert_eq!(method_scope("system.info"), Some(Some(Scope::Control)));
    assert_eq!(method_effect("system.info"), Some(Effect::Read));
    assert_eq!(Command::SystemInfo.method(), "system.info");
}

#[test]
fn a_view_token_is_refused() {
    let mut h = Harness::new();
    let mut tokens = TokenStore::new();
    tokens.insert(token(VIEW_SEED, "viewer", ScopeSet::of([Scope::Read])).1);
    h.server.set_tokens(tokens);
    let conn = h.login(PeerInfo::loopback_websocket(), VIEW_SEED);
    h.call(conn, "system.info", json!({}));
    assert_eq!(error_kind(&h.one(conn)), "scope_denied");
}

#[test]
fn the_request_decodes_with_or_without_params() {
    for text in [
        json!({"jsonrpc": "2.0", "id": 1, "method": "system.info", "params": {}}),
        json!({"jsonrpc": "2.0", "id": 1, "method": "system.info"}),
    ] {
        let decoded = JsonCodec.decode(&text.to_string()).unwrap().request;
        assert_eq!(decoded, Request::Command(Command::SystemInfo), "{text}");
    }
}

#[test]
fn a_full_answer_round_trips() {
    let info = SystemInfo {
        os: SystemOs {
            family: OsFamily::Windows,
            version: Some("10.0.26100".into()),
        },
        cpu: SystemCpu {
            logical_cores: Some(32),
            arch: "x86_64".into(),
        },
        memory: Some(SystemMemory {
            total_bytes: 68_719_476_736,
        }),
        gpu: Some(SystemGpu {
            name: "Some GPU".into(),
            vendor_id: 0x10de,
            device_id: 0x2684,
            kind: GpuKind::Discrete,
            backend: GpuBackend::D3d12,
        }),
    };
    let wire = serde_json::to_value(&info).unwrap();
    assert_eq!(
        wire,
        json!({
            "os": {"family": "windows", "version": "10.0.26100"},
            "cpu": {"logical_cores": 32, "arch": "x86_64"},
            "memory": {"total_bytes": 68_719_476_736_u64},
            "gpu": {"name": "Some GPU", "vendor_id": 4318, "device_id": 9860,
                    "kind": "discrete", "backend": "d3d12"}
        })
    );
    assert_eq!(serde_json::from_value::<SystemInfo>(wire).unwrap(), info);
}

#[test]
fn unknown_values_read_as_other_and_unread_members_are_absent() {
    let info: SystemInfo = serde_json::from_value(json!({
        "os": {"family": "haiku"},
        "cpu": {"arch": "riscv64"},
        "gpu": {"name": "x", "vendor_id": 0, "device_id": 0,
                "kind": "neural", "backend": "gl"}
    }))
    .unwrap();
    assert_eq!(info.os.family, OsFamily::Other);
    assert_eq!(info.os.version, None);
    assert_eq!(info.cpu.logical_cores, None);
    assert_eq!(info.memory, None);
    let gpu = info.gpu.clone().unwrap();
    assert_eq!((gpu.kind, gpu.backend), (GpuKind::Other, GpuBackend::Other));
    let wire = serde_json::to_value(&info).unwrap();
    assert!(wire["os"].get("version").is_none(), "{wire}");
    assert!(wire.get("memory").is_none(), "{wire}");
    assert_eq!(OsFamily::of("macos"), OsFamily::Macos);
    assert_eq!(OsFamily::of("freebsd"), OsFamily::Other);
}
