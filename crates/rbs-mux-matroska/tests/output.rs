//! Checks the bytes the Matroska muxer writes with a small EBML reader.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use rbs_core::media::{
    BitstreamFormat, Bytes, ChunkKind, CodecId, ContainerId, EncodedPacket, MuxChunk, StreamIndex,
};
use rbs_core::time::Timestamp;
use rbs_mux::conformance::{SYNTHETIC_ASC, SYNTHETIC_AVCC, aac_stream, h264_stream};
use rbs_mux::{CreateError, MuxError, MuxerConfig, MuxerFactory};
use rbs_mux_matroska::{Chapter, ChapterError, MatroskaMuxerFactory, append_chapters};

/// The bytes the chapters are written into, in memory.
type MemoryFile = std::io::Cursor<Vec<u8>>;

const LP4: BitstreamFormat = BitstreamFormat::LengthPrefixed { length_size: 4 };
const MKV: ContainerId = ContainerId::Matroska;

const SEGMENT: u64 = 0x1853_8067;
const CLUSTER: u64 = 0x1f43_b675;
/// Master elements whose payload is more elements.
const MASTERS: [u64; 14] = [
    0x1a45_dfa3,
    SEGMENT,
    0x1549_a966,
    0x1654_ae6b,
    0xae,
    0xe0,
    0xe1,
    CLUSTER,
    SEEK_HEAD,
    0x4dbb,
    CHAPTERS,
    0x45b9,
    0xb6,
    0x80,
];
const SEEK_HEAD: u64 = 0x114d_9b74;
const CHAPTERS: u64 = 0x1043_a770;

#[derive(Debug)]
struct Element {
    id: u64,
    data: Vec<u8>,
    children: Vec<Element>,
}

impl Element {
    fn child(&self, id: u64) -> &Element {
        self.children
            .iter()
            .find(|e| e.id == id)
            .unwrap_or_else(|| panic!("no {id:#x} in {:#x}", self.id))
    }

    fn all(&self, id: u64) -> impl Iterator<Item = &Element> {
        self.children.iter().filter(move |e| e.id == id)
    }

    fn uint(&self) -> u64 {
        self.data.iter().fold(0, |v, b| (v << 8) | u64::from(*b))
    }
}

/// (length, value) of the variable-length integer at `at`; `keep_marker` for ids.
fn vint(bytes: &[u8], at: usize, keep_marker: bool) -> (usize, u64) {
    let first = bytes[at];
    let len = first.leading_zeros() as usize + 1;
    assert!(len <= 8, "bad vint at {at}");
    let mut value = if keep_marker {
        u64::from(first)
    } else {
        u64::from(first) & ((1 << (8 - len)) - 1)
    };
    for b in &bytes[at + 1..at + len] {
        value = (value << 8) | u64::from(*b);
    }
    (len, value)
}

fn parse(bytes: &[u8]) -> Vec<Element> {
    let mut pos = 0;
    let mut out = Vec::new();
    while pos < bytes.len() {
        let (id_len, id) = vint(bytes, pos, true);
        let (size_len, size) = vint(bytes, pos + id_len, false);
        let start = pos + id_len + size_len;
        let unknown = size == (1 << (7 * size_len)) - 1;
        let end = if unknown {
            bytes.len()
        } else {
            start + size as usize
        };
        assert!(end <= bytes.len(), "element {id:#x} overruns");
        let data = bytes[start..end].to_vec();
        let children = if MASTERS.contains(&id) {
            parse(&data)
        } else {
            Vec::new()
        };
        out.push(Element { id, data, children });
        pos = end;
    }
    out
}

struct SimpleBlock {
    track: u64,
    relative: i16,
    keyframe: bool,
    data: Vec<u8>,
}

/// Reads one Cluster chunk: (cluster timestamp, blocks).
fn cluster(chunk: &[u8]) -> (u64, Vec<SimpleBlock>) {
    let elements = parse(chunk);
    assert_eq!(elements.len(), 1, "a chunk is exactly one Cluster");
    let c = &elements[0];
    assert_eq!(c.id, CLUSTER);
    assert_eq!(c.children[0].id, 0xe7, "Timestamp first");
    let blocks = c
        .all(0xa3)
        .map(|b| {
            let (len, track) = vint(&b.data, 0, false);
            SimpleBlock {
                track,
                relative: i16::from_be_bytes([b.data[len], b.data[len + 1]]),
                keyframe: b.data[len + 2] & 0x80 != 0,
                data: b.data[len + 3..].to_vec(),
            }
        })
        .collect();
    (c.children[0].uint(), blocks)
}

fn at(ms: u64) -> Timestamp {
    Timestamp::from_nanos(7_000_000_000 + ms * 1_000_000)
}

fn video(
    pts: u64,
    dts: u64,
    keyframe: bool,
    data: Vec<u8>,
    format: BitstreamFormat,
) -> EncodedPacket {
    EncodedPacket::new(
        CodecId::H264,
        format,
        at(pts),
        at(dts),
        keyframe,
        Bytes::from(data),
    )
    .unwrap()
}

fn audio(ms: u64) -> EncodedPacket {
    EncodedPacket::new(
        CodecId::Aac,
        BitstreamFormat::Raw,
        at(ms),
        at(ms),
        true,
        Bytes::from_static(&[1, 2, 3]),
    )
    .unwrap()
}

fn is_key(chunk: &MuxChunk) -> bool {
    matches!(chunk.kind, ChunkKind::Media { keyframe: true, .. })
}

#[test]
fn header_has_ebml_info_and_tracks_in_a_live_segment() {
    let config = MuxerConfig::new(MKV, vec![h264_stream(), aac_stream()]);
    let mut muxer = MatroskaMuxerFactory.create(&config).unwrap();
    let mut chunks = Vec::new();
    muxer.begin(&mut chunks).unwrap();
    assert_eq!(chunks.len(), 1);
    assert_eq!(chunks[0].kind, ChunkKind::Header);
    let bytes = &chunks[0].data;
    let top = parse(bytes);
    assert_eq!(top.len(), 2);
    assert_eq!(top[0].child(0x4282).data, b"matroska");
    assert_eq!(top[1].id, SEGMENT);
    let segment_size = &bytes[bytes.len() - top[1].data.len() - 8..][..8];
    assert_eq!(
        segment_size,
        [0x01, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff],
        "unknown size"
    );
    let info = top[1].child(0x1549_a966);
    assert_eq!(info.child(0x2a_d7b1).uint(), 1_000_000, "milliseconds");
    let entries: Vec<&Element> = top[1].child(0x1654_ae6b).all(0xae).collect();
    assert_eq!(entries.len(), 2);
    let v = entries[0];
    assert_eq!(v.child(0xd7).uint(), 1);
    assert_eq!(v.child(0x83).uint(), 1, "video");
    assert_eq!(v.child(0x86).data, b"V_MPEG4/ISO/AVC");
    assert_eq!(v.child(0x63a2).data, SYNTHETIC_AVCC);
    assert_eq!(v.child(0x23_e383).uint(), 33_333_333, "30 fps");
    assert_eq!(v.child(0xe0).child(0xb0).uint(), 320);
    assert_eq!(v.child(0xe0).child(0xba).uint(), 240);
    let a = entries[1];
    assert_eq!(a.child(0xd7).uint(), 2);
    assert_eq!(a.child(0x83).uint(), 2, "audio");
    assert_eq!(a.child(0x86).data, b"A_AAC");
    assert_eq!(a.child(0x63a2).data, SYNTHETIC_ASC);
    let rate = f64::from_bits(a.child(0xe1).child(0xb5).uint());
    assert_eq!(rate, 48_000.0);
    assert_eq!(a.child(0xe1).child(0x9f).uint(), 2);
}

