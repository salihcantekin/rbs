# Spec: MPEG-TS demuxer

- Status: Draft
- Owner crate(s): `rbs-mpegts`
- Related ADRs: [ADR-0275](../adr/0275-srt-input-source.md) (decisions 3, 6, 7 and 8)

## Purpose

`rbs-mpegts` reads an MPEG-TS byte stream that arrives from an untrusted network peer (the SRT input source) and turns it into access units with their stamps. It is a pure parser: it yields plain integers, slices and owned byte buffers, and the SRT worker in `rbs-sources` turns those into `EncodedPacket` and `Timestamp`.

## Scope

In scope:

- 188-byte transport packets, fed in chunks of any size and alignment, with sync byte resync.
- PAT and PMT of the first program (the first PAT entry whose program number is not 0), with CRC-32 checks.
- PES reassembly for one H.264 stream (stream type `0x1b`) and one AAC ADTS stream (stream type `0x0f`): the first of each in the PMT.
- PTS and DTS on the 90 kHz clock, unwrapped across the 2^33 wrap.
- PCR on the 27 MHz clock, with the adaptation field's discontinuity indicator.
- Continuity counters, duplicate packets, the transport error indicator.
- ADTS framing: one access unit per ADTS frame, several per PES, frames split across PES packets.

Out of scope (ADR-0275 decision 1): more than one program, other stream types (they are dropped and named), HEVC, MPEG audio, AC-3, Opus, LATM, captions, SCTE-35, KLV, descriptors, 192-byte (M2TS) or 204-byte packets, H.264 bitstream validation beyond finding the first slice's NAL type (the worker validates the SPS with `rbs_codec::h264`).

Class: Helper, with no dependencies at all (not even `rbs-core`), so `check-layers` lets any engine crate use it (ADR-0275 decision 3).

## Contract

```rust
pub const PACKET_SIZE: usize = 188;
pub const MAX_ACCESS_UNIT: usize = 8 * 1024 * 1024;
pub const STREAM_TYPE_H264: u8 = 0x1b;
pub const STREAM_TYPE_AAC_ADTS: u8 = 0x0f;

pub struct Demuxer { /* private */ }

impl Demuxer {
    pub fn new() -> Self;
    /// Parses `data`; events are queued for `poll`.
    pub fn feed(&mut self, data: &[u8]);
    /// The oldest queued event.
    pub fn poll(&mut self) -> Option<Event>;
    /// Completes a pending PES at the end of the input (a file, a test, before reset).
    pub fn flush(&mut self);
    /// Forgets all stream state (program, PES, unwrap reference, carried bytes).
    /// Keeps the counters and the buffer pool.
    pub fn reset(&mut self);
    /// Gives an access unit's buffer back for reuse.
    pub fn recycle(&mut self, buffer: Vec<u8>);
    pub fn counters(&self) -> Counters;
    /// Total bytes fed so far, the base of every `offset` below.
    pub fn bytes_fed(&self) -> u64;
}

pub enum Event {
    Program(Program),
    AccessUnit(AccessUnit),
    Pcr { value: i64, discontinuity: bool, offset: u64 },
    Discontinuity { pid: u16, kind: DiscontinuityKind },
}

pub enum DiscontinuityKind {
    /// The adaptation field's discontinuity indicator on a selected PID: the time base
    /// may jump.
    Indicator,
    /// A continuity counter gap on a selected elementary stream: packets were lost.
    Continuity,
}

pub struct Program {
    pub program_number: u16,
    pub pmt_pid: u16,
    pub pcr_pid: u16,
    pub video: Option<StreamInfo>,
    pub audio: Option<StreamInfo>,
    /// Every other elementary stream of the program, in PMT order; dropped.
    pub dropped: Vec<StreamInfo>,
}

pub struct StreamInfo { pub pid: u16, pub stream_type: u8 }

/// A short English name of a stream type ("H.264", "HEVC", "AAC (ADTS)", "AAC (LATM)",
/// "MPEG audio", "AC-3", "E-AC-3", "private data", ...), or "unknown".
pub fn stream_type_name(stream_type: u8) -> &'static str;

pub struct AccessUnit {
    pub pid: u16,
    pub kind: StreamKind,          // H264 or AacAdts
    pub pts: Option<i64>,          // 90 kHz, unwrapped
    pub dts: Option<i64>,          // equals pts when the PES carries none
    pub data: Vec<u8>,             // H.264: Annex B; AAC: one whole ADTS frame
    pub keyframe: bool,            // H.264: the first slice is IDR (NAL type 5); AAC: true
    pub loss: bool,                // data was lost or damaged inside this unit
    pub adts: Option<AdtsHeader>,  // AAC only
    pub end_offset: u64,           // input offset just past the last packet of this unit
}

pub struct AdtsHeader {
    pub object_type: u8,           // profile + 1 (2 = AAC LC)
    pub sample_rate_index: u8,
    pub sample_rate: u32,
    pub channel_config: u8,        // 0 = described in the payload (PCE)
    pub frame_length: usize,       // header included
    pub header_len: usize,         // 7, or 9 with CRC
    pub raw_blocks: u8,            // number_of_raw_data_blocks_in_frame + 1
}
impl AdtsHeader {
    pub fn parse(bytes: &[u8]) -> Result<AdtsHeader, AdtsError>;
    pub fn samples(&self) -> u32;  // 1024 * raw_blocks
    pub fn audio_specific_config(&self) -> [u8; 2];
}
impl AccessUnit {
    /// AAC: the raw frame after the ADTS header; H.264: `data`.
    pub fn payload(&self) -> &[u8];
}
```

