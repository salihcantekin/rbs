//! `cargo xtask bump <protocol|scene-format>`: moves the numbers a branch took for a
//! shared counter past the ones main took meanwhile (ADR-0144 Q9; CLAUDE.md "Numbers
//! you do not pick yourself").
//!
//! Parallel branches ask the coordinator for the next control API protocol version or
//! scene format, and two of them sometimes end up with the same one. Run on the
//! branch, before the merge: the command reads the counter at the merge base with
//! `--onto` (default `origin/main`), at `HEAD` and on `--onto`. When main moved past
//! the merge base, every number the branch took (above the merge base's) moves up by
//! the same amount, in the lines the branch added only:
//!
//! - `protocol`: every `1.NNN` with a taken minor number (the constant in
//!   `crates/rbs-api/src/session.rs`, doc lines, spec headings, tests);
//! - `scene-format`: every taken number in the added lines of
//!   `crates/rbs-user-data/src/scenes.rs`, and elsewhere a taken number written after
//!   the word "format" (`Scene format 36`, `(format 36, ADR-...)`, `format = 36`).
//!
//! Each replacement is printed. Added lines that still hold a taken number in another
//! form are listed for a look by hand. `--dry-run` changes nothing. The working tree
//! must have no uncommitted change in the files it rewrites. Change fragments (the
//! other half of ADR-0144 Q9: the spec section written at merge time) are not built;
//! the branch writes its spec section with its number as before.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::process::Command;

pub const USAGE: &str = "\
usage: cargo xtask bump <protocol|scene-format> [--onto <rev>] [--dry-run]
  Moves the branch's protocol or scene format numbers past those --onto (default
  origin/main) took since the merge base, in the lines the branch added.";

/// A shared counter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Counter {
    Protocol,
    SceneFormat,
}

impl Counter {
    pub(crate) fn file(self) -> &'static str {
        match self {
            Counter::Protocol => "crates/rbs-api/src/session.rs",
            Counter::SceneFormat => "crates/rbs-user-data/src/scenes.rs",
        }
    }

    /// The counter's value in the text of [`Self::file`].
    pub(crate) fn read(self, text: &str) -> Option<u32> {
        match self {
            Counter::Protocol => text.lines().find_map(|l| {
                l.trim()
                    .strip_prefix("pub const PROTOCOL_VERSION: &str = \"1.")?
                    .strip_suffix("\";")?
                    .parse()
                    .ok()
            }),
            Counter::SceneFormat => {
                let kind = text
                    .lines()
                    .position(|l| l.contains("const KIND: &'static str = \"scene-collection\";"))?;
                text.lines().skip(kind).find_map(|l| {
                    l.trim()
                        .strip_prefix("const FORMAT: u32 = ")?
                        .strip_suffix(';')?
                        .parse()
                        .ok()
                })
            }
        }
    }
}

