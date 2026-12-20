//! Elementary streams: PES reassembly, video access units and ADTS frame splitting.

use crate::adts::{AdtsError, AdtsHeader, MAX_FRAME};
use crate::{AccessUnit, Event, MAX_ACCESS_UNIT, Sink, StreamKind};

/// The fixed PES header (9 bytes) plus the largest `PES_header_data_length`.
const MAX_HEADER: usize = 9 + 255;

/// Where a PES packet is in its reassembly.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    /// Waiting for the next PES start.
    Idle,
    /// Reading the PES header.
    Header,
    /// Reading the payload.
    Payload,
    /// Skipping the rest of a refused PES.
    Discard,
}

/// The fields of a checked PES header.
struct PesHeader {
    pts: Option<u64>,
    dts: Option<u64>,
    /// Payload bytes of a bounded PES; `None` for an unbounded one.
    payload_len: Option<usize>,
}

fn read_timestamp(b: &[u8]) -> u64 {
    (u64::from(b[0] & 0x0e) << 29)
        | (u64::from(b[1]) << 22)
        | (u64::from(b[2] >> 1) << 15)
        | (u64::from(b[3]) << 7)
        | u64::from(b[4] >> 1)
}

/// Checks a whole PES header (`9 + PES_header_data_length` bytes).
fn parse_header(h: &[u8]) -> Option<PesHeader> {
    if h.get(..3)? != [0, 0, 1] || h.get(6)? & 0xc0 != 0x80 {
        return None;
    }
    let packet_length = usize::from(u16::from_be_bytes([h[4], h[5]]));
    let flags = h[7] >> 6;
    let data_length = usize::from(h[8]);
    let (pts, dts) = match flags {
        0b00 => (None, None),
        0b10 if data_length >= 5 => (Some(read_timestamp(h.get(9..14)?)), None),
        0b11 if data_length >= 10 => (
            Some(read_timestamp(h.get(9..14)?)),
            Some(read_timestamp(h.get(14..19)?)),
        ),
        _ => return None,
    };
    let payload_len = if packet_length == 0 {
        None
    } else {
        Some(packet_length.checked_sub(3 + data_length)?)
    };
    Some(PesHeader {
        pts,
        dts,
        payload_len,
    })
}

/// Whether the first slice NAL unit of an Annex B access unit is an IDR slice. Stops at
/// the first slice.
pub(crate) fn first_slice_is_idr(data: &[u8]) -> bool {
    let mut i = 0;
    while let Some(found) = data
        .get(i..)
        .and_then(|rest| rest.windows(3).position(|w| w == [0, 0, 1]))
    {
        let header = i + found + 3;
        match data.get(header).map(|b| b & 0x1f) {
            Some(5) => return true,
            Some(1) | None => return false,
            Some(_) => i = header,
        }
    }
    false
}

/// One selected elementary stream.
#[derive(Debug)]
pub(crate) struct Pes {
    pid: u16,
    kind: StreamKind,
    cc: Option<u8>,
    state: State,
    header: [u8; MAX_HEADER],
    header_len: usize,
    /// Payload bytes still due in a bounded PES.
    remaining: Option<usize>,
    pts: Option<i64>,
    dts: Option<i64>,
    /// The access unit being assembled (video only).
    data: Vec<u8>,
    loss: bool,
    /// Input offset just past the last packet that carried payload.
    end: u64,
}

impl Pes {
    pub(crate) fn new(pid: u16, kind: StreamKind) -> Self {
        Self {
            pid,
            kind,
            cc: None,
            state: State::Idle,
            header: [0; MAX_HEADER],
            header_len: 0,
            remaining: None,
            pts: None,
            dts: None,
            data: Vec::new(),
            loss: false,
            end: 0,
        }
    }

    pub(crate) fn pid(&self) -> u16 {
        self.pid
    }

    pub(crate) fn cc_mut(&mut self) -> &mut Option<u8> {
        &mut self.cc
    }

    /// Marks the PES in progress as damaged.
    pub(crate) fn mark_loss(&mut self) {
        if matches!(self.state, State::Header | State::Payload) {
            self.loss = true;
        }
    }

