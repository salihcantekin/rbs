//! The SRT source type in the registry (spec `srt-source.md`, "Type and record"):
//! installed only with an ingest adapter, a live video decoder and an AAC decoder; a
//! picture node and a sound node; Standby on instantiate; the schema and its rules;
//! the per-source permission question; the control starting and stopping a session.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use std::sync::Arc;

use rbs_audio::AudioGraphConfig;
use rbs_codec::{
    AudioDecoder, AudioDecoderConfig, AudioDecoderFactory, CreateError, DecodeError, VideoDecoder,
    VideoDecoderConfig, VideoDecoderFactory,
};
use rbs_core::capability::CapabilitySet;
use rbs_core::media::{AudioFormat, EncodedPacket};
use rbs_core::registry::{AdapterFactory, AdapterId, ProbeError};
use rbs_core::time::TestClock;
use rbs_graph::node::NodeTypeId;
use rbs_graph::runtime::Node;
use rbs_ingest::{IngestMode, Secret};
use rbs_ingest_test::FakeIngest;
use rbs_scene::SceneCollection;
use rbs_scene::binder::NodeTypes;
use rbs_scene::model::{SettingValue, Settings};
use rbs_sources::types::{self, keys};
use rbs_sources::{InstanceContext, SourceError, SourceInstance, SourceTypes, srt};

struct NoVideo;

impl AdapterFactory for NoVideo {
    fn id(&self) -> AdapterId {
        AdapterId::new("test.video-decode")
    }
    fn display_name(&self) -> &str {
        "Test video decoder"
    }
    fn probe(&self) -> Result<CapabilitySet, ProbeError> {
        Ok(CapabilitySet::new())
    }
}

impl VideoDecoderFactory for NoVideo {
    fn create(&self, _: &VideoDecoderConfig) -> Result<Box<dyn VideoDecoder>, CreateError> {
        Err(CreateError::ResourceExhausted)
    }
}

struct Silence;

impl AudioDecoder for Silence {
    fn format(&self) -> AudioFormat {
        AudioFormat::STEREO_48K
    }
    fn max_frames(&self) -> usize {
        2048
    }
    fn decode(&mut self, _: &EncodedPacket, out: &mut Vec<f32>) -> Result<usize, DecodeError> {
        out.clear();
        Ok(0)
    }
    fn conceal(&mut self, frames: usize, out: &mut Vec<f32>) -> Result<usize, DecodeError> {
        out.clear();
        out.resize(frames * 2, 0.0);
        Ok(frames)
    }
    fn reset(&mut self) {}
}

struct Aac;

impl AdapterFactory for Aac {
    fn id(&self) -> AdapterId {
        AdapterId::new("test.aac-decode")
    }
    fn display_name(&self) -> &str {
        "Test AAC decoder"
    }
    fn probe(&self) -> Result<CapabilitySet, ProbeError> {
        Ok(CapabilitySet::new())
    }
}

impl AudioDecoderFactory for Aac {
    fn create(&self, _: &AudioDecoderConfig) -> Result<Box<dyn AudioDecoder>, CreateError> {
        Ok(Box::new(Silence))
    }
}

fn ty() -> NodeTypeId {
    NodeTypeId::new(types::SRT_SOURCE)
}

fn ctx() -> InstanceContext {
    InstanceContext::new(Arc::new(TestClock::new()), AudioGraphConfig::default())
}

fn source(settings: Settings) -> rbs_scene::model::Source {
    let mut col = SceneCollection::new();
    let (id, _) = col.add_source("SRT", ty(), settings).unwrap();
    col.source(id).unwrap().clone()
}

fn text(v: &str) -> SettingValue {
    SettingValue::Text(v.into())
}

fn complete(fake: &FakeIngest) -> SourceTypes {
    let mut reg = SourceTypes::new();
    reg.guest_decoding().add_video(Arc::new(NoVideo));
    reg.srt_decoding().add_ingest(Arc::new(fake.clone()));
    reg.srt_decoding().set_aac(Arc::new(Aac));
    reg
}

