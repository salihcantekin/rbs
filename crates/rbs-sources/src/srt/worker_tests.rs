//! SRT worker tests (spec `srt-source.md`, Tests): a scripted ingest session
//! (`rbs-ingest-test`), transport streams written here, and fake decoders, on a
//! `TestClock`. No socket, no GPU, no sleep.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rbs_codec::{
    AudioDecoder, AudioDecoderConfig, AudioDecoderFactory, CreateError, DecodeError, DecoderStats,
    VideoDecodeError, VideoDecoder, VideoDecoderConfig,
};
use rbs_core::capability::CapabilitySet;
use rbs_core::media::{
    AudioFormat, Bytes, ColorSpace, EncodedPacket, PixelFormat, PlaneLayout, Size, SystemFrame,
    VideoFormat, VideoFrame,
};
use rbs_core::registry::{AdapterFactory, AdapterId, ProbeError};
use rbs_core::time::{Clock, TestClock, Timestamp};
use rbs_ingest::{
    IngestConfig, IngestFactory, IngestMode, IngestState, LossReason, RefusalReason, StartError,
};
use rbs_ingest_test::{FakeIngest, FakeIngestControl, SRT_TS_PAYLOAD};

use super::reasons;
use super::worker::*;

/// x264 `bframes=3` with b-pyramid, 128 x 96: `max_num_reorder_frames` 2.
const SPS_PYRAMID: &[u8] = &[
    0x67, 0x64, 0x00, 0x0a, 0xac, 0xd9, 0x42, 0x0d, 0xb0, 0x11, 0x00, 0x00, 0x03, 0x00, 0x01, 0x00,
    0x00, 0x03, 0x00, 0x3c, 0x0f, 0x12, 0x25, 0x96,
];
/// x264 `bframes=3:b-pyramid=none`: reorder 1.
const SPS_NO_PYRAMID: &[u8] = &[
    0x67, 0x64, 0x00, 0x0a, 0xac, 0xd3, 0x08, 0x36, 0xc0, 0x44, 0x00, 0x00, 0x03, 0x00, 0x04, 0x00,
    0x00, 0x03, 0x00, 0xf0, 0x3c, 0x48, 0x94, 0xe0,
];
/// A 1080p High SPS with no `bitstream_restriction` (VideoToolbox's): depth measured.
const SPS_NO_RESTRICTION: &[u8] = &[
    0x27, 0x64, 0x00, 0x28, 0xac, 0x56, 0x80, 0x78, 0x02, 0x27, 0xe5, 0x9a, 0x80, 0x80, 0x80, 0x81,
];
/// A 1080p High SPS stating reorder 2.
const SPS_1080: &[u8] = &[
    0x67, 0x64, 0x00, 0x28, 0xAC, 0xD9, 0x40, 0x78, 0x02, 0x27, 0xE5, 0xC0, 0x44, 0x00, 0x00, 0x03,
    0x00, 0x04, 0x00, 0x00, 0x03, 0x00, 0xF0, 0x3C, 0x60, 0xC6, 0x58,
];
const PPS: &[u8] = &[0x68, 0xEB, 0xE3, 0xCB, 0x22, 0xC0];

const VIDEO_PID: u16 = 0x100;
const AUDIO_PID: u16 = 0x101;
const PMT_PID: u16 = 0x1000;
/// 30 fps in 90 kHz ticks.
const FRAME: i64 = 3000;
/// One AAC frame at 48 kHz in 90 kHz ticks.
const SOUND_FRAME: i64 = 1920;
/// Where this side's master clock starts the stream.
const R0_MS: u64 = 10_000;

// ---------------------------------------------------------------------------------
// A small transport stream writer.

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for b in data {
        crc ^= u32::from(*b) << 24;
        for _ in 0..8 {
            crc = if crc & 0x8000_0000 != 0 {
                (crc << 1) ^ 0x04c1_1db7
            } else {
                crc << 1
            };
        }
    }
    crc
}

fn section(table_id: u8, id: u16, body: &[u8]) -> Vec<u8> {
    let len = 5 + body.len() + 4;
    let mut s = vec![
        table_id,
        0xb0 | (len >> 8) as u8,
        len as u8,
        (id >> 8) as u8,
        id as u8,
        0xc1,
        0,
        0,
    ];
    s.extend_from_slice(body);
    let crc = crc32(&s);
    s.extend_from_slice(&crc.to_be_bytes());
    s
}

fn timestamp(prefix: u8, ts: i64) -> [u8; 5] {
    let ts = (ts as u64) & ((1 << 33) - 1);
    [
        (prefix << 4) | (((ts >> 29) as u8) & 0x0e) | 1,
        (ts >> 22) as u8,
        (((ts >> 14) as u8) & 0xfe) | 1,
        (ts >> 7) as u8,
        (((ts << 1) as u8) & 0xfe) | 1,
    ]
}

fn pes(stream_id: u8, pts: i64, dts: Option<i64>, payload: &[u8]) -> Vec<u8> {
    let header_len = if dts.is_some() { 10 } else { 5 };
    let len = 3 + header_len + payload.len();
    let len = if len > 0xffff { 0 } else { len };
    let mut p = vec![0, 0, 1, stream_id, (len >> 8) as u8, len as u8, 0x80];
    match dts {
        Some(d) => {
            p.extend_from_slice(&[0xc0, 10]);
            p.extend_from_slice(&timestamp(3, pts));
            p.extend_from_slice(&timestamp(1, d));
        }
        None => {
            p.extend_from_slice(&[0x80, 5]);
            p.extend_from_slice(&timestamp(2, pts));
        }
    }
    p.extend_from_slice(payload);
    p
}

#[derive(Default)]
struct Ts {
    cc: std::collections::HashMap<u16, u8>,
}