#[test]
fn clusters_start_at_keyframes_in_decode_order() {
    let config = MuxerConfig::new(MKV, vec![h264_stream(), aac_stream()]);
    let mut muxer = MatroskaMuxerFactory.create(&config).unwrap();
    let mut chunks = Vec::new();
    muxer.begin(&mut chunks).unwrap();
    // Audio at 21 ms arrives after video at 33 ms: blocks are sorted by dts.
    let key = video(0, 0, true, vec![0, 0, 0, 2, 0x65, 9], LP4);
    muxer.write(StreamIndex(0), &key, &mut chunks).unwrap();
    let p = video(33, 33, false, vec![0, 0, 0, 2, 0x41, 8], LP4);
    muxer.write(StreamIndex(0), &p, &mut chunks).unwrap();
    muxer
        .write(StreamIndex(1), &audio(21), &mut chunks)
        .unwrap();
    assert_eq!(
        chunks.len(),
        1,
        "blocks are collected until the cluster ends"
    );
    let next_key = video(66, 66, true, vec![0, 0, 0, 2, 0x65, 7], LP4);
    muxer.write(StreamIndex(0), &next_key, &mut chunks).unwrap();
    assert_eq!(chunks.len(), 2, "a video keyframe ends the cluster");
    muxer.finish(&mut chunks).unwrap();
    chunks.retain(MuxChunk::is_sequential); // Clusters only, no patches.
    assert_eq!(chunks.len(), 3, "finish emits the last cluster, no trailer");
    assert!(chunks[1..].iter().all(is_key));
    assert_eq!(
        chunks[1].kind,
        ChunkKind::Media {
            keyframe: true,
            timestamp: at(0)
        }
    );

    // Time 0 is one interleaving bound (1 s) before the first dts.
    let (base, blocks) = cluster(&chunks[1].data);
    assert_eq!(base, 1000);
    let order: Vec<(u64, i16, bool)> = blocks
        .iter()
        .map(|b| (b.track, b.relative, b.keyframe))
        .collect();
    assert_eq!(order, [(1, 0, true), (2, 21, true), (1, 33, false)]);
    assert_eq!(blocks[0].data, [0, 0, 0, 2, 0x65, 9]);
    assert_eq!(blocks[1].data, [1, 2, 3]);
    let (base, blocks) = cluster(&chunks[2].data);
    assert_eq!(base, 1066);
    assert_eq!(blocks.len(), 1);
    assert_eq!(blocks[0].data, [0, 0, 0, 2, 0x65, 7]);
}

#[test]
fn block_timestamps_are_presentation_times() {
    let config = MuxerConfig::new(MKV, vec![h264_stream()]);
    let mut muxer = MatroskaMuxerFactory.create(&config).unwrap();
    let mut chunks = Vec::new();
    muxer.begin(&mut chunks).unwrap();
    // I P B B in decode order: pts 66, 166, 100, 133 with dts 0, 33, 66, 100.
    for (pts, dts, key) in [
        (66, 0, true),
        (166, 33, false),
        (100, 66, false),
        (133, 100, false),
    ] {
        let t = if key { 0x65 } else { 0x41 };
        let p = video(pts, dts, key, vec![0, 0, 0, 2, t, pts as u8], LP4);
        muxer.write(StreamIndex(0), &p, &mut chunks).unwrap();
    }
    muxer.finish(&mut chunks).unwrap();
    chunks.retain(MuxChunk::is_sequential); // Clusters only, no patches.
    let (base, blocks) = cluster(&chunks[1].data);
    assert_eq!(base, 1066, "the earliest pts");
    let rel: Vec<i16> = blocks.iter().map(|b| b.relative).collect();
    assert_eq!(rel, [0, 100, 34, 67], "decode order, presentation times");
}

#[test]
fn long_gops_are_split_at_the_cluster_duration() {
    let config = MuxerConfig::new(MKV, vec![h264_stream()]);
    let mut muxer = MatroskaMuxerFactory.create(&config).unwrap();
    let mut chunks = Vec::new();
    muxer.begin(&mut chunks).unwrap();
    for i in 0..75u64 {
        let ms = i * 1000 / 30;
        let data = vec![0, 0, 0, 2, if i == 0 { 0x65 } else { 0x41 }, i as u8];
        muxer
            .write(
                StreamIndex(0),
                &video(ms, ms, i == 0, data, LP4),
                &mut chunks,
            )
            .unwrap();
    }
    muxer.finish(&mut chunks).unwrap();
    chunks.retain(MuxChunk::is_sequential); // Clusters only, no patches.
    let keys: Vec<bool> = chunks[1..].iter().map(is_key).collect();
    assert_eq!(keys, [true, false, false]);
    let counts: Vec<usize> = chunks[1..]
        .iter()
        .map(|c| cluster(&c.data).1.len())
        .collect();
    assert_eq!(counts, [30, 30, 15]);
    assert!(cluster(&chunks[2].data).1.iter().all(|b| !b.keyframe));
}

#[test]
fn streams_arriving_out_of_order_keep_their_timestamps() {
    let config = MuxerConfig::new(MKV, vec![h264_stream(), aac_stream()]);
    let mut muxer = MatroskaMuxerFactory.create(&config).unwrap();
    let mut chunks = Vec::new();
    muxer.begin(&mut chunks).unwrap();
    // Audio first; then video whose dts is 66 ms earlier.
    muxer
        .write(StreamIndex(1), &audio(100), &mut chunks)
        .unwrap();
    for (pts, dts) in [(34, 34), (67, 67)] {
        let p = video(pts, dts, dts == 34, vec![0, 0, 0, 2, 0x41, 1], LP4);
        muxer.write(StreamIndex(0), &p, &mut chunks).unwrap();
    }
    muxer.finish(&mut chunks).unwrap();
    chunks.retain(MuxChunk::is_sequential); // Clusters only, no patches.
    assert_eq!(
        chunks[1].kind,
        ChunkKind::Media {
            keyframe: true,
            timestamp: at(34)
        }
    );
    // Origin: the first dts (audio at 100 ms) minus 1 s.
    let (base, blocks) = cluster(&chunks[1].data);
    assert_eq!(base, 934);
    let order: Vec<(u64, i16)> = blocks.iter().map(|b| (b.track, b.relative)).collect();
    assert_eq!(order, [(1, 0), (1, 33), (2, 66)]);

    let mut fresh = MatroskaMuxerFactory.create(&config).unwrap();
    fresh.begin(&mut Vec::new()).unwrap();
    fresh
        .write(StreamIndex(1), &audio(2000), &mut Vec::new())
        .unwrap();
    let way_early = video(0, 0, false, vec![0, 0, 0, 2, 0x41, 1], LP4);
    assert!(matches!(
        fresh.write(StreamIndex(0), &way_early, &mut Vec::new()),
        Err(MuxError::InvalidPacket(_))
    ));
}

