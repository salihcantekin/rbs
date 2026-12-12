//! Lock-free shared-memory picture and sound rings for one NDI receiver (ADR-0229
//! decision 5; spec `ndi-source.md`).
//!
//! Layout:
//! - Header: 128 bytes (`RBSN`, version 1, slot counts/capacities, doorbell, heartbeat,
//!   overrun counters)
//! - Picture ring: 6 slots, each 64-byte slot header + `pic_slot_payload` bytes
//! - Sound ring: `SOUND_SLOTS` slots, each 64-byte slot header + `sound_slot_payload` bytes
//!
//! Each slot uses a seqlock (`seq` is odd while writing, even `frame_seq * 2` when
//! published). Overrun overwrites the oldest slot and increments the overrun counter.
//! The reader copies bytes out with raw `ptr::copy_nonoverlapping` and validates every
//! header/slot field as untrusted input before reading payload bytes.

use std::io;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering, fence};

use crate::os::Mapping;
use crate::validate::{
    DEFAULT_SOUND_SLOT_BYTES, LAYOUT_VERSION, MAGIC, MAX_FRAME_BYTES, PIC_SLOTS, PictureMeta,
    RawHeader, RawPictureMeta, RawSoundMeta, SOUND_SLOTS, SoundMeta, validate_header,
    validate_picture_meta, validate_sound_meta,
};

/// Section header size in bytes.
pub const HEADER_BYTES: usize = 128;
/// Per-slot metadata header size in bytes (both picture and sound rings).
pub const SLOT_HEADER_BYTES: usize = 64;

const OFF_MAGIC: usize = 0;
const OFF_VERSION: usize = 4;
const OFF_PIC_COUNT: usize = 8;
const OFF_PIC_CAP: usize = 12;
const OFF_SND_COUNT: usize = 16;
const OFF_SND_CAP: usize = 20;
const OFF_DOORBELL: usize = 24;
const OFF_HEARTBEAT: usize = 32;
const OFF_PIC_WRITE_SEQ: usize = 40;
const OFF_PIC_OVERRUNS: usize = 48;
const OFF_SND_WRITE_SEQ: usize = 56;
const OFF_SND_OVERRUNS: usize = 64;

/// A picture read from the shared-memory picture ring into the studio's own buffer.
#[derive(Debug, Clone)]
pub struct OwnedPicture {
    /// Validated metadata.
    pub meta: PictureMeta,
    /// Copied pixel bytes (`len == meta.len`).
    pub data: Vec<u8>,
}

/// A sound block read from the shared-memory sound ring into the studio's own buffer.
#[derive(Debug, Clone)]
pub struct OwnedSound {
    /// Validated metadata.
    pub meta: SoundMeta,
    /// Copied interleaved `f32` samples (`samples.len() == meta.frames * meta.channels`).
    pub samples: Vec<f32>,
}

/// Total byte size of a section with `pic_slot_payload` bytes per picture slot.
pub fn section_bytes(pic_slot_payload: usize) -> Option<usize> {
    if pic_slot_payload == 0 || pic_slot_payload > MAX_FRAME_BYTES {
        return None;
    }
    let pic_total = SLOT_HEADER_BYTES
        .checked_add(pic_slot_payload)?
        .checked_mul(PIC_SLOTS as usize)?;
    let snd_total = SLOT_HEADER_BYTES
        .checked_add(DEFAULT_SOUND_SLOT_BYTES as usize)?
        .checked_mul(SOUND_SLOTS as usize)?;
    HEADER_BYTES.checked_add(pic_total)?.checked_add(snd_total)
}

/// One NDI receiver's shared-memory section (both studio reader and helper writer use it).
pub struct NdiSection {
    map: Mapping,
    pic_cap: usize,
    snd_count: usize,
    snd_cap: usize,
    pic_base: usize,
    snd_base: usize,
    last_pic_seq: u64,
    last_snd_seq: u64,
}

