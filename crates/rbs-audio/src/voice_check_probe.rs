//! The voice check probe: a sink that records the raw sound of one source while a
//! voice check runs (ADR-0236 decisions 2 and 4).
//!
//! The recording is written once, front to back, by the audio thread and read by the
//! control thread: a fixed array of atomics (the samples' bits, frame-interleaved, at
//! most two channels) and a published frame count, so neither side allocates, blocks
//! or locks. Frames past the end are counted as dropped.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};

use rbs_graph::node::{LinkKind, NodeDescriptor, NodeKind, NodeTypeId, Pin};
use rbs_graph::runtime::{Node, NodeError, PrepareCtx, ProcessCtx, Runtime};

use crate::config::AudioGraphConfig;

/// Node type id of [`VoiceCheckProbeNode`].
pub const VOICE_CHECK_PROBE_NODE_TYPE: &str = "org.rbs.audio.voice-check-probe";

/// Most channels recorded: a voice check measures a microphone.
pub const VOICE_CHECK_CHANNELS: usize = 2;

/// The descriptor of voice check probes: kind `Output`, one audio input "in", no
/// outputs.
pub fn voice_check_probe_descriptor() -> NodeDescriptor {
    NodeDescriptor::new(
        NodeTypeId::new_static(VOICE_CHECK_PROBE_NODE_TYPE),
        NodeKind::Output,
        vec![Pin::one("in", LinkKind::Audio)],
        vec![],
    )
}

/// What a probe recorded: frames of one or two channels, written by the audio thread,
/// read by any thread without locks.
#[derive(Debug)]
pub struct VoiceCheckRecording {
    channels: usize,
    samples: Box<[AtomicU32]>,
    frames: AtomicUsize,
    dropped: AtomicU64,
    invalid_inputs: AtomicU64,
}

impl VoiceCheckRecording {
    fn new(channels: usize, capacity_frames: usize) -> Self {
        let channels = channels.clamp(1, VOICE_CHECK_CHANNELS);
        Self {
            channels,
            samples: (0..capacity_frames * channels)
                .map(|_| AtomicU32::new(0))
                .collect(),
            frames: AtomicUsize::new(0),
            dropped: AtomicU64::new(0),
            invalid_inputs: AtomicU64::new(0),
        }
    }

    /// Channels recorded: one or two.
    pub fn channels(&self) -> usize {
        self.channels
    }

    /// Frames the recording can hold.
    pub fn capacity(&self) -> usize {
        self.samples.len() / self.channels
    }

    /// Frames recorded so far.
    pub fn frames(&self) -> usize {
        self.frames.load(Ordering::Acquire)
    }

    /// Frames not recorded because the recording was full.
    pub fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }

    /// Blocks refused because their format or length was not the graph's.
    pub fn invalid_inputs(&self) -> u64 {
        self.invalid_inputs.load(Ordering::Relaxed)
    }

    /// The first `frames` recorded frames (at most what is recorded), planar. Off the
    /// audio thread: allocates.
    pub fn read(&self, frames: usize) -> Vec<Vec<f32>> {
        let frames = frames.min(self.frames());
        (0..self.channels)
            .map(|c| {
                (0..frames)
                    .map(|f| {
                        f32::from_bits(self.samples[f * self.channels + c].load(Ordering::Relaxed))
                    })
                    .collect()
            })
            .collect()
    }

    /// Appends `frames` frames of `chans` (one slice per graph channel). Single
    /// writer: the probe's process.
    fn push(&self, chans: &[&[f32]], frames: usize) {
        let at = self.frames.load(Ordering::Relaxed);
        let room = self.capacity().saturating_sub(at);
        let take = frames.min(room);
        if take < frames {
            self.dropped
                .fetch_add((frames - take) as u64, Ordering::Relaxed);
        }
        if take == 0 {
            return;
        }
        let n = self.channels;
        // A mono graph records its one channel; a wider graph its first two.
        for f in 0..take {
            for c in 0..n {
                let s = chans
                    .get(c)
                    .or_else(|| chans.first())
                    .and_then(|ch| ch.get(f))
                    .copied()
                    .unwrap_or(0.0);
                self.samples[(at + f) * n + c].store(s.to_bits(), Ordering::Relaxed);
            }
        }
        self.frames.store(at + take, Ordering::Release);
    }
}

