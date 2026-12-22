//! The QuickTime / ISO MP4 boxes this adapter reads (ADR-0280 decision 1): the first
//! picture track's and the first sound track's sample tables, read once from `moov`.

use std::io::{Read, Seek, SeekFrom};

use rbs_media_decode::{DecodeError, Rotation};

/// The largest `moov` box read. A two-hour file's sample tables are a few MiB.
const MAX_MOOV: u64 = 64 << 20;
/// The most pictures a track may list (nine hours at 60 a second).
const MAX_PICTURES: usize = 2_000_000;
/// The most sound chunks a track may list.
const MAX_CHUNKS: usize = 2_000_000;

/// The boxes inside a box body, as `(kind, body)`.
pub(crate) struct Boxes<'a>(pub(crate) &'a [u8]);

impl<'a> Iterator for Boxes<'a> {
    type Item = ([u8; 4], &'a [u8]);

    fn next(&mut self) -> Option<Self::Item> {
        let data = self.0;
        let size32 = u32::from_be_bytes(data.get(0..4)?.try_into().ok()?);
        let kind: [u8; 4] = data.get(4..8)?.try_into().ok()?;
        let (size, header) = match size32 {
            1 => (
                usize::try_from(u64::from_be_bytes(data.get(8..16)?.try_into().ok()?)).ok()?,
                16,
            ),
            0 => (data.len(), 8),
            n => (usize::try_from(n).ok()?, 8),
        };
        if size < header || size > data.len() {
            self.0 = &[];
            return None;
        }
        self.0 = &data[size..];
        Some((kind, &data[header..size]))
    }
}

fn child<'a>(body: &'a [u8], kind: &[u8; 4]) -> Option<&'a [u8]> {
    Boxes(body).find(|(k, _)| k == kind).map(|(_, b)| b)
}

fn u16_at(data: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(data.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(data.get(at..at + 4)?.try_into().ok()?))
}

fn u64_at(data: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_be_bytes(data.get(at..at + 8)?.try_into().ok()?))
}

fn damaged(what: &str) -> DecodeError {
    DecodeError::Failed(format!("damaged MOV file: {what}"))
}

/// One picture sample: where it is, and when.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PictureSample {
    pub(crate) offset: u64,
    pub(crate) size: u32,
    /// Start in track ticks.
    pub(crate) start: u64,
    /// Duration in track ticks.
    pub(crate) duration: u32,
    pub(crate) sync: bool,
}

/// The first picture track.
#[derive(Debug, Clone)]
pub(crate) struct PictureTrack {
    /// The sample description's format, for example `rle ` or `png `.
    pub(crate) format: [u8; 4],
    pub(crate) width: u32,
    pub(crate) height: u32,
    /// Bits per pixel of the sample description (24 or 32 for Animation).
    pub(crate) depth: u16,
    pub(crate) timescale: u32,
    pub(crate) rotation: Rotation,
    pub(crate) samples: Vec<PictureSample>,
}

/// One sound chunk: where it is, how many frames it holds, and its first frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SoundChunk {
    pub(crate) offset: u64,
    pub(crate) frames: u32,
    pub(crate) first_frame: u64,
}

/// The sample description of a sound track, as far as this adapter reads it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SoundEntry {
    pub(crate) format: [u8; 4],
    /// 0, 1 or 2.
    pub(crate) version: u16,
    pub(crate) channels: u16,
    /// Bits per sample of a version 0 description.
    pub(crate) sample_bits: u16,
    pub(crate) rate: f64,
    /// Version 1: bytes of one frame (all channels) and of one sample.
    pub(crate) bytes_per_frame: u32,
    pub(crate) bytes_per_sample: u32,
    /// Version 2: format flags, bits per channel, frames per packet.
    pub(crate) lpcm_flags: u32,
    pub(crate) lpcm_bits: u32,
    pub(crate) frames_per_packet: u32,
    /// `enda` in `wave`: little-endian samples.
    pub(crate) little_endian: Option<bool>,
}

