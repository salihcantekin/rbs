//! MPEG-TS demuxer (ADR-0275). Contract: `docs/specs/mpegts-demux.md`.
//!
//! Reads the first program of a transport stream from an untrusted peer: PAT, PMT,
//! PES, PCR, continuity counters and ADTS framing. It selects the first H.264 stream
//! (stream type `0x1b`) and the first AAC ADTS stream (`0x0f`), and yields access
//! units with their PTS and DTS on the 90 kHz clock, unwrapped across 2^33, and PCRs
//! on the 27 MHz clock in the same epoch.
//!
//! The crate has no dependencies. It never panics on any input, and memory it holds is
//! bounded (spec invariant 1). Parsing a packet never allocates; access unit buffers
//! come from a pool that [`Demuxer::recycle`] refills.
//!
//! ```
//! let mut demuxer = rbs_mpegts::Demuxer::new();
//! demuxer.feed(&[0x47; 10]); // any chunk size, aligned or not
//! while let Some(event) = demuxer.poll() {
//!     if let rbs_mpegts::Event::AccessUnit(unit) = event {
//!         // ... hand `unit.data` to a decoder, then:
//!         demuxer.recycle(unit.data);
//!     }
//! }
//! ```

#![forbid(unsafe_code)]

mod adts;
mod es;
mod psi;

#[cfg(test)]
mod test_stream;
#[cfg(test)]
mod tests;

use std::collections::VecDeque;

pub use adts::{AdtsError, AdtsHeader};
use es::{AdtsSplitter, Pes};
use psi::{SectionBuffer, SectionEvent};

/// Bytes of one transport packet.
pub const PACKET_SIZE: usize = 188;
/// The largest access unit the demuxer assembles (ADR-0275 decision 6).
pub const MAX_ACCESS_UNIT: usize = 8 * 1024 * 1024;
/// Stream type of H.264 video.
pub const STREAM_TYPE_H264: u8 = 0x1b;
/// Stream type of AAC audio in ADTS framing.
pub const STREAM_TYPE_AAC_ADTS: u8 = 0x0f;

const SYNC: u8 = 0x47;
const PAT_PID: u16 = 0x0000;
const NULL_PID: u16 = 0x1fff;
/// Buffers kept for reuse, and the largest capacity kept.
const POOL_BUFFERS: usize = 16;
const POOL_MAX_CAPACITY: usize = 1024 * 1024;
/// The 33-bit PTS, DTS and PCR base wrap.
const WRAP_33: i64 = 1 << 33;

/// What the demuxer found, in stream order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// The program was found or its selected streams changed. Pending access units of
    /// the old selection were dropped.
    Program(Program),
    /// A complete access unit of the selected video or audio stream.
    AccessUnit(AccessUnit),
    /// A program clock reference.
    Pcr {
        /// 27 MHz ticks, unwrapped, in the same epoch as PTS (`value / 300` compares
        /// with a PTS).
        value: i64,
        /// The adaptation field's discontinuity indicator was set.
        discontinuity: bool,
        /// Input offset of the packet's first byte (see [`Demuxer::bytes_fed`]).
        offset: u64,
    },
    /// The time base may jump, or packets of a selected stream were lost.
    Discontinuity {
        /// The PID it happened on.
        pid: u16,
        /// What happened.
        kind: DiscontinuityKind,
    },
}

/// Why a [`Event::Discontinuity`] was queued.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiscontinuityKind {
    /// The adaptation field's discontinuity indicator on a selected stream.
    Indicator,
    /// A continuity counter gap on a selected stream: packets were lost.
    Continuity,
}

/// The program the demuxer reads and the streams it selected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Program {
    /// `program_number` from the PAT.
    pub program_number: u16,
    /// PID of the program's PMT.
    pub pmt_pid: u16,
    /// PID that carries the PCR.
    pub pcr_pid: u16,
    /// The first H.264 stream.
    pub video: Option<StreamInfo>,
    /// The first AAC ADTS stream.
    pub audio: Option<StreamInfo>,
    /// Every other elementary stream, in PMT order; their packets are dropped.
    pub dropped: Vec<StreamInfo>,
}

