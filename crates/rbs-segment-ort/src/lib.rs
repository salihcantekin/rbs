//! ONNX Runtime person segmentation as a backend of the person mask port
//! (`rbs-segment`; ADR-0179 decisions 3, 8 and 13, `docs/specs/person-mask-port.md`).
//!
//! The backend runs one of three networks per quality level through ONNX Runtime, on the
//! GPU through DirectML on Windows and on the processor elsewhere (a way to test; Linux is
//! not a supported target of the first versions). Everything is optional data and loaded
//! on use (principle P13): the ONNX Runtime library and the model files are found by the
//! composition root, nothing is loaded by `probe`, and no thread exists before `warm`.
//!
//! | Level | Network | Input | Why |
//! | --- | --- | --- | --- |
//! | Low | MediaPipe selfie segmentation | 256x256 | about 1.8 ms on an RTX 4090 |
//! | Medium | MODNet (webcam) | the small picture, sides rounded to 32 | about 6.3 ms |
//! | High | Robust Video Matting, MobileNetV3 | the small picture | about 11 ms, best edges |
//!
//! High prefers the half-precision RVM copy on the GPU when the user has put it in the
//! model folder, and falls back to the full-precision one when it is missing, fails its
//! check or its session cannot start (an older GPU or driver without 16-bit support).
//!
//! Models are data, not code: a [`ModelSource`] lends their checked bytes, so a path from
//! a scene document is never a model (spec rule 10).

#![forbid(unsafe_code)]

mod gpu;
mod net;
mod session;

use std::path::PathBuf;
use std::sync::Arc;

use rbs_core::media::MemoryKind;
use rbs_segment::{
    BackendInfo, ComputeUnit, CostHint, LevelId, PersonMaskBackend, PersonMaskSession,
    QualityLevel, SegmentError, SegmentHost, SessionRequest,
};

pub use gpu::GpuChoice;
pub use net::{Choice, Net, choices, spec_of};

/// Whether sessions prefer a half-precision model: on the GPU (DirectML), where it halves
/// the memory traffic; the processor runs half precision slower.
const PREFER_HALF: bool = cfg!(windows);

/// The type id of this backend in the registry (ADR-0162).
pub const TYPE_ID: &str = "org.rbs.segment.onnx";

/// Where the models come from. The composition root implements it over its model folder
/// and checks size and hash before `load` returns bytes.
pub trait ModelSource: Send + Sync {
    /// Whether a model of this name is there. Cheap: a file check, no read.
    fn exists(&self, name: &str) -> bool;
    /// The checked bytes of the model, or `None` when it is missing or fails its check.
    fn load(&self, name: &str) -> Option<Arc<[u8]>>;
}

/// The ONNX Runtime backend.
pub struct OrtBackend {
    models: Arc<dyn ModelSource>,
    runtime: PathBuf,
    gpu: GpuChoice,
}

impl OrtBackend {
    /// Creates the backend: `runtime` is the ONNX Runtime library file (`onnxruntime.dll`
    /// with DirectML on Windows), `models` lends the networks.
    pub fn new(runtime: impl Into<PathBuf>, models: Arc<dyn ModelSource>) -> Self {
        Self {
            models,
            runtime: runtime.into(),
            gpu: GpuChoice::default(),
        }
    }

    /// The adapter choice sessions read when they open: the composition root sets the
    /// studio's adapter on it once the GPU context exists (Windows, DirectML).
    pub fn gpu_choice(&self) -> GpuChoice {
        self.gpu.clone()
    }
}

impl PersonMaskBackend for OrtBackend {
    fn type_id(&self) -> &'static str {
        TYPE_ID
    }

    fn probe(&self, _host: &dyn SegmentHost) -> BackendInfo {
        if !self.runtime.is_file() {
            return BackendInfo::unavailable();
        }
        let levels: Vec<QualityLevel> = [LevelId::Low, LevelId::Medium, LevelId::High]
            .into_iter()
            .filter_map(spec_of)
            .filter(|spec| !choices(spec, PREFER_HALF, |name| self.models.exists(name)).is_empty())
            .map(|spec| {
                QualityLevel::new(
                    spec.level,
                    CostHint::new(spec.gpu_ms, ComputeUnit::Gpu, spec.note),
                )
            })
            .collect();
        if levels.is_empty() {
            return BackendInfo::unavailable();
        }
        let mut info = BackendInfo::unavailable();
        info.available = true;
        info.temporal = levels.iter().any(|l| l.id == LevelId::High);
        info.levels = levels;
        info.input = MemoryKind::System;
        info.output = MemoryKind::System;
        info.hardware_assisted = cfg!(windows);
        info
    }

    fn open(&self, request: SessionRequest) -> Result<Box<dyn PersonMaskSession>, SegmentError> {
        let spec = spec_of(request.level).ok_or(SegmentError::Unsupported {
            level: request.level,
        })?;
        let unsupported = SegmentError::Unsupported {
            level: request.level,
        };
        // The first model that loads and passes its check; the worker tries the rest
        // only if this one's session cannot start.
        let mut candidates = choices(&spec, PREFER_HALF, |name| self.models.exists(name));
        let first = loop {
            if candidates.is_empty() {
                return Err(unsupported);
            }
            let choice = candidates.remove(0);
            if let Some(bytes) = self.models.load(choice.name) {
                break (choice, bytes);
            }
        };
        Ok(Box::new(session::OrtSession::new(
            spec,
            first,
            session::Fallbacks {
                models: Arc::clone(&self.models),
                rest: candidates,
            },
            session::Runtime {
                path: self.runtime.clone(),
                device: gpu::dml_device(self.gpu.get()),
            },
            request.input_size,
        )))
    }
}