impl Ts {
    /// `data` as packets of `pid`, the first with the unit start, a PCR and the
    /// discontinuity flag when given.
    fn packets(&mut self, pid: u16, data: &[u8], pcr: Option<i64>, discontinuity: bool) -> Vec<u8> {
        let mut out = Vec::new();
        let mut rest = data;
        let mut first = true;
        while first || !rest.is_empty() {
            // The adaptation field's content after its length byte.
            let mut af: Option<Vec<u8>> = None;
            if first && (pcr.is_some() || discontinuity) {
                let mut c = vec![if discontinuity { 0x80 } else { 0 }];
                if let Some(pcr) = pcr {
                    c[0] |= 0x10;
                    let base = (pcr / 300) as u64 & ((1 << 33) - 1);
                    let ext = (pcr % 300) as u64;
                    c.extend_from_slice(&[
                        (base >> 25) as u8,
                        (base >> 17) as u8,
                        (base >> 9) as u8,
                        (base >> 1) as u8,
                        (((base & 1) as u8) << 7) | 0x7e | ((ext >> 8) as u8 & 1),
                        ext as u8,
                    ]);
                }
                af = Some(c);
            }
            let af_bytes = af.as_ref().map_or(0, |c| c.len() + 1);
            if rest.len() < 184 - af_bytes {
                // Stuff so the payload ends the packet.
                let len = 184 - rest.len() - 1;
                let c = af.get_or_insert_with(Vec::new);
                if len > 0 && c.is_empty() {
                    c.push(0);
                }
                c.resize(len, 0xff);
            }
            let cc = self.cc.entry(pid).or_insert(0);
            out.push(0x47);
            out.push(if first { 0x40 } else { 0 } | (pid >> 8) as u8);
            out.push(pid as u8);
            out.push(if af.is_some() { 0x30 } else { 0x10 } | *cc);
            *cc = (*cc + 1) & 0x0f;
            if let Some(c) = &af {
                out.push(c.len() as u8);
                out.extend_from_slice(c);
            }
            let take = (188 - (out.len() % 188)) % 188;
            let take = take.min(rest.len());
            out.extend_from_slice(&rest[..take]);
            rest = &rest[take..];
            first = false;
            assert_eq!(out.len() % 188, 0);
        }
        out
    }

    fn psi(&mut self, video_type: u8, audio: bool) -> Vec<u8> {
        let pat = section(0, 1, &[0, 1, 0xe0 | (PMT_PID >> 8) as u8, PMT_PID as u8]);
        let mut body = vec![0xe0 | (VIDEO_PID >> 8) as u8, VIDEO_PID as u8, 0xf0, 0];
        body.extend_from_slice(&[
            video_type,
            0xe0 | (VIDEO_PID >> 8) as u8,
            VIDEO_PID as u8,
            0xf0,
            0,
        ]);
        if audio {
            body.extend_from_slice(&[
                0x0f,
                0xe0 | (AUDIO_PID >> 8) as u8,
                AUDIO_PID as u8,
                0xf0,
                0,
            ]);
        }
        let pmt = section(2, 1, &body);
        let mut out = Vec::new();
        let mut p = vec![0];
        p.extend_from_slice(&pat);
        out.extend(self.packets(0, &p, None, false));
        let mut p = vec![0];
        p.extend_from_slice(&pmt);
        out.extend(self.packets(PMT_PID, &p, None, false));
        out
    }
}

fn annex_b(nals: &[&[u8]]) -> Vec<u8> {
    let mut out = Vec::new();
    for n in nals {
        out.extend_from_slice(&[0, 0, 0, 1]);
        out.extend_from_slice(n);
    }
    out
}

fn picture(sps: &[u8], idr: bool, size: usize) -> Vec<u8> {
    let mut slice = vec![if idr { 0x65 } else { 0x41 }, 0x88];
    slice.resize(size, 0xaa);
    if idr {
        annex_b(&[sps, PPS, &slice])
    } else {
        annex_b(&[&slice])
    }
}

fn adts(channels: u8) -> Vec<u8> {
    let len = 7 + 16;
    let mut f = vec![
        0xff,
        0xf1,
        (1 << 6) | (3 << 2) | (channels >> 2), // LC, 48 kHz
        ((channels & 3) << 6) | ((len >> 11) as u8),
        (len >> 3) as u8,
        (((len & 7) as u8) << 5) | 0x1f,
        0xfc,
    ];
    f.resize(len, 0x11);
    f
}

// ---------------------------------------------------------------------------------
// Fake decoders and sink.

#[derive(Default)]
struct Out {
    /// (stamp, handed at).
    pictures: Vec<(Timestamp, Timestamp)>,
    sound: Vec<(Timestamp, u32, usize)>,
    blanks: u32,
}

struct Sink(Arc<Mutex<Out>>, Arc<TestClock>);

impl SrtSink for Sink {
    fn picture(&mut self, frame: VideoFrame) {
        let now = self.1.now();
        self.0
            .lock()
            .unwrap()
            .pictures
            .push((frame.timestamp(), now));
    }
    fn sound(&mut self, at: Timestamp, rate: u32, _channels: u16, samples: &[f32]) {
        self.0.lock().unwrap().sound.push((at, rate, samples.len()));
    }
    fn blank(&mut self) {
        self.0.lock().unwrap().blanks += 1;
    }
}

struct FakeVideo {
    keyed: bool,
    pending: Vec<Timestamp>,
    surfaces: Arc<Surfaces>,
    live: Arc<AtomicU32>,
}

/// Decoded surfaces alive, and the most ever alive at once.
#[derive(Default)]
struct Surfaces {
    live: AtomicU32,
    most: AtomicU32,
}

/// One decoder surface: counted while a frame holds it.
struct Surface(Arc<Surfaces>, [u8; 384]);

impl Surface {
    fn bytes(surfaces: &Arc<Surfaces>) -> Bytes {
        let live = surfaces.live.fetch_add(1, Ordering::Relaxed) + 1;
        surfaces.most.fetch_max(live, Ordering::Relaxed);
        Bytes::from_owner(Surface(Arc::clone(surfaces), [16; 384]))
    }
}

impl AsRef<[u8]> for Surface {
    fn as_ref(&self) -> &[u8] {
        &self.1
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        self.0.live.fetch_sub(1, Ordering::Relaxed);
    }
}

