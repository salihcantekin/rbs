//! Durability: the OBS importer reads files RBS did not write (ADR-0131), so damaged,
//! hand-edited or future OBS files must never panic it and never reach the
//! "built collection failed validation" bug path (`ImportError::Internal`). Every plan
//! it does return passed `SceneCollection::from_parts`, and the same input always gives
//! the same plan.
//!
//! Seeded structure-aware mutations of the hand-written fixtures (JSON trees and INI
//! lines) plus byte-level damage. The fast tier runs a few hundred cases in well under
//! a second; `slow_*` runs many more seeds (ADR-0032 tiers).

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use std::collections::BTreeSet;

use rbs_graph::node::NodeTypeId;
use rbs_import_obs::mappers::filters::rbs as filter_types;
use rbs_import_obs::mappers::sources::rbs as source_types;
use rbs_import_obs::{
    Catalogue, ImportError, Mappers, NoLookup, Options, ProfileFiles, SceneChoice, plan,
};
use rbs_params::Field;
use serde_json::{Map, Value};

const SHOW: &str = include_str!("fixtures/show.json");
const BASIC_INI: &str = include_str!("fixtures/basic.ini");
const ADVANCED_INI: &str = include_str!("fixtures/advanced/basic.ini");
const ADVANCED_SERVICE: &str = include_str!("fixtures/advanced/service.json");
const ADVANCED_STREAM: &str = include_str!("fixtures/advanced/streamEncoder.json");
const ADVANCED_RECORD: &str = include_str!("fixtures/advanced/recordEncoder.json");
const SIMPLE_INI: &str = include_str!("fixtures/simple/basic.ini");
const SIMPLE_SERVICE: &str = include_str!("fixtures/simple/service.json");

static GAIN: [Field; 1] = [Field::number("gain", "Gain", -30.0, 30.0, 0.0, 0.1, "dB")];

/// Every type the first mapping set knows; one filter has a schema so clamping runs.
struct Everything;

impl Catalogue for Everything {
    fn has(&self, type_id: &NodeTypeId) -> bool {
        let t = type_id.as_str();
        source_types::ALL.contains(&t) || filter_types::ALL.iter().any(|(f, _)| *f == t)
    }
    fn fields(&self, type_id: &NodeTypeId) -> Option<&'static [Field]> {
        (type_id.as_str() == filter_types::ALL[0].0).then_some(&GAIN[..])
    }
}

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

/// A value of a random JSON kind, chosen to hit edge cases of OBS readers.
fn odd_value(rng: &mut Rng, names: &[String]) -> Value {
    match rng.below(16) {
        0 => Value::Null,
        1 => Value::Bool(rng.chance(2)),
        2 => Value::from(0),
        3 => Value::from(-1),
        4 => Value::from(i64::MAX),
        5 => Value::from(u64::MAX),
        6 => Value::from(1e308),
        7 => Value::from(-1e-308),
        8 => Value::from(""),
        9 => Value::from("\u{0}\u{202e}é漢字🎥"),
        10 => Value::from("x".repeat(rng.below(5000))),
        11 => Value::Array(Vec::new()),
        12 => Value::Object(Map::new()),
        // Another source's or scene's name: duplicates and self references.
        13 | 14 if !names.is_empty() => Value::from(names[rng.below(names.len())].clone()),
        _ => Value::from(rng.next() as f64 / 1e9 - 9e9),
    }
}

/// Every `name` string in the document.
fn names(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::Object(m) => {
            if let Some(Value::String(n)) = m.get("name") {
                out.push(n.clone());
            }
            m.values().for_each(|v| names(v, out));
        }
        Value::Array(a) => a.iter().for_each(|v| names(v, out)),
        _ => {}
    }
}

/// Number of nodes in the tree, to pick one uniformly.
fn size(v: &Value) -> usize {
    1 + match v {
        Value::Object(m) => m.values().map(size).sum(),
        Value::Array(a) => a.iter().map(size).sum(),
        _ => 0,
    }
}

/// The node at pre-order index `at`.
fn node_mut(v: &mut Value, at: usize) -> Option<&mut Value> {
    fn walk<'a>(v: &'a mut Value, at: &mut usize) -> Option<&'a mut Value> {
        if *at == 0 {
            return Some(v);
        }
        *at -= 1;
        let children: Vec<&mut Value> = match v {
            Value::Object(m) => m.values_mut().collect(),
            Value::Array(a) => a.iter_mut().collect(),
            _ => return None,
        };
        for c in children {
            let n = size(c);
            if *at < n {
                return walk(c, at);
            }
            *at -= n;
        }
        None
    }
    let mut at = at;
    walk(v, &mut at)
}