#[test]
fn the_srt_type_is_installed_only_with_ingest_video_and_aac() {
    let mut reg = SourceTypes::new();
    assert!(!reg.is_installed(&ty()));
    assert!(matches!(
        reg.instantiate(&source(Settings::new()), &ctx()),
        Err(SourceError::NoAdapter(_))
    ));
    reg.guest_decoding().add_video(Arc::new(NoVideo));
    assert!(!reg.is_installed(&ty()), "no ingest adapter yet");
    reg.srt_decoding().add_ingest(Arc::new(FakeIngest::new()));
    assert!(!reg.is_installed(&ty()), "no AAC decoder yet");
    reg.srt_decoding().set_aac(Arc::new(Aac));
    assert!(reg.is_installed(&ty()));
    let table = reg.node_types();
    assert!(table.descriptor(&ty()).is_some());
    assert_eq!(
        table.sound_type(&ty()),
        Some(NodeTypeId::new(srt::SRT_SOUND_NODE_TYPE))
    );
}

#[test]
fn an_instance_is_standby_and_its_control_starts_and_stops_a_session() {
    let fake = FakeIngest::new();
    let control = fake.control();
    let reg = complete(&fake);
    let settings: Settings = [
        (keys::MODE.to_owned(), text("caller")),
        (keys::ADDRESS.to_owned(), text("192.168.1.9")),
        (keys::PORT.to_owned(), SettingValue::Int(7001)),
        (keys::LATENCY.to_owned(), SettingValue::Int(400)),
        (keys::KEY_LENGTH.to_owned(), text("256")),
    ]
    .into();
    let SourceInstance::Srt(s) = reg.instantiate(&source(settings), &ctx()).unwrap() else {
        panic!("expected an SRT instance");
    };
    assert!(!s.control.running(), "Standby: no worker");
    assert!(control.configs().is_empty(), "Standby: no session");
    let sound = <_ as Node<rbs_gpu::node::GpuRuntime>>::descriptor(&s.sound);
    assert_eq!(sound.type_id.as_str(), srt::SRT_SOUND_NODE_TYPE);
    assert_eq!(s.control.status().state, srt::SrtState::Connecting);
    s.control
        .start(srt::SrtSecrets {
            stream_id: Some(Secret::new("live/cam")),
            passphrase: Some(Secret::new("correct horse battery")),
        })
        .unwrap();
    let configs = control.configs();
    assert_eq!(configs.len(), 1);
    let c = &configs[0];
    assert_eq!(c.mode, IngestMode::Caller);
    assert_eq!((c.host.as_str(), c.port), ("192.168.1.9", 7001));
    assert_eq!(c.latency.as_millis(), 400);
    assert_eq!(c.key_length.bits(), 256);
    assert_eq!(
        c.passphrase().map(Secret::expose),
        Some("correct horse battery")
    );
    assert_eq!(c.stream_id().map(Secret::expose), Some("live/cam"));
    s.control.stop();
    assert!(!s.control.running());
    assert!(!control.running(), "the session stops with the worker");
    s.control.passphrase_needed();
    assert_eq!(
        s.control.status().reason,
        Some(srt::reasons::PASSPHRASE_NEEDED)
    );
}

fn caller_instance(fake: &FakeIngest) -> srt::SrtSource {
    let settings: Settings = [
        (keys::MODE.to_owned(), text("caller")),
        (keys::ADDRESS.to_owned(), text("192.168.1.9")),
    ]
    .into();
    let SourceInstance::Srt(s) = complete(fake)
        .instantiate(&source(settings), &ctx())
        .unwrap()
    else {
        panic!("expected an SRT instance");
    };
    *s
}

#[test]
fn a_start_with_a_stale_ticket_does_nothing() {
    let fake = FakeIngest::new();
    let control = fake.control();
    let s = caller_instance(&fake);
    let older = s.control.start_ticket();
    let newer = s.control.start_ticket();
    s.control
        .start_with(newer, srt::SrtSecrets::default())
        .unwrap();
    assert_eq!(control.configs().len(), 1);
    // The older secrets read finishes last: dropped, the newer worker keeps running.
    s.control
        .start_with(older, srt::SrtSecrets::default())
        .unwrap();
    s.control.passphrase_needed_with(older);
    assert_eq!(control.configs().len(), 1);
    assert!(s.control.running());
    assert_eq!(s.control.status().reason, None);
    // A stop drops a start still reading its secrets.
    let pending = s.control.start_ticket();
    s.control.stop();
    s.control
        .start_with(pending, srt::SrtSecrets::default())
        .unwrap();
    assert!(!s.control.running());
    assert_eq!(control.configs().len(), 1);
}

