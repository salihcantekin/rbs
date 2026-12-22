//! Pure-Rust media-decode adapter for transparent MOV files (ADR-0280 decision 1,
//! `docs/specs/media-decode-port.md`): QuickTime Animation (`rle `, 24 and 32 bits)
//! and PNG (`png `) pictures with their alpha, and uncompressed PCM sound, on every
//! platform.
//!
//! # How a file is read
//!
//! - `open` reads the `moov` box once (at most 64 MiB) and keeps the first picture
//!   track's sample table and the first sound track's chunk table; sample data is read
//!   from the file when it is decoded, on the media worker.
//! - Every picture is straight-alpha sRGB `Rgba8` (`cpu-upload`), turned upright by the
//!   track header's matrix. Animation pictures are drawn over the previous one, so the
//!   decoder keeps a canvas and `seek` decodes forward from the sync picture at or
//!   before the cursor; a sample that changes nothing hands out the previous picture
//!   again without a copy. Every picture keeps its alpha, so `keep_alpha` opens like
//!   `open`.
//! - Sound is read a chunk at a time as interleaved `f32` at the track's rate; a
//!   compressed sound track is left out (`has_audio` false, one log line).
//! - Apple ProRes is refused with `CodecNotAvailable`, any other codec with
//!   `Unsupported`, so the platform adapters' errors still name what is missing.

#![forbid(unsafe_code)]

mod boxes;
mod pcm;
mod qtrle;

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::time::Duration;

use bytes::Bytes;
use rbs_core::capability::{CapabilitySet, CapabilityValue};
use rbs_core::registry::{AdapterFactory, AdapterId, ProbeError};
use rbs_media_decode::caps::PIXEL;
use rbs_media_decode::pixel::CPU_UPLOAD;
use rbs_media_decode::{
    DecodeError, DecodeTarget, InterleavedPcm, MAX_FRAME_BYTES, MediaDecoder, MediaDecoderFactory,
    Picture, PictureLayout, PictureSample, Rotation, SampleColor, SoundSample, frame_duration_rule,
    refuse_picture, rotate_rgba,
};

/// Adapter id.
pub const ADAPTER_ID: &str = "org.rbs.media-decode.mov";

/// The largest sound chunk read at once.
const MAX_SOUND_CHUNK: usize = 16 << 20;

/// The factory. Holds nothing.
#[derive(Debug, Default)]
pub struct MovFactory;

impl MovFactory {
    /// The factory. Does nothing until used.
    pub fn new() -> Self {
        Self
    }
}

impl AdapterFactory for MovFactory {
    fn id(&self) -> AdapterId {
        AdapterId::new(ADAPTER_ID)
    }

    fn display_name(&self) -> &str {
        "QuickTime Animation and PNG movies"
    }

    fn probe(&self) -> Result<CapabilitySet, ProbeError> {
        Ok(CapabilitySet::new().with(PIXEL, CapabilityValue::Set(vec![CPU_UPLOAD.to_owned()])))
    }
}

impl MediaDecoderFactory for MovFactory {
    fn open(&self, path: &Path) -> Result<Box<dyn MediaDecoder>, DecodeError> {
        Ok(Box::new(MovDecoder::open(path)?))
    }

    /// Plain Rust and files only: no thread affinity, and `open_for` opens the same
    /// decoder for every target.
    fn reusable_after_probe(&self) -> bool {
        true
    }

    /// Every picture keeps its alpha, so `keep_alpha` opens like `open` (ADR-0140
    /// decision 2): the default would refuse a file with alpha.
    fn open_for(
        &self,
        path: &Path,
        _target: &DecodeTarget,
    ) -> Result<Box<dyn MediaDecoder>, DecodeError> {
        self.open(path)
    }
}

/// The picture codecs this adapter plays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Codec {
    Animation,
    Png,
}

/// The codec of a sample description format, or the refusal for one this adapter
/// does not play.
fn codec(format: &[u8; 4], depth: u16) -> Result<Codec, DecodeError> {
    match format {
        b"rle " if depth == 24 || depth == 32 => Ok(Codec::Animation),
        b"rle " => Err(DecodeError::Unsupported(format!(
            "{depth}-bit QuickTime Animation"
        ))),
        b"png " => Ok(Codec::Png),
        b"ap4h" | b"ap4x" => Err(DecodeError::CodecNotAvailable("Apple ProRes 4444".into())),
        b"apch" | b"apcn" | b"apcs" | b"apco" => {
            Err(DecodeError::CodecNotAvailable("Apple ProRes 422".into()))
        }
        other => {
            let text: String = other
                .iter()
                .map(|&b| if b.is_ascii_graphic() { b as char } else { '?' })
                .collect();
            Err(DecodeError::Unsupported(format!(
                "{} video in a MOV file",
                text.trim_end_matches('?')
            )))
        }
    }
}

