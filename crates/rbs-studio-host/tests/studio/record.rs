//! Recording through the studio host: encoder choice, refusals and a clean stop, on the
//! reference sources, fake encoders, a fake muxer and the file transport. The engine
//! runs on a `TestClock` that moves only to let a stop end; the test waits for the
//! host's updates, with a bound only as a hang guard (ADR-0032). Needs a GPU adapter
//! (software is fine); skipped without one unless `RBS_REQUIRE_GPU` is set.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

use rbs_api::session::ServerConfig;
use rbs_api::thread::ApiOptions;
use rbs_api::transport::{CloseReason, ConnectionHandle, ConnectionSender, PeerInfo, SendError};
use rbs_api::{ApiServer, TokenStore, request::ClientInfo};
use rbs_audio_io_test::TestAudioBackend;
use rbs_capture_test::TestCaptureFactory;
use rbs_codec::{
    CreateError, EncodeError, EncoderChange, VideoEncoder, VideoEncoderConfig, VideoEncoderFactory,
    caps as codec_caps,
};
use rbs_codec_mf::testing::FakeAacFactory;
use rbs_core::capability::{CapabilitySet, CapabilityValue};
use rbs_core::media::{
    BitstreamFormat, Bytes, ChunkKind, CodecId, EncodedPacket, MuxChunk, StreamDescriptor,
    StreamIndex, StreamParams, VideoFrame,
};
use rbs_core::registry::{AdapterFactory, AdapterId, ProbeError};
use rbs_core::time::TestClock;
use rbs_engine::{Engine, EngineConfig};
use rbs_gpu::GpuContext;
use rbs_mux::{Muxer, MuxerConfig, MuxerFactory, caps as mux_caps};
use rbs_record::protection::{Probed, SystemProbe, VolumeKey, VolumeSpace};
use rbs_record::{END_TAIL_LIMIT, RecordAdapters};
use rbs_scene::model::VideoAs;
use rbs_studio_host::edit_history::EditKind;
use rbs_studio_host::studio_host::protection::SystemProbeFactory;
use rbs_studio_host::studio_host::{
    Command, Fault, HostConfig, RecordPatch, RecordingUpdate, SourceKind, SourceRow, SourceStatus,
    StudioHost, Update,
};

/// Hang guard only: every wait ends as soon as its update arrives.
const LIMIT: Duration = Duration::from_secs(20);
/// The clock's step while a test waits for a recording's first packets ([`written_some`]).
const WRITE_STEP: Duration = Duration::from_millis(50);

fn gpu() -> Option<Arc<GpuContext>> {
    crate::gpu()
}

/// H.264 from system NV12; a `broken` one probes but cannot open a session.
struct FakeVideoFactory {
    id: &'static str,
    broken: bool,
    /// Declares itself a hardware encoder (ranked before the others).
    hardware: bool,
    /// Length-prefixed packets with a real avcC, which the Matroska muxer accepts.
    matroska: bool,
}

/// The `rbs-mux` conformance avcC (H.264 High, one SPS and one PPS).
const TEST_AVCC: &[u8] = &[
    0x01, 0x64, 0x00, 0x1f, 0xff, 0xe1, 0x00, 0x09, 0x67, 0x64, 0x00, 0x1f, 0xac, 0xd9, 0x40, 0x50,
    0x05, 0x01, 0x00, 0x04, 0x68, 0xeb, 0xe3, 0xcb,
];

fn set(values: &[&str]) -> CapabilityValue {
    CapabilityValue::Set(values.iter().map(|v| (*v).to_owned()).collect())
}

impl AdapterFactory for FakeVideoFactory {
    fn id(&self) -> AdapterId {
        AdapterId::new(self.id)
    }
    fn display_name(&self) -> &str {
        self.id
    }
    fn probe(&self) -> Result<CapabilitySet, ProbeError> {
        let caps = CapabilitySet::new()
            .with(codec_caps::VIDEO_ENCODE, set(&["h264"]))
            .with(codec_caps::INPUT_MEMORY, set(&["system"]))
            .with(codec_caps::INPUT_PIXEL_FORMAT, set(&["nv12"]));
        Ok(if self.hardware {
            caps.with(codec_caps::HARDWARE, CapabilityValue::Flag(true))
        } else {
            caps
        })
    }
}

impl VideoEncoderFactory for FakeVideoFactory {
    fn create(&self, config: &VideoEncoderConfig) -> Result<Box<dyn VideoEncoder>, CreateError> {
        if self.broken {
            return Err(CreateError::Unsupported {
                what: "no device (test)".into(),
            });
        }
        let (format, extradata) = if self.matroska {
            (
                BitstreamFormat::LengthPrefixed { length_size: 4 },
                TEST_AVCC,
            )
        } else {
            (BitstreamFormat::AnnexB, &b"sps-pps"[..])
        };
        Ok(Box::new(FakeVideo {
            stream: StreamDescriptor::new(
                CodecId::H264,
                format,
                Bytes::from_static(extradata),
                StreamParams::video(config.format, config.frame_rate),
            ),
            pending: Vec::new(),
        }))
    }
}

struct FakeVideo {
    stream: StreamDescriptor,
    pending: Vec<EncodedPacket>,
}

impl VideoEncoder for FakeVideo {
    fn stream(&self) -> &StreamDescriptor {
        &self.stream
    }
    fn submit(&mut self, frame: &VideoFrame) -> Result<(), EncodeError> {
        let t = frame.timestamp();
        let data: &'static [u8] = match self.stream.bitstream {
            // One IDR slice NAL unit of one byte.
            BitstreamFormat::LengthPrefixed { .. } => &[0, 0, 0, 2, 0x65, 9],
            _ => b"frame",
        };
        let packet = EncodedPacket::new(
            CodecId::H264,
            self.stream.bitstream,
            t,
            t,
            true,
            Bytes::from_static(data),
        )
        .map_err(|e| EncodeError::InvalidInput(format!("{e:?}")))?;
        self.pending.push(packet);
        Ok(())
    }
    fn drain(&mut self, out: &mut Vec<EncodedPacket>) -> Result<(), EncodeError> {
        out.append(&mut self.pending);
        Ok(())
    }
    fn reconfigure(&mut self, _: &EncoderChange) -> Result<(), EncodeError> {
        Ok(())
    }
    fn flush(&mut self, out: &mut Vec<EncodedPacket>) -> Result<(), EncodeError> {
        self.drain(out)
    }
}

/// Writes a header, the packets' bytes and a trailer.
struct FakeMuxerFactory;

impl AdapterFactory for FakeMuxerFactory {
    fn id(&self) -> AdapterId {
        AdapterId::new("test.muxer")
    }
    fn display_name(&self) -> &str {
        "test muxer"
    }
    fn probe(&self) -> Result<CapabilitySet, ProbeError> {
        Ok(CapabilitySet::new().with(mux_caps::CONTAINER, set(&["matroska"])))
    }
}

impl MuxerFactory for FakeMuxerFactory {
    fn create(&self, _: &MuxerConfig) -> Result<Box<dyn Muxer>, rbs_mux::CreateError> {
        Ok(Box::new(FakeMuxer))
    }
}

struct FakeMuxer;

const HEADER: &[u8] = b"RBS-TEST";
const TRAILER: &[u8] = b"END";

impl Muxer for FakeMuxer {
    fn begin(&mut self, out: &mut Vec<MuxChunk>) -> Result<(), rbs_mux::MuxError> {
        out.push(MuxChunk::new(ChunkKind::Header, Bytes::from_static(HEADER)));
        Ok(())
    }
    fn write(
        &mut self,
        _: StreamIndex,
        packet: &EncodedPacket,
        out: &mut Vec<MuxChunk>,
    ) -> Result<(), rbs_mux::MuxError> {
        out.push(MuxChunk::new(
            ChunkKind::Media {
                keyframe: packet.keyframe(),
                timestamp: packet.dts(),
            },
            packet.data().clone(),
        ));
        Ok(())
    }
    fn finish(&mut self, out: &mut Vec<MuxChunk>) -> Result<(), rbs_mux::MuxError> {
        out.push(MuxChunk::new(
            ChunkKind::Trailer,
            Bytes::from_static(TRAILER),
        ));
        Ok(())
    }
}

const BROKEN: &str = "test.video-broken";
pub(crate) const WORKING: &str = "test.video-working";