#[test]
fn starts_from_many_threads_leave_one_worker_and_stop_every_session() {
    let fake = FakeIngest::new();
    let control = fake.control();
    let s = caller_instance(&fake);
    let c = &s.control;
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                for _ in 0..10 {
                    let ticket = c.start_ticket();
                    c.start_with(ticket, srt::SrtSecrets::default()).unwrap();
                }
            });
        }
    });
    c.stop();
    assert!(!c.running());
    // Every session a worker started was stopped: no orphan worker kept one. A hang
    // guard only; the sessions stop synchronously with their joined workers.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while control.starts() != control.stops() || control.running() {
        assert!(
            std::time::Instant::now() < deadline,
            "an orphan session runs"
        );
        std::thread::yield_now();
    }
}

#[test]
fn settings_are_checked_against_the_schema_and_its_rules() {
    let ok: Settings = [
        (keys::MODE.to_owned(), text("caller")),
        (keys::ADDRESS.to_owned(), text("relay.example.com")),
        (keys::PORT.to_owned(), SettingValue::Int(9001)),
        (keys::HAS_PASSPHRASE.to_owned(), SettingValue::Bool(true)),
        (
            keys::SECRET_REF.to_owned(),
            text("00112233445566778899aabbccddeeff"),
        ),
    ]
    .into();
    assert!(rbs_sources::validate_settings(&ty(), &ok).is_ok());
    let bad_port: Settings = [(keys::PORT.to_owned(), SettingValue::Int(0))].into();
    assert!(rbs_sources::validate_settings(&ty(), &bad_port).is_err());
    let bad_latency: Settings = [(keys::LATENCY.to_owned(), SettingValue::Int(10))].into();
    assert!(rbs_sources::validate_settings(&ty(), &bad_latency).is_err());
    let caller_without_address: Settings = [(keys::MODE.to_owned(), text("caller"))].into();
    assert!(rbs_sources::validate_settings(&ty(), &caller_without_address).is_err());
    let listener_name: Settings = [(keys::ADDRESS.to_owned(), text("host.example"))].into();
    assert!(rbs_sources::validate_settings(&ty(), &listener_name).is_err());
    let other: Settings = [("url".to_owned(), text("srt://x:1"))].into();
    assert!(rbs_sources::validate_settings(&ty(), &other).is_err());
    let options = rbs_sources::option_keys(&ty());
    for k in [keys::LATENCY, keys::KEY_LENGTH, keys::SOUND] {
        assert!(options.contains(&k), "{k}");
    }
    for k in [keys::MODE, keys::ADDRESS, keys::PORT, keys::HAS_PASSPHRASE] {
        assert!(!options.contains(&k), "{k}");
    }
}

#[test]
fn the_permission_question_reads_the_settings() {
    let record = rbs_sources::source_type(&ty()).unwrap();
    let ask = |pairs: &[(&str, &str)]| {
        let s: Settings = pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), text(v)))
            .collect();
        record.permission_for(&s)
    };
    let local =
        cfg!(target_os = "macos").then_some(rbs_sources::permissions::PermissionKind::LocalNetwork);
    assert_eq!(ask(&[(keys::MODE, "listener")]), local);
    assert_eq!(
        ask(&[(keys::MODE, "caller"), (keys::ADDRESS, "10.0.0.2")]),
        local
    );
    assert_eq!(
        ask(&[(keys::MODE, "caller"), (keys::ADDRESS, "203.0.113.7")]),
        None
    );
    assert_eq!(
        ask(&[
            (keys::MODE, "caller"),
            (keys::ADDRESS, "ingest.example.com")
        ]),
        None
    );
    // Every other type answers as before.
    let camera = rbs_sources::source_type(&NodeTypeId::new(types::CAMERA_SOURCE)).unwrap();
    assert_eq!(
        camera.permission_for(&Settings::new()),
        rbs_sources::permissions::PermissionKind::of_type(&camera.id)
    );
}
