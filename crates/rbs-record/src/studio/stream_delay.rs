//! Stream delay with a safe cut (ADR-0250): the studio's side of a delayed stream's
//! delay stage (`rbs_nodes::output_delay`).
//!
//! - [`Studio::safe_cut`]: the still target. Puts the stream's chain on a safe hold
//!   ([`HoldPicture::SafeBlack`], or the hold scene pinned with
//!   [`Studio::safe_cut_hold_scene`], [`HoldPicture::SafeScene`]), asks its video encoder for a keyframe at `J`, a render
//!   tick two render periods ahead, and tells every delayed stream on the chain to drop
//!   what is queued and join at `J`.
//! - [`Studio::safe_return`]: Back to program (and Restore delay after a scene cut).
//!   Releases the safe hold, asks for a keyframe at `R`, and tells the delay stages to
//!   rebuild the delay from the program's first keyframe at or after `R`.
//! - [`Studio::end_now`]: drops what the queues hold (End now).
//! - [`Studio::output_delay`]: the stage's state for `stream.state`.
//!
//! - The scene target (decision 8): [`Studio::safe_cut_scene_begin`] has every delayed
//!   stream drop what is queued and wait; the host switches the program to the safe
//!   scene; [`Studio::program_taken`] reports when each canvas's compositor drew it and
//!   [`Studio::safe_cut_scene_join`] joins the streams of that canvas there, with no
//!   delay from then on. [`Studio::restore_delay`] starts Restore delay (decision 9).
//!
//! - The mixer reports when it first mixed a mix ([`Studio::mix_taken`]): a scene cut's
//!   audio joins from there when that is later than `J`, plus [`AUDIO_JOIN_LEAD`].

use std::time::Duration;

use rbs_core::pause::HoldPicture;
use rbs_core::time::Timestamp;
use rbs_core::timing::FrameRate;
use rbs_nodes::delay::{DelayLimits, DelayMode};
use rbs_nodes::output_delay::DelaySnapshot;

use rbs_scene::model::CanvasId;

use rbs_scene::model::SceneId;
use rbs_sources::SourceTypes;

use super::{HoldRefused, HoldSound, OutputId, StreamDelay, Studio};

/// The audio codec delay a join allows for: AAC priming and one frame of overlap
/// (about 21 to 45 ms), rounded up, so no program sound leaks past `J` or `R`.
const AUDIO_JOIN_LEAD: Duration = Duration::from_millis(50);

/// Audio packets a second the queue is sized for per audio stream (AAC at 48 kHz is
/// about 47, Opus 50).
const AUDIO_PACKETS_PER_SECOND: u64 = 50;

/// Why a safe cut, Back to program or End now did nothing.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DelayRefused {
    /// No output with this id runs.
    NotRunning,
    /// The stream was not started with a delay.
    NotDelayed,
    /// The output was ended (ADR-0045).
    Ending,
    /// Its video encoder cannot make a keyframe on request, so a join could not
    /// start cleanly (ADR-0250 decision 8).
    KeyframeUnsupported,
    /// The stream is already safe (for a cut) or not safe (for Back to program).
    WrongState,
    /// The safe hold could not be put on or taken off.
    Hold(HoldRefused),
}

impl std::fmt::Display for DelayRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotRunning => f.write_str("the output does not run"),
            Self::NotDelayed => f.write_str("the stream has no delay"),
            Self::Ending => f.write_str("the output is ending"),
            Self::KeyframeUnsupported => {
                f.write_str("the stream's encoder cannot make a keyframe on request")
            }
            Self::WrongState => f.write_str("the stream is not in a state for this"),
            Self::Hold(why) => write!(f, "the safe picture: {why}"),
        }
    }
}

impl std::error::Error for DelayRefused {}