/// One elementary stream of the PMT.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamInfo {
    /// Its PID.
    pub pid: u16,
    /// Its `stream_type`.
    pub stream_type: u8,
}

impl StreamInfo {
    /// A short English name of the stream type (see [`stream_type_name`]).
    pub fn name(&self) -> &'static str {
        stream_type_name(self.stream_type)
    }
}

/// A short English name of an MPEG-TS stream type, for reasons that name refused
/// content (ADR-0275 decision 9), or `"unknown"`.
pub fn stream_type_name(stream_type: u8) -> &'static str {
    match stream_type {
        0x01 => "MPEG-1 video",
        0x02 => "MPEG-2 video",
        0x03 => "MPEG-1 audio",
        0x04 => "MPEG-2 audio",
        0x06 => "private data",
        0x0f => "AAC (ADTS)",
        0x10 => "MPEG-4 video",
        0x11 => "AAC (LATM)",
        0x15 => "metadata",
        0x1b => "H.264",
        0x1c => "MPEG-4 audio",
        0x20 => "H.264 (MVC)",
        0x24 => "HEVC",
        0x33 => "VVC",
        0x81 => "AC-3",
        0x86 => "SCTE-35",
        0x87 => "E-AC-3",
        0xd1 => "Dirac",
        0xea => "VC-1",
        _ => "unknown",
    }
}

/// The codec of an access unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamKind {
    /// H.264 in Annex B.
    H264,
    /// AAC, one ADTS frame per unit.
    AacAdts,
}

/// One access unit: a video picture or an audio frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessUnit {
    /// PID of its stream.
    pub pid: u16,
    /// Its codec.
    pub kind: StreamKind,
    /// Presentation stamp, 90 kHz ticks, unwrapped.
    pub pts: Option<i64>,
    /// Decoding stamp, 90 kHz ticks, unwrapped; equals `pts` when the PES has none.
    pub dts: Option<i64>,
    /// H.264: the PES payload in Annex B. AAC: the whole ADTS frame, header included.
    /// Give it back with [`Demuxer::recycle`] to avoid an allocation per unit.
    pub data: Vec<u8>,
    /// H.264: the first slice is an IDR slice. AAC: always true.
    pub keyframe: bool,
    /// Data was lost or damaged inside this unit (a continuity gap, a transport error,
    /// a cut-short PES or an ADTS resync just before it).
    pub loss: bool,
    /// The ADTS header (AAC only).
    pub adts: Option<AdtsHeader>,
    /// Input offset just past the last packet that carried this unit's bytes.
    pub end_offset: u64,
}

impl AccessUnit {
    /// AAC: the raw frame after the ADTS header. H.264: all of `data`.
    pub fn payload(&self) -> &[u8] {
        let start = self.adts.map_or(0, |h| h.header_len);
        self.data.get(start..).unwrap_or_default()
    }
}

/// Counts of what the demuxer read, skipped and repaired. They only rise.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counters {
    /// Transport packets read.
    pub packets: u64,
    /// Times the sync byte was missing where a packet should start.
    pub sync_losses: u64,
    /// Bytes skipped while out of sync.
    pub skipped_bytes: u64,
    /// Packets with the transport error indicator set.
    pub transport_errors: u64,
    /// Packets with a bad adaptation field or control, and bad PCRs.
    pub malformed_packets: u64,
    /// Continuity counter gaps.
    pub continuity_errors: u64,
    /// Packets repeating the previous continuity counter.
    pub duplicate_packets: u64,
    /// PSI sections dropped for their length, CRC or table id.
    pub section_errors: u64,
    /// PES packets with a bad header, a length mismatch or cut short.
    pub pes_errors: u64,
    /// Access units dropped for exceeding [`MAX_ACCESS_UNIT`], and audio PES refused for
    /// exceeding 64 KiB or 1024 ADTS frames.
    pub oversize_units: u64,
    /// Invalid ADTS headers and resyncs.
    pub adts_errors: u64,
    /// Packets of elementary streams that are not selected.
    pub dropped_packets: u64,
    /// Access units emitted, video and audio.
    pub access_units: u64,
}