impl VideoDecoder for FakeVideo {
    fn output_format(&self) -> Option<VideoFormat> {
        None
    }
    fn submit(&mut self, packet: &EncodedPacket) -> Result<(), VideoDecodeError> {
        if !self.keyed && !packet.keyframe() {
            return Err(VideoDecodeError::NeedKeyframe);
        }
        self.keyed = true;
        self.pending.push(packet.pts());
        Ok(())
    }
    fn drain(&mut self, out: &mut Vec<VideoFrame>) -> Result<(), VideoDecodeError> {
        let format = VideoFormat::new(
            Size::new(16, 16),
            PixelFormat::Nv12,
            ColorSpace::BT709_LIMITED,
        );
        let planes = [
            PlaneLayout {
                offset: 0,
                stride: 16,
            },
            PlaneLayout {
                offset: 256,
                stride: 16,
            },
        ];
        // Decode order, as the port's invariant 4 says.
        for pts in self.pending.drain(..) {
            let frame = SystemFrame::new(format, Surface::bytes(&self.surfaces), &planes).unwrap();
            out.push(VideoFrame::system(pts, frame, None));
        }
        Ok(())
    }
    fn reset(&mut self) -> Result<(), VideoDecodeError> {
        Ok(())
    }
    fn flush(&mut self, out: &mut Vec<VideoFrame>) -> Result<(), VideoDecodeError> {
        self.drain(out)
    }
    fn stats(&self) -> DecoderStats {
        DecoderStats::default()
    }
}

impl Drop for FakeVideo {
    fn drop(&mut self) {
        self.live.fetch_sub(1, Ordering::Relaxed);
    }
}

struct FakeAudio;

impl AudioDecoder for FakeAudio {
    fn format(&self) -> AudioFormat {
        AudioFormat::STEREO_48K
    }
    fn max_frames(&self) -> usize {
        2048
    }
    fn decode(&mut self, _: &EncodedPacket, out: &mut Vec<f32>) -> Result<usize, DecodeError> {
        out.clear();
        out.resize(1024 * 2, 0.0);
        Ok(1024)
    }
    fn conceal(&mut self, frames: usize, out: &mut Vec<f32>) -> Result<usize, DecodeError> {
        out.clear();
        out.resize(frames * 2, 0.0);
        Ok(frames)
    }
    fn reset(&mut self) {}
}

struct FakeAac;

impl AdapterFactory for FakeAac {
    fn id(&self) -> AdapterId {
        AdapterId::new("fake-aac")
    }
    fn display_name(&self) -> &str {
        "Fake AAC"
    }
    fn probe(&self) -> Result<CapabilitySet, ProbeError> {
        Ok(CapabilitySet::new())
    }
}

impl AudioDecoderFactory for FakeAac {
    fn create(&self, _: &AudioDecoderConfig) -> Result<Box<dyn AudioDecoder>, CreateError> {
        Ok(Box::new(FakeAudio))
    }
}

// ---------------------------------------------------------------------------------
// The rig.

/// Presentation offsets of one mini-GOP after its anchor, in decode order.
const PLAIN: &[i64] = &[1];
const NO_PYRAMID: &[i64] = &[4, 1, 2, 3];
const PYRAMID: &[i64] = &[4, 2, 1, 3];
const DEPTH_3: &[i64] = &[8, 4, 2, 1, 3, 6, 5, 7];
const DEPTH_4: &[i64] = &[16, 8, 4, 2, 1, 3, 6, 5, 7, 12, 10, 9, 11, 14, 13, 15];

struct Rig {
    clock: Arc<TestClock>,
    fake: FakeIngestControl,
    worker: SrtWorker,
    out: Arc<Mutex<Out>>,
    live_decoders: Arc<AtomicU32>,
    surfaces: Arc<Surfaces>,
    ts: Ts,
    /// Presentation index of the next GOP's IDR.
    next_pres: i64,
    /// Decode index of the next unit.
    next_decode: i64,
    /// 90 kHz base added to every stamp of the current connection.
    base: i64,
    /// The sender's mux delay (DTS - PCR) in 90 kHz ticks.
    mux_delay: i64,
    /// Release of PCR 0 of the current connection, in master nanoseconds.
    r0: u64,
    /// How much faster the sender's clock runs than the master, in parts per million.
    ppm: i64,
    /// Last release scripted.
    last_release: Timestamp,
    /// Releases of the last chunk of each video unit, by presentation stamp.
    unit_released: Vec<(i64, Timestamp)>,
    sps: &'static [u8],
    sound: bool,
    next_sound: i64,
}

fn ms(v: u64) -> Duration {
    Duration::from_millis(v)
}

impl Rig {
    fn new(mode: IngestMode, sps: &'static [u8]) -> Self {
        Self::with_sink(mode, sps, |out, clock| Box::new(Sink(out, clock)))
    }

    fn with_sink(
        mode: IngestMode,
        sps: &'static [u8],
        sink: impl FnOnce(Arc<Mutex<Out>>, Arc<TestClock>) -> Box<dyn SrtSink>,
    ) -> Self {
        let clock = Arc::new(TestClock::new());
        clock.set(Timestamp::from_nanos(R0_MS * 1_000_000 - 1_000_000_000));
        let factory = FakeIngest::new();
        let fake = factory.control();
        let wake: Arc<dyn rbs_ingest::Wake> = Arc::new(|| {});
        let host = match mode {
            IngestMode::Caller => "relay.example",
            IngestMode::Listener => "",
        };
        let config =
            IngestConfig::new(mode, host, 9000, Arc::clone(&clock) as Arc<dyn Clock>, wake);
        let session = factory.create(config).unwrap();
        let out = Arc::new(Mutex::new(Out::default()));
        let live = Arc::new(AtomicU32::new(0));
        let made = Arc::clone(&live);
        let surfaces = Arc::new(Surfaces::default());
        let held = Arc::clone(&surfaces);
        let make: crate::guest::MakeVideoDecoder = Box::new(move |config: &VideoDecoderConfig| {
            assert_eq!(config.min_surfaces, DECODER_SURFACES);
            // ADR-0276: SRT cannot ask for a keyframe, so the decoder keeps going.
            assert_eq!(
                config.after_error,
                rbs_codec::AfterDecodeError::KeepDecoding
            );
            made.fetch_add(1, Ordering::Relaxed);
            Ok(Box::new(FakeVideo {
                keyed: false,
                pending: Vec::new(),
                surfaces: Arc::clone(&surfaces),
                live: Arc::clone(&made),
            }) as Box<dyn VideoDecoder>)
        });
        let worker = SrtWorker::new(
            session,
            sink(Arc::clone(&out), Arc::clone(&clock)),
            make,
            Some(Arc::new(FakeAac)),
            WorkerConfig::new(mode, ms(200)),
        );
        Self {
            clock,
            fake,
            worker,
            out,
            live_decoders: live,
            surfaces: held,
            ts: Ts::default(),
            next_pres: 0,
            next_decode: 0,
            base: 900_000,
            mux_delay: 63_000, // 0.7 s, FFmpeg's default
            r0: R0_MS * 1_000_000,
            ppm: 0,
            last_release: Timestamp::from_nanos(R0_MS * 1_000_000),
            unit_released: Vec::new(),
            sps,
            sound: false,
            next_sound: 0,
        }
    }