impl NdiSection {
    /// Studio side: creates a new user-only section sized for `pic_slot_payload` bytes
    /// per picture slot.
    pub fn create(pic_slot_payload: usize) -> io::Result<Self> {
        let total = section_bytes(pic_slot_payload)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid picture cap"))?;
        let map = Mapping::create(total)?;
        // SAFETY: freshly created mapping of `total` bytes owned exclusively before publish.
        unsafe {
            std::ptr::write_bytes(map.as_ptr(), 0, HEADER_BYTES);
            write_u32(map.as_ptr(), OFF_MAGIC, MAGIC);
            write_u32(map.as_ptr(), OFF_VERSION, LAYOUT_VERSION);
            write_u32(map.as_ptr(), OFF_PIC_COUNT, PIC_SLOTS);
            write_u32(map.as_ptr(), OFF_PIC_CAP, pic_slot_payload as u32);
            write_u32(map.as_ptr(), OFF_SND_COUNT, SOUND_SLOTS);
            write_u32(map.as_ptr(), OFF_SND_CAP, DEFAULT_SOUND_SLOT_BYTES);
        }
        Self::from_mapping(map)
    }

    /// Helper side: opens an existing studio-created section by name and validates its header.
    pub fn open(name: &str, pic_slot_payload: usize) -> io::Result<Self> {
        let total = section_bytes(pic_slot_payload)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid picture cap"))?;
        let map = Mapping::open(name, total)?;
        Self::from_mapping(map)
    }

