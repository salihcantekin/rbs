//! Language packs in Add-ons (protocol 1.170, ADR-0273 decision 10): `addon.check`,
//! the `addon.checked` topic and `language_list` in `addon.list`.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use rbs_api::event::{EventPayload, Topic};
use rbs_api::request::{Effect, method_effect, method_scope};
use rbs_api::types::{
    AddOnChecked, AddOnFailReason, AddOnInfo, AddOnList, AddOnStatus, LanguageListState,
};
use rbs_api::{Codec, Command, JsonCodec, Request, Scope};
use serde_json::json;

#[test]
fn addon_check_is_a_local_read_that_needs_the_plugins_scope() {
    assert_eq!(method_scope("addon.check"), Some(Some(Scope::Plugins)));
    assert_eq!(method_effect("addon.check"), Some(Effect::Read));
    assert_eq!(Command::AddonCheck.method(), "addon.check");
    let text = json!({"jsonrpc": "2.0", "id": 1, "method": "addon.check", "params": {}});
    let decoded = JsonCodec.decode(&text.to_string()).unwrap().request;
    assert_eq!(decoded, Request::Command(Command::AddonCheck));
}

#[test]
fn the_list_state_has_a_stable_wire_form() {
    let list = AddOnList {
        add_ons: vec![AddOnInfo {
            id: "org.rbs.language.tr".into(),
            kind: "language".into(),
            name: "Türkçe".into(),
            summary: String::new(),
            version: "7".into(),
            size: Some(180_000),
            unpacked_size: Some(180_000),
            available: true,
            status: AddOnStatus::UpdateAvailable {
                installed: "6".into(),
                available: "7".into(),
            },
        }],
        language_list: LanguageListState::Fetched { languages: 3 },
    };
    let value = serde_json::to_value(&list).unwrap();
    assert_eq!(
        value["language_list"],
        json!({"state": "fetched", "languages": 3})
    );
    assert_eq!(serde_json::from_value::<AddOnList>(value).unwrap(), list);
    // An older server's list has no `language_list`.
    let older: AddOnList = serde_json::from_value(json!({"add_ons": []})).unwrap();
    assert_eq!(older.language_list, LanguageListState::NotFetched);
    let later: LanguageListState = serde_json::from_value(json!({"state": "paused"})).unwrap();
    assert_eq!(later, LanguageListState::Other);
    assert_eq!(
        serde_json::to_value(LanguageListState::Failed {
            reason: AddOnFailReason::Network
        })
        .unwrap(),
        json!({"state": "failed", "reason": "network"})
    );
}

#[test]
fn the_checked_topic_is_named_and_carries_the_state() {
    assert_eq!(Topic::AddonChecked.name(), "addon.checked");
    assert!(Topic::ALL.contains(&Topic::AddonChecked));
    let payload = EventPayload::AddonChecked(AddOnChecked {
        language_list: LanguageListState::Fetching,
    });
    assert_eq!(payload.topic(), Topic::AddonChecked);
    let value = serde_json::to_value(&payload).unwrap();
    let back: EventPayload = serde_json::from_value(value).unwrap();
    assert_eq!(back, payload);
}