#[test]
fn annexb_input_is_converted_and_bad_input_leaves_no_output() {
    let mut stream = h264_stream();
    stream.bitstream = BitstreamFormat::AnnexB;
    let config = MuxerConfig::new(MKV, vec![stream]);
    let mut muxer = MatroskaMuxerFactory.create(&config).unwrap();
    let mut chunks = Vec::new();
    muxer.begin(&mut chunks).unwrap();
    let au = vec![
        0, 0, 1, 0x09, 0xf0, // AUD
        0, 0, 0, 1, 0x67, 0x64, 0x00, 0x1f, 0xac, 0xd9, 0x40, 0x50, 0x05, // SPS
        0, 0, 1, 0x68, 0xeb, 0xe3, 0xcb, // PPS (both as in the avcC)
        0, 0, 0, 1, 0x06, 5, // SEI
        0, 0, 1, 0x65, 1, 2, // IDR
    ];
    let annexb = BitstreamFormat::AnnexB;
    muxer
        .write(StreamIndex(0), &video(0, 0, true, au, annexb), &mut chunks)
        .unwrap();
    // A changed SPS and an access unit of empty units: both keyframes that would end
    // the cluster, both refused before anything is emitted.
    let changed = video(
        33,
        33,
        true,
        vec![0, 0, 1, 0x67, 0x42, 0, 0x1e, 0, 0, 1, 0x65, 1],
        annexb,
    );
    let empty = video(33, 33, true, vec![0, 0, 1, 0, 0, 1, 0x09, 0x10], annexb);
    for bad in [changed, empty] {
        assert!(matches!(
            muxer.write(StreamIndex(0), &bad, &mut chunks),
            Err(MuxError::InvalidPacket(_))
        ));
    }
    assert_eq!(chunks.len(), 1);
    let next = video(66, 66, true, vec![0, 0, 1, 0x65, 3], annexb);
    muxer.write(StreamIndex(0), &next, &mut chunks).unwrap();
    muxer.finish(&mut chunks).unwrap();
    chunks.retain(MuxChunk::is_sequential); // Clusters only, no patches.
    let blocks: Vec<Vec<u8>> = chunks[1..]
        .iter()
        .flat_map(|c| cluster(&c.data).1)
        .map(|b| b.data)
        .collect();
    assert_eq!(
        blocks,
        [
            vec![0, 0, 0, 2, 0x06, 5, 0, 0, 0, 3, 0x65, 1, 2],
            vec![0, 0, 0, 2, 0x65, 3],
        ],
        "AUD and parameter sets dropped; the pending unit survived the flush"
    );
}

#[test]
fn audio_only_output_has_keyframe_clusters() {
    let config = MuxerConfig::new(MKV, vec![aac_stream()]);
    let mut muxer = MatroskaMuxerFactory.create(&config).unwrap();
    let mut chunks = Vec::new();
    muxer.begin(&mut chunks).unwrap();
    for i in 0..100 {
        muxer
            .write(StreamIndex(0), &audio(i * 21), &mut chunks)
            .unwrap();
    }
    muxer.finish(&mut chunks).unwrap();
    chunks.retain(MuxChunk::is_sequential); // Clusters only, no patches.
    assert!(chunks.len() > 2, "clusters by duration");
    assert!(chunks[1..].iter().all(is_key));
    assert!(
        chunks[1..]
            .iter()
            .flat_map(|c| cluster(&c.data).1)
            .all(|b| b.keyframe)
    );
}

#[test]
fn rejects_bad_configs_and_packets() {
    let f = MatroskaMuxerFactory;
    let config = |streams| MuxerConfig::new(MKV, streams);
    assert!(matches!(
        f.create(&MuxerConfig::new(ContainerId::Flv, vec![h264_stream()])),
        Err(CreateError::Unsupported { .. })
    ));
    assert!(matches!(
        f.create(&config(vec![])),
        Err(CreateError::InvalidConfig(_))
    ));
    assert!(matches!(
        f.create(&config(vec![h264_stream(), h264_stream()])),
        Err(CreateError::Unsupported { .. })
    ));
    let mut wrong_length = h264_stream();
    wrong_length.bitstream = BitstreamFormat::LengthPrefixed { length_size: 2 };
    assert!(matches!(
        f.create(&config(vec![wrong_length])),
        Err(CreateError::InvalidConfig(_))
    ));
    let mut bad_asc = aac_stream();
    bad_asc.extradata = Bytes::new();
    assert!(matches!(
        f.create(&config(vec![bad_asc])),
        Err(CreateError::InvalidConfig(_))
    ));

    let mut muxer = f
        .create(&config(vec![h264_stream(), aac_stream()]))
        .unwrap();
    let mut out = Vec::new();
    let packet = video(0, 0, true, vec![0, 0, 0, 1, 0x65], LP4);
    assert!(matches!(
        muxer.write(StreamIndex(0), &packet, &mut out),
        Err(MuxError::InvalidState(_))
    ));
    muxer.begin(&mut out).unwrap();
    assert!(matches!(
        muxer.write(StreamIndex(2), &packet, &mut out),
        Err(MuxError::UnknownStream(2))
    ));
    assert!(matches!(
        muxer.write(StreamIndex(1), &packet, &mut out),
        Err(MuxError::InvalidPacket(_))
    ));
    let truncated = video(0, 0, true, vec![0, 0, 0, 9, 0x65], LP4);
    assert!(matches!(
        muxer.write(StreamIndex(0), &truncated, &mut out),
        Err(MuxError::InvalidPacket(_))
    ));
    let changed_sps = video(0, 0, true, vec![0, 0, 0, 2, 0x67, 1, 0, 0, 0, 1, 0x65], LP4);
    assert!(matches!(
        muxer.write(StreamIndex(0), &changed_sps, &mut out),
        Err(MuxError::InvalidPacket(_))
    ));
    let late_pts = video(20_000, 0, true, vec![0, 0, 0, 1, 0x65], LP4);
    assert!(matches!(
        muxer.write(StreamIndex(0), &late_pts, &mut out),
        Err(MuxError::InvalidPacket(_))
    ));
    muxer.write(StreamIndex(0), &packet, &mut out).unwrap();
    let earlier = EncodedPacket::new(
        CodecId::H264,
        LP4,
        at(0) - std::time::Duration::from_millis(1),
        at(0) - std::time::Duration::from_millis(1),
        false,
        Bytes::from_static(&[0, 0, 0, 1, 0x41]),
    )
    .unwrap();
    let err = muxer.write(StreamIndex(0), &earlier, &mut out).unwrap_err();
    assert!(matches!(err, MuxError::NonMonotonic { stream: 0 }) && err.is_recoverable());
    muxer.finish(&mut out).unwrap();
    assert!(matches!(
        muxer.write(StreamIndex(0), &packet, &mut out),
        Err(MuxError::InvalidState(_))
    ));
    assert!(matches!(
        muxer.finish(&mut out),
        Err(MuxError::InvalidState(_))
    ));
}

