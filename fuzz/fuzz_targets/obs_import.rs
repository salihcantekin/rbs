//! The OBS importer on any collection bytes: a typed error or a plan, never the
//! "built collection failed validation" bug path.

#![no_main]

use libfuzzer_sys::fuzz_target;
use rbs_graph::node::NodeTypeId;
use rbs_import_obs::mappers::filters::rbs as filter_types;
use rbs_import_obs::mappers::sources::rbs as source_types;
use rbs_import_obs::{Catalogue, ImportError, Mappers, NoLookup, Options, plan};
use rbs_params::Field;

struct Everything;

impl Catalogue for Everything {
    fn has(&self, type_id: &NodeTypeId) -> bool {
        let t = type_id.as_str();
        source_types::ALL.contains(&t) || filter_types::ALL.iter().any(|(f, _)| *f == t)
    }
    fn fields(&self, _: &NodeTypeId) -> Option<&'static [Field]> {
        None
    }
}

fuzz_target!(|bytes: &[u8]| {
    let result = plan(
        bytes,
        None,
        &Mappers::builtin(),
        &Everything,
        &NoLookup,
        &Options::default(),
    );
    assert!(
        !matches!(result, Err(ImportError::Internal(_))),
        "{:?}",
        result.err()
    );
});
