//! Heap allocations of the MPEG-TS demuxer (`rbs-mpegts`, spec
//! `docs/specs/mpegts-demux.md` invariant 13): after warm-up, demuxing a steady stream
//! whose unit buffers are recycled allocates nothing. The stream comes from this
//! crate's muxer; the test lives here because counting needs a global allocator,
//! which is `unsafe`, and `rbs-mpegts` has none.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicU64, Ordering};

use rbs_core::media::{BitstreamFormat, Bytes, CodecId, ContainerId, EncodedPacket, StreamIndex};
use rbs_core::time::Timestamp;
use rbs_mpegts::{Demuxer, Event};
use rbs_mux::conformance::{aac_stream, h264_stream};
use rbs_mux::{MuxerConfig, MuxerFactory};
use rbs_mux_mpegts::MpegTsMuxerFactory;

struct Counting;

static ALLOCS: AtomicU64 = AtomicU64::new(0);

// SAFETY: forwards every call unchanged to the system allocator; only counts calls.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCS.fetch_add(1, Ordering::Relaxed);
        // SAFETY: same contract as the caller's, forwarded to `System`.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: `ptr` came from `System.alloc` with this `layout`.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        ALLOCS.fetch_add(1, Ordering::Relaxed);
        // SAFETY: `ptr` came from `System.alloc` with this `layout`.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

/// Muxed bytes of `frames` video frames (IDR every 30) with AAC, in 1316-byte chunks
/// as SRT delivers them.
fn stream(frames: u64) -> Vec<Vec<u8>> {
    let config = MuxerConfig::new(ContainerId::MpegTs, vec![h264_stream(), aac_stream()]);
    let mut muxer = MpegTsMuxerFactory.create(&config).unwrap();
    let mut chunks = Vec::new();
    muxer.begin(&mut chunks).unwrap();
    let mut audio = 0u64;
    for i in 0..frames {
        let t = Timestamp::from_nanos(1_000_000_000 + i * 33_333_333);
        let keyframe = i % 30 == 0;
        let size = if keyframe {
            40_000
        } else {
            3_000 + (i as usize * 37) % 4_000
        };
        let mut data = (size as u32 - 4).to_be_bytes().to_vec();
        data.push(if keyframe { 0x65 } else { 0x41 });
        data.resize(size, 0xab);
        let lp = BitstreamFormat::LengthPrefixed { length_size: 4 };
        let video = EncodedPacket::new(CodecId::H264, lp, t, t, keyframe, Bytes::from(data));
        muxer
            .write(StreamIndex(0), &video.unwrap(), &mut chunks)
            .unwrap();
        while 1_000_000_000 + audio * 21_333_333 <= t.as_nanos() {
            let at = Timestamp::from_nanos(1_000_000_000 + audio * 21_333_333);
            let frame = vec![audio as u8; 300];
            let packet = EncodedPacket::new(
                CodecId::Aac,
                BitstreamFormat::Raw,
                at,
                at,
                true,
                Bytes::from(frame),
            );
            muxer
                .write(StreamIndex(1), &packet.unwrap(), &mut chunks)
                .unwrap();
            audio += 1;
        }
    }
    let bytes: Vec<u8> = chunks.iter().flat_map(|c| c.data.iter().copied()).collect();
    bytes.chunks(1316).map(<[u8]>::to_vec).collect()
}

fn run(demuxer: &mut Demuxer, chunks: &[Vec<u8>]) -> u64 {
    let mut units = 0;
    for chunk in chunks {
        demuxer.feed(chunk);
        while let Some(event) = demuxer.poll() {
            if let Event::AccessUnit(unit) = event {
                units += 1;
                demuxer.recycle(unit.data);
            }
        }
    }
    units
}

#[test]
fn steady_demux_with_recycled_buffers_allocates_nothing() {
    // The warm-up covers several keyframes: when a unit completes in the chunk where
    // the next one starts, two video buffers alternate, and each grows to the keyframe
    // size the first time a keyframe lands in it.
    let chunks = stream(480);
    let (warm, steady) = chunks.split_at(chunks.len() / 2);
    let mut demuxer = Demuxer::new();
    assert!(run(&mut demuxer, warm) > 100);
    let before = ALLOCS.load(Ordering::Relaxed);
    let units = run(&mut demuxer, steady);
    let allocations = ALLOCS.load(Ordering::Relaxed) - before;
    assert!(units > 100);
    assert_eq!(
        allocations, 0,
        "{allocations} allocations for {units} units"
    );
}
