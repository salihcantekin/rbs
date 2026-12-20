//! AudioToolbox adapter for the RBS encoder port (`docs/specs/output-ports.md`):
//! AAC-LC on macOS through Apple's `AudioConverter`.
//!
//! - Input: `f32` blocks of any length, planar or interleaved, mono or stereo at
//!   44.1 or 48 kHz. Samples are buffered into a pre-allocated 1024-frame staging
//!   area; each full frame is handed to the converter synchronously on the calling
//!   thread (no threads of our own, no callbacks on other threads).
//! - Output: raw AAC-LC access units (`BitstreamFormat::Raw`) with a two-byte
//!   `AudioSpecificConfig` as extradata. Each packet is 1024 samples; its timestamp is
//!   the first block's timestamp plus 1024 samples per packet (invariant 8). The
//!   encoder's priming delay (`AudioConverterPrimeInfo::leadingFrames`, 2112 samples
//!   for Apple's encoder) is not signalled yet: the audio is late by that delay, as
//!   the spec's open question on encoder delay describes. `AacSession::priming`
//!   reports it.
//! - A block whose timestamp is a codec frame or more away from the running sample
//!   timeline is a discontinuity: the partial frame is padded with silence, the
//!   converter is drained and reset, and the timeline restarts at the block.
//!
//! The live AAC decoder of the audio decoder port (`docs/specs/backend-ports.md`, "Live
//! decoders", ADR-0275 decision 7), [`AacDecoderFactory`]:
//!
//! - Input: one ADTS frame per packet (`BitstreamFormat::Adts`), or one raw access
//!   unit (`Raw`) of the stream the configuration's `AudioSpecificConfig` describes;
//!   AAC LC or HE-AAC, 1 or 2 channels, checked with `rbs_codec::aac` before
//!   AudioToolbox sees the bytes. The converter gets the `AudioSpecificConfig` in an
//!   MPEG-4 `ES_Descriptor` magic cookie; a core rate of 24 kHz or less is signalled
//!   as HE-AAC (explicit SBR, see `rbs_codec::aac`).
//! - Output: interleaved `Float32` at the stream's output rate (twice the core rate
//!   with SBR) and channels, set by the session, so `format()` is that after the first
//!   decode that gives samples. A packet of another stream before that decode reopens
//!   the converter for it; after it, it is `InvalidInput` and the caller recreates the
//!   session.
//! - `conceal` replays the last decoded packet faded to silence, then silence, in
//!   whole packets (1024 frames, 2048 with SBR). Synchronous on the calling thread; no
//!   allocation per packet with a reserved `out`.
//!
//! On other platforms the factories compile and probe to an empty set.
//!
//! Licence: AudioToolbox is part of macOS; the bindings are MIT OR Apache-2.0 OR Zlib.

/// Adapter id.
pub const ADAPTER_ID: &str = "org.rbs.codec.audiotoolbox";

/// Sample frames per AAC-LC packet.
pub const FRAME_SIZE: u32 = 1024;

/// Sample rates the adapter declares.
pub const SAMPLE_RATES: [u32; 2] = [44_100, 48_000];

mod cookie;
#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "macos")]
mod mac_decode;

pub use platform::AacFactory;

/// The concrete session type.
#[cfg(target_os = "macos")]
pub use mac::AacSession;

/// The concrete decoder session type.
#[cfg(target_os = "macos")]
pub use mac_decode::AacDecoder;

/// Adapter id of the AAC decoder.
pub const DECODER_ADAPTER_ID: &str = "org.rbs.codec.audiotoolbox-aac-decode";

/// Factory of AudioToolbox live AAC decoder sessions. Probing is free.
#[derive(Debug, Default)]
pub struct AacDecoderFactory;

impl AacDecoderFactory {
    /// Creates the factory. Does nothing until used.
    pub fn new() -> Self {
        Self
    }

    /// Creates a session with its concrete type.
    #[cfg(target_os = "macos")]
    pub fn create_session(
        &self,
        config: &rbs_codec::AudioDecoderConfig,
    ) -> Result<AacDecoder, rbs_codec::CreateError> {
        AacDecoder::open(config)
    }
}