    /// The release time of a byte the sender wrote at 90 kHz time `pcr90`
    /// (relative to the connection's base): TSBPD keeps the sender's pace from the
    /// first PCR (`-mux_delay`) on, which is released at `r0`. A burst of earlier data
    /// would all share one release time, which SRT never delivers.
    fn release(&self, pcr90: i64) -> Timestamp {
        let sender = (pcr90 + self.mux_delay) * 100_000 / 9;
        let ns = self.r0 as i64 + sender - sender * self.ppm / 1_000_000;
        Timestamp::from_nanos(ns.max(0) as u64)
    }

    fn connect(&mut self) {
        self.fake.state(IngestState::Connected);
        self.next_pres = 0;
        self.next_decode = 0;
        self.ts = Ts::default();
        self.next_sound = 0;
    }

    fn script(&mut self, bytes: &[u8], release: Timestamp) {
        let release = release.max(self.last_release);
        for piece in bytes.chunks(SRT_TS_PAYLOAD) {
            self.fake.chunk(Bytes::copy_from_slice(piece), release);
        }
        self.last_release = release;
    }

    /// One GOP: an IDR and `minis` mini-GOPs of `pattern`, with PSI first. `shift` is
    /// the DTS lag behind the presentation index (the reorder depth or more).
    fn gop(&mut self, pattern: &[i64], minis: usize, shift: i64) {
        let mut order = vec![0i64];
        let mut base = 0;
        for _ in 0..minis {
            for r in pattern {
                order.push(base + r);
            }
            base += pattern.iter().max().copied().unwrap_or(1);
        }
        let first = self.next_pres;
        for (i, rel) in order.iter().enumerate() {
            let pres = first + rel;
            let decode = self.next_decode;
            self.next_decode += 1;
            let dts = self.base + decode * FRAME;
            let pts = self.base + (pres + shift) * FRAME;
            let pcr = dts - self.mux_delay;
            let idr = i == 0;
            let mut bytes = if idr {
                self.ts.psi(0x1b, self.sound)
            } else {
                Vec::new()
            };
            let size = if idr { 3000 } else { 600 };
            let payload = pes(0xe0, pts, Some(dts), &picture(self.sps, idr, size));
            bytes.extend(self.ts.packets(VIDEO_PID, &payload, Some(pcr * 300), false));
            let release = self.release(pcr - self.base);
            self.script(&bytes, release);
            self.unit_released.push((pts, release));
            if self.sound {
                while self.next_sound <= dts - self.base {
                    let spts = self.base + self.next_sound + shift * FRAME;
                    let a = pes(0xc0, spts, None, &adts(2));
                    let b = self.ts.packets(AUDIO_PID, &a, None, false);
                    self.script(&b, release);
                    self.next_sound += SOUND_FRAME;
                }
            }
        }
        self.next_pres = first + base + 1;
    }

    /// Runs turns until `until`, jumping to the next due time each time.
    fn run_until(&mut self, until: Timestamp) {
        loop {
            let now = self.clock.now();
            let due = self.worker.turn(now);
            if now >= until {
                break;
            }
            let mut next = due.unwrap_or(until).min(until);
            if let Some(r) = self.fake.next_release() {
                next = next.min(r);
            }
            let next = next.max(now + Duration::from_micros(100));
            self.clock.set(next);
        }
    }

    fn run_for(&mut self, d: Duration) {
        let until = self.clock.now() + d;
        self.run_until(until);
    }

    fn run_to_end(&mut self) {
        let end = self.last_release + Duration::from_secs(2);
        self.run_until(end);
    }

    fn pictures(&self) -> Vec<(Timestamp, Timestamp)> {
        self.out.lock().unwrap().pictures.clone()
    }
}

fn assert_in_order_on_time(pictures: &[(Timestamp, Timestamp)]) {
    assert!(!pictures.is_empty());
    for w in pictures.windows(2) {
        assert!(w[0].0 < w[1].0, "out of order: {:?} in {:?}", w, pictures);
    }
    for (stamp, handed) in pictures {
        assert!(handed >= stamp, "handed before its time");
        assert!(
            handed.saturating_since(*stamp) <= ms(1),
            "handed {:?} late",
            handed.saturating_since(*stamp)
        );
    }
}

// ---------------------------------------------------------------------------------
// Tests.

#[test]
fn pictures_come_after_the_keyframe_in_display_order_at_their_show_time() {
    for (sps, pattern, depth) in [
        (SPS_PYRAMID, PYRAMID, 2),
        (SPS_NO_PYRAMID, NO_PYRAMID, 1),
        (SPS_NO_RESTRICTION, PYRAMID, 2),
        (SPS_NO_RESTRICTION, NO_PYRAMID, 1),
        (SPS_NO_RESTRICTION, DEPTH_3, 3),
    ] {
        let mut rig = Rig::new(IngestMode::Listener, sps);
        rig.fake.state(IngestState::Listening);
        rig.run_for(ms(10));
        assert_eq!(rig.worker.status().reason, Some(reasons::WAITING));
        rig.connect();
        // The muxer's DTS lag equals the depth, as x264 and FFmpeg write it.
        for _ in 0..3 {
            rig.gop(pattern, 4, i64::from(depth));
        }
        rig.run_to_end();
        let pictures = rig.pictures();
        assert_in_order_on_time(&pictures);
        let status = rig.worker.status();
        assert_eq!(status.reason, None, "{:?}", status.detail);
        assert_eq!(rig.worker.depth(), depth);
        assert_eq!(status.counts.late_pictures, 0);
        assert_eq!(status.counts.pictures, status.counts.published);
        assert_eq!(pictures.len() as u64, status.counts.pictures);
        assert_eq!(rig.live_decoders.load(Ordering::Relaxed), 1);
        // The worker holds at most the depth plus the picture being handed on.
        let most = rig.surfaces.most.load(Ordering::Relaxed);
        assert!(most <= u32::from(depth) + 2, "{most} surfaces held");
        assert_eq!(rig.surfaces.live.load(Ordering::Relaxed), 0);
    }
}

