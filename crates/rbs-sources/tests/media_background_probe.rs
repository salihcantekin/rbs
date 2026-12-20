//! An adapter that reads the file is never probed on the calling thread (ADR-0108
//! decisions 3 and 7): the registry returns the media source at once and its first
//! run probes in the background. Only adapters that all declare `media.open.instant`
//! are probed in `instantiate` (the other tests in `media_path.rs`).

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{SystemTime, UNIX_EPOCH};

use rbs_core::registry::AdapterFactory;
use rbs_core::time::{TestClock, Timestamp};
use rbs_media_decode::pixel::CPU_UPLOAD;
use rbs_media_decode_test::{OpenGate, ScriptClip, ScriptFactory};
use rbs_nodes::MediaPlayState;
use rbs_scene::SceneCollection;
use rbs_scene::model::{SettingValue, Settings};
use rbs_sources::types::{self, keys};
use rbs_sources::{InstanceContext, SourceError, SourceInstance, SourceTypes};

fn temp_file(tag: &str) -> (std::path::PathBuf, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!(
        "rbs-media-bg-{tag}-{}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    fs::create_dir_all(&dir).unwrap();
    let file = dir.join("clip.mp4");
    fs::write(&file, b"not-decoded").unwrap();
    (dir, file)
}

fn instantiate(
    reg: &SourceTypes,
    ctx: &InstanceContext,
    path: &str,
) -> Result<SourceInstance, SourceError> {
    let mut settings = Settings::new();
    settings.insert(keys::PATH.to_owned(), SettingValue::Text(path.to_owned()));
    let mut collection = SceneCollection::new();
    let (id, _) = collection
        .add_source(
            "Clip",
            rbs_graph::node::NodeTypeId::new(types::MEDIA_SOURCE),
            settings,
        )
        .unwrap();
    reg.instantiate(collection.source(id).unwrap(), ctx)
}

fn wait_until(mut ready: impl FnMut() -> bool) {
    // Hang guard only: the condition is reached by events, never by elapsed time.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while std::time::Instant::now() < deadline {
        if ready() {
            return;
        }
        std::thread::yield_now();
    }
    panic!("hang guard: the media worker did not reach the condition");
}

#[test]
fn a_slow_adapter_is_probed_by_the_first_run_not_by_instantiate() {
    let (dir, file) = temp_file("slow");
    let gate = OpenGate::new();
    let factory =
        Arc::new(ScriptFactory::new(ScriptClip::silent_frames()).opens_slowly(gate.clone()));
    let mut reg = SourceTypes::new();
    reg.register_media(factory.clone()).unwrap();
    reg.probe();
    let ctx = InstanceContext::new(
        Arc::new(TestClock::new()),
        rbs_audio::AudioGraphConfig::default(),
    );

    // Returns with the gate closed: nothing opened the file on this thread.
    let instance = instantiate(&reg, &ctx, &file.to_string_lossy()).unwrap();
    let SourceInstance::Media(mut media) = instance else {
        panic!("media");
    };
    assert_eq!(factory.counts.opens.load(Ordering::Relaxed), 0);
    assert_eq!(media.adapter, factory.id());
    assert_eq!(media.control.adapter(), None, "chosen before the probe");

    // Held as the studio holds a newly added file, so the state is stable below.
    media.control.hold_until_play();
    // The first run probes on its worker; the wake does not wait for it.
    media.picture.wake(Timestamp::ZERO).unwrap();
    assert!(gate.wait_for_opens(1), "the worker never reached the open");
    assert!(media.control.is_opening());
    gate.release();
    let control = media.control.clone();
    wait_until(|| !control.is_opening());
    assert_eq!(media.control.adapter(), Some(factory.id()));
    // A file added to a scene waits on its first picture until Play.
    assert_eq!(media.control.state(), MediaPlayState::Paused);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_file_no_background_adapter_opens_is_reported_after_the_open_not_refused() {
    let (dir, file) = temp_file("refused");
    let mut failing = ScriptClip::silent_frames();
    failing.fail_open = Some("broken file".to_owned());
    let mut missing_codec = ScriptClip::silent_frames();
    missing_codec.unsupported = Some("HEVC".to_owned());
    let mut reg = SourceTypes::new();
    reg.register_media(Arc::new(
        ScriptFactory::with_pixel("org.rbs.media-decode.fails", failing, CPU_UPLOAD)
            .opens_in_background(),
    ))
    .unwrap();
    reg.register_media(Arc::new(
        ScriptFactory::with_pixel("org.rbs.media-decode.no-hevc", missing_codec, CPU_UPLOAD)
            .opens_in_background(),
    ))
    .unwrap();
    reg.probe();
    let ctx = InstanceContext::new(
        Arc::new(TestClock::new()),
        rbs_audio::AudioGraphConfig::default(),
    );
    let instance = instantiate(&reg, &ctx, &file.to_string_lossy()).unwrap();
    let SourceInstance::Media(mut media) = instance else {
        panic!("media");
    };
    media.picture.wake(Timestamp::ZERO).unwrap();
    let control = media.control.clone();
    wait_until(|| !control.is_opening());
    assert_eq!(media.control.state(), MediaPlayState::Unavailable);
    // A missing codec is more specific than a plain failure.
    let reason = media.control.open_failure().unwrap();
    assert!(reason.contains("HEVC"), "{reason}");
    let _ = fs::remove_dir_all(&dir);
}
