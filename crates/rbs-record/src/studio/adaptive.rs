//! A stream's video bitrate following the network (ADR-0090 decision 5, stream only).
//!
//! A stream started with [`OutputSettings::adaptive_bitrate`] whose new video chain
//! runs a CBR session of an adapter that lists `bitrate` in `codec.reconfigure` gets
//! the encoder's bitrate channel ([`rbs_nodes::VideoEncoderNode::with_bitrate_changes`],
//! ADR-0139 decision 8). The composition root's controller
//! ([`crate::protection::AdaptiveBitrate`]) decides the bitrate once a second and sets
//! it with [`Studio::set_adaptive_bitrate`]. While another output takes the same
//! encoder (a recording with equal settings, a second destination), the bitrate is the
//! configured one and the stream does not adapt (ADR-0047 decision 6): a shared encoder
//! never follows one output.
//!
//! [`OutputSettings::adaptive_bitrate`]: super::OutputSettings::adaptive_bitrate

use rbs_codec::RateControl;
use rbs_nodes::BitrateTarget;

use super::*;

/// Why a stream that asked to follow the network cannot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdaptUnavailable {
    /// Its rate control is not CBR: VBR or constant quality keep their own rate.
    NotCbr,
    /// Its encoder cannot change the bitrate while it runs.
    NotSupported,
    /// Another output (a recording with the same settings, another destination) takes
    /// the same encoder.
    Shared,
}

/// Where a stream that asked to follow the network stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdaptState {
    /// It may adapt: the bitrate it was started with and the one in use now.
    Ready {
        /// The bitrate of the stream settings, in bits per second.
        configured_bps: u64,
        /// The bitrate asked for last, in bits per second.
        current_bps: u64,
    },
    /// It cannot adapt now, and why.
    Unavailable(AdaptUnavailable),
}

/// The bitrate channel of a chain opened for a stream that adapts.
#[derive(Debug)]
pub(super) struct ChainBitrate {
    target: Arc<BitrateTarget>,
    configured_bps: u64,
    current_bps: u64,
}

/// What an output's start planned for adapting its bitrate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Adaptive {
    /// Not asked (every recording, a stream with the switch off).
    #[default]
    Off,
    /// Asked, on a new chain: [`Studio::adaptive_bitrate`] reads the chain.
    Asked,
    /// Asked, but its start could not give it a channel.
    Refused(AdaptUnavailable),
}

/// The bitrate of a CBR rate control (padded or not), the only kind that adapts.
fn cbr_bps(rate: RateControl) -> Option<u64> {
    match rate {
        RateControl::Cbr { bitrate_bps } | RateControl::CbrPadded { bitrate_bps } => {
            Some(bitrate_bps)
        }
        _ => None,
    }
}

/// The encoder of a new chain for an output asking to adapt: with its bitrate channel
/// when the session is CBR and `chosen` lists `bitrate` in `codec.reconfigure`, else
/// unchanged with the reason.
pub(super) fn plan_new(
    encoder: VideoEncoderNode,
    rate: RateControl,
    adapters: &RecordAdapters,
    chosen: &Chosen,
) -> (VideoEncoderNode, Option<ChainBitrate>, Adaptive) {
    let Some(configured_bps) = cbr_bps(rate) else {
        return (encoder, None, Adaptive::Refused(AdaptUnavailable::NotCbr));
    };
    if !select::declares_bitrate(&adapters.video_encoders, &chosen.adapter) {
        return (
            encoder,
            None,
            Adaptive::Refused(AdaptUnavailable::NotSupported),
        );
    }
    let (encoder, target) = encoder.with_bitrate_changes();
    let chain = ChainBitrate {
        target,
        configured_bps,
        current_bps: configured_bps,
    };
    (encoder, Some(chain), Adaptive::Asked)
}

impl Studio {
    /// Whether the running output `id` can follow the network now. `None` when it is
    /// not running or did not ask ([`OutputSettings::adaptive_bitrate`] off).
    ///
    /// [`OutputSettings::adaptive_bitrate`]: super::OutputSettings::adaptive_bitrate
    pub fn adaptive_bitrate(&self, id: OutputId) -> Option<AdaptState> {
        let r = self.attached(id)?;
        match r.adaptive {
            Adaptive::Off => None,
            Adaptive::Refused(why) => Some(AdaptState::Unavailable(why)),
            Adaptive::Asked => {
                let i = r.video?;
                let chain = self.encoders.chains.video[i].as_ref()?;
                if self.video_chain_users(i) > 1 {
                    return Some(AdaptState::Unavailable(AdaptUnavailable::Shared));
                }
                Some(match &chain.bitrate {
                    Some(b) => AdaptState::Ready {
                        configured_bps: b.configured_bps,
                        current_bps: b.current_bps,
                    },
                    None => AdaptState::Unavailable(AdaptUnavailable::NotSupported),
                })
            }
        }
    }

    /// Asks the encoder of output `id` for `bps` from its next frame on, at most the
    /// configured bitrate. Refused with [`RecordError::NotBound`] unless
    /// [`Studio::adaptive_bitrate`] says `Ready`.
    pub fn set_adaptive_bitrate(&mut self, id: OutputId, bps: u64) -> Result<(), RecordError> {
        if !matches!(self.adaptive_bitrate(id), Some(AdaptState::Ready { .. })) {
            return Err(RecordError::NotBound("adaptive bitrate"));
        }
        let b = self
            .attached(id)
            .and_then(|r| r.video)
            .and_then(|i| self.encoders.chains.video[i].as_mut())
            .and_then(|c| c.bitrate.as_mut())
            .ok_or(RecordError::NotBound("adaptive bitrate"))?;
        let bps = bps.clamp(1, b.configured_bps);
        if bps != b.current_bps {
            b.target.request(bps);
            b.current_bps = bps;
        }
        Ok(())
    }

    /// A second output joined the chain in `slot`: a lowered bitrate goes back to the
    /// configured one before its next frame, so the joining output never gets the
    /// stream's network rate (ADR-0047 decision 6).
    pub(super) fn restore_shared_bitrate(&mut self, slot: usize) {
        if let Some(b) = self.encoders.chains.video[slot]
            .as_mut()
            .and_then(|c| c.bitrate.as_mut())
            && b.current_bps != b.configured_bps
        {
            b.target.request(b.configured_bps);
            b.current_bps = b.configured_bps;
        }
    }
}