#[test]
fn the_mux_delay_is_pulled_away_and_h_is_kept() {
    let mut rig = Rig::new(IngestMode::Listener, SPS_PYRAMID);
    rig.connect();
    for _ in 0..4 {
        rig.gop(PLAIN, 30, 0);
    }
    rig.run_to_end();
    let pictures = rig.pictures();
    assert_in_order_on_time(&pictures);
    // Without B-frames PTS = DTS: each picture shows H plus the decode time after its
    // last byte is released, not the 0.7 s mux delay later.
    let released = rig.unit_released.clone();
    let late: Vec<_> = pictures
        .iter()
        .skip(1)
        .filter_map(|(stamp, _)| {
            let r = released
                .iter()
                .map(|(_, r)| *r)
                .filter(|r| r <= stamp)
                .max()?;
            Some(stamp.saturating_since(r))
        })
        .collect();
    let most = late.iter().max().copied().unwrap();
    assert!(most <= HOLD + DECODE_TIME + ms(1), "{most:?}");
    assert!(most >= HOLD + DECODE_TIME - ms(1), "{most:?}");
}

#[test]
fn nothing_shows_before_a_keyframe_and_the_status_says_so() {
    let mut rig = Rig::new(IngestMode::Caller, SPS_PYRAMID);
    rig.connect();
    rig.run_for(ms(50));
    assert_eq!(rig.worker.status().reason, Some(reasons::WAITING_KEYFRAME));
    assert_eq!(rig.worker.status().state, SrtState::Connected);
}

#[test]
fn depth_four_is_refused_from_the_sps_and_from_the_stream() {
    let deep = rbs_codec::h264::sps_with_reordering(SPS_1080, 4)
        .unwrap()
        .unwrap();
    let deep: &'static [u8] = Box::leak(deep.into_boxed_slice());
    for (sps, pattern) in [(deep, PLAIN), (SPS_NO_RESTRICTION, DEPTH_4)] {
        let mut rig = Rig::new(IngestMode::Listener, sps);
        rig.connect();
        rig.gop(pattern, 2, 5);
        rig.run_to_end();
        let status = rig.worker.status();
        assert_eq!(status.reason, Some(reasons::UNSUPPORTED_CONTENT));
        assert_eq!(status.detail, Some("reorder depth"));
        assert!(!status.decoding);
    }
}

#[test]
fn a_profile_outside_the_allow_list_is_refused_by_name() {
    let mut high10 = SPS_1080.to_vec();
    high10[1] = 110;
    let high10: &'static [u8] = Box::leak(high10.into_boxed_slice());
    let mut rig = Rig::new(IngestMode::Listener, high10);
    rig.connect();
    rig.gop(PLAIN, 10, 0);
    rig.run_to_end();
    let status = rig.worker.status();
    assert_eq!(status.reason, Some(reasons::UNSUPPORTED_CONTENT));
    assert_eq!(status.detail, Some("profile"));
    assert!(rig.pictures().is_empty());
}

#[test]
fn other_video_codecs_are_refused_by_name() {
    let mut rig = Rig::new(IngestMode::Listener, SPS_PYRAMID);
    rig.connect();
    // The PMT's packet is confirmed by the next packet's sync byte.
    let mut psi = rig.ts.psi(0x24, false);
    psi.extend(rig.ts.psi(0x24, false));
    let release = rig.release(0);
    rig.script(&psi, release);
    rig.run_until(release + ms(100));
    let status = rig.worker.status();
    assert_eq!(status.reason, Some(reasons::UNSUPPORTED_CONTENT));
    assert_eq!(status.detail, Some("HEVC"));
}

#[test]
fn no_keyframe_within_ten_seconds_is_refused() {
    let mut rig = Rig::new(IngestMode::Caller, SPS_PYRAMID);
    rig.connect();
    // Intra refresh: SPS and PPS but never an IDR slice.
    for i in 0..(11 * 30) {
        let dts = rig.base + i * FRAME;
        let mut bytes = if i % 30 == 0 {
            rig.ts.psi(0x1b, false)
        } else {
            Vec::new()
        };
        let au = annex_b(&[SPS_PYRAMID, PPS, &[0x41, 0x88, 0xaa, 0xaa]]);
        let p = pes(0xe0, dts, Some(dts), &au);
        bytes.extend(
            rig.ts
                .packets(VIDEO_PID, &p, Some((dts - rig.mux_delay) * 300), false),
        );
        let r = rig.release(dts - rig.mux_delay - rig.base);
        rig.script(&bytes, r);
    }
    rig.run_for(Duration::from_secs(9));
    assert_eq!(rig.worker.status().reason, Some(reasons::WAITING_KEYFRAME));
    rig.run_for(Duration::from_secs(2));
    let status = rig.worker.status();
    assert_eq!(status.reason, Some(reasons::UNSUPPORTED_CONTENT));
    assert_eq!(status.detail, Some("no keyframe"));
}