/// The recording test host on the given capture adapter (preview off), for tests
/// that change targets while a recording shows them.
pub(crate) fn recording_host(
    gpu: Arc<GpuContext>,
    clock: &TestClock,
    capture: Arc<TestCaptureFactory>,
) -> (StudioHost, Receiver<Update>) {
    spawn_host_hw(gpu, clock, HostConfig::desktop(), false, false, capture)
}

fn host(gpu: Arc<GpuContext>, clock: &TestClock) -> (StudioHost, Receiver<Update>) {
    host_with(gpu, clock, None)
}

/// [`host`], panicking once at `fault` (ADR-0055).
fn host_with(
    gpu: Arc<GpuContext>,
    clock: &TestClock,
    fault: Option<Fault>,
) -> (StudioHost, Receiver<Update>) {
    let mut config = HostConfig::desktop();
    config.fault = fault;
    spawn_host(gpu, clock, config)
}

/// The test host with `config` (its preview is turned off).
fn spawn_host(
    gpu: Arc<GpuContext>,
    clock: &TestClock,
    config: HostConfig,
) -> (StudioHost, Receiver<Update>) {
    spawn_host_hw(
        gpu,
        clock,
        config,
        false,
        false,
        Arc::new(TestCaptureFactory::new()),
    )
}

/// [`spawn_host`], the broken encoder declaring itself a hardware one when
/// `broken_hardware`: a separate file then never falls to the working (software) one.
fn spawn_host_hw(
    gpu: Arc<GpuContext>,
    clock: &TestClock,
    config: HostConfig,
    broken_hardware: bool,
    matroska: bool,
    capture: Arc<TestCaptureFactory>,
) -> (StudioHost, Receiver<Update>) {
    spawn_host_input(
        gpu,
        clock,
        config,
        (broken_hardware, matroska),
        capture,
        None,
        None,
    )
}

/// [`spawn_host_hw`] with the process's input monitor (the cursor track, ADR-0247) and
/// a media adapter.
pub(crate) fn spawn_host_input(
    gpu: Arc<GpuContext>,
    clock: &TestClock,
    mut config: HostConfig,
    (broken_hardware, matroska): (bool, bool),
    capture: Arc<TestCaptureFactory>,
    input: Option<rbs_input::InputMonitor>,
    media: Option<Arc<rbs_media_decode_test::ScriptFactory>>,
) -> (StudioHost, Receiver<Update>) {
    let (tx, rx) = mpsc::channel();
    let clock = clock.clone();
    config.preview = None;
    config.chapters = matroska.then(|| Arc::new(crate::chapters::MatroskaChapters) as _);
    let host = StudioHost::spawn(
        config,
        move || {
            let mut a = RecordAdapters::new();
            a.sources.register_capture(capture).unwrap();
            a.sources
                .register_audio(Arc::new(TestAudioBackend::new()))
                .unwrap();
            a.sources
                .register_text(Arc::new(rbs_text_test::FakeTextRenderer::new()));
            for (id, broken) in [(BROKEN, true), (WORKING, false)] {
                a.video_encoders
                    .register(Arc::new(FakeVideoFactory {
                        id,
                        broken,
                        hardware: broken && broken_hardware,
                        matroska,
                    }))
                    .unwrap();
            }
            a.audio_encoders
                .register(Arc::new(FakeAacFactory::new()))
                .unwrap();
            if matroska {
                a.muxers
                    .register(Arc::new(rbs_mux_matroska::MatroskaMuxerFactory))
                    .unwrap();
            } else {
                a.muxers.register(Arc::new(FakeMuxerFactory)).unwrap();
            }
            // Separate audio files are 24-bit PCM in WAV (ADR-0086).
            a.audio_encoders
                .register(Arc::new(rbs_codec_pcm::PcmEncoderFactory))
                .unwrap();
            a.muxers
                .register(Arc::new(rbs_mux_wav::WavMuxerFactory))
                .unwrap();
            a.transports
                .register(Arc::new(rbs_transport_file::FileTransportFactory))
                .unwrap();
            if let Some(m) = input {
                a.sources.set_input(m);
            }
            if let Some(m) = media {
                a.sources.register_media(m).unwrap();
            }
            (a, Vec::new())
        },
        move || Ok(gpu),
        move || {
            Engine::with_clock(
                Arc::new(clock.clone()),
                EngineConfig::default().swap_timeout(LIMIT),
            )
        },
        crate::watch::forward(tx),
    )
    .unwrap();
    (host, rx)
}

/// The next update `pick` accepts; others are skipped.
fn next<T>(rx: &Receiver<Update>, mut pick: impl FnMut(Update) -> Option<T>) -> T {
    let deadline = std::time::Instant::now() + LIMIT;
    loop {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        let u = rx.recv_timeout(left).expect("the host answered");
        if let Some(t) = pick(u) {
            return t;
        }
    }
}

/// Like [`next`], calling `step` before each short wait for an update.
fn next_while<T>(
    rx: &Receiver<Update>,
    mut step: impl FnMut(),
    mut pick: impl FnMut(Update) -> Option<T>,
) -> T {
    let deadline = std::time::Instant::now() + LIMIT;
    loop {
        assert!(
            std::time::Instant::now() < deadline,
            "the host never answered"
        );
        step();
        if let Ok(u) = rx.recv_timeout(Duration::from_millis(10))
            && let Some(t) = pick(u)
        {
            return t;
        }
    }
}

fn recording(rx: &Receiver<Update>) -> RecordingUpdate {
    next(rx, |u| match u {
        Update::Recording(r) => Some(r),
        _ => None,
    })
}

fn rows_where(rx: &Receiver<Update>, mut ok: impl FnMut(&[SourceRow]) -> bool) -> Vec<SourceRow> {
    next(rx, |u| match u {
        Update::Sources(rows) if ok(&rows) => Some(rows),
        _ => None,
    })
}

/// Adds a text "Title" and returns its row once the measure off the control thread has
/// replaced the default box: a test that reads or edits the box waits for that.
fn add_text(host: &StudioHost, rx: &Receiver<Update>) -> SourceRow {
    host.send(Command::Api {
        call: Box::new(rbs_api::Command::SourceAdd(rbs_api::request::AddSource {
            type_id: Default::default(),
            stamp: None,
            path: None,
            url: None,
            kind: Some(rbs_api::types::SourceKind::Text),
            adapter: String::new(),
            target: String::new(),
            name: None,
            scene: None,
            global: false,
            with_audio: false,
            text: Some("Title".into()),
        })),
        reply: rbs_studio_host::studio_host::ApiReply::Shown,
    });
    let default = rbs_scene::model::SettingValue::Int(i64::from(rbs_sources::text::DEFAULT_BOX[0]));
    let measured = |r: &SourceRow| {
        r.kind == Some(SourceKind::Text)
            && r.text
                .as_ref()
                .and_then(|t| t.get("width"))
                .is_some_and(|w| *w != default)
    };
    let rows = rows_where(rx, |r| r.iter().any(measured));
    rows.into_iter().find(measured).unwrap()
}

