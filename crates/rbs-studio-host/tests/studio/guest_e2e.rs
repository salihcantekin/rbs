//! A guest pairing end to end (ADR-0139, ADR-0206): two studio hosts in this process,
//! the real WebRTC adapter on this machine's own addresses and real Opus. The guest
//! shares, the host adds it as a guest source, both confirm the check, and the host's
//! microphone comes back to the guest's playback device. The guest's picture encoder
//! and the host's picture decoder are fakes (no H.264 codec in the cloud).
//!
//! Real sockets and real time: `slow_`, run with `--ignored` (ADR-0032).

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use std::sync::Arc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use rbs_audio_io_test::TestAudioBackend;
use rbs_codec::{
    CreateError, EncodeError, EncoderChange, VideoDecodeError, VideoDecoder, VideoDecoderConfig,
    VideoDecoderFactory, VideoEncoder, VideoEncoderConfig, VideoEncoderFactory, caps as codec_caps,
};
use rbs_core::capability::{CapabilitySet, CapabilityValue};
use rbs_core::media::{
    BitstreamFormat, Bytes, CodecId, EncodedPacket, StreamDescriptor, StreamParams, VideoFormat,
    VideoFrame,
};
use rbs_core::registry::{AdapterFactory, AdapterId, ProbeError};
use rbs_engine::Engine;
use rbs_peer::{MediaHandle, PeerReceiver, SessionId};
use rbs_peer_str0m::compact::OnAir;
use rbs_peer_str0m::{ReturnTransports, WebRtcMedia, WebRtcPeerFactory};
use rbs_record::RecordAdapters;
use rbs_studio_host::studio_host::guest_return::{HostOnAir, ReturnLink, ReturnPeer};
use rbs_studio_host::studio_host::{
    HOST_VIEW_PROJECTOR, HostConfig, PeerFactoryHandle, ProjectorState, StudioHost, Update,
};
use rbs_test_support::wait::{eventually, wait_until};
use serde_json::{Value, json};

use crate::record::ApiClient;

/// Hang guard only.
const LIMIT: Duration = Duration::from_secs(30);

/// A 1080p High-profile SPS and its PPS (the guest worker's own test parameter sets),
/// so the host's checks pass the fake pictures.
const SPS: &[u8] = &[
    0x67, 0x64, 0x00, 0x28, 0xAC, 0xD9, 0x40, 0x78, 0x02, 0x27, 0xE5, 0xC0, 0x44, 0x00, 0x00, 0x03,
    0x00, 0x04, 0x00, 0x00, 0x03, 0x00, 0xF0, 0x3C, 0x60, 0xC6, 0x58,
];
const PPS: &[u8] = &[0x68, 0xEB, 0xE3, 0xCB, 0x22, 0xC0];

fn annex_b_keyframe() -> Bytes {
    let mut v = Vec::new();
    for nal in [SPS, PPS, &[0x65, 0x88, 0x84, 0x00][..]] {
        v.extend_from_slice(&[0, 0, 0, 1]);
        v.extend_from_slice(nal);
    }
    Bytes::from(v)
}

/// An H.264 encoder that sends a keyframe of fixed bytes for every picture.
struct FakeH264;

impl AdapterFactory for FakeH264 {
    fn id(&self) -> AdapterId {
        AdapterId::new("test.h264")
    }
    fn display_name(&self) -> &str {
        "test.h264"
    }
    fn probe(&self) -> Result<CapabilitySet, ProbeError> {
        let set = |v: &[&str]| CapabilityValue::Set(v.iter().map(|s| (*s).to_owned()).collect());
        Ok(CapabilitySet::new()
            .with(codec_caps::VIDEO_ENCODE, set(&["h264"]))
            .with(codec_caps::INPUT_MEMORY, set(&["system"]))
            .with(codec_caps::INPUT_PIXEL_FORMAT, set(&["nv12"]))
            .with(
                codec_caps::RECONFIGURE,
                set(&[codec_caps::RECONFIGURE_KEYFRAME]),
            ))
    }
}

