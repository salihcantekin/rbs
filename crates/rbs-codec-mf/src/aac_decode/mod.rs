//! Live AAC decoder for the RBS audio decoder port (`docs/specs/backend-ports.md`,
//! "Live decoders", ADR-0275 decision 7) over Microsoft's AAC decoder MFT
//! (`CLSID_CMSAACDecMFT`).
//!
//! - Input: one ADTS frame per packet (`BitstreamFormat::Adts`), or one raw access
//!   unit (`Raw`) of the stream the configuration's `AudioSpecificConfig` describes;
//!   AAC LC or HE-AAC, 1 or 2 channels. Framing and every header are checked with
//!   `rbs_codec::aac` before the MFT sees the bytes. The MFT always gets raw access
//!   units (`MF_MT_AAC_PAYLOAD_TYPE` 0) and an `AudioSpecificConfig` in
//!   `MF_MT_USER_DATA` after the `HEAACWAVEINFO` fields; a core rate of 24 kHz or less
//!   is signalled as HE-AAC (explicit SBR, see `rbs_codec::aac`).
//! - Output: interleaved `f32`; the MFT's float output when it offers one, otherwise
//!   its 16-bit PCM converted. `format()` is the configured format until the first
//!   decode that gives samples, then the MFT's output type. A packet of another stream
//!   before that first decode reopens the MFT for it; after it, it is `InvalidInput`
//!   and the caller recreates the session.
//! - `conceal` replays the last decoded packet faded to silence, then silence, in
//!   whole packets (1024 frames, 2048 with SBR).
//! - Synchronous, on the calling thread: no threads, no callbacks. `decode` does not
//!   allocate once the session runs, except a new input sample if the MFT still holds
//!   the previous one (counted, never seen with Microsoft's decoder).
//!
//! The factory does nothing until `create`; `probe` creates the MFT once and caches
//! the answer.

#[cfg(windows)]
mod win;

#[cfg(windows)]
pub use win::MfAacDecoder;

use rbs_codec::aac::{MAX_CHANNELS, SAMPLE_RATES};
use rbs_codec::{AudioDecoder, AudioDecoderConfig, AudioDecoderFactory, CreateError, caps};
use rbs_core::capability::{CapabilitySet, CapabilityValue};
use rbs_core::media::CodecId;
use rbs_core::registry::{AdapterFactory, AdapterId, ProbeError};

/// Adapter id of the AAC decoder.
pub const AAC_DECODER_ADAPTER_ID: &str = "org.rbs.codec.mf-aac-decode";

/// Coded sample rates the decoder declares: 8 to 48 kHz.
const RATES: std::ops::RangeInclusive<usize> = 3..=11;

/// Factory of Media Foundation live AAC decoder sessions.
#[derive(Debug, Default)]
pub struct MfAacDecoderFactory;

impl MfAacDecoderFactory {
    /// Creates the factory. Does nothing until used.
    pub fn new() -> Self {
        Self
    }

    /// Creates a session with its concrete type.
    #[cfg(windows)]
    pub fn create_session(&self, config: &AudioDecoderConfig) -> Result<MfAacDecoder, CreateError> {
        MfAacDecoder::open(config)
    }
}

/// What the decoder declares when Media Foundation has it.
pub fn aac_decoder_capabilities() -> CapabilitySet {
    let rates = SAMPLE_RATES
        .get(RATES)
        .unwrap_or_default()
        .iter()
        .map(u32::to_string)
        .collect();
    CapabilitySet::new()
        .with(caps::HARDWARE, CapabilityValue::Flag(false))
        .with(
            caps::AUDIO_DECODE,
            CapabilityValue::Set(vec![CodecId::Aac.as_str().to_owned()]),
        )
        .with(caps::AUDIO_SAMPLE_RATES, CapabilityValue::Set(rates))
        .with(
            caps::AUDIO_CHANNELS_MAX,
            CapabilityValue::Int(MAX_CHANNELS as i64),
        )
}

impl AdapterFactory for MfAacDecoderFactory {
    fn id(&self) -> AdapterId {
        AdapterId::new(AAC_DECODER_ADAPTER_ID)
    }

    fn display_name(&self) -> &str {
        "Media Foundation AAC decoder"
    }

    fn probe(&self) -> Result<CapabilitySet, ProbeError> {
        #[cfg(windows)]
        {
            // N editions without the Media Feature Pack have no decoder. The answer
            // cannot change while the process runs.
            static AVAILABLE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
            let available = *AVAILABLE.get_or_init(|| win::create_mft().is_ok());
            Ok(if available {
                aac_decoder_capabilities()
            } else {
                CapabilitySet::new()
            })
        }
        #[cfg(not(windows))]
        {
            Ok(CapabilitySet::new())
        }
    }
}

impl AudioDecoderFactory for MfAacDecoderFactory {
    fn create(&self, config: &AudioDecoderConfig) -> Result<Box<dyn AudioDecoder>, CreateError> {
        #[cfg(windows)]
        {
            Ok(Box::new(self.create_session(config)?))
        }
        #[cfg(not(windows))]
        {
            // Checked anyway, so a bad configuration reads the same on every platform.
            rbs_codec::aac::AacInput::new(config)?;
            Err(CreateError::Unsupported {
                what: "Media Foundation is only available on Windows".into(),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn declares_aac_at_8_to_48_khz_and_two_channels() {
        let c = aac_decoder_capabilities();
        let rates = rbs_core::conformance::set_values(&c, &caps::AUDIO_SAMPLE_RATES);
        assert_eq!(rates.first().map(String::as_str), Some("48000"));
        assert_eq!(rates.last().map(String::as_str), Some("8000"));
        assert_eq!(
            rbs_core::conformance::set_values(&c, &caps::AUDIO_DECODE),
            vec!["aac".to_owned()]
        );
    }
}
