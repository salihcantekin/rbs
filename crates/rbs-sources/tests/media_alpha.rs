//! The inline probe of a media file asks to keep the picture's alpha and falls back to
//! opaque when no adapter keeps it; a codec this build cannot play is a refused setting
//! unless another adapter failed (ADR-0280 decisions 2 and 3).

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{SystemTime, UNIX_EPOCH};

use rbs_media_decode::pixel::CPU_UPLOAD;
use rbs_media_decode_test::{ScriptClip, ScriptFactory};
use rbs_scene::SceneCollection;
use rbs_scene::model::{SettingValue, Settings};
use rbs_sources::types::{self, keys};
use rbs_sources::{InstanceContext, SourceError, SourceInstance, SourceTypes};

fn temp_file(tag: &str) -> (std::path::PathBuf, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!(
        "rbs-media-alpha-{tag}-{}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    fs::create_dir_all(&dir).unwrap();
    let file = dir.join("clip.mov");
    fs::write(&file, b"not-decoded").unwrap();
    (dir, file)
}

fn context() -> InstanceContext {
    InstanceContext::new(
        Arc::new(rbs_core::time::TestClock::new()),
        rbs_audio::AudioGraphConfig::default(),
    )
}

fn instantiate(reg: &SourceTypes, path: &std::path::Path) -> Result<SourceInstance, SourceError> {
    let mut settings = Settings::new();
    settings.insert(
        keys::PATH.to_owned(),
        SettingValue::Text(path.to_string_lossy().into_owned()),
    );
    let mut collection = SceneCollection::new();
    let (id, _) = collection
        .add_source(
            "Clip",
            rbs_graph::node::NodeTypeId::new(types::MEDIA_SOURCE),
            settings,
        )
        .unwrap();
    reg.instantiate(collection.source(id).unwrap(), &context())
}

#[test]
fn the_probe_keeps_alpha_and_its_decoder_serves_the_first_run() {
    let (dir, file) = temp_file("keeps");
    let factory = Arc::new(
        ScriptFactory::new(ScriptClip::silent_frames())
            .with_alpha(true)
            .reusable_after_probe(),
    );
    let mut reg = SourceTypes::new();
    reg.register_media(factory.clone()).unwrap();
    reg.probe();
    let SourceInstance::Media(media) = instantiate(&reg, &file).unwrap() else {
        panic!("media");
    };
    let target = factory.counts.last_target.lock().unwrap().clone().unwrap();
    assert!(target.keep_alpha);
    assert!(media.control.has_probe_decoder());
    assert!(!media.control.opened_opaque());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn no_adapter_keeps_the_alpha_so_the_probe_opens_opaque_and_keeps_no_decoder() {
    let (dir, file) = temp_file("drops");
    let mut refusing = ScriptClip::silent_frames();
    refusing.unsupported = Some("HEVC".to_owned());
    let unsupported = Arc::new(ScriptFactory::with_pixel(
        "org.rbs.media-decode.refuses",
        refusing,
        CPU_UPLOAD,
    ));
    let drops = Arc::new(
        ScriptFactory::with_pixel(
            "org.rbs.media-decode.drops",
            ScriptClip::silent_frames(),
            CPU_UPLOAD,
        )
        .with_alpha(false)
        .reusable_after_probe(),
    );
    let mut reg = SourceTypes::new();
    reg.register_media(unsupported).unwrap();
    reg.register_media(drops.clone()).unwrap();
    reg.probe();
    let SourceInstance::Media(media) = instantiate(&reg, &file).unwrap() else {
        panic!("media");
    };
    assert_eq!(media.adapter.as_str(), "org.rbs.media-decode.drops");
    assert!(
        media.control.opened_opaque(),
        "the first run would ask again"
    );
    assert!(!media.control.has_probe_decoder());
    assert_eq!(drops.counts.opens.load(Ordering::Relaxed), 2);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_codec_this_build_cannot_play_is_a_refused_setting_unless_another_failed() {
    let (dir, file) = temp_file("codec");
    let missing = || {
        Arc::new(
            ScriptFactory::with_pixel(
                "org.rbs.media-decode.prores",
                ScriptClip::silent_frames(),
                CPU_UPLOAD,
            )
            .codec_not_available("Apple ProRes 4444"),
        )
    };
    let mut unsupported = ScriptClip::silent_frames();
    unsupported.unsupported = Some("ap4h".to_owned());
    let mut reg = SourceTypes::new();
    reg.register_media(Arc::new(ScriptFactory::with_pixel(
        "org.rbs.media-decode.platform",
        unsupported,
        CPU_UPLOAD,
    )))
    .unwrap();
    reg.register_media(missing()).unwrap();
    reg.probe();
    let err = instantiate(&reg, &file).unwrap_err();
    assert!(
        matches!(
            err,
            SourceError::InvalidSetting {
                key: "path",
                expected
            } if expected == rbs_nodes::MEDIA_NEEDS_DECODER
        ),
        "{err}"
    );

    let mut failing = ScriptClip::silent_frames();
    failing.fail_open = Some("disk busy".to_owned());
    let mut reg = SourceTypes::new();
    reg.register_media(Arc::new(ScriptFactory::with_pixel(
        "org.rbs.media-decode.fails",
        failing,
        CPU_UPLOAD,
    )))
    .unwrap();
    reg.register_media(missing()).unwrap();
    reg.probe();
    let err = instantiate(&reg, &file).unwrap_err();
    assert!(
        matches!(&err, SourceError::Media(text) if text.contains("Apple ProRes 4444")),
        "{err}"
    );
    let _ = fs::remove_dir_all(&dir);
}
