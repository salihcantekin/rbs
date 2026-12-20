//! Tests of the SRT source secrets (spec `srt-source.md`, "Secrets").

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use serde_json::json;

use super::*;
use crate::stream_key::MemoryKeyStore;
use rbs_sources::srt::SRT_SECRET_KEYS;

const REF: &str = "0123456789abcdef0123456789abcdef";

/// A store that refuses every read and write (an OS prompt the user denied).
#[derive(Debug)]
struct Refusing;

impl KeyStore for Refusing {
    fn place(&self) -> &'static str {
        "nowhere"
    }
    fn persistent(&self) -> bool {
        true
    }
    fn read(&self, _: &str) -> Result<Option<Secret>, KeyStoreError> {
        Err(KeyStoreError::Os("denied".into()))
    }
    fn write(&self, _: &str, _: &Secret) -> Result<(), KeyStoreError> {
        Err(KeyStoreError::Os("denied".into()))
    }
    fn remove(&self, _: &str) -> Result<(), KeyStoreError> {
        Err(KeyStoreError::Os("denied".into()))
    }
}

fn patch(v: serde_json::Value) -> BTreeMap<String, serde_json::Value> {
    serde_json::from_value(v).unwrap()
}

fn marked_settings() -> Settings {
    let mut s = Settings::new();
    s.insert(keys::SECRET_REF.into(), SettingValue::Text(REF.into()));
    s.insert(keys::HAS_PASSPHRASE.into(), SettingValue::Bool(true));
    s
}

#[test]
fn accounts_name_the_handle_and_the_key() {
    assert_eq!(
        account(REF, keys::PASSPHRASE).as_deref(),
        Some("srt-source/0123456789abcdef0123456789abcdef/passphrase")
    );
    assert_eq!(
        account(REF, keys::STREAM_ID).as_deref(),
        Some("srt-source/0123456789abcdef0123456789abcdef/stream-id")
    );
    assert_eq!(account(REF, keys::ADDRESS), None);
    assert_eq!(
        account("../x", keys::PASSPHRASE),
        None,
        "only a valid handle"
    );
}

#[test]
fn a_patch_hands_secrets_over_and_ignores_markers_a_client_sends() {
    let split = split_patch(
        &patch(json!({
            "passphrase": "0123456789ab",
            "stream_id": null,
            "has_passphrase": false,
            "secret_ref": "ffffffffffffffffffffffffffffffff",
            "latency": 300,
        })),
        SRT_SECRET_KEYS,
    )
    .unwrap();
    assert_eq!(split.rest.keys().collect::<Vec<_>>(), ["latency"]);
    assert!(
        split
            .secrets
            .contains(&(keys::PASSPHRASE, Some("0123456789ab".into())))
    );
    assert!(split.secrets.contains(&(keys::STREAM_ID, None)));
    // "" removes as null does; a number is refused.
    let empty = split_patch(&patch(json!({"passphrase": ""})), SRT_SECRET_KEYS).unwrap();
    assert_eq!(empty.secrets, [(keys::PASSPHRASE, None)]);
    assert!(split_patch(&patch(json!({"passphrase": 5})), SRT_SECRET_KEYS).is_err());
    // The debug line names no value.
    assert!(!format!("{split:?}").contains("0123456789ab"));
}

#[test]
fn a_pasted_url_is_parsed_and_its_secrets_go_with_the_patch() {
    let split = split_patch(
        &patch(json!({
            "url": "srt://192.0.2.7:7001?mode=caller&passphrase=0123456789ab&streamid=cam1",
        })),
        SRT_SECRET_KEYS,
    )
    .unwrap();
    assert!(split.rest.is_empty(), "the url is never stored");
    let url = split.url.as_ref().unwrap();
    assert_eq!((url.host.as_str(), url.port), ("192.0.2.7", 7001));
    assert!(
        split
            .secrets
            .contains(&(keys::PASSPHRASE, Some("0123456789ab".into())))
    );
    assert!(
        split
            .secrets
            .contains(&(keys::STREAM_ID, Some("cam1".into())))
    );
    // A key the patch sets itself wins over the URL's.
    let own = split_patch(
        &patch(json!({"url": "srt://h:1?passphrase=0123456789ab", "passphrase": null})),
        SRT_SECRET_KEYS,
    )
    .unwrap();
    assert_eq!(own.secrets, [(keys::PASSPHRASE, None)]);
    assert!(split_patch(&patch(json!({"url": "rtmp://h/x"})), SRT_SECRET_KEYS).is_err());
}

