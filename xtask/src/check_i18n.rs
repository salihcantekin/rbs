//! `cargo xtask check-i18n`: every text a user can see reaches the translation table
//! (ADR-0215, ADR-0273, CLAUDE.md rule 22). Reads files only, no build, so it runs in
//! `verify --quick` and in the pull request check.
//!
//! Three checks:
//!
//! 1. **Slint**: every `@tr(...)` text in `crates/rbs-app/ui` is in
//!    `translations/rbs.pot` (run `cargo xtask i18n-export` after adding one). That a
//!    `.slint` text literal has `@tr` at all is `check-ui`'s `tr` count.
//! 2. **Shipped languages**: the newest `translations/<tag>/<n>.po` of each language
//!    `translations/index.toml` marks `shipped = true` translates every entry of
//!    `rbs.pot` (a non-empty, non-`fuzzy` `msgstr`). A new English text therefore needs
//!    its Turkish words in the same pull request.
//! 3. **Labels built in Rust**: in the files `check-text` scans (studio host, OBS
//!    importer, `rbs-app`, the `rbs-ui` command registry, shortcuts and settings index),
//!    a string literal that reads as a label (`Start recording`, `Claude Desktop`: an
//!    upper-case start, words of letters, `-` or `'`, no sentence end, which is
//!    `check-text`'s) and is not a text of `rbs.pot` counts against the file's ceiling in
//!    `docs/quality/i18n-baseline.toml`. Log macros, `expect`, `Display` bodies and tests
//!    are left out as in `check-text`. A literal that is not shown text, or reads the
//!    same in every language (a product, OS or key name), carries `// tr: none (why)` on
//!    its line, as in `.slint` files. Counts may only fall: `--lower` writes them down,
//!    and there is no exception mechanism.
//!
//! The Rust part of `rbs.pot` being current needs a build; the `rbs-app` test
//! `i18n::the_rust_part_of_the_template_is_current` checks it.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use crate::check_text::Token;

pub const USAGE: &str = "usage: cargo xtask check-i18n [--lower]";

const BASELINE: &str = "docs/quality/i18n-baseline.toml";
const POT: &str = "translations/rbs.pot";
const MARKER: &str = "// tr: none (";

/// Runs `cargo xtask check-i18n` with the arguments after the command name.
pub fn run(root: &Path, args: &[String]) -> Result<(), Vec<String>> {
    match args {
        [] => check(root),
        [flag] if flag == "--lower" => lower(root),
        _ => Err(vec![USAGE.to_owned()]),
    }
}

/// All three checks on the tree at `root`.
pub fn check(root: &Path) -> Result<(), Vec<String>> {
    let pot_text = read(&root.join(POT)).map_err(|e| vec![e])?;
    let pot = parse_po(&pot_text);
    let mut errors = slint_texts_missing(root, &pot);
    errors.extend(shipped_gaps(root, &pot));
    errors.extend(label_errors(root, &pot));
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}

fn read(path: &Path) -> Result<String, String> {
    fs::read_to_string(path).map_err(|e| format!("read {}: {e}", path.display()))
}

/// One entry of a `.po` or `.pot` file, strings unescaped.
#[derive(Debug, Default, Clone, PartialEq)]
struct Entry {
    context: Option<String>,
    msgid: String,
    plural: Option<String>,
    msgstr: Vec<String>,
    fuzzy: bool,
}

impl Entry {
    fn key(&self) -> (Option<String>, String) {
        (self.context.clone(), self.msgid.clone())
    }

    fn translated(&self) -> bool {
        !self.fuzzy && !self.msgstr.is_empty() && self.msgstr.iter().all(|s| !s.is_empty())
    }
}

