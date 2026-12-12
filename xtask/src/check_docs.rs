//! `cargo xtask check-docs`: documentation is checked like code (ADR-0144 Q8, quality
//! plan WP-02).
//!
//! It fails on:
//! - a relative Markdown link whose file does not exist, or whose `#anchor` names no
//!   heading (GitHub's heading ids) or `<a id>` in the target;
//! - a line starting with a merge conflict marker in any tracked text file;
//! - an ADR whose header has no `# ADR-NNNN:` title or no `- Status:` line, or whose
//!   status does not start with a known word; an ADR missing from the index in
//!   `docs/adr/README.md`, an index row without its file, or a row whose title or
//!   first status word differs from the header;
//! - a line in `docs/adr/implementation.toml` that names no ADR, has a malformed
//!   state, or marks a Proposed ADR as anything but `not started`;
//! - a workspace crate missing from the layer table in
//!   `docs/architecture/overview.md`, or a crate named there that does not exist;
//! - a path of `docs/architecture/hot-paths.md` that `.github/CODEOWNERS` does not
//!   cover.
//!
//! It also runs as a unit test of `xtask`, so `cargo test --workspace` catches drift
//! when nobody calls `verify` (ADR-0144, "Alternatives").

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

pub const USAGE: &str = "usage: cargo xtask check-docs";

/// The first words an ADR status may start with.
const STATUS_WORDS: &[&str] = &[
    "Proposed",
    "Accepted",
    "Superseded",
    "Rejected",
    "Closed",
    "Deprecated",
];

/// Tracked files that may hold conflict markers on purpose (fixtures).
const MARKER_ALLOWED: &[&str] = &[];

/// Runs `cargo xtask check-docs` with the arguments after the command name.
pub fn run(root: &Path, args: &[String]) -> Result<(), Vec<String>> {
    if !args.is_empty() {
        return Err(vec![USAGE.to_owned()]);
    }
    check(root)
}

/// Every check of this module on the tree at `root`.
pub fn check(root: &Path) -> Result<(), Vec<String>> {
    let files = tracked_files(root).map_err(|e| vec![e])?;
    let mut errors = Vec::new();
    let mut anchors = Anchors::default();
    for file in &files {
        let Ok(text) = fs::read_to_string(root.join(file)) else {
            continue; // binary or unreadable: no links and no markers to check
        };
        if !MARKER_ALLOWED.contains(&file.as_str()) {
            errors.extend(conflict_markers(file, &text));
        }
        if file.ends_with(".md") {
            for (line, target) in links(&text) {
                if let Some(problem) = check_link(root, file, &target, &mut anchors) {
                    errors.push(format!("{file}:{line}: {problem}"));
                }
            }
        }
    }
    errors.extend(check_adrs(root));
    errors.extend(check_layer_table(root));
    errors.extend(check_codeowners(root));
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}

/// Tracked files under `root`, relative and with `/` separators.
fn tracked_files(root: &Path) -> Result<Vec<String>, String> {
    let output = Command::new("git")
        .current_dir(root)
        .args(["ls-files", "-z"])
        .output()
        .map_err(|e| format!("run git ls-files: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "git ls-files failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    Ok(output
        .stdout
        .split(|b| *b == 0)
        .filter(|s| !s.is_empty())
        .map(|s| String::from_utf8_lossy(s).into_owned())
        .collect())
}

/// Lines that start with a merge conflict marker.
fn conflict_markers(file: &str, text: &str) -> Vec<String> {
    // Built at run time so this file does not hold the markers itself.
    let open = format!("{} ", "<".repeat(7));
    let close = format!("{} ", ">".repeat(7));
    text.lines()
        .enumerate()
        .filter(|(_, l)| l.starts_with(&open) || l.starts_with(&close))
        .map(|(n, _)| format!("{file}:{}: merge conflict marker", n + 1))
        .collect()
}

/// The relative link targets of a Markdown text with their line numbers: inline links
/// `[text](target)` and reference definitions `[name]: target`, outside fenced code
/// blocks and inline code. Web, mail and other scheme links are left out.
fn links(text: &str) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    let mut fence = false;
    for (n, line) in text.lines().enumerate() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            fence = !fence;
            continue;
        }
        if fence {
            continue;
        }
        let code = strip_inline_code(line);
        let mut targets = Vec::new();
        let mut rest = code.as_str();
        while let Some(at) = rest.find("](") {
            let after = &rest[at + 2..];
            let Some(end) = closing_paren(after) else {
                break;
            };
            let inner = after[..end].trim();
            let target = inner.split_whitespace().next().unwrap_or("");
            targets.push(target.trim_matches(|c| c == '<' || c == '>').to_owned());
            rest = &after[end..];
        }
        if let Some(def) = code.trim_start().strip_prefix('[')
            && let Some((_, target)) = def.split_once("]: ")
            && !def.starts_with('^')
        {
            if let Some(t) = target.split_whitespace().next() {
                targets.push(t.to_owned());
            }
        }
        for target in targets {
            if target.is_empty() || has_scheme(&target) {
                continue;
            }
            out.push((n + 1, target));
        }
    }
    out
}

