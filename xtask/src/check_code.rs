//! `cargo xtask check-code`: code rules a compiler does not check, and counts that may
//! only fall (ADR-0144 Q6, quality plan WP-07 and WP-24).
//!
//! - **No unsafe where there is none.** Every crate under `crates/` whose Rust code
//!   (outside comments) never says `unsafe` has `#![forbid(unsafe_code)]` in each of
//!   `src/lib.rs` and `src/main.rs`, so a first `unsafe` block is a decision, not an
//!   accident (CLAUDE.md rule 7). The crates in [`FORBID_EXEMPT`] are left out.
//! - **Ratchet counts** in `docs/quality/ratchet-baseline.toml`: each count may not rise
//!   above its ceiling. `--lower` writes smaller counts down; nothing raises them (ask
//!   the owner first, then the merger edits the ceiling with the owner's approval in
//!   the commit message). The counts:
//!   - `source-kind-arms`, `source-class-arms`, `transition-kind-arms`: lines in
//!     library code (`src/`, outside test modules) that name a variant of the closed
//!     lists `SourceKind`, `SourceClass` or `TransitionKind` in a `match` arm or
//!     `matches!`. Rule 19 and ADR-0162 replace them with registries.
//!   - `hot-path-locks`: plain `.lock()` calls in the files that are hot as a whole
//!     ([`crate::check_logs::HOT`]); a contended lock on a hot path breaks rule 5.
//!   - `app-os-cfgs`: lines in `crates/rbs-app/src` with a `cfg(...)`, `cfg!(...)` or
//!     `cfg_attr(...)` that names `target_os` or `windows`. What differs by system
//!     belongs behind the platform shell (ADR-0222 decision 8); many left are for
//!     `rfd`, `global-hotkey` and `keyring`, so this is a ratchet, not a zero.
//! - **Must forbid.** The crates in [`MUST_FORBID`] carry `#![forbid(unsafe_code)]` in
//!   `src/lib.rs`, `src/main.rs`, `tests/all/main.rs` and every example, whether or not
//!   unsafe code comes back, so removing the attribute fails here (ADR-0222 decision 8).
//!   A root whose tree has inline `slint!` code uses `#![deny(unsafe_code)]` with that
//!   reason on the line, since the macro's `allow(unsafe_code)` is refused under
//!   `forbid`.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

pub const USAGE: &str = "usage: cargo xtask check-code [--lower]";

const BASELINE: &str = "docs/quality/ratchet-baseline.toml";

/// Crates that may not carry `#![forbid(unsafe_code)]`: the Slint-generated UI crates,
/// whose generated code is not ours to keep free of `unsafe` (ADR-0138).
pub const FORBID_EXEMPT: &[&str] = &[
    "rbs-app-ui",
    "rbs-app-ui-base",
    "rbs-app-ui-dialogs",
    "rbs-app-ui-main",
    "rbs-app-ui-probes",
    "rbs-app-ui-settings",
    "rbs-app-ui-single",
];

/// Crates whose every root must forbid unsafe code (ADR-0222 decision 8): their unsafe
/// code moved to adapter crates, and a new block must go there too.
pub const MUST_FORBID: &[&str] = &["rbs-app"];

/// The crate whose system-specific `cfg` lines are counted (`app-os-cfgs`).
const OS_CFG_CRATE: &str = "rbs-app";

/// The closed lists whose `match` arms are counted, with the count's name.
const CLOSED_LISTS: &[(&str, &str)] = &[
    ("SourceKind", "source-kind-arms"),
    ("SourceClass", "source-class-arms"),
    ("TransitionKind", "transition-kind-arms"),
];

/// Runs `cargo xtask check-code` with the arguments after the command name.
pub fn run(root: &Path, args: &[String]) -> Result<(), Vec<String>> {
    match args {
        [] => check(root),
        [flag] if flag == "--lower" => lower(root),
        _ => Err(vec![USAGE.to_owned()]),
    }
}