/// What the decoder declares on macOS: AAC at coded rates of 8 to 48 kHz, 2 channels.
pub fn decoder_capabilities() -> rbs_core::capability::CapabilitySet {
    use rbs_codec::aac::{MAX_CHANNELS, SAMPLE_RATES};
    use rbs_core::capability::{CapabilitySet, CapabilityValue};
    let rates = SAMPLE_RATES
        .get(3..=11)
        .unwrap_or_default()
        .iter()
        .map(u32::to_string)
        .collect();
    CapabilitySet::new()
        .with(rbs_codec::caps::HARDWARE, CapabilityValue::Flag(false))
        .with(
            rbs_codec::caps::AUDIO_DECODE,
            CapabilityValue::Set(vec![rbs_core::media::CodecId::Aac.as_str().to_owned()]),
        )
        .with(
            rbs_codec::caps::AUDIO_SAMPLE_RATES,
            CapabilityValue::Set(rates),
        )
        .with(
            rbs_codec::caps::AUDIO_CHANNELS_MAX,
            CapabilityValue::Int(MAX_CHANNELS as i64),
        )
}

impl rbs_core::registry::AdapterFactory for AacDecoderFactory {
    fn id(&self) -> rbs_core::registry::AdapterId {
        rbs_core::registry::AdapterId::new(DECODER_ADAPTER_ID)
    }

    fn display_name(&self) -> &str {
        "AudioToolbox AAC decoder"
    }

    fn probe(&self) -> Result<rbs_core::capability::CapabilitySet, rbs_core::registry::ProbeError> {
        // The AAC decoder is part of every supported macOS; nothing to open.
        if cfg!(target_os = "macos") {
            Ok(decoder_capabilities())
        } else {
            Ok(rbs_core::capability::CapabilitySet::new())
        }
    }
}

impl rbs_codec::AudioDecoderFactory for AacDecoderFactory {
    fn create(
        &self,
        config: &rbs_codec::AudioDecoderConfig,
    ) -> Result<Box<dyn rbs_codec::AudioDecoder>, rbs_codec::CreateError> {
        #[cfg(target_os = "macos")]
        {
            Ok(Box::new(self.create_session(config)?))
        }
        #[cfg(not(target_os = "macos"))]
        {
            // Checked anyway, so a bad configuration reads the same on every platform.
            rbs_codec::aac::AacInput::new(config)?;
            Err(rbs_codec::CreateError::Unsupported {
                what: "AudioToolbox is only available on macOS".into(),
            })
        }
    }
}

#[cfg(target_os = "macos")]
mod platform {
    pub use crate::mac::AacFactory;
}

#[cfg(not(target_os = "macos"))]
mod platform {
    use rbs_codec::{AudioEncoder, AudioEncoderConfig, AudioEncoderFactory, CreateError};
    use rbs_core::capability::CapabilitySet;
    use rbs_core::registry::{AdapterFactory, AdapterId, ProbeError};

    /// Factory of the AudioToolbox AAC adapter. Unavailable on this platform.
    #[derive(Debug, Default)]
    pub struct AacFactory;

    impl AacFactory {
        /// Creates the factory.
        pub fn new() -> Self {
            Self
        }
    }

    impl AdapterFactory for AacFactory {
        fn id(&self) -> AdapterId {
            AdapterId::new(crate::ADAPTER_ID)
        }

        fn display_name(&self) -> &str {
            "AudioToolbox AAC (unavailable on this platform)"
        }

        fn probe(&self) -> Result<CapabilitySet, ProbeError> {
            Ok(CapabilitySet::new())
        }
    }

    impl AudioEncoderFactory for AacFactory {
        fn create(&self, _: &AudioEncoderConfig) -> Result<Box<dyn AudioEncoder>, CreateError> {
            Err(CreateError::Unsupported {
                what: "AudioToolbox is only available on macOS".into(),
            })
        }
    }
}
