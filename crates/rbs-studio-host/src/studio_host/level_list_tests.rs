#![allow(clippy::unwrap_used)] // Tests fail by panicking.

//! The `audio.levels` list that Sound level rules read (ADR-0231): a listened source
//! that leaves the air is listed again once its level tap is back, even when the tap
//! returns rounds after the scene change (the transition away from its scene ends
//! later) and nothing else the window sees has changed.

use std::time::Duration;

use rbs_core::time::TestClock;
use rbs_engine::EngineConfig;
use rbs_scene::model::{ItemContent, Layout, SceneScope, Settings};

use super::*;
use crate::levels::LevelReader;

/// The host of [`publish_cost::host_with_document`] with a second scene, off air, that
/// holds one more microphone: the source a Sound level rule listens to.
fn host_with_shelf() -> Option<(Host, SourceId)> {
    let shelf = std::cell::Cell::new(None);
    let clock = Arc::new(TestClock::new());
    let host = publish_cost::host_with_document(
        2,
        |col| {
            let (scene, _) = col.add_scene("Shelf", SceneScope::Shared).unwrap();
            let (id, _) = col
                .add_source(
                    "Page audio",
                    NodeTypeId::new_static(types::AUDIO_INPUT_SOURCE),
                    Settings::new(),
                )
                .unwrap();
            col.add_item(
                scene,
                ItemContent::Source(id),
                Layout::new([0.0, 0.0], [1.0, 1.0]),
                None,
            )
            .unwrap();
            shelf.set(Some(id));
        },
        move || {
            Engine::with_clock(
                Arc::clone(&clock) as Arc<dyn Clock>,
                // Hang guard for a loaded test runner.
                EngineConfig::default().swap_timeout(Duration::from_secs(20)),
            )
        },
    )?;
    Some((host, shelf.get().unwrap()))
}

fn listed(host: &Host) -> Vec<u32> {
    host.levels
        .read(LevelReader::Automation)
        .unwrap_or_default()
        .iter()
        .map(|r| r.source)
        .collect()
}

#[test]
fn a_tap_that_returns_after_the_scene_change_is_listed_for_automation() {
    let Some((mut host, shelf)) = host_with_shelf() else {
        return;
    };
    let quiet = |_: Update| {};
    host.publish(&quiet);
    assert!(
        !listed(&host).contains(&shelf.get()),
        "an off-air source nobody listens to is not listed"
    );

    // The tap comes in a round of its own, after the last publish, as it does when the
    // transition away from the source's scene ends: nothing else changed.
    host.studio.set_listened([shelf].into());
    host.studio
        .update(&host.collection, &host.adapters.sources)
        .unwrap();
    assert_eq!(
        host.studio.tapped_sources().collect::<Vec<_>>(),
        vec![shelf],
        "the studio tapped the listened source"
    );
    host.publish(&quiet);
    assert!(
        listed(&host).contains(&shelf.get()),
        "the returned tap's meter reaches the Sound level rule"
    );

    // And it leaves the list with its tap.
    host.studio.set_listened(Default::default());
    host.studio
        .update(&host.collection, &host.adapters.sources)
        .unwrap();
    host.publish(&quiet);
    assert!(!listed(&host).contains(&shelf.get()));
}
