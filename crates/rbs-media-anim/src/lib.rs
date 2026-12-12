//! Animated pictures for the media-file source: GIF, APNG and animated WebP, decoded in
//! pure Rust on every platform (ADR-0108 decision 4, port spec `media-decode-port.md`).
//!
//! - Wraps the `gif`, `png` and `image-webp` crates (MIT or Apache-2.0). No FFmpeg, no
//!   platform API, no `unsafe`.
//! - Pixel capability `cpu-upload`: every picture is a full straight-alpha sRGB `Rgba8`
//!   frame in system memory (decision 6), composed on the decoder's canvas from the
//!   file's sub-frames with their disposal and blend rules.
//! - Timestamps are the sums of the stated frame delays. The frame-duration rule of
//!   decision 4 applies: a delay of 10 ms or less reads as 100 ms.
//! - A picture file that does not animate (a plain PNG, GIF or WebP) is one picture
//!   with no duration: the source shows it and holds it.
//! - `seek` opens the file again and composes forward to the frame that covers the
//!   cursor; animations have no keyframes.
//! - Kept frames (ADR-0218 decision 2): while a pass from the first frame stays within
//!   [`KEEP_BUDGET`], every composed frame is kept as shared `Bytes` and handed out as
//!   [`Picture::shared`]. Once that pass ends with every frame kept, the file decoder
//!   is dropped and later passes and seeks read the kept frames: no file read, decode,
//!   allocation or copy. Over the budget nothing is kept and every pass decodes.
//! - There is no sound: `has_audio` is false and the source's sound node is silent.
//!
//! Limitations: the loop count in the file is ignored (the source's `loop` decides).
//! A GIF or APNG duration is read from the frame headers at open; an animated WebP
//! states it with `loop_duration`, without the 100 ms rule.

#![forbid(unsafe_code)]

use std::fs::File;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::time::Duration;

use bytes::Bytes;
use rbs_core::capability::{CapabilitySet, CapabilityValue};
use rbs_core::registry::{AdapterFactory, AdapterId, ProbeError};
use rbs_media_decode::caps::PIXEL;
use rbs_media_decode::pixel::CPU_UPLOAD;
use rbs_media_decode::{
    DecodeError, DecodeTarget, MediaDecoder, MediaDecoderFactory, Picture, PictureLayout,
    PictureSample, SampleColor, SoundSample, frame_duration_rule, refuse_picture,
};

/// The adapter id.
pub const ADAPTER_ID: &str = "org.rbs.media-decode.anim";

/// The factory: probes to `cpu-upload` on every platform.
#[derive(Debug, Default)]
pub struct AnimFactory;

impl AnimFactory {
    /// A factory; it holds no state.
    pub fn new() -> Self {
        Self
    }
}

impl AdapterFactory for AnimFactory {
    fn id(&self) -> AdapterId {
        AdapterId::new(ADAPTER_ID)
    }

    fn display_name(&self) -> &str {
        "Animated pictures (GIF, APNG, WebP)"
    }

    fn probe(&self) -> Result<CapabilitySet, ProbeError> {
        Ok(CapabilitySet::new().with(PIXEL, CapabilityValue::Set(vec![CPU_UPLOAD.to_owned()])))
    }
}

impl MediaDecoderFactory for AnimFactory {
    fn open(&self, path: &Path) -> Result<Box<dyn MediaDecoder>, DecodeError> {
        Ok(Box::new(AnimDecoder::open(path)?))
    }

    /// Plain Rust and files only: no thread affinity.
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

/// The three containers, told apart by their first bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Gif,
    Png,
    Webp,
}

fn sniff(head: &[u8]) -> Option<Kind> {
    if head.starts_with(b"GIF87a") || head.starts_with(b"GIF89a") {
        Some(Kind::Gif)
    } else if head.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        Some(Kind::Png)
    } else if head.len() >= 12 && &head[..4] == b"RIFF" && &head[8..12] == b"WEBP" {
        Some(Kind::Webp)
    } else {
        None
    }
}

fn failed(e: impl std::fmt::Display) -> DecodeError {
    DecodeError::Failed(e.to_string())
}

/// One composed frame: the full canvas and how long it shows.
struct Composed {
    rgba: Vec<u8>,
    delay: Duration,
}

/// Most bytes of composed frames one decoder keeps for later passes (ADR-0218
/// decision 4): 16 frames of 1080p, 240 frames of 480x270.
pub const KEEP_BUDGET: usize = 64 << 20;

/// A kept frame: its start in the file, how long it shows, and its pixels.
struct Kept {
    pts: Duration,
    delay: Duration,
    rgba: Bytes,
}

/// Pixels of one picture handed out: a buffer of its own, or a kept frame.
enum Pixels {
    Owned(Vec<u8>),
    Shared(Bytes),
}