/// Every block timestamp of every cluster, absolute (cluster + relative), in ms.
fn block_times(chunks: &[MuxChunk]) -> Vec<(u64, i64)> {
    chunks
        .iter()
        .filter(|c| matches!(c.kind, ChunkKind::Media { .. }))
        .flat_map(|c| {
            let (base, blocks) = cluster(&c.data);
            blocks
                .into_iter()
                .map(move |b| (b.track, base as i64 + i64::from(b.relative)))
        })
        .collect()
}

#[test]
fn a_lagging_stream_never_overflows_block_timestamps() {
    let config = MuxerConfig::new(MKV, vec![h264_stream(), aac_stream()]);
    let mut muxer = MatroskaMuxerFactory.create(&config).unwrap();
    let mut chunks = Vec::new();
    muxer.begin(&mut chunks).unwrap();
    // 40 s of video in one GOP, then audio far behind.
    for i in 0..1200u64 {
        let ms = i * 1000 / 30;
        let t = if i == 0 { 0x65 } else { 0x41 };
        let p = video(ms, ms, i == 0, vec![0, 0, 0, 2, t, 1], LP4);
        muxer.write(StreamIndex(0), &p, &mut chunks).unwrap();
    }
    // Kept however late it is, and every cluster's timestamps stay exact.
    for ms in [0, 39_500] {
        muxer
            .write(StreamIndex(1), &audio(ms), &mut chunks)
            .unwrap();
    }
    muxer.finish(&mut chunks).unwrap();
    chunks.retain(MuxChunk::is_sequential); // Clusters only, no patches.
    let times = block_times(&chunks);
    let video_times: Vec<i64> = times.iter().filter(|t| t.0 == 1).map(|t| t.1).collect();
    let expected: Vec<i64> = (0..1200i64).map(|i| 1000 + (i * 1000 / 30)).collect();
    assert_eq!(video_times, expected, "every video block at its own time");
    assert!(times.contains(&(2, 1000)));
    assert!(times.contains(&(2, 1000 + 39_500)));
}

/// An encoder that stalls longer than the interleaving bound (1 s) while the other
/// stream goes on must not end the recording: its packets are written with their times.
#[test]
fn a_stream_that_stalls_past_the_bound_goes_on_with_its_own_times() {
    let frame = |ms: u64, key: bool| {
        let t = if key { 0x65 } else { 0x41 };
        video(ms, ms, key, vec![0, 0, 0, 2, t, 1], LP4)
    };
    for video_stalls in [true, false] {
        let config = MuxerConfig::new(MKV, vec![h264_stream(), aac_stream()]);
        let mut muxer = MatroskaMuxerFactory.create(&config).unwrap();
        let mut chunks = Vec::new();
        muxer.begin(&mut chunks).unwrap();
        let mut expected = Vec::new();
        let mut write = |stream: u16, ms: u64| {
            let packet = if stream == 0 {
                frame(ms, ms == 0)
            } else {
                audio(ms)
            };
            muxer
                .write(StreamIndex(stream), &packet, &mut chunks)
                .unwrap();
            expected.push((u64::from(stream) + 1, 1000 + ms as i64));
        };
        let (stalled, other) = if video_stalls { (0, 1) } else { (1, 0) };
        for ms in (0..2000).step_by(20) {
            write(0, ms);
            write(1, ms);
        }
        // 5 s of one stream alone, then the stalled one catches up and both go on.
        for ms in (2000..7000).step_by(20) {
            write(other, ms);
        }
        for ms in (2000..7000).step_by(20) {
            write(stalled, ms);
        }
        for ms in (7000..9000).step_by(20) {
            write(0, ms);
            write(1, ms);
        }
        muxer.finish(&mut chunks).unwrap();
        chunks.retain(MuxChunk::is_sequential); // Clusters only, no patches.
        let mut times = block_times(&chunks);
        times.sort_unstable();
        expected.sort_unstable();
        assert_eq!(times, expected, "video stalls: {video_stalls}");
    }
}

#[test]
fn long_fragment_durations_are_capped_for_16_bit_block_times() {
    let mut config = MuxerConfig::new(MKV, vec![h264_stream()]);
    config.fragment_duration = Some(std::time::Duration::from_secs(60));
    let mut muxer = MatroskaMuxerFactory.create(&config).unwrap();
    let mut chunks = Vec::new();
    muxer.begin(&mut chunks).unwrap();
    // One 50 s GOP with B-frame style pts (+10 s is the composition bound).
    for i in 0..1500u64 {
        let ms = i * 1000 / 30;
        let t = if i == 0 { 0x65 } else { 0x41 };
        let p = video(ms + 10_000, ms, i == 0, vec![0, 0, 0, 2, t, 1], LP4);
        muxer.write(StreamIndex(0), &p, &mut chunks).unwrap();
    }
    muxer.finish(&mut chunks).unwrap();
    chunks.retain(MuxChunk::is_sequential); // Clusters only, no patches.
    assert!(chunks.len() > 3, "a header and clusters of at most 20 s");
    // Time 0 is the capped lead (20 s) before the first dts, and pts are exact.
    let times: Vec<i64> = block_times(&chunks).iter().map(|t| t.1).collect();
    let expected: Vec<i64> = (0..1500i64)
        .map(|i| 20_000 + 10_000 + i * 1000 / 30)
        .collect();
    assert_eq!(times, expected);
}

#[test]
fn clusters_end_at_the_block_limit() {
    let config = MuxerConfig::new(MKV, vec![aac_stream()]);
    let mut muxer = MatroskaMuxerFactory.create(&config).unwrap();
    let mut chunks = Vec::new();
    muxer.begin(&mut chunks).unwrap();
    // Equal timestamps never end a cluster by time.
    for _ in 0..(1 << 16) + 10 {
        muxer.write(StreamIndex(0), &audio(0), &mut chunks).unwrap();
    }
    muxer.finish(&mut chunks).unwrap();
    chunks.retain(MuxChunk::is_sequential); // Clusters only, no patches.
    let counts: Vec<usize> = chunks[1..]
        .iter()
        .map(|c| cluster(&c.data).1.len())
        .collect();
    assert_eq!(counts, [1 << 16, 10]);
}