/// The entries of a `.po` or `.pot` text, the header (empty `msgid`) and obsolete
/// (`#~`) entries left out. A plain reader, enough for these checks.
fn parse_po(text: &str) -> Vec<Entry> {
    #[derive(PartialEq)]
    enum Field {
        None,
        Context,
        Id,
        Plural,
        Str,
    }
    let mut out = Vec::new();
    let mut cur = Entry::default();
    let mut started = false;
    let mut field = Field::None;
    let mut fuzzy_next = false;
    let finish = |cur: &mut Entry, started: &mut bool, out: &mut Vec<Entry>| {
        if *started && !cur.msgid.is_empty() {
            out.push(std::mem::take(cur));
        }
        *cur = Entry::default();
        *started = false;
    };
    for line in text.lines() {
        let line = line.trim();
        if let Some(flags) = line.strip_prefix("#,") {
            if flags.split(',').any(|f| f.trim() == "fuzzy") {
                fuzzy_next = true;
            }
            continue;
        }
        if line.starts_with('#') || line.is_empty() {
            if line.is_empty() || field == Field::Str {
                finish(&mut cur, &mut started, &mut out);
                field = Field::None;
            }
            continue;
        }
        let (name, rest) = match line.split_once(' ') {
            Some((n, r)) if !line.starts_with('"') => (n, r),
            _ => ("", line),
        };
        let value = unquote(rest);
        match name {
            "msgctxt" => {
                if field == Field::Str {
                    finish(&mut cur, &mut started, &mut out);
                }
                started = true;
                cur.fuzzy = std::mem::take(&mut fuzzy_next);
                cur.context = Some(value);
                field = Field::Context;
            }
            "msgid" => {
                if field == Field::Str {
                    finish(&mut cur, &mut started, &mut out);
                }
                if !started {
                    cur.fuzzy = std::mem::take(&mut fuzzy_next);
                }
                started = true;
                cur.msgid = value;
                field = Field::Id;
            }
            "msgid_plural" => {
                cur.plural = Some(value);
                field = Field::Plural;
            }
            n if n.starts_with("msgstr") => {
                cur.msgstr.push(value);
                field = Field::Str;
            }
            "" => match field {
                Field::Context => cur.context.get_or_insert_default().push_str(&value),
                Field::Id => cur.msgid.push_str(&value),
                Field::Plural => cur.plural.get_or_insert_default().push_str(&value),
                Field::Str => {
                    if let Some(last) = cur.msgstr.last_mut() {
                        last.push_str(&value);
                    }
                }
                Field::None => {}
            },
            _ => {}
        }
    }
    finish(&mut cur, &mut started, &mut out);
    out
}

/// The content of a `"..."` string, unescaped.
fn unquote(s: &str) -> String {
    let body = s.trim();
    let body = body.strip_prefix('"').unwrap_or(body);
    let body = body.strip_suffix('"').unwrap_or(body);
    unescape(body)
}

fn unescape(body: &str) -> String {
    let mut out = String::with_capacity(body.len());
    let mut chars = body.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('r') => out.push('\r'),
                Some(other) => out.push(other),
                None => {}
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Every English text of the template: `msgid` and `msgid_plural`.
fn english(pot: &[Entry]) -> BTreeSet<String> {
    pot.iter()
        .flat_map(|e| std::iter::once(e.msgid.clone()).chain(e.plural.clone()))
        .collect()
}

// ---- 1. Slint ---------------------------------------------------------------------

fn slint_texts_missing(root: &Path, pot: &[Entry]) -> Vec<String> {
    let known = english(pot);
    let mut files = Vec::new();
    collect(&root.join("crates/rbs-app/ui"), "slint", &mut files);
    let mut missing = BTreeSet::new();
    for file in files {
        let Ok(text) = fs::read_to_string(&file) else {
            continue;
        };
        for t in slint_msgids(&text) {
            if !known.contains(&t) {
                missing.insert(t);
            }
        }
    }
    if missing.is_empty() {
        return Vec::new();
    }
    vec![format!(
        "{POT} lacks {} text(s) the .slint files mark with @tr; run `cargo xtask i18n-export` \
         and translate them in each shipped language: {:?}",
        missing.len(),
        missing.iter().take(8).collect::<Vec<_>>()
    )]
}

fn collect(dir: &Path, ext: &str, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect(&path, ext, out);
        } else if path.extension().is_some_and(|e| e == ext) {
            out.push(path);
        }
    }
}

/// The English texts of the `@tr(...)` calls: `@tr("text")`, `@tr("ctx" => "text")` and
/// a plural form's singular (the same scan as `rbs_app::i18n::slint_msgids`).
fn slint_msgids(slint: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = slint;
    while let Some(at) = rest.find("@tr(") {
        rest = &rest[at + 4..];
        let mut last = None;
        let mut cursor = rest.trim_start();
        for _ in 0..2 {
            let Some((s, tail)) = read_string(cursor) else {
                break;
            };
            last = Some(s);
            match tail.trim_start().strip_prefix("=>") {
                Some(after) => cursor = after.trim_start(),
                None => break,
            }
        }
        out.extend(last);
    }
    out
}