fn failed(e: impl std::fmt::Display) -> DecodeError {
    DecodeError::Failed(e.to_string())
}

/// The sound of a file: its chunks, layout and where the next read starts.
struct Sound {
    chunks: Vec<boxes::SoundChunk>,
    layout: pcm::Layout,
    next: usize,
    /// Frames to drop from the next chunk (a seek inside it).
    skip: u64,
}

/// A decoder over one file.
pub struct MovDecoder {
    file: File,
    codec: Codec,
    track: boxes::PictureTrack,
    /// The next picture sample to hand out.
    next: usize,
    /// Animation: the stored-orientation canvas pictures are drawn over.
    canvas: Vec<u8>,
    /// The last picture handed out, for a sample that changes nothing.
    last: Option<Bytes>,
    sample: Vec<u8>,
    turned: Vec<u8>,
    sound: Option<Sound>,
    alpha: bool,
    duration: Option<Duration>,
    nominal: Option<Duration>,
}

impl std::fmt::Debug for MovDecoder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MovDecoder")
            .field("codec", &self.codec)
            .field("width", &self.track.width)
            .field("height", &self.track.height)
            .field("next", &self.next)
            .finish_non_exhaustive()
    }
}

impl MovDecoder {
    /// Opens `path`: reads the tables, refuses what it does not play.
    pub fn open(path: &Path) -> Result<Self, DecodeError> {
        let mut file = File::open(path).map_err(failed)?;
        let Some(moov) = boxes::find_moov(&mut file)? else {
            return Err(DecodeError::Unsupported("not a MOV or MP4 file".into()));
        };
        let movie = boxes::movie(&moov)?;
        let Some(track) = movie.picture else {
            return Err(DecodeError::NoPicture);
        };
        let codec = codec(&track.format, track.depth)?;
        let (width, height) = (track.width, track.height);
        let rgba_len = (width as usize)
            .checked_mul(height as usize)
            .and_then(|n| n.checked_mul(4))
            .unwrap_or(usize::MAX);
        if refuse_picture(width, height, rgba_len).is_some() {
            return Err(DecodeError::Failed(
                "the picture must be at most 8192 pixels on a side".into(),
            ));
        }
        if track.samples.is_empty() {
            return Err(DecodeError::NoPicture);
        }
        let ticks = |t: u64| ticks_to_duration(t, track.timescale);
        let nominal = track
            .samples
            .first()
            .map(|s| ticks(u64::from(s.duration)))
            .filter(|d| !d.is_zero());
        let duration = Some(ticks(movie.picture_ticks)).filter(|d| !d.is_zero());
        let sound = movie.sound.and_then(|s| match pcm::layout(&s.entry) {
            Some(layout) => Some(Sound {
                chunks: s.chunks,
                layout,
                next: 0,
                skip: 0,
            }),
            None => {
                rbs_core::info!(
                    rbs_core::log::Area::Engine,
                    "MOV sound in {} format is not read; the file plays without sound",
                    String::from_utf8_lossy(&s.entry.format)
                );
                None
            }
        });
        let mut decoder = Self {
            file,
            codec,
            canvas: Vec::new(),
            last: None,
            sample: Vec::new(),
            turned: Vec::new(),
            next: 0,
            sound,
            alpha: false,
            duration,
            nominal,
            track,
        };
        decoder.alpha = decoder.signals_alpha()?;
        Ok(decoder)
    }

    /// Whether the picture stream has alpha (port invariant 13): 32-bit Animation, or
    /// a PNG track whose first picture has an alpha channel or `tRNS`.
    fn signals_alpha(&mut self) -> Result<bool, DecodeError> {
        match self.codec {
            Codec::Animation => Ok(self.track.depth == 32),
            Codec::Png => {
                self.read_sample(0)?;
                let reader = png::Decoder::new(std::io::Cursor::new(&self.sample))
                    .read_info()
                    .map_err(failed)?;
                let info = reader.info();
                Ok(matches!(
                    info.color_type,
                    png::ColorType::Rgba | png::ColorType::GrayscaleAlpha
                ) || info.trns.is_some())
            }
        }
    }

    fn read_sample(&mut self, index: usize) -> Result<(), DecodeError> {
        let s = self.track.samples[index];
        let size = s.size as usize;
        if size > MAX_FRAME_BYTES {
            return Err(DecodeError::Failed("a MOV picture is too large".into()));
        }
        self.sample.resize(size, 0);
        self.file.seek(SeekFrom::Start(s.offset)).map_err(failed)?;
        self.file.read_exact(&mut self.sample).map_err(failed)
    }

    fn rgba_len(&self) -> usize {
        self.track.width as usize * self.track.height as usize * 4
    }

