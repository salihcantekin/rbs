//! Pictures of a free render node (ADR-0206 decision 9, the guest's Host view).

use rbs_record::{Studio, StudioSettings};
use rbs_scene::model::Settings;

use crate::support::*;

/// The guest's Host view (ADR-0206 decision 9): a picture of a node that is no
/// source of the collection joins the render partition with its node and leaves with
/// it; the collection is untouched.
#[cfg(any(windows, target_vendor = "apple"))]
#[test]
fn a_node_picture_runs_its_own_node_and_takes_it_out_when_removed() {
    use rbs_gpu::share::PreviewDesc;

    let Some(gpu) = gpu() else { return };
    let r = rig();
    let (col, main) = scene();
    let (engine, clock) = engine_at_start();
    let mut settings = StudioSettings::new(main);
    settings.audio = false;
    let mut studio = Studio::start(engine, gpu, &col, &r.adapters.sources, &settings).unwrap();
    let guest = rbs_sources::guest::guest_source(
        rbs_sources::guest::next_worker_number(),
        std::sync::Arc::new(clock.clone()),
        rbs_audio::AudioGraphConfig::default(),
        rbs_sources::guest::GuestDecoding::default(),
        rbs_sources::guest::settings::read_settings(&Settings::new()),
    );
    let desc = PreviewDesc {
        width: 32,
        height: 18,
        surfaces: 4,
    };
    let (pid, _) = studio
        .add_node_picture(&col, &r.adapters.sources, Box::new(guest.node), desc)
        .unwrap();
    assert_eq!(studio.pictures(), vec![pid]);
    assert!(run_until(&mut studio, &clock, |s| s.picture(pid).is_some()));
    studio
        .remove_picture(&col, &r.adapters.sources, pid)
        .unwrap();
    assert!(studio.pictures().is_empty());
    let (_, errors) = studio.shutdown();
    assert!(errors.is_empty(), "{errors:?}");
}

/// Where the preview cannot start (no shared surfaces on this platform), a node
/// picture fails as a whole and leaves nothing behind: its node, pass and preview
/// are taken out and the studio runs on.
#[cfg(not(any(windows, target_vendor = "apple")))]
#[test]
fn a_node_picture_that_cannot_start_leaves_nothing_behind() {
    use rbs_gpu::share::PreviewDesc;

    let Some(gpu) = gpu() else { return };
    let r = rig();
    let (col, main) = scene();
    let (engine, clock) = engine_at_start();
    let mut settings = StudioSettings::new(main);
    settings.audio = false;
    let mut studio = Studio::start(engine, gpu, &col, &r.adapters.sources, &settings).unwrap();
    let guest = rbs_sources::guest::guest_source(
        rbs_sources::guest::next_worker_number(),
        std::sync::Arc::new(clock.clone()),
        rbs_audio::AudioGraphConfig::default(),
        rbs_sources::guest::GuestDecoding::default(),
        rbs_sources::guest::settings::read_settings(&Settings::new()),
    );
    let desc = PreviewDesc {
        width: 32,
        height: 18,
        surfaces: 4,
    };
    assert!(
        studio
            .add_node_picture(&col, &r.adapters.sources, Box::new(guest.node), desc)
            .is_err()
    );
    assert!(studio.pictures().is_empty());
    studio.update(&col, &r.adapters.sources).unwrap();
    let (_, errors) = studio.shutdown();
    assert!(errors.is_empty(), "{errors:?}");
}