#[test]
fn length_prefixed_packets_without_slices_are_refused() {
    let config = MuxerConfig::new(MKV, vec![h264_stream()]);
    let mut muxer = MatroskaMuxerFactory.create(&config).unwrap();
    let mut out = Vec::new();
    muxer.begin(&mut out).unwrap();
    let aud_only = video(0, 0, true, vec![0, 0, 0, 2, 0x09, 0xf0], LP4);
    assert!(matches!(
        muxer.write(StreamIndex(0), &aud_only, &mut out),
        Err(MuxError::InvalidPacket(_))
    ));
}

/// Applies the patch chunks to the sequential bytes, as a seekable file would.
fn file_bytes(chunks: &[MuxChunk]) -> Vec<u8> {
    let mut bytes: Vec<u8> = chunks
        .iter()
        .filter(|c| c.is_sequential())
        .flat_map(|c| c.data.iter().copied())
        .collect();
    for c in chunks {
        if let ChunkKind::Patch { offset } = c.kind {
            let at = offset as usize;
            bytes[at..at + c.data.len()].copy_from_slice(&c.data);
        }
    }
    bytes
}

#[test]
fn finish_patches_the_duration_and_segment_size() {
    let config = MuxerConfig::new(MKV, vec![h264_stream(), aac_stream()]);
    let mut muxer = MatroskaMuxerFactory.create(&config).unwrap();
    let mut chunks = Vec::new();
    muxer.begin(&mut chunks).unwrap();
    // Unpatched (live) header: a Void reserves the Duration's 11 bytes.
    let live = parse(&chunks[0].data);
    let info = live[1].child(0x1549_a966);
    assert_eq!(info.child(0xec).data.len(), 9);
    assert!(info.all(0x4489).next().is_none());

    for (i, ms) in [0, 33, 66, 100].into_iter().enumerate() {
        let data = if i == 0 {
            vec![0, 0, 0, 2, 0x65, 9]
        } else {
            vec![0, 0, 0, 2, 0x41, 8]
        };
        let packet = video(ms, ms, i == 0, data, LP4);
        muxer.write(StreamIndex(0), &packet, &mut chunks).unwrap();
        muxer
            .write(StreamIndex(1), &audio(ms), &mut chunks)
            .unwrap();
    }
    muxer.finish(&mut chunks).unwrap();
    let patches: Vec<&MuxChunk> = chunks.iter().filter(|c| !c.is_sequential()).collect();
    assert_eq!(patches.len(), 2, "duration and segment size");
    assert!(
        chunks.last().is_some_and(|c| !c.is_sequential()),
        "patches come last"
    );

    let bytes = file_bytes(&chunks);
    let top = parse(&bytes);
    let segment = &top[1];
    assert_eq!(top.len(), 2, "the known Segment size covers every cluster");
    let size_at = bytes.len() - segment.data.len() - 8;
    assert_eq!(bytes[size_at], 0x01, "8-byte size");
    assert_eq!(segment.all(CLUSTER).count(), 1);
    let info = segment.child(0x1549_a966);
    assert!(
        info.all(0xec).next().is_none(),
        "the Void became the Duration"
    );
    let duration = f64::from_bits(info.child(0x4489).uint());
    // Time 0 is 1 s before the first dts; the last video frame (pts 100 ms) lasts one
    // frame at 30 fps, longer than the last AAC frame (1024 samples at 48 kHz).
    let expected = 1000.0 + 100.0 + 1000.0 / 30.0;
    assert!((duration - expected).abs() < 0.001, "{duration} ms");
}

/// Main-profile sequence header OBU (8-bit 4:2:0, 320x240), from `rbs-media-format`.
const AV1_SEQUENCE: &[u8] = &[
    0x0a, 0x0d, 0x00, 0x00, 0x00, 0x04, 0x3c, 0xff, 0xbc, 0x00, 0x02, 0x02, 0x02, 0x02, 0x00,
];

#[test]
fn av1_is_v_av1_with_the_sample_copied() {
    use rbs_core::media::{
        ColorSpace, PixelFormat, Size, StreamDescriptor, StreamParams, VideoFormat,
    };
    use rbs_core::timing::FrameRate;

    let video = StreamDescriptor::new(
        CodecId::Av1,
        BitstreamFormat::Obu,
        Bytes::from_static(AV1_SEQUENCE),
        StreamParams::video(
            VideoFormat::new(
                Size::new(320, 240),
                PixelFormat::Nv12,
                ColorSpace::BT709_LIMITED,
            ),
            FrameRate::FPS_30,
        ),
    );
    let mut muxer = MatroskaMuxerFactory
        .create(&MuxerConfig::new(MKV, vec![video]))
        .unwrap();
    let mut chunks = Vec::new();
    muxer.begin(&mut chunks).unwrap();
    let header = chunks[0].data.as_ref();
    assert!(header.windows(5).any(|w| w == b"V_AV1"));
    assert!(header.windows(2).any(|w| w == [0x81, 0x00]));

    const SAMPLE: [u8; 4] = [0x32, 0x02, 0xaa, 0xbb];
    let packet = EncodedPacket::new(
        CodecId::Av1,
        BitstreamFormat::Obu,
        Timestamp::from_nanos(1_000_000_000),
        Timestamp::from_nanos(1_000_000_000),
        true,
        Bytes::from_static(&SAMPLE),
    )
    .unwrap();
    muxer.write(StreamIndex(0), &packet, &mut chunks).unwrap();
    muxer.finish(&mut chunks).unwrap();
    let media = chunks
        .iter()
        .find(|c| matches!(c.kind, ChunkKind::Media { .. }))
        .unwrap();
    assert!(media.data.windows(4).any(|w| w == SAMPLE));
}

#[test]
fn an_empty_recording_gets_no_patches() {
    let config = MuxerConfig::new(MKV, vec![aac_stream()]);
    let mut muxer = MatroskaMuxerFactory.create(&config).unwrap();
    let mut chunks = Vec::new();
    muxer.begin(&mut chunks).unwrap();
    muxer.finish(&mut chunks).unwrap();
    assert_eq!(chunks.len(), 1);
}

/// A finished file: a keyframe at 0 ms and frames to 100 ms, with audio.
fn finished_file() -> Vec<u8> {
    let config = MuxerConfig::new(MKV, vec![h264_stream(), aac_stream()]);
    let mut muxer = MatroskaMuxerFactory.create(&config).unwrap();
    let mut chunks = Vec::new();
    muxer.begin(&mut chunks).unwrap();
    for (i, ms) in [0, 33, 66, 100].into_iter().enumerate() {
        let data = if i == 0 {
            vec![0, 0, 0, 2, 0x65, 9]
        } else {
            vec![0, 0, 0, 2, 0x41, 8]
        };
        let packet = video(ms, ms, i == 0, data, LP4);
        muxer.write(StreamIndex(0), &packet, &mut chunks).unwrap();
        muxer
            .write(StreamIndex(1), &audio(ms), &mut chunks)
            .unwrap();
    }
    muxer.finish(&mut chunks).unwrap();
    file_bytes(&chunks)
}

