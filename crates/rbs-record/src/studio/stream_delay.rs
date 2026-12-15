//! Stream delay with a safe cut (ADR-0250): the studio's side of a delayed stream's
//! delay stage (`rbs_nodes::output_delay`).
//!
//! - [`Studio::safe_cut`]: the still target. Puts the stream's chain on a safe hold
//!   ([`HoldPicture::SafeBlack`]), asks its video encoder for a keyframe at `J`, a render
//!   tick two render periods ahead, and tells every delayed stream on the chain to drop
//!   what is queued and join at `J`.
//! - [`Studio::safe_return`]: Back to program (and Restore delay after a scene cut).
//!   Releases the safe hold, asks for a keyframe at `R`, and tells the delay stages to
//!   rebuild the delay from the program's first keyframe at or after `R`.
//! - [`Studio::end_now`]: drops what the queues hold (End now).
//! - [`Studio::output_delay`]: the stage's state for `stream.state`.
//!
//! Not built here yet: the scene target (decision 8, the compositor's and mixer's
//! published apply times), the safe scene as a still (`SafeScene`, binding the hold
//! scene), and the chain ownership of decision 10 (Hold and Resume refused on a chain
//! that is safe), which the host enforces for now.

use std::time::Duration;

use rbs_core::pause::HoldPicture;
use rbs_core::time::Timestamp;
use rbs_core::timing::FrameRate;
use rbs_nodes::delay::{DelayLimits, DelayMode};
use rbs_nodes::output_delay::DelaySnapshot;

use super::{HoldRefused, OutputId, StreamDelay, Studio};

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
        let at = self.next_pause_instant();
        let r = self.attached(id).ok_or(DelayRefused::NotRunning)?;
        if r.ended.is_some() {
            return Err(DelayRefused::Ending);
        }
        let delay = r.delay.clone().ok_or(DelayRefused::NotDelayed)?;
        if matches!(delay.snapshot().mode, DelayMode::Cutting | DelayMode::Safe) {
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
        self.hold_output(id, HoldPicture::SafeBlack)
            .map_err(DelayRefused::Hold)?;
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

    /// End now (ADR-0250 decision 6): the stream's queue drops what it holds; ended
    /// with [`Studio::end_output`], its tail is then done at once.
    pub fn end_now(&mut self, id: OutputId) -> Result<(), DelayRefused> {
        let r = self.attached(id).ok_or(DelayRefused::NotRunning)?;
        let delay = r.delay.as_ref().ok_or(DelayRefused::NotDelayed)?;
        delay.request_end_now();
        Ok(())
    }
}