/// The queue's bounds for `delay` on a stream of `streams` streams at `fps`: room for
/// the delay's packets, video and audio, with half again as headroom (ADR-0250
/// decision 4).
pub(super) fn limits(delay: &StreamDelay, fps: FrameRate, streams: usize) -> DelayLimits {
    let rate = fps.per_second();
    let (num, den) = (u64::from(rate.num()), u64::from(rate.den()).max(1));
    let frame_ns = den.saturating_mul(1_000_000_000) / num.max(1);
    let video_per_s = num.div_ceil(den);
    let audio_per_s = AUDIO_PACKETS_PER_SECOND * streams.saturating_sub(1) as u64;
    let seconds = delay.delay.as_secs().saturating_add(1);
    let packets = (video_per_s + audio_per_s).saturating_mul(seconds) * 3 / 2;
    DelayLimits {
        delay: delay.delay,
        memory_limit: delay.memory_limit,
        capacity: usize::try_from(packets.max(64)).unwrap_or(usize::MAX),
        frame: Duration::from_nanos(frame_ns),
    }
}

impl Studio {
    /// Whether a delayed stream on video chain `video` is safe or rebuilding its delay
    /// (ADR-0250 decision 10).
    pub(super) fn chain_is_safe(&self, video: Option<usize>) -> bool {
        video.is_some()
            && self.outputs.running.iter().any(|o| {
                o.video == video
                    && o.delay
                        .as_ref()
                        .is_some_and(|d| !matches!(d.snapshot().mode, DelayMode::Delayed))
            })
    }

    /// The delay stage's state of a running delayed stream; `None` when `id` does not
    /// run or has no delay.
    pub fn output_delay(&self, id: OutputId) -> Option<DelaySnapshot> {
        self.attached(id)?.delay.as_ref().map(|d| d.snapshot())
    }

    /// Cut to safe, still target (ADR-0250 decision 8): from the next render tick the
    /// stream's chain sends black and silence, the encoder makes a keyframe at `J`,
    /// and every delayed stream on the chain drops what viewers have not seen and
    /// sends from that keyframe at once. Returns `J`. A recording sharing the chain
    /// must be paused first, as for a hold (ADR-0124 decision 14).
    pub fn safe_cut(&mut self, id: OutputId) -> Result<Timestamp, DelayRefused> {
        self.safe_cut_with(id, None)
    }

    /// [`Studio::safe_cut`] with the hold scene `scene` as the still (decision 8): the
    /// chain sends black until the scene's first picture is read back, then that
    /// picture pinned, with silence. When the scene cannot be bound (not showable on
    /// the stream's canvas, its sources failed) the still is black, as when no picture
    /// arrives in time ([`Studio::output_hold`] says why then).
    pub fn safe_cut_hold_scene(
        &mut self,
        id: OutputId,
        scene: SceneId,
        sources: &SourceTypes,
    ) -> Result<Timestamp, DelayRefused> {
        self.safe_cut_with(id, Some((scene, sources)))
    }

    fn safe_cut_with(
        &mut self,
        id: OutputId,
        scene: Option<(SceneId, &SourceTypes)>,
    ) -> Result<Timestamp, DelayRefused> {
        let at = self.next_pause_instant();
        let r = self.attached(id).ok_or(DelayRefused::NotRunning)?;
        if r.ended.is_some() {
            return Err(DelayRefused::Ending);
        }
        let delay = r.delay.clone().ok_or(DelayRefused::NotDelayed)?;
        // A cut still joining (`Cutting`, also a scene cut waiting for its scene) may
        // be cut again: nothing has gone out since its drop.
        if delay.snapshot().mode == DelayMode::Safe {
            return Err(DelayRefused::WrongState);
        }
        let video = r.video;
        let chain = video
            .and_then(|v| self.encoders.chains.video[v].as_ref())
            .ok_or(DelayRefused::NotRunning)?;
        if !chain.keyframe_capable {
            return Err(DelayRefused::KeyframeUnsupported);
        }
        let keyframes = std::sync::Arc::clone(&chain.keyframes);
        let held = match scene {
            Some((scene, sources)) => {
                match self.hold_with_scene(
                    id,
                    scene,
                    HoldSound::Silence,
                    sources,
                    HoldPicture::SafeScene,
                ) {
                    // A refusal that is about the chain, not the scene, stands.
                    Err(e @ (HoldRefused::SharedWithRecording | HoldRefused::Ending)) => Err(e),
                    Err(_) => self.hold_output(id, HoldPicture::SafeBlack),
                    held => held,
                }
            }
            None => self.hold_output(id, HoldPicture::SafeBlack),
        };
        held.map_err(DelayRefused::Hold)?;
        keyframes.request(at);
        for o in self.outputs.running.iter().filter(|o| o.video == video) {
            if let Some(d) = &o.delay {
                d.request_safe_cut(at, AUDIO_JOIN_LEAD);
            }
        }
        Ok(at)
    }