/// A sink that records the block on its input (ADR-0236 decision 4).
///
/// It is a parallel tap: it reads its producer's block and changes nothing. It exists
/// only while a voice check runs (ADR-0013).
pub struct VoiceCheckProbeNode {
    desc: NodeDescriptor,
    config: AudioGraphConfig,
    recording: Arc<VoiceCheckRecording>,
}

impl VoiceCheckProbeNode {
    /// A probe for blocks of `config` that records `frames` frames. Allocates; call off
    /// the audio thread.
    pub fn new(config: AudioGraphConfig, frames: usize) -> (Self, Arc<VoiceCheckRecording>) {
        let recording = Arc::new(VoiceCheckRecording::new(
            config.format.channels.channels(),
            frames,
        ));
        let node = Self {
            desc: voice_check_probe_descriptor(),
            config,
            recording: Arc::clone(&recording),
        };
        (node, recording)
    }
}

impl<X: Runtime> Node<X> for VoiceCheckProbeNode {
    fn descriptor(&self) -> &NodeDescriptor {
        &self.desc
    }

    fn prepare(&mut self, _ctx: &mut PrepareCtx<'_, X>) -> Result<(), NodeError> {
        Ok(())
    }

    fn process(&mut self, ctx: &mut ProcessCtx<'_, X>) -> Result<(), NodeError> {
        let Some(block) = ctx.inputs().audio(0, 0) else {
            return Ok(());
        };
        let frames = block.frames();
        if block.format() != self.config.format || frames > self.config.block_frames as usize {
            self.recording
                .invalid_inputs
                .fetch_add(1, Ordering::Relaxed);
            return Ok(());
        }
        let mut chans: [&[f32]; VOICE_CHECK_CHANNELS] = [&[]; VOICE_CHECK_CHANNELS];
        let n = self
            .config
            .format
            .channels
            .channels()
            .min(VOICE_CHECK_CHANNELS);
        for (c, slot) in chans.iter_mut().enumerate().take(n) {
            *slot = block.channel(c).unwrap_or(&[]);
        }
        self.recording.push(&chans[..n], frames);
        Ok(())
    }

    fn release(&mut self, _ctx: &mut PrepareCtx<'_, X>) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_descriptor_is_a_valid_audio_output() {
        let d = voice_check_probe_descriptor();
        assert_eq!(d.kind, NodeKind::Output);
        assert!(d.validate().is_ok(), "{:?}", d.validate());
        let (node, rec) = VoiceCheckProbeNode::new(AudioGraphConfig::default(), 4_800);
        assert_eq!(Node::<()>::descriptor(&node), &d);
        assert_eq!(rec.channels(), 2);
        assert_eq!(rec.capacity(), 4_800);
        assert_eq!(rec.frames(), 0);
    }

    #[test]
    fn frames_are_kept_in_order_and_the_rest_is_dropped() {
        let rec = VoiceCheckRecording::new(2, 5);
        let left = [0.1f32, 0.2, 0.3];
        let right = [-0.1f32, -0.2, -0.3];
        rec.push(&[&left, &right], 3);
        rec.push(&[&left, &right], 3);
        assert_eq!(rec.frames(), 5);
        assert_eq!(rec.dropped(), 1);
        let got = rec.read(10);
        assert_eq!(got[0], vec![0.1, 0.2, 0.3, 0.1, 0.2]);
        assert_eq!(got[1], vec![-0.1, -0.2, -0.3, -0.1, -0.2]);
        assert_eq!(rec.read(2)[0], vec![0.1, 0.2]);
    }

    #[test]
    fn a_mono_graph_records_one_channel() {
        let rec = VoiceCheckRecording::new(1, 4);
        rec.push(&[&[0.5f32, 0.25]], 2);
        assert_eq!(rec.read(4), vec![vec![0.5, 0.25]]);
    }
}