/// The program found in the PAT and its PMT state.
#[derive(Debug, Default)]
struct ProgramState {
    program_number: u16,
    pmt_pid: Option<u16>,
    pcr_pid: Option<u16>,
    last_pmt_crc: Option<u32>,
    dropped: Vec<StreamInfo>,
}

/// Where queued events and pooled buffers live; split from the stream state so a
/// stream can emit while it is borrowed.
#[derive(Debug, Default)]
pub(crate) struct Sink {
    pub(crate) events: VecDeque<Event>,
    pub(crate) pool: Vec<Vec<u8>>,
    pub(crate) counters: Counters,
    /// The last unwrapped 33-bit stamp of any kind.
    last_stamp: Option<i64>,
}

impl Sink {
    /// A cleared buffer from the pool, or a new empty one. With a `size`, the smallest
    /// pooled buffer that holds it (audio frames); without, the largest (video units,
    /// whose size is not known in advance). So large buffers stay with video and no
    /// keyframe has to grow a small one.
    pub(crate) fn buffer(&mut self, size: Option<usize>) -> Vec<u8> {
        let capacities = self.pool.iter().map(Vec::capacity).enumerate();
        let pick = match size {
            Some(size) => capacities
                .filter(|&(_, c)| c >= size)
                .min_by_key(|&(_, c)| c)
                .or_else(|| {
                    let capacities = self.pool.iter().map(Vec::capacity).enumerate();
                    capacities.max_by_key(|&(_, c)| c)
                }),
            None => capacities.max_by_key(|&(_, c)| c),
        };
        let mut buffer = pick.map_or_else(Vec::new, |(i, _)| self.pool.swap_remove(i));
        buffer.clear();
        buffer
    }

    pub(crate) fn recycle(&mut self, buffer: Vec<u8>) {
        if self.pool.len() < POOL_BUFFERS
            && buffer.capacity() > 0
            && buffer.capacity() <= POOL_MAX_CAPACITY
        {
            self.pool.push(buffer);
        }
    }

    /// Places a 33-bit value at the congruent value nearest the last one.
    pub(crate) fn unwrap_33(&mut self, raw: u64) -> i64 {
        let raw = (raw & ((1 << 33) - 1)) as i64;
        let value = match self.last_stamp {
            None => raw,
            Some(last) => {
                let delta = (raw - last).rem_euclid(WRAP_33);
                let delta = if delta >= WRAP_33 / 2 {
                    delta - WRAP_33
                } else {
                    delta
                };
                last.saturating_add(delta)
            }
        };
        self.last_stamp = Some(value);
        value
    }

    pub(crate) fn emit(&mut self, event: Event) {
        if matches!(event, Event::AccessUnit(_)) {
            self.counters.access_units += 1;
        }
        self.events.push_back(event);
    }
}

/// Result of a continuity counter check.
enum Continuity {
    Ok,
    Duplicate,
    Gap,
}

/// Checks a packet's continuity counter against the last one of its PID.
fn check_continuity(
    last: &mut Option<u8>,
    cc: u8,
    has_payload: bool,
    indicator: bool,
) -> Continuity {
    if !has_payload {
        return Continuity::Ok;
    }
    let previous = last.replace(cc);
    match previous {
        Some(prev) if !indicator => {
            if cc == (prev + 1) & 0x0f {
                Continuity::Ok
            } else if cc == prev {
                Continuity::Duplicate
            } else {
                Continuity::Gap
            }
        }
        _ => Continuity::Ok,
    }
}

