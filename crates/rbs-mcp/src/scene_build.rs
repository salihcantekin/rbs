//! The `scene_build` task tool (ADR-0052 decision 7, mcp-server spec): creates or
//! fills a scene with sources through one `edit.apply` (control API 1.164), so the
//! whole build is one undo step named after the scene. Built only from requests the
//! session could send itself: `scene.list` to find the scene, then `edit.apply`.

use serde_json::{Map, Value, json};

use crate::link::{CallError, Session};

/// The tool's name.
pub const NAME: &str = "scene_build";

/// The methods it sends; it is listed only when the session may call both.
pub const NEEDS: &[&str] = &["scene.list", "edit.apply"];

/// Most sources one build takes: each needs up to three operations, plus the scene's,
/// within `edit.apply`'s 64. A source with a `style` needs a fourth.
pub const MAX_SOURCES: usize = 21;

/// `edit.apply`'s most operations (protocol 1.164).
const MAX_OPERATIONS: usize = 64;

/// Keys of a source entry that the tool itself fills in `source.add`.
const OWN_KEYS: &[&str] = &[
    "type", "name", "settings", "layout", "style", "scene", "kind", "type_id",
];

/// Its entry in `tools/list`.
pub fn tool() -> Value {
    json!({
        "name": NAME,
        "description": "Create a scene, or add to the scene of that name, with its sources, as ONE undo step named after the scene. Each source: `type` (a type id such as org.rbs.source.text, or a kind such as text, image, color, browser, screen, window, camera), optional `name`, `settings` (as source.set_settings), `layout` {position: [x, y], size: [w, h]} in canvas pixels, optional `style` (as item.set_style's: shape, radius, border, background; a text's background is set here), and any other source.add field (text, path, url, adapter, target, stamp, with_audio). Find capture targets with source.targets first. Answers the scene id and the new source ids. If any step is refused nothing changes.",
        "inputSchema": {
            "type": "object",
            "required": ["scene", "sources"],
            "properties": {
                "scene": { "type": "string", "minLength": 1, "maxLength": 100 },
                "canvas": { "enum": ["main", "vertical"] },
                "sources": {
                    "type": "array",
                    "maxItems": MAX_SOURCES,
                    "items": {
                        "type": "object",
                        "required": ["type"],
                        "properties": {
                            "type": { "type": "string" },
                            "name": { "type": "string" },
                            "settings": { "type": "object" },
                            "style": { "type": "object" },
                            "layout": {
                                "type": "object",
                                "required": ["position", "size"],
                                "properties": {
                                    "position": { "type": "array", "items": { "type": "number" }, "minItems": 2, "maxItems": 2 },
                                    "size": { "type": "array", "items": { "type": "number" }, "minItems": 2, "maxItems": 2 }
                                }
                            }
                        }
                    }
                }
            }
        },
        "annotations": { "readOnlyHint": false, "destructiveHint": false, "openWorldHint": true }
    })
}

/// A reference to the answer of operation `index` (`edit.apply`, protocol 1.164).
fn from(index: usize, field: &str) -> Value {
    json!({ "$from": index, "field": field })
}

fn op(method: &str, params: Value) -> Value {
    json!({ "method": method, "params": params })
}

/// The `edit.apply` operations for `sources` into `scene` (an id, or a reference to the
/// `scene.add` before them), and the index of each `source.add`.
fn source_operations(
    sources: &[Value],
    scene: &Value,
    canvas: Option<&str>,
    ops: &mut Vec<Value>,
) -> Result<Vec<usize>, String> {
    let mut adds = Vec::with_capacity(sources.len());
    for (i, source) in sources.iter().enumerate() {
        let Some(entry) = source.as_object() else {
            return Err(format!("sources[{i}] must be an object"));
        };
        let Some(kind) = entry.get("type").and_then(Value::as_str) else {
            return Err(format!("sources[{i}] needs a `type`"));
        };
        let mut add: Map<String, Value> = entry
            .iter()
            .filter(|(k, _)| !OWN_KEYS.contains(&k.as_str()))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let key = if kind.contains('.') {
            "type_id"
        } else {
            "kind"
        };
        add.insert(key.into(), kind.into());
        if let Some(name) = entry.get("name") {
            add.insert("name".into(), name.clone());
        }
        add.insert("scene".into(), scene.clone());
        let at = ops.len();
        adds.push(at);
        ops.push(op("source.add", Value::Object(add)));
        if let Some(settings) = entry.get("settings") {
            ops.push(op(
                "source.set_settings",
                json!({ "source": from(at, "source"), "settings": settings }),
            ));
        }
        if let Some(layout) = entry.get("layout") {
            let mut set = json!({
                "source": from(at, "source"),
                "scene": scene,
                "position": layout.get("position").cloned().unwrap_or(Value::Null),
                "size": layout.get("size").cloned().unwrap_or(Value::Null),
            });
            if let Some(c) = canvas {
                set["canvas"] = c.into();
            }
            ops.push(op("item.set_box", set));
        }
        if let Some(style) = entry.get("style") {
            let mut set = json!({ "item": from(at, "item"), "style": style });
            if let Some(c) = canvas {
                set["canvas"] = c.into();
            }
            ops.push(op("item.set_style", set));
        }
    }
    if ops.len() > MAX_OPERATIONS {
        return Err(format!(
            "this build needs {} operations, more than {MAX_OPERATIONS}: send fewer sources or styles",
            ops.len()
        ));
    }
    Ok(adds)
}