/// Runs `cargo xtask bump` with the arguments after the command name.
pub fn run(root: &Path, args: &[String]) -> Result<(), String> {
    let mut iter = args.iter();
    let counter = match iter.next().map(String::as_str) {
        Some("protocol") => Counter::Protocol,
        Some("scene-format") => Counter::SceneFormat,
        _ => return Err(USAGE.to_owned()),
    };
    let mut onto = "origin/main".to_owned();
    let mut dry_run = false;
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--onto" => onto = iter.next().ok_or("--onto needs a revision")?.clone(),
            "--dry-run" => dry_run = true,
            other => return Err(format!("unknown argument {other}\n{USAGE}")),
        }
    }
    let base = git(root, &["merge-base", "HEAD", &onto])?.trim().to_owned();
    let value = |rev: &str| -> Result<u32, String> {
        let text = git(root, &["show", &format!("{rev}:{}", counter.file())])?;
        counter
            .read(&text)
            .ok_or_else(|| format!("no counter found in {} at {rev}", counter.file()))
    };
    let (at_base, at_head, at_onto) = (value(&base)?, value("HEAD")?, value(&onto)?);
    if at_head <= at_base {
        eprintln!("bump: the branch takes no new number ({at_head}); nothing to do");
        return Ok(());
    }
    if at_onto == at_base {
        eprintln!("bump: {onto} still has {at_onto}; the branch's {at_head} is free");
        return Ok(());
    }
    let shift = at_onto - at_base;
    let moves: BTreeMap<u32, u32> = (at_base + 1..=at_head).map(|v| (v, v + shift)).collect();
    eprintln!(
        "bump: {onto} moved from {at_base} to {at_onto}; moving the branch's {} to {}",
        list(moves.keys()),
        list(moves.values())
    );
    let changed = git(root, &["diff", "--name-only", &base, "HEAD"])?;
    let dirty = git(root, &["diff", "--name-only", "HEAD"])?;
    let mut leftovers = Vec::new();
    for file in changed.lines().filter(|f| !f.is_empty()) {
        let path = root.join(file);
        let Ok(text) = fs::read_to_string(&path) else {
            continue; // deleted or binary
        };
        let added = added_lines(&git(root, &["diff", "-U0", &base, "HEAD", "--", file])?);
        if added.is_empty() {
            continue;
        }
        let whole_line = file == counter.file();
        let mut out = Vec::new();
        let mut touched = false;
        for (n, line) in text.split_inclusive('\n').enumerate() {
            if !added.contains(&(n + 1)) {
                out.push(line.to_owned());
                continue;
            }
            let new = rewrite(counter, line, &moves, whole_line);
            if new != line {
                eprintln!("{file}:{}: {} -> {}", n + 1, line.trim(), new.trim());
                touched = true;
            } else if mentions(counter, line, &moves) {
                leftovers.push(format!("{file}:{}: {}", n + 1, line.trim()));
            }
            out.push(new);
        }
        if touched && !dry_run {
            if dirty.lines().any(|d| d == file) {
                return Err(format!(
                    "{file} has uncommitted changes; commit or stash them first"
                ));
            }
            fs::write(&path, out.concat()).map_err(|e| format!("write {file}: {e}"))?;
        }
    }
    if !leftovers.is_empty() {
        eprintln!("bump: these added lines still name a taken number; check them by hand:");
        for line in leftovers {
            eprintln!("  {line}");
        }
    }
    if dry_run {
        eprintln!("bump: dry run, nothing written");
    }
    Ok(())
}

fn list<'a>(values: impl Iterator<Item = &'a u32>) -> String {
    let values: Vec<String> = values.map(u32::to_string).collect();
    values.join(", ")
}