    /// The canvas before any picture: transparent black, or opaque black at 24 bits.
    fn reset_canvas(&mut self) {
        self.canvas.clear();
        self.canvas.resize(self.rgba_len(), 0);
        if self.track.depth == 24 {
            for px in self.canvas.chunks_exact_mut(4) {
                px[3] = 255;
            }
        }
    }

    /// Applies Animation sample `index` to the canvas.
    fn apply(&mut self, index: usize) -> Result<(), DecodeError> {
        self.read_sample(index)?;
        self.apply_read()
    }

    /// Applies the sample just read to the canvas.
    fn apply_read(&mut self) -> Result<(), DecodeError> {
        if self.canvas.len() != self.rgba_len() {
            self.reset_canvas();
        }
        qtrle::apply(
            &self.sample,
            &mut self.canvas,
            self.track.width,
            self.track.height,
            self.track.depth,
        )
    }

    /// Decodes PNG sample `index` into straight-alpha `Rgba8`.
    fn decode_png(&mut self, index: usize) -> Result<Vec<u8>, DecodeError> {
        self.read_sample(index)?;
        let mut decoder = png::Decoder::new(std::io::Cursor::new(&self.sample));
        decoder.set_transformations(png::Transformations::normalize_to_color8());
        let mut reader = decoder.read_info().map_err(failed)?;
        let (w, h) = (reader.info().width, reader.info().height);
        if (w, h) != (self.track.width, self.track.height) {
            return Err(DecodeError::Failed(
                "a PNG picture's size differs from its track".into(),
            ));
        }
        let size = reader
            .output_buffer_size()
            .ok_or_else(|| DecodeError::Failed("the PNG picture is too large".into()))?;
        let mut buffer = vec![0; size];
        let out = reader.next_frame(&mut buffer).map_err(failed)?;
        let pixels = (w * h) as usize;
        let data = &buffer[..out.buffer_size()];
        let stride = out.line_size;
        let mut rgba = Vec::with_capacity(pixels * 4);
        for row in data.chunks(stride).take(h as usize) {
            match out.color_type {
                png::ColorType::Rgba => rgba.extend_from_slice(&row[..w as usize * 4]),
                png::ColorType::Rgb => {
                    for p in row[..w as usize * 3].chunks_exact(3) {
                        rgba.extend_from_slice(&[p[0], p[1], p[2], 255]);
                    }
                }
                png::ColorType::GrayscaleAlpha => {
                    for p in row[..w as usize * 2].chunks_exact(2) {
                        rgba.extend_from_slice(&[p[0], p[0], p[0], p[1]]);
                    }
                }
                png::ColorType::Grayscale => {
                    for &g in &row[..w as usize] {
                        rgba.extend_from_slice(&[g, g, g, 255]);
                    }
                }
                png::ColorType::Indexed => {
                    return Err(DecodeError::Failed("an unexpanded PNG palette".into()));
                }
            }
        }
        if rgba.len() != pixels * 4 {
            return Err(DecodeError::Failed("a PNG picture is cut short".into()));
        }
        Ok(rgba)
    }

    /// The upright `Bytes` of a stored-orientation picture.
    fn upright(&mut self, stored: &[u8]) -> Result<(Bytes, u32, u32), DecodeError> {
        let (w, h) = (self.track.width, self.track.height);
        if self.track.rotation == Rotation::None {
            return Ok((Bytes::copy_from_slice(stored), w, h));
        }
        let (uw, uh) = rotate_rgba(stored, w, h, self.track.rotation, &mut self.turned)
            .ok_or_else(|| DecodeError::Failed("a picture is cut short".into()))?;
        Ok((Bytes::from(std::mem::take(&mut self.turned)), uw, uh))
    }

    fn ticks(&self, t: u64) -> Duration {
        ticks_to_duration(t, self.track.timescale)
    }
}

fn ticks_to_duration(ticks: u64, timescale: u32) -> Duration {
    let scale = u128::from(timescale.max(1));
    let nanos = u128::from(ticks) * 1_000_000_000 / scale;
    Duration::from_nanos(u64::try_from(nanos).unwrap_or(u64::MAX))
}