/// Header fields of one transport packet.
struct PacketHeader {
    unit_start: bool,
    cc: u8,
    has_payload: bool,
    discontinuity: bool,
    pcr: Option<(u64, u16)>,
    payload_start: usize,
}

/// Parses a packet's header and adaptation field; `None` when it is malformed.
fn packet_header(p: &[u8; PACKET_SIZE]) -> Option<PacketHeader> {
    let control = (p[3] >> 4) & 0x03;
    if control == 0 {
        return None;
    }
    let mut header = PacketHeader {
        unit_start: p[1] & 0x40 != 0,
        cc: p[3] & 0x0f,
        has_payload: control & 0x01 != 0,
        discontinuity: false,
        pcr: None,
        payload_start: 4,
    };
    if control & 0x02 != 0 {
        let length = usize::from(p[4]);
        // With a payload the field leaves at least one byte; without, it fills the packet.
        let limit = if header.has_payload { 182 } else { 183 };
        if length > limit {
            return None;
        }
        if length > 0 {
            let flags = p[5];
            header.discontinuity = flags & 0x80 != 0;
            if flags & 0x10 != 0 {
                if length < 7 {
                    return None;
                }
                let b = &p[6..12];
                let base = (u64::from(b[0]) << 25)
                    | (u64::from(b[1]) << 17)
                    | (u64::from(b[2]) << 9)
                    | (u64::from(b[3]) << 1)
                    | u64::from(b[4] >> 7);
                let extension = (u16::from(b[4] & 0x01) << 8) | u16::from(b[5]);
                header.pcr = Some((base, extension));
            }
        }
        header.payload_start = 5 + length;
    }
    if header.payload_start >= PACKET_SIZE {
        header.has_payload = false;
    }
    Some(header)
}

/// A push demuxer for one MPEG-TS stream. See the crate documentation.
#[derive(Debug)]
pub struct Demuxer {
    carry: [u8; PACKET_SIZE],
    carry_len: usize,
    /// Input offset of `carry[0]`.
    carry_offset: u64,
    synced: bool,
    fed: u64,
    pat: SectionBuffer,
    pat_cc: Option<u8>,
    pmt: SectionBuffer,
    pmt_cc: Option<u8>,
    program: ProgramState,
    video: Option<Pes>,
    audio: Option<Pes>,
    splitter: AdtsSplitter,
    sink: Sink,
}

impl Default for Demuxer {
    fn default() -> Self {
        Self::new()
    }
}

impl Demuxer {
    /// A demuxer with no program yet. Allocates nothing until fed.
    pub fn new() -> Self {
        Self {
            carry: [0; PACKET_SIZE],
            carry_len: 0,
            carry_offset: 0,
            synced: false,
            fed: 0,
            pat: SectionBuffer::default(),
            pat_cc: None,
            pmt: SectionBuffer::default(),
            pmt_cc: None,
            program: ProgramState::default(),
            video: None,
            audio: None,
            splitter: AdtsSplitter::default(),
            sink: Sink::default(),
        }
    }