#[test]
fn a_loss_keeps_the_last_picture_one_second_then_blanks_and_a_reconnect_starts_over() {
    let mut rig = Rig::new(IngestMode::Listener, SPS_PYRAMID);
    rig.connect();
    rig.gop(PYRAMID, 4, 2);
    rig.run_to_end();
    let first = rig.pictures().len();
    assert!(first > 0);
    rig.fake.state(IngestState::Lost(LossReason::PeerClosed));
    rig.run_for(ms(10));
    let lost_at = rig.clock.now();
    assert_eq!(rig.worker.status().state, SrtState::Waiting);
    assert_eq!(rig.worker.status().reason, Some(reasons::WAITING));
    rig.run_for(ms(900));
    assert_eq!(rig.out.lock().unwrap().blanks, 0);
    rig.run_for(ms(200));
    assert_eq!(rig.out.lock().unwrap().blanks, 1);
    assert!(rig.clock.now().saturating_since(lost_at) >= LOST_HOLD);
    // A new sender with a timeline of its own.
    rig.base = 5_000_000;
    rig.r0 = rig.clock.now().as_nanos() + 800_000_000;
    rig.last_release = rig.clock.now();
    rig.connect();
    rig.gop(PYRAMID, 4, 2);
    rig.run_to_end();
    let pictures = rig.pictures();
    assert!(pictures.len() > first);
    assert_in_order_on_time(&pictures[first..]);
    let status = rig.worker.status();
    assert_eq!(status.counts.connections, 2);
    assert_eq!(status.reason, None);
}

#[test]
fn a_caller_loss_reads_unreachable_and_refusals_map_to_their_reasons() {
    let mut rig = Rig::new(IngestMode::Caller, SPS_PYRAMID);
    let cases = [
        (RefusalReason::Passphrase, reasons::REJECTED_PASSPHRASE),
        (RefusalReason::StreamId, reasons::REJECTED_STREAM_ID),
        (RefusalReason::Busy, reasons::BUSY),
        (RefusalReason::PortInUse, reasons::PORT_IN_USE),
        (RefusalReason::Unreachable, reasons::UNREACHABLE),
        (RefusalReason::BindFailed, reasons::UNREACHABLE),
        (RefusalReason::Rejected { code: 1001 }, reasons::UNREACHABLE),
    ];
    for (refusal, reason) in cases {
        rig.fake.state(IngestState::Refused(refusal));
        rig.run_for(ms(5));
        let s = rig.worker.status();
        assert_eq!((s.state, s.reason), (SrtState::Refused, Some(reason)));
        // A caller retrying keeps the last reason while it connects.
        rig.fake.state(IngestState::Connecting);
        rig.run_for(ms(5));
        assert_eq!(rig.worker.status().state, SrtState::Connecting);
        assert_eq!(rig.worker.status().reason, Some(reason));
    }
    rig.connect();
    rig.run_for(ms(5));
    rig.fake.state(IngestState::Lost(LossReason::TimedOut));
    rig.run_for(ms(5));
    assert_eq!(rig.worker.status().reason, Some(reasons::UNREACHABLE));
}

#[test]
fn a_discontinuity_resets_the_clock_and_pictures_go_on() {
    let mut rig = Rig::new(IngestMode::Listener, SPS_PYRAMID);
    rig.connect();
    rig.gop(PLAIN, 30, 0);
    // The sender's timeline jumps 100 s ahead without a new connection.
    // Releases go on at the same pace: only the stamps jump.
    rig.base += 9_000_000;
    rig.gop(PLAIN, 30, 0);
    rig.run_to_end();
    let status = rig.worker.status();
    assert!(status.counts.discontinuities >= 1);
    assert_eq!(status.counts.connections, 1);
    let pictures = rig.pictures();
    assert!(pictures.len() >= 55, "{}", pictures.len());
    assert_in_order_on_time(&pictures);
}

#[test]
fn the_ts_discontinuity_flag_is_counted() {
    let mut rig = Rig::new(IngestMode::Listener, SPS_PYRAMID);
    rig.connect();
    rig.gop(PLAIN, 10, 0);
    let dts = rig.base + rig.next_decode * FRAME;
    let flagged = rig.ts.packets(
        VIDEO_PID,
        &pes(0xe0, dts, Some(dts), &picture(SPS_PYRAMID, true, 100)),
        Some((dts - rig.mux_delay) * 300),
        true,
    );
    let r = rig.release(dts - rig.mux_delay - rig.base);
    rig.script(&flagged, r);
    rig.run_to_end();
    assert!(rig.worker.status().counts.discontinuities >= 1);
}

#[test]
fn an_overflow_drops_to_the_next_idr() {
    let mut rig = Rig::new(IngestMode::Listener, SPS_PYRAMID);
    rig.connect();
    // A burst: four seconds of stream released at once, more than latency + 2 s.
    let at = rig.release(0);
    rig.r0 = at.as_nanos();
    let mut burst = Vec::new();
    for i in 0..120 {
        let dts = rig.base + i * FRAME;
        let idr = i % 30 == 0;
        if idr {
            burst.extend(rig.ts.psi(0x1b, false));
        }
        let p = pes(0xe0, dts, Some(dts), &picture(SPS_PYRAMID, idr, 200));
        burst.extend(
            rig.ts
                .packets(VIDEO_PID, &p, Some((dts - rig.mux_delay) * 300), false),
        );
    }
    rig.script(&burst, at);
    rig.run_for(Duration::from_secs(6));
    let status = rig.worker.status();
    assert!(status.counts.overflows >= 1, "{status:?}");
    assert!(status.counts.dropped_units > 0);
    assert!(status.counts.pictures > 0);
}

#[test]
fn a_source_not_shown_for_two_seconds_releases_pictures_but_keeps_decoding_and_sound() {
    let mut rig = Rig::new(IngestMode::Listener, SPS_PYRAMID);
    rig.sound = true;
    rig.connect();
    for _ in 0..8 {
        rig.gop(PLAIN, 30, 0);
    }
    rig.run_for(Duration::from_secs(2));
    let shown = rig.pictures().len();
    assert!(shown > 0);
    let now = rig.clock.now();
    rig.worker.set_shown(false, now);
    rig.run_for(ms(1900));
    let still_published = rig.pictures().len();
    assert!(still_published > shown, "published during the 2 s grace");
    let sound_before = rig.out.lock().unwrap().sound.len();
    rig.run_for(Duration::from_secs(2));
    let status = rig.worker.status();
    assert!(status.counts.rested > 0);
    assert!(rig.pictures().len() <= still_published + 4);
    assert!(rig.worker.decoding());
    assert!(rig.out.lock().unwrap().sound.len() > sound_before);
    let now = rig.clock.now();
    rig.worker.set_shown(true, now);
    let before = rig.pictures().len();
    rig.run_for(Duration::from_secs(1));
    assert!(rig.pictures().len() > before);
}