    /// The buffer of the unit in progress, for the pool.
    pub(crate) fn into_buffer(self) -> Vec<u8> {
        self.data
    }

    /// Feeds one packet payload.
    pub(crate) fn push(
        &mut self,
        payload: &[u8],
        unit_start: bool,
        end: u64,
        sink: &mut Sink,
        mut splitter: Option<&mut AdtsSplitter>,
    ) {
        if unit_start {
            self.complete(sink, splitter.as_deref_mut());
            self.state = State::Header;
            self.header_len = 0;
            self.remaining = None;
            self.pts = None;
            self.dts = None;
            self.loss = false;
        }
        let mut bytes = payload;
        if self.state == State::Header {
            while self.state == State::Header && !bytes.is_empty() {
                let want = if self.header_len < 9 {
                    9
                } else {
                    9 + usize::from(self.header[8])
                };
                let take = (want - self.header_len).min(bytes.len());
                self.header[self.header_len..self.header_len + take]
                    .copy_from_slice(&bytes[..take]);
                self.header_len += take;
                bytes = &bytes[take..];
                if self.header_len >= 9 && self.header_len == 9 + usize::from(self.header[8]) {
                    self.begin_payload(sink, splitter.as_deref_mut());
                }
            }
        }
        if self.state != State::Payload {
            return;
        }
        if let Some(remaining) = self.remaining {
            if bytes.len() > remaining {
                sink.counters.pes_errors += 1;
                bytes = &bytes[..remaining];
            }
        }
        if !bytes.is_empty() {
            let fits = match (self.kind, splitter.as_deref_mut()) {
                (StreamKind::H264, _) => {
                    let fits = self.data.len() + bytes.len() <= MAX_ACCESS_UNIT;
                    if fits {
                        self.data.extend_from_slice(bytes);
                    }
                    fits
                }
                (StreamKind::AacAdts, Some(splitter)) => splitter.append(bytes),
                (StreamKind::AacAdts, None) => false,
            };
            if !fits {
                sink.counters.oversize_units += 1;
                self.refuse(splitter);
                return;
            }
            self.end = end;
            if let Some(remaining) = &mut self.remaining {
                *remaining -= bytes.len();
            }
            // Audio frames leave as soon as they are whole, so one packet's bytes make
            // at most one carried frame plus what they hold (invariant 1).
            if let Some(splitter) = splitter.as_deref_mut() {
                if !splitter.split(self.pid, self.loss, end, sink, false) {
                    self.refuse(Some(splitter));
                    return;
                }
            }
        }
        if self.remaining == Some(0) {
            self.complete(sink, splitter);
        }
    }

    /// The header is complete: checks it and starts the payload.
    fn begin_payload(&mut self, sink: &mut Sink, splitter: Option<&mut AdtsSplitter>) {
        let Some(header) = parse_header(&self.header[..self.header_len]) else {
            sink.counters.pes_errors += 1;
            self.refuse(splitter);
            return;
        };
        self.pts = header.pts.map(|pts| sink.unwrap_33(pts));
        self.dts = match header.dts {
            Some(dts) => Some(sink.unwrap_33(dts)),
            None => self.pts,
        };
        self.remaining = header.payload_len;
        self.state = State::Payload;
        match splitter {
            Some(splitter) => splitter.begin_pes(self.pts),
            None if self.data.capacity() == 0 => self.data = sink.buffer(None),
            None => self.data.clear(),
        }
    }

    /// Drops the PES in progress; nothing is emitted until the next start.
    fn refuse(&mut self, splitter: Option<&mut AdtsSplitter>) {
        self.state = State::Discard;
        self.data.clear();
        if let Some(splitter) = splitter {
            splitter.lost();
        }
    }