/// Both parts of the check on the tree at `root`.
pub fn check(root: &Path) -> Result<(), Vec<String>> {
    let mut errors = forbid_unsafe(root);
    errors.extend(must_forbid(root));
    let counts = counts(root);
    let baseline = read_baseline(root).map_err(|e| vec![e])?;
    for (name, (count, detail)) in &counts {
        let ceiling = baseline.get(name.as_str()).copied().unwrap_or(0);
        if *count > ceiling {
            errors.push(format!(
                "{name}: {count}, ceiling {ceiling} ({BASELINE}). Do not add to it: {}. Where: {}",
                advice(name),
                detail.join(", ")
            ));
        } else if *count < ceiling {
            eprintln!(
                "check-code: {name} fell from {ceiling} to {count}; run `cargo xtask check-code --lower`"
            );
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}

fn advice(name: &str) -> &'static str {
    if name == "hot-path-locks" {
        "use a lock-free queue or a pre-allocated slot on a hot path (CLAUDE.md rule 5)"
    } else {
        "extend the type's registry or an existing match instead of adding one (CLAUDE.md rule 19, ADR-0162)"
    }
}

/// Writes every count that fell below its ceiling down to the count.
fn lower(root: &Path) -> Result<(), Vec<String>> {
    let mut baseline = read_baseline(root).map_err(|e| vec![e])?;
    let mut changed = false;
    for (name, (count, _)) in counts(root) {
        let Some(ceiling) = baseline.get_mut(&name) else {
            eprintln!("check-code: {name} starts at {count}");
            baseline.insert(name, count);
            changed = true;
            continue;
        };
        if count < *ceiling {
            eprintln!("check-code: {name} {ceiling} -> {count}");
            *ceiling = count;
            changed = true;
        }
    }
    if changed {
        write_baseline(root, &baseline).map_err(|e| vec![e])?;
    }
    check(root)
}

fn read_baseline(root: &Path) -> Result<BTreeMap<String, u32>, String> {
    let text =
        fs::read_to_string(root.join(BASELINE)).map_err(|e| format!("read {BASELINE}: {e}"))?;
    let value: toml::Value = toml::from_str(&text).map_err(|e| format!("parse {BASELINE}: {e}"))?;
    let table = value
        .get("counts")
        .and_then(toml::Value::as_table)
        .ok_or_else(|| format!("{BASELINE}: no [counts] table"))?;
    table
        .iter()
        .map(|(k, v)| {
            v.as_integer()
                .and_then(|n| u32::try_from(n).ok())
                .map(|n| (k.clone(), n))
                .ok_or_else(|| format!("{BASELINE}: {k} is not a count"))
        })
        .collect()
}

fn write_baseline(root: &Path, counts: &BTreeMap<String, u32>) -> Result<(), String> {
    let mut text = String::from(
        "# Ceilings of `cargo xtask check-code` (xtask/src/check_code.rs). Each count may only\n\
         # fall. Never edit by hand: `cargo xtask check-code --lower` writes a fallen count down.\n\n\
         [counts]\n",
    );
    for (name, count) in counts {
        text.push_str(&format!("{name} = {count}\n"));
    }
    fs::write(root.join(BASELINE), text).map_err(|e| format!("write {BASELINE}: {e}"))
}

/// Every count with the files that make it up (`file count`, largest first).
fn counts(root: &Path) -> BTreeMap<String, (u32, Vec<String>)> {
    let crates = root.join("crates");
    let mut per_file: BTreeMap<&str, BTreeMap<String, u32>> = BTreeMap::new();
    for (_, name) in CLOSED_LISTS {
        per_file.insert(name, BTreeMap::new());
    }
    per_file.insert("hot-path-locks", BTreeMap::new());
    per_file.insert("app-os-cfgs", os_cfg_counts(&crates));
    for dir in crate_dirs(&crates) {
        let src = dir.join("src");
        let mut files = Vec::new();
        crate::check_logs::visit(&src, &mut |file, text| {
            files.push((file.to_path_buf(), text.to_owned()));
        });
        let tests: Vec<_> = files
            .iter()
            .flat_map(|(f, t)| crate::check_logs::test_modules(f, t))
            .collect();
        for (file, text) in &files {
            if tests.iter().any(|t| file.starts_with(t)) {
                continue;
            }
            let rel = file.strip_prefix(&crates).unwrap_or(file);
            let rel = rel.to_string_lossy().replace('\\', "/");
            for (_, line) in crate::check_logs::outside_tests(text) {
                let code = line.split("//").next().unwrap_or("");
                for (list, name) in CLOSED_LISTS {
                    if is_arm_naming(code, list)
                        && let Some(map) = per_file.get_mut(name)
                    {
                        *map.entry(rel.clone()).or_insert(0) += 1;
                    }
                }
            }
            if is_hot(&rel) {
                let n = crate::check_logs::outside_tests(text)
                    .map(|(_, l)| plain_locks(l.split("//").next().unwrap_or("")))
                    .sum::<u32>();
                if n > 0
                    && let Some(map) = per_file.get_mut("hot-path-locks")
                {
                    map.insert(rel.clone(), n);
                }
            }
        }
    }
    per_file
        .into_iter()
        .map(|(name, files)| {
            let total = files.values().sum();
            let mut detail: Vec<(String, u32)> = files.into_iter().collect();
            detail.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
            let detail = detail
                .into_iter()
                .take(8)
                .map(|(f, n)| format!("{f} {n}"))
                .collect();
            (name.to_owned(), (total, detail))
        })
        .collect()
}

/// Lines naming a system in a `cfg` per file of [`OS_CFG_CRATE`]'s `src`, tests
/// included (a test that differs by system is still a difference).
fn os_cfg_counts(crates: &Path) -> BTreeMap<String, u32> {
    let mut map = BTreeMap::new();
    crate::check_logs::visit(&crates.join(OS_CFG_CRATE).join("src"), &mut |file, text| {
        let n = u32::try_from(text.lines().filter(|l| names_os_cfg(l)).count()).unwrap_or(u32::MAX);
        if n > 0 {
            let rel = file.strip_prefix(crates).unwrap_or(file);
            map.insert(rel.to_string_lossy().replace('\\', "/"), n);
        }
    });
    map
}

/// Whether the code part of `line` has a `cfg` that names `target_os` or `windows`.
fn names_os_cfg(line: &str) -> bool {
    let code = line.split("//").next().unwrap_or("");
    let has_cfg = ["cfg(", "cfg!(", "cfg_attr("].iter().any(|c| {
        code.match_indices(c).any(|(at, _)| {
            !code[..at]
                .chars()
                .next_back()
                .is_some_and(|ch| ch.is_alphanumeric() || ch == '_')
        })
    });
    let names_os = code.contains("target_os")
        || code.match_indices("windows").any(|(at, _)| {
            let before = code[..at].chars().next_back();
            let after = code[at + 7..].chars().next();
            !before.is_some_and(|c| c.is_alphanumeric() || c == '_')
                && !after.is_some_and(|c| c.is_alphanumeric() || c == '_')
        });
    has_cfg && names_os
}

/// Roots of the [`MUST_FORBID`] crates that lack `#![forbid(unsafe_code)]`.
fn must_forbid(root: &Path) -> Vec<String> {
    let mut errors = Vec::new();
    for name in MUST_FORBID {
        let dir = root.join("crates").join(name);
        let mut roots: Vec<String> = ["src/lib.rs", "src/main.rs", "tests/all/main.rs"]
            .iter()
            .map(|r| (*r).to_owned())
            .collect();
        let mut examples: Vec<String> = fs::read_dir(dir.join("examples"))
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "rs"))
            .filter_map(|p| {
                p.file_name()
                    .map(|n| format!("examples/{}", n.to_string_lossy()))
            })
            .collect();
        examples.sort();
        roots.extend(examples);
        for root_file in roots {
            let Ok(text) = fs::read_to_string(dir.join(&root_file)) else {
                continue;
            };
            if !text.lines().any(forbids_unsafe) {
                errors.push(format!(
                    "crates/{name}/{root_file}: {name} must forbid unsafe code; its unsafe code lives in adapter crates (ADR-0222 decision 8)"
                ));
            }
        }
    }
    errors
}