    /// Back to program (ADR-0250 decision 9): takes the safe hold off, asks for a
    /// keyframe at `R`, and has every delayed stream on the chain rebuild its delay
    /// from the program's first keyframe at or after `R` while it loops the safe run.
    /// Returns `R`.
    pub fn safe_return(&mut self, id: OutputId) -> Result<Timestamp, DelayRefused> {
        let at = self.next_pause_instant();
        let r = self.attached(id).ok_or(DelayRefused::NotRunning)?;
        if r.ended.is_some() {
            return Err(DelayRefused::Ending);
        }
        let delay = r.delay.clone().ok_or(DelayRefused::NotDelayed)?;
        if !matches!(delay.snapshot().mode, DelayMode::Cutting | DelayMode::Safe) {
            return Err(DelayRefused::WrongState);
        }
        let video = r.video;
        let keyframes = video
            .and_then(|v| self.encoders.chains.video[v].as_ref())
            .map(|c| std::sync::Arc::clone(&c.keyframes))
            .ok_or(DelayRefused::NotRunning)?;
        self.release_hold(id).map_err(DelayRefused::Hold)?;
        keyframes.request(at);
        for o in self.outputs.running.iter().filter(|o| o.video == video) {
            if let Some(d) = &o.delay {
                d.request_back_to_program(at, AUDIO_JOIN_LEAD);
            }
        }
        Ok(at)
    }

    /// Cut to safe, scene target, first step (decision 8): every delayed stream drops
    /// what is queued and sends nothing until [`Studio::safe_cut_scene_join`], and each
    /// one's encoder is asked for a keyframe two render periods ahead. The host then
    /// switches the program to the safe scene. Returns the streams cut, with their
    /// canvases. A stream that is ending is left alone.
    pub fn safe_cut_scene_begin(&mut self) -> Vec<(OutputId, CanvasId)> {
        let at = self.next_pause_instant();
        let mut cut = Vec::new();
        for o in &self.outputs.running {
            let Some(d) = &o.delay else { continue };
            if o.ended.is_some() {
                continue;
            }
            d.request_await_join(AUDIO_JOIN_LEAD);
            if let Some(chain) = o.video.and_then(|v| self.encoders.chains.video[v].as_ref()) {
                chain.keyframes.request(at);
            }
            cut.push((o.id, o.canvas));
        }
        cut
    }

    /// The generation of the last layer list sent to `canvas`'s program compositor,
    /// `None` for a canvas that does not run (decision 8).
    pub fn program_generation(&self, canvas: CanvasId) -> Option<u64> {
        if canvas == self.settings.canvas {
            return Some(self.layers.generation());
        }
        self.canvases
            .extras
            .iter()
            .find(|e| e.canvas == canvas)
            .map(|e| e.view.layers.generation())
    }

