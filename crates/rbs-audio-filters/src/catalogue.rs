//! The audio filter type registry (ADR-0162 decision 4, step 1; spec
//! `audio-filters.md`, "Registry").
//!
//! Every audio filter type, built-in or added later (a plugin), is registered here and
//! found by its type id. A type is registered as listed (the UI offers it) or hidden
//! (the host adds it itself, as echo cancellation, ADR-0207). The session has one
//! registry, filled at start-up by the composition root ([`install`]) and kept until
//! the process ends; [`registry`] reads it. A registry of one's own
//! ([`AudioFilterRegistry::with_builtins`]) is for tests and tools.

use std::fmt;
use std::sync::{Arc, OnceLock};

use crate::compressor::Compressor;
use crate::ducker::Ducker;
use crate::echo::EchoCancel;
use crate::equaliser::Equaliser;
use crate::gain::Gain;
use crate::gate::NoiseGate;
use crate::leveler::Leveler;
use crate::limiter::Limiter;
use crate::noise::NoiseSuppression;
use crate::{AudioFilterType, MAX_FIELDS};

/// Why an audio filter type was not registered.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegisterError {
    /// A type with this id is registered already.
    Duplicate(String),
    /// The type's schema breaks the contract; the reason is a short English phrase.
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
            RegisterError::Duplicate(id) => {
                write!(f, "audio filter type {id:?} is registered already")
            }
            RegisterError::Invalid { type_id, reason } => {
                write!(f, "audio filter type {type_id:?} is not valid: {reason}")
            }
        }
    }
}

impl std::error::Error for RegisterError {}

/// Whether the UI offers a type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Listing {
    /// Offered to the user, in registry order.
    Listed,
    /// Not offered; the host adds it itself and finds it by id.
    Hidden,
}

/// Audio filter types by id, in the order the UI lists them.
#[derive(Clone, Default)]
pub struct AudioFilterRegistry {
    types: Vec<(Arc<dyn AudioFilterType>, Listing)>,
}

impl fmt::Debug for AudioFilterRegistry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list()
            .entries(self.types.iter().map(|(t, l)| (t.type_id(), *l)))
            .finish()
    }
}

impl AudioFilterRegistry {
    /// A registry with no types.
    pub fn empty() -> Self {
        Self::default()
    }

    /// A registry holding the built-in types of this crate: the listed ones in the
    /// order the UI lists them, then echo cancellation, hidden.
    pub fn with_builtins() -> Self {
        let listed: [Arc<dyn AudioFilterType>; 8] = [
            Arc::new(Gain),
            Arc::new(NoiseGate),
            Arc::new(Ducker),
            Arc::new(NoiseSuppression),
            Arc::new(Compressor),
            Arc::new(Limiter),
            Arc::new(Equaliser),
            Arc::new(Leveler),
        ];
        let mut types: Vec<_> = listed.into_iter().map(|t| (t, Listing::Listed)).collect();
        types.push((Arc::new(EchoCancel), Listing::Hidden));
        Self { types }
    }

    /// Adds `ty` after the types already registered. Refused when its id is taken or
    /// its schema breaks the contract (field count, keys, ranges, defaults).
    pub fn register(
        &mut self,
        ty: Arc<dyn AudioFilterType>,
        listing: Listing,
    ) -> Result<(), RegisterError> {
        let id = ty.type_id();
        if self.find(id.as_str()).is_some() {
            return Err(RegisterError::Duplicate(id.as_str().to_owned()));
        }
        rbs_params::check_fields(ty.fields(), MAX_FIELDS).map_err(|reason| {
            RegisterError::Invalid {
                type_id: id.as_str().to_owned(),
                reason,
            }
        })?;
        self.types.push((ty, listing));
        Ok(())
    }

    /// The type with this id, listed or hidden.
    pub fn find(&self, type_id: &str) -> Option<&(dyn AudioFilterType + 'static)> {
        self.get(type_id).map(|t| t.as_ref())
    }

    /// The type with this id, shared.
    pub fn get(&self, type_id: &str) -> Option<&Arc<dyn AudioFilterType>> {
        self.types
            .iter()
            .map(|(t, _)| t)
            .find(|t| t.type_id().as_str() == type_id)
    }

