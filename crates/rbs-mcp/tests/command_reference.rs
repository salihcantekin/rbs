//! The control API command reference, generated from the method table (`METHODS`),
//! the checked-in method schemas (`crates/rbs-api/schemas`) and the spec text the MCP
//! tools already use (`rbs_mcp::catalog`). Two files come out of it:
//! `docs/reference/control-api-commands.md` for the repository and
//! `site/commands.json`, which the site's searchable page (`site/commands.html`) reads.
//! This test fails when either file differs from what the code says now; run it with
//! `RBS_BLESS=1` to rewrite both.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use rbs_api::request::METHODS;
use rbs_api::schema::builtin_schemas;
use serde_json::{Map, Value, json};

const MARKDOWN: &str = "docs/reference/control-api-commands.md";
const SITE_JSON: &str = "site/commands.json";

/// One value of an enumerated parameter.
struct Choice {
    value: String,
    description: String,
}

/// One parameter of a method.
struct Param {
    name: String,
    ty: String,
    required: bool,
    description: String,
    choices: Vec<Choice>,
}

/// One method, as the reference shows it.
struct Method {
    name: String,
    scope: String,
    effect: String,
    summary: String,
    description: String,
    params: Vec<Param>,
    example: String,
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The definition a `$ref` points at, or the schema itself.
fn resolve<'a>(schema: &'a Value, defs: &'a Map<String, Value>) -> &'a Value {
    match schema.get("$ref").and_then(Value::as_str) {
        Some(r) => r
            .rsplit('/')
            .next()
            .and_then(|name| defs.get(name))
            .unwrap_or(schema),
        None => schema,
    }
}

/// The non-null branches of an `anyOf`, or the schema alone.
fn branches(schema: &Value) -> Vec<&Value> {
    match schema.get("anyOf").and_then(Value::as_array) {
        Some(list) => list
            .iter()
            .filter(|b| b.get("type").and_then(Value::as_str) != Some("null"))
            .collect(),
        None => vec![schema],
    }
}

/// The values of an enumeration (`oneOf` of `const`s, or `enum`), if it is one.
fn choices(schema: &Value) -> Option<Vec<Choice>> {
    if let Some(list) = schema.get("enum").and_then(Value::as_array) {
        return Some(
            list.iter()
                .filter(|v| !v.is_null())
                .map(|v| Choice {
                    value: v.as_str().map_or_else(|| v.to_string(), str::to_owned),
                    description: String::new(),
                })
                .collect(),
        );
    }
    let list = schema.get("oneOf")?.as_array()?;
    list.iter()
        .map(|b| {
            let c = b.get("const")?;
            Some(Choice {
                value: c.as_str().map_or_else(|| c.to_string(), str::to_owned),
                description: one_line(b.get("description").and_then(Value::as_str).unwrap_or("")),
            })
        })
        .collect()
}

/// A short, human-readable type.
fn type_of(schema: &Value, defs: &Map<String, Value>) -> String {
    let mut names = Vec::new();
    for branch in branches(schema) {
        let target = resolve(branch, defs);
        let name = if choices(target).is_some() {
            "one of the values".to_owned()
        } else if let Some(list) = target.get("oneOf").and_then(Value::as_array) {
            let mut inner: Vec<String> = Vec::new();
            for t in list.iter().map(|b| type_of(b, defs)) {
                if !inner.contains(&t) {
                    inner.push(t);
                }
            }
            inner.join(" or ")
        } else if let Some(c) = target.get("const") {
            format!("exactly {c}")
        } else {
            let types: Vec<&str> = match target.get("type") {
                Some(Value::String(t)) => vec![t.as_str()],
                Some(Value::Array(list)) => list
                    .iter()
                    .filter_map(Value::as_str)
                    .filter(|t| *t != "null")
                    .collect(),
                _ => Vec::new(),
            };
            let words: Vec<String> = types
                .iter()
                .map(|t| match *t {
                    "string" => "text".to_owned(),
                    "integer" => "whole number".to_owned(),
                    "boolean" => "true or false".to_owned(),
                    "array" => match target.get("items") {
                        Some(items) => format!("list of {}", type_of(items, defs)),
                        None => "list".to_owned(),
                    },
                    other => other.to_owned(),
                })
                .collect();
            if words.is_empty() {
                "any".to_owned()
            } else {
                words.join(" or ")
            }
        };
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names.join(" or ")
}

/// A placeholder value of the right shape for the example request.
fn example_value(name: &str, schema: &Value, defs: &Map<String, Value>) -> Value {
    let Some(branch) = branches(schema).into_iter().next() else {
        return Value::Null;
    };
    let target = resolve(branch, defs);
    if let Some(first) = choices(target).and_then(|c| c.into_iter().next()) {
        return Value::String(first.value);
    }
    if let Some(c) = target.get("const") {
        return c.clone();
    }
    if let Some(first) = target
        .get("oneOf")
        .and_then(Value::as_array)
        .and_then(|l| l.first())
    {
        return example_value(name, first, defs);
    }
    let ty = match target.get("type") {
        Some(Value::String(t)) => t.as_str(),
        Some(Value::Array(list)) => list
            .iter()
            .filter_map(Value::as_str)
            .find(|t| *t != "null")
            .unwrap_or("object"),
        _ => "object",
    };
    match ty {
        "string" => Value::String(format!("<{name}>")),
        "integer" => json!(1),
        "number" => json!(1.0),
        "boolean" => json!(true),
        "array" => json!([]),
        _ => json!({}),
    }
}

fn method(name: &str, input: &Value, scope: &str, effect: &str) -> Method {
    let entry = rbs_mcp::catalog::entry(name);
    let empty = Map::new();
    let defs = input
        .get("$defs")
        .and_then(Value::as_object)
        .unwrap_or(&empty);
    let required: Vec<&str> = input
        .get("required")
        .and_then(Value::as_array)
        .map(|l| l.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let mut params = Vec::new();
    let mut example = Map::new();
    if let Some(props) = input.get("properties").and_then(Value::as_object) {
        for (pname, schema) in props {
            let is_required = required.contains(&pname.as_str());
            let target_choices = branches(schema)
                .into_iter()
                .find_map(|b| choices(resolve(b, defs)))
                .unwrap_or_default();
            if is_required {
                example.insert(pname.clone(), example_value(pname, schema, defs));
            }
            params.push(Param {
                name: pname.clone(),
                ty: type_of(schema, defs),
                required: is_required,
                description: one_line(
                    schema
                        .get("description")
                        .and_then(Value::as_str)
                        .unwrap_or(""),
                ),
                choices: target_choices,
            });
        }
    }
    // Required parameters first, each group in name order.
    params.sort_by(|a, b| b.required.cmp(&a.required).then(a.name.cmp(&b.name)));
    let request = format!(
        r#"{{"jsonrpc":"2.0","id":1,"method":"{name}","params":{}}}"#,
        Value::Object(example)
    );
    Method {
        name: name.to_owned(),
        scope: scope.to_owned(),
        effect: effect.to_owned(),
        summary: rbs_mcp::catalog::summary(name),
        description: entry.description,
        params,
        example: request,
    }
}

fn methods() -> Vec<Method> {
    let schemas = builtin_schemas().unwrap();
    let mut out = Vec::new();
    for info in METHODS {
        let input = schemas
            .get(info.name)
            .map_or_else(|| json!({}), |s| s.input_schema.clone());
        let scope = info
            .scope
            .map_or_else(|| "none".to_owned(), |s| s.to_string());
        let effect = serde_json::to_value(info.effect).unwrap();
        out.push(method(info.name, &input, &scope, effect.as_str().unwrap()));
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

fn namespace(name: &str) -> &str {
    name.split('.').next().unwrap_or(name)
}

fn cell(text: &str) -> String {
    text.replace('|', "\\|")
}

fn markdown(all: &[Method]) -> String {
    let mut by: BTreeMap<&str, Vec<&Method>> = BTreeMap::new();
    for m in all {
        by.entry(namespace(&m.name)).or_default().push(m);
    }
    let mut s = String::new();
    s.push_str("# Control API command reference\n\n");
    s.push_str(
        "<!-- Generated by crates/rbs-mcp/tests/command_reference.rs. Do not edit by hand:\n\
         run `RBS_BLESS=1 cargo nextest run --workspace -E 'package(rbs-mcp) & test(command_reference)'`. -->\n\n",
    );
    let _ = writeln!(
        s,
        "Every command ({} methods) that the control API, the MCP tools, Stream Deck and \
         automation rules (\"Any command\") can send to RBS: what it does, which token \
         scope it needs, what it changes, its parameters and an example request. The same \
         list with a search box is on the site: \
         [Command reference](https://salihcantekin.github.io/rbs/commands.html).\n",
        all.len()
    );
    s.push_str(
        "This page is generated from the code's method table and parameter schemas, so it \
         always matches the build. How requests, answers, errors and events work is in the \
         [control API spec](../specs/control-api.md).\n\n",
    );
    s.push_str(
        "- **Scope** is the token permission a method needs: `read`, `control`, `admin`, \
         `plugins` or `tokens`.\n\
         - **Effect** says what it changes: `read` (nothing), `edit` (can be undone), \
         `live` (starts or stops what goes out) or `destructive` (cannot be undone). \
         `live` and `destructive` need the token permission \"Allow actions that cannot be undone\".\n\n",
    );
    s.push_str("## Contents\n\n");
    for (ns, list) in &by {
        let _ = writeln!(s, "- [`{ns}`](#{ns}) ({})", list.len());
    }
    s.push('\n');
    for (ns, list) in &by {
        let _ = writeln!(s, "## {ns}\n");
        for m in list {
            let _ = writeln!(s, "### `{}`\n", m.name);
            let _ = writeln!(s, "{}\n", m.description);
            let _ = writeln!(s, "Scope: `{}`. Effect: `{}`.\n", m.scope, m.effect);
            if m.params.is_empty() {
                s.push_str("No parameters.\n\n");
            } else {
                s.push_str(
                    "| Parameter | Type | Required | Meaning |\n| --- | --- | --- | --- |\n",
                );
                for p in &m.params {
                    let mut meaning = cell(&p.description);
                    if !p.choices.is_empty() {
                        let values: Vec<String> =
                            p.choices.iter().map(|c| format!("`{}`", c.value)).collect();
                        if !meaning.is_empty() {
                            meaning.push(' ');
                        }
                        let _ = write!(meaning, "Values: {}.", values.join(", "));
                    }
                    let _ = writeln!(
                        s,
                        "| `{}` | {} | {} | {} |",
                        p.name,
                        cell(&p.ty),
                        if p.required { "yes" } else { "no" },
                        meaning
                    );
                }
                s.push('\n');
            }
            let _ = writeln!(s, "```json\n{}\n```\n", m.example);
        }
    }
    s
}

fn site_json(all: &[Method]) -> String {
    let rows: Vec<String> = all
        .iter()
        .map(|m| {
            let params: Vec<Value> = m
                .params
                .iter()
                .map(|p| {
                    let values: Vec<Value> = p
                        .choices
                        .iter()
                        .map(|c| json!({"value": c.value, "description": c.description}))
                        .collect();
                    json!({
                        "name": p.name,
                        "type": p.ty,
                        "required": p.required,
                        "description": p.description,
                        "values": values,
                    })
                })
                .collect();
            json!({
                "name": m.name,
                "scope": m.scope,
                "effect": m.effect,
                "summary": m.summary,
                "description": m.description,
                "params": params,
                "example": m.example,
            })
            .to_string()
        })
        .collect();
    format!("[\n{}\n]\n", rows.join(",\n"))
}

fn repo_file(path: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(path)
}

#[test]
fn command_reference_matches_the_method_table() {
    let all = methods();
    for (path, text) in [(MARKDOWN, markdown(&all)), (SITE_JSON, site_json(&all))] {
        let file = repo_file(path);
        if std::env::var_os("RBS_BLESS").is_some() {
            std::fs::write(&file, &text).unwrap();
            continue;
        }
        let on_disk = std::fs::read_to_string(&file).unwrap_or_default();
        assert!(
            on_disk == text,
            "{path} is out of date with the method table; run this test with RBS_BLESS=1"
        );
    }
}

#[test]
fn command_reference_names_every_parameter_of_record_start() {
    let all = methods();
    let start = all.iter().find(|m| m.name == "record.start").unwrap();
    let profile = start.params.iter().find(|p| p.name == "profile").unwrap();
    assert!(profile.required, "record.start needs a profile");
    assert!(start.example.contains("\"profile\":\"<profile>\""));
    let canvas = start.params.iter().find(|p| p.name == "canvas").unwrap();
    assert!(!canvas.required);
    let values: Vec<&str> = canvas.choices.iter().map(|c| c.value.as_str()).collect();
    assert_eq!(values, ["main", "vertical", "all"]);
}
