//! Proves the provider: two str0m instances connect over an in-memory network.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::net::SocketAddr;
use std::time::{Duration, Instant};

use str0m::change::{SdpAnswer, SdpOffer};
use str0m::media::{Direction, MediaKind};
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, Input, Output, Rtc};

fn rtc(now: Instant) -> Rtc {
    crate::payload::rtc_config()
        .set_crypto_provider(crate::crypto::provider())
        .build(now)
}

#[test]
fn two_instances_connect_on_the_pure_rust_provider() {
    let start = Instant::now();
    let a_addr: SocketAddr = "10.0.0.1:5000".parse().unwrap();
    let b_addr: SocketAddr = "10.0.0.2:6000".parse().unwrap();
    let mut a = rtc(start);
    let mut b = rtc(start);
    a.add_local_candidate(Candidate::host(a_addr, "udp").unwrap());
    b.add_local_candidate(Candidate::host(b_addr, "udp").unwrap());
    let mut change = a.sdp_api();
    change.add_media(MediaKind::Video, Direction::SendOnly, None, None, None);
    change.add_media(MediaKind::Audio, Direction::SendOnly, None, None, None);
    let (offer, pending) = change.apply().unwrap();
    let offer_text = offer.to_sdp_string();
    let offer = SdpOffer::from_sdp_string(&offer_text).unwrap();
    let answer = b.sdp_api().accept_offer(offer).unwrap();
    let answer_text = answer.to_sdp_string();
    a.sdp_api()
        .accept_answer(pending, SdpAnswer::from_sdp_string(&answer_text).unwrap())
        .unwrap();
    let code_len = |sdp: &str| {
        let env = rbs_peer::Envelope::new(
            rbs_peer::CodeKind::Invite,
            rbs_peer::TransportKind::WebRtc,
            rbs_peer::SessionId::new([1; 16]).unwrap(),
            0,
            crate::payload::encode(sdp),
        );
        env.encode().map(|c| c.expose().len())
    };
    // A trimmed SDP with one candidate makes a code well under the 4 KiB limit, with
    // room for the 7 more candidates a code may carry.
    assert!(
        code_len(&offer_text).unwrap() < 2000,
        "{:?}",
        code_len(&offer_text)
    );
    assert!(code_len(&answer_text).unwrap() < 2000);

    let mut now = start;
    let (mut a_up, mut b_up) = (false, false);
    for _ in 0..2000 {
        a_up |= pump(&mut a, &mut b, a_addr, b_addr, now);
        b_up |= pump(&mut b, &mut a, b_addr, a_addr, now);
        if a_up && b_up {
            break;
        }
        now += Duration::from_millis(10);
        a.handle_input(Input::Timeout(now)).unwrap();
        b.handle_input(Input::Timeout(now)).unwrap();
    }
    assert!(a_up && b_up, "DTLS did not connect");
}

fn pump(me: &mut Rtc, other: &mut Rtc, from: SocketAddr, to: SocketAddr, now: Instant) -> bool {
    let mut up = false;
    loop {
        match me.poll_output().unwrap() {
            Output::Timeout(_) => return up,
            Output::Transmit(t) => {
                assert_eq!(t.source, from);
                let rx = Receive::new(Protocol::Udp, from, to, &t.contents).unwrap();
                other.handle_input(Input::Receive(now, rx)).unwrap();
            }
            Output::Event(Event::Connected) => up = true,
            Output::Event(_) => {}
        }
    }
}