    /// The types the UI lists, in registry order.
    pub fn listed(&self) -> impl Iterator<Item = &(dyn AudioFilterType + 'static)> + '_ {
        self.types
            .iter()
            .filter(|(_, l)| *l == Listing::Listed)
            .map(|(t, _)| -> &(dyn AudioFilterType + 'static) { t.as_ref() })
    }

    /// Every registered type, listed or hidden, in registry order.
    pub fn types(&self) -> impl Iterator<Item = &(dyn AudioFilterType + 'static)> + '_ {
        self.types
            .iter()
            .map(|(t, _)| -> &(dyn AudioFilterType + 'static) { t.as_ref() })
    }
}

static SESSION: OnceLock<AudioFilterRegistry> = OnceLock::new();

/// Makes `registry` the session's registry. Call once at start-up from the composition
/// root, before anything reads [`registry`]; when it is too late or already done, the
/// registry is handed back and nothing changes.
pub fn install(registry: AudioFilterRegistry) -> Result<(), AudioFilterRegistry> {
    let mut slot = Some(registry);
    let _ = SESSION.get_or_init(|| {
        slot.take()
            .unwrap_or_else(AudioFilterRegistry::with_builtins)
    });
    match slot {
        None => Ok(()),
        Some(refused) => Err(refused),
    }
}

/// The session's registry: the one [`install`] set, or the built-in types when nothing
/// was installed before the first read.
pub fn registry() -> &'static AudioFilterRegistry {
    SESSION.get_or_init(AudioFilterRegistry::with_builtins)
}

/// The English labels of the built-in audio filter types (their names, fields, help
/// sentences and option labels), for the translation catalogue (ADR-0213 decision 9,
/// ADR-0273 decision 7). Types a plugin registers are not included.
pub fn label_entries() -> Vec<rbs_params::labels::LabelEntry> {
    let mut out = Vec::new();
    for ty in AudioFilterRegistry::with_builtins().types() {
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
    fn built_in_audio_filter_labels_are_collected_without_clashes() {
        let labels = label_entries();
        assert!(labels.iter().any(|e| e.msgid == "Noise gate"));
        assert_eq!(rbs_params::labels::conflict(&labels), None);
    }
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;

    use rbs_graph::node::NodeTypeId;

    use super::*;
    use crate::{AudioDsp, DspSetup, Field, ParamError, Value, Values};

    #[test]
    fn echo_cancellation_is_found_by_id_but_not_listed() {
        let reg = AudioFilterRegistry::with_builtins();
        let id = crate::echo::ECHO_CANCEL;
        assert!(reg.find(id).is_some());
        assert!(reg.listed().all(|t| t.type_id().as_str() != id));
        assert!(reg.types().any(|t| t.type_id().as_str() == id));
    }

    #[test]
    fn builtin_ids_are_unique() {
        let reg = AudioFilterRegistry::with_builtins();
        for t in reg.types() {
            assert_eq!(
                reg.find(t.type_id().as_str()).map(|f| f.name()),
                Some(t.name())
            );
        }
    }

    /// A type whose schema was read at run time, as a plugin's would be.
    struct Runtime {
        name: String,
        fields: Vec<Field>,
    }

    impl AudioFilterType for Runtime {
        fn type_id(&self) -> NodeTypeId {
            NodeTypeId::new_static("com.example.trim")
        }
        fn name(&self) -> &str {
            &self.name
        }
        fn fields(&self) -> &[Field] {
            &self.fields
        }
        fn make(&self, _: DspSetup, _: &Values) -> Result<Box<dyn AudioDsp>, ParamError> {
            Err(ParamError::Unsupported("test type"))
        }
    }

    #[test]
    fn a_type_read_at_run_time_registers_once() {
        let mut field = Field::number("x", "X", -12.0, 12.0, 0.0, 0.5, "");
        field.key = Cow::Owned("trim".to_owned());
        if let crate::FieldKind::Number { unit, .. } = &mut field.kind {
            *unit = Cow::Owned("dB".to_owned());
        }
        let ty = Runtime {
            name: "Trim".to_owned(),
            fields: vec![field],
        };
        let mut reg = AudioFilterRegistry::with_builtins();
        let Ok(()) = reg.register(Arc::new(ty), Listing::Listed) else {
            panic!("a valid runtime type registers");
        };
        let Some(t) = reg.find("com.example.trim") else {
            panic!("found by id");
        };
        assert_eq!(t.name(), "Trim");
        assert_eq!(reg.listed().last().map(|t| t.name()), Some("Trim"));
        let Ok(v) = Values::from_pairs(t, [("trim", Value::Number(3.0))]) else {
            panic!("in range");
        };
        assert_eq!(v.number(0), 3.0);
        let again = Runtime {
            name: "Trim".to_owned(),
            fields: Vec::new(),
        };
        assert_eq!(
            reg.register(Arc::new(again), Listing::Hidden),
            Err(RegisterError::Duplicate("com.example.trim".to_owned()))
        );
    }
}
