//! The filter type registry (ADR-0162 decision 4, step 1; spec `video-filters.md`,
//! "Registry").
//!
//! Every video filter type, built-in or added later (another engine crate, a plugin),
//! is registered here and found by its type id. Code that offers, binds or describes a
//! filter type looks it up in the registry; nothing outside it keeps a list of the
//! built-in types. The session has one registry, filled at start-up by the
//! composition root ([`install`]) and kept until the process ends; [`registry`] reads
//! it. A registry of one's own ([`FilterRegistry::with_builtins`]) is for tests and
//! tools.

use std::fmt;
use std::sync::{Arc, OnceLock};

use crate::catalogue::{Blur, ChromaKey, ColorCorrection, Sharpen};
use crate::pointer::Needs;
use crate::pointer_types::{ClickRings, PointerHalo, PointerZoom};
use crate::types::{FilterType, MAX_FIELDS, MAX_PASSES, PassSource, Scale};

/// Why a filter type was not registered.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegisterError {
    /// A type with this id is registered already.
    Duplicate(String),
    /// The type's schema or passes break the filter type contract; the reason is a
    /// short English phrase.
    Invalid {
        /// The type id.
        type_id: String,
        /// What is wrong.
        reason: String,
    },
}

impl fmt::Display for RegisterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RegisterError::Duplicate(id) => write!(f, "filter type {id:?} is registered already"),
            RegisterError::Invalid { type_id, reason } => {
                write!(f, "filter type {type_id:?} is not valid: {reason}")
            }
        }
    }
}

impl std::error::Error for RegisterError {}

/// Video filter types by id, in the order the UI lists them.
#[derive(Clone, Default)]
pub struct FilterRegistry {
    types: Vec<Arc<dyn FilterType>>,
}

impl fmt::Debug for FilterRegistry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list()
            .entries(self.types.iter().map(|t| t.type_id()))
            .finish()
    }
}

impl FilterRegistry {
    /// A registry with no types.
    pub fn empty() -> Self {
        Self::default()
    }

    /// A registry holding the built-in types of this crate, in the order the UI lists
    /// them.
    pub fn with_builtins() -> Self {
        let builtins: [Arc<dyn FilterType>; 7] = [
            Arc::new(ColorCorrection),
            Arc::new(ChromaKey),
            Arc::new(Blur),
            Arc::new(Sharpen),
            Arc::new(ClickRings),
            Arc::new(PointerHalo),
            Arc::new(PointerZoom),
        ];
        Self {
            types: builtins.into(),
        }
    }

    /// Adds `ty` after the types already registered. Refused when its id is taken or
    /// its schema or passes break the contract (field and pass counts, field keys and
    /// ranges, the first pass sampling the input and the last targeting full size).
    pub fn register(&mut self, ty: Arc<dyn FilterType>) -> Result<(), RegisterError> {
        let id = ty.type_id();
        if self.find(id.as_str()).is_some() {
            return Err(RegisterError::Duplicate(id.as_str().to_owned()));
        }
        check(ty.as_ref()).map_err(|reason| RegisterError::Invalid {
            type_id: id.as_str().to_owned(),
            reason,
        })?;
        self.types.push(ty);
        Ok(())
    }

    /// The type with this id.
    pub fn find(&self, type_id: &str) -> Option<&(dyn FilterType + 'static)> {
        self.get(type_id).map(|t| t.as_ref())
    }

    /// The type with this id, shared: what a [`crate::FilterNode`] holds.
    pub fn get(&self, type_id: &str) -> Option<&Arc<dyn FilterType>> {
        self.types.iter().find(|t| t.type_id().as_str() == type_id)
    }

