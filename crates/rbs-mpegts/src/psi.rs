//! PSI sections: reassembly across packets, CRC-32, PAT and PMT.

/// A PAT or PMT section is at most 1024 bytes (`section_length` at most 1021).
pub(crate) const MAX_SECTION: usize = 1024;
const MAX_SECTION_LENGTH: usize = MAX_SECTION - 3;

pub(crate) const TABLE_PAT: u8 = 0x00;
pub(crate) const TABLE_PMT: u8 = 0x02;

/// CRC-32/MPEG-2 (polynomial 0x04c11db7, no reflection, initial all ones), the table
/// built at compile time.
const CRC_TABLE: [u32; 256] = {
    let mut table = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut crc = (i as u32) << 24;
        let mut bit = 0;
        while bit < 8 {
            crc = if crc & 0x8000_0000 != 0 {
                (crc << 1) ^ 0x04c1_1db7
            } else {
                crc << 1
            };
            bit += 1;
        }
        table[i] = crc;
        i += 1;
    }
    table
};

/// CRC-32/MPEG-2 of `bytes`. Over a whole section, CRC field included, it is 0.
pub(crate) fn crc32(bytes: &[u8]) -> u32 {
    bytes.iter().fold(0xffff_ffff, |crc, &b| {
        (crc << 8) ^ CRC_TABLE[usize::from((crc >> 24) as u8 ^ b)]
    })
}

/// Reassembles the sections of one PSI PID. The buffer is allocated once, at most
/// `MAX_SECTION` bytes.
#[derive(Debug, Default)]
pub(crate) struct SectionBuffer {
    buf: Vec<u8>,
    /// A section is in progress (its first bytes were seen).
    active: bool,
}

/// What `SectionBuffer` produced from a packet payload.
pub(crate) enum SectionEvent<'a> {
    /// A whole section with a correct length and CRC.
    Section(&'a [u8]),
    /// A section was dropped: too long or a failed CRC.
    Error,
}

impl SectionBuffer {
    /// Drops a section in progress (a continuity gap).
    pub(crate) fn abort(&mut self) {
        self.active = false;
        self.buf.clear();
    }

    /// Feeds one packet payload; calls `sink` for each complete section or error.
    pub(crate) fn push(
        &mut self,
        payload: &[u8],
        unit_start: bool,
        sink: &mut dyn FnMut(SectionEvent<'_>),
    ) {
        let mut rest = payload;
        if unit_start {
            let Some((&pointer, after)) = rest.split_first() else {
                sink(SectionEvent::Error);
                return;
            };
            let pointer = usize::from(pointer);
            let Some((tail, next)) = (pointer <= after.len()).then(|| after.split_at(pointer))
            else {
                self.abort();
                sink(SectionEvent::Error);
                return;
            };
            if self.active {
                self.append(tail, sink);
            }
            // A new section starts after the pointer, whatever happened to the old one.
            self.abort();
            self.active = true;
            rest = next;
        } else if !self.active {
            return;
        }
        self.append(rest, sink);
    }

    /// Appends bytes to the section in progress and emits every section they complete.
    fn append(&mut self, mut bytes: &[u8], sink: &mut dyn FnMut(SectionEvent<'_>)) {
        while self.active && !bytes.is_empty() {
            if self.buf.is_empty() && bytes[0] == 0xff {
                // Stuffing: nothing more in this packet.
                self.abort();
                return;
            }
            // Bytes still needed: the 3-byte header first, then the declared length.
            let need = match self.section_size() {
                Some(size) if size > MAX_SECTION => {
                    self.abort();
                    sink(SectionEvent::Error);
                    return;
                }
                Some(size) => size - self.buf.len(),
                None => 3 - self.buf.len(),
            };
            let take = need.min(bytes.len());
            if self.buf.capacity() == 0 {
                self.buf.reserve_exact(MAX_SECTION);
            }
            self.buf.extend_from_slice(&bytes[..take]);
            bytes = &bytes[take..];
            if let Some(size) = self.section_size() {
                if size <= MAX_SECTION && self.buf.len() == size {
                    if size >= 3 + 4 + 5 && crc32(&self.buf) == 0 {
                        sink(SectionEvent::Section(&self.buf));
                    } else {
                        sink(SectionEvent::Error);
                    }
                    // A following section may start in the same packet.
                    self.buf.clear();
                }
            }
        }
    }

    /// The whole section's size once its header is in.
    fn section_size(&self) -> Option<usize> {
        let header = self.buf.get(..3)?;
        let length = (usize::from(header[1] & 0x0f) << 8) | usize::from(header[2]);
        Some(if length > MAX_SECTION_LENGTH {
            usize::MAX
        } else {
            3 + length
        })
    }
}

/// The common long-form section header.
pub(crate) struct LongHeader<'a> {
    pub(crate) table_id: u8,
    pub(crate) id: u16,
    pub(crate) current: bool,
    /// The bytes after the 8-byte header, before the CRC.
    pub(crate) body: &'a [u8],
}

/// Splits a CRC-checked section into its long header and body.
pub(crate) fn long_header(section: &[u8]) -> Option<LongHeader<'_>> {
    if section.len() < 12 || section[1] & 0x80 == 0 {
        return None;
    }
    Some(LongHeader {
        table_id: section[0],
        id: u16::from_be_bytes([section[3], section[4]]),
        current: section[5] & 0x01 != 0,
        body: section.get(8..section.len() - 4)?,
    })
}