/// ADR-0203 decision 3 spike: a data channel in the offer opens on both sides over
/// the pure-Rust provider, carries the commit-then-reveal messages, and costs this
/// much in the SDP and in time.
#[test]
fn a_data_channel_carries_the_check_messages() {
    let start = Instant::now();
    let a_addr: SocketAddr = "10.0.0.1:5000".parse().unwrap();
    let b_addr: SocketAddr = "10.0.0.2:6000".parse().unwrap();
    let mut a = rtc(start);
    let mut b = rtc(start);
    a.add_local_candidate(Candidate::host(a_addr, "udp").unwrap());
    b.add_local_candidate(Candidate::host(b_addr, "udp").unwrap());
    let mut plain_rtc = rtc(start);
    let mut plain = plain_rtc.sdp_api();
    plain.add_media(MediaKind::Video, Direction::SendOnly, None, None, None);
    plain.add_media(MediaKind::Audio, Direction::SendOnly, None, None, None);
    let plain_len = plain.apply().unwrap().0.to_sdp_string().len();
    let mut change = a.sdp_api();
    change.add_media(MediaKind::Video, Direction::SendOnly, None, None, None);
    change.add_media(MediaKind::Audio, Direction::SendOnly, None, None, None);
    let a_channel = change.add_channel("rbs-check".to_owned());
    let (offer, pending) = change.apply().unwrap();
    let offer_text = offer.to_sdp_string();
    let extra = offer_text.len() as i64 - plain_len as i64;
    assert!(offer_text.contains("m=application"), "{offer_text}");
    let answer = b
        .sdp_api()
        .accept_offer(SdpOffer::from_sdp_string(&offer_text).unwrap())
        .unwrap();
    a.sdp_api()
        .accept_answer(
            pending,
            SdpAnswer::from_sdp_string(&answer.to_sdp_string()).unwrap(),
        )
        .unwrap();

    let mut now = start;
    let mut a_open = false;
    let mut b_channel = None;
    let mut b_got: Vec<Vec<u8>> = Vec::new();
    let mut a_got: Vec<Vec<u8>> = Vec::new();
    let mut opened_at = None;
    for _ in 0..3000 {
        for ev in drain(&mut a, &mut b, a_addr, b_addr, now) {
            match ev {
                Event::ChannelOpen(id, _) if id == a_channel => a_open = true,
                Event::ChannelData(d) => a_got.push(d.data),
                _ => {}
            }
        }
        for ev in drain(&mut b, &mut a, b_addr, a_addr, now) {
            match ev {
                Event::ChannelOpen(id, label) => {
                    assert_eq!(label, "rbs-check");
                    b_channel = Some(id);
                }
                Event::ChannelData(d) => b_got.push(d.data),
                _ => {}
            }
        }
        if a_open
            && let Some(bc) = b_channel
            && opened_at.is_none()
        {
            opened_at = Some(now - start);
            // Answerer commits, offerer reveals nonce_a, answerer reveals nonce_b.
            b.channel(bc).unwrap().write(true, &[1; 32]).unwrap();
        }
        if a_got.len() == 1 && b_got.is_empty() {
            a.channel(a_channel).unwrap().write(true, &[2; 32]).unwrap();
        }
        if b_got.len() == 1 && a_got.len() == 1 {
            b.channel(b_channel.unwrap())
                .unwrap()
                .write(true, &[3; 32])
                .unwrap();
        }
        if a_got.len() == 2 {
            break;
        }
        now += Duration::from_millis(10);
        a.handle_input(Input::Timeout(now)).unwrap();
        b.handle_input(Input::Timeout(now)).unwrap();
    }
    assert_eq!(a_got, vec![vec![1; 32], vec![3; 32]]);
    assert_eq!(b_got, vec![vec![2; 32]]);
    eprintln!(
        "data channel: +{extra} SDP bytes, open after {:?} (simulated), done after {:?}",
        opened_at.unwrap(),
        now - start
    );
}

fn drain(
    me: &mut Rtc,
    other: &mut Rtc,
    from: SocketAddr,
    to: SocketAddr,
    now: Instant,
) -> Vec<Event> {
    let mut events = Vec::new();
    loop {
        match me.poll_output().unwrap() {
            Output::Timeout(_) => return events,
            Output::Transmit(t) => {
                let rx = Receive::new(Protocol::Udp, from, to, &t.contents).unwrap();
                other.handle_input(Input::Receive(now, rx)).unwrap();
            }
            Output::Event(e) => events.push(e),
        }
    }
}

