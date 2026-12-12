//! `cargo xtask perf-snapshot`: a fixed list of benches against a stored baseline per
//! machine (quality plan WP-19; `measure-performance` skill).
//!
//! It runs the benches in [`BENCHES`] (one or two per hot path area) with short
//! Criterion times, reads each benchmark's median from Criterion's
//! `<target>/criterion/**/new/` files written during this run, and compares them with
//! `docs/perf/snapshot/<machine>.toml`. `--save` writes the medians there instead.
//! Benches build with the `bench` profile (release settings), so the numbers are fit
//! for a comparison on the same machine; a different machine needs its own file. GPU
//! benches measure nothing where there is no adapter.
//!
//! The report flags a median more than [`SLOWER`] above the baseline. It exits with an
//! error only with `--strict`: short runs are noisy, and a flagged bench is re-run on
//! its own with the `measure-performance` skill before anyone acts on it.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::SystemTime;

pub const USAGE: &str = "\
usage: cargo xtask perf-snapshot --machine <name> [--save] [--strict] [--only <crate>]
  Runs the fixed bench list and compares the medians with
  docs/perf/snapshot/<machine>.toml (names like mac-m4pro, sc-pc, cloud).
  --save    write the medians as that machine's baseline
  --strict  exit with an error when a median is more than 10 % slower
  --only    run only the benches of one crate";

/// A median this much above the baseline is flagged.
pub const SLOWER: f64 = 0.10;

/// The fixed list: crate and bench target, one or two per hot path area
/// (`docs/architecture/hot-paths.md`).
pub const BENCHES: &[(&str, &str)] = &[
    ("rbs-core", "timing"),
    ("rbs-graph", "executor"),
    ("rbs-audio", "nodes"),
    ("rbs-audio-filters", "node"),
    ("rbs-audio-io", "ring"),
    ("rbs-gpu", "compositor"),
    ("rbs-nodes", "export"),
    ("rbs-mux-fmp4", "mux"),
];

/// Criterion's arguments: short times keep the whole list at a few minutes of running.
const CRITERION_ARGS: &[&str] = &["--noplot", "--warm-up-time", "1", "--measurement-time", "3"];

#[derive(Debug, PartialEq, Eq)]
struct Options {
    machine: String,
    save: bool,
    strict: bool,
    only: Option<String>,
}

fn parse(args: &[String]) -> Result<Options, String> {
    let mut machine = None;
    let mut options = Options {
        machine: String::new(),
        save: false,
        strict: false,
        only: None,
    };
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--machine" => machine = Some(iter.next().ok_or("--machine needs a name")?.clone()),
            "--save" => options.save = true,
            "--strict" => options.strict = true,
            "--only" => options.only = Some(iter.next().ok_or("--only needs a crate")?.clone()),
            other => return Err(format!("unknown argument {other}\n{USAGE}")),
        }
    }
    let machine = machine.ok_or_else(|| USAGE.to_owned())?;
    if machine.is_empty()
        || !machine
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    {
        return Err("--machine takes a name of lower-case letters, digits and -".to_owned());
    }
    if let Some(only) = &options.only
        && !BENCHES.iter().any(|(c, _)| c == only)
    {
        return Err(format!("{only} has no bench in the list"));
    }
    options.machine = machine;
    Ok(options)
}

/// Runs `cargo xtask perf-snapshot` with the arguments after the command name.
pub fn run(root: &Path, args: &[String]) -> Result<ExitCode, String> {
    let options = parse(args)?;
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("target"));
    let started = SystemTime::now();
    for (krate, bench) in BENCHES
        .iter()
        .filter(|(c, _)| options.only.as_deref().is_none_or(|o| o == *c))
    {
        let (cargo, mut command) = crate::cargo_command();
        command
            .current_dir(root)
            .args(["bench", "-p", krate, "--bench", bench, "--"])
            .args(CRITERION_ARGS);
        eprintln!("perf-snapshot: {krate} {bench}");
        let status = command
            .status()
            .map_err(|e| format!("run {cargo} bench: {e}"))?;
        if !status.success() {
            return Err(format!("cargo bench -p {krate} --bench {bench} failed"));
        }
    }
    let now = read_medians(&target.join("criterion"), started);
    if now.is_empty() {
        return Err("no Criterion results were written".to_owned());
    }
    let file = root
        .join("docs/perf/snapshot")
        .join(format!("{}.toml", options.machine));
    if options.save {
        let mut all = read_baseline(&file).unwrap_or_default();
        all.extend(now);
        write_baseline(&file, &all, &options.machine)?;
        eprintln!(
            "perf-snapshot: wrote {} medians to {}",
            all.len(),
            file.display()
        );
        return Ok(ExitCode::SUCCESS);
    }
    let baseline = read_baseline(&file)
        .map_err(|e| format!("{e}; run with --save first on this machine to write its baseline"))?;
    let (report, slower) = compare(&baseline, &now);
    for line in &report {
        eprintln!("{line}");
    }
    eprintln!(
        "perf-snapshot on {}: {} benchmarks, {} more than {:.0} % slower",
        options.machine,
        now.len(),
        slower,
        SLOWER * 100.0
    );
    Ok(if options.strict && slower > 0 {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    })
}

/// Medians in nanoseconds by Criterion's full benchmark id, from the `new/` results
/// written at or after `since`.
fn read_medians(dir: &Path, since: SystemTime) -> BTreeMap<String, f64> {
    let mut out = BTreeMap::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            if path.file_name().is_some_and(|n| n == "new") {
                let estimates = path.join("estimates.json");
                let fresh = fs::metadata(&estimates)
                    .and_then(|m| m.modified())
                    .is_ok_and(|m| m >= since);
                if fresh
                    && let (Ok(e), Ok(b)) = (
                        fs::read_to_string(&estimates),
                        fs::read_to_string(path.join("benchmark.json")),
                    )
                    && let Some((id, median)) = parse_result(&b, &e)
                {
                    out.insert(id, median);
                }
            } else {
                stack.push(path);
            }
        }
    }
    out
}