#[test]
fn sound_stays_within_one_block_of_the_pictures() {
    let mut rig = Rig::new(IngestMode::Listener, SPS_PYRAMID);
    rig.sound = true;
    rig.connect();
    for _ in 0..3 {
        rig.gop(PLAIN, 30, 0);
    }
    rig.run_to_end();
    let out = rig.out.lock().unwrap();
    assert!(!out.sound.is_empty());
    // A picture's stamp and the sound of the same stream time differ by the decode
    // allowance only.
    let first_picture = out.pictures[0].0;
    let first_sound = out.sound[0].0;
    let diff = first_picture.as_nanos().abs_diff(first_sound.as_nanos());
    assert!(diff <= 21_333_334, "{diff}");
    // Sound of a picture's stream time plays at that picture's show time (decode time
    // included): stream time 0 of both.
    assert!(
        diff <= 1_000_000,
        "{diff} ns between picture and sound of PTS 0"
    );
    assert!(
        out.sound
            .iter()
            .all(|(_, rate, n)| *rate == 48_000 && *n == 2048)
    );
}

#[test]
fn more_than_two_channels_are_refused_and_the_picture_plays_on() {
    let mut rig = Rig::new(IngestMode::Listener, SPS_PYRAMID);
    rig.connect();
    rig.sound = true;
    rig.gop(PLAIN, 10, 0);
    let dts = rig.base;
    let six = pes(0xc0, dts, None, &adts(6));
    let b = rig.ts.packets(AUDIO_PID, &six, None, false);
    let r = rig.last_release;
    rig.script(&b, r);
    rig.gop(PLAIN, 10, 0);
    rig.run_to_end();
    let status = rig.worker.status();
    assert_eq!(status.detail, Some("channels"));
    assert!(!rig.pictures().is_empty());
}

#[test]
fn damaged_units_are_still_decoded_and_counted() {
    let mut rig = Rig::new(IngestMode::Listener, SPS_PYRAMID);
    rig.connect();
    rig.gop(PLAIN, 5, 0);
    let dts = rig.base + rig.next_decode * FRAME;
    let p = pes(0xe0, dts, Some(dts), &picture(SPS_PYRAMID, false, 300));
    let b = rig
        .ts
        .packets(VIDEO_PID, &p, Some((dts - rig.mux_delay) * 300), false);
    let r = rig.release(dts - rig.mux_delay - rig.base);
    rig.fake.chunk_after_gap(Bytes::from(b), r);
    rig.last_release = r;
    rig.next_decode += 1;
    rig.run_to_end();
    let status = rig.worker.status();
    assert_eq!(status.counts.damaged_units, 1);
    assert_eq!(status.counts.pictures, 7);
}

#[test]
fn a_capped_source_closes_its_decoder_and_starts_again_at_a_keyframe() {
    let mut rig = Rig::new(IngestMode::Listener, SPS_PYRAMID);
    rig.connect();
    for _ in 0..4 {
        rig.gop(PLAIN, 30, 0);
    }
    rig.run_for(ms(1500));
    assert!(rig.worker.decoding());
    rig.worker.set_capped(true);
    rig.run_for(ms(500));
    assert!(!rig.worker.decoding());
    assert_eq!(rig.live_decoders.load(Ordering::Relaxed), 0);
    let before = rig.pictures().len();
    rig.run_for(ms(500));
    assert_eq!(rig.pictures().len(), before);
    rig.worker.set_capped(false);
    rig.run_to_end();
    assert!(rig.worker.decoding());
    assert!(rig.pictures().len() > before);
}

#[test]
fn a_failed_start_is_retried_with_back_off() {
    let mut rig = Rig::new(IngestMode::Caller, SPS_PYRAMID);
    rig.fake.fail_next_start(StartError::Spawn);
    let t0 = rig.clock.now();
    rig.worker.turn(t0);
    assert!(!rig.fake.running());
    rig.clock.set(t0 + ms(400));
    rig.worker.turn(rig.clock.now());
    assert!(!rig.fake.running());
    rig.clock.set(t0 + ms(500));
    rig.worker.turn(rig.clock.now());
    assert!(rig.fake.running());
}

/// Plays `seconds` of one-second GOPs with the sender's clock `ppm` fast, a GOP at a
/// time, and checks every picture is in order and on time and that the latency after
/// the last byte stays H plus the decode time at the end.
fn play_with_drift(seconds: usize, ppm: i64) {
    let mut rig = Rig::new(IngestMode::Listener, SPS_PYRAMID);
    rig.ppm = ppm;
    rig.connect();
    for _ in 0..seconds {
        rig.gop(PLAIN, 29, 0);
        let until = rig.last_release;
        rig.run_until(until);
    }
    rig.run_to_end();
    let pictures = rig.pictures();
    assert_in_order_on_time(&pictures);
    let status = rig.worker.status();
    assert_eq!(status.counts.late_pictures, 0);
    assert_eq!(status.counts.overflows, 0);
    assert_eq!(pictures.len(), seconds * 30);
    let released = &rig.unit_released;
    let tail = &pictures[pictures.len() - 300..];
    for (stamp, _) in tail {
        let r = released
            .iter()
            .rev()
            .map(|(_, r)| *r)
            .find(|r| r <= stamp)
            .unwrap();
        let latency = stamp.saturating_since(r);
        assert!(latency <= HOLD + DECODE_TIME + ms(2), "{latency:?}");
        assert!(latency + ms(2) >= HOLD + DECODE_TIME, "{latency:?}");
    }
}

#[test]
fn a_200_ppm_drift_over_two_minutes_keeps_pictures_on_time() {
    play_with_drift(120, 200);
    play_with_drift(120, -200);
}

#[test]
#[ignore = "slow: an hour of stream time"]
fn slow_an_hour_of_200_ppm_drift_keeps_pictures_on_time() {
    play_with_drift(3600, 200);
}