    fn from_mapping(map: Mapping) -> io::Result<Self> {
        if map.len() < HEADER_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "section smaller than header",
            ));
        }
        // SAFETY: `map.len() >= HEADER_BYTES`; header fields are 4-byte aligned.
        let raw = unsafe {
            RawHeader {
                magic: read_u32(map.as_ptr(), OFF_MAGIC),
                version: read_u32(map.as_ptr(), OFF_VERSION),
                pic_slot_count: read_u32(map.as_ptr(), OFF_PIC_COUNT),
                pic_slot_payload: read_u32(map.as_ptr(), OFF_PIC_CAP),
                sound_slot_count: read_u32(map.as_ptr(), OFF_SND_COUNT),
                sound_slot_payload: read_u32(map.as_ptr(), OFF_SND_CAP),
            }
        };
        validate_header(raw, map.len(), HEADER_BYTES, SLOT_HEADER_BYTES)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("{e:?}")))?;
        let pic_cap = raw.pic_slot_payload as usize;
        let pic_base = HEADER_BYTES;
        let snd_base = pic_base + (SLOT_HEADER_BYTES + pic_cap) * (PIC_SLOTS as usize);
        Ok(Self {
            map,
            pic_cap,
            snd_count: raw.sound_slot_count as usize,
            snd_cap: raw.sound_slot_payload as usize,
            pic_base,
            snd_base,
            last_pic_seq: 0,
            last_snd_seq: 0,
        })
    }

    /// OS section name to pass to the helper in `Open` / `Resized`.
    pub fn name(&self) -> &str {
        self.map.name()
    }

    /// Maximum payload bytes per picture slot.
    pub fn picture_capacity(&self) -> usize {
        self.pic_cap
    }

    /// Maximum payload bytes per sound slot.
    pub fn sound_capacity(&self) -> usize {
        self.snd_cap
    }

    /// Increments the helper heartbeat counter.
    pub fn beat_heartbeat(&self) {
        self.atomic_u64(OFF_HEARTBEAT)
            .fetch_add(1, Ordering::Release);
    }

    /// Reads the helper heartbeat counter.
    pub fn heartbeat(&self) -> u64 {
        self.atomic_u64(OFF_HEARTBEAT).load(Ordering::Acquire)
    }

    /// Doorbell word reference (coalesced wake bits).
    pub fn doorbell_word(&self) -> &AtomicU32 {
        // SAFETY: `OFF_DOORBELL` is 4-byte aligned inside `HEADER_BYTES`.
        unsafe { &*(self.map.as_ptr().add(OFF_DOORBELL).cast::<AtomicU32>()) }
    }

    /// Total picture ring overruns recorded by the writer.
    pub fn picture_overruns(&self) -> u64 {
        self.atomic_u64(OFF_PIC_OVERRUNS).load(Ordering::Relaxed)
    }

    /// Total sound ring overruns recorded by the writer.
    pub fn sound_overruns(&self) -> u64 {
        self.atomic_u64(OFF_SND_OVERRUNS).load(Ordering::Relaxed)
    }

    /// Helper side: writes one picture into the next ring slot, overwriting the oldest
    /// slot on overrun and counting it.
    pub fn write_picture(&self, meta: RawPictureMeta, payload: &[u8]) -> bool {
        if payload.len() > self.pic_cap || payload.len() != meta.len as usize {
            return false;
        }
        let next_seq = self
            .atomic_u64(OFF_PIC_WRITE_SEQ)
            .fetch_add(1, Ordering::Relaxed)
            + 1;
        let idx = ((next_seq - 1) as usize) % (PIC_SLOTS as usize);
        let slot_off = self.pic_base + idx * (SLOT_HEADER_BYTES + self.pic_cap);
        let seq_atom = self.atomic_u64(slot_off);
        // Mark writing (odd seqlock).
        seq_atom.store(next_seq.wrapping_mul(2).wrapping_sub(1), Ordering::Release);
        fence(Ordering::SeqCst);
        // SAFETY: `slot_off + SLOT_HEADER_BYTES + payload.len() <= map.len()` verified by
        // `validate_header` and `payload.len() <= self.pic_cap`.
        unsafe {
            let base = self.map.as_ptr().add(slot_off);
            write_u64(base, 8, meta.timestamp_ns as u64);
            write_u64(base, 16, meta.timecode_ns as u64);
            write_u32(base, 24, meta.width);
            write_u32(base, 28, meta.height);
            write_u32(base, 32, meta.stride);
            write_u32(base, 36, meta.format);
            write_u32(base, 40, meta.matrix);
            write_u32(base, 44, meta.range);
            write_u32(base, 48, meta.aspect_num);
            write_u32(base, 52, meta.aspect_den);
            write_u32(base, 56, meta.len);
            std::ptr::copy_nonoverlapping(
                payload.as_ptr(),
                base.add(SLOT_HEADER_BYTES),
                payload.len(),
            );
        }
        // Publish (even seqlock).
        seq_atom.store(next_seq.wrapping_mul(2), Ordering::Release);
        true
    }

    /// Studio side: reads the next unread validated picture into a new buffer.
    /// Returns `None` when no newer valid picture is available.
    pub fn read_next_picture(&mut self) -> Option<OwnedPicture> {
        let mut best: Option<(u64, usize)> = None;
        for idx in 0..(PIC_SLOTS as usize) {
            let slot_off = self.pic_base + idx * (SLOT_HEADER_BYTES + self.pic_cap);
            let s = self.atomic_u64(slot_off).load(Ordering::Acquire);
            if s == 0 || !s.is_multiple_of(2) {
                continue;
            }
            let frame_seq = s / 2;
            if frame_seq > self.last_pic_seq && best.is_none_or(|(b, _)| frame_seq < b) {
                best = Some((frame_seq, idx));
            }
        }
        let (frame_seq, idx) = best?;
        if frame_seq > self.last_pic_seq + 1 {
            let skipped = frame_seq - self.last_pic_seq - 1;
            self.atomic_u64(OFF_PIC_OVERRUNS)
                .fetch_add(skipped, Ordering::Relaxed);
        }
        let slot_off = self.pic_base + idx * (SLOT_HEADER_BYTES + self.pic_cap);
        let seq_atom = self.atomic_u64(slot_off);
        let before = seq_atom.load(Ordering::Acquire);
        if before != frame_seq * 2 {
            return None;
        }
        // SAFETY: `slot_off + SLOT_HEADER_BYTES <= map.len()`.
        let raw = unsafe {
            let base = self.map.as_ptr().add(slot_off);
            RawPictureMeta {
                seq: frame_seq,
                timestamp_ns: read_u64(base, 8) as i64,
                timecode_ns: read_u64(base, 16) as i64,
                width: read_u32(base, 24),
                height: read_u32(base, 28),
                stride: read_u32(base, 32),
                format: read_u32(base, 36),
                matrix: read_u32(base, 40),
                range: read_u32(base, 44),
                aspect_num: read_u32(base, 48),
                aspect_den: read_u32(base, 52),
                len: read_u32(base, 56),
            }
        };
        let meta = validate_picture_meta(raw, self.pic_cap, self.last_pic_seq).ok()?;
        let mut data = vec![0u8; meta.len];
        // SAFETY: `meta.len <= self.pic_cap`, verified by `validate_picture_meta`.
        unsafe {
            std::ptr::copy_nonoverlapping(
                self.map.as_ptr().add(slot_off + SLOT_HEADER_BYTES),
                data.as_mut_ptr(),
                meta.len,
            );
        }
        fence(Ordering::Acquire);
        let after = seq_atom.load(Ordering::Acquire);
        if after != before {
            return None;
        }
        self.last_pic_seq = meta.seq;
        Some(OwnedPicture { meta, data })
    }

    /// Helper side: writes one interleaved `f32` sound block into the sound ring.
    pub fn write_sound(&self, meta: RawSoundMeta, samples: &[f32]) -> bool {
        let byte_len = samples.len().saturating_mul(4);
        if byte_len > self.snd_cap || byte_len != meta.len as usize {
            return false;
        }
        let next_seq = self
            .atomic_u64(OFF_SND_WRITE_SEQ)
            .fetch_add(1, Ordering::Relaxed)
            + 1;
        let idx = ((next_seq - 1) as usize) % self.snd_count;
        let slot_off = self.snd_base + idx * (SLOT_HEADER_BYTES + self.snd_cap);
        let seq_atom = self.atomic_u64(slot_off);
        seq_atom.store(next_seq.wrapping_mul(2).wrapping_sub(1), Ordering::Release);
        fence(Ordering::SeqCst);
        // SAFETY: `byte_len <= self.snd_cap`, verified above.
        unsafe {
            let base = self.map.as_ptr().add(slot_off);
            write_u64(base, 8, meta.timestamp_ns as u64);
            write_u32(base, 16, meta.sample_rate);
            write_u32(base, 20, meta.channels);
            write_u32(base, 24, meta.frames);
            write_u32(base, 28, meta.len);
            std::ptr::copy_nonoverlapping(
                samples.as_ptr().cast::<u8>(),
                base.add(SLOT_HEADER_BYTES),
                byte_len,
            );
        }
        seq_atom.store(next_seq.wrapping_mul(2), Ordering::Release);
        true
    }

    /// Studio side: reads the next unread validated sound block.
    pub fn read_next_sound(&mut self) -> Option<OwnedSound> {
        let mut best: Option<(u64, usize)> = None;
        for idx in 0..self.snd_count {
            let slot_off = self.snd_base + idx * (SLOT_HEADER_BYTES + self.snd_cap);
            let s = self.atomic_u64(slot_off).load(Ordering::Acquire);
            if s == 0 || !s.is_multiple_of(2) {
                continue;
            }
            let seq = s / 2;
            if seq > self.last_snd_seq && best.is_none_or(|(b, _)| seq < b) {
                best = Some((seq, idx));
            }
        }
        let (seq, idx) = best?;
        if seq > self.last_snd_seq + 1 {
            let skipped = seq - self.last_snd_seq - 1;
            self.atomic_u64(OFF_SND_OVERRUNS)
                .fetch_add(skipped, Ordering::Relaxed);
        }
        let slot_off = self.snd_base + idx * (SLOT_HEADER_BYTES + self.snd_cap);
        let seq_atom = self.atomic_u64(slot_off);
        let before = seq_atom.load(Ordering::Acquire);
        if before != seq * 2 {
            return None;
        }
        // SAFETY: `slot_off + SLOT_HEADER_BYTES <= map.len()`.
        let raw = unsafe {
            let base = self.map.as_ptr().add(slot_off);
            RawSoundMeta {
                seq,
                timestamp_ns: read_u64(base, 8) as i64,
                sample_rate: read_u32(base, 16),
                channels: read_u32(base, 20),
                frames: read_u32(base, 24),
                len: read_u32(base, 28),
            }
        };
        let meta = validate_sound_meta(raw, self.snd_cap, self.last_snd_seq).ok()?;
        let sample_count = meta.len / 4;
        let mut samples = vec![0.0_f32; sample_count];
        // SAFETY: `meta.len <= self.snd_cap` and `meta.len == sample_count * 4`.
        unsafe {
            std::ptr::copy_nonoverlapping(
                self.map.as_ptr().add(slot_off + SLOT_HEADER_BYTES),
                samples.as_mut_ptr().cast::<u8>(),
                meta.len,
            );
        }
        fence(Ordering::Acquire);
        let after = seq_atom.load(Ordering::Acquire);
        if after != before {
            return None;
        }
        self.last_snd_seq = meta.seq;
        Some(OwnedSound { meta, samples })
    }

    fn atomic_u64(&self, offset: usize) -> &AtomicU64 {
        // SAFETY: caller passes 8-byte aligned offsets within `map.len()`.
        unsafe { &*(self.map.as_ptr().add(offset).cast::<AtomicU64>()) }
    }
}