/// The first sound track.
#[derive(Debug, Clone)]
pub(crate) struct SoundTrack {
    pub(crate) entry: SoundEntry,
    pub(crate) chunks: Vec<SoundChunk>,
}

/// What `moov` says.
#[derive(Debug, Clone)]
pub(crate) struct Movie {
    pub(crate) picture: Option<PictureTrack>,
    pub(crate) sound: Option<SoundTrack>,
    /// The picture track's length, in its ticks.
    pub(crate) picture_ticks: u64,
}

/// Reads the `moov` box body: walks the top-level boxes by their headers. `None` for a
/// file that is no QuickTime or MP4 file.
pub(crate) fn find_moov(file: &mut (impl Read + Seek)) -> Result<Option<Vec<u8>>, DecodeError> {
    let io = |e: std::io::Error| DecodeError::Failed(e.to_string());
    let end = file.seek(SeekFrom::End(0)).map_err(io)?;
    let mut at = 0u64;
    let mut first = true;
    while at + 8 <= end {
        let mut header = [0u8; 8];
        file.seek(SeekFrom::Start(at)).map_err(io)?;
        file.read_exact(&mut header).map_err(io)?;
        let size32 = u32::from_be_bytes([header[0], header[1], header[2], header[3]]);
        let kind = [header[4], header[5], header[6], header[7]];
        // The first box of an MP4 or QuickTime file is `ftyp` (or, in old QuickTime
        // files, `moov`, `mdat`, `wide`, `free` or `skip`).
        if first
            && !matches!(
                &kind,
                b"ftyp" | b"moov" | b"mdat" | b"wide" | b"free" | b"skip"
            )
        {
            return Ok(None);
        }
        first = false;
        let (size, header_len) = match size32 {
            1 => {
                let mut large = [0u8; 8];
                file.read_exact(&mut large).map_err(io)?;
                (u64::from_be_bytes(large), 16)
            }
            0 => (end - at, 8),
            n => (u64::from(n), 8),
        };
        if size < header_len || at + size > end {
            return Err(damaged("a box runs past the end of the file"));
        }
        if &kind == b"moov" {
            let body = size - header_len;
            if body > MAX_MOOV {
                return Err(DecodeError::Failed("the MOV header is too large".into()));
            }
            let mut moov = vec![0u8; usize::try_from(body).map_err(|_| damaged("moov"))?];
            file.read_exact(&mut moov).map_err(io)?;
            return Ok(Some(moov));
        }
        at += size;
    }
    Err(damaged("no movie header (moov)"))
}

/// Reads the first picture and sound tracks of a `moov` body.
pub(crate) fn movie(moov: &[u8]) -> Result<Movie, DecodeError> {
    let mut picture = None;
    let mut picture_ticks = 0;
    let mut sound = None;
    for (_, trak) in Boxes(moov).filter(|(k, _)| k == b"trak") {
        let Some(mdia) = child(trak, b"mdia") else {
            continue;
        };
        let handler = child(mdia, b"hdlr").and_then(|h| h.get(8..12));
        match handler {
            Some(b"vide") if picture.is_none() => {
                let (track, ticks) = picture_track(trak, mdia)?;
                picture = Some(track);
                picture_ticks = ticks;
            }
            Some(b"soun") if sound.is_none() => sound = sound_track(mdia)?,
            _ => {}
        }
    }
    Ok(Movie {
        picture,
        sound,
        picture_ticks,
    })
}

/// The media header's timescale and duration.
fn media_header(mdia: &[u8]) -> Result<(u32, u64), DecodeError> {
    let mdhd = child(mdia, b"mdhd").ok_or_else(|| damaged("no media header"))?;
    let parsed = match mdhd.first() {
        Some(0) => u32_at(mdhd, 12).zip(u32_at(mdhd, 16).map(u64::from)),
        Some(1) => u32_at(mdhd, 20).zip(u64_at(mdhd, 24)),
        _ => None,
    };
    match parsed {
        Some((timescale, duration)) if timescale > 0 => Ok((timescale, duration)),
        _ => Err(damaged("media header")),
    }
}

