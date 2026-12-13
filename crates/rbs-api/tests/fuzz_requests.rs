//! Durability of the control API's request reader (ADR-0044 decision 7). Anyone who
//! can reach the socket sends text here: Stream Deck, the MCP bridge, scripts, remote
//! clients. Three properties:
//!
//! 1. **Schema and reader agree.** Params generated from a method's published input
//!    schema (and checked against it with `jsonschema`) decode, and the decoded request
//!    writes back to params that decode to the same request.
//! 2. **Damaged params never panic.** Structure-aware mutations of those params (wrong
//!    types, dropped or extra keys, extreme numbers, deep nesting) give a typed error.
//! 3. **Damaged text never panics.** Byte flips and cuts of a whole message give
//!    a typed error with the right JSON-RPC kind.
//!
//! Seeded and deterministic. The fast tier covers every method a few times; `slow_*`
//! runs many more seeds (ADR-0032 tiers).

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use std::collections::BTreeMap;

use rbs_api::ErrorKind;
use rbs_api::codec::{Codec, JsonCodec};
use rbs_api::schema::{MethodSchemas, builtin_schemas};
use serde_json::{Map, Value, json};

/// SplitMix64: tiny, seeded, the same sequence on every platform.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            (self.next() % n as u64) as usize
        }
    }
    fn chance(&mut self, one_in: u64) -> bool {
        self.next().is_multiple_of(one_in)
    }
}

/// Generates JSON values from the subset of JSON Schema (draft 2020-12) that
/// `schemars` writes for the request types.
struct Gen<'a> {
    defs: Option<&'a Map<String, Value>>,
    rng: &'a mut Rng,
}

