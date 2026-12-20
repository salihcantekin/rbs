//! A small transport stream writer for the tests: sections, PES packets, PCRs, and
//! the damage the tests inject.

use crate::PACKET_SIZE;
use crate::psi::crc32;

/// One packet's adaptation field options.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Adaptation {
    pub(crate) pcr: Option<(u64, u16)>,
    pub(crate) discontinuity: bool,
}

/// Writes packets with per-PID continuity counters.
pub(crate) struct TsWriter {
    cc: Vec<u8>,
    pub(crate) out: Vec<u8>,
}

impl Default for TsWriter {
    fn default() -> Self {
        Self {
            cc: vec![0; 8192],
            out: Vec::new(),
        }
    }
}

impl TsWriter {
    /// Writes one packet carrying up to its capacity of `payload`; returns the bytes
    /// taken. Short payloads are stuffed in the adaptation field.
    pub(crate) fn packet(
        &mut self,
        pid: u16,
        unit_start: bool,
        adaptation: Adaptation,
        payload: &[u8],
    ) -> usize {
        let mut field = Vec::new();
        if adaptation.pcr.is_some() || adaptation.discontinuity {
            let mut flags = 0u8;
            if adaptation.discontinuity {
                flags |= 0x80;
            }
            field.push(flags);
            if let Some((base, ext)) = adaptation.pcr {
                field[0] |= 0x10;
                field.extend_from_slice(&[
                    (base >> 25) as u8,
                    (base >> 17) as u8,
                    (base >> 9) as u8,
                    (base >> 1) as u8,
                    (((base & 1) as u8) << 7) | 0x7e | ((ext >> 8) as u8 & 1),
                    ext as u8,
                ]);
            }
        }
        // Room for payload with the field so far (its length byte included).
        let field_bytes = if field.is_empty() { 0 } else { 1 + field.len() };
        let room = 184 - field_bytes;
        let take = payload.len().min(room);
        let short = room - take;
        if short > 0 {
            if field.is_empty() {
                // A one-byte field is just the length 0; longer ones need flags.
                if short >= 2 {
                    field.push(0);
                    field.extend(std::iter::repeat_n(0xff, short - 2));
                }
                if short == 1 {
                    // Length byte only.
                }
            } else {
                field.extend(std::iter::repeat_n(0xff, short));
            }
        }
        let has_field = !field.is_empty() || short == 1;
        let cc = &mut self.cc[usize::from(pid)];
        let control = match (has_field, take > 0) {
            (true, true) => 0x30,
            (true, false) => 0x20,
            _ => 0x10,
        };
        let start = self.out.len();
        self.out.extend_from_slice(&[
            0x47,
            (if unit_start { 0x40 } else { 0 }) | ((pid >> 8) as u8 & 0x1f),
            pid as u8,
            control | *cc,
        ]);
        if take > 0 {
            *cc = (*cc + 1) & 0x0f;
        }
        if has_field {
            self.out.push(field.len() as u8);
            self.out.extend_from_slice(&field);
        }
        self.out.extend_from_slice(&payload[..take]);
        debug_assert_eq!(self.out.len() - start, PACKET_SIZE);
        take
    }

    /// Writes one section (pointer field 0), across as many packets as it needs.
    pub(crate) fn section(&mut self, pid: u16, section: &[u8]) {
        let mut bytes = vec![0];
        bytes.extend_from_slice(section);
        let mut rest = &bytes[..];
        let mut first = true;
        while !rest.is_empty() {
            let taken = self.packet(pid, first, Adaptation::default(), rest);
            rest = &rest[taken..];
            first = false;
        }
    }

    pub(crate) fn pat(&mut self, program: u16, pmt_pid: u16) {
        let mut body = Vec::new();
        body.extend_from_slice(&0u16.to_be_bytes());
        body.extend_from_slice(&(0xe000 | 0x10u16).to_be_bytes());
        body.extend_from_slice(&program.to_be_bytes());
        body.extend_from_slice(&(0xe000 | pmt_pid).to_be_bytes());
        let section = long_section(0x00, 1, 0, &body);
        self.section(0, &section);
    }

    pub(crate) fn pmt(
        &mut self,
        pmt_pid: u16,
        program: u16,
        version: u8,
        pcr_pid: u16,
        streams: &[(u8, u16)],
    ) {
        let section = pmt_section(program, version, pcr_pid, streams);
        self.section(pmt_pid, &section);
    }

