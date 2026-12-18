//! `permissions.status` (protocol 1.158, ADR-0141 decision 13): its wire form, its
//! scope and effect, and an answer whose unknown values read as `other`.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use rbs_api::request::{Effect, method_effect, method_scope};
use rbs_api::types::{OsPermission, OsPermissionKind, OsPermissionStatus, PermissionsStatus};
use rbs_api::{Codec, Command, JsonCodec, Request, Scope};
use serde_json::json;

#[test]
fn permissions_status_is_a_read_for_view_tokens() {
    assert_eq!(method_scope("permissions.status"), Some(Some(Scope::Read)));
    assert_eq!(method_effect("permissions.status"), Some(Effect::Read));
    assert_eq!(Command::PermissionsStatus.method(), "permissions.status");
}

#[test]
fn the_request_decodes_with_or_without_params() {
    for text in [
        json!({"jsonrpc": "2.0", "id": 1, "method": "permissions.status", "params": {}}),
        json!({"jsonrpc": "2.0", "id": 1, "method": "permissions.status"}),
    ] {
        let decoded = JsonCodec.decode(&text.to_string()).unwrap().request;
        assert_eq!(
            decoded,
            Request::Command(Command::PermissionsStatus),
            "{text}"
        );
    }
}

#[test]
fn an_answer_round_trips() {
    let status = PermissionsStatus {
        kinds: vec![
            OsPermission {
                kind: OsPermissionKind::Camera,
                status: OsPermissionStatus::NotAsked,
                can_ask: true,
                restart: false,
            },
            OsPermission {
                kind: OsPermissionKind::Screen,
                status: OsPermissionStatus::Blocked,
                can_ask: false,
                restart: true,
            },
            OsPermission {
                kind: OsPermissionKind::SystemSound,
                status: OsPermissionStatus::AskedEachTime,
                can_ask: false,
                restart: false,
            },
        ],
    };
    let wire = serde_json::to_value(&status).unwrap();
    assert_eq!(
        wire,
        json!({"kinds": [
            {"kind": "camera", "status": "not_asked", "can_ask": true, "restart": false},
            {"kind": "screen", "status": "blocked", "can_ask": false, "restart": true},
            {"kind": "system_sound", "status": "asked_each_time", "can_ask": false,
             "restart": false}
        ]})
    );
    assert_eq!(
        serde_json::from_value::<PermissionsStatus>(wire).unwrap(),
        status
    );
}

#[test]
fn unknown_kinds_and_statuses_read_as_other() {
    let status: PermissionsStatus = serde_json::from_value(json!({"kinds": [
        {"kind": "bluetooth", "status": "pending", "can_ask": false, "restart": false}
    ]}))
    .unwrap();
    assert_eq!(status.kinds[0].kind, OsPermissionKind::Other);
    assert_eq!(status.kinds[0].status, OsPermissionStatus::Other);
}
