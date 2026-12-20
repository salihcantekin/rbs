//! The decoders a guest source uses, as the composition root registers them (spec
//! `guest-source.md`): live video decoder factories, best first, and one Opus decoder
//! factory. Making this opens nothing (P13): decoder sessions exist only in a running
//! worker, the video one only while the source is shown.

use std::sync::{Arc, Mutex, OnceLock};

use rbs_codec::{
    AudioDecoderConfig, AudioDecoderFactory, CreateError, DecodeOutput, VideoDecoderConfig,
    VideoDecoderFactory,
};
use rbs_core::media::{AudioFormat, CodecId};

use super::node::GuestDecoders;

/// The registered decoder factories. Cheap to clone.
#[derive(Clone, Default)]
pub struct GuestDecoding {
    video: Vec<Arc<dyn VideoDecoderFactory>>,
    audio: Option<Arc<dyn AudioDecoderFactory>>,
    /// The first video factory's `codec.sessions.max`, probed once when first asked.
    sessions: Arc<OnceLock<Option<u32>>>,
    /// The class policy for guest worker threads (ADR-0243 decision 2).
    thread_policy: Option<Arc<dyn rbs_core::thread::ThreadPolicy>>,
}

impl GuestDecoding {
    /// Adds a video decoder factory after those already added (best first).
    pub fn add_video(&mut self, factory: Arc<dyn VideoDecoderFactory>) {
        self.video.push(factory);
    }

    /// Guest worker threads run in the Responsive class through `policy` (ADR-0243
    /// decision 2).
    pub fn set_thread_policy(&mut self, policy: Arc<dyn rbs_core::thread::ThreadPolicy>) {
        self.thread_policy = Some(policy);
    }

    /// The policy [`Self::set_thread_policy`] set: the guest's return playback thread
    /// uses it too.
    pub fn thread_policy(&self) -> Option<Arc<dyn rbs_core::thread::ThreadPolicy>> {
        self.thread_policy.clone()
    }

    /// Sets the Opus decoder factory.
    pub fn set_audio(&mut self, factory: Arc<dyn AudioDecoderFactory>) {
        self.audio = Some(factory);
    }

    /// How many video decoder sessions the first factory declares it can run
    /// (`codec.sessions.max`), or `None` when it declares no limit or none is
    /// registered. Probed once, on first use (two or more guests shown), never at
    /// registration (P13).
    pub fn sessions_max(&self) -> Option<u32> {
        *self.sessions.get_or_init(|| {
            let caps = self.video.first()?.probe().ok()?;
            match caps.get(&rbs_codec::caps::SESSIONS_MAX) {
                Some(rbs_core::capability::CapabilityValue::Int(n)) => {
                    u32::try_from(*n).ok().filter(|n| *n > 0)
                }
                _ => None,
            }
        })
    }

    /// A new Opus decoder session (the return feed's playback, ADR-0206 decision 9; it
    /// needs no video decoder). `Unsupported` when no Opus factory is set.
    pub fn audio_decoder(&self) -> Result<Box<dyn rbs_codec::AudioDecoder>, CreateError> {
        let audio = self
            .audio
            .as_ref()
            .ok_or_else(|| CreateError::Unsupported {
                what: "no Opus decoder".into(),
            })?;
        audio.create(&AudioDecoderConfig::new(
            CodecId::Opus,
            AudioFormat::STEREO_48K,
        ))
    }

    /// True when some live video decoder factory is registered (the SRT source uses
    /// the same ones, ADR-0275 decision 7).
    pub fn has_video(&self) -> bool {
        !self.video.is_empty()
    }

    /// Makes video decoder sessions from the registered factories, best first, each
    /// decoding to what `output` holds when it is made. For the SRT source, which
    /// shares the guest's video decoders.
    pub fn video_maker(&self, output: Arc<Mutex<DecodeOutput>>) -> super::worker::MakeVideoDecoder {
        let factories = self.video.clone();
        Box::new(move |config: &VideoDecoderConfig| {
            let target = output.lock().map(|o| *o).unwrap_or_default();
            let config = config.clone().with_target(target);
            let mut last = CreateError::Unsupported {
                what: "no live video decoder".into(),
            };
            for f in &factories {
                match f.create(&config) {
                    Ok(d) => return Ok(d),
                    Err(e) => last = e,
                }
            }
            Err(last)
        })
    }

    /// True when a guest source can run: some video factory and the Opus factory.
    pub fn is_complete(&self) -> bool {
        !self.video.is_empty() && self.audio.is_some()
    }

    /// The decoders for one worker: the Opus decoder now, video sessions on demand,
    /// each from the first factory that makes one. Each session decodes to what
    /// `output` holds when it is made (the picture node sets it from the render
    /// device at prepare; system memory until then). `Unsupported` when
    /// [`Self::is_complete`] is false.
    pub fn decoders(&self, output: Arc<Mutex<DecodeOutput>>) -> Result<GuestDecoders, CreateError> {
        let audio = self
            .audio
            .as_ref()
            .ok_or_else(|| CreateError::Unsupported {
                what: "no Opus decoder".into(),
            })?;
        if self.video.is_empty() {
            return Err(CreateError::Unsupported {
                what: "no live video decoder".into(),
            });
        }
        let audio = audio.create(&AudioDecoderConfig::new(
            CodecId::Opus,
            AudioFormat::STEREO_48K,
        ))?;
        let factories = self.video.clone();
        Ok(GuestDecoders {
            video: Box::new(move |config: &VideoDecoderConfig| {
                // Worker thread, once per session. A poisoned slot decodes to system
                // memory, which every importer takes.
                let target = output.lock().map(|o| *o).unwrap_or_default();
                let config = config.clone().with_target(target);
                let mut last = CreateError::Unsupported {
                    what: "no live video decoder".into(),
                };
                for f in &factories {
                    match f.create(&config) {
                        Ok(d) => return Ok(d),
                        Err(e) => last = e,
                    }
                }
                Err(last)
            }),
            audio,
            thread_policy: self.thread_policy.clone(),
        })
    }
}