    /// Completes the PES in progress, emitting what it holds.
    pub(crate) fn complete(&mut self, sink: &mut Sink, splitter: Option<&mut AdtsSplitter>) {
        let state = std::mem::replace(&mut self.state, State::Idle);
        match state {
            State::Idle | State::Discard => {}
            State::Header => {
                sink.counters.pes_errors += 1;
                if let Some(splitter) = splitter {
                    splitter.lost();
                }
            }
            State::Payload => {
                if self.remaining.is_some_and(|r| r > 0) {
                    sink.counters.pes_errors += 1;
                    self.loss = true;
                }
                match (self.kind, splitter) {
                    (StreamKind::H264, _) => self.emit_video(sink),
                    (StreamKind::AacAdts, Some(splitter)) => {
                        if !splitter.split(self.pid, self.loss, self.end, sink, true) {
                            splitter.lost();
                        }
                    }
                    (StreamKind::AacAdts, None) => {}
                }
            }
        }
    }

    fn emit_video(&mut self, sink: &mut Sink) {
        if self.data.is_empty() {
            return;
        }
        let data = std::mem::take(&mut self.data);
        sink.emit(Event::AccessUnit(AccessUnit {
            pid: self.pid,
            kind: StreamKind::H264,
            pts: self.pts,
            dts: self.dts,
            keyframe: first_slice_is_idr(&data),
            data,
            loss: self.loss,
            adts: None,
            end_offset: self.end,
        }));
    }
}

/// The stamp frames are extrapolated from: a PES stamp and the samples since it.
#[derive(Debug, Clone, Copy)]
struct Base {
    pts: i64,
    rate: u32,
    samples: u64,
}

impl Base {
    fn stamp(&self) -> i64 {
        let ticks = self.samples.saturating_mul(90_000) / u64::from(self.rate.max(1));
        self.pts
            .saturating_add(i64::try_from(ticks).unwrap_or(i64::MAX))
    }
}

/// The most payload bytes of one audio PES. A bounded PES holds at most 65,526 bytes
/// (`PES_packet_length` is 16 bits); an unbounded one (length 0, meant for video) is cut
/// at the same size, so a sender cannot hold one audio PES open forever.
pub(crate) const MAX_AUDIO_PES: usize = 64 * 1024;

/// The most ADTS frames taken from one audio PES; the rest of the PES is refused and
/// counted in `oversize_units`. Real muxers put one to a few dozen frames in a PES.
pub(crate) const MAX_FRAMES_PER_PES: u32 = 1024;

/// Splits AAC PES payloads into ADTS frames as their bytes arrive, carrying a frame split
/// across PES packets.
#[derive(Debug, Default)]
pub(crate) struct AdtsSplitter {
    /// Bytes not split yet: a carried partial frame from earlier PES packets, then this
    /// PES's payload. At most one frame plus one packet payload between packets.
    buf: Vec<u8>,
    /// Where this PES's payload starts in `buf` (0 once it has been reached).
    pes_start: usize,
    pes_pts: Option<i64>,
    /// The stamp of the carried frame at `buf[0]`, when its PES gave one.
    carry_pts: Option<i64>,
    base: Option<Base>,
    resync: bool,
    loss_next: bool,
    /// Payload bytes of this PES so far.
    pes_bytes: usize,
    /// Frames emitted that started in this PES.
    pes_frames: u32,
}

impl AdtsSplitter {
    pub(crate) fn begin_pes(&mut self, pts: Option<i64>) {
        self.pes_start = self.buf.len();
        self.pes_pts = pts;
        self.pes_bytes = 0;
        self.pes_frames = 0;
    }

    /// Appends payload; false when the PES would exceed [`MAX_AUDIO_PES`].
    fn append(&mut self, bytes: &[u8]) -> bool {
        if self.pes_bytes + bytes.len() > MAX_AUDIO_PES {
            return false;
        }
        self.pes_bytes += bytes.len();
        self.buf.extend_from_slice(bytes);
        true
    }

    /// The PES in progress was lost: drops carried bytes; the next frame is marked.
    pub(crate) fn lost(&mut self) {
        self.buf.clear();
        self.pes_start = 0;
        self.pes_pts = None;
        self.carry_pts = None;
        self.loss_next = true;
    }

