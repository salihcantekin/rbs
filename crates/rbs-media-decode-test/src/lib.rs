//! Fake [`MediaDecoder`] (ADR-0108 decision 10).
//!
//! Frames are preloaded in the factory. Neither `open` nor a read touches the file. A
//! clip with no audio stream reports `has_audio` false; the source still has a sound
//! node that writes silence. Pictures and sound are read per stream, as the port says.
//!
//! This crate is not an FFmpeg adapter and does not link `ffmpeg-sys`.

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use rbs_core::capability::{CapabilitySet, CapabilityValue};
use rbs_core::media::lease::{Lease, LeaseOwner};
use rbs_core::media::{
    ColorSpace, NativeSurface, PixelFormat, Size, SurfaceSync, VideoFormat, VideoFrame,
};
use rbs_core::registry::{AdapterFactory, AdapterId, ProbeError};
use rbs_core::time::Timestamp;
use rbs_media_decode::caps::{OPEN_INSTANT, PIXEL, SOUND_ONLY};
use rbs_media_decode::pixel::{CPU_UPLOAD, ZERO_COPY};
use rbs_media_decode::{
    DecodeError, DecodeTarget, InterleavedPcm, MediaDecoder, MediaDecoderFactory, Picture,
    PictureLayout, PictureSample, SampleColor, SoundSample, frame_duration_rule,
};

/// One scripted picture. `bytes` is straight-alpha sRGB `Rgba8` unless `layout` says
/// otherwise.
#[derive(Debug, Clone)]
pub struct ScriptFrame {
    /// Width.
    pub width: u32,
    /// Height.
    pub height: u32,
    /// Container timestamp.
    pub pts: Option<Duration>,
    /// Container frame duration.
    pub frame_duration: Option<Duration>,
    /// Layout the node should see.
    pub layout: PictureLayout,
    /// Colour of `bytes`.
    pub color: SampleColor,
    /// Payload. Empty is allowed for a size-refusal probe.
    pub bytes: Vec<u8>,
}

impl ScriptFrame {
    /// A straight-alpha sRGB `Rgba8` frame of `width` by `height`, filled with `mark`.
    pub fn rgba(
        width: u32,
        height: u32,
        pts: Duration,
        frame_duration: Duration,
        mark: u8,
    ) -> Self {
        Self::rgba_rgb(width, height, pts, frame_duration, [mark, mark, mark])
    }

    /// A straight-alpha sRGB `Rgba8` frame filled with `rgb` (alpha 255).
    pub fn rgba_rgb(
        width: u32,
        height: u32,
        pts: Duration,
        frame_duration: Duration,
        rgb: [u8; 3],
    ) -> Self {
        let n = (width as usize)
            .saturating_mul(height as usize)
            .saturating_mul(4);
        let mut bytes = vec![0u8; n];
        for pixel in bytes.chunks_exact_mut(4) {
            pixel[0] = rgb[0];
            pixel[1] = rgb[1];
            pixel[2] = rgb[2];
            pixel[3] = 255;
        }
        Self {
            width,
            height,
            pts: Some(pts),
            frame_duration: Some(frame_duration),
            layout: PictureLayout::Rgba8,
            color: SampleColor::Srgb,
            bytes,
        }
    }

    /// Cyan/blue checker like the browser stand-in helper; `phase` shifts the pattern.
    pub fn checkerboard(
        width: u32,
        height: u32,
        pts: Duration,
        frame_duration: Duration,
        phase: u32,
    ) -> Self {
        let width_usize = width as usize;
        let height_usize = height as usize;
        let mut bytes = vec![0u8; width_usize.saturating_mul(height_usize).saturating_mul(4)];
        let shift = (phase as usize).saturating_mul(16);
        for (index, pixel) in bytes.chunks_exact_mut(4).enumerate() {
            let x = index % width_usize;
            let y = index / width_usize;
            let light = ((x.saturating_add(shift)) / 32 + y / 32).is_multiple_of(2);
            if light {
                pixel[0] = 40;
                pixel[1] = 180;
                pixel[2] = 255;
            } else {
                pixel[0] = 20;
                pixel[1] = 40;
                pixel[2] = 120;
            }
            pixel[3] = 255;
        }
        Self {
            width,
            height,
            pts: Some(pts),
            frame_duration: Some(frame_duration),
            layout: PictureLayout::Rgba8,
            color: SampleColor::Srgb,
            bytes,
        }
    }
}