/// Whether `line` forbids unsafe code: `#![forbid(unsafe_code)]`, or `deny` with the
/// reason that inline `slint!` code (which carries `allow(unsafe_code)`, refused under
/// `forbid`) is in the crate. A `deny` still fails any unsafe block not marked allowed.
fn forbids_unsafe(line: &str) -> bool {
    let line = line.trim();
    line == "#![forbid(unsafe_code)]"
        || (line.starts_with("#![deny(unsafe_code)]") && line.contains("slint!"))
}

fn crate_dirs(crates: &Path) -> Vec<std::path::PathBuf> {
    let mut dirs: Vec<_> = fs::read_dir(crates)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.join("Cargo.toml").is_file())
        .collect();
    dirs.sort();
    dirs
}

fn is_hot(rel: &str) -> bool {
    crate::check_logs::HOT.iter().any(|hot| {
        if hot.ends_with('/') {
            rel.starts_with(hot)
        } else {
            rel == *hot
        }
    })
}

/// Whether `code` is a `match` arm or `matches!` that names a variant of `list`.
fn is_arm_naming(code: &str, list: &str) -> bool {
    let named = code.match_indices(list).any(|(at, _)| {
        let before = code[..at].chars().next_back();
        !before.is_some_and(|c| c.is_alphanumeric() || c == '_')
            && code[at + list.len()..].starts_with("::")
            && code[at + list.len() + 2..]
                .chars()
                .next()
                .is_some_and(char::is_uppercase)
    });
    named
        && (code.contains("=>") || code.trim_start().starts_with('|') || code.contains("matches!("))
}

