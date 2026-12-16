//! The master's video frame count, read from its file (ADR-0259 decision 3).
//!
//! The manifest's `duration_ns` spans every stream of the master, so sound that ends
//! after the last picture made the layer a frame longer than the master (owner's
//! takes, 2026-12-16: 538 layer frames over a 537-frame master). The video track's
//! sample count is the master's real frame count. This reads only box headers and
//! the small `moov` and `moof` boxes, seeking over `mdat`, so a long master costs a
//! few thousand small reads.

use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::Path;

/// Largest `moov` or `moof` read into memory. Ours are a few kilobytes.
const MAX_HEADER_BOX: u64 = 64 * 1024 * 1024;

/// The number of video samples in an MP4 or MOV file (fragmented or not), or `None`
/// when the file is not one, has no video track or cannot be read.
pub(crate) fn video_frames(path: &Path) -> Option<u64> {
    let mut file = BufReader::new(File::open(path).ok()?);
    let end = file.seek(SeekFrom::End(0)).ok()?;
    file.seek(SeekFrom::Start(0)).ok()?;
    let mut track = None;
    let mut frames = 0u64;
    let mut pos = 0u64;
    while pos + 8 <= end {
        let mut head = [0u8; 8];
        file.read_exact(&mut head).ok()?;
        let mut size = u64::from(u32::from_be_bytes([head[0], head[1], head[2], head[3]]));
        let mut header = 8;
        if size == 1 {
            let mut large = [0u8; 8];
            file.read_exact(&mut large).ok()?;
            size = u64::from_be_bytes(large);
            header = 16;
        } else if size == 0 {
            size = end - pos;
        }
        if size < header || pos + size > end {
            return None;
        }
        let kind = [head[4], head[5], head[6], head[7]];
        if kind == *b"moov" || kind == *b"moof" {
            if size - header > MAX_HEADER_BOX {
                return None;
            }
            let mut body = vec![0u8; usize::try_from(size - header).ok()?];
            file.read_exact(&mut body).ok()?;
            if kind == *b"moov" {
                let (id, count) = video_track(&body)?;
                track = Some(id);
                frames += count;
            } else {
                frames += fragment_samples(&body, track?);
            }
        } else {
            file.seek(SeekFrom::Start(pos + size)).ok()?;
        }
        pos += size;
    }
    track.map(|_| frames)
}

/// The child boxes of `body`: (kind, payload).
fn children(body: &[u8]) -> impl Iterator<Item = ([u8; 4], &[u8])> {
    let mut at = 0usize;
    std::iter::from_fn(move || {
        let head = body.get(at..at + 8)?;
        let size = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
        let kind = [head[4], head[5], head[6], head[7]];
        let payload = body.get(at + 8..at.checked_add(size)?)?;
        if size < 8 {
            return None;
        }
        at += size;
        Some((kind, payload))
    })
}

fn child<'a>(body: &'a [u8], kind: &[u8; 4]) -> Option<&'a [u8]> {
    children(body).find(|(k, _)| k == kind).map(|(_, p)| p)
}

fn u32_at(body: &[u8], at: usize) -> Option<u32> {
    let b = body.get(at..at + 4)?;
    Some(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

/// The first video track's id and the samples its `stsz` lists (0 in a fragmented
/// file, whose samples are in the fragments).
fn video_track(moov: &[u8]) -> Option<(u32, u64)> {
    children(moov)
        .filter(|(k, _)| k == b"trak")
        .find_map(|(_, trak)| {
            let mdia = child(trak, b"mdia")?;
            let hdlr = child(mdia, b"hdlr")?;
            if hdlr.get(8..12)? != b"vide" {
                return None;
            }
            let tkhd = child(trak, b"tkhd")?;
            // Track id after version/flags and the two times (4 or 8 bytes each).
            let id = u32_at(tkhd, if tkhd.first() == Some(&1) { 20 } else { 12 })?;
            let count = child(mdia, b"minf")
                .and_then(|m| child(m, b"stbl"))
                .and_then(|s| child(s, b"stsz"))
                .and_then(|z| u32_at(z, 8))
                .unwrap_or(0);
            Some((id, u64::from(count)))
        })
}

/// Samples of `track` in one `moof`: the sample counts of its `trun` boxes.
fn fragment_samples(moof: &[u8], track: u32) -> u64 {
    children(moof)
        .filter(|(k, _)| k == b"traf")
        .filter(|(_, traf)| child(traf, b"tfhd").and_then(|t| u32_at(t, 4)) == Some(track))
        .flat_map(|(_, traf)| children(traf).filter(|(k, _)| k == b"trun"))
        .filter_map(|(_, trun)| u32_at(trun, 4))
        .map(u64::from)
        .sum()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)] // Tests fail by panicking.
mod tests {
    use super::video_frames;

    fn bx(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut out = u32::try_from(payload.len() + 8)
            .unwrap()
            .to_be_bytes()
            .to_vec();
        out.extend_from_slice(kind);
        out.extend_from_slice(payload);
        out
    }

    fn full(kind: &[u8; 4], rest: &[u8]) -> Vec<u8> {
        let mut p = vec![0, 0, 0, 0];
        p.extend_from_slice(rest);
        bx(kind, &p)
    }

    fn trak(id: u32, handler: &[u8; 4]) -> Vec<u8> {
        let mut tkhd = vec![0u8; 8];
        tkhd.extend_from_slice(&id.to_be_bytes());
        tkhd.extend_from_slice(&[0u8; 60]);
        let mut hdlr = vec![0u8; 4];
        hdlr.extend_from_slice(handler);
        hdlr.extend_from_slice(&[0u8; 12]);
        let stbl = bx(b"stbl", &full(b"stsz", &[0u8; 8]));
        let mdia = [full(b"hdlr", &hdlr), bx(b"minf", &stbl)].concat();
        bx(
            b"trak",
            &[full(b"tkhd", &tkhd), bx(b"mdia", &mdia)].concat(),
        )
    }

    fn moof(id: u32, samples: u32) -> Vec<u8> {
        let tfhd = full(b"tfhd", &id.to_be_bytes());
        let trun = full(b"trun", &[samples.to_be_bytes(), [0; 4]].concat());
        bx(b"moof", &bx(b"traf", &[tfhd, trun].concat()))
    }

    #[test]
    fn counts_the_video_samples_of_a_fragmented_file_and_skips_the_sound() {
        let dir = std::env::temp_dir().join(format!("rbs-cursor-master-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("take.mp4");
        // Sound is track 1, video track 2: 537 pictures in three fragments, sound in
        // its own fragments, which a duration-based count would have stretched.
        let moov = bx(b"moov", &[trak(1, b"soun"), trak(2, b"vide")].concat());
        let mut file = [bx(b"ftyp", b"isom"), moov].concat();
        for (id, n) in [(2, 200), (1, 400), (2, 200), (2, 137), (1, 439)] {
            file.extend(moof(id, n));
            file.extend(bx(b"mdat", &[0u8; 32]));
        }
        std::fs::write(&path, &file).unwrap();
        assert_eq!(video_frames(&path), Some(537));

        std::fs::write(&path, b"not a movie").unwrap();
        assert_eq!(video_frames(&path), None);
        assert_eq!(video_frames(&dir.join("missing.mp4")), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