impl Gen<'_> {
    fn value(&mut self, schema: &Value, depth: usize) -> Value {
        let Some(s) = schema.as_object() else {
            return Value::Null; // `true`: anything.
        };
        if let Some(r) = s.get("$ref").and_then(Value::as_str) {
            let name = r.trim_start_matches("#/$defs/");
            let target = self
                .defs
                .and_then(|d| d.get(name))
                .cloned()
                .unwrap_or(Value::Null);
            return self.value(&target, depth + 1);
        }
        if let Some(c) = s.get("const") {
            return c.clone();
        }
        if let Some(e) = s.get("enum").and_then(Value::as_array) {
            return e[self.rng.below(e.len())].clone();
        }
        for key in ["oneOf", "anyOf"] {
            if let Some(options) = s.get(key).and_then(Value::as_array) {
                let pick = &options[self.rng.below(options.len())];
                // Siblings of `oneOf` (a shared `type` or `properties`) apply too.
                let mut merged = s.clone();
                merged.remove(key);
                if let Some(p) = pick.as_object() {
                    merge(&mut merged, p);
                }
                return self.value(&Value::Object(merged), depth + 1);
            }
        }
        if let Some(all) = s.get("allOf").and_then(Value::as_array) {
            let mut merged = s.clone();
            merged.remove("allOf");
            for part in all {
                if let Some(p) = part.as_object() {
                    merge(&mut merged, p);
                }
            }
            return self.value(&Value::Object(merged), depth + 1);
        }
        let ty = match s.get("type") {
            Some(Value::String(t)) => t.clone(),
            Some(Value::Array(ts)) => {
                // Prefer the non-null type; null a quarter of the time.
                let non_null: Vec<&Value> = ts.iter().filter(|t| *t != "null").collect();
                if non_null.is_empty() || self.rng.chance(4) {
                    "null".to_owned()
                } else {
                    non_null[self.rng.below(non_null.len())]
                        .as_str()
                        .unwrap_or("null")
                        .to_owned()
                }
            }
            _ if s.contains_key("properties") => "object".to_owned(),
            _ => "null".to_owned(),
        };
        match ty.as_str() {
            "null" => Value::Null,
            "boolean" => Value::Bool(self.rng.chance(2)),
            "integer" => self.integer(s),
            "number" => self.number(s),
            "string" => self.string(s),
            "array" => self.array(s, depth),
            "object" => self.object(s, depth),
            _ => Value::Null,
        }
    }

    fn integer(&mut self, s: &Map<String, Value>) -> Value {
        let min = s.get("minimum").and_then(Value::as_f64).unwrap_or(-1e6);
        let max = s.get("maximum").and_then(Value::as_f64).unwrap_or(1e6);
        let (min, max) = (min.max(-9e15) as i64, max.min(9e15) as i64);
        let v = match self.rng.below(4) {
            0 => min,
            1 => max,
            2 => min.saturating_add(1).min(max),
            _ => {
                let span = (max - min).unsigned_abs().min(1000) + 1;
                min + (self.rng.next() % span) as i64
            }
        };
        if v >= 0 {
            Value::from(v as u64)
        } else {
            Value::from(v)
        }
    }

    fn number(&mut self, s: &Map<String, Value>) -> Value {
        let min = s.get("minimum").and_then(Value::as_f64).unwrap_or(-1e6);
        let max = s.get("maximum").and_then(Value::as_f64).unwrap_or(1e6);
        // Values that are exact in f32 too, so a round trip compares equal.
        let v = match self.rng.below(4) {
            0 => min,
            1 => max,
            _ => min + (max - min) * (self.rng.below(9) as f64 / 8.0),
        };
        let v = f64::from(v as f32);
        Value::from(v.clamp(min, max))
    }

    fn string(&mut self, s: &Map<String, Value>) -> Value {
        let min = s.get("minLength").and_then(Value::as_u64).unwrap_or(0) as usize;
        let options = ["", "a", "Main", "é漢字🎥", "  spaced  ", "x\ny", "#ff8800"];
        let mut text = options[self.rng.below(options.len())].to_owned();
        while text.chars().count() < min {
            text.push('a');
        }
        Value::from(text)
    }

    fn array(&mut self, s: &Map<String, Value>, depth: usize) -> Value {
        let min = s.get("minItems").and_then(Value::as_u64).unwrap_or(0) as usize;
        let max = s
            .get("maxItems")
            .and_then(Value::as_u64)
            .map_or(min + 3, |m| m as usize);
        if let Some(prefix) = s.get("prefixItems").and_then(Value::as_array) {
            return Value::Array(prefix.iter().map(|p| self.value(p, depth + 1)).collect());
        }
        let n = if depth > 6 {
            min
        } else {
            min + self.rng.below(max.saturating_sub(min) + 1)
        };
        let items = s.get("items").cloned().unwrap_or(Value::Bool(true));
        Value::Array((0..n).map(|_| self.value(&items, depth + 1)).collect())
    }

    fn object(&mut self, s: &Map<String, Value>, depth: usize) -> Value {
        let mut out = Map::new();
        let required: Vec<&str> = s
            .get("required")
            .and_then(Value::as_array)
            .map(|r| r.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        if let Some(props) = s.get("properties").and_then(Value::as_object) {
            for (k, v) in props {
                if required.contains(&k.as_str()) || (depth < 6 && self.rng.chance(2)) {
                    out.insert(k.clone(), self.value(v, depth + 1));
                }
            }
        }
        // A map (`additionalProperties: {schema}`) gets a few entries, keyed by
        // `propertyNames` when the schema names the allowed keys.
        if let Some(extra @ Value::Object(_)) = s.get("additionalProperties")
            && depth < 6
        {
            for i in 0..self.rng.below(3) {
                let key = match s.get("propertyNames") {
                    Some(names) => match self.value(names, depth + 1) {
                        Value::String(k) => k,
                        other => other.to_string(),
                    },
                    None => format!("key{i}"),
                };
                out.insert(key, self.value(extra, depth + 1));
            }
        }
        Value::Object(out)
    }
}

fn merge(into: &mut Map<String, Value>, from: &Map<String, Value>) {
    for (k, v) in from {
        match (into.get_mut(k), v) {
            (Some(Value::Object(a)), Value::Object(b)) if k == "properties" => {
                a.extend(b.clone());
            }
            (Some(Value::Array(a)), Value::Array(b)) if k == "required" => {
                a.extend(b.iter().cloned());
            }
            _ => {
                into.insert(k.clone(), v.clone());
            }
        }
    }
}