/// The index of the `)` that closes a link target, allowing balanced parentheses.
fn closing_paren(text: &str) -> Option<usize> {
    let mut depth = 0usize;
    for (i, c) in text.char_indices() {
        match c {
            '(' => depth += 1,
            ')' if depth == 0 => return Some(i),
            ')' => depth -= 1,
            _ => {}
        }
    }
    None
}

fn has_scheme(target: &str) -> bool {
    match target.split_once(':') {
        Some((scheme, _)) => {
            !scheme.is_empty()
                && !scheme.contains('/')
                && !scheme.contains('#')
                && scheme
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '-' || c == '.')
        }
        None => false,
    }
}

/// `line` with the text between backticks removed.
fn strip_inline_code(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut inside = false;
    for c in line.chars() {
        if c == '`' {
            inside = !inside;
        } else if !inside {
            out.push(c);
        }
    }
    out
}

/// Heading ids of Markdown files, read once each.
#[derive(Default)]
struct Anchors(HashMap<PathBuf, BTreeSet<String>>);

impl Anchors {
    fn of(&mut self, path: &Path) -> &BTreeSet<String> {
        self.0
            .entry(path.to_path_buf())
            .or_insert_with(|| heading_ids(&fs::read_to_string(path).unwrap_or_default()))
    }
}

/// The ids GitHub gives the headings of a Markdown text, and explicit `<a id>` and
/// `<a name>` anchors.
fn heading_ids(text: &str) -> BTreeSet<String> {
    let mut ids = BTreeSet::new();
    let mut seen: HashMap<String, usize> = HashMap::new();
    let mut fence = false;
    for line in text.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            fence = !fence;
            continue;
        }
        if fence {
            continue;
        }
        let hashes = line.chars().take_while(|c| *c == '#').count();
        if (1..=6).contains(&hashes) && line[hashes..].starts_with(' ') {
            let slug = slug(line[hashes..].trim().trim_end_matches('#').trim());
            let n = seen.entry(slug.clone()).or_insert(0);
            ids.insert(if *n == 0 {
                slug.clone()
            } else {
                format!("{slug}-{n}")
            });
            *n += 1;
        }
        for key in ["<a id=\"", "<a name=\"", " id=\""] {
            let mut rest = line;
            while let Some(at) = rest.find(key) {
                let after = &rest[at + key.len()..];
                if let Some(end) = after.find('"') {
                    ids.insert(after[..end].to_owned());
                }
                rest = after;
            }
        }
    }
    ids
}

/// GitHub's heading id: link text instead of the link, then lower case, without
/// punctuation other than `-` and `_`, spaces as `-`.
fn slug(heading: &str) -> String {
    let text = link_text(heading);
    text.to_lowercase()
        .chars()
        .filter_map(|c| match c {
            ' ' => Some('-'),
            c if c.is_alphanumeric() || c == '-' || c == '_' => Some(c),
            _ => None,
        })
        .collect()
}

/// `[text](target)` replaced by `text`.
fn link_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("](") {
        let after = &rest[at + 2..];
        let Some(end) = closing_paren(after) else {
            break;
        };
        out.push_str(&rest[..at]);
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out.replace('[', "")
}

/// A problem with one link target in `file`, if any.
fn check_link(root: &Path, file: &str, target: &str, anchors: &mut Anchors) -> Option<String> {
    let (path, anchor) = match target.split_once('#') {
        Some((p, a)) => (p, Some(a)),
        None => (target, None),
    };
    let path = path.split('?').next().unwrap_or(path);
    let resolved = if path.is_empty() {
        root.join(file)
    } else if let Some(abs) = path.strip_prefix('/') {
        root.join(abs)
    } else {
        let dir = Path::new(file).parent().unwrap_or(Path::new(""));
        root.join(normalize(&dir.join(percent_decode(path))))
    };
    if !resolved.exists() {
        return Some(format!("broken link {target}: no such file"));
    }
    let anchor = anchor.filter(|a| !a.is_empty())?;
    if resolved.extension().is_none_or(|e| e != "md") || anchor.starts_with('L') {
        return None; // line anchors and anchors into code files are not checked
    }
    let anchor = percent_decode(anchor).to_lowercase();
    if anchors.of(&resolved).contains(&anchor) {
        None
    } else {
        Some(format!("broken link {target}: no heading with that id"))
    }
}