/// One picture read from the file or from the kept frames.
struct Out {
    pts: Duration,
    delay: Duration,
    pixels: Pixels,
}

/// The decoder of one file.
pub struct AnimDecoder {
    path: PathBuf,
    kind: Kind,
    width: u32,
    height: u32,
    duration: Option<Duration>,
    /// The file signals transparency ([`Frames::signals_alpha`]), read once at open.
    alpha: bool,
    /// The file decoder, giving frame [`Self::reader_at`] next; `None` when closed.
    reader: Option<Frames>,
    /// Index of the frame `reader` gives next.
    reader_at: usize,
    /// Presentation time of the frame `reader` gives next.
    reader_pts: Duration,
    /// Frames kept from frame 0 on, in order, when the whole animation fits the
    /// budget (decided at open, ADR-0218); `None` when it does not.
    kept: Option<Vec<Kept>>,
    /// Every frame is in `kept`: the file is no longer read.
    complete: bool,
    /// Index of the frame the next `next_picture` gives.
    next: usize,
    /// A frame read ahead by `seek` that covers the cursor, without kept frames.
    pending: Option<Out>,
    /// Most frames kept: the count the headers state.
    keep_limit: usize,
}

impl AnimDecoder {
    /// Opens `path` (already accepted as a local regular file by the host).
    pub fn open(path: &Path) -> Result<Self, DecodeError> {
        Self::open_with_budget(path, KEEP_BUDGET)
    }

    /// Opens `path` keeping at most `budget` bytes of frames (capped at
    /// [`KEEP_BUDGET`]); tests use a small budget to cross it with small fixtures.
    pub fn open_with_budget(path: &Path, budget: usize) -> Result<Self, DecodeError> {
        let mut head = [0u8; 12];
        let mut file = File::open(path).map_err(failed)?;
        let read = read_head(&mut file, &mut head)?;
        let kind = sniff(&head[..read])
            .ok_or_else(|| DecodeError::Unsupported("not a GIF, PNG or WebP file".into()))?;
        let frames = Frames::open(path, kind)?;
        let (width, height) = frames.size();
        let alpha = frames.signals_alpha();
        if let Some(refused) = refuse_picture(width, height, rgba_len(width, height)) {
            return Err(DecodeError::Failed(format!(
                "the picture must be {}",
                refused.expected()
            )));
        }
        let (duration, count) = match kind {
            Kind::Gif => gif_duration(path)?,
            Kind::Png => png_duration(path)?,
            Kind::Webp if frames.is_animated_webp() => webp_duration(path)?,
            Kind::Webp => (None, 1),
        };
        // The frame count and size are known here, so an animation over the budget
        // never keeps a frame it would throw away.
        // Each kept frame also costs its record; the APNG count is the file's own word,
        // so a crafted count cannot reserve more than the budget either.
        let per_frame = rgba_len(width, height).saturating_add(std::mem::size_of::<Kept>());
        let fits = count.max(1).saturating_mul(per_frame) <= budget.min(KEEP_BUDGET);
        Ok(Self {
            path: path.to_owned(),
            kind,
            width,
            height,
            duration,
            alpha,
            reader: Some(frames),
            reader_at: 0,
            reader_pts: Duration::ZERO,
            kept: fits.then(|| Vec::with_capacity(count.min(256))),
            complete: false,
            next: 0,
            pending: None,
            keep_limit: count.max(1),
        })
    }

    /// Whether every frame is kept and the file is no longer read (ADR-0218).
    pub fn keeps_every_frame(&self) -> bool {
        self.complete
    }

    /// Kept frames so far (0 when the animation is over the budget).
    pub fn kept_frames(&self) -> usize {
        self.kept.as_ref().map_or(0, Vec::len)
    }

    fn sample(&self, out: Out) -> PictureSample {
        // A still has no duration: the source holds it.
        let frame_duration = self.duration.map(|_| out.delay);
        let picture = match out.pixels {
            Pixels::Owned(rgba) => Picture::system(
                self.width,
                self.height,
                PictureLayout::Rgba8,
                SampleColor::Srgb,
                rgba,
            ),
            Pixels::Shared(rgba) => Picture::shared(
                self.width,
                self.height,
                PictureLayout::Rgba8,
                SampleColor::Srgb,
                rgba,
            ),
        };
        PictureSample {
            pts: Some(out.pts),
            frame_duration,
            picture,
        }
    }

    /// Reopens the file at frame 0.
    fn reopen(&mut self) -> Result<(), DecodeError> {
        self.reader = Some(Frames::open(&self.path, self.kind)?);
        self.reader_at = 0;
        self.reader_pts = Duration::ZERO;
        Ok(())
    }