/// Counts opens and pulls. `file_bytes` stays 0: this adapter never reads the path.
#[derive(Debug, Default)]
pub struct ScriptCounts {
    /// `open` calls.
    pub opens: AtomicU64,
    /// `next_picture` and `next_sound` calls.
    pub pulls: AtomicU64,
    /// Bytes read from the filesystem. Always 0.
    pub file_bytes: AtomicU64,
    /// Live decoders.
    pub alive: AtomicU64,
    /// Last `seek` cursor.
    pub last_seek: Mutex<Option<Duration>>,
    /// Native pictures handed out and not released yet ([`ScriptFactory::native`]).
    pub native_live: AtomicU64,
    /// The most native pictures alive at once.
    pub native_peak: AtomicU64,
    /// The target of the last `open_for` call (`open` records none).
    pub last_target: Mutex<Option<DecodeTarget>>,
}

/// Counts the native pictures of a [`ScriptFactory::native`] decoder. The surfaces are
/// fake values no importer can open, so an import fails the way a lost surface does.
struct NativeOwner(Arc<ScriptCounts>);

// SAFETY: the "surfaces" are plain numbers that no code dereferences (no importer can
// open an IoSurface value on a machine where it is not one, and the tests that use them
// check the failure). `retain` and `release` keep `native_live` exact with atomics only.
unsafe impl LeaseOwner for NativeOwner {
    fn retain(&self, _token: u64) {
        let live = self.0.native_live.fetch_add(1, Ordering::AcqRel) + 1;
        self.0.native_peak.fetch_max(live, Ordering::AcqRel);
    }

    fn release(&self, _token: u64) {
        self.0.native_live.fetch_sub(1, Ordering::AcqRel);
    }
}

/// A clip the factory hands out. `audio` is `None` when the file has no audio stream.
#[derive(Debug, Clone)]
pub struct ScriptClip {
    /// Pictures in order.
    pub frames: Vec<ScriptFrame>,
    /// Interleaved PCM, or `None` for silence on the node's pin.
    pub audio: Option<InterleavedPcm>,
    /// When set, `open` fails with `DecodeError::Failed`.
    pub fail_open: Option<String>,
    /// When set, `open` fails with `DecodeError::Unsupported` (a missing codec).
    pub unsupported: Option<String>,
    /// An animated picture (GIF, APNG, WebP): short delays read as 100 ms.
    pub animated: bool,
    /// The stated duration, if any.
    pub duration: Option<Duration>,
}

impl ScriptClip {
    /// Three 2×2 frames at 0, 100 ms, and 200 ms. No audio stream.
    pub fn silent_frames() -> Self {
        let step = Duration::from_millis(100);
        Self {
            frames: vec![
                ScriptFrame::rgba(2, 2, Duration::ZERO, step, 1),
                ScriptFrame::rgba(2, 2, step, step, 2),
                ScriptFrame::rgba(2, 2, step + step, step, 3),
            ],
            audio: None,
            fail_open: None,
            unsupported: None,
            animated: false,
            duration: None,
        }
    }

