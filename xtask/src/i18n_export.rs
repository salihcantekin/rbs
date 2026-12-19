//! `cargo xtask i18n-export [--check]`: writes `translations/rbs.pot` (ADR-0273
//! decision 9).
//!
//! The file has two parts. The Slint part is what `slint-tr-extractor` writes for every
//! `@tr` in `crates/rbs-app/ui`; this command runs the tool, drops the creation date and
//! the line numbers of the `#:` comments (they would change with every edit), and keeps
//! the result. The Rust part, after [`RUST_MARKER`], is text built in Rust; only
//! `rbs-app` can list it, so this command runs its test `i18n::the_rust_part_of_the_template_is_current`
//! with `RBS_I18N_WRITE=1`, which rewrites that part.
//!
//! `--check` only compares: it fails when the Slint part of the committed file differs
//! from what the extractor writes now (comments aside). The Rust part has its own test
//! in `rbs-app`, which `cargo xtask affected test` runs.
//!
//! The extractor is not a workspace dependency. Install it once with
//! `cargo install slint-tr-extractor --version =1.18.1`, or point
//! `RBS_SLINT_TR_EXTRACTOR` at it.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The line that starts the Rust part. Keep equal to `rbs_app::i18n::RUST_MARKER`
/// (a test below checks it).
const RUST_MARKER: &str =
    "# ---- Text built in Rust: edit nothing below, run `cargo xtask i18n-export` ----";

const UI_DIR: &str = "crates/rbs-app/ui";
const POT: &str = "translations/rbs.pot";
const TEST_FILTER: &str = "package(rbs-app) & test(i18n::the_rust_part_of_the_template_is_current)";

pub(crate) fn run(root: &Path, args: &[String]) -> Result<(), Vec<String>> {
    let check = match args {
        [] => false,
        [a] if a == "--check" => true,
        _ => return Err(vec!["usage: cargo xtask i18n-export [--check]".to_owned()]),
    };
    let slint = fresh_slint_part(root).map_err(|e| vec![e])?;
    let pot = root.join(POT);
    let current = fs::read_to_string(&pot).unwrap_or_default();
    let (current_slint, current_rust) = split(&current);
    if check {
        if entry_lines(current_slint) == entry_lines(&slint) {
            return Ok(());
        }
        return Err(vec![format!(
            "{POT} is out of date for the .slint files: run `cargo xtask i18n-export`"
        )]);
    }
    if let Some(dir) = pot.parent() {
        fs::create_dir_all(dir).map_err(|e| vec![format!("create {}: {e}", dir.display())])?;
    }
    fs::write(&pot, join(&slint, current_rust.unwrap_or_default()))
        .map_err(|e| vec![format!("write {}: {e}", pot.display())])?;
    rewrite_rust_part(root).map_err(|e| vec![e])?;
    println!("i18n-export: wrote {POT}");
    Ok(())
}

/// The extractor's output for every `.slint` file, normalised.
fn fresh_slint_part(root: &Path) -> Result<String, String> {
    let exe = env::var("RBS_SLINT_TR_EXTRACTOR").unwrap_or_else(|_| "slint-tr-extractor".into());
    let mut files = Vec::new();
    collect_slint(&root.join(UI_DIR), &mut files)?;
    if files.is_empty() {
        return Err(format!("no .slint file under {UI_DIR}"));
    }
    files.sort();
    let out = env::temp_dir().join(format!("rbs-i18n-{}.pot", std::process::id()));
    let status = Command::new(&exe)
        .current_dir(root)
        .args(["--package-name", "RBS", "-o"])
        .arg(&out)
        .args(files.iter().map(|f| f.strip_prefix(root).unwrap_or(f)))
        .status()
        .map_err(|e| {
            format!(
                "cannot run {exe}: {e}; install it with `cargo install slint-tr-extractor --version =1.18.1`"
            )
        })?;
    if !status.success() {
        return Err(format!("{exe} failed ({status})"));
    }
    let text = fs::read_to_string(&out).map_err(|e| format!("read {}: {e}", out.display()));
    let _ = fs::remove_file(&out);
    Ok(normalise(&text?))
}

fn collect_slint(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let entries = fs::read_dir(dir).map_err(|e| format!("read {}: {e}", dir.display()))?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_slint(&path, out)?;
        } else if path.extension().is_some_and(|e| e == "slint") {
            out.push(path);
        }
    }
    Ok(())
}

/// Rewrites the Rust part through the `rbs-app` test, the one crate that can list it.
fn rewrite_rust_part(root: &Path) -> Result<(), String> {
    let (cargo, mut command) = crate::cargo_command();
    let status = command
        .current_dir(root)
        .env("RBS_I18N_WRITE", "1")
        .args(["nextest", "run", "--workspace", "-E", TEST_FILTER])
        .status()
        .map_err(|e| format!("cannot run {cargo} nextest: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!(
            "the rbs-app test that writes the Rust part failed ({status})"
        ))
    }
}