    /// Parses `data`, a chunk of any size and alignment. Events are queued for
    /// [`poll`](Self::poll); poll the queue empty after each call.
    pub fn feed(&mut self, data: &[u8]) {
        let base = self.fed;
        self.fed = self.fed.saturating_add(data.len() as u64);
        let mut i = 0;
        if self.carry_len > 0 {
            let need = PACKET_SIZE - self.carry_len;
            if data.len() < need {
                self.carry[self.carry_len..self.carry_len + data.len()].copy_from_slice(data);
                self.carry_len += data.len();
                return;
            }
            self.carry[self.carry_len..].copy_from_slice(&data[..need]);
            self.carry_len = 0;
            // As in a chunk, the next packet's sync byte confirms this one. A carried
            // packet that is not confirmed is dropped whole.
            if data.get(need).is_none_or(|&b| b == SYNC) {
                let packet = self.carry;
                self.packet(&packet, self.carry_offset);
                self.synced = true;
                i = need;
            } else {
                if self.synced {
                    self.synced = false;
                    self.sink.counters.sync_losses += 1;
                }
                self.sink.counters.skipped_bytes += PACKET_SIZE as u64;
            }
        }
        while i < data.len() {
            if data[i] != SYNC {
                if self.synced {
                    self.synced = false;
                    self.sink.counters.sync_losses += 1;
                }
                let skip = data[i..]
                    .iter()
                    .position(|&b| b == SYNC)
                    .unwrap_or(data.len() - i);
                self.sink.counters.skipped_bytes += skip as u64;
                i += skip;
                continue;
            }
            // The next packet's sync byte confirms this one, when it is in the chunk.
            if data.get(i + PACKET_SIZE).is_some_and(|&b| b != SYNC) {
                if self.synced {
                    self.synced = false;
                    self.sink.counters.sync_losses += 1;
                }
                self.sink.counters.skipped_bytes += 1;
                i += 1;
                continue;
            }
            let Some(packet) = data
                .get(i..i + PACKET_SIZE)
                .and_then(|p| <&[u8; PACKET_SIZE]>::try_from(p).ok())
            else {
                let rest = &data[i..];
                self.carry[..rest.len()].copy_from_slice(rest);
                self.carry_len = rest.len();
                self.carry_offset = base + i as u64;
                break;
            };
            self.synced = true;
            self.packet(packet, base + i as u64);
            i += PACKET_SIZE;
        }
    }

    /// The oldest queued event.
    pub fn poll(&mut self) -> Option<Event> {
        self.sink.events.pop_front()
    }

    /// Completes the PES packets in progress, as at the end of the input. A bounded PES
    /// that is not complete is emitted with `loss`.
    pub fn flush(&mut self) {
        if let Some(pes) = &mut self.video {
            pes.complete(&mut self.sink, None);
        }
        if let Some(pes) = &mut self.audio {
            pes.complete(&mut self.sink, Some(&mut self.splitter));
        }
    }

    /// Forgets all stream state: the program, PES packets in progress, the unwrap
    /// reference, carried bytes and queued events. Keeps the counters and the pool.
    pub fn reset(&mut self) {
        let fed = self.fed;
        let mut sink = std::mem::take(&mut self.sink);
        let mut events = std::mem::take(&mut sink.events);
        for event in events.drain(..) {
            if let Event::AccessUnit(unit) = event {
                sink.recycle(unit.data);
            }
        }
        sink.events = events;
        for pes in [self.video.take(), self.audio.take()].into_iter().flatten() {
            sink.recycle(pes.into_buffer());
        }
        sink.last_stamp = None;
        *self = Self::new();
        self.fed = fed;
        self.sink = sink;
    }

    /// Gives an access unit's buffer back for reuse.
    pub fn recycle(&mut self, buffer: Vec<u8>) {
        self.sink.recycle(buffer);
    }

    /// The counters so far.
    pub fn counters(&self) -> Counters {
        self.sink.counters
    }

    /// Total bytes fed so far: the base of every offset in [`Event`] and
    /// [`AccessUnit`].
    pub fn bytes_fed(&self) -> u64 {
        self.fed
    }

    /// The program selected so far, if a PMT was accepted.
    fn selected_pid(&self, pid: u16) -> bool {
        self.video.as_ref().is_some_and(|p| p.pid() == pid)
            || self.audio.as_ref().is_some_and(|p| p.pid() == pid)
    }

