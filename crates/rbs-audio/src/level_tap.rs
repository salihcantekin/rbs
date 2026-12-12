//! The level tap: measures one source's sound while it is not in the program mix
//! (ADR-0231). It is an output with one audio input that records each block's peak and
//! power into a [`LevelMeter`] and discards the block.

use std::sync::Arc;

use rbs_graph::node::{LinkKind, NodeDescriptor, NodeKind, NodeTypeId, Pin};
use rbs_graph::runtime::{Node, NodeError, PrepareCtx, ProcessCtx, Runtime};

use crate::meter::LevelMeter;

/// Node type id of [`LevelTapNode`].
pub const LEVEL_TAP_NODE_TYPE: &str = "org.rbs.audio.level-tap";

/// The descriptor of level taps: kind `Output`, one audio input "in", no outputs.
pub fn level_tap_descriptor() -> NodeDescriptor {
    NodeDescriptor::new(
        NodeTypeId::new_static(LEVEL_TAP_NODE_TYPE),
        NodeKind::Output,
        vec![Pin::one("in", LinkKind::Audio)],
        vec![],
    )
}

/// An output that records the peak and power of its input into a meter. The meter is
/// the one the mixer strip of the same source fills while the source is heard; the
/// studio never has both (ADR-0231 decision 7). The tap measures before any fader, so
/// a muted source still reads at its input level.
pub struct LevelTapNode {
    desc: NodeDescriptor,
    meter: Arc<LevelMeter>,
}

impl LevelTapNode {
    /// A tap that fills `meter`.
    pub fn new(meter: Arc<LevelMeter>) -> Self {
        Self {
            desc: level_tap_descriptor(),
            meter,
        }
    }
}

impl<X: Runtime> Node<X> for LevelTapNode {
    fn descriptor(&self) -> &NodeDescriptor {
        &self.desc
    }

    fn prepare(&mut self, _ctx: &mut PrepareCtx<'_, X>) -> Result<(), NodeError> {
        Ok(())
    }

    fn process(&mut self, ctx: &mut ProcessCtx<'_, X>) -> Result<(), NodeError> {
        let inputs = ctx.inputs();
        for block in inputs.audios(0).flatten() {
            let frames = block.frames();
            for c in 0..block
                .format()
                .channels
                .channels()
                .min(self.meter.channels())
            {
                let Some(samples) = block.channel(c) else {
                    continue;
                };
                let samples = &samples[..frames.min(samples.len())];
                let mut peak = 0.0f32;
                let mut sum_sq = 0.0f32;
                for &s in samples {
                    peak = peak.max(s.abs());
                    sum_sq += s * s;
                }
                self.meter
                    .record_block(c, peak, sum_sq, samples.len() as u32);
            }
        }
        Ok(())
    }

    fn release(&mut self, _ctx: &mut PrepareCtx<'_, X>) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_descriptor_is_a_valid_audio_output() {
        let tap = LevelTapNode::new(Arc::new(LevelMeter::new(2)));
        let d = level_tap_descriptor();
        assert_eq!(d.kind, NodeKind::Output);
        assert!(d.validate().is_ok(), "{:?}", d.validate());
        assert_eq!(Node::<()>::descriptor(&tap), &d);
    }
}
