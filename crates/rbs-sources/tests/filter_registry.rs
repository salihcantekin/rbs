//! A filter type registered in the session's registry at start-up (another engine
//! crate, later a plugin) is a node type of every rebuilt table (ADR-0162 decision 4,
//! step 1). Own test binary: it installs the session's registry.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use std::borrow::Cow;
use std::sync::Arc;

use rbs_filters::{
    Field, FilterRegistry, FilterType, Pass, PassSource, Scale, Uniforms, Values, registry,
};
use rbs_graph::node::NodeTypeId;
use rbs_sources::SourceTypes;

/// A type whose schema and shader are owned, as one read from a manifest would be.
struct Tint {
    fields: Vec<Field>,
    passes: Vec<Pass>,
}

impl FilterType for Tint {
    fn type_id(&self) -> NodeTypeId {
        NodeTypeId::new_static("com.example.tint")
    }
    fn name(&self) -> &str {
        "Tint"
    }
    fn fields(&self) -> &[Field] {
        &self.fields
    }
    fn passes(&self) -> &[Pass] {
        &self.passes
    }
    fn uniforms(&self, values: &Values, _input: [u32; 2], out: &mut [Uniforms]) {
        if let Some(u) = out.first_mut() {
            u.0[0] = [values.number(0), 0.0, 0.0, 0.0];
        }
    }
}

#[test]
fn a_registered_type_is_in_every_rebuilt_node_table() {
    let tint = Tint {
        fields: vec![Field::number("amount", "Amount", 0.0, 1.0, 0.5, 0.01, "")],
        passes: vec![Pass {
            shader: Cow::Owned(
                "@fragment fn fs_main(in: FilterIn) -> @location(0) vec4<f32> \
                 { return sample_linear(in.uv); }"
                    .to_owned(),
            ),
            target: Scale::Full,
            source: PassSource::Input,
        }],
    };
    let mut filters = FilterRegistry::with_builtins();
    filters.register(Arc::new(tint)).unwrap();
    rbs_filters::install(filters).unwrap();
    // Installed once: a second install is handed back.
    assert!(rbs_filters::install(FilterRegistry::empty()).is_err());
    assert!(registry().find("com.example.tint").is_some());

    let types = SourceTypes::new();
    for _ in 0..2 {
        let table = types.node_types();
        assert!(
            table.ids().any(|id| id.as_str() == "com.example.tint"),
            "the registered type is a node type"
        );
        assert!(table.ids().any(|id| id.as_str() == "org.rbs.filter.blur"));
    }
}