    /// Forgets everything (a new program).
    pub(crate) fn clear(&mut self) {
        let mut buf = std::mem::take(&mut self.buf);
        buf.clear();
        *self = Self {
            buf,
            ..Self::default()
        };
    }

    /// Emits every complete frame in `buf` and keeps a partial one. `last` is true when
    /// the PES is complete: a frame whose successor is not in the buffer is then taken
    /// while resyncing, and the stamp of a partial frame is carried to the next PES.
    /// Before that, a resync waits for the successor's bytes, so the frames and stamps
    /// do not depend on where packets end (invariant 14). False when the PES reached
    /// [`MAX_FRAMES_PER_PES`] and the rest of it must be refused.
    fn split(&mut self, pid: u16, pes_loss: bool, end: u64, sink: &mut Sink, last: bool) -> bool {
        let mut pos = 0;
        let mut within_cap = true;
        while pos < self.buf.len() {
            let rest = &self.buf[pos..];
            let header = match AdtsHeader::parse(rest) {
                Ok(header) => header,
                Err(AdtsError::TooShort) => break,
                Err(_) => {
                    if !self.resync {
                        sink.counters.adts_errors += 1;
                        self.resync = true;
                        self.loss_next = true;
                    }
                    pos += next_sync(rest);
                    continue;
                }
            };
            if self.resync {
                match rest.get(header.frame_length..header.frame_length + 2) {
                    Some(n) if n[0] != 0xff || n[1] & 0xf6 != 0xf0 => {
                        pos += next_sync(rest);
                        continue;
                    }
                    Some(_) => {}
                    None if !last => break,
                    None => {}
                }
            }
            let Some(frame) = rest.get(..header.frame_length) else {
                break;
            };
            let in_pes = pos >= self.pes_start;
            if in_pes && self.pes_frames >= MAX_FRAMES_PER_PES {
                sink.counters.oversize_units += 1;
                within_cap = false;
                break;
            }
            if !in_pes {
                if let Some(pts) = self.carry_pts.take() {
                    self.base = Some(Base {
                        pts,
                        rate: header.sample_rate,
                        samples: 0,
                    });
                }
            } else if let Some(pts) = self.pes_pts.take() {
                self.base = Some(Base {
                    pts,
                    rate: header.sample_rate,
                    samples: 0,
                });
            }
            if let Some(base) = &mut self.base {
                if base.rate != header.sample_rate {
                    *base = Base {
                        pts: base.stamp(),
                        rate: header.sample_rate,
                        samples: 0,
                    };
                }
            }
            let pts = self.base.map(|b| b.stamp());
            let mut data = sink.buffer(Some(frame.len()));
            data.extend_from_slice(frame);
            let loss = pes_loss || std::mem::take(&mut self.loss_next);
            sink.emit(Event::AccessUnit(AccessUnit {
                pid,
                kind: StreamKind::AacAdts,
                pts,
                dts: pts,
                data,
                keyframe: true,
                loss,
                adts: Some(header),
                end_offset: end,
            }));
            if in_pes {
                self.pes_frames += 1;
            }
            if let Some(base) = &mut self.base {
                base.samples += u64::from(header.samples());
            }
            self.resync = false;
            pos += header.frame_length;
        }
        let reached_pes = pos >= self.pes_start;
        self.buf.drain(..pos.min(self.buf.len()));
        self.pes_start = self.pes_start.saturating_sub(pos);
        // What stays is a partial frame, a header waiting for its successor's first byte
        // while resyncing, or fewer than 9 bytes.
        debug_assert!(self.buf.len() <= MAX_FRAME + 1);
        if last {
            // The PES stamp belongs to the first frame that starts in it: carry it with a
            // partial frame that started in this PES.
            if reached_pes {
                self.carry_pts = self.pes_pts.take();
            }
            self.pes_pts = None;
            self.pes_start = 0;
        }
        within_cap
    }
}

/// Bytes to skip to the next possible sync byte after the first.
fn next_sync(rest: &[u8]) -> usize {
    rest.get(1..)
        .and_then(|r| r.iter().position(|&b| b == 0xff))
        .map_or(rest.len(), |p| p + 1)
}