    /// Three 320×180 frames at 0, 100 ms, and 200 ms with a moving checker. No audio.
    pub fn demo_pattern() -> Self {
        let step = Duration::from_millis(100);
        let w = 320;
        let h = 180;
        Self {
            frames: vec![
                ScriptFrame::checkerboard(w, h, Duration::ZERO, step, 0),
                ScriptFrame::checkerboard(w, h, step, step, 1),
                ScriptFrame::checkerboard(w, h, step + step, step, 2),
            ],
            audio: None,
            fail_open: None,
            unsupported: None,
            animated: false,
            duration: None,
        }
    }

    /// A sound-only file (an mp3, ADR-0277): no picture stream, `seconds` of a
    /// 48 kHz stereo ramp whose samples count up from 0, so a test can tell which
    /// part of the file it hears.
    pub fn music(seconds: u32) -> Self {
        let rate = 48_000u32;
        let frames = (rate * seconds) as usize;
        let mut samples = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let v = (i % 1000) as f32 / 1000.0;
            samples.push(v);
            samples.push(v);
        }
        Self {
            frames: Vec::new(),
            audio: Some(InterleavedPcm {
                sample_rate: rate,
                channels: 2,
                samples,
            }),
            fail_open: None,
            unsupported: None,
            animated: false,
            duration: Some(Duration::from_secs(u64::from(seconds))),
        }
    }

    /// A picture whose side is over 8192. No payload is stored.
    pub fn oversized_side() -> Self {
        Self {
            frames: vec![ScriptFrame {
                width: 8193,
                height: 2,
                pts: Some(Duration::ZERO),
                frame_duration: Some(Duration::from_millis(100)),
                layout: PictureLayout::Rgba8,
                color: SampleColor::Srgb,
                bytes: Vec::new(),
            }],
            audio: None,
            fail_open: None,
            unsupported: None,
            animated: false,
            duration: None,
        }
    }
}

/// Holds every `open` of a [`ScriptFactory`] until [`OpenGate::release`], so a test
/// sees what the host does while a file opens slowly (a cloud placeholder, a sleeping
/// disk, a network drive). It waits on a condition variable, never on time; only a
/// hang guard of [`OpenGate::HANG_GUARD`] ends a wait, and that open fails.
#[derive(Debug, Default)]
pub struct OpenGate {
    state: Mutex<GateState>,
    changed: Condvar,
}

#[derive(Debug, Default)]
struct GateState {
    released: bool,
    waiting: u32,
}

impl OpenGate {
    /// The longest an open or [`OpenGate::wait_for_opens`] waits before it gives up.
    pub const HANG_GUARD: Duration = Duration::from_secs(10);

    /// A closed gate.
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Lets every waiting open, and every later one, through.
    pub fn release(&self) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.released = true;
        self.changed.notify_all();
    }

    /// Opens waiting at the gate now.
    pub fn waiting(&self) -> u32 {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).waiting
    }

    /// Blocks until `count` opens wait at the gate. False when the hang guard ended
    /// the wait first.
    pub fn wait_for_opens(&self, count: u32) -> bool {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let (state, _) = self
            .changed
            .wait_timeout_while(state, Self::HANG_GUARD, |s| s.waiting < count)
            .unwrap_or_else(|e| e.into_inner());
        state.waiting >= count
    }

    /// Waits until released. False when the hang guard ended the wait.
    fn pass(&self) -> bool {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.waiting += 1;
        self.changed.notify_all();
        let (mut state, _) = self
            .changed
            .wait_timeout_while(state, Self::HANG_GUARD, |s| !s.released)
            .unwrap_or_else(|e| e.into_inner());
        state.waiting -= 1;
        state.released
    }
}