#[test]
fn recordings_start_with_the_picked_encoder_and_stop_into_a_closed_file() {
    let Some(gpu) = gpu() else { return };
    let dir = std::env::temp_dir().join(format!("rbs-app-record-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let clock = TestClock::new();
    let (host, rx) = host(gpu, &clock);
    let cannot = next(&rx, |u| match u {
        Update::Started {
            encoders,
            cannot_record,
            ..
        } => {
            assert!(encoders.is_empty(), "{encoders:?}");
            Some(cannot_record)
        }
        Update::Failed(e) => panic!("{e}"),
        _ => None,
    });
    assert_eq!(cannot, None);
    host.send(Command::EnsureEncoders);
    let encoders = next(&rx, |u| match u {
        Update::Encoders {
            encoders,
            cannot_record,
        } => {
            assert_eq!(cannot_record, None);
            Some(encoders)
        }
        Update::Failed(e) => panic!("{e}"),
        _ => None,
    });
    let ids: Vec<&str> = encoders.iter().map(|e| e.id.as_str()).collect();
    assert!(ids.contains(&BROKEN) && ids.contains(&WORKING), "{ids:?}");

    // A display: closed while nothing shows or records it.
    let display = {
        let t = crate::listed(&host, &rx, SourceKind::Screen);
        t[0].clone()
    };
    host.send(crate::add_source(SourceKind::Screen, &display));
    rows_where(&rx, |r| r.len() == 1 && r[0].status == SourceStatus::Idle);

    // The picked encoder is the only one tried: it cannot open, so nothing records and
    // no file is left behind.
    let first = dir.join("sub").join("first.mkv");
    crate::record_into(&host, first.clone(), Some(BROKEN));
    match recording(&rx) {
        RecordingUpdate::NotStarted(why) => assert!(why.english().contains(BROKEN), "{why}"),
        other => panic!("{other:?}"),
    }
    assert!(!first.exists());

    // Automatic: the broken one is passed over. The folder is made; the display opens
    // because the recording shows it.
    crate::record_into(&host, first.clone(), None);
    match recording(&rx) {
        RecordingUpdate::Started {
            path,
            video_encoder,
            audio_encoder,
            separate,
            left_out,
        } => {
            assert!(separate.is_empty());
            assert_eq!(left_out, 0);
            assert_eq!(path, first);
            assert_eq!(video_encoder, WORKING);
            assert!(audio_encoder.is_some());
        }
        other => panic!("{other:?}"),
    }
    rows_where(&rx, |r| {
        r.len() == 1 && r[0].status == SourceStatus::Running
    });

    // One recording at a time.
    crate::record_into(&host, dir.join("second.mkv"), None);
    match recording(&rx) {
        RecordingUpdate::NotStarted(why) => assert!(why.english().contains("already"), "{why}"),
        other => panic!("{other:?}"),
    }

    // Stop ends the video and waits for its tail (ADR-0045). Nothing renders on the
    // still clock, so the host stops once `END_TAIL_LIMIT` has passed on it: the test
    // moves the clock until the answer comes (it cannot know when the host ended).
    host.send(Command::Api {
        call: Box::new(rbs_api::Command::RecordStop(rbs_api::request::OnCanvases {
            canvas: Some(rbs_api::types::OutputTarget::Main),
        })),
        reply: rbs_studio_host::studio_host::ApiReply::Quiet,
    });
    let stopped = next_while(
        &rx,
        || clock.advance(END_TAIL_LIMIT),
        |u| match u {
            Update::Recording(r) => Some(r),
            _ => None,
        },
    );
    match stopped {
        RecordingUpdate::Stopped { path, failure, .. } => {
            assert_eq!(path, first);
            assert_eq!(failure, None);
        }
        other => panic!("{other:?}"),
    }
    // The output wrote the header and, on stop, the trailer, and closed the file.
    let written = std::fs::read(&first).unwrap();
    assert!(written.starts_with(HEADER), "{written:?}");
    assert!(written.ends_with(TRAILER), "{written:?}");
    rows_where(&rx, |r| r.len() == 1 && r[0].status == SourceStatus::Idle);

    // An existing file is never replaced.
    crate::record_into(&host, first.clone(), None);
    match recording(&rx) {
        RecordingUpdate::NotStarted(why) => {
            assert!(why.english().contains("already exists"), "{why}")
        }
        other => panic!("{other:?}"),
    }

    drop(host);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A started host with one display source, ready to record.
fn ready(gpu: Arc<GpuContext>, clock: &TestClock, fault: Fault) -> (StudioHost, Receiver<Update>) {
    let (host, rx) = host_with(gpu, clock, Some(fault));
    next(&rx, |u| match u {
        Update::Started { .. } => Some(()),
        Update::Failed(e) => panic!("{e}"),
        _ => None,
    });
    let display = {
        let t = crate::listed(&host, &rx, SourceKind::Screen);
        t[0].clone()
    };
    host.send(crate::add_source(SourceKind::Screen, &display));
    rows_where(&rx, |r| r.len() == 1);
    (host, rx)
}

/// Marks a source to record separately, as the window does (`source.set_record_separately`).
fn mark(id: rbs_scene::model::SourceId, patch: RecordPatch) -> Command {
    Command::Api {
        call: Box::new(patch.call(id)),
        reply: rbs_studio_host::studio_host::ApiReply::Shown,
    }
}

/// Stops the recording and returns how it ended, moving the clock so its tail ends.
fn stop_recording(host: &StudioHost, rx: &Receiver<Update>, clock: &TestClock) -> RecordingUpdate {
    host.send(Command::Api {
        call: Box::new(rbs_api::Command::RecordStop(rbs_api::request::OnCanvases {
            canvas: Some(rbs_api::types::OutputTarget::Main),
        })),
        reply: rbs_studio_host::studio_host::ApiReply::Quiet,
    });
    next_while(
        rx,
        || clock.advance(END_TAIL_LIMIT),
        |u| match u {
            Update::Recording(r) => Some(r),
            Update::Failed(e) => panic!("the studio failed: {e}"),
            _ => None,
        },
    )
}

#[test]
fn a_start_that_panics_after_the_output_started_stops_that_output() {
    let Some(gpu) = gpu() else { return };
    let dir = std::env::temp_dir().join(format!("rbs-app-fault-start-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let clock = TestClock::new();
    let (host, rx) = ready(gpu, &clock, Fault::AfterOutputStart);

    // The start panics once the output runs: the UI gets its answer, and the output
    // the host never tracked is stopped.
    let lost = dir.join("lost.mkv");
    crate::record_into(&host, lost.clone(), None);
    match recording(&rx) {
        RecordingUpdate::NotStarted(why) => assert_eq!(why, rbs_crash::CAUGHT_TEXT),
        other => panic!("{other:?}"),
    }
    let stopped = next(&rx, |u| match u {
        Update::Recovered { stopped } => Some(stopped),
        _ => None,
    });
    assert_eq!(stopped, 1);
    // Nothing counts as running: the next recording starts and stops normally.
    let next_file = dir.join("next.mkv");
    crate::record_into(&host, next_file.clone(), None);
    match recording(&rx) {
        RecordingUpdate::Started { path, .. } => assert_eq!(path, next_file),
        other => panic!("{other:?}"),
    }
    match stop_recording(&host, &rx, &clock) {
        RecordingUpdate::Stopped { failure, .. } => assert_eq!(failure, None),
        other => panic!("{other:?}"),
    }
    assert!(std::fs::read(&next_file).unwrap().ends_with(TRAILER));
    drop(host);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_stop_that_panics_half_way_still_ends_the_recording() {
    let Some(gpu) = gpu() else { return };
    let dir = std::env::temp_dir().join(format!("rbs-app-fault-stop-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let clock = TestClock::new();
    let (host, rx) = ready(gpu, &clock, Fault::InRecordingStop);

    let file = dir.join("take.mkv");
    crate::record_into(&host, file.clone(), None);
    match recording(&rx) {
        RecordingUpdate::Started { .. } => {}
        other => panic!("{other:?}"),
    }
    // The stop panics after the output stopped: recovery ends the recording, says why,
    // and the file is complete.
    match stop_recording(&host, &rx, &clock) {
        RecordingUpdate::Stopped { path, failure, .. } => {
            assert_eq!(path, file);
            assert!(failure.is_some_and(|f| f.english().contains("internal error")));
        }
        other => panic!("{other:?}"),
    }
    assert!(std::fs::read(&file).unwrap().ends_with(TRAILER));

    // The host does not think a recording still runs.
    let again = dir.join("again.mkv");
    crate::record_into(&host, again.clone(), None);
    match recording(&rx) {
        RecordingUpdate::Started { path, .. } => assert_eq!(path, again),
        other => panic!("{other:?}"),
    }
    let _ = stop_recording(&host, &rx, &clock);
    drop(host);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_crop_keeps_the_scale_is_one_undo_step_and_regions_fit_the_canvas() {
    let Some(gpu) = gpu() else { return };
    let dir = std::env::temp_dir().join(format!("rbs-app-crop-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let clock = TestClock::new();
    // A recording keeps the display running, so its capture reports a picture size.
    let (host, rx) = host(gpu, &clock);
    next(&rx, |u| match u {
        Update::Started { .. } => Some(()),
        Update::Failed(e) => panic!("{e}"),
        _ => None,
    });
    let display = {
        let t = crate::listed(&host, &rx, SourceKind::Screen);
        t[0].clone()
    };
    host.send(crate::add_source(SourceKind::Screen, &display));
    rows_where(&rx, |r| r.len() == 1);
    crate::record_into(&host, dir.join("crop.mkv"), None);
    assert!(matches!(recording(&rx), RecordingUpdate::Started { .. }));
    // The picture size arrives once the capture opened (ADR-0058).
    let rows = rows_where(&rx, |r| r.len() == 1 && r[0].picture.is_some());
    let (item, (w, h)) = (rows[0].item.get(), rows[0].picture.unwrap());
    let before = rows[0].layout.unwrap();
    let scale = before.size[0] / w as f32;

    // The right half cut: half as wide, same scale, the left edge stays.
    let right = w - w / 2;
    let main = rbs_studio_host::studio_host::OutputCanvas::Main;
    host.send(crate::set_crop(item, [0, 0, right, 0], true, main, 0, 1));
    let rows = rows_where(&rx, |r| r[0].layout.is_some_and(|l| l.crop.right == right));
    let cut = rows[0].layout.unwrap();
    assert!(
        (cut.size[0] - (w / 2) as f32 * scale).abs() < 0.01,
        "{cut:?}"
    );
    assert_eq!(cut.size[1], before.size[1]);
    assert_eq!(cut.position, before.position);
    // The rows, then the undo history, then the answer.
    let undo = next(&rx, |u| match u {
        Update::History { undo, .. } => Some(undo),
        _ => None,
    });
    assert_eq!(undo.map(|s| s.kind), Some(EditKind::Crop));
    assert!(next(&rx, |u| match u {
        Update::ApiAnswer { ticket: 1, result } => Some(result.is_ok()),
        _ => None,
    }));

    // A crop that leaves nothing is refused and answered.
    host.send(crate::set_crop(
        item,
        [w / 2, 0, w - w / 2, 0],
        true,
        main,
        0,
        2,
    ));
    assert!(!next(&rx, |u| match u {
        Update::ApiAnswer { ticket: 2, result } => Some(result.is_ok()),
        Update::Sources(r) => panic!("a refused crop changed the rows: {r:?}"),
        _ => None,
    }));

    // Undo brings the whole picture and its box back.
    host.send(Command::Api {
        call: Box::new(rbs_api::Command::EditUndo),
        reply: rbs_studio_host::studio_host::ApiReply::QuietIf(rbs_api::ErrorKind::Conflict),
    });
    let rows = rows_where(&rx, |r| r[0].layout.is_some_and(|l| l.crop.right == 0));
    assert_eq!(rows[0].layout.unwrap(), before);

    // The right half, fitted to the canvas.
    host.send(Command::Api {
        call: Box::new(rbs_api::Command::ItemSetShownRegion(
            rbs_api::request::SetItemShownRegion {
                item: rows[0].item.get(),
                region: rbs_api::request::ShownRegion::RightHalf,
                canvas: rbs_api::types::OutputCanvas::Main,
            },
        )),
        reply: rbs_studio_host::studio_host::ApiReply::Shown,
    });
    let rows = rows_where(&rx, |r| r[0].layout.is_some_and(|l| l.crop.left == w / 2));
    let half = rows[0].layout.unwrap();
    let (cw, ch) = (1920.0, 1080.0);
    let (hw, hh) = ((w - w / 2) as f32, h as f32);
    let k = (cw / hw).min(ch / hh);
    assert!((half.size[0] - hw * k).abs() < 0.01, "{half:?}");
    assert!((half.size[1] - hh * k).abs() < 0.01, "{half:?}");
    assert!(
        (half.position[0] - (cw - hw * k) / 2.0).abs() < 0.01,
        "{half:?}"
    );
    stop_recording(&host, &rx, &clock);
    drop(host);
    let _ = std::fs::remove_dir_all(&dir);
}

/// ADR-0204: `area.set` with both parts writes the source region first (the item is
/// re-fitted to its aspect), then the crop against that layout, as one undo step.
#[test]
fn a_both_scopes_area_is_one_undo_step_region_first_then_crop() {
    let Some(gpu) = gpu() else { return };
    let dir = std::env::temp_dir().join(format!("rbs-app-area-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let clock = TestClock::new();
    let (host, rx) = host(gpu, &clock);
    next(&rx, |u| match u {
        Update::Started { .. } => Some(()),
        Update::Failed(e) => panic!("{e}"),
        _ => None,
    });
    let display = crate::listed(&host, &rx, SourceKind::Screen)[0].clone();
    host.send(crate::add_source(SourceKind::Screen, &display));
    rows_where(&rx, |r| r.len() == 1);
    crate::record_into(&host, dir.join("area.mkv"), None);
    assert!(matches!(recording(&rx), RecordingUpdate::Started { .. }));
    let rows = rows_where(&rx, |r| r.len() == 1 && r[0].picture.is_some());
    let (item, (w, h)) = (rows[0].item.get(), rows[0].picture.unwrap());
    let before = rows[0].layout.unwrap();

    let part = |insets: [u32; 4]| rbs_api::request::AreaPart {
        insets: Some(Some(insets)),
        preset: None,
        zoom: None,
    };
    host.send(Command::Api {
        call: Box::new(rbs_api::Command::AreaSet(rbs_api::request::SetArea {
            item,
            source_part: Some(part([w / 4, 0, 0, 0])),
            scene_part: Some(part([0, 0, w / 4, 0])),
            ..Default::default()
        })),
        reply: rbs_studio_host::studio_host::ApiReply::Ticket(1),
    });
    let rows = rows_where(&rx, |r| r[0].layout.is_some_and(|l| l.crop.right == w / 4));
    let after = rows[0].layout.unwrap();
    // The crop is the item's; its box has the aspect of what both leave: w/2 by h.
    assert_eq!(after.crop.left, 0);
    let aspect = after.size[0] / after.size[1];
    assert!(
        (aspect - (w / 2) as f32 / h as f32).abs() < 1e-3,
        "{after:?} {w}x{h}"
    );
    let undo = next(&rx, |u| match u {
        Update::History { undo, .. } => Some(undo),
        _ => None,
    });
    assert_eq!(undo.map(|s| s.kind), Some(EditKind::VisibleArea));
    assert!(next(&rx, |u| match u {
        Update::ApiAnswer { ticket: 1, result } => Some(result.is_ok()),
        _ => None,
    }));

    // One undo brings back the region, the crop and the box.
    host.send(Command::Api {
        call: Box::new(rbs_api::Command::EditUndo),
        reply: rbs_studio_host::studio_host::ApiReply::QuietIf(rbs_api::ErrorKind::Conflict),
    });
    let rows = rows_where(&rx, |r| r[0].layout.is_some_and(|l| l.crop.right == 0));
    assert_eq!(rows[0].layout.unwrap(), before);
    stop_recording(&host, &rx, &clock);
    drop(host);
    let _ = std::fs::remove_dir_all(&dir);
}

/// ADR-0086: a microphone marked to record separately gets its own WAV next to the
/// master, in one folder with the manifest; `iso: false` and an unmarked collection
/// record one file as before, and the mark is one undo step.
#[test]
fn a_marked_microphone_records_its_own_file_next_to_the_master() {
    let Some(gpu) = gpu() else { return };
    let dir = std::env::temp_dir().join(format!("rbs-app-iso-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let clock = TestClock::new();
    let (host, rx) = host(gpu, &clock);
    next(&rx, |u| match u {
        Update::Started { .. } => Some(()),
        Update::Failed(e) => panic!("{e}"),
        _ => None,
    });
    for kind in [SourceKind::Screen, SourceKind::AudioInput] {
        let target = crate::listed(&host, &rx, kind)[0].clone();
        host.send(crate::add_source(kind, &target));
    }
    let rows = rows_where(&rx, |r| r.len() == 2);
    let mic = rows
        .iter()
        .find(|r| r.kind == Some(SourceKind::AudioInput))
        .unwrap()
        .clone();
    assert!(rows.iter().all(|r| r.record_separately.is_none()));

    // Nothing marked: one file, as before.
    let plain = dir.join("plain.mkv");
    crate::record_into(&host, plain.clone(), None);
    assert!(matches!(recording(&rx), RecordingUpdate::Started { .. }));
    stop_recording(&host, &rx, &clock);
    assert!(plain.is_file());
    assert!(!dir.join("plain").exists());

    host.send(mark(mic.id, RecordPatch::enabled(true)));
    rows_where(&rx, |r| {
        r.iter()
            .any(|r| r.id == mic.id && r.record_separately.audio)
    });

    // Marked, `iso` off (as `record.start_to_file` and `iso: false` ask): still one file.
    let single = dir.join("single.mkv");
    crate::record_into(&host, single.clone(), None);
    match recording(&rx) {
        RecordingUpdate::Started { separate, .. } => assert!(separate.is_empty()),
        other => panic!("{other:?}"),
    }
    stop_recording(&host, &rx, &clock);
    assert!(single.is_file());

    // Marked and `iso` on: a folder with the master, the microphone and the manifest.
    let take = dir.join("take.mkv");
    crate::record_with_tracks(&host, take.clone(), None);
    // `record.start` names the take by the time; its folder holds the master.
    let folder = match recording(&rx) {
        RecordingUpdate::Started { path, separate, .. } => {
            assert_eq!(path.file_name().unwrap(), "master.mkv");
            assert_eq!(path.parent().unwrap().parent().unwrap(), dir.join("take"));
            // The Outputs card names the sources written as files of their own.
            assert_eq!(separate, vec![format!("{} (sound)", mic.name)]);
            path.parent().unwrap().to_owned()
        }
        other => panic!("{other:?}"),
    };
    let manifest = std::fs::read_to_string(folder.join("recording.rbs.toml")).unwrap();
    assert!(
        manifest.contains("kind = \"recording-manifest\""),
        "{manifest}"
    );
    assert!(manifest.contains("name = \"master.mkv\""), "{manifest}");
    assert!(
        manifest.contains(&format!("source_name = \"{}\"", mic.name)),
        "{manifest}"
    );
    // The file is named after the source, made safe for the file system.
    let wavs: Vec<PathBuf> = std::fs::read_dir(&folder)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "wav"))
        .collect();
    assert_eq!(wavs.len(), 1, "{wavs:?}");
    let track = wavs[0].clone();
    let track_name = track.file_name().unwrap().to_str().unwrap();
    assert!(
        manifest.contains(&format!("name = \"{track_name}\"")),
        "{manifest}"
    );
    assert!(
        !manifest.contains(&dir.display().to_string()),
        "no path: {manifest}"
    );
    host.send(Command::Api {
        call: Box::new(rbs_api::Command::RecordStop(rbs_api::request::OnCanvases {
            canvas: Some(rbs_api::types::OutputTarget::Main),
        })),
        reply: rbs_studio_host::studio_host::ApiReply::Quiet,
    });
    let stopped = next_while(
        &rx,
        || clock.advance(END_TAIL_LIMIT),
        |u| match u {
            Update::Recording(r) => Some(r),
            _ => None,
        },
    );
    assert!(
        matches!(stopped, RecordingUpdate::Stopped { failure: None, .. }),
        "{stopped:?}"
    );
    let wav = std::fs::read(&track).unwrap();
    assert!(wav_data_len(&wav) > 0, "the WAV holds sound");
    assert!(
        wav.starts_with(b"RIFF") || wav.starts_with(b"RF64"),
        "{:?}",
        &wav[..wav.len().min(8)]
    );
    let master = std::fs::read(folder.join("master.mkv")).unwrap();
    assert!(master.starts_with(HEADER) && master.ends_with(TRAILER));

    // The mark is one undo step.
    host.send(Command::Api {
        call: Box::new(rbs_api::Command::EditUndo),
        reply: rbs_studio_host::studio_host::ApiReply::QuietIf(rbs_api::ErrorKind::Conflict),
    });
    rows_where(&rx, |r| {
        r.iter()
            .any(|r| r.id == mic.id && r.record_separately.is_none())
    });

    drop(host);
    let _ = std::fs::remove_dir_all(&dir);
}

/// ADR-0086 step 3.5: a screen marked to record separately gets its own video file
/// next to the master, in the recording's container, listed in the manifest; a
/// microphone cannot be marked for a picture, nor a screen as images; ambiguous or
/// unsaved patches are refused.
#[test]
fn a_marked_screen_records_its_own_video_file_next_to_the_master() {
    let Some(gpu) = gpu() else { return };
    let dir = std::env::temp_dir().join(format!("rbs-app-iso-video-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let clock = TestClock::new();
    let (host, rx, display, mic) = marked(gpu, &clock, None);

    for (id, patch) in [
        (
            mic.id,
            RecordPatch {
                video: Some(true),
                ..RecordPatch::default()
            },
        ),
        (
            display.id,
            RecordPatch {
                video: Some(true),
                video_as: Some(VideoAs::Image),
                ..RecordPatch::default()
            },
        ),
        // `enabled` stands for the picture here: both at once are refused.
        (
            display.id,
            RecordPatch {
                enabled: Some(true),
                video: Some(false),
                ..RecordPatch::default()
            },
        ),
        // A form for a picture that is not marked would not be saved.
        (
            display.id,
            RecordPatch {
                video_as: Some(VideoAs::Video),
                ..RecordPatch::default()
            },
        ),
    ] {
        host.send(mark(id, patch));
        next(&rx, |u| match u {
            Update::Error(why) => Some(why),
            Update::Sources(r) => panic!("a refused mark changed the rows: {r:?}"),
            _ => None,
        });
    }
    host.send(mark(display.id, RecordPatch::enabled(true)));
    rows_where(&rx, |r| {
        r.iter()
            .any(|r| r.id == display.id && r.record_separately.video)
    });

    crate::record_with_tracks(&host, dir.join("take.mkv"), None);
    // `record.start` names the take by the time; its folder holds the master.
    let folder = match recording(&rx) {
        RecordingUpdate::Started { path, separate, .. } => {
            assert_eq!(path.file_name().unwrap(), "master.mkv");
            assert_eq!(separate.len(), 2, "{separate:?}");
            assert!(
                separate.contains(&format!("{} (video)", display.name)),
                "{separate:?}"
            );
            path.parent().unwrap().to_owned()
        }
        other => panic!("{other:?}"),
    };
    let manifest = std::fs::read_to_string(folder.join("recording.rbs.toml")).unwrap();
    assert!(manifest.contains("role = \"video\""), "{manifest}");
    let videos: Vec<PathBuf> = std::fs::read_dir(&folder)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "mkv"))
        .filter(|p| p.file_stem().is_some_and(|s| s != "master"))
        .collect();
    assert_eq!(videos.len(), 1, "{videos:?}");
    let name = videos[0].file_name().unwrap().to_str().unwrap().to_owned();
    assert!(
        manifest.contains(&format!("name = \"{name}\"")),
        "{manifest}"
    );
    match stop_recording(&host, &rx, &clock) {
        RecordingUpdate::Stopped { failure, .. } => assert_eq!(failure, None),
        other => panic!("{other:?}"),
    }
    let file = std::fs::read(&videos[0]).unwrap();
    assert!(file.starts_with(HEADER) && file.ends_with(TRAILER));

    drop(host);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A text source's box cannot change while a take writes its separate picture track
/// (ADR-0129 decision 5): an edit is refused with a reason, an undo that would change it
/// is stepped back and refused; after the take both work again.
#[test]
fn a_text_box_is_locked_while_a_take_records_its_picture_separately() {
    let Some(gpu) = gpu() else { return };
    let dir = std::env::temp_dir().join(format!("rbs-app-text-box-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let clock = TestClock::new();
    let (host, rx) = host(gpu, &clock);
    next(&rx, |u| match u {
        Update::Started { .. } => Some(()),
        Update::Failed(e) => panic!("{e}"),
        _ => None,
    });
    let text = add_text(&host, &rx);
    let width = |w: i64| {
        let mut patch = std::collections::BTreeMap::new();
        patch.insert("width".to_owned(), serde_json::json!(w));
        crate::set_settings(text.id, patch, 0)
    };
    // A box change before the take, to undo during it.
    host.send(width(300));
    host.send(mark(text.id, RecordPatch::enabled(true)));
    rows_where(&rx, |r| {
        r.iter()
            .any(|r| r.id == text.id && r.record_separately.video)
    });
    crate::record_with_tracks(&host, dir.join("take.mkv"), None);
    match recording(&rx) {
        RecordingUpdate::Started { separate, .. } => {
            assert!(
                separate.iter().any(|s| s.starts_with(&text.name)),
                "{separate:?}"
            );
        }
        other => panic!("{other:?}"),
    }

    host.send(width(320));
    let why = next(&rx, |u| match u {
        Update::Error(why) => Some(why),
        _ => None,
    });
    assert!(
        why.english().contains("Stop recording to change the box"),
        "{why}"
    );
    // Undo the mark first, then the earlier box change: the box step is refused.
    host.send(Command::Api {
        call: Box::new(rbs_api::Command::EditUndo),
        reply: rbs_studio_host::studio_host::ApiReply::QuietIf(rbs_api::ErrorKind::Conflict),
    });
    host.send(Command::Api {
        call: Box::new(rbs_api::Command::EditUndo),
        reply: rbs_studio_host::studio_host::ApiReply::QuietIf(rbs_api::ErrorKind::Conflict),
    });
    let why = next(&rx, |u| match u {
        Update::Error(why) => Some(why),
        _ => None,
    });
    assert!(
        why.english().contains("Stop recording to change the box"),
        "{why}"
    );

    match stop_recording(&host, &rx, &clock) {
        RecordingUpdate::Stopped { failure, .. } => assert_eq!(failure, None),
        other => panic!("{other:?}"),
    }
    // After the take the same edit goes through.
    host.send(width(320));
    // The list answers behind the edit; a refusal would come first.
    let mut errors = Vec::new();
    let _ = crate::listed_seeing(&host, &rx, SourceKind::Screen, |u| {
        if let Update::Error(why) = u {
            errors.push(why.clone());
        }
    });
    assert!(errors.is_empty(), "refused after the take: {errors:?}");
    drop(host);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A dragged field sends each value it passes (design system NumberField, live): the
/// patches of one drag share a gesture and undo as one step.
#[test]
fn the_patches_of_one_field_drag_undo_as_one_step() {
    let Some(gpu) = gpu() else { return };
    let clock = TestClock::new();
    let (host, rx) = host(gpu, &clock);
    next(&rx, |u| match u {
        Update::Started { .. } => Some(()),
        Update::Failed(e) => panic!("{e}"),
        _ => None,
    });
    let text = add_text(&host, &rx);
    let int = |r: &SourceRow, key: &str| match r.text.as_ref().unwrap().get(key) {
        Some(rbs_scene::model::SettingValue::Int(i)) => *i,
        other => panic!("{key}: {other:?}"),
    };
    let start = int(&text, "width");
    let width = |w: i64, gesture: u64| {
        let mut patch = std::collections::BTreeMap::new();
        patch.insert("width".to_owned(), serde_json::json!(w));
        crate::set_settings(text.id, patch, gesture)
    };
    // A step before the drag, which must survive its undo.
    host.send(width(start + 5, 0));
    for w in [start + 10, start + 20, start + 30] {
        host.send(width(w, 7));
    }
    rows_where(&rx, |r| {
        r.iter()
            .any(|r| r.id == text.id && int(r, "width") == start + 30)
    });
    host.send(Command::Api {
        call: Box::new(rbs_api::Command::EditUndo),
        reply: rbs_studio_host::studio_host::ApiReply::QuietIf(rbs_api::ErrorKind::Conflict),
    });
    rows_where(&rx, |r| {
        r.iter()
            .any(|r| r.id == text.id && int(r, "width") == start + 5)
    });
    host.send(Command::Api {
        call: Box::new(rbs_api::Command::EditUndo),
        reply: rbs_studio_host::studio_host::ApiReply::QuietIf(rbs_api::ErrorKind::Conflict),
    });
    rows_where(&rx, |r| {
        r.iter()
            .any(|r| r.id == text.id && int(r, "width") == start)
    });
}

/// The Text tab's commands (ADR-0129 decision 13): a text row carries its settings,
/// the font picker gets the families, and Fit box to text sets the box to the text's
/// size, keeps the item's centre and scale, and undoes in one step.
#[test]
fn fit_box_to_text_and_the_font_list_answer_the_text_tab() {
    let Some(gpu) = gpu() else { return };
    let clock = TestClock::new();
    let (host, rx) = host(gpu, &clock);
    next(&rx, |u| match u {
        Update::Started { .. } => Some(()),
        Update::Failed(e) => panic!("{e}"),
        _ => None,
    });
    let text = add_text(&host, &rx);
    let int = |r: &SourceRow, key: &str| match r.text.as_ref().unwrap().get(key) {
        Some(rbs_scene::model::SettingValue::Int(i)) => *i,
        other => panic!("{key}: {other:?}"),
    };
    let fitted = int(&text, "width");
    let item = text.layout.unwrap();
    // The font list is read: answered at once, or pushed once it is (ADR-0163).
    host.send(Command::Api {
        call: Box::new(rbs_api::Command::TextFonts),
        reply: rbs_studio_host::studio_host::ApiReply::QuietTicket(9),
    });
    next(&rx, |u| match u {
        Update::TextFonts(_) => Some(()),
        Update::ApiAnswer {
            ticket: 9,
            result: Ok(_),
        } => Some(()),
        _ => None,
    });
    // A wider box, then fitted again: back to the text's width, same centre.
    let mut patch = std::collections::BTreeMap::new();
    patch.insert("width".to_owned(), serde_json::json!(fitted + 200));
    host.send(crate::set_settings(text.id, patch, 0));
    rows_where(&rx, |r| {
        r.iter()
            .any(|r| r.id == text.id && int(r, "width") == fitted + 200)
    });
    host.send(Command::Api {
        call: Box::new(rbs_api::Command::ItemFitTextBox(
            rbs_api::request::FitTextBox {
                item: text.item.get(),
                canvas: rbs_api::types::OutputCanvas::Main,
            },
        )),
        reply: rbs_studio_host::studio_host::ApiReply::Shown,
    });
    let rows = rows_where(&rx, |r| {
        r.iter()
            .any(|r| r.id == text.id && int(r, "width") == fitted)
    });
    let after = rows.iter().find(|r| r.id == text.id).unwrap();
    let l = after.layout.unwrap();
    let centre = |l: &rbs_scene::model::Layout| {
        [
            l.position[0] + l.size[0] / 2.0,
            l.position[1] + l.size[1] / 2.0,
        ]
    };
    let (a, b) = (centre(&item), centre(&l));
    assert!(
        (a[0] - b[0]).abs() < 0.5 && (a[1] - b[1]).abs() < 0.5,
        "{a:?} {b:?}"
    );
    host.send(Command::Api {
        call: Box::new(rbs_api::Command::EditUndo),
        reply: rbs_studio_host::studio_host::ApiReply::QuietIf(rbs_api::ErrorKind::Conflict),
    });
    rows_where(&rx, |r| {
        r.iter()
            .any(|r| r.id == text.id && int(r, "width") == fitted + 200)
    });
    drop(host);
}

/// Bytes after the header of a WAV file's `data` chunk, as written.
fn wav_data_len(wav: &[u8]) -> usize {
    let mut at = 12;
    while at + 8 <= wav.len() {
        let size = u32::from_le_bytes(wav[at + 4..at + 8].try_into().unwrap()) as usize;
        if &wav[at..at + 4] == b"data" {
            return wav.len() - (at + 8);
        }
        at += 8 + size + (size & 1);
    }
    0
}

/// A host with a display and a microphone, the microphone marked to record separately.
fn marked(
    gpu: Arc<GpuContext>,
    clock: &TestClock,
    fault: Option<Fault>,
) -> (StudioHost, Receiver<Update>, SourceRow, SourceRow) {
    let (host, rx) = host_with(gpu, clock, fault);
    next(&rx, |u| match u {
        Update::Started { .. } => Some(()),
        Update::Failed(e) => panic!("{e}"),
        _ => None,
    });
    for kind in [SourceKind::Screen, SourceKind::AudioInput] {
        let target = crate::listed(&host, &rx, kind)[0].clone();
        host.send(crate::add_source(kind, &target));
    }
    let rows = rows_where(&rx, |r| r.len() == 2);
    let find = |k: SourceKind| rows.iter().find(|r| r.kind == Some(k)).unwrap().clone();
    let (display, mic) = (find(SourceKind::Screen), find(SourceKind::AudioInput));
    host.send(mark(mic.id, RecordPatch::enabled(true)));
    rows_where(&rx, |r| {
        r.iter()
            .any(|r| r.id == mic.id && r.record_separately.audio)
    });
    (host, rx, display, mic)
}

/// The one WAV in `folder`.
fn only_wav(folder: &std::path::Path) -> PathBuf {
    let wavs: Vec<PathBuf> = std::fs::read_dir(folder)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "wav"))
        .collect();
    assert_eq!(wavs.len(), 1, "{wavs:?}");
    wavs[0].clone()
}

/// ADR-0086 decision 5 and ADR-0055: a start that panics after the master started
/// leaves no track running; a master that cannot start removes the folder and the
/// tracks; a picture source cannot be marked for sound; deleting the marked source
/// during the take ends cleanly.
#[test]
fn separate_files_clean_up_after_a_refused_or_panicked_start() {
    let Some(gpu) = gpu() else { return };
    let dir = std::env::temp_dir().join(format!("rbs-app-iso-fail-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let clock = TestClock::new();
    let (host, rx, display, mic) = marked(gpu, &clock, Some(Fault::AfterOutputStart));

    // A picture source has no sound of its own to mark.
    host.send(mark(
        display.id,
        RecordPatch {
            audio: Some(true),
            ..RecordPatch::default()
        },
    ));
    next(&rx, |u| match u {
        Update::Error(why) => Some(why),
        _ => None,
    });

    // The start panics once the master runs (the fault fires once): recovery stops
    // the master and the track, so later takes with tracks start (no "already
    // running"). A crash may leave that take's files; they are not cleaned.
    crate::record_with_tracks(&host, dir.join("lost.mkv"), None);
    match recording(&rx) {
        RecordingUpdate::NotStarted(why) => assert_eq!(why, rbs_crash::CAUGHT_TEXT),
        other => panic!("{other:?}"),
    }
    next(&rx, |u| match u {
        Update::Recovered { .. } => Some(()),
        _ => None,
    });

    // The master's only encoder cannot open: nothing is left behind.
    let broken = dir.join("broken");
    crate::record_with_tracks(&host, dir.join("broken.mkv"), Some(BROKEN));
    assert!(matches!(recording(&rx), RecordingUpdate::NotStarted(_)));
    assert!(std::fs::read_dir(&broken).map_or(true, |mut d| d.next().is_none()));

    crate::record_with_tracks(&host, dir.join("take.mkv"), None);
    // Named by the time: its folder holds the master.
    let folder = match recording(&rx) {
        RecordingUpdate::Started { path, .. } => path.parent().unwrap().to_owned(),
        other => panic!("{other:?}"),
    };

    // The marked microphone is deleted during the take: the take goes on and stops
    // cleanly, and both files are complete.
    host.send(Command::Api {
        call: Box::new(rbs_api::Command::SourceDelete(
            rbs_api::request::SourceRef {
                source: mic.id.get(),
            },
        )),
        reply: rbs_studio_host::studio_host::ApiReply::Shown,
    });
    rows_where(&rx, |r| r.len() == 1);
    match stop_recording(&host, &rx, &clock) {
        RecordingUpdate::Stopped { failure, .. } => assert_eq!(failure, None),
        other => panic!("{other:?}"),
    }
    let wav = std::fs::read(only_wav(&folder)).unwrap();
    assert!(wav.starts_with(b"RIFF") || wav.starts_with(b"RF64"));
    assert!(
        std::fs::read(folder.join("master.mkv"))
            .unwrap()
            .ends_with(TRAILER)
    );

    drop(host);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A disk whose free space the test sets; memory is unsupported.
struct FakeDisk(Arc<AtomicU64>);

impl SystemProbe for FakeDisk {
    fn volume_space(&mut self, _folder: &std::path::Path) -> Probed<VolumeSpace> {
        Probed::Value(VolumeSpace {
            volume: VolumeKey(1),
            free_bytes: self.0.load(AtomicOrdering::SeqCst),
        })
    }
    fn available_memory(&mut self) -> Probed<u64> {
        Probed::Unsupported
    }
}

#[test]
fn a_recording_stops_cleanly_with_the_reason_when_its_disk_reaches_the_reserve() {
    let Some(gpu) = gpu() else { return };
    let dir = std::env::temp_dir().join(format!("rbs-app-protect-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let clock = TestClock::new();
    let free = Arc::new(AtomicU64::new(500 << 20));
    let mut config = HostConfig::desktop();
    let disk = Arc::clone(&free);
    config.system_probe = Some(SystemProbeFactory::new(move || {
        Box::new(FakeDisk(Arc::clone(&disk)))
    }));
    let (host, rx) = spawn_host(gpu, &clock, config);
    next(&rx, |u| match u {
        Update::Started { .. } => Some(()),
        Update::Failed(e) => panic!("{e}"),
        _ => None,
    });
    let (api, mut c) = Client::connect(&host);
    let none = serde_json::json!({});
    // Nothing runs: no guard.
    let idle = c.call("protection.status", none.clone());
    assert_eq!(idle["result"]["data"]["guarded"], false, "{idle}");
    assert_eq!(idle["result"]["data"]["level"], "ok", "{idle}");
    let path = dir.join("full.mkv");
    crate::record_into(&host, path.clone(), Some(WORKING));
    match recording(&rx) {
        RecordingUpdate::Started { .. } => {}
        other => panic!("{other:?}"),
    }
    // 500 MiB is below the 1 GiB reserve: once the probe answered, the guard asks the
    // recording to end, the user is told why, and the tail ends it with that reason.
    // The clock moves a second per wait so the guard steps; no real time is waited for.
    let told = next_while(
        &rx,
        || clock.advance(Duration::from_secs(1)),
        |u| match u {
            // Moving the test clock a whole second skips render ticks, so a render
            // warning may come first; the disk's sentence is the one waited for.
            Update::Error(e) if e.english().contains("disk") => Some(e),
            Update::Recording(r) => panic!("stopped before the user was told: {r:?}"),
            Update::Failed(e) => panic!("the studio failed: {e}"),
            _ => None,
        },
    );
    assert!(
        told.english().contains("before the disk was full"),
        "{told}"
    );
    // While the tail runs (the clock stands still), the API shows why.
    let st = c.call("protection.status", none.clone());
    let data = &st["result"]["data"];
    assert_eq!(data["guarded"], true, "{st}");
    assert_eq!(data["level"], "critical", "{st}");
    assert_eq!(data["disks"][0]["recordings"][0], "main", "{st}");
    assert_eq!(data["alerts"][0]["kind"], "disk", "{st}");
    assert_eq!(data["alerts"][0]["text"], told.english().as_str(), "{st}");
    assert_eq!(data["memory"]["level"], "unavailable", "{st}");
    let stopped = next_while(
        &rx,
        || clock.advance(Duration::from_secs(1)),
        |u| match u {
            Update::Recording(r) => Some(r),
            Update::Failed(e) => panic!("the studio failed: {e}"),
            _ => None,
        },
    );
    match stopped {
        RecordingUpdate::Stopped {
            path: p, failure, ..
        } => {
            assert_eq!(p, path);
            assert_eq!(failure.map(|f| f.english()), Some(told.english()));
        }
        other => panic!("{other:?}"),
    }
    assert!(path.exists(), "the file is complete, not removed");
    // The guard is gone with the last output, after its next round.
    next_while(
        &rx,
        || clock.advance(Duration::from_secs(1)),
        |u| match u {
            Update::Stats(_) => Some(()),
            _ => None,
        },
    );
    let idle = c.call("protection.status", none);
    assert_eq!(idle["result"]["data"]["guarded"], false, "{idle}");
    drop((api, host));
    let _ = std::fs::remove_dir_all(&dir);
}

/// ADR-0237 end to end: a disk at its reserve is a critical problem in the window's list
/// before the recording ends; the list empties when the take ends, and one notice counts
/// the take's problems.
#[test]
fn a_recordings_problems_reach_the_window_and_are_counted_when_the_take_ends() {
    use rbs_studio_host::studio_host::problems::{ProblemKind, ProblemLevel};
    let Some(gpu) = gpu() else { return };
    let dir = std::env::temp_dir().join(format!("rbs-app-problems-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let clock = TestClock::new();
    let free = Arc::new(AtomicU64::new(500 << 20));
    let mut config = HostConfig::desktop();
    let disk = Arc::clone(&free);
    config.system_probe = Some(SystemProbeFactory::new(move || {
        Box::new(FakeDisk(Arc::clone(&disk)))
    }));
    let (host, rx) = spawn_host(gpu, &clock, config);
    next(&rx, |u| match u {
        Update::Started { .. } => Some(()),
        Update::Failed(e) => panic!("{e}"),
        _ => None,
    });
    crate::record_into(&host, dir.join("problems.mkv"), Some(WORKING));
    match recording(&rx) {
        RecordingUpdate::Started { .. } => {}
        other => panic!("{other:?}"),
    }
    let listed = next_while(
        &rx,
        || clock.advance(Duration::from_secs(1)),
        |u| match u {
            Update::Problems(p) if p.iter().any(|p| p.kind == ProblemKind::Disk) => Some(p),
            Update::Recording(r) => panic!("stopped before the window was told: {r:?}"),
            Update::Failed(e) => panic!("the studio failed: {e}"),
            _ => None,
        },
    );
    let disk = listed
        .iter()
        .find(|p| p.kind == ProblemKind::Disk)
        .expect("the disk problem");
    assert_eq!(disk.level, ProblemLevel::Critical);
    assert_eq!(disk.canvas, rbs_api::types::OutputCanvas::Main);
    // The protection stop ends the take: the list empties, then the count comes.
    let mut emptied = false;
    let summary = next_while(
        &rx,
        || clock.advance(Duration::from_secs(1)),
        |u| match u {
            Update::Problems(p) if p.is_empty() => {
                emptied = true;
                None
            }
            Update::Error(e) if e.english().contains("during this take") => Some(e),
            Update::Failed(e) => panic!("the studio failed: {e}"),
            _ => None,
        },
    );
    assert!(emptied, "the strip goes before the count");
    assert!(summary.english().starts_with("There w"), "{summary}");
    drop(host);
    let _ = std::fs::remove_dir_all(&dir);
}

struct ChannelSender(Sender<serde_json::Value>);

impl ConnectionSender for ChannelSender {
    fn try_send(&mut self, text: &Arc<str>) -> Result<(), SendError> {
        self.0
            .send(serde_json::from_str(text).unwrap())
            .map_err(|_| SendError::Closed)
    }

    fn close(&mut self, _reason: CloseReason) {}
}

/// A same-user IPC client of the control API, in memory.
struct Client {
    handle: ConnectionHandle,
    rx: Receiver<serde_json::Value>,
    next: i64,
}

impl Client {
    fn connect(host: &StudioHost) -> (ApiServer, Self) {
        let config = ServerConfig::new(ClientInfo::new("rbs", "test")).unwrap();
        let (api, endpoint) =
            ApiServer::start(config, TokenStore::new(), ApiOptions::new(host.api_waker())).unwrap();
        host.attach_api(endpoint, None);
        let (out_tx, out_rx) = mpsc::channel();
        let handle = api
            .inbox()
            .connect(
                PeerInfo::same_user_ipc(),
                Box::new(ChannelSender(out_tx)),
                Box::new(|| {}),
            )
            .unwrap();
        let mut c = Self {
            handle,
            rx: out_rx,
            next: 1,
        };
        let hello = c.call(
            "session.hello",
            serde_json::json!({"protocols": ["1.28"], "client": {"name": "test", "version": "1"}}),
        );
        assert_eq!(
            hello["result"]["protocol"],
            rbs_api::session::PROTOCOL_VERSION,
            "{hello}"
        );
        (api, c)
    }

    fn call(&mut self, method: &str, params: serde_json::Value) -> serde_json::Value {
        let id = self.next;
        self.next += 1;
        let text =
            serde_json::json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        self.handle.push_message(text.to_string());
        loop {
            let v = self.rx.recv_timeout(LIMIT).expect("an answer");
            if v["id"] == id {
                return v;
            }
        }
    }
}

/// A control API connection to `host` (same-user IPC: every scope).
pub(crate) struct ApiClient {
    _api: rbs_api::ApiServer,
    handle: rbs_api::transport::ConnectionHandle,
    rx: Receiver<serde_json::Value>,
    next: i64,
    /// Events that arrived while an answer was awaited.
    events: Vec<serde_json::Value>,
}

struct JsonSender(mpsc::Sender<serde_json::Value>);

impl rbs_api::transport::ConnectionSender for JsonSender {
    fn try_send(&mut self, text: &Arc<str>) -> Result<(), rbs_api::transport::SendError> {
        self.0
            .send(serde_json::from_str(text).unwrap())
            .map_err(|_| rbs_api::transport::SendError::Closed)
    }

    fn close(&mut self, _reason: rbs_api::transport::CloseReason) {}
}

impl ApiClient {
    pub(crate) fn attach(host: &StudioHost) -> Self {
        Self::attach_with(host, rbs_api::TokenStore::new())
    }

    /// [`ApiClient::attach`] with a server that accepts `tokens`.
    fn attach_with(host: &StudioHost, tokens: rbs_api::TokenStore) -> Self {
        let server =
            rbs_api::session::ServerConfig::new(rbs_api::request::ClientInfo::new("rbs", "test"))
                .unwrap();
        let (api, endpoint) = rbs_api::ApiServer::start(
            server,
            tokens,
            rbs_api::thread::ApiOptions::new(host.api_waker()),
        )
        .unwrap();
        host.attach_api(endpoint, None);
        let (handle, rx) = Self::connect(&api);
        let mut c = Self {
            _api: api,
            handle,
            rx,
            next: 1,
            events: Vec::new(),
        };
        c.hello();
        c
    }

    fn connect(
        api: &rbs_api::ApiServer,
    ) -> (
        rbs_api::transport::ConnectionHandle,
        Receiver<serde_json::Value>,
    ) {
        let (tx, rx) = mpsc::channel();
        let handle = api
            .inbox()
            .connect(
                rbs_api::transport::PeerInfo::same_user_ipc(),
                Box::new(JsonSender(tx)),
                Box::new(|| {}),
            )
            .unwrap();
        (handle, rx)
    }

    fn hello(&mut self) {
        self.call(
            "session.hello",
            serde_json::json!({"protocols": ["1.50"], "client": {"name": "test", "version": "1"}}),
        );
    }

    /// A new session on the same server, with its own `marker.add` budget.
    fn reconnect(&mut self) {
        let (handle, rx) = Self::connect(&self._api);
        self.handle = handle;
        self.rx = rx;
        self.hello();
    }

    pub(crate) fn call(&mut self, method: &str, params: serde_json::Value) -> serde_json::Value {
        let id = self.next;
        self.next += 1;
        let text =
            serde_json::json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        self.handle.push_message(text.to_string());
        loop {
            let v = self.rx.recv_timeout(LIMIT).expect("an answer");
            if v["id"] == id {
                return v;
            }
            if v["method"] == "event" {
                self.events.push(v);
            }
        }
    }

    /// Waits for the studio's next message or `within`, whichever comes first, and
    /// keeps an event for [`ApiClient::event`]. Paces a test that polls a status, so it
    /// stays under the request rate limit without sleeping.
    pub(crate) fn pace(&mut self, within: Duration) {
        if let Ok(v) = self.rx.recv_timeout(within)
            && v["method"] == "event"
        {
            self.events.push(v);
        }
    }

    /// The data of the next `topic` event that `ok` accepts (earlier ones are
    /// dropped); waits with the hang guard only.
    fn event(
        &mut self,
        topic: &str,
        mut ok: impl FnMut(&serde_json::Value) -> bool,
    ) -> serde_json::Value {
        if let Some(i) = self
            .events
            .iter()
            .position(|e| e["params"]["topic"] == topic && ok(&e["params"]["data"]))
        {
            let e = self.events.remove(i);
            self.events.drain(..i);
            return e["params"]["data"].clone();
        }
        self.events.clear();
        loop {
            let v = self.rx.recv_timeout(LIMIT).expect("an event");
            if v["params"]["topic"] == topic && ok(&v["params"]["data"]) {
                return v["params"]["data"].clone();
            }
        }
    }
}

/// Moves the clock until the running recording's output took packets (the Stats update
/// counts them), so its file has a span. Stats come once a second of clock time, so the
/// step sets how many waits that takes: 5 ms steps took 200 (20 s on macOS CI,
/// 2026-12-15); 50 ms steps take 20 and still render several frames.
fn written_some(rx: &Receiver<Update>, clock: &TestClock) {
    next_while(
        rx,
        || clock.advance(WRITE_STEP),
        |u| match u {
            Update::Stats(s) if s.recording.is_some_and(|r| r.packets >= 4) => Some(()),
            _ => None,
        },
    );
}

fn error_kind(answer: &serde_json::Value) -> &serde_json::Value {
    &answer["error"]["data"]["kind"]
}

mod failure;
mod part_two;
mod tracks;