/// One structural change to a value tree (wrong type, dropped or extra key, extreme
/// number, deep nesting).
fn mutate(v: &mut Value, rng: &mut Rng) {
    let odd = |rng: &mut Rng| match rng.below(12) {
        0 => Value::Null,
        1 => Value::Bool(true),
        2 => Value::from(-1),
        3 => Value::from(u64::MAX),
        4 => Value::from(i64::MIN),
        5 => Value::from(1e300),
        6 => Value::from(""),
        7 => Value::from("\u{0}\u{202e}🎥".repeat(rng.below(200))),
        8 => Value::Array(vec![Value::Null; rng.below(50)]),
        9 => Value::Object(Map::new()),
        10 => {
            let mut deep = Value::Null;
            for _ in 0..rng.below(200) {
                deep = json!({ "a": [deep] });
            }
            deep
        }
        _ => Value::from(0.5),
    };
    match v {
        Value::Object(m) if !m.is_empty() && !rng.chance(4) => {
            let key = m.keys().nth(rng.below(m.len())).cloned().unwrap();
            match rng.below(4) {
                0 => {
                    m.remove(&key);
                }
                1 => {
                    m.insert(format!("{key}_extra"), odd(rng));
                }
                _ => mutate(m.get_mut(&key).unwrap(), rng),
            }
        }
        Value::Array(a) if !a.is_empty() && !rng.chance(4) => {
            let i = rng.below(a.len());
            if rng.chance(3) {
                let copy = a[i].clone();
                a.push(copy);
            } else {
                mutate(&mut a[i], rng);
            }
        }
        _ => *v = odd(rng),
    }
}

fn message(method: &str, params: &Value, id: i64) -> String {
    json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }).to_string()
}

/// Schema-valid params the reader refuses today, each a contract gap reported to the
/// owner: (method, part of the reader's error). Fix the schema or the reader, then
/// delete the line; the slow test fails when a gap no longer occurs, so the list only falls.
const KNOWN_GAPS: &[(&str, &str)] = &[
    // Empty: the gaps this test found (`events.subscribe` `rates` keys, `group.apply`
    // `show_for_ms` and `scroll` required) were closed in the schema.
];

struct Tally {
    decoded: BTreeMap<String, usize>,
    refused: Vec<String>,
    gaps: std::collections::BTreeSet<String>,
}

/// Runs `per_method` seeds for every method with a schema.
fn run(schemas: &BTreeMap<String, MethodSchemas>, first_seed: u64, per_method: u64) -> Tally {
    run_part(schemas, first_seed, per_method, (0, 1))
}

/// Like `run`, with the methods dealt over one thread per core: each method keeps its
/// seeds (they follow its place in the whole list), so the slow tier checks the same
/// requests in a fraction of the time (one thread took over 60 s on the 4-core CI
/// runners when other slow tests ran beside it, and hit nextest's terminate-after).
fn run_on_every_core(
    schemas: &BTreeMap<String, MethodSchemas>,
    first_seed: u64,
    per_method: u64,
) -> Tally {
    let parts = std::thread::available_parallelism().map_or(1, |n| n.get());
    std::thread::scope(|s| {
        let workers: Vec<_> = (0..parts)
            .map(|part| s.spawn(move || run_part(schemas, first_seed, per_method, (part, parts))))
            .collect();
        let mut all = Tally {
            decoded: BTreeMap::new(),
            refused: Vec::new(),
            gaps: Default::default(),
        };
        for worker in workers {
            let tally = worker.join().unwrap();
            for (method, count) in tally.decoded {
                *all.decoded.entry(method).or_default() += count;
            }
            all.refused.extend(tally.refused);
            all.gaps.extend(tally.gaps);
        }
        all
    })
}

