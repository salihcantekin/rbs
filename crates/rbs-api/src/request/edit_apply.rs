//! `edit.apply` (protocol 1.164, ADR-0052 decision 7): several undoable scene edits
//! applied all or none as one undo step.

use serde::{Deserialize, Serialize};

/// The most operations one `edit.apply` takes.
pub const EDIT_APPLY_MAX_OPERATIONS: usize = 64;

/// The longest undo step name, in characters.
pub const EDIT_APPLY_MAX_LABEL: usize = 100;

/// The methods an `edit.apply` operation may name: undoable scene edits only. The
/// list grows only with a spec change.
pub const EDIT_APPLY_METHODS: &[&str] = &[
    "scene.add",
    "scene.rename",
    "source.add",
    "source.rename",
    "source.set_settings",
    "item.add",
    "item.set_box",
    "item.set_visible",
    "item.set_style",
];

/// `edit.apply` (protocol 1.164).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct EditApply {
    /// The undo step's name: 1 to 100 characters, not only spaces.
    pub label: String,
    /// 1 to 64 requests, applied in order.
    pub operations: Vec<EditOperation>,
}

/// One operation of an `edit.apply`: a request in its wire form.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct EditOperation {
    /// One of `scene.add`, `scene.rename`, `source.add`, `source.rename`,
    /// `source.set_settings`, `item.add`, `item.set_box`, `item.set_visible`.
    pub method: String,
    /// Its parameters. `scene`, `source` or `item` given as `{"$from": n, "field":
    /// "name"}` is the number at `field` of the answer of the earlier operation `n`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<serde_json::Map<String, serde_json::Value>>,
}

/// `edit.apply`'s answer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct EditApplied {
    /// Each operation's own answer, in order.
    pub results: Vec<serde_json::Value>,
}

/// Why a reference could not be resolved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BadReference(pub String);

/// The parameters a reference may stand for: the ids an earlier operation answers.
pub const EDIT_APPLY_REFERENCE_KEYS: &[&str] = &["scene", "source", "item"];

/// Replaces `{"$from": n, "field": "name"}` in the id parameters of `params` (`scene`,
/// `source`, `item`) with the number at `field` of `results[n]`, the answers of the
/// operations before this one. Every other value is taken as it is.
pub fn resolve_references(
    params: &mut serde_json::Map<String, serde_json::Value>,
    results: &[serde_json::Value],
) -> Result<(), BadReference> {
    for (key, value) in params.iter_mut() {
        if !EDIT_APPLY_REFERENCE_KEYS.contains(&key.as_str()) {
            continue;
        }
        let Some(map) = value.as_object() else {
            continue;
        };
        let Some(from) = map.get("$from") else {
            continue;
        };
        let bad = |why: &str| BadReference(format!("`{key}`: {why}"));
        if map.len() != 2 {
            return Err(bad("a reference has exactly `$from` and `field`"));
        }
        let index = from
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .ok_or_else(|| bad("`$from` must be the index of an earlier operation"))?;
        let field = map
            .get("field")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| bad("`field` must name a field of that answer"))?;
        let answer = results
            .get(index)
            .ok_or_else(|| bad("`$from` must be the index of an earlier operation"))?;
        let number = answer
            .get(field)
            .filter(|v| v.is_u64())
            .cloned()
            .ok_or_else(|| bad("that answer has no whole number at `field`"))?;
        *value = number;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn map(v: serde_json::Value) -> serde_json::Map<String, serde_json::Value> {
        v.as_object().cloned().unwrap_or_default()
    }

    #[test]
    fn the_answer_round_trips() {
        let a = EditApplied {
            results: vec![json!({"scene": 5}), json!({"source": 9}), json!({})],
        };
        let text = serde_json::to_string(&a).unwrap();
        assert_eq!(text, r#"{"results":[{"scene":5},{"source":9},{}]}"#);
        assert_eq!(serde_json::from_str::<EditApplied>(&text).unwrap(), a);
    }

    #[test]
    fn a_reference_becomes_the_earlier_answer() {
        let mut p = map(json!({"scene": {"$from": 0, "field": "scene"}, "name": "Cam"}));
        resolve_references(&mut p, &[json!({"scene": 7})]).unwrap();
        assert_eq!(p, map(json!({"scene": 7, "name": "Cam"})));
    }

    #[test]
    fn a_later_missing_or_odd_reference_is_refused() {
        let results = [json!({"scene": 7, "name": "x"})];
        for bad in [
            json!({"$from": 1, "field": "scene"}),
            json!({"$from": 0, "field": "source"}),
            json!({"$from": 0, "field": "name"}),
            json!({"$from": -1, "field": "scene"}),
            json!({"$from": 0}),
            json!({"$from": 0, "field": "scene", "x": 1}),
        ] {
            let mut p = map(json!({ "scene": bad }));
            assert!(resolve_references(&mut p, &results).is_err(), "{p:?}");
        }
    }

    #[test]
    fn only_id_parameters_are_references() {
        let reference = json!({"$from": 0, "field": "scene"});
        let mut p = map(json!({ "settings": reference.clone(), "name": reference.clone() }));
        resolve_references(&mut p, &[]).unwrap();
        assert_eq!(p["settings"], reference);
        assert_eq!(p["name"], reference);
    }
}