    /// Decodes the reader's next frame; `None` at the end of the file.
    fn decode(&mut self) -> Result<Option<(Duration, Composed)>, DecodeError> {
        let Some(reader) = self.reader.as_mut() else {
            return Ok(None);
        };
        let Some(frame) = reader.next(self.width, self.height)? else {
            return Ok(None);
        };
        let pts = self.reader_pts;
        self.reader_pts = pts + frame.delay;
        self.reader_at += 1;
        Ok(Some((pts, frame)))
    }

    /// Frame `self.next`, from the kept frames or decoded (and kept) from the file.
    fn read(&mut self) -> Result<Option<Out>, DecodeError> {
        let Some(kept) = self.kept.as_mut() else {
            // Over the budget: the reader gives every frame in order.
            return Ok(self.decode()?.map(|(pts, frame)| Out {
                pts,
                delay: frame.delay,
                pixels: Pixels::Owned(frame.rgba),
            }));
        };
        if let Some(frame) = kept.get(self.next) {
            self.next += 1;
            return Ok(Some(Out {
                pts: frame.pts,
                delay: frame.delay,
                pixels: Pixels::Shared(frame.rgba.clone()),
            }));
        }
        if self.complete {
            return Ok(None);
        }
        // The next frame is the first one not kept yet. A reader elsewhere (a seek
        // went back into the kept frames) composes forward again from frame 0.
        let wanted = kept.len();
        if self.reader.is_none() || self.reader_at > wanted {
            self.reopen()?;
        }
        while self.reader_at < wanted {
            if self.decode()?.is_none() {
                return Err(DecodeError::Failed(
                    "the file changed while it was open".into(),
                ));
            }
        }
        let Some((pts, frame)) = self.decode()? else {
            // The end of the file: every frame is kept, the file is closed.
            self.complete = true;
            self.reader = None;
            return Ok(None);
        };
        if wanted >= self.keep_limit {
            // More frames than the headers said: stop keeping, decode every pass.
            self.kept = None;
            return Ok(Some(Out {
                pts,
                delay: frame.delay,
                pixels: Pixels::Owned(frame.rgba),
            }));
        }
        let rgba = Bytes::from(frame.rgba);
        if let Some(kept) = self.kept.as_mut() {
            kept.push(Kept {
                pts,
                delay: frame.delay,
                rgba: rgba.clone(),
            });
        }
        self.next += 1;
        Ok(Some(Out {
            pts,
            delay: frame.delay,
            pixels: Pixels::Shared(rgba),
        }))
    }
}

fn read_head(file: &mut File, head: &mut [u8]) -> Result<usize, DecodeError> {
    let mut read = 0;
    while read < head.len() {
        match file.read(&mut head[read..]).map_err(failed)? {
            0 => break,
            n => read += n,
        }
    }
    Ok(read)
}

fn rgba_len(width: u32, height: u32) -> usize {
    (width as usize)
        .saturating_mul(height as usize)
        .saturating_mul(4)
}

/// A stated delay after the 100 ms rule (ADR-0108 decision 4).
fn delay_rule(stated: Duration) -> Duration {
    frame_duration_rule(Some(stated), true, None).unwrap_or(stated)
}

impl MediaDecoder for AnimDecoder {
    fn seek(&mut self, cursor: Duration) -> Result<(), DecodeError> {
        self.pending = None;
        let start = cursor.is_zero() || self.duration.is_none();
        let Some(kept) = self.kept.as_ref() else {
            // Over the budget: no keyframes, so compose forward from frame 0 to the
            // frame that covers the cursor.
            self.reopen()?;
            if start {
                return Ok(());
            }
            while let Some(out) = self.read()? {
                if out.pts + out.delay > cursor {
                    self.pending = Some(out);
                    break;
                }
            }
            return Ok(());
        };
        if start {
            self.next = 0;
            return Ok(());
        }
        // A kept frame that covers the cursor, else read on (keeping) until one does.
        if let Some(index) = kept.iter().position(|k| k.pts + k.delay > cursor) {
            self.next = index;
            return Ok(());
        }
        self.next = kept.len();
        while let Some(out) = self.read()? {
            if out.pts + out.delay > cursor {
                if self.kept.is_some() {
                    // Kept: the next read gives it again from the kept frames.
                    self.next -= 1;
                } else {
                    // Keeping stopped on this frame (more frames than the headers
                    // said): it is not kept, so hold it for the next read.
                    self.pending = Some(out);
                }
                return Ok(());
            }
        }
        Ok(())
    }

    fn next_picture(&mut self) -> Result<Option<PictureSample>, DecodeError> {
        if let Some(out) = self.pending.take() {
            return Ok(Some(self.sample(out)));
        }
        Ok(self.read()?.map(|out| self.sample(out)))
    }

    fn next_sound(&mut self) -> Result<Option<SoundSample>, DecodeError> {
        Ok(None)
    }

    fn has_audio(&self) -> bool {
        false
    }