/// `path` without `.` and with `..` applied.
fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(b) = u8::from_str_radix(&text[i + 1..i + 3], 16)
        {
            out.push(b);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// One ADR's header.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Header {
    title: String,
    status: String,
}

/// The header of an ADR file: its `# ADR-NNNN: title` and `- Status:` lines.
fn parse_header(number: &str, text: &str) -> Result<Header, String> {
    let prefix = format!("# ADR-{number}: ");
    let title = text
        .lines()
        .find_map(|l| l.strip_prefix(&prefix))
        .ok_or_else(|| format!("no `{}` title line", prefix.trim_end()))?;
    let status = text
        .lines()
        .take_while(|l| !l.starts_with("## "))
        .find_map(|l| l.strip_prefix("- Status:"))
        .ok_or("no `- Status:` line in the header")?
        .trim();
    Ok(Header {
        title: title.trim().to_owned(),
        status: status.to_owned(),
    })
}

/// The first word of a status (`Accepted (2026-11-27)` is `Accepted`).
fn status_word(status: &str) -> &str {
    status
        .split(|c: char| !c.is_alphabetic())
        .next()
        .unwrap_or("")
}

/// The ADR index rows: number to (title, status cell).
fn parse_index(text: &str) -> BTreeMap<String, (String, String)> {
    let mut rows = BTreeMap::new();
    for line in text.lines() {
        let Some(rest) = line.strip_prefix("| [") else {
            continue;
        };
        let cells: Vec<&str> = rest.split(" | ").collect();
        if cells.len() < 3 {
            continue;
        }
        let number: String = cells[0].chars().take_while(char::is_ascii_digit).collect();
        if number.len() == 4 {
            rows.insert(
                number,
                (
                    cells[1].trim().to_owned(),
                    cells[2].trim_end_matches('|').trim().to_owned(),
                ),
            );
        }
    }
    rows
}

fn check_adrs(root: &Path) -> Vec<String> {
    let dir = root.join("docs/adr");
    let mut errors = Vec::new();
    let mut headers: BTreeMap<String, Header> = BTreeMap::new();
    let Ok(entries) = fs::read_dir(&dir) else {
        return vec!["docs/adr: cannot read the folder".to_owned()];
    };
    let mut names: Vec<String> = entries
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    for name in names {
        let number: String = name.chars().take(4).collect();
        if !name.ends_with(".md")
            || number.len() != 4
            || !number.chars().all(|c| c.is_ascii_digit())
        {
            continue;
        }
        let text = fs::read_to_string(dir.join(&name)).unwrap_or_default();
        match parse_header(&number, &text) {
            Ok(header) => {
                if !STATUS_WORDS.contains(&status_word(&header.status)) {
                    errors.push(format!(
                        "docs/adr/{name}: status `{}` does not start with one of {}",
                        header.status,
                        STATUS_WORDS.join(", ")
                    ));
                }
                if headers.insert(number.clone(), header).is_some() {
                    errors.push(format!("docs/adr/{name}: ADR-{number} has two files"));
                }
            }
            Err(e) => errors.push(format!("docs/adr/{name}: {e}")),
        }
    }
    let index = parse_index(&fs::read_to_string(dir.join("README.md")).unwrap_or_default());
    for (number, header) in &headers {
        match index.get(number) {
            None => errors.push(format!(
                "docs/adr/README.md: ADR-{number} is missing from the index"
            )),
            Some((title, status)) => {
                if *title != header.title {
                    errors.push(format!(
                        "docs/adr/README.md: ADR-{number} title `{title}` differs from its header `{}`",
                        header.title
                    ));
                }
                if status_word(status) != status_word(&header.status) {
                    errors.push(format!(
                        "docs/adr/README.md: ADR-{number} status `{}` differs from its header `{}`",
                        status_word(status),
                        status_word(&header.status)
                    ));
                }
            }
        }
    }
    for number in index.keys() {
        if !headers.contains_key(number) {
            errors.push(format!(
                "docs/adr/README.md: ADR-{number} is in the index but has no file"
            ));
        }
    }
    errors.extend(check_implementation(root, &headers));
    errors
}