#[test]
fn secrets_go_to_the_store_and_only_markers_to_the_settings() {
    let store = MemoryKeyStore::new();
    let mut settings = Settings::new();
    let changed = store_secrets(
        &store,
        &mut settings,
        &[
            (keys::PASSPHRASE, Some("0123456789ab".into())),
            (keys::STREAM_ID, Some("cam1".into())),
        ],
    )
    .unwrap();
    assert!(changed);
    let r = secret_ref_of(&settings).unwrap().to_owned();
    assert!(rbs_sources::srt::settings::is_secret_ref(&r));
    assert_eq!(
        settings.get(keys::HAS_PASSPHRASE),
        Some(&SettingValue::Bool(true))
    );
    assert!(!settings.contains_key(keys::PASSPHRASE));
    assert!(!settings.contains_key(keys::STREAM_ID));
    let saved = reveal(&store, &r, keys::PASSPHRASE).unwrap().unwrap();
    assert_eq!(saved.expose(), "0123456789ab");
    // Removing clears the entry and the marker, and keeps the handle.
    store_secrets(&store, &mut settings, &[(keys::PASSPHRASE, None)]).unwrap();
    assert!(!settings.contains_key(keys::HAS_PASSPHRASE));
    assert_eq!(secret_ref_of(&settings), Some(r.as_str()));
    assert!(reveal(&store, &r, keys::PASSPHRASE).unwrap().is_none());
    // No secret in the patch: nothing changes.
    let before = settings.clone();
    assert!(!store_secrets(&store, &mut settings, &[]).unwrap());
    assert_eq!(settings, before);
}

#[test]
fn a_refused_store_write_refuses_the_edit() {
    let mut settings = Settings::new();
    let refused = store_secrets(
        &Refusing,
        &mut settings,
        &[(keys::PASSPHRASE, Some("0123456789ab".into()))],
    );
    assert!(matches!(refused, Err(Refusal::Failed(_))));
    assert!(!settings.contains_key(keys::HAS_PASSPHRASE));
}

#[test]
fn the_worker_gets_the_marked_secrets_or_needs_the_passphrase() {
    let store = MemoryKeyStore::new();
    let settings = marked_settings();
    // Marked but not on this computer (a moved collection).
    assert!(read_secrets(&store, SRT_SECRET_KEYS, &settings).is_err());
    assert!(read_secrets(&Refusing, SRT_SECRET_KEYS, &settings).is_err());
    store
        .write(
            &account(REF, keys::PASSPHRASE).unwrap(),
            &Secret::new("0123456789ab"),
        )
        .unwrap();
    let secrets = read_secrets(&store, SRT_SECRET_KEYS, &settings).unwrap();
    assert_eq!(secrets.passphrase.unwrap().expose(), "0123456789ab");
    assert!(secrets.stream_id.is_none(), "not marked: not read");
    // No marker reads nothing, also from a store that refuses.
    let plain = read_secrets(&Refusing, SRT_SECRET_KEYS, &Settings::new()).unwrap();
    assert!(plain.passphrase.is_none() && plain.stream_id.is_none());
}

#[test]
fn a_copy_gets_a_new_handle_and_copies_of_the_secrets() {
    let store = MemoryKeyStore::new();
    store
        .write(
            &account(REF, keys::PASSPHRASE).unwrap(),
            &Secret::new("0123456789ab"),
        )
        .unwrap();
    let mut copy = marked_settings();
    rekey(&store, SRT_SECRET_KEYS, &mut copy).unwrap();
    let new = secret_ref_of(&copy).unwrap().to_owned();
    assert_ne!(new, REF);
    assert_eq!(
        reveal(&store, &new, keys::PASSPHRASE)
            .unwrap()
            .unwrap()
            .expose(),
        "0123456789ab"
    );
    // The original keeps its own entry.
    assert!(reveal(&store, REF, keys::PASSPHRASE).unwrap().is_some());
    // A refused read copies nothing; the marker stays, so the copy needs the
    // passphrase instead of connecting without it.
    let mut refused = marked_settings();
    rekey(&Refusing, SRT_SECRET_KEYS, &mut refused).unwrap();
    assert_ne!(secret_ref_of(&refused), Some(REF));
    assert_eq!(
        refused.get(keys::HAS_PASSPHRASE),
        Some(&SettingValue::Bool(true))
    );
    // Without a handle nothing changes.
    let mut none = Settings::new();
    rekey(&store, SRT_SECRET_KEYS, &mut none).unwrap();
    assert!(none.is_empty());
}

#[test]
fn removing_a_handle_removes_both_entries() {
    let store = MemoryKeyStore::new();
    for key in SRT_SECRET_KEYS {
        store
            .write(&account(REF, key).unwrap(), &Secret::new("x"))
            .unwrap();
    }
    remove_entries(&store, SRT_SECRET_KEYS, REF);
    for key in SRT_SECRET_KEYS {
        assert!(reveal(&store, REF, key).unwrap().is_none(), "{key}");
    }
}