/// `cpu-upload` factory. Id `org.rbs.media-decode.test`.
pub struct ScriptFactory {
    id: AdapterId,
    clip: ScriptClip,
    /// Shared counters.
    pub counts: Arc<ScriptCounts>,
    pixel: &'static str,
    native: bool,
    /// The clip's picture stream has alpha, and whether this factory keeps it
    /// (ADR-0140 decision 2).
    alpha: Option<bool>,
    codec_not_available: Option<String>,
    sound_chunk_frames: usize,
    /// [`MediaDecoderFactory::reusable_after_probe`]; false unless
    /// [`ScriptFactory::reusable_after_probe`] is set.
    reusable: bool,
    /// Declares `media.open.instant` (true unless [`ScriptFactory::opens_slowly`]).
    instant: bool,
    /// Holds each `open` ([`ScriptFactory::opens_slowly`]).
    gate: Option<Arc<OpenGate>>,
    /// Declares `media.decode.sound_only` and honours it (true unless
    /// [`ScriptFactory::without_sound_only`]).
    sound_only: bool,
}

impl ScriptFactory {
    /// A `zero-copy` factory whose pictures are native surfaces with fake handles,
    /// counted in [`ScriptCounts::native_live`] until their lease is released. For the
    /// surface budget and lease rules of ADR-0108 decision 4; an import fails.
    pub fn native(clip: ScriptClip) -> Self {
        Self {
            native: true,
            ..Self::with_pixel("org.rbs.media-decode.test-native", clip, ZERO_COPY)
        }
    }

    /// A `cpu-upload` factory for `clip`.
    pub fn new(clip: ScriptClip) -> Self {
        Self::with_pixel("org.rbs.media-decode.test", clip, CPU_UPLOAD)
    }

    /// A factory with an explicit id and pixel capability (`zero-copy` or `cpu-upload`).
    pub fn with_pixel(id: &str, clip: ScriptClip, pixel: &'static str) -> Self {
        Self {
            id: AdapterId::new(id),
            clip,
            counts: Arc::new(ScriptCounts::default()),
            pixel,
            native: false,
            alpha: None,
            codec_not_available: None,
            sound_chunk_frames: SOUND_CHUNK_FRAMES,
            reusable: false,
            instant: true,
            gate: None,
            sound_only: true,
        }
    }

    /// The factory does not declare `media.decode.sound_only` (ADR-0277), as the
    /// animation adapter: an audio file source never offers it a file.
    #[must_use]
    pub fn without_sound_only(mut self) -> Self {
        self.sound_only = false;
        self
    }

    /// Every `open` waits at `gate`, and the factory no longer declares
    /// `media.open.instant`, so the host opens on the source's worker thread
    /// (ADR-0108 decisions 3 and 7).
    #[must_use]
    pub fn opens_slowly(mut self, gate: Arc<OpenGate>) -> Self {
        self.instant = false;
        self.gate = Some(gate);
        self
    }

    /// The factory does not declare `media.open.instant`, as a real adapter, but
    /// opens at once.
    #[must_use]
    pub fn opens_in_background(mut self) -> Self {
        self.instant = false;
        self
    }

    /// The probe may keep this factory's decoder for the first run (ADR-0218).
    #[must_use]
    pub fn reusable_after_probe(mut self) -> Self {
        self.reusable = true;
        self
    }

    /// Sets the number of PCM frames returned by each `next_sound` call.
    #[must_use]
    pub fn with_sound_chunk_frames(mut self, frames: usize) -> Self {
        self.sound_chunk_frames = frames.max(1);
        self
    }

    /// Every open fails with `DecodeError::CodecNotAvailable(codec)`, as an adapter
    /// that recognises a codec this build has no decoder for (ADR-0280 decision 3).
    #[must_use]
    pub fn codec_not_available(mut self, codec: &str) -> Self {
        self.codec_not_available = Some(codec.to_owned());
        self
    }

    /// The clip's picture stream signals alpha. With `keeps` an open with
    /// `keep_alpha` succeeds (the clip's `Rgba8` bytes carry the alpha); without, it
    /// fails with `DecodeError::AlphaUnsupported` (ADR-0140 decision 2).
    #[must_use]
    pub fn with_alpha(mut self, keeps: bool) -> Self {
        self.alpha = Some(keeps);
        self
    }
}