pub(crate) fn git(root: &Path, args: &[&str]) -> Result<String, String> {
    let output = Command::new("git")
        .current_dir(root)
        .args(args)
        .output()
        .map_err(|e| format!("run git {}: {e}", args.join(" ")))?;
    if !output.status.success() {
        return Err(format!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// The line numbers (in the new file) that a `git diff -U0` adds.
fn added_lines(diff: &str) -> Vec<usize> {
    let mut lines = Vec::new();
    for hunk in diff.lines().filter(|l| l.starts_with("@@ ")) {
        let Some(new) = hunk.split_whitespace().find(|w| w.starts_with('+')) else {
            continue;
        };
        let new = &new[1..];
        let (start, count) = match new.split_once(',') {
            Some((s, c)) => (s.parse().unwrap_or(0), c.parse().unwrap_or(0)),
            None => (new.parse().unwrap_or(0), 1),
        };
        lines.extend(start..start + count);
    }
    lines
}

/// The numbers in `line` with their byte ranges, as whole runs of digits.
fn numbers(line: &str) -> Vec<(usize, usize, u32)> {
    let bytes = line.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() {
            let start = i;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
            if let Ok(v) = line[start..i].parse() {
                out.push((start, i, v));
            }
        } else {
            i += 1;
        }
    }
    out
}

/// Whether the number at `start..end` of `line` is one the counter's rule moves.
fn counts_here(counter: Counter, line: &str, start: usize, end: usize, whole_line: bool) -> bool {
    let before = &line[..start];
    let after = line[end..].chars().next();
    if after.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '.') {
        return false;
    }
    match counter {
        Counter::Protocol => {
            before.ends_with("1.")
                && !before[..before.len() - 2].ends_with(|c: char| c.is_ascii_digit() || c == '.')
        }
        Counter::SceneFormat => {
            if before.ends_with(|c: char| c.is_alphanumeric() || c == '_' || c == '.' || c == '-') {
                return false;
            }
            whole_line
                || before
                    .trim_end_matches([' ', '=', ':', '`'])
                    .to_lowercase()
                    .ends_with("format")
        }
    }
}

fn rewrite(counter: Counter, line: &str, moves: &BTreeMap<u32, u32>, whole_line: bool) -> String {
    let mut out = String::with_capacity(line.len());
    let mut last = 0;
    for (start, end, value) in numbers(line) {
        if let Some(to) = moves.get(&value)
            && counts_here(counter, line, start, end, whole_line)
        {
            out.push_str(&line[last..start]);
            out.push_str(&to.to_string());
            last = end;
        }
    }
    out.push_str(&line[last..]);
    out
}

/// Whether `line` holds a taken number in a form [`rewrite`] does not move.
fn mentions(counter: Counter, line: &str, moves: &BTreeMap<u32, u32>) -> bool {
    match counter {
        Counter::Protocol => false,
        Counter::SceneFormat => numbers(line).iter().any(|(_, _, v)| moves.contains_key(v)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn moves(pairs: &[(u32, u32)]) -> BTreeMap<u32, u32> {
        pairs.iter().copied().collect()
    }

    #[test]
    fn counters_are_read() {
        assert_eq!(
            Counter::Protocol.read("pub const PROTOCOL_VERSION: &str = \"1.134\";"),
            Some(134)
        );
        let scenes =
            "    const KIND: &'static str = \"scene-collection\";\n    const FORMAT: u32 = 35;\n";
        assert_eq!(Counter::SceneFormat.read(scenes), Some(35));
        let other = "    const FORMAT: u32 = 2;\n    const KIND: &'static str = \"scene-collection\";\n    const FORMAT: u32 = 35;\n";
        assert_eq!(Counter::SceneFormat.read(other), Some(35));
    }

    #[test]
    fn protocol_numbers_move() {
        let m = moves(&[(135, 137), (136, 138)]);
        let line = "/// `a.b` (protocol 1.135); see 1.136, not 11.135, 1.1350 or 2.1.135\n";
        assert_eq!(
            rewrite(Counter::Protocol, line, &m, false),
            "/// `a.b` (protocol 1.137); see 1.138, not 11.135, 1.1350 or 2.1.135\n"
        );
        assert_eq!(
            rewrite(
                Counter::Protocol,
                "pub const PROTOCOL_VERSION: &str = \"1.136\";",
                &m,
                true
            ),
            "pub const PROTOCOL_VERSION: &str = \"1.138\";"
        );
    }

    #[test]
    fn scene_format_numbers_move_only_after_format() {
        let m = moves(&[(36, 37)]);
        let f = |l: &str| rewrite(Counter::SceneFormat, l, &m, false);
        assert_eq!(
            f("### Scene format 36: x (ADR-0216)"),
            "### Scene format 37: x (ADR-0216)"
        );
        assert_eq!(f("format = 36"), "format = 37");
        assert_eq!(f("(format 36, ADR-0214)"), "(format 37, ADR-0214)");
        assert_eq!(f("let width = 36;"), "let width = 36;");
        assert!(mentions(Counter::SceneFormat, "let width = 36;", &m));
        let whole = rewrite(Counter::SceneFormat, "            return 36;", &m, true);
        assert_eq!(whole, "            return 37;");
        assert_eq!(
            rewrite(Counter::SceneFormat, "ADR-0036 x36 36.5", &m, true),
            "ADR-0036 x36 36.5"
        );
    }

    #[test]
    fn added_lines_from_a_zero_context_diff() {
        let diff = "diff --git a/x b/x\n@@ -1,0 +2,3 @@\n+a\n+b\n+c\n@@ -9 +12 @@\n-x\n+y\n@@ -20,2 +24,0 @@\n";
        assert_eq!(added_lines(diff), [2, 3, 4, 12]);
    }
}