    /// Writes a PES packet; `bounded` sets `PES_packet_length`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn pes(
        &mut self,
        pid: u16,
        stream_id: u8,
        pts: Option<u64>,
        dts: Option<u64>,
        es: &[u8],
        bounded: bool,
        pcr: Option<(u64, u16)>,
    ) {
        let bytes = pes_bytes(stream_id, pts, dts, es, bounded);
        let mut rest = &bytes[..];
        let mut first = true;
        while !rest.is_empty() {
            let adaptation = Adaptation {
                pcr: if first { pcr } else { None },
                discontinuity: false,
            };
            let taken = self.packet(pid, first, adaptation, rest);
            rest = &rest[taken..];
            first = false;
        }
    }
}

/// A long-form section with its CRC.
pub(crate) fn long_section(table_id: u8, id: u16, version: u8, body: &[u8]) -> Vec<u8> {
    let length = 5 + body.len() + 4;
    let mut s = vec![table_id, 0xb0 | ((length >> 8) as u8 & 0x0f), length as u8];
    s.extend_from_slice(&id.to_be_bytes());
    s.extend_from_slice(&[0xc1 | ((version & 0x1f) << 1), 0, 0]);
    s.extend_from_slice(body);
    let crc = crc32(&s);
    s.extend_from_slice(&crc.to_be_bytes());
    s
}

pub(crate) fn pmt_section(
    program: u16,
    version: u8,
    pcr_pid: u16,
    streams: &[(u8, u16)],
) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(&(0xe000 | pcr_pid).to_be_bytes());
    body.extend_from_slice(&0xf000u16.to_be_bytes());
    for &(stream_type, pid) in streams {
        body.push(stream_type);
        body.extend_from_slice(&(0xe000 | pid).to_be_bytes());
        body.extend_from_slice(&0xf000u16.to_be_bytes());
    }
    long_section(0x02, program, version, &body)
}

fn timestamp_bytes(prefix: u8, ts: u64) -> [u8; 5] {
    [
        (prefix << 4) | (((ts >> 29) as u8) & 0x0e) | 1,
        (ts >> 22) as u8,
        (((ts >> 14) as u8) & 0xfe) | 1,
        (ts >> 7) as u8,
        (((ts << 1) as u8) & 0xfe) | 1,
    ]
}

pub(crate) fn pes_bytes(
    stream_id: u8,
    pts: Option<u64>,
    dts: Option<u64>,
    es: &[u8],
    bounded: bool,
) -> Vec<u8> {
    let mut optional = Vec::new();
    let flags = match (pts, dts) {
        (Some(p), Some(d)) => {
            optional.extend_from_slice(&timestamp_bytes(3, p));
            optional.extend_from_slice(&timestamp_bytes(1, d));
            0xc0
        }
        (Some(p), None) => {
            optional.extend_from_slice(&timestamp_bytes(2, p));
            0x80
        }
        _ => 0,
    };
    let length = if bounded {
        3 + optional.len() + es.len()
    } else {
        0
    };
    let mut out = vec![0, 0, 1, stream_id];
    out.extend_from_slice(&(length as u16).to_be_bytes());
    out.extend_from_slice(&[0x80, flags, optional.len() as u8]);
    out.extend_from_slice(&optional);
    out.extend_from_slice(es);
    out
}

/// An ADTS frame: AAC LC, the given rate index and channels, `payload` raw bytes.
pub(crate) fn adts_frame(rate_index: u8, channels: u8, payload: &[u8]) -> Vec<u8> {
    let len = (7 + payload.len()) as u16;
    let mut out = vec![
        0xff,
        0xf1,
        (1 << 6) | (rate_index << 2) | (channels >> 2),
        ((channels & 3) << 6) | ((len >> 11) as u8 & 0x03),
        (len >> 3) as u8,
        (((len & 7) as u8) << 5) | 0x1f,
        0xfc,
    ];
    out.extend_from_slice(payload);
    out
}

/// An H.264 access unit in Annex B: AUD, then one slice of `nal_type` with `size`
/// bytes of a pattern that never forms a start code.
pub(crate) fn h264_unit(nal_type: u8, size: usize, seed: u8) -> Vec<u8> {
    let mut out = vec![0, 0, 0, 1, 0x09, 0xf0, 0, 0, 0, 1, 0x60 | nal_type];
    out.extend((0..size).map(|i| (i as u8).wrapping_add(seed) | 0x80));
    out
}

/// A tiny deterministic PRNG (xorshift64*), so tests need no external crates.
pub(crate) struct Rng(u64);

impl Rng {
    pub(crate) fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1)
    }

    pub(crate) fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    pub(crate) fn below(&mut self, n: u64) -> u64 {
        if n == 0 { 0 } else { self.next() % n }
    }
}