/// A string literal at the start of `s`, unescaped, and what follows it.
fn read_string(s: &str) -> Option<(String, &str)> {
    let body = s.strip_prefix('"')?;
    let mut escaped = false;
    for (i, c) in body.char_indices() {
        match c {
            '\\' if !escaped => escaped = true,
            '"' if !escaped => return Some((unescape(&body[..i]), &body[i + 1..])),
            _ => escaped = false,
        }
    }
    None
}

// ---- 2. Shipped languages ---------------------------------------------------------

/// The tags `translations/index.toml` marks `shipped = true`.
fn shipped_tags(root: &Path) -> Result<Vec<String>, String> {
    let path = root.join("translations/index.toml");
    let value: toml::Value =
        toml::from_str(&read(&path)?).map_err(|e| format!("parse {}: {e}", path.display()))?;
    Ok(value
        .get("language")
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
        .filter(|l| l.get("shipped").and_then(toml::Value::as_bool) == Some(true))
        .filter_map(|l| {
            l.get("tag")
                .and_then(toml::Value::as_str)
                .map(str::to_owned)
        })
        .collect())
}

/// The newest `translations/<tag>/<n>.po`.
fn newest_po(root: &Path, tag: &str) -> Option<(u32, PathBuf)> {
    fs::read_dir(root.join("translations").join(tag))
        .ok()?
        .flatten()
        .filter_map(|f| {
            let path = f.path();
            let n = path
                .extension()
                .is_some_and(|e| e == "po")
                .then(|| path.file_stem()?.to_str()?.parse().ok())??;
            Some((n, path))
        })
        .max()
}

fn shipped_gaps(root: &Path, pot: &[Entry]) -> Vec<String> {
    let tags = match shipped_tags(root) {
        Ok(t) => t,
        Err(e) => return vec![e],
    };
    let mut errors = Vec::new();
    for tag in tags {
        let Some((n, path)) = newest_po(root, &tag) else {
            errors.push(format!(
                "{tag} is shipped but translations/{tag}/ has no .po file"
            ));
            continue;
        };
        let text = match read(&path) {
            Ok(t) => t,
            Err(e) => {
                errors.push(e);
                continue;
            }
        };
        let done: BTreeSet<_> = parse_po(&text)
            .into_iter()
            .filter(Entry::translated)
            .map(|e| e.key())
            .collect();
        let missing: Vec<String> = pot
            .iter()
            .filter(|e| !done.contains(&e.key()))
            .map(|e| match &e.context {
                Some(c) => format!("{c} | {}", e.msgid),
                None => e.msgid.clone(),
            })
            .collect();
        if !missing.is_empty() {
            errors.push(format!(
                "translations/{tag}/{n}.po lacks {} text(s) of {POT}; translate them in a new \
                 numbered file (ADR-0273) in the same pull request, such as {:?}",
                missing.len(),
                missing.iter().take(8).collect::<Vec<_>>()
            ));
        }
    }
    errors
}

// ---- 3. Labels built in Rust ------------------------------------------------------

/// Whether a literal's content reads as a label or a phrase: an upper-case start, words
/// of letters (each word's letters after its first in lower case, `'` inside, `,` `;`
/// `:` after), joined by spaces or `-`, at least one lower case letter, no sentence end.
fn is_label(content: &str) -> bool {
    let t = content.trim();
    if !t.chars().next().is_some_and(|c| c.is_ascii_uppercase())
        || !t.chars().any(char::is_lowercase)
        || crate::check_text::is_sentence(t)
    {
        return false;
    }
    t.split([' ', '-']).all(|word| {
        let word = word.strip_suffix([',', ';', ':']).unwrap_or(word);
        let mut chars = word.chars();
        chars.next().is_some_and(char::is_alphabetic)
            && chars.all(|c| c.is_lowercase() || c == '\'')
    })
}

/// Labels per file that are not texts of the template, paths relative to `root`.
fn counts(root: &Path, known: &BTreeSet<String>) -> BTreeMap<String, u32> {
    let mut out = BTreeMap::new();
    for (rel, library) in crate::check_text::library_text(root) {
        let n = labels(&library, known).len();
        if n > 0 {
            out.insert(rel, u32::try_from(n).unwrap_or(u32::MAX));
        }
    }
    out
}

