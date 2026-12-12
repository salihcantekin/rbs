//! Background removal in this build (ADR-0179): which person mask backends exist and
//! the filter type they serve. A composition root: the only place that names a backend.

use std::sync::{Arc, Once};

use rbs_filters_segment::BACKGROUND_REMOVAL;
use rbs_segment::PersonMaskBackend;

/// Installs the backends and the session's filter registry, with the filter added to
/// the built-in types (ADR-0162). Call once at start-up, before anything reads the
/// filter registry; later calls (a studio restart) do nothing. The filter is offered
/// only where a backend can run (`rbs_filters_segment::available`).
pub fn install() {
    install_in(&rbs_remote_settings::config_dir());
}

/// Like [`install`], locating ONNX Runtime and models under `config` (ADR-0230 decision 3).
pub fn install_in(config: &std::path::Path) {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| install_once(config));
}

fn install_once(config: &std::path::Path) {
    // In order of preference: the OS backend first. Windows and the bundled network
    // follow with their measurements (ADR-0179 decision 13).
    let mut backends: Vec<Arc<dyn PersonMaskBackend>> =
        vec![Arc::new(rbs_segment_vision::VisionBackend::new())];
    // The bundled networks through ONNX Runtime, where the user has put the runtime and
    // the models (ADR-0179 decision 8): DirectML on Windows. Listed on every platform;
    // it reports itself unavailable without those files.
    backends.push(Arc::new(rbs_segment_ort::OrtBackend::new(
        crate::segment_models::runtime_file(config),
        Arc::new(crate::segment_models::ModelFolder::new(
            crate::segment_models::models_dir(config),
        )),
    )));
    rbs_filters_segment::install_backends(backends);
    let mut filters = rbs_filters::FilterRegistry::with_builtins();
    if let Err(e) = filters.register(Arc::new(BACKGROUND_REMOVAL)) {
        rbs_core::warn!(
            rbs_core::log::Area::App,
            "background removal not registered: {e}"
        );
    }
    if rbs_filters::install(filters).is_err() {
        rbs_core::warn!(
            rbs_core::log::Area::App,
            "the filter registry was read before start-up installed it"
        );
    }
}