fn sample_table(mdia: &[u8]) -> Result<&[u8], DecodeError> {
    child(mdia, b"minf")
        .and_then(|minf| child(minf, b"stbl"))
        .ok_or_else(|| damaged("no sample table"))
}

/// The first sample description entry: its format and its body after the format.
fn first_entry(stbl: &[u8]) -> Result<([u8; 4], &[u8]), DecodeError> {
    let stsd = child(stbl, b"stsd").ok_or_else(|| damaged("no sample description"))?;
    // Full box header (4) and entry count (4), then the entries as boxes.
    let (format, body) = stsd
        .get(8..)
        .and_then(|entries| Boxes(entries).next())
        .ok_or_else(|| damaged("sample description"))?;
    Ok((format, body))
}

/// `(count, delta)` runs of the time-to-sample box.
fn time_to_sample(stbl: &[u8]) -> Result<Vec<(u32, u32)>, DecodeError> {
    let stts = child(stbl, b"stts").ok_or_else(|| damaged("no time-to-sample table"))?;
    let count = u32_at(stts, 4).ok_or_else(|| damaged("stts"))? as usize;
    (0..count)
        .map(|i| {
            let at = 8 + i * 8;
            u32_at(stts, at)
                .zip(u32_at(stts, at + 4))
                .ok_or_else(|| damaged("stts"))
        })
        .collect()
}

/// `(first chunk, samples per chunk)` runs of the sample-to-chunk box (1-based chunks).
fn sample_to_chunk(stbl: &[u8]) -> Result<Vec<(u32, u32)>, DecodeError> {
    let stsc = child(stbl, b"stsc").ok_or_else(|| damaged("no sample-to-chunk table"))?;
    let count = u32_at(stsc, 4).ok_or_else(|| damaged("stsc"))? as usize;
    (0..count)
        .map(|i| {
            let at = 8 + i * 12;
            u32_at(stsc, at)
                .zip(u32_at(stsc, at + 4))
                .ok_or_else(|| damaged("stsc"))
        })
        .collect()
}

fn chunk_offsets(stbl: &[u8], max: usize) -> Result<Vec<u64>, DecodeError> {
    if let Some(stco) = child(stbl, b"stco") {
        let count = u32_at(stco, 4).ok_or_else(|| damaged("stco"))? as usize;
        if count > max {
            return Err(damaged("too many chunks"));
        }
        return (0..count)
            .map(|i| {
                u32_at(stco, 8 + i * 4)
                    .map(u64::from)
                    .ok_or_else(|| damaged("stco"))
            })
            .collect();
    }
    let co64 = child(stbl, b"co64").ok_or_else(|| damaged("no chunk offsets"))?;
    let count = u32_at(co64, 4).ok_or_else(|| damaged("co64"))? as usize;
    if count > max {
        return Err(damaged("too many chunks"));
    }
    (0..count)
        .map(|i| u64_at(co64, 8 + i * 8).ok_or_else(|| damaged("co64")))
        .collect()
}

/// Samples per chunk for each of `chunks` chunks.
fn per_chunk(runs: &[(u32, u32)], chunks: usize) -> Result<Vec<u32>, DecodeError> {
    let mut out = Vec::with_capacity(chunks);
    for (i, &(first, samples)) in runs.iter().enumerate() {
        let start = (first as usize)
            .checked_sub(1)
            .ok_or_else(|| damaged("stsc"))?;
        let end = runs
            .get(i + 1)
            .map_or(chunks, |&(next, _)| (next as usize).saturating_sub(1))
            .min(chunks);
        if start != out.len() || end < start {
            return Err(damaged("stsc"));
        }
        out.extend(std::iter::repeat_n(samples, end - start));
    }
    if out.len() != chunks {
        return Err(damaged("stsc"));
    }
    Ok(out)
}