impl MediaDecoder for MovDecoder {
    fn seek(&mut self, cursor: Duration) -> Result<(), DecodeError> {
        let samples = &self.track.samples;
        let at = u128::from(self.track.timescale) * cursor.as_nanos() / 1_000_000_000;
        let at = u64::try_from(at).unwrap_or(u64::MAX);
        // The picture that covers the cursor: the last that starts at or before it.
        let target = samples.partition_point(|s| s.start <= at).saturating_sub(1);
        if self.codec == Codec::Animation {
            // Decode forward from the sync picture at or before it, or from where the
            // decoder stands when that lies between the two.
            let sync = samples[..=target].iter().rposition(|s| s.sync).unwrap_or(0);
            let resume = self.next >= sync && self.next <= target;
            let from = if resume { self.next } else { sync };
            if !resume {
                self.reset_canvas();
            }
            for index in from..target {
                self.apply(index)?;
            }
            // `last` is the picture of the sample before `next`; it still is only when
            // nothing moved.
            if !(resume && from == target) {
                self.last = None;
            }
        }
        self.next = target;
        if let Some(sound) = &mut self.sound {
            let rate = u128::from(sound.layout.rate);
            let frame = u64::try_from(cursor.as_nanos() * rate / 1_000_000_000).unwrap_or(u64::MAX);
            let chunk = sound
                .chunks
                .partition_point(|c| c.first_frame <= frame)
                .saturating_sub(1);
            sound.next = chunk;
            sound.skip = sound
                .chunks
                .get(chunk)
                .map_or(0, |c| frame.saturating_sub(c.first_frame));
        }
        Ok(())
    }

    fn next_picture(&mut self) -> Result<Option<PictureSample>, DecodeError> {
        let index = self.next;
        let Some(&s) = self.track.samples.get(index) else {
            return Ok(None);
        };
        let (bytes, width, height) = match self.codec {
            Codec::Png => {
                let rgba = self.decode_png(index)?;
                self.upright(&rgba)?
            }
            Codec::Animation => {
                self.read_sample(index)?;
                match self.last.clone() {
                    Some(last) if qtrle::is_repeat(&self.sample) => {
                        let (w, h) = self
                            .track
                            .rotation
                            .upright(self.track.width, self.track.height);
                        (last, w, h)
                    }
                    _ => {
                        self.apply_read()?;
                        let canvas = std::mem::take(&mut self.canvas);
                        let result = self.upright(&canvas);
                        self.canvas = canvas;
                        result?
                    }
                }
            }
        };
        self.last = (self.codec == Codec::Animation).then(|| bytes.clone());
        self.next = index + 1;
        let stated = Some(self.ticks(u64::from(s.duration)));
        Ok(Some(PictureSample {
            pts: Some(self.ticks(s.start)),
            frame_duration: frame_duration_rule(stated, false, self.nominal),
            picture: Picture::shared(
                width,
                height,
                PictureLayout::Rgba8,
                SampleColor::Srgb,
                bytes,
            ),
        }))
    }

    fn next_sound(&mut self) -> Result<Option<SoundSample>, DecodeError> {
        let Some(sound) = &mut self.sound else {
            return Ok(None);
        };
        let Some(&chunk) = sound.chunks.get(sound.next) else {
            return Ok(None);
        };
        sound.next += 1;
        let skip = std::mem::take(&mut sound.skip).min(u64::from(chunk.frames));
        let frame_bytes = sound.layout.bytes_per_frame;
        let len = (chunk.frames as usize)
            .checked_mul(frame_bytes)
            .filter(|&n| n <= MAX_SOUND_CHUNK)
            .ok_or_else(|| DecodeError::Failed("a MOV sound chunk is too large".into()))?;
        let start = chunk.offset + skip * frame_bytes as u64;
        let len = len - skip as usize * frame_bytes;
        let mut data = vec![0u8; len];
        self.file.seek(SeekFrom::Start(start)).map_err(failed)?;
        self.file.read_exact(&mut data).map_err(failed)?;
        let mut samples =
            Vec::with_capacity(len / frame_bytes * usize::from(sound.layout.channels));
        pcm::convert(&sound.layout, &data, &mut samples);
        let first = chunk.first_frame + skip;
        let pts = Duration::from_nanos(
            u64::try_from(u128::from(first) * 1_000_000_000 / u128::from(sound.layout.rate))
                .unwrap_or(u64::MAX),
        );
        Ok(Some(SoundSample {
            pts: Some(pts),
            pcm: InterleavedPcm {
                sample_rate: sound.layout.rate,
                channels: sound.layout.channels,
                samples,
            },
        }))
    }

    fn has_audio(&self) -> bool {
        self.sound.is_some()
    }

    fn duration(&self) -> Option<Duration> {
        self.duration
    }

    fn has_alpha(&self) -> bool {
        self.alpha
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prores_is_named_and_other_codecs_are_unsupported() {
        assert_eq!(
            codec(b"ap4h", 32),
            Err(DecodeError::CodecNotAvailable("Apple ProRes 4444".into()))
        );
        assert!(matches!(
            codec(b"apcn", 24),
            Err(DecodeError::CodecNotAvailable(_))
        ));
        assert_eq!(
            codec(b"avc1", 24),
            Err(DecodeError::Unsupported("avc1 video in a MOV file".into()))
        );
        assert!(matches!(
            codec(b"rle ", 16),
            Err(DecodeError::Unsupported(_))
        ));
        assert_eq!(codec(b"rle ", 32), Ok(Codec::Animation));
        assert_eq!(codec(b"png ", 24), Ok(Codec::Png));
    }
}
