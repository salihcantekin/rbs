//! The adapters an SRT source uses, as the composition root registers them (spec
//! `srt-source.md`, "Worker pipeline"): the ingest adapters and the AAC decoder
//! factory. The live video decoders are the guest's ([`GuestDecoding`]), registered
//! once for both types. Registering opens nothing (P13).

use std::sync::Arc;

use rbs_codec::{AudioDecoderFactory, CreateError};
use rbs_core::capability::{Constraint, Requirement};
use rbs_core::registry::Registry;
use rbs_ingest::IngestFactory;

use crate::guest::GuestDecoding;

/// The registered ingest adapters and AAC decoder. Cheap to clone.
#[derive(Clone, Default)]
pub struct SrtDecoding {
    ingest: Option<Arc<Registry<dyn IngestFactory>>>,
    aac: Option<Arc<dyn AudioDecoderFactory>>,
}

impl std::fmt::Debug for SrtDecoding {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SrtDecoding")
            .field("ingest", &self.ingest.is_some())
            .field("aac", &self.aac.is_some())
            .finish()
    }
}

/// What an ingest adapter must declare to serve the type.
fn srt_requirement() -> Requirement {
    Requirement::new().with(
        rbs_ingest::caps::SCHEMES,
        Constraint::Includes(rbs_ingest::caps::SCHEME_SRT.to_owned()),
    )
}

impl SrtDecoding {
    /// Uses `registry` (probed by the caller) for the network side.
    pub fn set_ingest(&mut self, registry: Registry<dyn IngestFactory>) {
        self.ingest = Some(Arc::new(registry));
    }

    /// Adds one ingest adapter to a registry of its own, probing it (a probe opens
    /// nothing, ingest-port invariant 2). Replaces what [`Self::set_ingest`] set.
    pub fn add_ingest(&mut self, factory: Arc<dyn IngestFactory>) {
        let mut registry: Registry<dyn IngestFactory> = Registry::new();
        if let Some(old) = self.ingest.take() {
            for f in old.select(&Requirement::new()).candidates {
                let _ = registry.register(f);
            }
        }
        let _ = registry.register(factory);
        registry.probe_all();
        self.ingest = Some(Arc::new(registry));
    }

    /// Sets the AAC decoder factory.
    pub fn set_aac(&mut self, factory: Arc<dyn AudioDecoderFactory>) {
        self.aac = Some(factory);
    }

    /// The best ingest adapter for `srt`, if any.
    pub fn ingest(&self) -> Option<Arc<dyn IngestFactory>> {
        self.ingest
            .as_ref()?
            .select(&srt_requirement())
            .candidates
            .into_iter()
            .next()
    }

    /// The AAC decoder factory, if set.
    pub fn aac(&self) -> Option<Arc<dyn AudioDecoderFactory>> {
        self.aac.clone()
    }

    /// True when an SRT source can run: an ingest adapter for `srt`, the AAC decoder
    /// and a live video decoder in `video`.
    pub fn is_complete(&self, video: &GuestDecoding) -> bool {
        self.ingest().is_some() && self.aac.is_some() && video.has_video()
    }

    /// `Unsupported` naming what is missing, for an instantiate refusal.
    pub fn missing(&self, video: &GuestDecoding) -> Option<CreateError> {
        let what = if self.ingest().is_none() {
            "no SRT ingest adapter"
        } else if self.aac.is_none() {
            "no AAC decoder"
        } else if !video.has_video() {
            "no live video decoder"
        } else {
            return None;
        };
        Some(CreateError::Unsupported { what: what.into() })
    }
}
