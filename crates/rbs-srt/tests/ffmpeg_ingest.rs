//! Live interop of the SRT receiver (ingest port) with `ffmpeg` (libsrt) as the
//! sender: ffmpeg as caller to our listener and as listener for our caller, plain
//! and encrypted (all key lengths), with a key refresh, a stream id and a wrong
//! passphrase. Each test receives real MPEG-TS (H.264 from ffmpeg's test source)
//! and checks it is whole TS packets with a PAT. Ignored by default (CI has no
//! `ffmpeg`, and they wait in real time); run by hand with
//! `cargo test -p rbs-srt --test ffmpeg_ingest -- --ignored` where ffmpeg is built
//! with libsrt. The adapter itself does not use FFmpeg or libsrt.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use std::net::UdpSocket;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rbs_core::time::MonotonicClock;
use rbs_ingest::{
    IngestConfig, IngestFactory, IngestItem, IngestMode, IngestSession, IngestState, KeyLength,
    RefusalReason, Secret,
};
use rbs_srt::SrtIngestFactory;

const PASSPHRASE: &str = "interop-passphrase-42";

fn free_port() -> u16 {
    UdpSocket::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// Starts ffmpeg sending 20 s of H.264 test video in MPEG-TS to `url`.
fn ffmpeg_sender(url: &str) -> Child {
    Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-re", "-f", "lavfi"])
        .args(["-i", "testsrc=size=320x240:rate=25", "-t", "20"])
        .args(["-c:v", "libx264", "-preset", "ultrafast", "-g", "25"])
        .args(["-f", "mpegts", url])
        .stdin(Stdio::null())
        .spawn()
        .expect("ffmpeg is installed")
}

struct Killed(Child);

impl Drop for Killed {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn config(mode: IngestMode, host: &str, port: u16) -> IngestConfig {
    IngestConfig::new(
        mode,
        host,
        port,
        Arc::new(MonotonicClock::new()),
        Arc::new(|| {}),
    )
}

fn states(items: &[IngestItem]) -> Vec<IngestState> {
    items
        .iter()
        .filter_map(|i| match i {
            IngestItem::State(s) => Some(*s),
            _ => None,
        })
        .collect()
}

fn ts_bytes(items: &[IngestItem]) -> Vec<u8> {
    let mut out = Vec::new();
    for i in items {
        if let IngestItem::Chunk(c) = i {
            out.extend_from_slice(&c.data);
        }
    }
    out
}

/// Takes items until `pred` holds, at most `limit`.
fn take_until(
    s: &mut Box<dyn IngestSession>,
    items: &mut Vec<IngestItem>,
    limit: Duration,
    pred: impl Fn(&[IngestItem]) -> bool,
) {
    let deadline = Instant::now() + limit;
    while !pred(items) {
        s.take(items);
        assert!(
            Instant::now() < deadline,
            "states {:?}, stats {:?}",
            states(items),
            s.stats()
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Receives until 200 KB of TS arrived, then checks it.
fn receive_ts(mut s: Box<dyn IngestSession>, mut items: Vec<IngestItem>) {
    take_until(&mut s, &mut items, Duration::from_secs(20), |i| {
        ts_bytes(i).len() >= 200_000
    });
    let ts = ts_bytes(&items);
    let whole = &ts[..ts.len() / 188 * 188];
    assert!(whole.chunks(188).all(|p| p[0] == 0x47), "whole TS packets");
    assert!(
        whole
            .chunks(188)
            .any(|p| u16::from_be_bytes([p[1], p[2]]) & 0x1FFF == 0),
        "a PAT"
    );
    assert!(states(&items).contains(&IngestState::Connected));
    let stats = s.stats();
    assert!(
        stats.rtt.is_some() && stats.bitrate_bps.is_some(),
        "{stats:?}"
    );
    s.stop();
}

fn listen(config: IngestConfig) -> (Box<dyn IngestSession>, Vec<IngestItem>) {
    let mut s = SrtIngestFactory.create(config).unwrap();
    s.start().unwrap();
    let mut items = Vec::new();
    take_until(&mut s, &mut items, Duration::from_secs(5), |i| {
        states(i).contains(&IngestState::Listening)
    });
    (s, items)
}

#[test]
#[ignore = "slow: live interop with ffmpeg (libsrt) in real time; run by hand"]
fn slow_ffmpeg_caller_to_our_listener_plain() {
    let port = free_port();
    let (s, items) = listen(config(IngestMode::Listener, "", port));
    let _ffmpeg = Killed(ffmpeg_sender(&format!(
        "srt://127.0.0.1:{port}?latency=120000"
    )));
    receive_ts(s, items);
}

#[test]
#[ignore = "slow: live interop with ffmpeg (libsrt) in real time; run by hand"]
fn slow_ffmpeg_caller_to_our_listener_encrypted_with_stream_id() {
    for pbkeylen in [16, 24, 32] {
        let port = free_port();
        let (s, items) = listen(
            config(IngestMode::Listener, "127.0.0.1", port)
                .with_passphrase(Secret::new(PASSPHRASE))
                .with_stream_id(Secret::new("studio/cam-1")),
        );
        let _ffmpeg = Killed(ffmpeg_sender(&format!(
            "srt://127.0.0.1:{port}?passphrase={}&pbkeylen={pbkeylen}&streamid=studio/cam-1",
            PASSPHRASE
        )));
        receive_ts(s, items);
    }
}

#[test]
#[ignore = "slow: live interop with ffmpeg (libsrt) in real time; run by hand"]
fn slow_ffmpeg_caller_with_a_key_refresh() {
    let port = free_port();
    let (s, items) = listen(
        config(IngestMode::Listener, "127.0.0.1", port).with_passphrase(Secret::new(PASSPHRASE)),
    );
    // A new key every 100 packets: several refreshes within 200 KB.
    let _ffmpeg = Killed(ffmpeg_sender(&format!(
        "srt://127.0.0.1:{port}?passphrase={}&kmrefreshrate=100&kmpreannounce=20",
        PASSPHRASE
    )));
    receive_ts(s, items);
}

#[test]
#[ignore = "slow: live interop with ffmpeg (libsrt) in real time; run by hand"]
fn slow_ffmpeg_caller_with_a_wrong_passphrase_is_refused() {
    let port = free_port();
    let (mut s, mut items) = listen(
        config(IngestMode::Listener, "127.0.0.1", port).with_passphrase(Secret::new(PASSPHRASE)),
    );
    let _ffmpeg = Killed(ffmpeg_sender(&format!(
        "srt://127.0.0.1:{port}?passphrase=not-the-passphrase"
    )));
    take_until(&mut s, &mut items, Duration::from_secs(10), |i| {
        states(i).contains(&IngestState::Refused(RefusalReason::Passphrase))
    });
    assert!(!states(&items).contains(&IngestState::Connected));
}

#[test]
#[ignore = "slow: live interop with ffmpeg (libsrt) in real time; run by hand"]
fn slow_our_caller_to_ffmpeg_listener_plain() {
    let port = free_port();
    let _ffmpeg = Killed(ffmpeg_sender(&format!(
        "srt://127.0.0.1:{port}?mode=listener&latency=200000"
    )));
    std::thread::sleep(Duration::from_millis(500));
    let mut s = SrtIngestFactory
        .create(config(IngestMode::Caller, "127.0.0.1", port))
        .unwrap();
    s.start().unwrap();
    receive_ts(s, Vec::new());
}

#[test]
#[ignore = "slow: live interop with ffmpeg (libsrt) in real time; run by hand"]
fn slow_our_caller_to_ffmpeg_listener_encrypted() {
    for (key, len) in [(KeyLength::Aes128, 16), (KeyLength::Aes256, 32)] {
        let port = free_port();
        let _ffmpeg = Killed(ffmpeg_sender(&format!(
            "srt://127.0.0.1:{port}?mode=listener&passphrase={}&pbkeylen={len}\
             &kmrefreshrate=150&kmpreannounce=30",
            PASSPHRASE
        )));
        std::thread::sleep(Duration::from_millis(500));
        let mut s = SrtIngestFactory
            .create(
                config(IngestMode::Caller, "127.0.0.1", port)
                    .with_passphrase(Secret::new(PASSPHRASE))
                    .with_key_length(key),
            )
            .unwrap();
        s.start().unwrap();
        receive_ts(s, Vec::new());
    }
}