/// Plain `.lock()` calls in `code` (`try_lock` and `lock_api`-style names are not).
fn plain_locks(code: &str) -> u32 {
    u32::try_from(code.matches(".lock()").count()).unwrap_or(u32::MAX)
}

/// Crates without `unsafe` whose crate roots lack `#![forbid(unsafe_code)]`.
fn forbid_unsafe(root: &Path) -> Vec<String> {
    let crates = root.join("crates");
    let mut errors = Vec::new();
    for dir in crate_dirs(&crates) {
        let name = dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if FORBID_EXEMPT.contains(&name.as_str()) {
            continue;
        }
        let mut uses_unsafe = false;
        crate::check_logs::visit(&dir, &mut |_, text| {
            uses_unsafe |= text.lines().any(says_unsafe);
        });
        if uses_unsafe {
            continue;
        }
        for root_file in ["src/lib.rs", "src/main.rs"] {
            let path = dir.join(root_file);
            if let Ok(text) = fs::read_to_string(&path)
                && !text.lines().any(|l| l.trim() == "#![forbid(unsafe_code)]")
            {
                errors.push(format!(
                    "crates/{name}/{root_file}: the crate has no unsafe code, so its root needs `#![forbid(unsafe_code)]` (ADR-0144 Q6)"
                ));
            }
        }
    }
    errors
}

/// Whether the code part of `line` (not a comment) holds the word `unsafe`.
fn says_unsafe(line: &str) -> bool {
    let code = line.split("//").next().unwrap_or("");
    code.match_indices("unsafe").any(|(at, _)| {
        let before = code[..at].chars().next_back();
        let after = code[at + 6..].chars().next();
        !before.is_some_and(|c| c.is_alphanumeric() || c == '_')
            && !after.is_some_and(|c| c.is_alphanumeric() || c == '_')
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_repository_passes() {
        let root = crate::workspace_root();
        if let Err(errors) = check(&root) {
            panic!("cargo xtask check-code:\n{}", errors.join("\n"));
        }
    }

    #[test]
    fn match_arms_are_counted() {
        assert!(is_arm_naming("    SourceKind::Camera => 1,", "SourceKind"));
        assert!(is_arm_naming("  | SourceKind::Window", "SourceKind"));
        assert!(is_arm_naming(
            "matches!(k, api::SourceKind::Text)",
            "SourceKind"
        ));
        assert!(is_arm_naming(
            "0 => Some(api::TransitionKind::Cut),",
            "TransitionKind"
        ));
        assert!(!is_arm_naming("let k = SourceKind::Camera;", "SourceKind"));
        assert!(!is_arm_naming("x => MySourceKind::A,", "SourceKind"));
        assert!(!is_arm_naming("SourceKind::from_str(x) => 1", "SourceKind"));
    }

    #[test]
    fn plain_locks_are_counted() {
        assert_eq!(plain_locks("a.lock().unwrap(); b.try_lock();"), 1);
        assert_eq!(plain_locks("x.lock_slot()"), 0);
    }

    #[test]
    fn a_root_forbids_unsafe_or_denies_it_for_slint() {
        assert!(forbids_unsafe("#![forbid(unsafe_code)]"));
        assert!(forbids_unsafe(
            "#![deny(unsafe_code)] // Not forbid: inline slint! code carries allow(unsafe_code)."
        ));
        assert!(!forbids_unsafe("#![deny(unsafe_code)]"));
        assert!(!forbids_unsafe("// #![forbid(unsafe_code)]"));
    }

    #[test]
    fn os_cfgs_are_counted() {
        assert!(names_os_cfg("#[cfg(target_os = \"macos\")]"));
        assert!(names_os_cfg(
            "    #[cfg(any(windows, target_os = \"macos\"))]"
        ));
        assert!(names_os_cfg("if cfg!(windows) && x {"));
        assert!(names_os_cfg("#[cfg_attr(not(windows), allow(dead_code))]"));
        assert!(!names_os_cfg("#[cfg(test)]"));
        assert!(!names_os_cfg("// #[cfg(windows)] in a comment"));
        assert!(!names_os_cfg("#[cfg(feature = \"windows_extra\")]"));
        assert!(!names_os_cfg("let windows = cfg_names();"));
    }

    #[test]
    fn unsafe_words() {
        assert!(says_unsafe("    unsafe { f() }"));
        assert!(says_unsafe("unsafe impl Send for X {}"));
        assert!(!says_unsafe("// unsafe is not used"));
        assert!(!says_unsafe("#![forbid(unsafe_code)]"));
        assert!(!says_unsafe("let unsafe_count = 1;"));
    }
}
