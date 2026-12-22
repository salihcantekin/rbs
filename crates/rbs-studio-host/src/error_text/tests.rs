//! Every variant maps to a message of its own (ADR-0215 decision 3): never the
//! catch-all `.other` entry, never the bare `general.error-detail`.

use super::*;
use rbs_scene::model::{BusId, CanvasId, FilterId, GroupId, ItemId, SceneId, SourceId};

fn own(m: &Message, what: &str) {
    let id = m.id();
    assert!(
        id != "general.error-detail" && !id.ends_with(".other") && !id.ends_with("-other"),
        "{what} fell through to {id}"
    );
    assert!(!m.english().is_empty(), "{what}");
}

#[test]
fn every_scene_error_has_its_own_message() {
    let (c, s, sc, i) = (
        CanvasId::from_raw(1),
        SourceId::from_raw(2),
        SceneId::from_raw(3),
        ItemId::from_raw(4),
    );
    let all = [
        SceneError::UnknownCanvas(c),
        SceneError::UnknownSource(s),
        SceneError::SameSource(s),
        SceneError::UnknownScene(sc),
        SceneError::UnknownItem(i),
        SceneError::UnknownFilter(FilterId::from_raw(5)),
        SceneError::UnknownGroup(GroupId::from_raw(6)),
        SceneError::GroupTooSmall(GroupId::from_raw(6)),
        SceneError::GroupNotContiguous(GroupId::from_raw(6)),
        SceneError::GroupScope,
        SceneError::ItemAlreadyGrouped(i),
        SceneError::AmbiguousCompanion,
        SceneError::PictureNotPlaced(s),
        SceneError::CompanionExists(s),
        SceneError::DuplicateName("Camera".into()),
        SceneError::EmptyName,
        SceneError::BadTypeId(rbs_graph::node::NodeTypeId::new("x")),
        SceneError::EmptyCanvas,
        SceneError::InvalidLayout,
        SceneError::InvalidSetting("gain".into()),
        SceneError::CropOnScene(i),
        SceneError::StyleOnScene(i),
        SceneError::ScrollOnScene(i),
        SceneError::NestingCycle(sc),
        SceneError::NestingUnsupported,
        SceneError::ScopeViolation(sc),
        SceneError::IndexOutOfRange(9),
        SceneError::CanvasHasScenes(c),
        SceneError::InvalidFollow(c),
        SceneError::UndoConflict,
        SceneError::IdsExhausted,
        SceneError::NestingTooDeep(sc),
        SceneError::TooManyLayers(sc),
        SceneError::DuplicateFilter(FilterId::from_raw(5)),
        SceneError::DuplicateId("item#7".into()),
        SceneError::CanvasTooLarge,
        SceneError::FrameRateTooHigh,
        SceneError::InvalidVolume,
        SceneError::InvalidSyncOffset,
        SceneError::InvalidGlide,
        SceneError::InvalidActivity,
        SceneError::InvalidShowFor,
        SceneError::InvalidShowStyle,
        SceneError::InvalidTransition,
        SceneError::NoOtherActiveScene,
        SceneError::SceneInactive(sc),
        SceneError::ChromeNotDisplay,
        SceneError::GlobalScene(sc),
        SceneError::SharedLevels(sc),
        SceneError::StingerPlaced(s),
        SceneError::UnknownBus(BusId::from_raw(1)),
        SceneError::TooManyBuses,
    ];
    for e in &all {
        own(&scene_error(e), &format!("{e:?}"));
    }
}

#[test]
fn a_limit_in_a_scene_error_is_the_real_limit() {
    let m = scene_error(&SceneError::InvalidSyncOffset);
    assert_eq!(m.english(), "Sync offset must be from -200 to 200 ms.");
}

#[test]
fn every_source_error_without_an_adapter_error_has_its_own_message() {
    let t = rbs_graph::node::NodeTypeId::new("com.example.x");
    for e in [
        SourceError::UnknownType(t.clone()),
        SourceError::NoAdapter(t.clone()),
        SourceError::NoTarget(t),
        SourceError::InvalidSetting {
            key: "width",
            expected: "a whole number",
        },
        SourceError::Image("bad header".into()),
        SourceError::Media("no stream".into()),
    ] {
        own(&source_error(&e), &format!("{e:?}"));
    }
    for e in [
        MediaNodeError::Invalid("no file"),
        MediaNodeError::Failed("x".into()),
    ] {
        own(&media_node_error(&e), &format!("{e:?}"));
    }
}

#[test]
fn a_file_without_the_stream_its_type_plays_says_which_source_plays_it() {
    // ADR-0277 decision 6: a sound file added as a media file points to Audio file.
    let picture = SourceError::InvalidSetting {
        key: "path",
        expected: rbs_record::MEDIA_NEEDS_PICTURE,
    };
    assert_eq!(source_error(&picture).id(), "source-error.no-picture");
    assert_eq!(
        media_node_error(&MediaNodeError::Invalid(rbs_record::MEDIA_NEEDS_PICTURE)).id(),
        "source-error.no-picture"
    );
    assert!(source_error(&picture).english().contains("Audio file"));
    let sound = SourceError::InvalidSetting {
        key: "path",
        expected: rbs_record::MEDIA_NEEDS_SOUND,
    };
    assert_eq!(source_error(&sound).id(), "source-error.no-sound");
    assert_eq!(
        media_node_error(&MediaNodeError::Invalid(rbs_record::MEDIA_NEEDS_SOUND)).id(),
        "source-error.no-sound"
    );
    // ADR-0280 decision 3: a codec this build cannot play says how to export instead.
    let decoder = SourceError::InvalidSetting {
        key: "path",
        expected: rbs_record::MEDIA_NEEDS_DECODER,
    };
    assert_eq!(source_error(&decoder).id(), "source-error.no-decoder");
    assert_eq!(
        media_node_error(&MediaNodeError::Invalid(rbs_record::MEDIA_NEEDS_DECODER)).id(),
        "source-error.no-decoder"
    );
    assert!(
        source_error(&decoder)
            .english()
            .contains("QuickTime Animation")
    );
}

