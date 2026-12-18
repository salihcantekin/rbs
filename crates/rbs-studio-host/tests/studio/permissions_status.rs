//! `permissions.status` against a running studio (protocol 1.158, ADR-0141 decision
//! 13): the kinds as Settings › Permissions folds them, read without a prompt.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use std::sync::Arc;

use rbs_api::TokenStore;
use rbs_capture::{Permission, TargetKind};
use rbs_capture_test::TestCaptureFactory;
use serde_json::{Value, json};

use crate::filters::{ok, start_capturing};

fn row<'a>(kinds: &'a Value, kind: &str) -> &'a Value {
    kinds
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["kind"] == kind)
        .unwrap_or_else(|| panic!("no {kind} row in {kinds}"))
}

#[test]
fn permissions_status_folds_the_adapters_and_never_prompts() {
    let capture = Arc::new(
        TestCaptureFactory::new()
            .with_permission(
                TargetKind::Camera,
                Permission::NotDetermined,
                Some(Permission::Granted),
                false,
            )
            .with_permission(TargetKind::Display, Permission::Denied, None, true),
    );
    let Some((_host, _updates, _api, mut c)) = start_capturing(
        None,
        TokenStore::new(),
        |_| None,
        None,
        Arc::clone(&capture),
    ) else {
        return;
    };
    let answer = c.call("permissions.status", json!({}));
    let kinds = &ok(&answer)["kinds"];

    let camera = row(kinds, "camera");
    assert_eq!(camera["status"], "not_asked", "{answer}");
    assert_eq!(camera["can_ask"], true, "{answer}");
    assert_eq!(camera["restart"], false, "{answer}");

    // One refused port kind blocks the whole Screen row (decision 1's precedence).
    let screen = row(kinds, "screen");
    assert_eq!(screen["status"], "blocked", "{answer}");
    assert_eq!(screen["can_ask"], false, "{answer}");
    assert_eq!(screen["restart"], true, "{answer}");

    // Page order, and no row for a kind no adapter serves.
    let order: Vec<&str> = kinds
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["kind"].as_str().unwrap())
        .collect();
    assert!(order.starts_with(&["camera"]), "{answer}");
    assert!(
        kinds
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["status"] != "unavailable"),
        "{answer}"
    );

    // Decision 13: reading never shows an OS prompt.
    assert_eq!(capture.prompts(), 0);
}