#[test]
fn a_source_capped_from_the_start_is_not_refused_for_want_of_a_keyframe() {
    let mut rig = Rig::new(IngestMode::Listener, SPS_PYRAMID);
    rig.connect();
    rig.worker.set_capped(true);
    for _ in 0..12 {
        rig.gop(PLAIN, 30, 0);
    }
    rig.run_for(Duration::from_secs(11));
    let status = rig.worker.status();
    assert_ne!(status.detail, Some("no keyframe"));
    assert_ne!(status.reason, Some(reasons::UNSUPPORTED_CONTENT));
    assert!(rig.pictures().is_empty(), "capped: nothing decoded");
    rig.worker.set_capped(false);
    rig.run_to_end();
    assert!(rig.worker.decoding());
    assert!(
        !rig.pictures().is_empty(),
        "decodes from the next IDR once uncapped"
    );
}

#[test]
fn an_idle_worker_parks_until_rung_and_a_connected_one_reads_its_counters() {
    let mut rig = Rig::new(IngestMode::Listener, SPS_PYRAMID);
    rig.fake.state(IngestState::Listening);
    let now = rig.clock.now();
    assert_eq!(rig.worker.turn(now), None, "an idle listener has no timer");
    assert_eq!(rig.worker.turn(now + ms(500)), None);
    rig.connect();
    let now = rig.clock.now() + Duration::from_secs(1);
    rig.clock.set(now);
    let due = rig
        .worker
        .turn(now)
        .expect("connected: the counters are read");
    assert!(due <= now + Duration::from_secs(10));
}

/// The worker's sink in the studio: pictures into the real [`GuestPictures`].
struct GuestSink(Arc<crate::guest::handoff::GuestPictures>);

impl SrtSink for GuestSink {
    fn picture(&mut self, frame: VideoFrame) {
        self.0.publish(frame);
    }
    fn sound(&mut self, _: Timestamp, _: u32, _: u16, _: &[f32]) {}
    fn blank(&mut self) {
        self.0.blank();
    }
    fn turned(&mut self) {
        self.0.drop_returned();
    }
}

#[test]
fn depth_three_stays_within_the_decoder_surfaces_through_the_studio_hand_off() {
    // The muxer's DTS lag equal to the depth (x264 and FFmpeg), and larger: the
    // larger lag waits in the encoded queue, not in decoder surfaces.
    for shift in [3, 6] {
        depth_three_within_the_surfaces(shift);
    }
}

fn depth_three_within_the_surfaces(shift: i64) {
    use crate::guest::handoff::{Due, GuestPictures};
    use std::collections::VecDeque;

    let pictures = GuestPictures::new();
    let shared = Arc::clone(&pictures);
    let mut rig = Rig::with_sink(IngestMode::Listener, SPS_NO_RESTRICTION, move |_, _| {
        Box::new(GuestSink(shared))
    });
    rig.connect();
    for _ in 0..4 {
        rig.gop(DEPTH_3, 4, shift);
    }
    // A 60 Hz render tick takes the due picture and keeps it shown; the two before it
    // stay leased to GPU work in flight; older ones go back, as the node does.
    let tick = Duration::from_nanos(16_666_667);
    let mut next_tick = rig.clock.now();
    let mut held: VecDeque<VideoFrame> = VecDeque::new();
    let mut shown = 0u32;
    let end = rig.last_release + Duration::from_secs(2);
    let mut most = 0;
    loop {
        let now = rig.clock.now();
        let due = rig.worker.turn(now);
        if now >= next_tick {
            if let Due::Picture(frame) = pictures.take(now) {
                shown += 1;
                held.push_back(frame);
            }
            while held.len() > 3 {
                let Some(f) = held.pop_front() else { break };
                if let Err(f) = pictures.give_back(f) {
                    held.push_front(f);
                    break;
                }
            }
            next_tick = now + tick;
        }
        most = most.max(rig.surfaces.live.load(Ordering::Relaxed));
        if now >= end {
            break;
        }
        let mut next = due.unwrap_or(end).min(end).min(next_tick);
        if let Some(r) = rig.fake.next_release() {
            next = next.min(r);
        }
        rig.clock.set(next.max(now + Duration::from_micros(100)));
    }
    let status = rig.worker.status();
    assert_eq!(status.reason, None, "{:?}", status.detail);
    assert_eq!(rig.worker.depth(), 3);
    assert_eq!(status.counts.late_pictures, 0, "shift {shift}");
    assert_eq!(u64::from(shown), status.counts.pictures, "shift {shift}");
    // Decoder output 1 + reorder 3 + waiting 1 + shown 1 + GPU 2 (spec step 9): the
    // decoder never runs out of surfaces (`dropped_no_surface == 0`).
    assert!(
        most as usize <= DECODER_SURFACES,
        "shift {shift}: {most} surfaces held at once, the cap is {DECODER_SURFACES}"
    );
    assert_eq!(
        pictures.skipped(),
        0,
        "shift {shift}: a picture dropped unshown"
    );
}

#[test]
fn a_hidden_worker_parks_once_its_pictures_rest() {
    // Device test 2026-12-20: a hidden source spun a core, because the rest deadline
    // stayed `now` after it passed.
    let mut rig = Rig::new(IngestMode::Listener, SPS_PYRAMID);
    rig.fake.state(IngestState::Listening);
    let now = rig.clock.now();
    rig.worker.set_shown(false, now);
    let due = rig.worker.turn(now).expect("the rest starts in 2 s");
    assert_eq!(due, now + PICTURE_REST_AFTER);
    let later = now + PICTURE_REST_AFTER + ms(1);
    rig.clock.set(later);
    assert_eq!(
        rig.worker.turn(later),
        None,
        "resting and idle: parks until rung"
    );

    // Connected and hidden: every deadline is in the future, so the thread sleeps.
    rig.connect();
    for _ in 0..4 {
        rig.gop(PLAIN, 30, 0);
    }
    rig.run_for(Duration::from_secs(3));
    for _ in 0..50 {
        let now = rig.clock.now();
        if let Some(due) = rig.worker.turn(now) {
            assert!(
                due > now,
                "a hidden connected worker never asks to run at once"
            );
            rig.clock.set(due);
        } else {
            break;
        }
    }
}