/// Keyframe requests that reached a fake encoder 960 pixels wide (the
/// host's return picture; the guest's share is 640x360).
static RETURN_KEYFRAME_ASKS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

impl VideoEncoderFactory for FakeH264 {
    fn create(&self, config: &VideoEncoderConfig) -> Result<Box<dyn VideoEncoder>, CreateError> {
        Ok(Box::new(FakeH264Session {
            stream: StreamDescriptor::new(
                CodecId::H264,
                BitstreamFormat::AnnexB,
                Bytes::from_static(b""),
                StreamParams::video(config.format, config.frame_rate),
            ),
            pending: Vec::new(),
            small: config.format.size.width == 960,
        }))
    }
}

struct FakeH264Session {
    stream: StreamDescriptor,
    pending: Vec<EncodedPacket>,
    small: bool,
}

impl VideoEncoder for FakeH264Session {
    fn stream(&self) -> &StreamDescriptor {
        &self.stream
    }
    fn submit(&mut self, frame: &VideoFrame) -> Result<(), EncodeError> {
        let t = frame.timestamp();
        let packet = EncodedPacket::new(
            CodecId::H264,
            BitstreamFormat::AnnexB,
            t,
            t,
            true,
            annex_b_keyframe(),
        )
        .map_err(|e| EncodeError::InvalidInput(format!("{e:?}")))?;
        self.pending.push(packet);
        Ok(())
    }
    fn drain(&mut self, out: &mut Vec<EncodedPacket>) -> Result<(), EncodeError> {
        out.append(&mut self.pending);
        Ok(())
    }
    fn reconfigure(&mut self, change: &EncoderChange) -> Result<(), EncodeError> {
        if self.small && matches!(change, EncoderChange::RequestKeyframe) {
            RETURN_KEYFRAME_ASKS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        Ok(())
    }
    fn flush(&mut self, out: &mut Vec<EncodedPacket>) -> Result<(), EncodeError> {
        self.drain(out)
    }
}

/// A picture decoder that takes everything and shows nothing.
struct FakeDecoder;

impl AdapterFactory for FakeDecoder {
    fn id(&self) -> AdapterId {
        AdapterId::new("test.h264.decode")
    }
    fn display_name(&self) -> &str {
        "test.h264.decode"
    }
    fn probe(&self) -> Result<CapabilitySet, ProbeError> {
        Ok(CapabilitySet::new().with(
            codec_caps::VIDEO_DECODE,
            CapabilityValue::Set(["h264".to_owned()].into()),
        ))
    }
}

impl VideoDecoderFactory for FakeDecoder {
    fn create(&self, _: &VideoDecoderConfig) -> Result<Box<dyn VideoDecoder>, CreateError> {
        Ok(Box::new(FakeDecoderSession))
    }
}

struct FakeDecoderSession;

impl VideoDecoder for FakeDecoderSession {
    fn output_format(&self) -> Option<VideoFormat> {
        None
    }
    fn submit(&mut self, _: &EncodedPacket) -> Result<(), VideoDecodeError> {
        Ok(())
    }
    fn drain(&mut self, _: &mut Vec<VideoFrame>) -> Result<(), VideoDecodeError> {
        Ok(())
    }
    fn reset(&mut self) -> Result<(), VideoDecodeError> {
        Ok(())
    }
    fn flush(&mut self, _: &mut Vec<VideoFrame>) -> Result<(), VideoDecodeError> {
        Ok(())
    }
    fn stats(&self) -> rbs_codec::DecoderStats {
        rbs_codec::DecoderStats::default()
    }
}

/// The adapter's return switches as the composition root wires them (`rbs-app`
/// `platform.rs`), on this test's own registry.
#[derive(Debug)]
struct Link(Arc<ReturnTransports>);

impl ReturnLink for Link {
    fn register(&self, id: SessionId, media: &MediaHandle) -> bool {
        self.0.register(id, media)
    }
    fn url(&self, id: SessionId) -> String {
        rbs_peer_str0m::return_url(id)
    }
    fn peer(&self, media: &MediaHandle) -> Option<ReturnPeer> {
        WebRtcMedia::peer_return_caps(media).map(|c| ReturnPeer {
            headphones: c.headphones(),
            echo_cancel: c.echo_cancels(),
            exclude_capture: c.excludes_capture(),
        })
    }
    fn authenticated(&self, media: &MediaHandle) -> bool {
        WebRtcMedia::return_authenticated(media)
    }
    fn set_enabled(&self, media: &MediaHandle, on: bool) {
        WebRtcMedia::set_return_enabled(media, on);
    }
    fn receiver(&self, media: &MediaHandle) -> Option<Box<dyn PeerReceiver>> {
        WebRtcMedia::receiver(media).map(|r| Box::new(r) as Box<dyn PeerReceiver>)
    }
    fn set_caps(&self, media: &MediaHandle, caps: ReturnPeer) {
        let mut flags = 0;
        if caps.headphones {
            flags |= rbs_peer_str0m::compact::CAP_HEADPHONES;
        }
        if caps.exclude_capture {
            flags |= rbs_peer_str0m::compact::CAP_EXCLUDE_CAPTURE;
        }
        if caps.echo_cancel {
            flags |= rbs_peer_str0m::compact::CAP_ECHO_CANCEL;
        }
        WebRtcMedia::set_return_caps(media, flags);
    }
    fn set_on_air(&self, media: &MediaHandle, on_air: HostOnAir) {
        WebRtcMedia::set_on_air(
            media,
            match on_air {
                HostOnAir::None => OnAir::None,
                HostOnAir::Recording => OnAir::Recording,
                HostOnAir::Live => OnAir::Live,
            },
        );
    }
    fn host_on_air(&self, media: &MediaHandle) -> Option<HostOnAir> {
        WebRtcMedia::peer_on_air(media).map(|o| match o {
            OnAir::None => HostOnAir::None,
            OnAir::Recording => HostOnAir::Recording,
            OnAir::Live => HostOnAir::Live,
        })
    }
}

/// One studio of the pair, with its own audio devices.
struct Side {
    host: StudioHost,
    audio: Arc<TestAudioBackend>,
    api: ApiClient,
    updates: mpsc::Receiver<Update>,
}

fn side(
    peers: &Arc<WebRtcPeerFactory>,
    returns: &Arc<ReturnTransports>,
    gpu: Arc<rbs_gpu::GpuContext>,
) -> Side {
    let audio = Arc::new(TestAudioBackend::new());
    let (tx, rx) = mpsc::channel();
    let mut config = HostConfig::desktop();
    config.preview = None;
    config.guests = true;
    config.peers = Some(PeerFactoryHandle(peers.clone()));
    config.return_link = Some(Arc::new(Link(returns.clone())));
    let (a_audio, a_peers, a_returns) = (audio.clone(), peers.clone(), returns.clone());
    let host = StudioHost::spawn(
        config,
        move || {
            let mut a = RecordAdapters::new();
            a.sources.register_audio(a_audio).unwrap();
            a.video_encoders.register(Arc::new(FakeH264)).unwrap();
            a.audio_encoders
                .register(Arc::new(rbs_codec_opus::OpusEncoderFactory))
                .unwrap();
            a.transports
                .register(Arc::new(a_peers.share_transports()))
                .unwrap();
            a.transports
                .register(Arc::new(a_returns.as_ref().clone()))
                .unwrap();
            let guest = a.sources.guest_decoding();
            guest.add_video(Arc::new(FakeDecoder));
            guest.set_audio(Arc::new(rbs_codec_opus::OpusDecoderFactory));
            (a, Vec::new())
        },
        move || Ok(gpu),
        Engine::new,
        crate::watch::forward(tx),
    )
    .unwrap();
    loop {
        match rx.recv_timeout(LIMIT).expect("the host started") {
            Update::Started { .. } => break,
            Update::Failed(e) => panic!("{e}"),
            _ => {}
        }
    }
    let api = ApiClient::attach(&host);
    Side {
        host,
        audio,
        api,
        updates: rx,
    }
}

/// The guest opens its Host view (ADR-0206 decision 9): the studio decodes the return
/// picture into a picture the window connects to. Where previews cannot run (Linux),
/// it closes with the reason, after the guest picture node and the playback's tee
/// were set up.
fn host_view(guest: &mut Side) {
    ok(&guest
        .api
        .call("guest.host_feed.set", json!({"window": true})));
    let state = loop {
        match guest
            .updates
            .recv_timeout(LIMIT)
            .expect("a Host view update")
        {
            Update::Projector { id, picture, state }
                if id == HOST_VIEW_PROJECTOR && state != ProjectorState::Suspended =>
            {
                break (state, picture.is_some());
            }
            _ => {}
        }
    };
    if cfg!(any(windows, target_vendor = "apple")) {
        assert_eq!(state, (ProjectorState::Open, true));
    } else {
        assert!(
            matches!(&state.0, ProjectorState::Closed(why) if why.english().contains("preview")),
            "{state:?}"
        );
    }
}

fn ok(answer: &Value) -> &Value {
    assert!(answer.get("error").is_none(), "{answer}");
    &answer["result"]
}

/// Calls `method` until `done` accepts its result, at most about 20 times a second
/// (the API's rate limit); real time only as a hang guard.
fn until(c: &mut ApiClient, method: &str, params: Value, done: impl Fn(&Value) -> bool) -> Value {
    let mut last = Value::Null;
    let held = eventually(LIMIT, || {
        last = c.call(method, params.clone());
        if last.get("error").is_none() && done(&last["result"]) {
            return true;
        }
        c.pace(Duration::from_millis(50));
        false
    });
    assert!(held, "{method} never got there: {last}");
    last["result"].clone()
}

/// Pairs `guest` to `host` (internet mode on this machine's own addresses, the check
/// confirmed on both sides) and returns the host's guest source id: a new one, or
/// `again` paired again (Pair again). Returns the guest's share id too.
fn pair(host: &mut Side, guest: &mut Side, again: Option<u64>) -> (u64, u64) {
    let share = ok(&guest.api.call(
        "guest.share",
        json!({"mode": "internet", "local_only": true, "video": {"width": 640, "height": 360, "bitrate_kbps": 800}}),
    ))["share"]
        .as_u64()
        .unwrap();
    let code = until(
        &mut guest.api,
        "guest.share.code",
        json!({"share": share}),
        |r| r["code"].is_string(),
    )["code"]
        .clone();
    let source = match again {
        Some(source) => {
            ok(&host.api.call(
                "guest.source.pair",
                json!({"source": source, "invite": code}),
            ));
            source
        }
        None => ok(&host.api.call(
            "guest.source.add",
            json!({"invite": code, "local_only": true}),
        ))["source"]
            .as_u64()
            .unwrap(),
    };
    let answer = until(
        &mut host.api,
        "guest.source.answer",
        json!({"source": source}),
        |r| r["answer"].is_string(),
    )["answer"]
        .clone();
    ok(&guest.api.call(
        "guest.share.accept_answer",
        json!({"share": share, "answer": answer}),
    ));
    // Both sides compare the check and confirm it (a skipped check gets no return).
    until(
        &mut guest.api,
        "guest.share.confirm",
        json!({"share": share}),
        |_| true,
    );
    until(
        &mut host.api,
        "guest.source.confirm",
        json!({"source": source}),
        |_| true,
    );
    until(&mut host.api, "guest.status", json!({}), |r| {
        r["data"]["sources"].as_array().is_some_and(|s| {
            s.iter()
                .any(|row| row["source"] == source && row["state"] == "live")
        })
    });
    (source, share)
}

/// Waits until the guest's playback device plays sound.
fn hears(guest: &Side) {
    wait_until("the return sound on the guest's device", LIMIT, || {
        guest.audio.pump_outputs(480) > 0.01
    });
}

/// Waits until the host's Mixer row of `source` has a meter that moves: the guest's
/// sound reaches the strip, not only the master (device test 12-09: the master moved,
/// the guest strip's meter did not).
fn strip_meter_moves(
    host: &mut Side,
    source: u64,
    mut meter: Option<Arc<rbs_audio::LevelMeter>>,
) -> Arc<rbs_audio::LevelMeter> {
    host.host
        .send(rbs_studio_host::studio_host::Command::SetMetersUi(true));
    // What it kept from before does not count.
    if let Some(m) = &meter {
        let _ = m.observe();
    }
    let mut rows_seen = String::new();
    let deadline = std::time::Instant::now() + LIMIT;
    while std::time::Instant::now() < deadline {
        if let Some(m) = &meter {
            let m: &Arc<rbs_audio::LevelMeter> = m;
            if m.observe().peak(0) > 0.0 {
                return Arc::clone(m);
            }
        }
        match host.updates.recv_timeout(Duration::from_millis(100)) {
            Ok(Update::Heard(rows)) => {
                rows_seen = format!(
                    "{:?}",
                    rows.iter()
                        .map(|r| (r.id.get(), r.meter.is_some()))
                        .collect::<Vec<_>>()
                );
                if let Some(row) = rows.iter().find(|r| u64::from(r.id.get()) == source) {
                    meter = row.meter.clone();
                }
            }
            Ok(_) | Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(e) => panic!("{e}"),
        }
    }
    panic!(
        "the guest strip's meter never moved (meter attached: {}; last Mixer rows (id, meter): {rows_seen})",
        meter.is_some()
    );
}

#[test]
#[ignore = "slow: real sockets and real time"]
fn slow_the_hosts_sound_and_picture_reach_the_guest_and_a_reconnect_keeps_the_choice() {
    let Some(gpu) = crate::gpu() else { return };
    let peers = Arc::new(WebRtcPeerFactory::new());
    let returns = Arc::new(ReturnTransports::new());
    let mut host = side(&peers, &returns, gpu.clone());
    let mut guest = side(&peers, &returns, gpu);

    // The host has a microphone (the test device plays a tone).
    let t = ok(&host
        .api
        .call("source.targets", json!({"kind": "audio_input"})))["targets"][0]
        .clone();
    let mic = ok(&host.api.call(
        "source.add",
        json!({"kind": "audio_input", "adapter": t["adapter"], "target": t["target"], "name": "Mic"}),
    ))["source"]
        .as_u64()
        .unwrap();

    // The guest has a microphone too: its sound goes out with the share.
    let gt = ok(&guest
        .api
        .call("source.targets", json!({"kind": "audio_input"})))["targets"][0]
        .clone();
    ok(&guest.api.call(
        "source.add",
        json!({"kind": "audio_input", "adapter": gt["adapter"], "target": gt["target"], "name": "Guest mic"}),
    ));

    // The host's Mixer is open before the guest comes, as in the app.
    host.host
        .send(rbs_studio_host::studio_host::Command::SetMetersUi(true));

    // The guest wears headphones, so the host may send its sound.
    ok(&guest
        .api
        .call("guest.host_feed.set", json!({"headphones": true})));
    let (source, share) = pair(&mut host, &mut guest, None);

    // A call is two-way by default (ADR-0233 decision 1): without being asked, the
    // host sends its microphone and its program, and it hears the muted guest
    // backstage on its monitor.
    until(&mut host.api, "guest.return.status", json!({}), |r| {
        r["returns"][0]["sound"] == "host_mic" && r["returns"][0]["picture"] == "program"
    });
    until(&mut host.api, "monitor.status", json!({}), |r| {
        r["data"]["wanted"] == true
    });
    until(&mut guest.api, "guest.status", json!({}), |r| {
        r["data"]["shares"][0]["host_picture"] == true
    });

    // The host lets the guest on air: the guest strip's own meter moves.
    ok(&host.api.call(
        "source.set_muted",
        json!({"source": source, "muted": false}),
    ));
    let meter = strip_meter_moves(&mut host, source, None);

    // The host chooses its microphone by name (not the default) for this guest.
    until(
        &mut host.api,
        "guest.return.set",
        json!({"source": source, "sound": "sources", "sources": [mic]}),
        |_| true,
    );
    let rows = ok(&host.api.call("guest.return.status", json!({})))["returns"].clone();
    assert_eq!(rows[0]["sound"], "sources", "{rows}");

    // The tone reaches the guest's playback device.
    hears(&guest);
    // The guest is told the host neither records nor streams (ADR-0208 rule 9).
    until(&mut guest.api, "guest.status", json!({}), |r| {
        r["data"]["shares"][0]["host_on_air"] == "none"
    });

    // The host adds its program picture: it reaches the guest (ADR-0206 decision 7).
    ok(&host.api.call(
        "guest.return.set",
        json!({"source": source, "sound": "sources", "sources": [mic], "picture": "program"}),
    ));
    until(&mut guest.api, "guest.status", json!({}), |r| {
        r["data"]["shares"][0]["host_picture"] == true
    });
    hears(&guest);
    host_view(&mut guest);
    // The Host view asks for a keyframe and it reaches the host's return encoder,
    // which owns its chain (robustness audit 2026-12-11: before, only the 2 s
    // periodic keyframe recovered the guest's picture).
    let start = Instant::now();
    while RETURN_KEYFRAME_ASKS.load(std::sync::atomic::Ordering::Relaxed) == 0 {
        assert!(
            start.elapsed() < LIMIT,
            "no keyframe request reached the return"
        );
        host.audio.pump_outputs(480);
        guest.audio.pump_outputs(480);
        std::thread::yield_now();
    }

    // The guest leaves and comes back through Pair again: the host's choice for this
    // guest source comes back with it, not the default (ADR-0206 decision 10).
    ok(&guest.api.call("guest.share.stop", json!({"share": share})));
    pair(&mut host, &mut guest, Some(source));
    // After Connect again the strip's meter still moves (device test 12-09: it did
    // not on SC-PC, only the master did).
    strip_meter_moves(&mut host, source, Some(meter));
    let rows = until(&mut host.api, "guest.return.status", json!({}), |r| {
        r["returns"].as_array().is_some_and(|a| !a.is_empty())
    })["returns"]
        .clone();
    assert_eq!(rows[0]["source"], source, "{rows}");
    assert_eq!(rows[0]["sound"], "sources", "{rows}");
    assert_eq!(rows[0]["sources"], json!([mic]), "{rows}");
    assert_eq!(rows[0]["picture"], "program", "{rows}");
    // Old sound from the first pairing may still sit in the ring: drain it first.
    for _ in 0..50 {
        guest.audio.pump_outputs(4800);
    }
    hears(&guest);
    until(&mut guest.api, "guest.status", json!({}), |r| {
        r["data"]["shares"][0]["host_picture"] == true
    });

    // The host disconnects the guest (ADR-0233 decision 4): the pairing and its
    // return end, the source stays for Pair again.
    ok(&host
        .api
        .call("guest.source.disconnect", json!({"source": source})));
    until(&mut host.api, "guest.return.status", json!({}), |r| {
        r["returns"].as_array().is_some_and(Vec::is_empty)
    });
    let listed = ok(&host.api.call("source.list", json!({})))["data"].clone();
    assert!(
        listed
            .as_array()
            .is_some_and(|a| a.iter().any(|s| s["id"] == source)),
        "the guest source stays: {listed}"
    );
    pair(&mut host, &mut guest, Some(source));

    drop(host.host);
    drop(guest.host);
}