    /// Every picture is straight-alpha `Rgba8` with the alpha kept, so `keep_alpha`
    /// needs nothing more (ADR-0140 decision 2) and the default `open_for` is replaced.
    fn has_alpha(&self) -> bool {
        self.alpha
    }

    fn duration(&self) -> Option<Duration> {
        self.duration
    }
}

/// A format's decoder and the canvas it composes on.
enum Frames {
    Gif(Box<GifFrames>),
    Png(Box<PngFrames>),
    Webp(Box<WebpFrames>),
}

impl Frames {
    fn open(path: &Path, kind: Kind) -> Result<Self, DecodeError> {
        let reader = BufReader::new(File::open(path).map_err(failed)?);
        Ok(match kind {
            Kind::Gif => Frames::Gif(Box::new(GifFrames::new(reader)?)),
            Kind::Png => Frames::Png(Box::new(PngFrames::new(reader)?)),
            Kind::Webp => Frames::Webp(Box::new(WebpFrames::new(reader)?)),
        })
    }

    fn size(&self) -> (u32, u32) {
        match self {
            Frames::Gif(f) => (f.width, f.height),
            Frames::Png(f) => (f.width, f.height),
            Frames::Webp(f) => f.decoder.dimensions(),
        }
    }

    /// Whether the file signals transparency in its headers (port invariant 13):
    /// a PNG colour type with alpha or a `tRNS` chunk, a WebP alpha flag. A GIF names
    /// its transparent index per frame only, so it answers false.
    fn signals_alpha(&self) -> bool {
        match self {
            Frames::Gif(_) => false,
            Frames::Png(f) => {
                let info = f.reader.info();
                matches!(
                    info.color_type,
                    png::ColorType::Rgba | png::ColorType::GrayscaleAlpha
                ) || info.trns.is_some()
            }
            Frames::Webp(f) => f.decoder.has_alpha(),
        }
    }

    fn is_animated_webp(&self) -> bool {
        matches!(self, Frames::Webp(f) if f.decoder.is_animated())
    }

    fn next(&mut self, width: u32, height: u32) -> Result<Option<Composed>, DecodeError> {
        match self {
            Frames::Gif(f) => f.next(),
            Frames::Png(f) => f.next(),
            Frames::Webp(f) => f.next(width, height),
        }
    }
}

// ---- GIF ----

struct GifFrames {
    decoder: gif::Decoder<BufReader<File>>,
    width: u32,
    height: u32,
    canvas: Vec<u8>,
    /// Receives the next snapshot, then becomes the canvas after the swap.
    spare: Vec<u8>,
    /// What the previous frame asks to be done before the next one is drawn.
    dispose: Option<(gif::DisposalMethod, Rect, Option<Vec<u8>>)>,
}

#[derive(Debug, Clone, Copy)]
struct Rect {
    left: u32,
    top: u32,
    width: u32,
    height: u32,
}

impl GifFrames {
    fn new(reader: BufReader<File>) -> Result<Self, DecodeError> {
        let mut options = gif::DecodeOptions::new();
        options.set_color_output(gif::ColorOutput::RGBA);
        let decoder = options.read_info(reader).map_err(failed)?;
        let (width, height) = (u32::from(decoder.width()), u32::from(decoder.height()));
        if refuse_picture(width, height, rgba_len(width, height)).is_some() {
            return Err(DecodeError::Failed(
                "the picture must be at most 8192 pixels on a side".into(),
            ));
        }
        Ok(Self {
            decoder,
            width,
            height,
            canvas: vec![0; rgba_len(width, height)],
            spare: Vec::new(),
            dispose: None,
        })
    }

    fn next(&mut self) -> Result<Option<Composed>, DecodeError> {
        if let Some((method, rect, saved)) = self.dispose.take() {
            match method {
                gif::DisposalMethod::Background => {
                    clear_rect(&mut self.canvas, self.width, self.height, rect);
                }
                gif::DisposalMethod::Previous => {
                    if let Some(saved) = saved {
                        put_rect(&mut self.canvas, self.width, self.height, rect, &saved);
                    }
                }
                _ => {}
            }
        }
        let Some(frame) = self.decoder.read_next_frame().map_err(failed)? else {
            return Ok(None);
        };
        let rect = Rect {
            left: u32::from(frame.left),
            top: u32::from(frame.top),
            width: u32::from(frame.width),
            height: u32::from(frame.height),
        };
        let saved = (frame.dispose == gif::DisposalMethod::Previous)
            .then(|| get_rect(&self.canvas, self.width, self.height, rect));
        // A transparent GIF pixel leaves the canvas as it is.
        blend_rect(
            &mut self.canvas,
            self.width,
            self.height,
            rect,
            &frame.buffer,
            true,
        );
        self.dispose = Some((frame.dispose, rect, saved));
        let delay = delay_rule(Duration::from_millis(u64::from(frame.delay) * 10));
        // Disposal of this frame runs on `canvas` when the next one is drawn, so the
        // caller gets a separate buffer. The worker takes it without copying again.
        Ok(Some(Composed {
            rgba: snapshot(&mut self.canvas, &mut self.spare),
            delay,
        }))
    }
}