/// `docs/adr/implementation.toml` against the ADR headers.
fn check_implementation(root: &Path, headers: &BTreeMap<String, Header>) -> Vec<String> {
    const FILE: &str = "docs/adr/implementation.toml";
    let Ok(text) = fs::read_to_string(root.join(FILE)) else {
        return Vec::new(); // until it exists every ADR counts as not started
    };
    let value: toml::Value = match toml::from_str(&text) {
        Ok(v) => v,
        Err(e) => return vec![format!("{FILE}: {e}")],
    };
    let Some(table) = value.get("adr").and_then(toml::Value::as_table) else {
        return vec![format!("{FILE}: no [adr] table")];
    };
    let mut errors = Vec::new();
    for (number, state) in table {
        let Some(state) = state.as_str() else {
            errors.push(format!("{FILE}: \"{number}\" is not a string"));
            continue;
        };
        if !(state == "done" || state == "not started" || state.starts_with("partial: ")) {
            errors.push(format!(
                "{FILE}: \"{number}\" = \"{state}\": use \"not started\", \"partial: <what is missing>\" or \"done\""
            ));
        }
        match headers.get(number) {
            None => errors.push(format!("{FILE}: \"{number}\" names no ADR")),
            Some(h) if status_word(&h.status) == "Proposed" && state != "not started" => errors
                .push(format!(
                    "{FILE}: ADR-{number} is Proposed, so its state can only be \"not started\""
                )),
            Some(_) => {}
        }
    }
    errors
}

/// Every crate under `crates/` is named in the layer table of the overview, and every
/// crate it names exists.
fn check_layer_table(root: &Path) -> Vec<String> {
    const FILE: &str = "docs/architecture/overview.md";
    let text = fs::read_to_string(root.join(FILE)).unwrap_or_default();
    let table: String = text
        .lines()
        .skip_while(|l| !l.starts_with("## Layers"))
        .skip(1)
        .take_while(|l| !l.starts_with("## "))
        .collect::<Vec<_>>()
        .join("\n");
    let named: BTreeSet<String> = table
        .split('`')
        .skip(1)
        .step_by(2)
        .filter(|s| {
            s.starts_with("rbs-")
                && s.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        })
        .map(str::to_owned)
        .collect();
    let mut errors = Vec::new();
    let crates: BTreeSet<String> = fs::read_dir(root.join("crates"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().join("Cargo.toml").is_file())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    for name in crates.difference(&named) {
        errors.push(format!(
            "{FILE}: crate {name} is missing from the layer table"
        ));
    }
    for name in named.difference(&crates) {
        errors.push(format!(
            "{FILE}: the layer table names {name}, which is not a crate"
        ));
    }
    errors
}

/// Every `crates/...` path of `hot-paths.md` is covered by a `.github/CODEOWNERS` rule.
fn check_codeowners(root: &Path) -> Vec<String> {
    let hot = fs::read_to_string(root.join("docs/architecture/hot-paths.md")).unwrap_or_default();
    let owners = fs::read_to_string(root.join(".github/CODEOWNERS")).unwrap_or_default();
    let patterns: Vec<&str> = owners
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| l.split_whitespace().next())
        .collect();
    let paths: BTreeSet<&str> = hot
        .split('`')
        .skip(1)
        .step_by(2)
        .filter(|s| s.starts_with("crates/") && !s.contains(' '))
        .collect();
    paths
        .into_iter()
        .filter(|p| !patterns.iter().any(|pat| owner_covers(pat, p)))
        .map(|p| format!(".github/CODEOWNERS: hot path {p} (docs/architecture/hot-paths.md) has no owner rule"))
        .collect()
}

/// Whether the CODEOWNERS pattern `pattern` (anchored, `*` within one segment, a
/// trailing `/` for a folder) covers `path` or every file under it.
fn owner_covers(pattern: &str, path: &str) -> bool {
    let pattern = pattern.trim_start_matches('/');
    let folder = pattern.ends_with('/');
    let pat: Vec<&str> = pattern.trim_end_matches('/').split('/').collect();
    let parts: Vec<&str> = path.trim_end_matches('/').split('/').collect();
    if parts.len() < pat.len() || (!folder && parts.len() != pat.len()) {
        // A pattern deeper than the path covers it only when the path is a folder
        // pattern itself, like `crates/rbs-input-*` against `/crates/rbs-input-*/`.
        return false;
    }
    pat.iter().zip(&parts).all(|(p, s)| glob(p, s))
}