/// The quarter turn of a track header's display matrix (port invariant 12). A mirrored
/// matrix is not a turn and shows as stored.
pub(crate) fn rotation(tkhd: &[u8]) -> Rotation {
    // After the full box header: the times, track id and duration (20 bytes in
    // version 0, 32 in version 1), then 16 bytes of reserved, layer, group and
    // volume, then the 3 x 3 matrix (a, b, u, c, d, v, x, y, w).
    let at = match tkhd.first() {
        Some(0) => 4 + 20 + 16,
        Some(1) => 4 + 32 + 16,
        _ => return Rotation::None,
    };
    let value = |i: usize| u32_at(tkhd, at + i * 4).map(|v| f64::from(v as i32));
    let (Some(a), Some(b), Some(c), Some(d)) = (value(0), value(1), value(3), value(4)) else {
        return Rotation::None;
    };
    if a * d - b * c < 0.0 {
        return Rotation::None;
    }
    // [a b; c d] turns by atan2(b, a), clockwise on screen (y down).
    Rotation::from_clockwise_degrees(b.atan2(a).to_degrees())
}

fn picture_track(trak: &[u8], mdia: &[u8]) -> Result<(PictureTrack, u64), DecodeError> {
    let (timescale, ticks) = media_header(mdia)?;
    let stbl = sample_table(mdia)?;
    let (format, entry) = first_entry(stbl)?;
    // A visual sample entry: reserved and data reference (8), version, revision and
    // vendor (8), temporal and spatial quality (8), width and height (2 + 2), then
    // resolution (8), data size (4), frame count (2), compressor name (32), depth (2).
    let width = u16_at(entry, 24).ok_or_else(|| damaged("picture description"))?;
    let height = u16_at(entry, 26).ok_or_else(|| damaged("picture description"))?;
    let depth = u16_at(entry, 74).unwrap_or(24);
    let rotation = child(trak, b"tkhd").map_or(Rotation::None, rotation);

    let stsz = child(stbl, b"stsz").ok_or_else(|| damaged("no sample sizes"))?;
    let fixed = u32_at(stsz, 4).ok_or_else(|| damaged("stsz"))?;
    let count = u32_at(stsz, 8).ok_or_else(|| damaged("stsz"))? as usize;
    if count > MAX_PICTURES {
        return Err(damaged("too many pictures"));
    }
    let size = |i: usize| -> Result<u32, DecodeError> {
        if fixed != 0 {
            Ok(fixed)
        } else {
            u32_at(stsz, 12 + i * 4).ok_or_else(|| damaged("stsz"))
        }
    };
    let offsets = chunk_offsets(stbl, MAX_PICTURES)?;
    let per = per_chunk(&sample_to_chunk(stbl)?, offsets.len())?;
    let times = time_to_sample(stbl)?;
    // No sync sample table: every sample is a sync sample (ISO 14496-12).
    let sync: Option<Vec<u32>> = match child(stbl, b"stss") {
        Some(stss) => {
            let n = u32_at(stss, 4).ok_or_else(|| damaged("stss"))? as usize;
            Some(
                (0..n.min(count))
                    .map(|i| u32_at(stss, 8 + i * 4).ok_or_else(|| damaged("stss")))
                    .collect::<Result<_, _>>()?,
            )
        }
        None => None,
    };

    let mut samples = Vec::with_capacity(count);
    let mut durations = times
        .iter()
        .flat_map(|&(n, delta)| std::iter::repeat_n(delta, n as usize));
    let mut start = 0u64;
    'chunks: for (&offset, &n) in offsets.iter().zip(&per) {
        let mut at = offset;
        for _ in 0..n {
            let index = samples.len();
            if index == count {
                break 'chunks;
            }
            let size = size(index)?;
            let duration = durations.next().unwrap_or(0);
            let number = u32::try_from(index + 1).unwrap_or(u32::MAX);
            samples.push(PictureSample {
                offset: at,
                size,
                start,
                duration,
                sync: sync
                    .as_ref()
                    .is_none_or(|s| s.binary_search(&number).is_ok()),
            });
            at = at.saturating_add(u64::from(size));
            start = start.saturating_add(u64::from(duration));
        }
    }
    if samples.len() != count {
        return Err(damaged("fewer chunks than samples"));
    }
    Ok((
        PictureTrack {
            format,
            width: u32::from(width),
            height: u32::from(height),
            depth,
            timescale,
            rotation,
            samples,
        },
        ticks,
    ))
}