#[test]
fn a_source_that_left_before_its_secrets_were_read_starts_nothing() {
    let store = MemoryKeyStore::new();
    let c = control(&marked_settings());
    let ticket = c.start_ticket();
    let gone = Arc::downgrade(&c);
    drop(c);
    // Returns without a control to start; must not panic.
    start_with_secrets(&store, SRT_SECRET_KEYS, &marked_settings(), &gone, ticket);
}

#[test]
fn a_copied_collection_gets_handles_and_secrets_of_its_own() {
    let store = MemoryKeyStore::new();
    store
        .write(
            &account(REF, keys::PASSPHRASE).unwrap(),
            &Secret::new("0123456789ab"),
        )
        .unwrap();
    let mut collection = rbs_scene::SceneCollection::new();
    let srt = rbs_graph::node::NodeTypeId::new_static(rbs_sources::types::SRT_SOURCE);
    let (id, _) = collection
        .add_source("Phone", srt, marked_settings())
        .unwrap();
    assert_eq!(rekey_collection(&store, &mut collection), 1);
    let copy = collection.source(id).unwrap();
    let new = secret_ref_of(&copy.settings).unwrap();
    assert_ne!(new, REF);
    assert!(reveal(&store, new, keys::PASSPHRASE).unwrap().is_some());
    assert_eq!(refs_of(&collection).into_iter().collect::<Vec<_>>(), [new]);
}

fn control(settings: &Settings) -> Arc<SrtControl> {
    rbs_sources::srt::srt_source(
        0,
        Arc::new(rbs_core::time::TestClock::new()),
        rbs_audio::AudioGraphConfig::default(),
        rbs_sources::srt::SrtDecoding::default(),
        rbs_sources::guest::GuestDecoding::default(),
        rbs_sources::srt::read_settings(settings),
    )
    .control
}

#[test]
fn a_marked_secret_this_computer_lacks_says_the_passphrase_is_needed() {
    let settings = marked_settings();
    let c = control(&settings);
    start_with_secrets(
        &MemoryKeyStore::new(),
        SRT_SECRET_KEYS,
        &settings,
        &Arc::downgrade(&c),
        c.start_ticket(),
    );
    assert_eq!(
        c.status().reason,
        Some(rbs_sources::srt::reasons::PASSPHRASE_NEEDED)
    );
    assert!(!c.running());
}

#[test]
fn an_older_secrets_read_that_finishes_last_is_dropped() {
    let settings = marked_settings();
    let c = control(&settings);
    let older = c.start_ticket();
    let newer = c.start_ticket();
    let store = MemoryKeyStore::new();
    store
        .write(
            &account(REF, keys::PASSPHRASE).unwrap(),
            &Secret::new("0123456789ab"),
        )
        .unwrap();
    // The newer read (the value saved) finishes first...
    start_with_secrets(
        &store,
        SRT_SECRET_KEYS,
        &settings,
        &Arc::downgrade(&c),
        newer,
    );
    // ...then the older one, which found no value: dropped, not `srt_passphrase_needed`.
    start_with_secrets(
        &MemoryKeyStore::new(),
        SRT_SECRET_KEYS,
        &settings,
        &Arc::downgrade(&c),
        older,
    );
    assert_eq!(c.status().reason, None);
}

#[test]
fn new_instances_are_started_once_and_again_after_a_secret_changed() {
    let settings = marked_settings();
    let c = control(&settings);
    let store: Arc<dyn KeyStore> = Arc::new(MemoryKeyStore::new());
    let mut starts = SrtStarts::default();
    let id = SourceId::from_raw(4);
    let wait_for_needed = |c: &SrtControl| {
        // A hang guard only: the start runs on a thread of its own.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while c.status().reason != Some(rbs_sources::srt::reasons::PASSPHRASE_NEEDED) {
            assert!(std::time::Instant::now() < deadline, "never started");
            std::thread::yield_now();
        }
    };
    starts.start_new([(id, &c)].into_iter(), |_| Some(settings.clone()), &store);
    wait_for_needed(&c);
    // The same instance is not started again (no settings are even asked for)...
    starts.start_new([(id, &c)].into_iter(), |_| panic!("asked again"), &store);
    assert!(starts.started.contains_key(&id) && starts.again.is_empty());
    // ...unless its secrets changed; a source that left is forgotten.
    starts.read_again(id);
    assert!(starts.again.contains(&id));
    starts.start_new(std::iter::empty(), |_| None, &store);
    assert!(starts.started.is_empty() && starts.again.is_empty());
}