/// The full id from `benchmark.json` and the median from `estimates.json`.
fn parse_result(benchmark: &str, estimates: &str) -> Option<(String, f64)> {
    let b: serde_json::Value = serde_json::from_str(benchmark).ok()?;
    let e: serde_json::Value = serde_json::from_str(estimates).ok()?;
    Some((
        b["full_id"].as_str()?.to_owned(),
        e["median"]["point_estimate"].as_f64()?,
    ))
}

fn read_baseline(file: &Path) -> Result<BTreeMap<String, f64>, String> {
    let text = fs::read_to_string(file).map_err(|e| format!("read {}: {e}", file.display()))?;
    let value: toml::Value =
        toml::from_str(&text).map_err(|e| format!("parse {}: {e}", file.display()))?;
    let table = value
        .get("median_ns")
        .and_then(toml::Value::as_table)
        .ok_or_else(|| format!("{}: no [median_ns] table", file.display()))?;
    Ok(table
        .iter()
        .filter_map(|(k, v)| {
            v.as_float()
                .or_else(|| v.as_integer().map(|i| i as f64))
                .map(|f| (k.clone(), f))
        })
        .collect())
}

fn write_baseline(
    file: &Path,
    medians: &BTreeMap<String, f64>,
    machine: &str,
) -> Result<(), String> {
    let mut table = toml::map::Map::new();
    for (id, ns) in medians {
        table.insert(id.clone(), toml::Value::Float((ns * 10.0).round() / 10.0));
    }
    let mut root = toml::map::Map::new();
    root.insert("median_ns".to_owned(), toml::Value::Table(table));
    let body = toml::to_string(&toml::Value::Table(root))
        .map_err(|e| format!("write {}: {e}", file.display()))?;
    let text = format!(
        "# Bench medians on {machine} (`cargo xtask perf-snapshot --machine {machine} --save`).\n\
         # Written by the command; compare only on the same machine.\n\n{body}"
    );
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    }
    fs::write(file, text).map_err(|e| format!("write {}: {e}", file.display()))
}

/// One line per benchmark run now, and how many are more than [`SLOWER`] slower.
fn compare(baseline: &BTreeMap<String, f64>, now: &BTreeMap<String, f64>) -> (Vec<String>, usize) {
    let mut lines = Vec::new();
    let mut slower = 0;
    for (id, ns) in now {
        match baseline.get(id) {
            Some(base) if *base > 0.0 => {
                let change = ns / base - 1.0;
                let flag = if change > SLOWER {
                    slower += 1;
                    "  SLOWER"
                } else {
                    ""
                };
                lines.push(format!(
                    "{id}: {} -> {} ({:+.1} %){flag}",
                    human(*base),
                    human(*ns),
                    change * 100.0
                ));
            }
            _ => lines.push(format!("{id}: {} (no baseline)", human(*ns))),
        }
    }
    (lines, slower)
}

fn human(ns: f64) -> String {
    if ns >= 1e6 {
        format!("{:.2} ms", ns / 1e6)
    } else if ns >= 1e3 {
        format!("{:.2} us", ns / 1e3)
    } else {
        format!("{ns:.1} ns")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|a| (*a).to_owned()).collect()
    }

    #[test]
    fn options() {
        let o = parse(&args(&["--machine", "sc-pc", "--save"])).unwrap();
        assert_eq!(o.machine, "sc-pc");
        assert!(o.save && !o.strict);
        assert!(parse(&args(&[])).is_err());
        assert!(parse(&args(&["--machine", "My PC"])).is_err());
        assert!(parse(&args(&["--machine", "x", "--only", "rbs-app"])).is_err());
        assert!(parse(&args(&["--machine", "x", "--only", "rbs-gpu"])).is_ok());
    }

    #[test]
    fn every_listed_bench_exists() {
        let root = crate::workspace_root();
        for (krate, bench) in BENCHES {
            let file = root
                .join("crates")
                .join(krate)
                .join("benches")
                .join(format!("{bench}.rs"));
            assert!(file.is_file(), "{} is missing", file.display());
        }
    }

    #[test]
    fn criterion_results_are_read() {
        let b = r#"{"group_id":"executor_tick","function_id":"nodes","value_str":"8","full_id":"executor_tick/nodes/8","directory_name":"executor_tick/nodes/8"}"#;
        let e = r#"{"mean":{"point_estimate":10.0},"median":{"point_estimate":1234.5}}"#;
        assert_eq!(
            parse_result(b, e),
            Some(("executor_tick/nodes/8".to_owned(), 1234.5))
        );
        assert_eq!(parse_result("{}", e), None);
    }

    #[test]
    fn comparison_flags_slower_medians() {
        let base: BTreeMap<String, f64> =
            [("a".to_owned(), 1000.0), ("b".to_owned(), 2.0e6)].into();
        let now: BTreeMap<String, f64> = [
            ("a".to_owned(), 1200.0),
            ("b".to_owned(), 2.0e6),
            ("c".to_owned(), 5.0),
        ]
        .into();
        let (lines, slower) = compare(&base, &now);
        assert_eq!(slower, 1);
        assert_eq!(
            lines,
            [
                "a: 1.00 us -> 1.20 us (+20.0 %)  SLOWER",
                "b: 2.00 ms -> 2.00 ms (+0.0 %)",
                "c: 5.0 ns (no baseline)",
            ]
        );
    }
}