/// The length after the 100 ms rule (`None` for a still) and the frame count.
fn gif_duration(path: &Path) -> Result<(Option<Duration>, usize), DecodeError> {
    let reader = BufReader::new(File::open(path).map_err(failed)?);
    let mut options = gif::DecodeOptions::new();
    options.skip_frame_decoding(true);
    let mut decoder = options.read_info(reader).map_err(failed)?;
    let mut total = Duration::ZERO;
    let mut frames = 0u32;
    while let Some(frame) = decoder.read_next_frame().map_err(failed)? {
        total += delay_rule(Duration::from_millis(u64::from(frame.delay) * 10));
        frames += 1;
    }
    Ok(((frames > 1).then_some(total), frames as usize))
}

// ---- APNG ----

struct PngFrames {
    reader: png::Reader<BufReader<File>>,
    width: u32,
    height: u32,
    canvas: Vec<u8>,
    /// Receives the next snapshot, then becomes the canvas after the swap.
    spare: Vec<u8>,
    /// The decoded sub-frame, in the output colour type.
    buffer: Vec<u8>,
    /// The sub-frame converted to `Rgba8`.
    rgba: Vec<u8>,
    animated: bool,
    /// The default image is not part of the animation and is skipped once.
    skip_default: bool,
    done: bool,
    dispose: Option<(png::DisposeOp, Rect, Option<Vec<u8>>)>,
}

impl PngFrames {
    fn new(reader: BufReader<File>) -> Result<Self, DecodeError> {
        let mut decoder = png::Decoder::new(reader);
        decoder.set_transformations(png::Transformations::normalize_to_color8());
        let reader = decoder.read_info().map_err(failed)?;
        let info = reader.info();
        let (width, height) = (info.width, info.height);
        if refuse_picture(width, height, rgba_len(width, height)).is_some() {
            return Err(DecodeError::Failed(
                "the picture must be at most 8192 pixels on a side".into(),
            ));
        }
        let animated = info.animation_control.is_some_and(|a| a.num_frames > 0);
        let skip_default = animated && info.frame_control.is_none();
        let size = reader
            .output_buffer_size()
            .ok_or_else(|| DecodeError::Failed("the PNG is too large".into()))?;
        Ok(Self {
            reader,
            width,
            height,
            canvas: vec![0; rgba_len(width, height)],
            spare: Vec::new(),
            buffer: vec![0; size],
            rgba: Vec::new(),
            animated,
            skip_default,
            done: false,
            dispose: None,
        })
    }

    /// Decodes the next sub-frame into `rgba`; `None` at the end.
    fn read(&mut self) -> Result<Option<png::OutputInfo>, DecodeError> {
        if self.done {
            return Ok(None);
        }
        match self.reader.next_frame(&mut self.buffer) {
            Ok(out) => {
                let (color, _) = self.reader.output_color_type();
                to_rgba(color, &self.buffer[..out.buffer_size()], &mut self.rgba)?;
                Ok(Some(out))
            }
            Err(png::DecodingError::Parameter(_)) => {
                // Polled after the last frame.
                self.done = true;
                Ok(None)
            }
            Err(e) => Err(failed(e)),
        }
    }

    fn next(&mut self) -> Result<Option<Composed>, DecodeError> {
        if !self.animated {
            // One picture, shown and held.
            let Some(out) = self.read()? else {
                return Ok(None);
            };
            self.done = true;
            let rect = Rect {
                left: 0,
                top: 0,
                width: out.width,
                height: out.height,
            };
            put_rect(&mut self.canvas, self.width, self.height, rect, &self.rgba);
            // One picture: nothing composites on top of this canvas.
            return Ok(Some(Composed {
                rgba: std::mem::take(&mut self.canvas),
                delay: Duration::ZERO,
            }));
        }
        if std::mem::take(&mut self.skip_default) && self.read()?.is_none() {
            return Ok(None);
        }
        if let Some((op, rect, saved)) = self.dispose.take() {
            match op {
                png::DisposeOp::Background => {
                    clear_rect(&mut self.canvas, self.width, self.height, rect)
                }
                png::DisposeOp::Previous => {
                    if let Some(saved) = saved {
                        put_rect(&mut self.canvas, self.width, self.height, rect, &saved);
                    }
                }
                png::DisposeOp::None => {}
            }
        }
        if self.read()?.is_none() {
            return Ok(None);
        }
        let Some(fc) = self.reader.info().frame_control else {
            return Err(DecodeError::Failed(
                "an APNG frame has no frame control".into(),
            ));
        };
        let rect = Rect {
            left: fc.x_offset,
            top: fc.y_offset,
            width: fc.width,
            height: fc.height,
        };
        let saved = (fc.dispose_op == png::DisposeOp::Previous)
            .then(|| get_rect(&self.canvas, self.width, self.height, rect));
        match fc.blend_op {
            png::BlendOp::Source => {
                put_rect(&mut self.canvas, self.width, self.height, rect, &self.rgba)
            }
            png::BlendOp::Over => {
                over_rect(&mut self.canvas, self.width, self.height, rect, &self.rgba)
            }
        }
        self.dispose = Some((fc.dispose_op, rect, saved));
        // Disposal of this frame runs on `canvas` when the next one is drawn, so the
        // caller gets a separate buffer. The worker takes it without copying again.
        Ok(Some(Composed {
            rgba: snapshot(&mut self.canvas, &mut self.spare),
            delay: delay_rule(apng_delay(&fc)),
        }))
    }
}

