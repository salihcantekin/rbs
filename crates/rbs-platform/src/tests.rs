//! The list's contents and order (ADR-0160 decision 6). Nothing here probes.

use rbs_core::registry::{AdapterFactory, AdapterId, Registry};

use super::*;

fn ids<F: ?Sized + AdapterFactory>(registry: &Registry<F>) -> Vec<String> {
    registry.ids().map(|id| id.as_str().to_owned()).collect()
}

fn strings(ids: &[&str]) -> Vec<String> {
    ids.iter().map(|id| (*id).to_owned()).collect()
}

/// Capture adapters, audio adapters, video encoders and audio encoders of this build
/// platform, in registration order. Any other target has the common part only.
fn expected_platform() -> [Vec<&'static str>; 4] {
    #[cfg(windows)]
    {
        [
            vec![rbs_capture_wgc::ADAPTER_ID, rbs_capture_mf::ADAPTER_ID],
            vec![rbs_audio_io_wasapi::ADAPTER_ID],
            vec![
                rbs_codec_nvenc::ADAPTER_ID,
                rbs_codec_amf::ADAPTER_ID,
                rbs_codec_qsv::ADAPTER_ID,
            ],
            vec![rbs_codec_mf::ADAPTER_ID],
        ]
    }
    #[cfg(target_os = "linux")]
    {
        [
            vec![rbs_capture_pipewire::ADAPTER_ID],
            vec![rbs_audio_io_pipewire::ADAPTER_ID],
            vec![
                rbs_codec_nvenc::ADAPTER_ID,
                rbs_codec_amf::ADAPTER_ID,
                rbs_codec_qsv::ADAPTER_ID,
                rbs_codec_vaapi::ADAPTER_ID,
            ],
            vec![rbs_codec_ffmpeg::ADAPTER_ID],
        ]
    }
    #[cfg(target_os = "macos")]
    {
        [
            vec![rbs_capture_sck::ADAPTER_ID, rbs_capture_avf::ADAPTER_ID],
            vec![rbs_audio_io_coreaudio::ADAPTER_ID],
            vec![
                rbs_codec_videotoolbox::ADAPTER_ID,
                rbs_codec_videotoolbox::SOFTWARE_ADAPTER_ID,
            ],
            vec![rbs_codec_audiotoolbox::ADAPTER_ID],
        ]
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        [vec![], vec![], vec![], vec![]]
    }
}

#[test]
fn every_registry_lists_its_adapters_in_order() {
    let mut registered = adapters(&Options::default());
    assert!(registered.errors.is_empty(), "{:?}", registered.errors);
    let [capture, audio, video, platform_audio] = expected_platform();
    let a = &mut registered.adapters;
    assert_eq!(
        ids(&a.muxers),
        strings(&[
            rbs_mux_matroska::ADAPTER_ID,
            rbs_mux_fmp4::ADAPTER_ID,
            rbs_mux_wav::ADAPTER_ID,
            rbs_mux_flac::ADAPTER_ID,
            rbs_mux_mpegts::ADAPTER_ID,
        ])
    );
    let mut audio_encoders = vec![
        rbs_codec_pcm::ADAPTER_ID,
        rbs_codec_flac::ADAPTER_ID,
        rbs_codec_opus::ADAPTER_ID,
    ];
    audio_encoders.extend(platform_audio);
    assert_eq!(ids(&a.audio_encoders), strings(&audio_encoders));
    assert_eq!(
        ids(&a.transports),
        strings(&[
            rbs_transport_file::ADAPTER_ID,
            rbs_transport_rtmp::ADAPTER_ID,
            rbs_srt::ADAPTER_ID,
            rbs_peer_str0m::SHARE_TRANSPORT_ID,
            rbs_peer_str0m::RETURN_TRANSPORT_ID,
        ])
    );
    assert_eq!(ids(&a.video_encoders), strings(&video));
    assert_eq!(ids(a.sources.capture_adapters()), strings(&capture));
    assert_eq!(ids(a.sources.audio_adapters()), strings(&audio));
    assert_eq!(a.sources.text_renderers().len(), 1);
    assert!(a.sources.text_clock().is_some());
}

#[test]
fn the_video_encoder_list_is_the_registry_in_order() {
    let registered = adapters(&Options::default());
    let listed: Vec<AdapterId> = registered.video_encoders.iter().map(|f| f.id()).collect();
    let in_registry: Vec<AdapterId> = registered.adapters.video_encoders.ids().cloned().collect();
    assert_eq!(listed, in_registry);
}