#[test]
fn the_segment_starts_with_room_for_a_seek_head() {
    let bytes = finished_file();
    let segment = &parse(&bytes)[1];
    assert_eq!(segment.children[0].id, 0xec, "a Void first");
    assert_eq!(segment.children[0].data.len(), 126, "128 bytes in all");
    assert_eq!(segment.children[1].id, 0x1549_a966, "then Info");
}

#[test]
fn chapters_are_appended_and_found_through_the_seek_head() {
    let mut file = MemoryFile::new(finished_file());
    let chapters = [
        Chapter {
            start_ns: 0,
            title: "Start",
        },
        Chapter {
            start_ns: 66_000_000,
            title: "Marker 2",
        },
    ];
    append_chapters(&mut file, &chapters).unwrap();
    let bytes = file.into_inner();
    let top = parse(&bytes);
    assert_eq!(top.len(), 2, "the Segment size covers the chapters");
    let segment = &top[1];
    let size_at = bytes.len() - segment.data.len() - 8;
    let data_start = size_at + 8;

    let head = &segment.children[0];
    assert_eq!(head.id, SEEK_HEAD);
    assert_eq!(segment.children[1].id, 0xec, "a Void fills the rest");
    assert_eq!(segment.children[2].id, 0x1549_a966);
    // Info, Tracks and Chapters, each where the SeekHead says.
    let seeks: Vec<&Element> = head.all(0x4dbb).collect();
    assert_eq!(seeks.len(), 3);
    for (seek, want) in seeks.iter().zip([0x1549_a966u64, 0x1654_ae6b, CHAPTERS]) {
        let named = seek
            .child(0x53ab)
            .data
            .iter()
            .fold(0u64, |v, b| (v << 8) | u64::from(*b));
        assert_eq!(named, want);
        let position = seek.child(0x53ac).uint() as usize;
        let (_, id) = vint(&bytes, data_start + position, true);
        assert_eq!(id, want, "{want:#x} at {position}");
    }

    let edition = segment.child(CHAPTERS).child(0x45b9);
    assert_eq!(edition.child(0x45bc).uint(), 1, "edition uid");
    assert_eq!(edition.child(0x45db).uint(), 1, "default edition");
    let atoms: Vec<&Element> = edition.all(0xb6).collect();
    assert_eq!(atoms.len(), 2);
    // The file's first sample is 1 s after time 0 (the interleaving bound); chapters
    // count from it.
    assert_eq!(atoms[0].child(0x91).uint(), 1_000_000_000);
    assert_eq!(atoms[1].child(0x91).uint(), 1_066_000_000);
    assert_eq!(atoms[0].child(0x73c4).uint(), 1);
    assert_eq!(atoms[1].child(0x73c4).uint(), 2);
    let display = atoms[1].child(0x80);
    assert_eq!(display.child(0x85).data, b"Marker 2");
    assert_eq!(display.child(0x437c).data, b"und");
}

#[test]
fn chapters_are_refused_on_files_that_are_not_ready() {
    // No chapters: nothing is written.
    let original = finished_file();
    let mut file = MemoryFile::new(original.clone());
    append_chapters(&mut file, &[]).unwrap();
    assert_eq!(file.into_inner(), original);

    let chapters = [Chapter {
        start_ns: 0,
        title: "Start",
    }];
    // Added once already: the Void is gone.
    let mut file = MemoryFile::new(original.clone());
    append_chapters(&mut file, &chapters).unwrap();
    let once = file.into_inner();
    let mut file = MemoryFile::new(once.clone());
    let again = append_chapters(&mut file, &chapters);
    assert!(matches!(again, Err(ChapterError::NoRoom)), "{again:?}");
    assert_eq!(file.into_inner(), once);

    // Not finished (a live file without the patches).
    let config = MuxerConfig::new(MKV, vec![h264_stream()]);
    let mut muxer = MatroskaMuxerFactory.create(&config).unwrap();
    let mut chunks = Vec::new();
    muxer.begin(&mut chunks).unwrap();
    let packet = video(0, 0, true, vec![0, 0, 0, 2, 0x65, 9], LP4);
    muxer.write(StreamIndex(0), &packet, &mut chunks).unwrap();
    muxer.finish(&mut chunks).unwrap();
    let live: Vec<u8> = chunks
        .iter()
        .filter(|c| c.is_sequential())
        .flat_map(|c| c.data.iter().copied())
        .collect();
    let mut file = MemoryFile::new(live.clone());
    let result = append_chapters(&mut file, &chapters);
    assert!(
        matches!(result, Err(ChapterError::Unfinished)),
        "{result:?}"
    );
    assert_eq!(file.into_inner(), live);

    // Bytes after the Segment.
    let mut longer = original.clone();
    longer.push(0);
    let mut file = MemoryFile::new(longer);
    let result = append_chapters(&mut file, &chapters);
    assert!(
        matches!(result, Err(ChapterError::Unfinished)),
        "{result:?}"
    );

    // Not Matroska.
    let mut file = MemoryFile::new(vec![0u8; 64]);
    let result = append_chapters(&mut file, &chapters);
    assert!(
        matches!(result, Err(ChapterError::NotMatroska)),
        "{result:?}"
    );
}

#[test]
fn chapters_count_from_the_earliest_cluster_even_a_late_one() {
    let config = MuxerConfig::new(MKV, vec![h264_stream(), aac_stream()]);
    let mut muxer = MatroskaMuxerFactory.create(&config).unwrap();
    let mut chunks = Vec::new();
    muxer.begin(&mut chunks).unwrap();
    // The first Cluster holds only video from 100 ms; audio from 50 ms arrives after
    // the next keyframe, so the second Cluster starts earlier than the first.
    for (ms, key) in [(100, true), (133, false), (600, true)] {
        let data = vec![0, 0, 0, 2, if key { 0x65 } else { 0x41 }, 9];
        let p = video(ms, ms, key, data, LP4);
        muxer.write(StreamIndex(0), &p, &mut chunks).unwrap();
    }
    muxer
        .write(StreamIndex(1), &audio(50), &mut chunks)
        .unwrap();
    muxer.finish(&mut chunks).unwrap();
    let times: Vec<u64> = chunks
        .iter()
        .filter(|c| matches!(c.kind, ChunkKind::Media { .. }))
        .map(|c| cluster(&c.data).0)
        .collect();
    // Origin: the first dts (100 ms) minus 1 s.
    assert_eq!(times, [1000, 950], "the later Cluster starts earlier");

    let mut file = MemoryFile::new(file_bytes(&chunks));
    let chapters = [Chapter {
        start_ns: 0,
        title: "Start",
    }];
    append_chapters(&mut file, &chapters).unwrap();
    let bytes = file.into_inner();
    let segment = &parse(&bytes)[1];
    let atom = segment.child(CHAPTERS).child(0x45b9).child(0xb6);
    assert_eq!(atom.child(0x91).uint(), 950_000_000);
}