### Invariants

1. **No panic, bounded memory.** No input makes `feed`, `poll`, `flush` or `reset` panic. Memory held between calls is bounded: one carried partial packet (at most 187 bytes), one section buffer per PSI PID (at most 1024 bytes), one PES header buffer per selected stream (at most 264 bytes), one access unit per selected stream (at most `MAX_ACCESS_UNIT`), one ADTS carry (at most 8192 bytes: a partial frame, or while resyncing a whole frame and the first byte of its successor), the pool, and the event queue. Events are produced only from fed bytes, so the queue grows at most in proportion to one `feed` call's input (at most one event per 6 bytes plus 8 per call; an ADTS frame is at least 8 bytes and leaves as soon as it is whole); the caller polls the queue empty after each `feed`.
2. **Sync.** A packet starts with `0x47` and is confirmed by the `0x47` of the next packet 188 bytes later, whenever that byte has been fed (a packet at the very end of the input is taken unconfirmed). A missing or unconfirmed sync byte while synced counts one sync loss; the demuxer then scans for the next confirmed `0x47`, counting the skipped bytes. A packet carried over from the previous `feed` call that the next call does not confirm is dropped whole. Packets are never assumed aligned to `feed` chunks.
3. **Packet checks.** A packet with the transport error indicator set is dropped and counted; if it belongs to a selected stream, the unit being assembled is marked `loss`. A packet whose adaptation field length exceeds the packet, or with adaptation field control `00`, is dropped and counted as malformed.
4. **Continuity.** Continuity counters are checked on PAT, PMT and selected stream PIDs for packets that carry a payload. A packet repeating the previous counter is a duplicate: dropped and counted. Any other gap, without the discontinuity indicator, is counted; on a selected elementary stream it marks the unit being assembled `loss` and queues `Discontinuity { kind: Continuity }`. A section in progress on a PSI PID is dropped.
5. **Sections.** PAT and PMT sections are reassembled across packets (pointer field, several sections per packet, `0xff` stuffing). A section longer than 1021 bytes, with a failed CRC-32, a wrong table id, or `current_next_indicator` 0 is dropped and counted. A PMT whose CRC equals the last accepted one is skipped without parsing.
6. **Program.** The first PAT entry with a program number other than 0 selects the program. `Program` is queued when the first PMT is accepted and again whenever the selection changes (PMT PID, PCR PID, the selected video or audio PID, or the list of dropped streams). A change resets the PES state of both streams (pending units are dropped, not emitted) but keeps the unwrap reference. The selected video stream is the first with stream type `0x1b`, the audio stream the first with `0x0f`. Every other stream is listed in `dropped`, and its packets are counted and skipped.
7. **PES.** A PES starts at a packet with `payload_unit_start_indicator` on a selected PID; bytes before the first start are dropped. The header is checked: start code prefix `00 00 01`, an optional header (`'10'` marker bits), `PTS_DTS_flags` not `01`, `PES_header_data_length` large enough for the flagged stamps and within `PES_packet_length`. PTS and DTS marker bits are not checked: some muxers get them wrong, and a wrong bit does no harm. A failing header drops the PES and is counted. A bounded PES (`PES_packet_length` not 0) completes as soon as its payload is complete; bytes beyond it are dropped and counted. An unbounded PES (length 0, allowed for video) completes when the next PES of the same PID starts, or on `flush`. A bounded PES cut short by the next start is completed with `loss` and counted.
8. **Video access units.** One complete video PES is one access unit; `data` is the PES payload (Annex B). `keyframe` is true when the first slice NAL unit (type 1 or 5) found in it has type 5. A unit that would exceed `MAX_ACCESS_UNIT` is dropped and counted, and nothing is emitted until the next PES start.
9. **Stamps.** PTS and DTS are 33-bit values on the 90 kHz clock, unwrapped against one reference shared by every stream and the PCR of the program: each new value is placed at the value congruent modulo 2^33 that is nearest the previous unwrapped value. The first value seen is the reference and is unchanged, so values are `i64` and can be negative only when a stream steps back across 0 at its start. A PES with only a PTS gets `dts == pts`. A PES with neither gets `None` for both (video), or the extrapolated stamp (audio, item 11).
10. **PCR.** A PCR on the program's PCR PID queues `Pcr { value, discontinuity, offset }`: `value` is the unwrapped 33-bit base times 300 plus the extension, on the 27 MHz clock, in the same epoch as PTS (so `value / 300` and a PTS compare directly). An extension of 300 or more is malformed: the PCR is dropped and counted. `discontinuity` is the adaptation field's discontinuity indicator. `offset` is the input offset of the packet's first byte. A discontinuity indicator on a selected stream PID without a PCR queues `Discontinuity { kind: Indicator }`.
11. **ADTS.** Audio PES payload is split into ADTS frames as it arrives, one `AccessUnit` per frame as soon as the frame is whole, `data` holding the whole frame with its header. A frame may start in one PES and end in the next (the remainder is carried, at most 8191 bytes). A header is valid when it has the 12-bit sync word, layer 0, a sample rate index below 13 and a frame length greater than its header length (a header-only frame carries no data and is invalid). One audio PES holds at most 64 KiB of payload and gives at most 1024 frames: an unbounded audio PES that grows past 64 KiB, or the frames past the 1024th, are refused for the rest of that PES and counted in `oversize_units`. An invalid header, or garbage between frames, starts a resync: the next valid header whose successor is also valid (while the PES is incomplete the demuxer waits for the successor's bytes; once it is complete, a successor outside the buffer is not checked); skipped bytes count as ADTS errors and the next frame is marked `loss`. The first frame that starts in a PES with a PTS takes that PTS; each later frame's stamp is that PTS plus the samples before it (`1024 * raw_blocks` per frame) at the header's sample rate, computed from the PES stamp each time so rounding never accumulates. A frame with no stamp to extrapolate from has `pts == None`. `dts == pts`.
12. **Offsets.** `end_offset` and the PCR `offset` are positions in the concatenated input (`bytes_fed`), so the worker can find which fed chunk (and its TSBPD release time) completed a unit (ADR-0275 decision 8). For an unbounded video PES the unit completes when the next PES starts, but `end_offset` still marks the end of the unit's own last packet.
13. **No allocation on the steady path.** Parsing a packet does not allocate. Access unit buffers come from a pool: `recycle` returns a buffer (at most 16 are kept, each at most 1 MiB of capacity, so the pool holds at most 16 MiB); with buffers recycled, a stream of steady unit sizes allocates nothing. Without recycling, each unit allocates its own `Vec`, which is valid. `Program` allocates its `dropped` list only when the selection changes. The event queue reuses its storage.
14. **Determinism.** For a stream without sync damage, output depends only on the bytes fed, never on how they are split into `feed` calls. While resyncing, where a chunk ends can change which bytes are skipped (item 2).

### Counters

```rust
pub struct Counters {
    pub packets: u64,             // transport packets read
    pub sync_losses: u64,
    pub skipped_bytes: u64,       // bytes skipped while out of sync
    pub transport_errors: u64,    // transport error indicator set
    pub malformed_packets: u64,   // bad adaptation field or control, bad PCR
    pub continuity_errors: u64,
    pub duplicate_packets: u64,
    pub section_errors: u64,      // length, CRC, table id
    pub pes_errors: u64,          // bad header, length mismatch, cut short
    pub oversize_units: u64,      // access units over MAX_ACCESS_UNIT, audio PES over 64 KiB or 1024 frames
    pub adts_errors: u64,         // invalid headers and resyncs
    pub dropped_packets: u64,     // packets of streams that are not selected
    pub access_units: u64,        // units emitted, video and audio
}
```

Counters only rise and survive `reset`. The worker reads them on its cold path (status line and counts).

## Errors and failure behaviour

The demuxer never fails a call: damaged input is counted, skipped, and marked as `loss` on the access unit it damaged. `AdtsHeader::parse` returns `AdtsError` (`TooShort`, `NoSync`, `BadLayer`, `BadSampleRate`, `BadLength`). The source decides what to refuse: an unsupported video stream (for example HEVC, `0x24`) shows as `video: None` with the stream in `dropped`, and the source names it with `stream_type_name` in `srt_unsupported_content` (ADR-0275 decision 9).

## Performance requirements

The demuxer runs on the SRT worker thread (a hot path row of ADR-0275 decision 12). Per packet it does constant work plus one copy of the payload into the unit's buffer; the H.264 keyframe scan stops at the first slice. The measured cost per MiB is recorded with the hot-path review (ADR-0275 decision 12).

## Conformance tests

In `crates/rbs-mpegts` (unit and property tests, deterministic, no external crates):

- PAT and PMT across packets, several sections per packet, CRC failure, version change, `current_next` 0.
- Stream selection: first `0x1b` and `0x0f`; a second video stream, HEVC and AC-3 are dropped and named.
- PES: bounded and unbounded, header across packets, bad header, oversize unit, cut-short bounded PES.
- Stamps: PTS only, PTS and DTS, wrap at 2^33 forward and back, PCR with extension and discontinuity.
- Continuity: gap marks `loss` and queues `Discontinuity`, duplicate dropped, discontinuity indicator allows a jump.
- ADTS: several frames per PES, a frame split across PES packets, stamps at 44.1 and 48 kHz, CRC headers, resync after garbage, header-only frames refused, the 64 KiB and 1024-frame caps of one audio PES.
- Event bound: events per `feed` call stay within one per 6 bytes plus 8, for crafted endless audio PES of the smallest frames and for damaged streams fed in random chunks.
- Sync: chunks of every size from 1 to 400 give the same events; garbage between packets resyncs.
- Property: random seeds build streams with random packet loss, splits and bit flips; no panic, and every emitted unit is at most `MAX_ACCESS_UNIT`.

In `crates/rbs-mux-mpegts/tests/demux_roundtrip.rs`: H.264 and AAC muxed with `rbs-mux-mpegts` demux back to the same bytes, PTS, DTS and PCR.

Fixtures in `crates/rbs-mpegts/tests/fixtures/` (made with FFmpeg and x264, see the README there): x264 defaults (`bframes=3`, b-pyramid normal) with AAC, `bframes=3` without b-pyramid, and baseline without B-frames. Tests check access unit counts, monotonic DTS, PTS minus DTS, and keyframe flags.

## Implementation status

Built in `crates/rbs-mpegts` (ADR-0275 work package A2). Not yet used by the SRT worker.

## Open questions

- None.