fn apng_delay(fc: &png::FrameControl) -> Duration {
    // A denominator of 0 means 100 (the APNG specification).
    let den = if fc.delay_den == 0 {
        100
    } else {
        u64::from(fc.delay_den)
    };
    Duration::from_nanos(u64::from(fc.delay_num).saturating_mul(1_000_000_000) / den)
}

/// The length after the 100 ms rule (`None` for a still) and the frame count.
fn png_duration(path: &Path) -> Result<(Option<Duration>, usize), DecodeError> {
    let reader = BufReader::new(File::open(path).map_err(failed)?);
    let mut reader = png::Decoder::new(reader).read_info().map_err(failed)?;
    let Some(actl) = reader.info().animation_control else {
        return Ok((None, 1));
    };
    if actl.num_frames == 0 {
        return Ok((None, 1));
    }
    let mut total = Duration::ZERO;
    if let Some(fc) = reader.info().frame_control {
        total += delay_rule(apng_delay(&fc));
    }
    // The headers of the other frames, without decoding them.
    while let Ok(fc) = reader.next_frame_info() {
        total += delay_rule(apng_delay(fc));
    }
    Ok((Some(total), actl.num_frames as usize))
}

// ---- WebP ----

struct WebpFrames {
    decoder: image_webp::WebPDecoder<BufReader<File>>,
    /// What `read_frame` fills. The decoder keeps its own canvas and copies into this.
    buffer: Vec<u8>,
    /// Swapped in so the next read has a buffer after this one is published.
    spare: Vec<u8>,
    done: bool,
}

impl WebpFrames {
    fn new(reader: BufReader<File>) -> Result<Self, DecodeError> {
        let decoder = image_webp::WebPDecoder::new(reader).map_err(failed)?;
        let (width, height) = decoder.dimensions();
        if refuse_picture(width, height, rgba_len(width, height)).is_some() {
            return Err(DecodeError::Failed(
                "the picture must be at most 8192 pixels on a side".into(),
            ));
        }
        let size = decoder
            .output_buffer_size()
            .ok_or_else(|| DecodeError::Failed("the WebP is too large".into()))?;
        Ok(Self {
            decoder,
            buffer: vec![0; size],
            spare: Vec::new(),
            done: false,
        })
    }

    fn next(&mut self, width: u32, height: u32) -> Result<Option<Composed>, DecodeError> {
        if self.done {
            return Ok(None);
        }
        let delay = if self.decoder.is_animated() {
            match self.decoder.read_frame(&mut self.buffer) {
                Ok(ms) => delay_rule(Duration::from_millis(u64::from(ms))),
                Err(image_webp::DecodingError::NoMoreFrames) => {
                    self.done = true;
                    return Ok(None);
                }
                Err(e) => return Err(failed(e)),
            }
        } else {
            self.decoder.read_image(&mut self.buffer).map_err(failed)?;
            self.done = true;
            Duration::ZERO
        };
        let rgba = self.publish_frame(width, height);
        Ok(Some(Composed { rgba, delay }))
    }

    /// The frame `read_frame` just wrote, as straight-alpha `Rgba8`.
    ///
    /// An alpha frame is that buffer itself: the decoder's canvas stays inside the
    /// decoder, so publishing this buffer does not share it with the next frame.
    /// A frame without alpha is expanded from RGB. The buffer stays for that expansion
    /// and for the next read.
    fn publish_frame(&mut self, width: u32, height: u32) -> Vec<u8> {
        if !self.decoder.has_alpha() {
            let mut rgba = Vec::with_capacity(rgba_len(width, height));
            for px in self.buffer.chunks_exact(3) {
                rgba.extend_from_slice(&[px[0], px[1], px[2], 255]);
            }
            return rgba;
        }
        if self.done {
            return std::mem::take(&mut self.buffer);
        }
        if self.spare.len() != self.buffer.len() {
            self.spare.resize(self.buffer.len(), 0);
        }
        std::mem::swap(&mut self.buffer, &mut self.spare);
        std::mem::take(&mut self.spare)
    }
}