/// F-02: an encode shared with another output starts or stops mid-fragment, so one
/// track holds samples this muxer converted alone and samples it took from the packet
/// share. Every output still writes the same bytes as a muxer that never shares, and
/// the later output reuses the first one's buffer instead of copying it.
#[test]
fn shared_and_own_conversions_mixed_in_one_fragment_keep_their_order() {
    let mut stream = h264_stream();
    stream.bitstream = BitstreamFormat::AnnexB;
    let config = MuxerConfig::new(ContainerId::Matroska, vec![stream]);
    let idr = vec![
        0, 0, 1, 0x09, 0xf0, 0, 0, 0, 1, 0x67, 0x64, 0x00, 0x1f, 0xac, 0xd9, 0x40, 0x50, 0x05, 0,
        0, 1, 0x68, 0xeb, 0xe3, 0xcb, 0, 0, 0, 1, 0x06, 5, 0, 0, 1, 0x65, 1, 2,
    ];
    let packets: Vec<EncodedPacket> = (0..8u64)
        .map(|i| {
            let data = if i % 4 == 0 {
                idr.clone()
            } else {
                vec![
                    0, 0, 0, 1, 0x09, 0xf0, 0, 0, 1, 0x41, i as u8, 7, 0, 0, 1, 0x41, 9,
                ]
            };
            video(i * 33, i * 33, i % 4 == 0, data, BitstreamFormat::AnnexB)
        })
        .collect();
    let run = |share: &dyn Fn(u64) -> bool| {
        let mut alone = MatroskaMuxerFactory.create(&config).unwrap();
        let mut first = MatroskaMuxerFactory.create(&config).unwrap();
        let mut second = MatroskaMuxerFactory.create(&config).unwrap();
        let (mut a, mut b, mut c) = (Vec::new(), Vec::new(), Vec::new());
        alone.begin(&mut a).unwrap();
        first.begin(&mut b).unwrap();
        second.begin(&mut c).unwrap();
        for (i, packet) in packets.iter().enumerate() {
            alone.write(StreamIndex(0), packet, &mut a).unwrap();
            let mut shared = packet.clone();
            if share(i as u64) {
                shared.attach_packet_share();
            }
            first.write(StreamIndex(0), &shared, &mut b).unwrap();
            let stored = shared.packet_share().and_then(|s| {
                // The key is private to the muxer; any filled slot is the one it wrote.
                s.get(&rbs_media_format::nal::parameter_set_key(&sets()))
            });
            assert_eq!(stored.is_some(), share(i as u64));
            second.write(StreamIndex(0), &shared, &mut c).unwrap();
        }
        alone.finish(&mut a).unwrap();
        first.finish(&mut b).unwrap();
        second.finish(&mut c).unwrap();
        let bytes =
            |chunks: &[MuxChunk]| chunks.iter().map(|c| c.data.to_vec()).collect::<Vec<_>>();
        assert_eq!(bytes(&b), bytes(&a));
        assert_eq!(bytes(&c), bytes(&a));
    };
    run(&|i| i % 2 == 1);
    run(&|i| (2..6).contains(&i));
    run(&|_| true);
}

/// The SPS and PPS of `SYNTHETIC_AVCC`, in the order the muxers keep them.
fn sets() -> Vec<Vec<u8>> {
    let config = rbs_media_format::avc::AvcConfig::parse(SYNTHETIC_AVCC).unwrap();
    config
        .sps
        .iter()
        .chain(&config.pps)
        .map(|s| s.to_vec())
        .collect()
}

// HEVC as NVENC and AMF give it on Windows: Annex B packets, the VPS, SPS and PPS in
// band on every IDR and, as Annex B, in the extradata. The units are a 64x64 libx265
// Main stream (`info=0`, one temporal layer, temporal id nesting, Main tier, profile
// idc 1 compatible with Main and Main 10, progressive and frame-only constraint
// flags, level 30, 4:2:0, 8-bit); `X265_HVCC` is the hvcC FFmpeg wrote for it.
const X265_VPS: &[u8] = &[
    0x40, 0x01, 0x0c, 0x01, 0xff, 0xff, 0x01, 0x60, 0x00, 0x00, 0x03, 0x00, 0x90, 0x00, 0x00, 0x03,
    0x00, 0x00, 0x03, 0x00, 0x1e, 0x92, 0x80, 0x90,
];
const X265_SPS: &[u8] = &[
    0x42, 0x01, 0x01, 0x01, 0x60, 0x00, 0x00, 0x03, 0x00, 0x90, 0x00, 0x00, 0x03, 0x00, 0x00, 0x03,
    0x00, 0x1e, 0xa0, 0x20, 0x81, 0x05, 0x96, 0x4a, 0x92, 0x4c, 0xaf, 0x01, 0x68, 0x08, 0x00, 0x00,
    0x03, 0x00, 0x08, 0x00, 0x00, 0x03, 0x00, 0xf0, 0x40,
];
const X265_PPS: &[u8] = &[0x44, 0x01, 0xc1, 0x72, 0xb4, 0x22, 0x40];
/// IDR_N_LP slice (type 20).
const X265_IDR: &[u8] = &[
    0x28, 0x01, 0xaf, 0x08, 0x60, 0xf9, 0x2a, 0x5c, 0xf3, 0x65, 0x62, 0xe8,
];
/// TRAIL_R slice (type 1) of the next picture.
const X265_TRAIL: &[u8] = &[
    0x02, 0x01, 0xd0, 0x09, 0x7e, 0x10, 0xc6, 0x10, 0xc0, 0xfb, 0x8c,
];
/// Access unit delimiter (type 35) and a prefix SEI (type 39).
const HEVC_AUD: &[u8] = &[0x46, 0x01, 0x10];
const HEVC_SEI: &[u8] = &[0x4e, 0x01, 0x05, 0x02, 0xaa, 0xbb, 0x80];
const X265_HVCC: &[u8] = &[
    0x01, 0x01, 0x60, 0x00, 0x00, 0x00, 0x90, 0x00, 0x00, 0x00, 0x00, 0x00, 0x1e, 0xf0, 0x00, 0xfc,
    0xfd, 0xf8, 0xf8, 0x00, 0x00, 0x0f, 0x03, 0xa0, 0x00, 0x01, 0x00, 0x18, 0x40, 0x01, 0x0c, 0x01,
    0xff, 0xff, 0x01, 0x60, 0x00, 0x00, 0x03, 0x00, 0x90, 0x00, 0x00, 0x03, 0x00, 0x00, 0x03, 0x00,
    0x1e, 0x92, 0x80, 0x90, 0xa1, 0x00, 0x01, 0x00, 0x29, 0x42, 0x01, 0x01, 0x01, 0x60, 0x00, 0x00,
    0x03, 0x00, 0x90, 0x00, 0x00, 0x03, 0x00, 0x00, 0x03, 0x00, 0x1e, 0xa0, 0x20, 0x81, 0x05, 0x96,
    0x4a, 0x92, 0x4c, 0xaf, 0x01, 0x68, 0x08, 0x00, 0x00, 0x03, 0x00, 0x08, 0x00, 0x00, 0x03, 0x00,
    0xf0, 0x40, 0xa2, 0x00, 0x01, 0x00, 0x07, 0x44, 0x01, 0xc1, 0x72, 0xb4, 0x22, 0x40,
];