/// One structural change somewhere in the tree.
fn mutate_tree(root: &mut Value, rng: &mut Rng, names: &[String]) {
    let total = size(root);
    let donor = node_mut(root, rng.below(total))
        .cloned()
        .unwrap_or(Value::Null);
    let Some(node) = node_mut(root, rng.below(total)) else {
        return;
    };
    match rng.below(7) {
        0 | 1 => *node = odd_value(rng, names),
        2 => match node {
            Value::Object(m) if !m.is_empty() => {
                let key = m.keys().nth(rng.below(m.len())).cloned().unwrap();
                m.remove(&key);
            }
            Value::Array(a) if !a.is_empty() => {
                a.remove(rng.below(a.len()));
            }
            _ => *node = Value::Null,
        },
        3 => match node {
            // Duplicate an entry: two sources or items with one name or id.
            Value::Array(a) if !a.is_empty() => {
                let copy = a[rng.below(a.len())].clone();
                a.insert(rng.below(a.len() + 1), copy);
            }
            Value::Object(m) => {
                m.insert(format!("k{}", rng.below(4)), odd_value(rng, names));
            }
            _ => *node = donor,
        },
        4 => match node {
            Value::Array(a) if a.len() > 1 => {
                let (i, j) = (rng.below(a.len()), rng.below(a.len()));
                a.swap(i, j);
            }
            _ => *node = donor,
        },
        // A subtree from elsewhere: a scene inside its own item list, a filter where a
        // source belongs.
        5 => *node = donor,
        _ => {
            let mut deep = odd_value(rng, names);
            for _ in 0..rng.below(40) {
                deep = Value::Array(vec![deep]);
            }
            *node = deep;
        }
    }
}

/// One change to the INI text: a line removed, duplicated or given an odd value.
fn mutate_ini(text: &str, rng: &mut Rng) -> String {
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    if lines.is_empty() {
        return text.to_owned();
    }
    let i = rng.below(lines.len());
    match rng.below(5) {
        0 => {
            lines.remove(i);
        }
        1 => {
            let copy = lines[i].clone();
            lines.insert(i, copy);
        }
        2 => {
            if let Some((key, _)) = lines[i].split_once('=') {
                let odd = [
                    "",
                    "-1",
                    "0",
                    "99999999999999999999",
                    "NaN",
                    "1e309",
                    "é",
                    "0/0",
                ];
                lines[i] = format!("{key}={}", odd[rng.below(odd.len())]);
            }
        }
        3 => lines[i] = "[".repeat(rng.below(3) + 1),
        _ => lines.insert(i, "[General]".to_owned()),
    }
    lines.join("\n")
}

/// Byte-level damage: truncation and flipped bytes.
fn damage(bytes: &mut Vec<u8>, rng: &mut Rng) {
    match rng.below(3) {
        0 => bytes.truncate(rng.below(bytes.len() + 1)),
        _ => {
            for _ in 0..=rng.below(8) {
                let at = rng.below(bytes.len());
                if let Some(b) = bytes.get_mut(at) {
                    *b ^= 1 << rng.below(8);
                }
            }
        }
    }
}

/// The profile sets the fixtures have: none, basic only, simple, advanced.
fn profile(rng: &mut Rng) -> Option<ProfileFiles> {
    match rng.below(4) {
        0 => None,
        1 => Some(ProfileFiles::from_ini(BASIC_INI)),
        2 => {
            let mut p = ProfileFiles::from_ini(SIMPLE_INI);
            p.service_json = Some(SIMPLE_SERVICE.into());
            Some(p)
        }
        _ => {
            let mut p = ProfileFiles::from_ini(ADVANCED_INI);
            p.service_json = Some(ADVANCED_SERVICE.into());
            p.stream_encoder = Some(ADVANCED_STREAM.into());
            p.record_encoder = Some(ADVANCED_RECORD.into());
            Some(p)
        }
    }
}

/// Damages one of a profile's JSON files or its INI.
fn mutate_profile(p: &mut ProfileFiles, rng: &mut Rng) {
    let json = |bytes: &mut Option<Vec<u8>>, rng: &mut Rng| {
        let Some(b) = bytes.as_mut() else { return };
        match serde_json::from_slice::<Value>(b) {
            Ok(mut v) if rng.chance(2) => {
                mutate_tree(&mut v, rng, &[]);
                *b = serde_json::to_vec(&v).unwrap();
            }
            _ => damage(b, rng),
        }
    };
    match rng.below(4) {
        0 => p.basic_ini = mutate_ini(&String::from_utf8_lossy(&p.basic_ini), rng).into_bytes(),
        1 => json(&mut p.service_json, rng),
        2 => json(&mut p.stream_encoder, rng),
        _ => json(&mut p.record_encoder, rng),
    }
}

fn options(rng: &mut Rng, names: &[String]) -> Options {
    let mut o = Options::default();
    if rng.chance(4) {
        let only: BTreeSet<String> = (0..rng.below(3))
            .filter_map(|_| names.get(rng.below(names.len().max(1))).cloned())
            .collect();
        o.scenes = SceneChoice::Only(only);
    }
    o.hotkeys = !rng.chance(5);
    o.video_filters = !rng.chance(5);
    o.audio_filters = !rng.chance(5);
    o.canvas = !rng.chance(5);
    o
}