/// ADR-0203 decision 2 spike: no SDP at all. Both sides set each other's ICE
/// credentials, fingerprint and candidates through str0m's direct API, declare the
/// media with fixed mids and derived SSRCs, and an H.264 frame and a data channel
/// message get across.
#[test]
fn the_direct_api_carries_media_and_the_check_channel_without_sdp() {
    use str0m::channel::ChannelConfig;
    use str0m::format::Codec;
    use str0m::ice::IceCreds;
    use str0m::media::{MediaTime, Mid};
    use str0m::rtp::Ssrc;

    let start = Instant::now();
    let a_addr: SocketAddr = "10.0.0.1:5000".parse().unwrap();
    let b_addr: SocketAddr = "10.0.0.2:6000".parse().unwrap();
    let mut a = rtc(start);
    let mut b = rtc(start);
    let creds = |u: &str, p: &str| IceCreds {
        ufrag: u.to_owned(),
        pass: p.to_owned(),
    };
    a.direct_api()
        .set_local_ice_credentials(creds("AAAAAAA", "AAAAAAAAAAAAAAAAAAAAAAAAAA"));
    b.direct_api()
        .set_local_ice_credentials(creds("BBBBBBB", "BBBBBBBBBBBBBBBBBBBBBBBBBB"));
    a.add_local_candidate(Candidate::host(a_addr, "udp").unwrap());
    b.add_local_candidate(Candidate::host(b_addr, "udp").unwrap());
    a.add_remote_candidate(Candidate::host(b_addr, "udp").unwrap());
    b.add_remote_candidate(Candidate::host(a_addr, "udp").unwrap());
    let fa = a.direct_api().local_dtls_fingerprint().clone();
    let fb = b.direct_api().local_dtls_fingerprint().clone();
    a.direct_api().set_remote_fingerprint(fb);
    b.direct_api().set_remote_fingerprint(fa);
    a.direct_api()
        .set_remote_ice_credentials(creds("BBBBBBB", "BBBBBBBBBBBBBBBBBBBBBBBBBB"));
    b.direct_api()
        .set_remote_ice_credentials(creds("AAAAAAA", "AAAAAAAAAAAAAAAAAAAAAAAAAA"));
    a.direct_api().set_ice_controlling(true);
    b.direct_api().set_ice_controlling(false);
    a.direct_api().start_dtls(false).unwrap();
    b.direct_api().start_dtls(true).unwrap();
    a.direct_api().start_sctp(true);
    b.direct_api().start_sctp(false);
    let video: Mid = "v".into();
    let (ssrc, rtx): (Ssrc, Ssrc) = (0x1111_2222.into(), 0x3333_4444.into());
    a.direct_api().declare_media(video, MediaKind::Video);
    a.direct_api()
        .declare_stream_tx(ssrc, Some(rtx), video, None);
    b.direct_api().declare_media(video, MediaKind::Video);
    b.direct_api()
        .expect_stream_rx(ssrc, Some(rtx), video, None);
    let config = ChannelConfig {
        negotiated: Some(1),
        label: "rbs-check".into(),
        ..Default::default()
    };
    let a_chan = a.direct_api().create_data_channel(config.clone());
    let _b_chan = b.direct_api().create_data_channel(config);
    let pt = a
        .codec_config()
        .find(|p| p.spec().codec == Codec::H264)
        .map(|p| p.pt())
        .unwrap();
    // SPS, PPS and an IDR slice of a 1080p High stream (Annex B).
    let mut frame = vec![0, 0, 0, 1];
    frame.extend_from_slice(&[
        0x67, 0x64, 0x00, 0x28, 0xAC, 0xD9, 0x40, 0x78, 0x02, 0x27, 0xE5, 0xC0, 0x44, 0x00, 0x00,
        0x03, 0x00, 0x04, 0x00, 0x00, 0x03, 0x00, 0xF0, 0x3C, 0x60, 0xC6, 0x58,
    ]);
    frame.extend_from_slice(&[0, 0, 0, 1, 0x68, 0xEB, 0xE3, 0xCB, 0x22, 0xC0]);
    frame.extend_from_slice(&[0, 0, 0, 1, 0x65, 0x88, 0x84, 0x00, 0x33, 0xff]);

    let mut now = start;
    let (mut up, mut sent_media, mut sent_data) = (false, 0u32, false);
    let (mut got_media, mut got_data) = (false, false);
    for _ in 0..3000 {
        for ev in drain(&mut a, &mut b, a_addr, b_addr, now) {
            up |= matches!(ev, Event::Connected);
        }
        for ev in drain(&mut b, &mut a, b_addr, a_addr, now) {
            match ev {
                Event::MediaData(d) if d.mid == video => got_media = true,
                Event::ChannelData(d) if d.data == b"commit" => got_data = true,
                _ => {}
            }
        }
        if up && sent_media < 20 && now.duration_since(start).as_millis().is_multiple_of(50) {
            let t = MediaTime::new(
                u64::from(sent_media) * 3000,
                str0m::media::Frequency::NINETY_KHZ,
            );
            a.writer(video)
                .unwrap()
                .write(pt, now, t, frame.clone())
                .unwrap();
            sent_media += 1;
        }
        if !sent_data && let Some(mut c) = a.channel(a_chan) {
            sent_data = c.write(true, b"commit").unwrap();
        }
        if got_media && got_data {
            break;
        }
        now += Duration::from_millis(10);
        a.handle_input(Input::Timeout(now)).unwrap();
        b.handle_input(Input::Timeout(now)).unwrap();
    }
    assert!(up, "DTLS did not connect");
    assert!(got_data, "no channel data");
    assert!(got_media, "no media data after {sent_media} frames");
    eprintln!("direct API: media and channel after {:?}", now - start);
}