unsafe fn write_u32(base: *mut u8, offset: usize, val: u32) {
    // SAFETY: caller guarantees `offset + 4` is in-bounds.
    unsafe {
        std::ptr::copy_nonoverlapping(val.to_le_bytes().as_ptr(), base.add(offset), 4);
    }
}

unsafe fn read_u32(base: *const u8, offset: usize) -> u32 {
    let mut b = [0u8; 4];
    // SAFETY: caller guarantees `offset + 4` is in-bounds.
    unsafe {
        std::ptr::copy_nonoverlapping(base.add(offset), b.as_mut_ptr(), 4);
    }
    u32::from_le_bytes(b)
}

unsafe fn write_u64(base: *mut u8, offset: usize, val: u64) {
    // SAFETY: caller guarantees `offset + 8` is in-bounds.
    unsafe {
        std::ptr::copy_nonoverlapping(val.to_le_bytes().as_ptr(), base.add(offset), 8);
    }
}

unsafe fn read_u64(base: *const u8, offset: usize) -> u64 {
    let mut b = [0u8; 8];
    // SAFETY: caller guarantees `offset + 8` is in-bounds.
    unsafe {
        std::ptr::copy_nonoverlapping(base.add(offset), b.as_mut_ptr(), 8);
    }
    u64::from_le_bytes(b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::validate::{ColorMatrix, ColorRange, PixelLayout};

    #[test]
    fn picture_and_sound_round_trip_and_overrun_is_counted() {
        let cap = 64 * 64 * 4;
        let mut studio = NdiSection::create(cap).expect("create");
        let helper = NdiSection::open(studio.name(), cap).expect("open");

        helper.beat_heartbeat();
        assert_eq!(studio.heartbeat(), 1);

        // Write 8 pictures into the 6-slot ring before studio reads: 2 overruns.
        let payload = vec![0xAB_u8; 16 * 16 * 4];
        for i in 1..=8_i64 {
            let meta = RawPictureMeta {
                seq: i as u64,
                timestamp_ns: i * 16_000_000,
                timecode_ns: i * 16_000_000,
                width: 16,
                height: 16,
                stride: 16 * 4,
                format: PixelLayout::Rgba8 as u32,
                matrix: ColorMatrix::Bt601 as u32,
                range: ColorRange::Full as u32,
                aspect_num: 1,
                aspect_den: 1,
                len: payload.len() as u32,
            };
            assert!(helper.write_picture(meta, &payload));
        }

        let first = studio.read_next_picture().expect("first");
        assert_eq!(first.meta.seq, 3);
        assert_eq!(studio.picture_overruns(), 2);
        assert_eq!(first.data.len(), payload.len());

        // Drain the remaining 5 pictures.
        for expected in 4..=8_u64 {
            let p = studio.read_next_picture().expect("next");
            assert_eq!(p.meta.seq, expected);
        }
        assert!(studio.read_next_picture().is_none());

        // Sound round trip.
        let samples = vec![0.25_f32; 960]; // 480 stereo frames
        let smeta = RawSoundMeta {
            seq: 1,
            timestamp_ns: 10_000_000,
            sample_rate: 48_000,
            channels: 2,
            frames: 480,
            len: (samples.len() * 4) as u32,
        };
        assert!(helper.write_sound(smeta, &samples));
        let got = studio.read_next_sound().expect("sound");
        assert_eq!(got.meta.sample_rate, 48_000);
        assert_eq!(got.meta.channels, 2);
        assert_eq!(got.samples, samples);
    }
}
