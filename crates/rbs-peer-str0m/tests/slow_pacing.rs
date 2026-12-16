//! A share at a real bitrate over real sockets keeps its picture with its sound: the
//! sender's pacer must drain at the estimate, not at one packet per socket wait (the
//! 2026-12-09 device test: video held to about 1 Mbit/s fell 20 to 60 s behind the
//! sound, so the host dropped every picture as late and showed black).
//! Slow (real time, sockets, threads), so ignored by default (ADR-0032).

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::time::{Duration, Instant};

use rbs_core::media::{
    AudioFormat, BitstreamFormat, Bytes, CodecId, ColorSpace, EncodedPacket, PixelFormat, Size,
    StreamDescriptor, StreamIndex, StreamParams, VideoFormat,
};
use rbs_core::time::Timestamp;
use rbs_core::timing::FrameRate;
use rbs_peer::{AcceptSettings, InviteSettings, PeerFactory, SideSettings};
use rbs_peer_str0m::media::Track;
use rbs_peer_str0m::{WebRtcMedia, WebRtcPeerFactory};
use rbs_transport::{
    TransportConfig, TransportEvent, TransportFactory, TransportInput, TransportItem,
};

const HANG_GUARD: Duration = Duration::from_secs(30);

fn wait(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < HANG_GUARD, "hang guard: {what}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn descriptors() -> Vec<StreamDescriptor> {
    let video = StreamParams::video(
        VideoFormat::new(
            Size::new(1280, 720),
            PixelFormat::Nv12,
            ColorSpace::BT709_LIMITED,
        ),
        FrameRate::FPS_30,
    );
    vec![
        StreamDescriptor::new(CodecId::H264, BitstreamFormat::AnnexB, Bytes::new(), video),
        StreamDescriptor::new(
            CodecId::Opus,
            BitstreamFormat::Raw,
            Bytes::new(),
            StreamParams::audio(AudioFormat::STEREO_48K, 960),
        ),
    ]
}

fn video_au(i: u64, size: usize, pts_ns: u64) -> EncodedPacket {
    let key = i.is_multiple_of(60);
    let mut au = Vec::new();
    if key {
        au.extend_from_slice(&[0, 0, 0, 1, 0x67, 0x42, 0xc0, 0x1f, 0xda, 0x01, 0x40]);
        au.extend_from_slice(&[0, 0, 0, 1, 0x68, 0xce, 0x3c, 0x80]);
    }
    au.extend_from_slice(&[0, 0, 0, 1, if key { 0x65 } else { 0x41 }]);
    au.extend(std::iter::repeat_n((i % 200) as u8 + 1, size));
    let pts = Timestamp::from_nanos(pts_ns);
    EncodedPacket::new(
        CodecId::H264,
        BitstreamFormat::AnnexB,
        pts,
        pts,
        key,
        Bytes::from(au),
    )
    .unwrap()
}

fn opus(pts_ns: u64) -> EncodedPacket {
    let pts = Timestamp::from_nanos(pts_ns);
    EncodedPacket::new(
        CodecId::Opus,
        BitstreamFormat::Raw,
        pts,
        pts,
        true,
        Bytes::from(vec![0xfc; 160]),
    )
    .unwrap()
}

/// Sends 30 fps of `au_size` byte pictures (and 20 ms sound) at `bps` for `secs`
/// seconds and returns, per track, the most any frame arrived after its capture time.
fn worst_delays(bps: u64, au_size: usize, secs: u64) -> (u64, u64, usize) {
    let factory = WebRtcPeerFactory::new();
    let side = SideSettings::with_stun_servers(Vec::new());
    let mut invite = factory
        .create_invite(&InviteSettings::new(side.clone()))
        .unwrap();
    wait("invite", || invite.code().is_some());
    let code = invite.code().unwrap().expose().to_owned();
    let mut host = factory
        .accept_invite(&code, &AcceptSettings::new(side))
        .unwrap();
    wait("answer", || host.answer_code().is_some());
    let answer = host.answer_code().unwrap().expose().to_owned();
    let mut share = invite.accept_answer(&answer).unwrap();
    let url = rbs_peer_str0m::share_url(share.session_id());
    // As the guest share opens it: the estimate starts from the share's bitrate.
    let config = TransportConfig::new(url, TransportInput::Packets)
        .with_adapter_option("start_bps", bps.to_string());
    let mut transport = factory
        .share_transports()
        .create(&config)
        .expect("transport");
    let mut receiver = WebRtcMedia::receiver(&host.media()).expect("receiver");
    transport.start(&descriptors()).unwrap();
    wait("connected", || {
        share.check_phrase().is_some() && host.check_phrase().is_some()
    });
    share.confirm_phrase().unwrap();
    host.confirm_phrase().unwrap();
    let mut events = Vec::new();
    wait("transport live", || {
        transport.poll_events(&mut events);
        events.contains(&TransportEvent::Connected)
    });

    let start = Instant::now();
    let base = 1_000_000_000_u64;
    let (mut v, mut a) = (0_u64, 0_u64);
    let (mut worst_video, mut worst_audio, mut pictures) = (0_u64, 0_u64, 0_usize);
    let mut take = |receiver: &mut rbs_peer_str0m::GuestReceiver| {
        while let Some(f) = receiver.poll() {
            let Some(capture) = f.capture_nanos else {
                continue;
            };
            let late = (base + start.elapsed().as_nanos() as u64).saturating_sub(capture);
            if f.track == Track::Video {
                worst_video = worst_video.max(late);
                pictures += 1;
            } else {
                worst_audio = worst_audio.max(late);
            }
        }
    };
    while start.elapsed() < Duration::from_secs(secs) {
        let elapsed = start.elapsed().as_nanos() as u64;
        while v * 33_333_333 <= elapsed {
            let p = video_au(v, au_size, base + v * 33_333_333);
            let item = TransportItem::Packet {
                stream: StreamIndex(0),
                packet: &p,
            };
            transport.send(item).unwrap();
            v += 1;
        }
        while a * 20_000_000 <= elapsed {
            let p = opus(base + a * 20_000_000);
            let item = TransportItem::Packet {
                stream: StreamIndex(1),
                packet: &p,
            };
            transport.send(item).unwrap();
            a += 1;
        }
        take(&mut receiver);
        std::thread::sleep(Duration::from_millis(2));
    }
    // The last pictures in flight.
    let end = Instant::now();
    while end.elapsed() < Duration::from_millis(300) {
        take(&mut receiver);
        std::thread::sleep(Duration::from_millis(2));
    }
    share.close();
    host.close();
    let ms = |ns: u64| ns / 1_000_000;
    (ms(worst_video), ms(worst_audio), pictures)
}

#[test]
#[ignore = "slow: real sockets, threads and 3 s of real time"]
fn slow_pictures_at_12_mbit_keep_up_with_the_sound() {
    // 50 kB pictures at 30 fps: 12 Mbit/s, the guest share's size for a 1080p canvas.
    let (video, audio, pictures) = worst_delays(12_000_000, 50_000, 3);
    // Before the fix: about 20 pictures in 3 s, the last ones 7 s late.
    assert_eq!(pictures, 90, "every picture arrives");
    // The bounds catch the regression (seconds late), not network jitter: a shared CI
    // runner running other slow tests at the same time once put a sound 109 ms late
    // (2026-12-16), so sound gets the same 250 ms headroom as the pictures.
    assert!(video < 250, "worst picture {video} ms after capture");
    assert!(audio < 250, "worst sound {audio} ms after capture");
}