/// The first program of a PAT body: (program number, PMT PID).
pub(crate) fn first_program(body: &[u8]) -> Option<(u16, u16)> {
    body.chunks_exact(4).find_map(|e| {
        let number = u16::from_be_bytes([e[0], e[1]]);
        let pid = (u16::from(e[2] & 0x1f) << 8) | u16::from(e[3]);
        (number != 0).then_some((number, pid))
    })
}

/// One elementary stream of a PMT.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct EsEntry {
    pub(crate) stream_type: u8,
    pub(crate) pid: u16,
}

/// Parses a PMT body: the PCR PID and an iterator over its streams, or `None` when a
/// length runs past the section.
pub(crate) fn pmt(body: &[u8]) -> Option<(u16, PmtStreams<'_>)> {
    let head = body.get(..4)?;
    let pcr_pid = (u16::from(head[0] & 0x1f) << 8) | u16::from(head[1]);
    let info_len = (usize::from(head[2] & 0x0f) << 8) | usize::from(head[3]);
    let rest = body.get(4 + info_len..)?;
    // Check every entry's length once, so the iterator never stops early on its own.
    let mut at = rest;
    while !at.is_empty() {
        let e = at.get(..5)?;
        let es_len = (usize::from(e[3] & 0x0f) << 8) | usize::from(e[4]);
        at = at.get(5 + es_len..)?;
    }
    Some((pcr_pid, PmtStreams { rest }))
}

/// The elementary streams of a checked PMT body.
pub(crate) struct PmtStreams<'a> {
    rest: &'a [u8],
}

impl Iterator for PmtStreams<'_> {
    type Item = EsEntry;

    fn next(&mut self) -> Option<EsEntry> {
        let e = self.rest.get(..5)?;
        let es_len = (usize::from(e[3] & 0x0f) << 8) | usize::from(e[4]);
        let entry = EsEntry {
            stream_type: e[0],
            pid: (u16::from(e[1] & 0x1f) << 8) | u16::from(e[2]),
        };
        self.rest = self.rest.get(5 + es_len..).unwrap_or_default();
        Some(entry)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc_of_known_pat_is_zero() {
        // FFmpeg's PAT: program 1 on PID 0x1000.
        let pat = [
            0x00, 0xb0, 0x0d, 0x00, 0x01, 0xc1, 0x00, 0x00, 0x00, 0x01, 0xf0, 0x00, 0x2a, 0xb1,
            0x04, 0xb2,
        ];
        assert_eq!(crc32(&pat), 0);
        let header = long_header(&pat).unwrap();
        assert_eq!(header.table_id, TABLE_PAT);
        assert!(header.current);
        assert_eq!(first_program(header.body), Some((1, 0x1000)));
    }

    #[test]
    fn pmt_with_lengths_past_the_end_is_refused() {
        assert!(pmt(&[0xe1, 0x00, 0xf0, 0x10]).is_none());
        assert!(pmt(&[0xe1, 0x00, 0xf0, 0x00, 0x1b, 0xe1, 0x00, 0xf0, 0x05]).is_none());
        let (pcr, streams) = pmt(&[0xe1, 0x00, 0xf0, 0x00, 0x1b, 0xe1, 0x00, 0xf0, 0x00]).unwrap();
        assert_eq!(pcr, 0x100);
        assert_eq!(
            streams.collect::<Vec<_>>(),
            vec![EsEntry {
                stream_type: 0x1b,
                pid: 0x100
            }]
        );
    }
}