/// Runs the tool. `Err` is a message for a tool error made before anything was sent
/// to RBS; `Ok` carries the API's answer or error.
pub fn call(session: &mut Session, arguments: &Value) -> Result<Result<Value, CallError>, String> {
    let name = arguments
        .get("scene")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.chars().count() <= 100)
        .ok_or("`scene` must be a scene name of 1 to 100 characters")?;
    let canvas = match arguments.get("canvas") {
        None | Some(Value::Null) => None,
        Some(Value::String(c)) if c == "main" || c == "vertical" => Some(c.as_str()),
        Some(_) => return Err("`canvas` must be \"main\" or \"vertical\"".into()),
    };
    let sources = match arguments.get("sources") {
        Some(Value::Array(list)) if list.len() <= MAX_SOURCES => list.as_slice(),
        Some(Value::Array(_)) => return Err(format!("at most {MAX_SOURCES} sources per call")),
        _ => return Err("`sources` must be a list".into()),
    };
    let listed = match session.api.call("scene.list", json!({})) {
        Ok(v) => v,
        Err(e) => return Ok(Err(e)),
    };
    let existing = listed["data"]["scenes"]
        .as_array()
        .and_then(|list| list.iter().find(|s| s["name"] == name))
        .and_then(|s| s["id"].as_u64());
    let mut ops = Vec::new();
    let scene = match existing {
        Some(id) => Value::from(id),
        None => {
            ops.push(op("scene.add", json!({ "name": name })));
            from(0, "scene")
        }
    };
    let adds = source_operations(sources, &scene, canvas, &mut ops)?;
    if ops.is_empty() {
        return Ok(Ok(json!({ "scene": existing, "sources": [] })));
    }
    let answer = session
        .api
        .call("edit.apply", json!({ "label": name, "operations": ops }));
    Ok(answer.map(|applied| {
        let results = &applied["results"];
        let scene = existing.map_or_else(|| results[0]["scene"].clone(), Value::from);
        let ids: Vec<Value> = adds.iter().map(|i| results[*i]["source"].clone()).collect();
        json!({ "scene": scene, "sources": ids })
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sources_become_adds_settings_and_boxes_with_references() {
        let mut ops = vec![op("scene.add", json!({"name": "S"}))];
        let sources = [
            json!({"type": "text", "name": "Title", "text": "Hi",
                   "layout": {"position": [1, 2], "size": [3, 4]}}),
            json!({"type": "org.rbs.source.color", "settings": {"color": "#ff0000"},
                   "scene": 99, "kind": "x"}),
        ];
        let adds =
            source_operations(&sources, &from(0, "scene"), Some("vertical"), &mut ops).unwrap();
        assert_eq!(adds, [1, 3]);
        assert_eq!(ops.len(), 5);
        assert_eq!(
            ops[1],
            op(
                "source.add",
                json!({"kind": "text", "name": "Title", "text": "Hi",
                                     "scene": {"$from": 0, "field": "scene"}})
            )
        );
        assert_eq!(ops[2]["method"], "item.set_box");
        assert_eq!(ops[2]["params"]["source"], from(1, "source"));
        assert_eq!(ops[2]["params"]["canvas"], "vertical");
        // The tool's own keys win over a source entry's.
        assert_eq!(
            ops[3]["params"],
            json!({"type_id": "org.rbs.source.color", "scene": {"$from": 0, "field": "scene"}})
        );
        assert_eq!(ops[4]["method"], "source.set_settings");
        assert_eq!(ops[4]["params"]["source"], from(3, "source"));
    }

    #[test]
    fn the_most_sources_fit_one_edit_apply() {
        let source =
            json!({"type": "text", "settings": {}, "layout": {"position": [0, 0], "size": [1, 1]}});
        let mut ops = vec![op("scene.add", json!({}))];
        let sources = vec![source; MAX_SOURCES];
        source_operations(&sources, &from(0, "scene"), None, &mut ops).unwrap();
        assert!(ops.len() <= rbs_api::request::EDIT_APPLY_MAX_OPERATIONS);
    }

    #[test]
    fn an_entry_without_a_type_is_refused() {
        let mut ops = Vec::new();
        let err = source_operations(&[json!({"name": "x"})], &json!(1), None, &mut ops);
        assert!(err.is_err());
    }
}