    fn packet(&mut self, p: &[u8; PACKET_SIZE], offset: u64) {
        let counters = &mut self.sink.counters;
        counters.packets += 1;
        let pid = (u16::from(p[1] & 0x1f) << 8) | u16::from(p[2]);
        if p[1] & 0x80 != 0 {
            counters.transport_errors += 1;
            for pes in [&mut self.video, &mut self.audio].into_iter().flatten() {
                if pes.pid() == pid {
                    pes.mark_loss();
                }
            }
            return;
        }
        let Some(header) = packet_header(p) else {
            counters.malformed_packets += 1;
            return;
        };
        if let Some((base, extension)) = header.pcr {
            if Some(pid) == self.program.pcr_pid {
                if extension >= 300 {
                    self.sink.counters.malformed_packets += 1;
                } else {
                    let value = self
                        .sink
                        .unwrap_33(base)
                        .saturating_mul(300)
                        .saturating_add(i64::from(extension));
                    self.sink.emit(Event::Pcr {
                        value,
                        discontinuity: header.discontinuity,
                        offset,
                    });
                }
            }
        }
        let payload = if header.has_payload {
            &p[header.payload_start..]
        } else {
            &[][..]
        };
        if pid == PAT_PID {
            self.pat_packet(&header, payload);
        } else if Some(pid) == self.program.pmt_pid {
            self.pmt_packet(&header, payload);
        } else if self.selected_pid(pid) {
            if header.discontinuity && header.pcr.is_none() {
                self.sink.emit(Event::Discontinuity {
                    pid,
                    kind: DiscontinuityKind::Indicator,
                });
            }
            let is_video = self.video.as_ref().is_some_and(|v| v.pid() == pid);
            let (pes, splitter) = if is_video {
                (self.video.as_mut(), None)
            } else {
                (self.audio.as_mut(), Some(&mut self.splitter))
            };
            if let Some(pes) = pes {
                match check_continuity(
                    pes.cc_mut(),
                    header.cc,
                    header.has_payload,
                    header.discontinuity,
                ) {
                    Continuity::Ok => {}
                    Continuity::Duplicate => {
                        self.sink.counters.duplicate_packets += 1;
                        return;
                    }
                    Continuity::Gap => {
                        self.sink.counters.continuity_errors += 1;
                        pes.mark_loss();
                        self.sink.emit(Event::Discontinuity {
                            pid,
                            kind: DiscontinuityKind::Continuity,
                        });
                    }
                }
                if header.has_payload {
                    pes.push(
                        payload,
                        header.unit_start,
                        offset + PACKET_SIZE as u64,
                        &mut self.sink,
                        splitter,
                    );
                }
            }
        } else if pid != NULL_PID && self.program.dropped.iter().any(|s| s.pid == pid) {
            self.sink.counters.dropped_packets += 1;
        }
    }

    fn pat_packet(&mut self, header: &PacketHeader, payload: &[u8]) {
        match check_continuity(
            &mut self.pat_cc,
            header.cc,
            header.has_payload,
            header.discontinuity,
        ) {
            Continuity::Ok => {}
            Continuity::Duplicate => {
                self.sink.counters.duplicate_packets += 1;
                return;
            }
            Continuity::Gap => {
                self.sink.counters.continuity_errors += 1;
                self.pat.abort();
            }
        }
        if !header.has_payload {
            return;
        }
        let mut found = None;
        let mut errors = 0;
        self.pat
            .push(payload, header.unit_start, &mut |event| match event {
                SectionEvent::Error => errors += 1,
                SectionEvent::Section(section) => match psi::long_header(section) {
                    Some(h) if h.table_id == psi::TABLE_PAT => {
                        if h.current {
                            if let Some(program) = psi::first_program(h.body) {
                                found.get_or_insert(program);
                            }
                        }
                    }
                    _ => errors += 1,
                },
            });
        self.sink.counters.section_errors += errors;
        if let Some((number, pmt_pid)) = found {
            if self.program.pmt_pid != Some(pmt_pid) || self.program.program_number != number {
                self.drop_streams();
                self.program = ProgramState {
                    program_number: number,
                    pmt_pid: Some(pmt_pid),
                    ..ProgramState::default()
                };
                self.pmt.abort();
                self.pmt_cc = None;
            }
        }
    }