/// The extractor's text without what changes on every run: the creation date, and the
/// line numbers of the `#:` source comments (a file is named once per entry).
fn normalise(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut seen_here: Vec<String> = Vec::new();
    for line in text.lines() {
        if line.starts_with("\"POT-Creation-Date:") {
            continue;
        }
        if let Some(places) = line.strip_prefix("#: ") {
            for place in places.split_whitespace() {
                let file = place.rsplit_once(':').map_or(place, |(f, _)| f);
                if !seen_here.iter().any(|s| s == file) {
                    seen_here.push(file.to_owned());
                    out.push_str("#: ");
                    out.push_str(file);
                    out.push('\n');
                }
            }
            continue;
        }
        if line.is_empty() {
            seen_here.clear();
        } else if !line.starts_with(['#', '"']) && !line.starts_with("msg") {
            // The extractor writes only the first line of a multi-line comment with its
            // `#.` prefix; the rest is not valid `.po`. Make it a comment line again.
            out.push_str("#. ");
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

/// Only the lines that say what an entry is: `msgctxt`, `msgid` and `msgid_plural`
/// (and their continuation lines), so a comment or header change does not count.
fn entry_lines(text: &str) -> Vec<&str> {
    let mut keep = false;
    let mut out = Vec::new();
    for line in text.lines() {
        if line.starts_with("msgctxt ")
            || line.starts_with("msgid ")
            || line.starts_with("msgid_plural ")
        {
            keep = true;
        } else if line.starts_with("msgstr") || line.starts_with('#') || line.is_empty() {
            keep = false;
        }
        if keep && !line.starts_with("msgid \"\"") {
            out.push(line);
        }
    }
    out
}

fn split(pot: &str) -> (&str, Option<&str>) {
    match pot.split_once(RUST_MARKER) {
        Some((slint, rust)) => (slint, Some(rust.strip_prefix('\n').unwrap_or(rust))),
        None => (pot, None),
    }
}

fn join(slint: &str, rust: &str) -> String {
    format!("{}\n\n{RUST_MARKER}\n{rust}", slint.trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXTRACTED: &str = "#\nmsgid \"\"\nmsgstr \"\"\n\"Project-Id-Version: RBS \\n\"\n\"POT-Creation-Date: 2026-12-18 23:35+0000\\n\"\n\"Language: \\n\"\n\n#: crates/rbs-app/ui/a.slint:70 crates/rbs-app/ui/a.slint:90\n#: crates/rbs-app/ui/b.slint:3\nmsgctxt \"Row\"\nmsgid \"{}: {}\"\nmsgstr \"\"\n\n#: crates/rbs-app/ui/a.slint:5\nmsgctxt \"Row\"\nmsgid \"Open\"\nmsgstr \"\"\n";

    #[test]
    fn normalising_drops_the_date_and_line_numbers() {
        let n = normalise(EXTRACTED);
        assert!(!n.contains("POT-Creation-Date"));
        assert!(!n.contains(".slint:"));
        assert!(n.contains(
            "#: crates/rbs-app/ui/a.slint\n#: crates/rbs-app/ui/b.slint\nmsgctxt \"Row\""
        ));
        // A file is named once per entry, and again for the next entry.
        assert_eq!(n.matches("#: crates/rbs-app/ui/a.slint\n").count(), 2);
        assert_eq!(normalise(&n), n);
    }

    #[test]
    fn the_unprefixed_rest_of_a_long_comment_becomes_a_comment() {
        let text =
            "#. first\nrest of it\n#: crates/rbs-app/ui/a.slint:1\nmsgid \"x\"\nmsgstr \"\"\n";
        let n = normalise(text);
        assert!(
            n.starts_with("#. first\n#. rest of it\n#: crates/rbs-app/ui/a.slint\n"),
            "{n}"
        );
    }

    #[test]
    fn a_moved_line_or_new_date_is_not_a_change() {
        let moved = EXTRACTED
            .replace("a.slint:70", "a.slint:71")
            .replace("2026-12-18", "2027-01-02");
        assert_eq!(
            entry_lines(&normalise(EXTRACTED)),
            entry_lines(&normalise(&moved))
        );
    }

    #[test]
    fn a_new_text_is_a_change() {
        let more = format!("{EXTRACTED}\nmsgctxt \"Row\"\nmsgid \"Close\"\nmsgstr \"\"\n");
        assert_ne!(
            entry_lines(&normalise(EXTRACTED)),
            entry_lines(&normalise(&more))
        );
    }

    #[test]
    fn split_and_join_round_trip() {
        let whole = join("slint part\n", "rust part\n");
        assert_eq!(split(&whole), ("slint part\n\n", Some("rust part\n")));
        assert_eq!(join("slint part\n\n", "rust part\n"), whole);
        assert_eq!(split("no marker"), ("no marker", None));
    }

    #[test]
    fn the_marker_matches_the_one_rbs_app_reads() {
        let source = fs::read_to_string(crate::workspace_root().join("crates/rbs-app/src/i18n.rs"))
            .expect("rbs-app/src/i18n.rs");
        assert!(source.contains(RUST_MARKER), "the marker lines differ");
    }
}