impl AdapterFactory for ScriptFactory {
    fn id(&self) -> AdapterId {
        self.id.clone()
    }

    fn display_name(&self) -> &str {
        "Scripted media"
    }

    fn probe(&self) -> Result<CapabilitySet, ProbeError> {
        Ok(CapabilitySet::new()
            .with(PIXEL, CapabilityValue::Set(vec![self.pixel.to_owned()]))
            .with(OPEN_INSTANT, CapabilityValue::Flag(self.instant))
            .with(SOUND_ONLY, CapabilityValue::Flag(self.sound_only)))
    }
}

impl MediaDecoderFactory for ScriptFactory {
    fn open_for(
        &self,
        path: &Path,
        target: &DecodeTarget,
    ) -> Result<Box<dyn MediaDecoder>, DecodeError> {
        if let Ok(mut last) = self.counts.last_target.lock() {
            *last = Some(target.clone());
        }
        if target.sound_only && self.sound_only {
            // ADR-0277 decision 3: no picture stream is opened or read.
            self.open_gate()?;
            if self.clip.audio.is_none() {
                return Err(DecodeError::NoSound);
            }
            return self.open_decoder(Vec::new());
        }
        let decoder = self.open(path)?;
        if target.keep_alpha && self.alpha == Some(false) {
            return Err(DecodeError::AlphaUnsupported);
        }
        if target.sound_only && !decoder.has_audio() {
            return Err(DecodeError::NoSound);
        }
        Ok(decoder)
    }

    /// Scripted decoders are plain data, so the probe may hand one on (ADR-0218).
    fn reusable_after_probe(&self) -> bool {
        self.reusable
    }

    fn open(&self, _path: &Path) -> Result<Box<dyn MediaDecoder>, DecodeError> {
        self.open_gate()?;
        // A real adapter finds no picture stream at open (ADR-0277 decision 3).
        if self.clip.frames.is_empty() {
            return Err(DecodeError::NoPicture);
        }
        self.open_decoder(self.clip.frames.clone())
    }
}

impl ScriptFactory {
    /// Counts the open, waits at the gate and fails as the clip says.
    fn open_gate(&self) -> Result<(), DecodeError> {
        self.counts.opens.fetch_add(1, Ordering::Relaxed);
        if let Some(gate) = &self.gate
            && !gate.pass()
        {
            return Err(DecodeError::Failed("open gate hang guard".into()));
        }
        if let Some(text) = &self.clip.fail_open {
            return Err(DecodeError::Failed(text.clone()));
        }
        if let Some(codec) = &self.clip.unsupported {
            return Err(DecodeError::Unsupported(codec.clone()));
        }
        if let Some(codec) = &self.codec_not_available {
            return Err(DecodeError::CodecNotAvailable(codec.clone()));
        }
        Ok(())
    }

    /// A decoder of `frames` and the clip's sound.
    fn open_decoder(&self, frames: Vec<ScriptFrame>) -> Result<Box<dyn MediaDecoder>, DecodeError> {
        self.counts.alive.fetch_add(1, Ordering::Relaxed);
        Ok(Box::new(ScriptDecoder {
            frames,
            audio: self.clip.audio.clone(),
            animated: self.clip.animated,
            duration: self.clip.duration,
            alpha: self.alpha.is_some(),
            index: 0,
            sound_frame: 0,
            sound_chunk_frames: self.sound_chunk_frames,
            native: self
                .native
                .then(|| Arc::new(NativeOwner(Arc::clone(&self.counts))) as Arc<dyn LeaseOwner>),
            counts: Arc::clone(&self.counts),
        }))
    }
}

/// PCM frames handed out per `next_sound` call.
pub const SOUND_CHUNK_FRAMES: usize = 1024;