/// `*` matches any run of characters in one path segment.
fn glob(pattern: &str, text: &str) -> bool {
    match pattern.split_once('*') {
        None => pattern == text,
        Some((head, tail)) => {
            let Some(rest) = text.strip_prefix(head) else {
                return false;
            };
            (0..=rest.len())
                .filter(|i| rest.is_char_boundary(*i))
                .any(|i| glob(tail, &rest[i..]))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_repository_passes() {
        let root = crate::workspace_root();
        if let Err(errors) = check(&root) {
            panic!("cargo xtask check-docs:\n{}", errors.join("\n"));
        }
    }

    #[test]
    fn links_are_found_outside_code() {
        let text = "See [a](a.md#x) and `[b](b.md)`.\n```\n[c](c.md)\n```\n[d]: ../d.md\n[w](https://x.y) [m](mailto:a@b) [h](#top)";
        let found: Vec<String> = links(text).into_iter().map(|(_, t)| t).collect();
        assert_eq!(found, ["a.md#x", "../d.md", "#top"]);
    }

    #[test]
    fn link_with_parentheses_in_target() {
        let found = links("[x](a_(b).md) after");
        assert_eq!(found, [(1, "a_(b).md".to_owned())]);
    }

    #[test]
    fn heading_ids_follow_github() {
        let ids = heading_ids(
            "# Title\n## Effects ([ADR-0120](../adr/0120.md), [ADR-0122](x.md))\n## Title\n### `code` and Q&A: yes\n<a id=\"custom\"></a>",
        );
        assert!(ids.contains("title"));
        assert!(ids.contains("title-1"));
        assert!(ids.contains("effects-adr-0120-adr-0122"));
        assert!(ids.contains("code-and-qa-yes"));
        assert!(ids.contains("custom"));
    }

    #[test]
    fn conflict_markers_are_found() {
        let open = format!("{} ours", "<".repeat(7));
        let text = format!("a\n{open}\nb\n");
        assert_eq!(
            conflict_markers("f.md", &text),
            ["f.md:2: merge conflict marker"]
        );
        assert!(conflict_markers("f.md", "a <<<<<<< b\n=======\n").is_empty());
    }

    #[test]
    fn adr_header_and_status() {
        let text = "# ADR-0007: A title\n\n- Status: Accepted (2026-11-27)\n- Date: x\n\n## Context\n- Status: Proposed\n";
        let h = parse_header("0007", text).unwrap();
        assert_eq!(h.title, "A title");
        assert_eq!(status_word(&h.status), "Accepted");
        assert!(parse_header("0007", "# ADR-0007: T\n## Context\n- Status: x").is_err());
        assert_eq!(status_word("Accepted; amended by"), "Accepted");
        assert_eq!(status_word("Proposed ACCEPTED"), "Proposed");
    }

    #[test]
    fn index_rows_are_read() {
        let text = "| ADR | Title | Status |\n| --- | --- | --- |\n| [0001](0001-a.md) | A b | Accepted; amended |\n";
        let index = parse_index(text);
        assert_eq!(
            index.get("0001"),
            Some(&("A b".to_owned(), "Accepted; amended".to_owned()))
        );
    }

    #[test]
    fn codeowners_patterns() {
        assert!(owner_covers(
            "/crates/rbs-gpu/",
            "crates/rbs-gpu/src/yuv.rs"
        ));
        assert!(owner_covers(
            "/crates/rbs-audio*/",
            "crates/rbs-audio-io/src/ring.rs"
        ));
        assert!(owner_covers("/crates/rbs-input-*/", "crates/rbs-input-*"));
        assert!(owner_covers("/crates/a/b.rs", "crates/a/b.rs"));
        assert!(!owner_covers("/crates/a/b.rs", "crates/a/c.rs"));
        assert!(!owner_covers(
            "/crates/rbs-core/src/time.rs",
            "crates/rbs-core/src/timing/edge.rs"
        ));
    }

    #[test]
    fn schemes_are_skipped() {
        assert!(has_scheme("https://x"));
        assert!(has_scheme("mailto:a@b"));
        assert!(!has_scheme("a.md"));
        assert!(!has_scheme("../a.md#x:y"));
    }
}