/// Sums the ANMF frame delays after the 100 ms rule, reading only chunk headers
/// (the decoder's `loop_duration` skips the rule).
/// The length after the 100 ms rule and the frame count.
fn webp_duration(path: &Path) -> Result<(Option<Duration>, usize), DecodeError> {
    let mut reader = BufReader::new(File::open(path).map_err(failed)?);
    let mut riff = [0u8; 12];
    reader.read_exact(&mut riff).map_err(failed)?;
    let mut total = Duration::ZERO;
    let mut frames = 0usize;
    loop {
        let mut head = [0u8; 8];
        match reader.read_exact(&mut head) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(failed(e)),
        }
        let size = u64::from(u32::from_le_bytes([head[4], head[5], head[6], head[7]]));
        let padded = size + (size & 1);
        let mut skip = padded;
        if &head[..4] == b"ANMF" && size >= 16 {
            let mut info = [0u8; 16];
            reader.read_exact(&mut info).map_err(failed)?;
            let ms = u32::from_le_bytes([info[12], info[13], info[14], 0]);
            total += delay_rule(Duration::from_millis(u64::from(ms)));
            frames += 1;
            skip -= 16;
        }
        std::io::copy(&mut (&mut reader).take(skip), &mut std::io::sink()).map_err(failed)?;
    }
    Ok(((frames > 0).then_some(total), frames))
}

// ---- Canvas helpers ----

/// Publishes a snapshot of `canvas` and leaves the same pixels in `canvas`.
///
/// The next frame's disposal writes `canvas`. The returned buffer is the previous
/// canvas allocation; `spare` (a copy) becomes the canvas. The caller and the next
/// frame do not share one buffer.
fn snapshot(canvas: &mut Vec<u8>, spare: &mut Vec<u8>) -> Vec<u8> {
    if spare.len() != canvas.len() {
        spare.resize(canvas.len(), 0);
    }
    spare.copy_from_slice(canvas);
    std::mem::swap(canvas, spare);
    std::mem::take(spare)
}

/// Converts 8-bit PNG output of `color` to `Rgba8`.
fn to_rgba(color: png::ColorType, src: &[u8], out: &mut Vec<u8>) -> Result<(), DecodeError> {
    out.clear();
    match color {
        png::ColorType::Rgba => out.extend_from_slice(src),
        png::ColorType::Rgb => {
            for px in src.chunks_exact(3) {
                out.extend_from_slice(&[px[0], px[1], px[2], 255]);
            }
        }
        png::ColorType::GrayscaleAlpha => {
            for px in src.chunks_exact(2) {
                out.extend_from_slice(&[px[0], px[0], px[0], px[1]]);
            }
        }
        png::ColorType::Grayscale => {
            for &g in src {
                out.extend_from_slice(&[g, g, g, 255]);
            }
        }
        png::ColorType::Indexed => {
            return Err(DecodeError::Unsupported(
                "an indexed PNG that was not expanded".into(),
            ));
        }
    }
    Ok(())
}

/// The part of `rect` inside the canvas, as row ranges: (canvas start, source start,
/// bytes per row) for each row.
fn rows(width: u32, height: u32, rect: Rect) -> impl Iterator<Item = (usize, usize, usize)> {
    let x0 = rect.left.min(width);
    let x1 = rect.left.saturating_add(rect.width).min(width);
    let y0 = rect.top.min(height);
    let y1 = rect.top.saturating_add(rect.height).min(height);
    let cols = (x1 - x0) as usize * 4;
    (y0..y1).map(move |y| {
        let canvas = ((y as usize) * width as usize + x0 as usize) * 4;
        let source =
            (((y - rect.top) as usize) * rect.width as usize + (x0 - rect.left) as usize) * 4;
        (canvas, source, cols)
    })
}

fn clear_rect(canvas: &mut [u8], width: u32, height: u32, rect: Rect) {
    for (c, _, n) in rows(width, height, rect) {
        canvas[c..c + n].fill(0);
    }
}

fn get_rect(canvas: &[u8], width: u32, height: u32, rect: Rect) -> Vec<u8> {
    let mut out = vec![0; rgba_len(rect.width, rect.height)];
    for (c, s, n) in rows(width, height, rect) {
        out[s..s + n].copy_from_slice(&canvas[c..c + n]);
    }
    out
}

fn put_rect(canvas: &mut [u8], width: u32, height: u32, rect: Rect, src: &[u8]) {
    for (c, s, n) in rows(width, height, rect) {
        if let Some(from) = src.get(s..s + n) {
            canvas[c..c + n].copy_from_slice(from);
        }
    }
}