/// `units` with 4-byte start codes.
fn annexb(units: &[&[u8]]) -> Vec<u8> {
    let mut out = Vec::new();
    for unit in units {
        out.extend_from_slice(&[0, 0, 0, 1]);
        out.extend_from_slice(unit);
    }
    out
}

fn hevc_annexb_stream(extradata: Vec<u8>) -> rbs_core::media::StreamDescriptor {
    use rbs_core::media::VideoFormat;
    use rbs_core::media::{ColorSpace, PixelFormat, Size, StreamDescriptor, StreamParams};
    use rbs_core::timing::FrameRate;

    StreamDescriptor::new(
        CodecId::Hevc,
        BitstreamFormat::AnnexB,
        Bytes::from(extradata),
        StreamParams::video(
            VideoFormat::new(
                Size::new(64, 64),
                PixelFormat::Nv12,
                ColorSpace::BT709_LIMITED,
            ),
            FrameRate::FPS_30,
        ),
    )
}

fn hevc_packet(ms: u64, keyframe: bool, data: Vec<u8>) -> EncodedPacket {
    let format = BitstreamFormat::AnnexB;
    EncodedPacket::new(
        CodecId::Hevc,
        format,
        at(ms),
        at(ms),
        keyframe,
        Bytes::from(data),
    )
    .unwrap()
}

/// (NAL type, unit) of each unit of a sample with 4-byte lengths.
fn hevc_units(mut sample: &[u8]) -> Vec<(u8, &[u8])> {
    let mut units = Vec::new();
    while !sample.is_empty() {
        let len = u32::from_be_bytes(sample[..4].try_into().unwrap()) as usize;
        let unit = &sample[4..4 + len];
        units.push(((unit[0] >> 1) & 0x3f, unit));
        sample = &sample[4 + len..];
    }
    units
}

/// The fixed fields of the hvcC built for the x265 stream, one by one.
fn check_x265_hvcc(hvcc: &[u8]) {
    assert_eq!(hvcc[0], 1, "configurationVersion");
    assert_eq!(
        hvcc[1], 0x01,
        "profile space 0, Main tier, profile idc 1 (Main)"
    );
    assert_eq!(
        hvcc[2..6],
        [0x60, 0, 0, 0],
        "compatible with Main and Main 10"
    );
    assert_eq!(
        hvcc[6..12],
        [0x90, 0, 0, 0, 0, 0],
        "progressive, frame only"
    );
    assert_eq!(hvcc[12], 30, "level_idc");
    assert_eq!(hvcc[13..15], [0xf0, 0x00], "min_spatial_segmentation_idc 0");
    assert_eq!(hvcc[15], 0xfc, "parallelismType 0");
    assert_eq!(hvcc[16], 0xfc | 1, "chroma_format_idc 1 (4:2:0)");
    assert_eq!(hvcc[17..19], [0xf8, 0xf8], "8-bit luma and chroma");
    assert_eq!(hvcc[19..21], [0, 0], "avgFrameRate 0");
    // constantFrameRate 0, numTemporalLayers 1, temporalIdNested 1, 4-byte lengths.
    assert_eq!(hvcc[21], (1 << 3) | (1 << 2) | 3);
    assert_eq!(hvcc[22], 3, "VPS, SPS and PPS arrays");
    let mut pos = 23;
    for (kind, set) in [(32u8, X265_VPS), (33, X265_SPS), (34, X265_PPS)] {
        assert_eq!(hvcc[pos], 0x80 | kind, "array_completeness 1, NAL type");
        assert_eq!(hvcc[pos + 1..pos + 3], [0, 1], "one set");
        let len = usize::from(u16::from_be_bytes([hvcc[pos + 3], hvcc[pos + 4]]));
        assert_eq!(&hvcc[pos + 5..pos + 5 + len], set);
        pos += 5 + len;
    }
    assert_eq!(pos, hvcc.len());
    assert_eq!(hvcc, X265_HVCC, "the record FFmpeg writes");
}

/// Annex B HEVC (NVENC, AMF) is `V_MPEGH/ISO/HEVC` with an hvcC built from its
/// parameter sets, whether the extradata holds them as Annex B or as a record; its
/// blocks are 4-byte lengths without the delimiter and the in-band sets; a keyframe
/// whose SPS differs from the record is refused.
#[test]
fn annexb_hevc_gets_an_hvcc_and_length_prefixed_blocks() {
    let extradata = [annexb(&[X265_VPS, X265_SPS, X265_PPS]), X265_HVCC.to_vec()];
    for extradata in extradata {
        let config = MuxerConfig::new(MKV, vec![hevc_annexb_stream(extradata)]);
        let mut muxer = MatroskaMuxerFactory.create(&config).unwrap();
        let mut chunks = Vec::new();
        muxer.begin(&mut chunks).unwrap();
        let header = parse(&chunks[0].data);
        let entry = header[1].child(0x1654_ae6b).child(0xae);
        assert_eq!(entry.child(0x86).data, b"V_MPEGH/ISO/HEVC");
        check_x265_hvcc(&entry.child(0x63a2).data);

        let idr = annexb(&[HEVC_AUD, X265_VPS, X265_SPS, X265_PPS, HEVC_SEI, X265_IDR]);
        let trail = annexb(&[HEVC_AUD, X265_TRAIL]);
        let mut changed_sps = X265_SPS.to_vec();
        *changed_sps.last_mut().unwrap() ^= 1;
        let changed = annexb(&[X265_VPS, &changed_sps[..], X265_PPS, X265_IDR]);
        muxer
            .write(StreamIndex(0), &hevc_packet(0, true, idr), &mut chunks)
            .unwrap();
        muxer
            .write(StreamIndex(0), &hevc_packet(33, false, trail), &mut chunks)
            .unwrap();
        assert!(matches!(
            muxer.write(StreamIndex(0), &hevc_packet(66, true, changed), &mut chunks),
            Err(MuxError::InvalidPacket(_))
        ));
        muxer.finish(&mut chunks).unwrap();
        chunks.retain(MuxChunk::is_sequential); // Clusters only, no patches.
        let blocks: Vec<SimpleBlock> = chunks[1..]
            .iter()
            .flat_map(|c| cluster(&c.data).1)
            .collect();
        assert_eq!(blocks.len(), 2);
        assert!(blocks[0].keyframe && !blocks[1].keyframe);
        assert_eq!(
            hevc_units(&blocks[0].data),
            [(39, HEVC_SEI), (20, X265_IDR)],
            "delimiter and parameter sets left out"
        );
        assert_eq!(hevc_units(&blocks[1].data), [(1, X265_TRAIL)]);
    }
}