/// The label literals of `src` outside the excluded spans, not in `known` and not on a
/// line with the `// tr: none (why)` marker.
fn labels(src: &str, known: &BTreeSet<String>) -> Vec<String> {
    let (tokens, code) = crate::check_text::lex(src);
    let spans = crate::check_text::excluded(&tokens, &code);
    let lines: Vec<&str> = src.lines().collect();
    let chars: Vec<char> = src.chars().collect();
    tokens
        .iter()
        .filter_map(|t| match t {
            Token::Str(at, content) => Some((*at, content)),
            _ => None,
        })
        .filter(|(at, content)| {
            is_label(content)
                && !known.contains(content.trim())
                && !spans.iter().any(|(s, e)| at > s && at < e)
        })
        .filter(|(at, _)| {
            let line = chars[..*at].iter().filter(|c| **c == '\n').count();
            !lines.get(line).is_some_and(|l| l.contains(MARKER))
        })
        .map(|(_, content)| content.clone())
        .collect()
}

fn label_errors(root: &Path, pot: &[Entry]) -> Vec<String> {
    let counts = counts(root, &english(pot));
    let baseline = match read_baseline(root) {
        Ok(b) => b,
        Err(e) => return vec![e],
    };
    let mut errors = Vec::new();
    let mut fell = 0;
    for (file, count) in &counts {
        let ceiling = baseline.get(file).copied().unwrap_or(0);
        if *count > ceiling {
            errors.push(format!(
                "{file}: {count} label(s) not in {POT}, ceiling {ceiling} ({BASELINE}). Put the \
                 text in the rbs_ui::text catalogue or a label list, run `cargo xtask \
                 i18n-export` and translate it; if it is not shown text or reads the same in \
                 every language, add `// tr: none (why)` on its line"
            ));
        } else if *count < ceiling {
            fell += 1;
        }
    }
    fell += baseline.keys().filter(|f| !counts.contains_key(*f)).count();
    if fell > 0 {
        eprintln!("check-i18n: {fell} file(s) fell; run `cargo xtask check-i18n --lower`");
    }
    errors
}

/// Writes fallen counts down. Without a baseline file it writes the first one.
fn lower(root: &Path) -> Result<(), Vec<String>> {
    let pot = parse_po(&read(&root.join(POT)).map_err(|e| vec![e])?);
    let counts = counts(root, &english(&pot));
    let baseline = if root.join(BASELINE).exists() {
        read_baseline(root)
            .map_err(|e| vec![e])?
            .into_iter()
            .filter_map(|(file, ceiling)| {
                let now = counts.get(&file).copied().unwrap_or(0);
                (now > 0).then_some((file, now.min(ceiling)))
            })
            .collect()
    } else {
        counts
    };
    write_baseline(root, &baseline).map_err(|e| vec![e])?;
    check(root)
}