/// The methods whose place `n` in the list gives `n % parts == part`.
fn run_part(
    schemas: &BTreeMap<String, MethodSchemas>,
    first_seed: u64,
    per_method: u64,
    (part, parts): (usize, usize),
) -> Tally {
    let codec = JsonCodec;
    let mut tally = Tally {
        decoded: BTreeMap::new(),
        refused: Vec::new(),
        gaps: Default::default(),
    };
    for (n, (method, pair)) in schemas.iter().enumerate() {
        if n % parts != part {
            continue;
        }
        let validator = jsonschema::validator_for(&pair.input_schema).unwrap();
        let defs = pair.input_schema.get("$defs").and_then(Value::as_object);
        for k in 0..per_method {
            let seed = first_seed + (n as u64) * 1_000_003 + k;
            let mut rng = Rng(seed);
            let params = Gen {
                defs,
                rng: &mut rng,
            }
            .value(&pair.input_schema, 0);
            // Property 1: what the schema allows, the reader takes, and it round trips.
            if validator.is_valid(&params) {
                match codec.decode(&message(method, &params, 7)) {
                    Ok(incoming) => {
                        *tally.decoded.entry(method.clone()).or_default() += 1;
                        let wire = serde_json::to_value(&incoming.request).unwrap();
                        let again = wire.get("params").cloned().unwrap_or(Value::Null);
                        let back = codec.decode(&message(method, &again, 8)).unwrap();
                        assert_eq!(back.request, incoming.request, "{method} seed {seed}");
                    }
                    Err(m)
                        if KNOWN_GAPS
                            .iter()
                            .any(|(k, e)| k == method && m.error.message.contains(e)) =>
                    {
                        tally.gaps.insert(method.clone());
                    }
                    Err(m) => tally.refused.push(format!(
                        "{method} seed {seed}: {params} -> {}",
                        m.error.message
                    )),
                }
            }
            // Property 2: damaged params give a typed error or a request, never a panic.
            let mut bad = params.clone();
            for _ in 0..=rng.below(3) {
                mutate(&mut bad, &mut rng);
            }
            if let Err(m) = codec.decode(&message(method, &bad, 9)) {
                assert!(
                    matches!(
                        m.error.kind,
                        ErrorKind::InvalidParams | ErrorKind::ParseError
                    ),
                    "{method} seed {seed}: {:?}",
                    m.error
                );
            }
            // Property 3: damaged text.
            let mut text = message(method, &params, 10).into_bytes();
            for _ in 0..=rng.below(4) {
                let at = rng.below(text.len());
                if rng.chance(3) {
                    text.truncate(at);
                } else if let Some(b) = text.get_mut(at) {
                    *b ^= 1 << rng.below(7);
                }
            }
            if let Ok(t) = std::str::from_utf8(&text) {
                let _ = codec.decode(t);
            }
        }
    }
    tally
}

#[test]
fn every_method_reads_what_its_schema_allows_and_survives_damage() {
    let schemas = builtin_schemas().unwrap();
    let tally = run(&schemas, 0, 6);
    assert!(
        tally.refused.is_empty(),
        "schema-valid params refused by the reader ({}):\n{}",
        tally.refused.len(),
        tally.refused.join("\n")
    );
    // Every method decoded at least once: the generator reached its real shape.
    let missing: Vec<&String> = schemas
        .keys()
        .filter(|m| !tally.decoded.contains_key(*m))
        .collect();
    assert!(missing.is_empty(), "never decoded: {missing:?}");
}

#[test]
fn envelopes_that_are_not_requests_get_their_json_rpc_error() {
    let codec = JsonCodec;
    let cases: [(&str, ErrorKind); 8] = [
        ("", ErrorKind::ParseError),
        ("{", ErrorKind::ParseError),
        ("[]", ErrorKind::BatchUnsupported),
        ("42", ErrorKind::InvalidRequest),
        (
            r#"{"jsonrpc":"2.0","method":"studio.get"}"#,
            ErrorKind::InvalidRequest,
        ),
        (
            r#"{"jsonrpc":"1.0","id":1,"method":"studio.get"}"#,
            ErrorKind::InvalidRequest,
        ),
        (
            r#"{"jsonrpc":"2.0","id":1,"method":"no.such"}"#,
            ErrorKind::MethodNotFound,
        ),
        (
            r#"{"jsonrpc":"2.0","id":1,"method":"studio.get","params":[1]}"#,
            ErrorKind::InvalidParams,
        ),
    ];
    for (text, kind) in cases {
        let error = codec.decode(text).unwrap_err().error;
        assert_eq!(error.kind, kind, "{text}");
    }
    // Nesting past serde_json's recursion limit is a parse error, not a stack overflow.
    let deep = format!(
        r#"{{"jsonrpc":"2.0","id":1,"method":"studio.get","params":{{"a":{}{}}}}}"#,
        "[".repeat(100_000),
        "]".repeat(100_000)
    );
    assert_eq!(
        codec.decode(&deep).unwrap_err().error.kind,
        ErrorKind::ParseError
    );
}

#[test]
#[ignore = "slow: about 60 000 generated and damaged requests"]
fn slow_every_method_reads_what_its_schema_allows_and_survives_damage() {
    let schemas = builtin_schemas().unwrap();
    let tally = run_on_every_core(&schemas, 50_000_000, 250);
    assert!(
        tally.refused.is_empty(),
        "schema-valid params refused by the reader ({}):\n{}",
        tally.refused.len(),
        tally.refused.join("\n")
    );
    // Enough seeds here to meet every gap; one that no longer occurs leaves the list.
    for (method, _) in KNOWN_GAPS {
        assert!(
            tally.gaps.contains(*method),
            "the known gap of {method} no longer occurs: remove it from KNOWN_GAPS"
        );
    }
}