/// The sound sample description entry after its format.
pub(crate) fn sound_entry(format: [u8; 4], entry: &[u8]) -> Option<SoundEntry> {
    let version = u16_at(entry, 8)?;
    let mut out = SoundEntry {
        format,
        version,
        channels: u16_at(entry, 16)?,
        sample_bits: u16_at(entry, 18)?,
        rate: f64::from(u32_at(entry, 24)? >> 16),
        bytes_per_frame: 0,
        bytes_per_sample: 0,
        lpcm_flags: 0,
        lpcm_bits: 0,
        frames_per_packet: 1,
        little_endian: None,
    };
    let extensions = match version {
        0 => entry.get(28..),
        1 => {
            out.frames_per_packet = u32_at(entry, 28)?.max(1);
            out.bytes_per_frame = u32_at(entry, 36)?;
            out.bytes_per_sample = u32_at(entry, 40)?;
            entry.get(44..)
        }
        2 => {
            out.rate = f64::from_bits(u64_at(entry, 32)?);
            out.channels = u16::try_from(u32_at(entry, 40)?).ok()?;
            out.lpcm_bits = u32_at(entry, 48)?;
            out.lpcm_flags = u32_at(entry, 52)?;
            out.bytes_per_frame = u32_at(entry, 56)?;
            out.frames_per_packet = u32_at(entry, 60)?.max(1);
            entry.get(64..)
        }
        _ => return None,
    };
    if let Some(wave) = extensions.and_then(|ext| child(ext, b"wave")) {
        out.little_endian = child(wave, b"enda")
            .and_then(|enda| u16_at(enda, 0))
            .map(|flag| flag != 0);
    }
    Some(out)
}

fn sound_track(mdia: &[u8]) -> Result<Option<SoundTrack>, DecodeError> {
    let stbl = sample_table(mdia)?;
    let (format, entry) = first_entry(stbl)?;
    let Some(entry) = sound_entry(format, entry) else {
        return Ok(None);
    };
    let offsets = chunk_offsets(stbl, MAX_CHUNKS)?;
    let per = per_chunk(&sample_to_chunk(stbl)?, offsets.len())?;
    // Version 2 counts packets in its tables; versions 0 and 1 count frames.
    let packet = if entry.version == 2 {
        entry.frames_per_packet
    } else {
        1
    };
    let mut first_frame = 0u64;
    let chunks = offsets
        .iter()
        .zip(&per)
        .map(|(&offset, &n)| {
            let frames = n.saturating_mul(packet);
            let chunk = SoundChunk {
                offset,
                frames,
                first_frame,
            };
            first_frame = first_frame.saturating_add(u64::from(frames));
            chunk
        })
        .collect();
    Ok(Some(SoundTrack { entry, chunks }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tkhd(a: i32, b: i32, c: i32, d: i32) -> Vec<u8> {
        let mut body = vec![0u8; 4 + 20 + 16];
        for v in [a, b, 0, c, d, 0, 0, 0, 0x4000_0000] {
            body.extend_from_slice(&v.to_be_bytes());
        }
        body
    }

    #[test]
    fn the_display_matrix_gives_the_quarter_turn() {
        let one = 0x1_0000;
        assert_eq!(rotation(&tkhd(one, 0, 0, one)), Rotation::None);
        assert_eq!(rotation(&tkhd(0, one, -one, 0)), Rotation::Clockwise90);
        assert_eq!(rotation(&tkhd(-one, 0, 0, -one)), Rotation::Half);
        assert_eq!(rotation(&tkhd(0, -one, one, 0)), Rotation::Clockwise270);
        // Mirrored: shown as stored.
        assert_eq!(rotation(&tkhd(-one, 0, 0, one)), Rotation::None);
    }

    #[test]
    fn sample_to_chunk_runs_expand_per_chunk() {
        assert_eq!(per_chunk(&[(1, 3), (3, 1)], 4).unwrap(), vec![3, 3, 1, 1]);
        assert!(per_chunk(&[(2, 3)], 4).is_err());
        assert!(per_chunk(&[], 1).is_err());
    }
}