    /// Every registered type, in the order the UI lists them.
    pub fn types(&self) -> impl ExactSizeIterator<Item = &(dyn FilterType + 'static)> + '_ {
        self.types.iter().map(|t| t.as_ref())
    }

    /// The types a host that `serves` these services can run, in registry order: what
    /// a list offering filter types to a user shows (spec "Pointer types").
    pub fn offered<'a>(
        &'a self,
        serves: Needs,
    ) -> impl Iterator<Item = &'a (dyn FilterType + 'static)> + 'a {
        self.types
            .iter()
            .filter(move |t| serves.contains(t.needs()))
            .map(|t| -> &'a (dyn FilterType + 'static) { t.as_ref() })
    }

    /// How many types are registered.
    pub fn len(&self) -> usize {
        self.types.len()
    }

    /// Whether no type is registered.
    pub fn is_empty(&self) -> bool {
        self.types.is_empty()
    }
}

/// The contract checks [`FilterRegistry::register`] makes, without a GPU (the
/// conformance suite checks the rest by running the type).
fn check(ty: &dyn FilterType) -> Result<(), String> {
    rbs_params::check_fields(ty.fields(), MAX_FIELDS)?;
    let passes = ty.passes();
    if passes.is_empty() || passes.len() > MAX_PASSES {
        return Err(format!("{} passes; 1 to {MAX_PASSES}", passes.len()));
    }
    if passes.first().map(|p| p.source) != Some(PassSource::Input) {
        return Err("the first pass must sample the input".to_owned());
    }
    if passes.last().map(|p| p.target) != Some(Scale::Full) {
        return Err("the last pass must target full size".to_owned());
    }
    Ok(())
}

static SESSION: OnceLock<FilterRegistry> = OnceLock::new();

/// Makes `registry` the session's registry. Call once at start-up from the composition
/// root, before anything reads [`registry`]; when it is too late or already done, the
/// registry is handed back and nothing changes.
pub fn install(registry: FilterRegistry) -> Result<(), FilterRegistry> {
    let mut slot = Some(registry);
    let _ = SESSION.get_or_init(|| slot.take().unwrap_or_else(FilterRegistry::with_builtins));
    match slot {
        None => Ok(()),
        Some(refused) => Err(refused),
    }
}

/// The session's registry: the one [`install`] set, or the built-in types when nothing
/// was installed before the first read.
pub fn registry() -> &'static FilterRegistry {
    SESSION.get_or_init(FilterRegistry::with_builtins)
}

/// The English labels of the built-in video filter types (their names, fields, help
/// sentences and option labels), for the translation catalogue (ADR-0213 decision 9,
/// ADR-0273 decision 7). Types a plugin registers are not included.
pub fn label_entries() -> Vec<rbs_params::labels::LabelEntry> {
    let mut out = Vec::new();
    for ty in FilterRegistry::with_builtins().types() {
        let id = ty.type_id();
        rbs_params::labels::push_name(&mut out, id.as_str(), ty.name());
        rbs_params::labels::push_fields(&mut out, id.as_str(), ty.fields());
    }
    out
}

#[cfg(test)]
mod label_tests {
    use super::*;

    #[test]
    fn built_in_filter_labels_are_collected_without_clashes() {
        let labels = label_entries();
        assert!(!labels.is_empty());
        assert!(labels.iter().any(|e| e.context.starts_with("param.")));
        assert_eq!(rbs_params::labels::conflict(&labels), None);
    }
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;

    use rbs_graph::node::NodeTypeId;

    use super::*;
    use crate::types::{Field, FieldKind, Pass, Uniforms, Value, Values};

    /// A type whose schema and shader were read at run time, as a plugin's would be.
    struct Runtime {
        id: NodeTypeId,
        name: String,
        fields: Vec<Field>,
        passes: Vec<Pass>,
    }