/// GIF: a pixel with alpha 0 keeps the canvas pixel; any other replaces it.
fn blend_rect(canvas: &mut [u8], width: u32, height: u32, rect: Rect, src: &[u8], keyed: bool) {
    for (c, s, n) in rows(width, height, rect) {
        let Some(from) = src.get(s..s + n) else {
            continue;
        };
        for (dst, px) in canvas[c..c + n]
            .chunks_exact_mut(4)
            .zip(from.chunks_exact(4))
        {
            if !keyed || px[3] != 0 {
                dst.copy_from_slice(px);
            }
        }
    }
}

/// APNG `OVER`: straight-alpha source over straight-alpha canvas.
fn over_rect(canvas: &mut [u8], width: u32, height: u32, rect: Rect, src: &[u8]) {
    for (c, s, n) in rows(width, height, rect) {
        let Some(from) = src.get(s..s + n) else {
            continue;
        };
        for (dst, px) in canvas[c..c + n]
            .chunks_exact_mut(4)
            .zip(from.chunks_exact(4))
        {
            let sa = u32::from(px[3]);
            if sa == 255 {
                dst.copy_from_slice(px);
                continue;
            }
            if sa == 0 {
                continue;
            }
            let da = u32::from(dst[3]);
            // out_a = sa + da (1 - sa), in 0..=255 units.
            let out_a = sa * 255 + da * (255 - sa);
            if out_a == 0 {
                dst.fill(0);
                continue;
            }
            for i in 0..3 {
                let v = (u32::from(px[i]) * sa * 255 + u32::from(dst[i]) * da * (255 - sa)) / out_a;
                dst[i] = v.min(255) as u8;
            }
            dst[3] = (out_a / 255).min(255) as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_bytes_name_the_container() {
        assert_eq!(sniff(b"GIF89a......"), Some(Kind::Gif));
        assert_eq!(sniff(b"GIF87a"), Some(Kind::Gif));
        assert_eq!(
            sniff(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]),
            Some(Kind::Png)
        );
        assert_eq!(sniff(b"RIFF\0\0\0\0WEBPVP8X"), Some(Kind::Webp));
        assert_eq!(sniff(b"\0\0\0\x18ftypmp42"), None);
    }

    #[test]
    fn an_apng_delay_with_a_zero_denominator_is_in_hundredths() {
        let fc = png::FrameControl {
            delay_num: 25,
            delay_den: 0,
            ..png::FrameControl::default()
        };
        assert_eq!(apng_delay(&fc), Duration::from_millis(250));
    }

    #[test]
    fn a_sub_frame_off_the_canvas_is_clipped() {
        let mut canvas = vec![0u8; 2 * 2 * 4];
        let rect = Rect {
            left: 1,
            top: 1,
            width: 2,
            height: 2,
        };
        put_rect(&mut canvas, 2, 2, rect, &[9u8; 16]);
        assert_eq!(&canvas[12..16], &[9, 9, 9, 9]);
        assert!(canvas[..12].iter().all(|b| *b == 0));
    }

    #[test]
    fn over_keeps_an_opaque_canvas_under_half_alpha() {
        let mut canvas = vec![0, 0, 255, 255];
        let rect = Rect {
            left: 0,
            top: 0,
            width: 1,
            height: 1,
        };
        over_rect(&mut canvas, 1, 1, rect, &[255, 0, 0, 128]);
        assert_eq!(canvas[3], 255);
        assert!(canvas[0] > 120 && canvas[0] < 135, "{canvas:?}");
        assert!(canvas[2] > 120 && canvas[2] < 135, "{canvas:?}");
    }

    #[test]
    fn a_snapshot_keeps_the_canvas_and_does_not_share_it() {
        let mut canvas = vec![1, 2, 3, 4];
        let mut spare = Vec::new();
        let published = snapshot(&mut canvas, &mut spare);
        assert_eq!(published, [1, 2, 3, 4]);
        assert_eq!(canvas, [1, 2, 3, 4]);
        canvas[0] = 9;
        assert_eq!(published[0], 1);
        let again = snapshot(&mut canvas, &mut spare);
        assert_eq!(again[0], 9);
        assert_eq!(published[0], 1);
        assert_eq!(canvas[0], 9);
    }

    /// A seek that reaches a frame past the headers' count (keeping stops there) still
    /// gives the frame that covers the cursor next.
    #[test]
    #[allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.
    fn a_seek_past_the_stated_frame_count_keeps_the_covering_frame() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/anim.gif");
        let mut dec = AnimDecoder::open(&path).unwrap();
        // The headers "said" two frames; the file has three (0, 100 and 300 ms).
        dec.keep_limit = 2;
        dec.seek(Duration::from_millis(350)).unwrap();
        let next = dec.next_picture().unwrap().expect("the third frame");
        assert_eq!(next.pts, Some(Duration::from_millis(300)));
        assert_eq!(dec.kept_frames(), 0);
        assert!(dec.next_picture().unwrap().is_none());
    }
}