#[test]
fn every_param_error_has_its_own_message() {
    use rbs_params::ParamError as P;
    for e in [
        P::UnknownKey("k".into()),
        P::WrongKind("k".into()),
        P::OutOfRange("k".into()),
        P::UnknownChoice("k".into()),
        P::Unsupported("48 kHz only"),
    ] {
        own(&param_error(&e), &format!("{e:?}"));
    }
}

#[test]
fn every_simple_record_error_has_its_own_message() {
    let c = CanvasId::from_raw(1);
    for e in [
        RecordError::UnknownCanvas(c),
        RecordError::NoProgram(c),
        RecordError::CanvasRate(c),
        RecordError::TooManyCanvases,
        RecordError::DuplicateCanvas(c),
        RecordError::CanvasBusy(c),
        RecordError::InvalidUrl("rtmp-key".into()),
        RecordError::Problems(Vec::new()),
        RecordError::NotBound("mixer"),
        RecordError::Source {
            name: "Cam".into(),
            error: SourceError::Image("x".into()),
        },
        RecordError::UnsupportedSource("Cam".into()),
        RecordError::Start(Vec::new()),
        RecordError::TooManyOutputs,
        RecordError::NoEncoderSlot,
        RecordError::OutputFinishing,
        RecordError::ReplayArmed,
        RecordError::MonitorPlaying,
        RecordError::DeviceSendPlaying,
        RecordError::OutputSize {
            width: 3,
            height: 4,
        },
        RecordError::UnknownBus("music".into()),
        RecordError::RepeatedTrack("music".into()),
        RecordError::TracksUnsupported { allowed: 1 },
        RecordError::EmptyOutput,
        RecordError::DelayNeedsKeyframes,
        RecordError::IsoRunning,
        RecordError::Iso(IsoError::Clock),
        RecordError::SyncMeasure(SyncMeasureRefused::Busy),
    ] {
        own(&record_error(&e), &format!("{e:?}"));
    }
}

#[test]
fn an_output_address_never_reaches_the_text() {
    let m = record_error(&RecordError::InvalidUrl("rtmp-live-sk_secret".into()));
    assert!(!m.english().contains("secret"));
}

#[test]
fn every_iso_and_sync_error_has_its_own_message() {
    let s = SourceId::from_raw(1);
    let name = || "Mic".to_owned();
    for e in [
        IsoError::TooManyImages { count: 40 },
        IsoError::TooManyVideo { count: 40 },
        IsoError::TooManyAudio { count: 40 },
        IsoError::VideoOnAudioOnly {
            source: s,
            name: name(),
        },
        IsoError::AudioOnPictureOnly {
            source: s,
            name: name(),
        },
        IsoError::MasterName,
        IsoError::Clock,
        IsoError::NotHeard {
            source: s,
            name: name(),
        },
        IsoError::ImageOnMovingSource {
            source: s,
            name: name(),
        },
        IsoError::Manifest,
        IsoError::ImageFolder,
        IsoError::NoPicture {
            source: s,
            name: name(),
        },
    ] {
        own(&iso_error(&e), &format!("{e:?}"));
    }
    for e in [
        SyncMeasureRefused::Busy,
        SyncMeasureRefused::NotHeard,
        SyncMeasureRefused::NoPicture,
        SyncMeasureRefused::NoAudio,
    ] {
        own(&sync_measure_refused(&e), &format!("{e:?}"));
    }
}

#[test]
fn every_project_error_has_its_own_message() {
    use rbs_project::ProjectError as P;
    for e in [
        P::Incomplete,
        P::MissingTiming("a.wav".into()),
        P::NoMaster,
        P::MissingMaster,
        P::NoPicture,
        P::UnknownRole("x".into()),
        P::UnsupportedRate("7/3".into()),
        P::NotAbsolute,
        P::MissingFile("a.wav".into()),
        P::Io(std::io::ErrorKind::Other),
    ] {
        own(&project_error(&e), &format!("{e:?}"));
    }
}

#[test]
fn a_file_error_names_the_common_kinds() {
    use std::io::{Error, ErrorKind};
    assert_eq!(
        io_error(&Error::from(ErrorKind::NotFound)).id(),
        "output-error.file-not-found"
    );
    assert_eq!(
        io_error(&Error::from(ErrorKind::PermissionDenied)).id(),
        "output-error.file-permission"
    );
    assert_eq!(
        io_error(&Error::from(ErrorKind::StorageFull)).id(),
        "output-error.disk-full"
    );
    assert_eq!(io_error(&Error::other("x")).id(), "output-error.file");
}