    fn pmt_packet(&mut self, header: &PacketHeader, payload: &[u8]) {
        match check_continuity(
            &mut self.pmt_cc,
            header.cc,
            header.has_payload,
            header.discontinuity,
        ) {
            Continuity::Ok => {}
            Continuity::Duplicate => {
                self.sink.counters.duplicate_packets += 1;
                return;
            }
            Continuity::Gap => {
                self.sink.counters.continuity_errors += 1;
                self.pmt.abort();
            }
        }
        if !header.has_payload {
            return;
        }
        // Sections are copied out of the buffer only when they differ from the last
        // accepted one, which is rare; the common repeat is skipped by its CRC.
        let mut changed: Option<Vec<u8>> = None;
        let mut errors = 0;
        let program_number = self.program.program_number;
        let last_crc = self.program.last_pmt_crc;
        let mut accepted_crc = None;
        self.pmt
            .push(payload, header.unit_start, &mut |event| match event {
                SectionEvent::Error => errors += 1,
                SectionEvent::Section(section) => match psi::long_header(section) {
                    Some(h) if h.table_id == psi::TABLE_PMT => {
                        if h.id != program_number || !h.current {
                            return;
                        }
                        let crc = section
                            .get(section.len() - 4..)
                            .and_then(|b| <[u8; 4]>::try_from(b).ok())
                            .map(u32::from_be_bytes);
                        if crc.is_some() && crc == last_crc {
                            accepted_crc = crc;
                            return;
                        }
                        if psi::pmt(h.body).is_some() {
                            accepted_crc = crc;
                            changed = Some(section.to_vec());
                        } else {
                            errors += 1;
                        }
                    }
                    _ => errors += 1,
                },
            });
        self.sink.counters.section_errors += errors;
        if let Some(crc) = accepted_crc {
            self.program.last_pmt_crc = Some(crc);
        }
        if let Some(section) = changed {
            self.apply_pmt(&section);
        }
    }

    /// Applies a new, checked PMT section; queues `Program` when the selection changed.
    fn apply_pmt(&mut self, section: &[u8]) {
        let Some((pcr_pid, streams)) = psi::long_header(section).and_then(|h| psi::pmt(h.body))
        else {
            return;
        };
        let mut video = None;
        let mut audio = None;
        let mut dropped = Vec::new();
        for entry in streams {
            let info = StreamInfo {
                pid: entry.pid,
                stream_type: entry.stream_type,
            };
            match entry.stream_type {
                STREAM_TYPE_H264 if video.is_none() => video = Some(info),
                STREAM_TYPE_AAC_ADTS
                    if audio.is_none() && Some(entry.pid) != video.map(|v: StreamInfo| v.pid) =>
                {
                    audio = Some(info)
                }
                _ => dropped.push(info),
            }
        }
        let same = self.program.pcr_pid == Some(pcr_pid)
            && self.video.as_ref().map(Pes::pid) == video.map(|v| v.pid)
            && self.audio.as_ref().map(Pes::pid) == audio.map(|a| a.pid)
            && self.program.dropped == dropped;
        if same {
            return;
        }
        self.drop_streams();
        self.program.pcr_pid = Some(pcr_pid);
        self.program.dropped.clone_from(&dropped);
        self.video = video.map(|v| Pes::new(v.pid, StreamKind::H264));
        self.audio = audio.map(|a| Pes::new(a.pid, StreamKind::AacAdts));
        let Some(pmt_pid) = self.program.pmt_pid else {
            return;
        };
        self.sink.emit(Event::Program(Program {
            program_number: self.program.program_number,
            pmt_pid,
            pcr_pid,
            video,
            audio,
            dropped,
        }));
    }

    /// Drops the selected streams and their pending data.
    fn drop_streams(&mut self) {
        for pes in [self.video.take(), self.audio.take()].into_iter().flatten() {
            self.sink.recycle(pes.into_buffer());
        }
        self.splitter.clear();
        self.program.dropped.clear();
        self.program.pcr_pid = None;
    }
}