    /// When `canvas`'s program compositor took its newest list: its generation, the
    /// render tick time it was first drawn at (`J` for a scene cut) and whether every
    /// layer was linked then (decision 8).
    pub fn program_taken(&self, canvas: CanvasId) -> Option<(u64, Timestamp, bool)> {
        if canvas == self.settings.canvas {
            return Some(self.layers.taken());
        }
        self.canvases
            .extras
            .iter()
            .find(|e| e.canvas == canvas)
            .map(|e| e.view.layers.taken())
    }

    /// The generation of the last mix sent to the main canvas's mixer, `None` without
    /// a mixer (decision 8).
    pub fn mix_generation(&self) -> Option<u64> {
        self.mixer.as_ref().map(|m| m.params.generation())
    }

    /// When the main canvas's mixer applied its newest mix: its generation and the
    /// time of the first block mixed with it (decision 8). `None` without a mixer.
    pub fn mix_taken(&self) -> Option<(u64, Timestamp)> {
        self.mixer.as_ref().map(|m| m.params.taken())
    }

    /// Cut to safe, scene target, second step: the delayed streams of `canvas` join at
    /// `at`, the first tick drawn with the safe scene, from their first keyframe at or
    /// after it, and run with no delay from then on (state `undelayed`, kept by the
    /// host). Their audio joins from `audio_from` (the first block mixed with the safe
    /// scene's sound) when that is later than `at`, plus the codec delay. A keyframe is
    /// asked for at `at`; one already past comes at the next frame.
    pub fn safe_cut_scene_join(&mut self, canvas: CanvasId, at: Timestamp, audio_from: Timestamp) {
        for o in self.outputs.running.iter().filter(|o| o.canvas == canvas) {
            let Some(d) = &o.delay else { continue };
            if let Some(chain) = o.video.and_then(|v| self.encoders.chains.video[v].as_ref()) {
                chain.keyframes.request(at);
            }
            d.request_safe_cut_av(at, audio_from, AUDIO_JOIN_LEAD);
        }
    }

    /// Restore delay (decision 9), first step: the stream's chain holds a pinned frame
    /// of the program, which is the live safe scene ([`HoldPicture::SafeFreeze`]), and
    /// every delayed stream on it joins that still at `J`. Once a stream's safe run holds
    /// two pictures ([`DelaySnapshot::safe_run`]) the host calls
    /// [`Studio::safe_return`], which rebuilds the delay. Returns `J`.
    pub fn restore_delay(&mut self, id: OutputId) -> Result<Timestamp, DelayRefused> {
        let at = self.next_pause_instant();
        let r = self.attached(id).ok_or(DelayRefused::NotRunning)?;
        if r.ended.is_some() {
            return Err(DelayRefused::Ending);
        }
        r.delay.as_ref().ok_or(DelayRefused::NotDelayed)?;
        let video = r.video;
        let chain = video
            .and_then(|v| self.encoders.chains.video[v].as_ref())
            .ok_or(DelayRefused::NotRunning)?;
        // The rebuild loops a run that starts at a keyframe made on request: without
        // one the stream would stay on the still for good.
        if !chain.keyframe_capable {
            return Err(DelayRefused::KeyframeUnsupported);
        }
        let keyframes = std::sync::Arc::clone(&chain.keyframes);
        self.hold_output(id, HoldPicture::SafeFreeze)
            .map_err(DelayRefused::Hold)?;
        keyframes.request(at);
        for o in self.outputs.running.iter().filter(|o| o.video == video) {
            if let Some(d) = &o.delay {
                d.request_safe_cut(at, AUDIO_JOIN_LEAD);
            }
        }
        Ok(at)
    }

    /// End now (ADR-0250 decision 6): the stream's queue drops what it holds; ended
    /// with [`Studio::end_output`], its tail is then done at once.
    pub fn end_now(&mut self, id: OutputId) -> Result<(), DelayRefused> {
        let r = self.attached(id).ok_or(DelayRefused::NotRunning)?;
        let delay = r.delay.as_ref().ok_or(DelayRefused::NotDelayed)?;
        delay.request_end_now();
        Ok(())
    }
}