struct ScriptDecoder {
    frames: Vec<ScriptFrame>,
    audio: Option<InterleavedPcm>,
    animated: bool,
    duration: Option<Duration>,
    alpha: bool,
    index: usize,
    sound_frame: usize,
    sound_chunk_frames: usize,
    native: Option<Arc<dyn LeaseOwner>>,
    counts: Arc<ScriptCounts>,
}

impl Drop for ScriptDecoder {
    fn drop(&mut self) {
        self.counts.alive.fetch_sub(1, Ordering::Relaxed);
    }
}

impl MediaDecoder for ScriptDecoder {
    fn seek(&mut self, cursor: Duration) -> Result<(), DecodeError> {
        if let Ok(mut slot) = self.counts.last_seek.lock() {
            *slot = Some(cursor);
        }
        self.index = self
            .frames
            .iter()
            .position(|frame| frame.pts.unwrap_or(Duration::ZERO) >= cursor)
            .unwrap_or(self.frames.len());
        if let Some(audio) = &self.audio {
            let rate = u128::from(audio.sample_rate.max(1));
            self.sound_frame = (cursor.as_nanos() * rate / 1_000_000_000) as usize;
        }
        Ok(())
    }

    fn next_picture(&mut self) -> Result<Option<PictureSample>, DecodeError> {
        self.counts.pulls.fetch_add(1, Ordering::Relaxed);
        let Some(frame) = self.frames.get(self.index) else {
            return Ok(None);
        };
        self.index += 1;
        if let Some(owner) = &self.native {
            owner.retain(self.index as u64);
            // SAFETY: one reference was just counted for this token and is handed over.
            let lease = unsafe { Lease::adopt(Arc::clone(owner), self.index as u64) };
            let format = VideoFormat::new(
                Size::new(frame.width, frame.height),
                PixelFormat::Bgra8,
                ColorSpace::SRGB,
            );
            // SAFETY: the surface value is a fake no code dereferences (see
            // `NativeOwner`); the lease keeps the count exact until it is dropped.
            let native = unsafe {
                VideoFrame::native(
                    format,
                    Timestamp::ZERO,
                    NativeSurface::io_surface(self.index),
                    SurfaceSync::Ready,
                    lease,
                )
            };
            let picture = Picture::native(native)
                .ok_or_else(|| DecodeError::Failed("a native picture".to_owned()))?;
            return Ok(Some(PictureSample {
                pts: frame.pts,
                frame_duration: frame_duration_rule(frame.frame_duration, self.animated, None),
                picture,
            }));
        }
        Ok(Some(PictureSample {
            pts: frame.pts,
            frame_duration: frame_duration_rule(frame.frame_duration, self.animated, None),
            picture: Picture::system(
                frame.width,
                frame.height,
                frame.layout,
                frame.color,
                frame.bytes.clone(),
            ),
        }))
    }

    fn next_sound(&mut self) -> Result<Option<SoundSample>, DecodeError> {
        self.counts.pulls.fetch_add(1, Ordering::Relaxed);
        let Some(audio) = &self.audio else {
            return Ok(None);
        };
        let channels = usize::from(audio.channels.max(1));
        let total = audio.samples.len() / channels;
        if self.sound_frame >= total {
            return Ok(None);
        }
        let end = (self.sound_frame + self.sound_chunk_frames).min(total);
        let rate = u64::from(audio.sample_rate.max(1));
        let pts = Duration::from_nanos(self.sound_frame as u64 * 1_000_000_000 / rate);
        let samples = audio.samples[self.sound_frame * channels..end * channels].to_vec();
        self.sound_frame = end;
        Ok(Some(SoundSample {
            pts: Some(pts),
            pcm: InterleavedPcm {
                sample_rate: audio.sample_rate,
                channels: audio.channels,
                samples,
            },
        }))
    }

    fn has_audio(&self) -> bool {
        self.audio.is_some()
    }

    fn duration(&self) -> Option<Duration> {
        self.duration
    }

    fn has_alpha(&self) -> bool {
        self.alpha
    }
}