/// One case: build a damaged input, plan it twice, check the contract. Returns whether
/// a plan was made.
fn case(seed: u64) -> bool {
    let mut rng = Rng(seed);
    let mut root: Value = serde_json::from_str(SHOW).unwrap();
    let mut all_names = Vec::new();
    names(&root, &mut all_names);
    for _ in 0..=rng.below(6) {
        mutate_tree(&mut root, &mut rng, &all_names);
    }
    let mut json = serde_json::to_vec(&root).unwrap();
    if rng.chance(6) {
        damage(&mut json, &mut rng);
    }
    let mut profile = profile(&mut rng);
    if let Some(p) = profile.as_mut()
        && rng.chance(2)
    {
        mutate_profile(p, &mut rng);
    }
    let options = options(&mut rng, &all_names);
    let run = || {
        plan(
            &json,
            profile.as_ref(),
            &Mappers::builtin(),
            &Everything,
            &NoLookup,
            &options,
        )
    };
    match run() {
        Err(ImportError::Internal(e)) => {
            panic!("seed {seed}: the importer built a bad collection: {e}")
        }
        Err(_) => false,
        Ok(first) => {
            let again = run().unwrap_or_else(|e| panic!("seed {seed}: second run failed: {e}"));
            assert_eq!(
                first.collection, again.collection,
                "seed {seed}: not deterministic"
            );
            assert_eq!(
                first.profile, again.profile,
                "seed {seed}: not deterministic"
            );
            assert_eq!(
                first.report.entries.len(),
                again.report.entries.len(),
                "seed {seed}: not deterministic"
            );
            true
        }
    }
}

/// Runs `cases` seeds from `from`; most damage still leaves an importable file, so the
/// importer's deeper paths run, not only its first refusal.
fn run(from: u64, cases: u64) {
    let planned = (from..from + cases).filter(|s| case(*s)).count() as u64;
    assert!(
        planned * 2 >= cases,
        "only {planned} of {cases} cases made a plan"
    );
}

#[test]
fn damaged_obs_files_never_panic_and_never_build_a_bad_collection() {
    run(0, 300);
}

#[test]
fn the_unchanged_fixtures_still_plan() {
    for p in [None, Some(ProfileFiles::from_ini(BASIC_INI))] {
        plan(
            SHOW.as_bytes(),
            p.as_ref(),
            &Mappers::builtin(),
            &Everything,
            &NoLookup,
            &Options::default(),
        )
        .unwrap();
    }
}

/// Regression (found by the slow tier, 2026-12-04): a crop filter whose left and right
/// insets add past `u32::MAX` overflowed while sizing the item.
#[test]
fn a_crop_filter_with_huge_insets_does_not_overflow() {
    let json = SHOW.replace(
        r#""left": 40, "top": 0, "right": 40, "bottom": 0"#,
        r#""left": 4294967295, "top": 4294967295, "right": 4294967295, "bottom": 4294967295"#,
    );
    assert_ne!(json, SHOW, "the fixture's crop filter moved");
    plan(
        json.as_bytes(),
        None,
        &Mappers::builtin(),
        &Everything,
        &NoLookup,
        &Options::default(),
    )
    .unwrap();
}

/// Regression (found by the slow tier, 2026-12-04): a group placed twice in one scene
/// gave a collection whose group items were not next to each other (`Internal`).
#[test]
fn a_group_placed_twice_in_a_scene_keeps_the_first() {
    let mut root: Value = serde_json::from_str(SHOW).unwrap();
    let sources = root["sources"].as_array_mut().unwrap();
    let group = sources
        .iter()
        .find(|s| s["id"] == "group")
        .map(|g| g["name"].clone())
        .expect("the fixture has a group");
    let main = sources.iter_mut().find(|s| s["name"] == "Main").unwrap();
    let items = main["settings"]["items"].as_array_mut().unwrap();
    let placed = items.iter().find(|i| i["name"] == group).cloned().unwrap();
    items.insert(1, placed);
    let p = plan(
        &serde_json::to_vec(&root).unwrap(),
        None,
        &Mappers::builtin(),
        &Everything,
        &NoLookup,
        &Options::default(),
    )
    .unwrap();
    assert!(
        p.report
            .entries
            .iter()
            .any(|e| e.reason.english().contains("placed in this scene twice")),
        "{:?}",
        p.report.entries
    );
}

/// Like `run`, split into one seed range per core: every seed is independent, so the
/// slow tier checks the same 20 000 seeds in a fraction of the time (one thread took
/// over 60 s on the 4-core CI runners and hit nextest's terminate-after).
fn run_on_every_core(from: u64, cases: u64) {
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get() as u64);
    let chunk = cases.div_ceil(threads);
    let planned: u64 = std::thread::scope(|s| {
        let workers: Vec<_> = (0..threads)
            .map(|i| {
                let start = from + i * chunk;
                let end = (start + chunk).min(from + cases);
                s.spawn(move || (start..end).filter(|seed| case(*seed)).count() as u64)
            })
            .collect();
        workers.into_iter().map(|w| w.join().unwrap()).sum()
    });
    assert!(
        planned * 2 >= cases,
        "only {planned} of {cases} cases made a plan"
    );
}

#[test]
#[ignore = "slow: 20 000 damaged OBS files, about a minute on one core"]
fn slow_damaged_obs_files_never_panic_and_never_build_a_bad_collection() {
    run_on_every_core(1_000_000, 20_000);
}