fn read_baseline(root: &Path) -> Result<BTreeMap<String, u32>, String> {
    let text = read(&root.join(BASELINE))?;
    let value: toml::Value = toml::from_str(&text).map_err(|e| format!("parse {BASELINE}: {e}"))?;
    let Some(table) = value.get("labels").and_then(toml::Value::as_table) else {
        return Ok(BTreeMap::new());
    };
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
        "# Ceilings of `cargo xtask check-i18n` (xtask/src/check_i18n.rs, CLAUDE.md rule 22):\n\
         # labels built in Rust that are not texts of translations/rbs.pot, per file.\n\
         # Each may only fall. Never edit by hand: `cargo xtask check-i18n --lower`.\n\n\
         [labels]\n",
    );
    for (file, count) in counts {
        text.push_str(&format!("\"{file}\" = {count}\n"));
    }
    fs::write(root.join(BASELINE), text).map_err(|e| format!("write {BASELINE}: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const POT_TEXT: &str = r#"msgid ""
msgstr ""
"Content-Type: text/plain; charset=UTF-8\n"

#: a.slint:1
msgctxt "Menu"
msgid "Open"
msgstr ""

msgid "{n} item"
msgid_plural "{n} items"
msgstr[0] ""
msgstr[1] ""

msgid "Say \"hi\""
msgstr ""
"#;

    #[test]
    fn reads_context_plural_escapes_and_fuzzy() {
        let po = format!(
            "{}\n#, fuzzy\nmsgid \"Late\"\nmsgstr \"Geç\"\n\nmsgid \"Long\"\nmsgstr \"\"\n\"Uzun\"\n",
            POT_TEXT.replace(
                "msgid \"Open\"\nmsgstr \"\"",
                "msgid \"Open\"\nmsgstr \"Aç\""
            )
        );
        let entries = parse_po(&po);
        let ids: Vec<_> = entries.iter().map(|e| e.msgid.as_str()).collect();
        assert_eq!(ids, ["Open", "{n} item", "Say \"hi\"", "Late", "Long"]);
        assert_eq!(entries[0].context.as_deref(), Some("Menu"));
        assert_eq!(entries[1].plural.as_deref(), Some("{n} items"));
        let translated: Vec<_> = entries
            .iter()
            .filter(|e| e.translated())
            .map(|e| e.msgid.as_str())
            .collect();
        assert_eq!(
            translated,
            ["Open", "Long"],
            "fuzzy and empty are not translated"
        );
    }

    #[test]
    fn the_slint_scan_reads_plain_context_and_plural_calls() {
        let src = r#"
            a: @tr("Hello \"you\""),
            b: @tr("Menu" => "Open"),
            c: @tr("{n} item" | "{n} items" % n),
        "#;
        assert_eq!(slint_msgids(src), ["Hello \"you\"", "Open", "{n} item"]);
    }

    #[test]
    fn a_label_is_words_with_an_upper_case_start() {
        for yes in [
            "Start recording",
            "Claude Desktop",
            "Add-ons",
            "Don't save",
            "Go",
            "Not allowed; allow it first",
        ] {
            assert!(is_label(yes), "{yes}");
        }
        for no in [
            "start",
            "RBS",
            "OverlayHost",
            "VB-Cable",
            "Scene {n}",
            "A sentence here.",
            "X",
            "Area_1",
            "",
        ] {
            assert!(!is_label(no), "{no}");
        }
    }

    #[test]
    fn counts_labels_not_in_the_template_and_honours_the_marker() {
        let known: BTreeSet<String> = ["Open".to_owned()].into();
        let src = r#"
fn f() {
    let a = "Open";
    let b = "Start recording";
    let c = "Claude Desktop"; // tr: none (a product name)
    rbs_core::warn!(Area::App, "Device lost");
    let d = x.expect("Never empty");
    let e = "snake_case";
}
"#;
        assert_eq!(labels(src, &known), ["Start recording"]);
    }

    /// A tree with a template, a shipped language missing one text, a `.slint` file
    /// with a text the template lacks, and a Rust label over its ceiling.
    #[test]
    fn the_check_reports_each_gap() {
        let root = std::env::temp_dir().join(format!("rbs-check-i18n-{}", std::process::id()));
        let write = |path: &str, text: &str| {
            let p = root.join(path);
            fs::create_dir_all(p.parent().expect("a parent")).expect("a folder");
            fs::write(p, text).expect("a file");
        };
        write(POT, POT_TEXT);
        write(
            "translations/index.toml",
            "format = 1\n[[language]]\ntag = \"tr\"\nshipped = true\n",
        );
        write("translations/tr/1.po", "msgid \"Gone\"\nmsgstr \"Yok\"\n");
        write(
            "translations/tr/2.po",
            "msgctxt \"Menu\"\nmsgid \"Open\"\nmsgstr \"Aç\"\n\n\
             msgid \"{n} item\"\nmsgid_plural \"{n} items\"\nmsgstr[0] \"{n} öğe\"\nmsgstr[1] \"{n} öğe\"\n",
        );
        write(
            "crates/rbs-app/ui/a.slint",
            "text: @tr(\"Menu\" => \"Open\");\ntext: @tr(\"New text\");\n",
        );
        write(
            "crates/rbs-app/src/page.rs",
            "fn f() { let _ = (\"Open\", \"Start recording\"); }\n",
        );
        write(BASELINE, "[labels]\n");
        let errors = check(&root).expect_err("three gaps");
        fs::remove_dir_all(&root).expect("a clean-up");
        assert_eq!(errors.len(), 3, "{errors:#?}");
        assert!(errors[0].contains("\"New text\""), "{}", errors[0]);
        assert!(
            errors[1].starts_with("translations/tr/2.po lacks 1 text") && errors[1].contains("Say"),
            "{}",
            errors[1]
        );
        assert!(
            errors[2].starts_with("crates/rbs-app/src/page.rs: 1 label"),
            "{}",
            errors[2]
        );
    }
}
