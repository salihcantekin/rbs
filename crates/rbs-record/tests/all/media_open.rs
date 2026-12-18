//! A media file whose adapter reads the file opens in the background (ADR-0108
//! decisions 3 and 7): the studio starts without waiting for it, shows the adapter its
//! probe chose, and shows a failed open as the source's failure while the source tries
//! again by itself.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use std::sync::Arc;

use rbs_core::media::ContainerId;
use rbs_graph::node::NodeTypeId;
use rbs_media_decode_test::{ScriptClip, ScriptFactory};
use rbs_record::{OutputSettings, Studio, StudioSettings};
use rbs_scene::model::{ItemContent, Layout, SettingValue, Settings, SourceId};
use rbs_sources::types::{self, keys};

use crate::support::*;

struct RemoveDir(std::path::PathBuf);

impl Drop for RemoveDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn wait_for(studio: &mut Studio, mut ready: impl FnMut(&Studio) -> bool) {
    // Hang guard only: the condition is reached by events, never by elapsed time.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while std::time::Instant::now() < deadline {
        let _ = studio.service();
        if ready(studio) {
            return;
        }
        std::thread::yield_now();
    }
    panic!("hang guard: the media source never reached the condition");
}

fn state(studio: &Studio, source: SourceId) -> rbs_record::SourceState {
    studio
        .sources()
        .into_iter()
        .find(|s| s.source == source)
        .expect("media source scheduled")
}

#[test]
fn a_background_open_shows_its_adapter_and_a_failed_open_as_the_failure() {
    let Some(gpu) = gpu() else { return };
    let mut r = rig();
    let opens = Arc::new(
        ScriptFactory::with_pixel(
            "org.rbs.media-decode.opens",
            ScriptClip::silent_frames(),
            "cpu-upload",
        )
        .opens_in_background(),
    );
    let mut gone = ScriptClip::silent_frames();
    gone.fail_open = Some("the drive left".to_owned());
    let fails = Arc::new(
        ScriptFactory::with_pixel("org.rbs.media-decode.gone", gone, "cpu-upload")
            .opens_in_background(),
    );
    r.adapters.sources.register_media(opens.clone()).unwrap();
    r.adapters.sources.register_media(fails.clone()).unwrap();
    r.adapters.probe();

    let dir = std::env::temp_dir().join(format!(
        "rbs-record-media-open-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("clip.mp4");
    std::fs::write(&file, b"not-decoded").unwrap();
    let _cleanup = RemoveDir(dir);

    let (mut col, canvas) = scene();
    let live = col.canvas(canvas).unwrap().program.unwrap();
    let mut add = |name: &str, adapter: &str| {
        let mut settings = Settings::new();
        settings.insert(
            keys::PATH.to_owned(),
            SettingValue::Text(file.to_string_lossy().into_owned()),
        );
        settings.insert(
            keys::ADAPTER.to_owned(),
            SettingValue::Text(adapter.to_owned()),
        );
        let (id, _) = col
            .add_source(name, NodeTypeId::new_static(types::MEDIA_SOURCE), settings)
            .unwrap();
        col.add_item(
            live,
            ItemContent::Source(id),
            Layout::new([0.0, 0.0], [W as f32, H as f32]),
            None,
        )
        .unwrap();
        id
    };
    let good = add("Clip", "org.rbs.media-decode.opens");
    let bad = add("Missing", "org.rbs.media-decode.gone");

    let (engine, _clock) = engine_at_start();
    let mut studio = Studio::start(
        engine,
        gpu,
        &col,
        &r.adapters.sources,
        &StudioSettings::new(canvas),
    )
    .unwrap();
    studio
        .start_output(
            &r.adapters,
            &OutputSettings::new("mem://media-open", ContainerId::Matroska),
        )
        .unwrap();

    wait_for(&mut studio, |s| {
        s.media_control(good).is_some_and(|c| c.adapter().is_some())
            && s.media_control(bad)
                .is_some_and(|c| c.open_failure().is_some())
    });
    let good_state = state(&studio, good);
    assert_eq!(good_state.adapter.as_str(), "org.rbs.media-decode.opens");
    assert!(good_state.failed.is_none(), "{good_state:?}");
    let bad_state = state(&studio, bad);
    assert_eq!(bad_state.failed.as_deref(), Some("the drive left"));
    assert!(bad_state.retrying, "the source opens again by itself");
    assert_eq!(
        studio.media_control(bad).unwrap().state(),
        rbs_nodes::MediaPlayState::Unavailable
    );
}