    impl FilterType for Runtime {
        fn type_id(&self) -> NodeTypeId {
            self.id.clone()
        }
        fn name(&self) -> &str {
            &self.name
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

    fn runtime(id: &str) -> Runtime {
        let mut field = Field::number("x", "X", 0.0, 1.0, 0.5, 0.1, "");
        field.key = Cow::Owned("amount".to_owned());
        field.label = Cow::Owned("Amount".to_owned());
        Runtime {
            id: NodeTypeId::new(id),
            name: "Plugin tint".to_owned(),
            fields: vec![field],
            passes: vec![Pass {
                shader: Cow::Owned(
                    "@fragment fn fs_main(in: FilterIn) -> @location(0) vec4<f32> \
                     { return sample_linear(in.uv); }"
                        .to_owned(),
                ),
                target: Scale::Full,
                source: PassSource::Input,
            }],
        }
    }

    #[test]
    fn builtin_ids_are_unique_and_found() {
        let reg = FilterRegistry::with_builtins();
        for t in reg.types() {
            assert_eq!(
                reg.find(t.type_id().as_str()).map(|f| f.name()),
                Some(t.name())
            );
            assert!(check(t).is_ok(), "{}", t.name());
        }
        assert!(reg.find("org.rbs.filter.none").is_none());
    }

    #[test]
    fn only_a_host_that_serves_the_pointer_offers_pointer_types() {
        let reg = FilterRegistry::with_builtins();
        let without: Vec<_> = reg.offered(Needs::NONE).map(|t| t.name()).collect();
        assert_eq!(without.len(), 4);
        assert!(!without.contains(&"Click rings"));
        assert_eq!(reg.offered(Needs::POINTER).count(), reg.len());
    }

    #[test]
    fn a_type_read_at_run_time_registers_and_its_values_work() {
        let mut reg = FilterRegistry::with_builtins();
        let before = reg.len();
        let Ok(()) = reg.register(Arc::new(runtime("com.example.tint"))) else {
            panic!("a valid runtime type registers");
        };
        assert_eq!(reg.len(), before + 1);
        let Some(ty) = reg.find("com.example.tint") else {
            panic!("found by id");
        };
        assert_eq!(ty.name(), "Plugin tint");
        let Ok(values) = Values::from_pairs(ty, [("amount", Value::Number(0.8))]) else {
            panic!("in-range value");
        };
        assert_eq!(values.number(0), 0.8);
        assert_eq!(values.to_pairs(ty), vec![("amount", Value::Number(0.8))]);
        assert!(matches!(
            Values::from_pairs(ty, [("amount", Value::Number(2.0))]),
            Err(crate::ParamError::OutOfRange(k)) if k == "amount"
        ));
        assert!(matches!(ty.fields()[0].kind, FieldKind::Number { .. }));
        // The last one registered is listed last.
        assert_eq!(
            reg.types().last().map(|t| t.type_id()),
            Some(NodeTypeId::new_static("com.example.tint"))
        );
    }

    #[test]
    fn a_taken_id_or_a_broken_type_is_refused() {
        let mut reg = FilterRegistry::with_builtins();
        assert_eq!(
            reg.register(Arc::new(runtime(crate::catalogue::BLUR))),
            Err(RegisterError::Duplicate(crate::catalogue::BLUR.to_owned()))
        );
        let mut no_passes = runtime("com.example.empty");
        no_passes.passes.clear();
        assert!(matches!(
            reg.register(Arc::new(no_passes)),
            Err(RegisterError::Invalid { .. })
        ));
        let mut too_many = runtime("com.example.many");
        let pass = too_many.passes[0].clone();
        too_many.passes = vec![pass; MAX_PASSES + 1];
        assert!(matches!(
            reg.register(Arc::new(too_many)),
            Err(RegisterError::Invalid { .. })
        ));
        let mut bad_key = runtime("com.example.badkey");
        bad_key.fields[0].key = Cow::Owned("Bad Key".to_owned());
        assert!(matches!(
            reg.register(Arc::new(bad_key)),
            Err(RegisterError::Invalid { .. })
        ));
        assert!(reg.find("com.example.empty").is_none());
    }
}
