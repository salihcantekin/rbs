//! The sound file source (ADR-0277): installed only with a sound-only adapter, one
//! sound node opened sound-only, and the refusals that point a user to the right type.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use rbs_core::registry::AdapterFactory;
use rbs_core::time::TestClock;
use rbs_graph::node::LinkKind;
use rbs_graph::node::NodeTypeId;
use rbs_media_decode::pixel::CPU_UPLOAD;
use rbs_media_decode_test::{ScriptClip, ScriptFactory};
use rbs_scene::SceneCollection;
use rbs_scene::binder::NodeTypes;
use rbs_scene::model::{SettingValue, Settings};
use rbs_sources::types::{self, keys};
use rbs_sources::{InstanceContext, SourceError, SourceInstance, SourceTypes};

fn temp_file(tag: &str) -> (std::path::PathBuf, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!(
        "rbs-audio-file-{tag}-{}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    fs::create_dir_all(&dir).unwrap();
    let file = dir.join("song.mp3");
    fs::write(&file, b"not-decoded").unwrap();
    (dir, file)
}

fn ctx() -> InstanceContext {
    InstanceContext::new(
        Arc::new(TestClock::new()),
        rbs_audio::AudioGraphConfig::default(),
    )
}

fn instantiate(
    reg: &SourceTypes,
    type_id: &'static str,
    path: &std::path::Path,
) -> Result<SourceInstance, SourceError> {
    let mut settings = Settings::new();
    settings.insert(
        keys::PATH.to_owned(),
        SettingValue::Text(path.to_string_lossy().into_owned()),
    );
    let mut collection = SceneCollection::new();
    let (id, _) = collection
        .add_source("Song", NodeTypeId::new(type_id), settings)
        .unwrap();
    reg.instantiate(collection.source(id).unwrap(), &ctx())
}

fn audio_file() -> NodeTypeId {
    NodeTypeId::new_static(types::AUDIO_FILE_SOURCE)
}

#[test]
fn installed_only_where_an_adapter_opens_sound_alone() {
    let mut without = SourceTypes::new();
    without
        .register_media(Arc::new(
            ScriptFactory::new(ScriptClip::music(1)).without_sound_only(),
        ))
        .unwrap();
    without.probe();
    assert!(without.is_installed(&NodeTypeId::new_static(types::MEDIA_SOURCE)));
    assert!(!without.is_installed(&audio_file()));

    let mut with = SourceTypes::new();
    with.register_media(Arc::new(ScriptFactory::new(ScriptClip::music(1))))
        .unwrap();
    with.probe();
    assert!(with.is_installed(&audio_file()));
    let installed = with.installed();
    let at = |id: &str| installed.iter().position(|t| t.as_str() == id);
    // Listed with the audio types, before the pictures (ADR-0277 decision 1).
    assert!(at(types::AUDIO_FILE_SOURCE) < at(types::MEDIA_SOURCE));
}

#[test]
fn a_sound_file_is_one_sound_node_opened_sound_only() {
    let (dir, file) = temp_file("one-node");
    let factory = Arc::new(ScriptFactory::new(ScriptClip::music(1)));
    let mut reg = SourceTypes::new();
    reg.register_media(factory.clone()).unwrap();
    reg.probe();

    let instance = instantiate(&reg, types::AUDIO_FILE_SOURCE, &file).unwrap();
    let SourceInstance::AudioFile(audio) = instance else {
        panic!("audio file, got {instance:?}");
    };
    assert_eq!(audio.adapter, factory.id());
    let target = factory.counts.last_target.lock().unwrap().clone().unwrap();
    assert!(target.sound_only, "the probe opened the file sound-only");

    // The entry node has one audio pin and no picture, and no separate sound node.
    let table = reg.node_types();
    let desc = table.descriptor(&audio_file()).unwrap();
    assert!(desc.outputs.iter().any(|p| p.kind == LinkKind::Audio));
    assert!(!desc.outputs.iter().any(|p| p.kind == LinkKind::Video));
    assert_eq!(table.sound_type(&audio_file()), None);
    for key in [keys::LOOP, keys::START_MS, keys::END_MS] {
        assert!(table.is_live_key(&audio_file(), key), "{key}");
    }
    assert!(!table.is_live_key(&audio_file(), keys::PATH));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_file_with_no_sound_is_refused_as_a_sound_file() {
    let (dir, file) = temp_file("no-sound");
    let mut reg = SourceTypes::new();
    reg.register_media(Arc::new(ScriptFactory::new(ScriptClip::silent_frames())))
        .unwrap();
    reg.probe();
    let err = instantiate(&reg, types::AUDIO_FILE_SOURCE, &file).unwrap_err();
    assert_eq!(
        err,
        SourceError::InvalidSetting {
            key: "path",
            expected: "a file with a sound stream",
        }
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_sound_file_added_as_a_media_file_is_refused_for_its_missing_picture() {
    let (dir, file) = temp_file("no-picture");
    let mut reg = SourceTypes::new();
    reg.register_media(Arc::new(ScriptFactory::new(ScriptClip::music(1))))
        .unwrap();
    reg.probe();
    let err = instantiate(&reg, types::MEDIA_SOURCE, &file).unwrap_err();
    assert_eq!(
        err,
        SourceError::InvalidSetting {
            key: "path",
            expected: "a file with a picture stream",
        }
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn an_adapter_that_cannot_open_sound_alone_is_never_tried() {
    let (dir, file) = temp_file("skip");
    let picture_only = Arc::new(
        ScriptFactory::with_pixel(
            "org.rbs.media-decode.pictures",
            ScriptClip::music(1),
            CPU_UPLOAD,
        )
        .without_sound_only(),
    );
    let sound = Arc::new(ScriptFactory::with_pixel(
        "org.rbs.media-decode.sound",
        ScriptClip::music(1),
        CPU_UPLOAD,
    ));
    let mut reg = SourceTypes::new();
    reg.register_media(picture_only.clone()).unwrap();
    reg.register_media(sound.clone()).unwrap();
    reg.probe();
    let SourceInstance::AudioFile(audio) =
        instantiate(&reg, types::AUDIO_FILE_SOURCE, &file).unwrap()
    else {
        panic!("audio file");
    };
    assert_eq!(audio.adapter, sound.id());
    assert!(picture_only.counts.last_target.lock().unwrap().is_none());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_bad_range_is_refused() {
    let (dir, file) = temp_file("range");
    let mut reg = SourceTypes::new();
    reg.register_media(Arc::new(ScriptFactory::new(ScriptClip::music(1))))
        .unwrap();
    reg.probe();
    let mut settings = Settings::new();
    settings.insert(
        keys::PATH.to_owned(),
        SettingValue::Text(file.to_string_lossy().into_owned()),
    );
    settings.insert(keys::START_MS.to_owned(), SettingValue::Int(500));
    settings.insert(keys::END_MS.to_owned(), SettingValue::Int(100));
    let err = rbs_sources::validate_settings(&audio_file(), &settings).unwrap_err();
    assert!(
        matches!(err, SourceError::InvalidSetting { key: "end_ms", .. }),
        "{err}"
    );
    let _ = fs::remove_dir_all(&dir);
}