#[test]
fn media_decoders_start_with_images_and_omit_demo_pattern_by_default() {
    let ids: Vec<AdapterId> = media_factories(false).iter().map(|f| f.id()).collect();
    // On Linux nothing is pushed below.
    #[cfg_attr(not(any(windows, target_os = "macos")), allow(unused_mut))]
    let mut expected = vec![AdapterId::new(rbs_media_anim::ADAPTER_ID)];
    #[cfg(windows)]
    expected.push(AdapterId::new(rbs_media_mf::ADAPTER_ID));
    #[cfg(target_os = "macos")]
    expected.push(AdapterId::new(rbs_media_avf::ADAPTER_ID));
    assert_eq!(ids, expected);
    #[cfg(feature = "demo-sources")]
    {
        let demo = rbs_media_decode_test::ScriptFactory::new(
            rbs_media_decode_test::ScriptClip::demo_pattern(),
        )
        .id();
        expected.push(demo);
        let with_demo: Vec<AdapterId> = media_factories(true).iter().map(|f| f.id()).collect();
        assert_eq!(with_demo, expected);
    }
}

#[cfg(feature = "demo-sources")]
#[test]
fn demo_sources_are_registered_only_when_asked() {
    let mut off = adapters(&Options::default());
    let mut on = adapters(&Options::default().with_demo_sources(true));
    assert!(on.errors.is_empty(), "{:?}", on.errors);
    let test_capture = rbs_capture_test::ADAPTER_ID.to_owned();
    let test_audio = rbs_audio_io_test::ADAPTER_ID.to_owned();
    assert!(!ids(off.adapters.sources.capture_adapters()).contains(&test_capture));
    assert!(!ids(off.adapters.sources.audio_adapters()).contains(&test_audio));
    assert!(ids(on.adapters.sources.capture_adapters()).contains(&test_capture));
    assert!(ids(on.adapters.sources.audio_adapters()).contains(&test_audio));
}

#[test]
fn the_link_file_is_in_the_settings_folder() {
    let config = std::path::Path::new("settings");
    assert_eq!(vcam_link_file(config), config.join("vcam-link.txt"));
}

#[cfg(not(windows))]
#[test]
fn no_virtual_camera_outside_windows() {
    let config = std::path::Path::new("settings");
    assert!(matches!(
        virtual_camera(config),
        Err(VcamUnavailable::NotOnThisPlatform)
    ));
}

#[test]
fn the_input_monitor_needs_the_master_clock() {
    let without = adapters(&Options::default());
    assert!(without.adapters.sources.input().is_none());

    let clock: Arc<dyn Clock> = Arc::new(rbs_core::time::MonotonicClock::new());
    let with = adapters(&Options::default().with_master_clock(clock));
    let input = with.adapters.sources.input();
    if cfg!(target_os = "macos") {
        let monitor = input.expect("macOS sets an input monitor");
        assert_eq!(monitor.backend_name(), "cg-event-tap");
        assert!(!monitor.is_running(), "registering starts nothing (P13)");
    } else if cfg!(windows) {
        let monitor = input.expect("Windows sets an input monitor");
        assert_eq!(monitor.backend_name(), "raw-input");
        assert!(!monitor.is_running(), "registering starts nothing (P13)");
    } else {
        assert!(input.is_none(), "no input adapter on this platform yet");
    }
}

#[test]
fn the_srt_source_has_its_ingest_adapter_and_an_aac_decoder_where_one_exists() {
    let mut registered = adapters(&Options::default());
    assert!(registered.errors.is_empty(), "{:?}", registered.errors);
    let sources = &mut registered.adapters.sources;
    let ingest = sources.srt_decoding().ingest().map(|f| f.id());
    assert_eq!(ingest, Some(AdapterId::new(rbs_srt::INGEST_ADAPTER_ID)));
    // The AAC decoder exists on macOS and Windows only: no SRT source on Linux
    // (ADR-0275 decision 13).
    let aac = sources.srt_decoding().aac().is_some();
    assert_eq!(aac, cfg!(any(windows, target_os = "macos")));
    let installed = sources.installed();
    assert_eq!(
        installed
            .iter()
            .any(|t| t.as_str() == rbs_sources::types::SRT_SOURCE),
        cfg!(any(windows, target_os = "macos"))
    );
}
