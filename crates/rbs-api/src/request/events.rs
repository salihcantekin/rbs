//! Control requests for event subscriptions (`events.subscribe`, `events.unsubscribe`).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::event::Topic;

/// `events.subscribe`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Subscribe {
    /// Topics to add.
    pub topics: Vec<Topic>,
    /// Sampling rates in Hz for latest-value topics; capped per topic.
    #[serde(default)]
    #[cfg_attr(feature = "schema", schemars(schema_with = "topic_rates"))]
    pub rates: BTreeMap<Topic, u32>,
}

/// The schema of [`Subscribe::rates`]: keys are topic names. `schemars` writes a map
/// with any key for a key type whose schema is a `oneOf` (found by the
/// `fuzz_requests` durability test).
#[cfg(feature = "schema")]
fn topic_rates(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
    let topic = generator.subschema_for::<Topic>();
    let rate = generator.subschema_for::<u32>();
    schemars::json_schema!({
        "type": "object",
        "propertyNames": topic,
        "additionalProperties": rate,
    })
}

/// `events.unsubscribe`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Unsubscribe {
    /// Topics to drop.
    pub topics: Vec<Topic>,
}
