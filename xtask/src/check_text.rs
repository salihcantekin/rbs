//! `cargo xtask check-text`: the host's user-facing sentences may only fall (ADR-0215
//! decision 9).
//!
//! The studio host and the OBS importer send a message id with arguments, and the
//! English lives in `rbs_ui::text`. The window's own text goes through the same table
//! (ADR-0273 decision 7). This check counts, per file, the string literals in
//! `crates/rbs-studio-host/src`, `crates/rbs-import-obs/src`, `crates/rbs-app/src`, and
//! in the `rbs-ui` command registry (`command.rs`, `command/`), `shortcut.rs` and
//! `settings_index.rs` that look like a sentence: the content, trimmed, starts with an
//! upper-case letter, contains a space and ends with `.`, `?` or `!` (a literal that
//! spans lines counts once). Left out:
//! comments and doc comments, the arguments of the log macros (`error!`, `warn!`,
//! `info!`, `debug!`, `trace!`) and of `expect`, every `impl fmt::Display` and `fmt::Debug` body (log
//! text, ADR-0215 decision 3), test modules (`#[cfg(test)]`) and `tests/`.
//!
//! Each file's count may not rise above its ceiling in `docs/quality/text-baseline.toml`
//! (a file that is not listed has 0). `--lower` writes fallen counts down; it is the
//! only way the file changes, and there is no exception mechanism.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

pub const USAGE: &str = "usage: cargo xtask check-text [--lower]";

const BASELINE: &str = "docs/quality/text-baseline.toml";
/// Folders and single files that are scanned.
const SCANNED: &[&str] = &[
    "crates/rbs-studio-host/src",
    "crates/rbs-import-obs/src",
    "crates/rbs-app/src",
    "crates/rbs-ui/src/command.rs",
    "crates/rbs-ui/src/command",
    "crates/rbs-ui/src/shortcut.rs",
    "crates/rbs-ui/src/settings_index.rs",
];
const LOG_MACROS: &[&str] = &["error!", "warn!", "info!", "debug!", "trace!"];

/// Runs `cargo xtask check-text` with the arguments after the command name.
pub fn run(root: &Path, args: &[String]) -> Result<(), Vec<String>> {
    match args {
        [] => check(root),
        [flag] if flag == "--lower" => lower(root),
        _ => Err(vec![USAGE.to_owned()]),
    }
}

/// The check on the tree at `root`.
pub fn check(root: &Path) -> Result<(), Vec<String>> {
    let counts = counts(root);
    let baseline = read_baseline(root).map_err(|e| vec![e])?;
    let mut errors = Vec::new();
    let mut fell = 0;
    for (file, count) in &counts {
        let ceiling = baseline.get(file).copied().unwrap_or(0);
        if *count > ceiling {
            errors.push(format!(
                "{file}: {count} sentences, ceiling {ceiling} ({BASELINE}). Add the sentence to \
                 the rbs_ui::text catalogue and send a Message (ADR-0215)"
            ));
        } else if *count < ceiling {
            fell += 1;
        }
    }
    fell += baseline.keys().filter(|f| !counts.contains_key(*f)).count();
    if fell > 0 {
        eprintln!("check-text: {fell} file(s) fell; run `cargo xtask check-text --lower`");
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}

/// Writes fallen counts down. Without a baseline file it writes the first one.
fn lower(root: &Path) -> Result<(), Vec<String>> {
    let counts = counts(root);
    let baseline = if root.join(BASELINE).exists() {
        let old = read_baseline(root).map_err(|e| vec![e])?;
        old.into_iter()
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
    let text =
        fs::read_to_string(root.join(BASELINE)).map_err(|e| format!("read {BASELINE}: {e}"))?;
    let value: toml::Value = toml::from_str(&text).map_err(|e| format!("parse {BASELINE}: {e}"))?;
    let Some(table) = value.get("files").and_then(toml::Value::as_table) else {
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
        "# Ceilings of `cargo xtask check-text` (xtask/src/check_text.rs, ADR-0215 decision 9):\n\
         # user-facing sentences built in the studio host, the OBS importer, rbs-app and the\n\
         # rbs-ui command registry, shortcut and settings index modules, per file.\n\
         # Each may only fall. Never edit by hand: `cargo xtask check-text --lower`.\n\n\
         [files]\n",
    );
    for (file, count) in counts {
        text.push_str(&format!("\"{file}\" = {count}\n"));
    }
    fs::write(root.join(BASELINE), text).map_err(|e| format!("write {BASELINE}: {e}"))
}

/// Sentences per file (only files with at least one), paths relative to `root`.
fn counts(root: &Path) -> BTreeMap<String, u32> {
    let mut out = BTreeMap::new();
    for (rel, library) in library_text(root) {
        let n = sentences(&library);
        if n > 0 {
            out.insert(rel, n);
        }
    }
    out
}

/// The scanned files outside tests: each one's path relative to `root` and its lines
/// outside test modules, joined. `check-i18n` scans the same text for labels.
pub(crate) fn library_text(root: &Path) -> Vec<(String, String)> {
    let mut files = Vec::new();
    for dir in SCANNED {
        let src = root.join(dir);
        if src.is_file() {
            if let Ok(text) = fs::read_to_string(&src) {
                files.push((src, text));
            }
        } else {
            crate::check_logs::visit(&src, &mut |file, text| {
                files.push((file.to_path_buf(), text.to_owned()));
            });
        }
    }
    // A test module declared in one scanned file (`command.rs`) lives in another
    // (`command/tests.rs`), so the test files are found across every scanned file.
    let tests: Vec<_> = files
        .iter()
        .flat_map(|(f, t)| crate::check_logs::test_modules(f, t))
        .collect();
    let mut out = Vec::new();
    for (file, text) in &files {
        let test_file = file
            .file_name()
            .is_some_and(|n| n.to_string_lossy().ends_with("tests.rs"));
        if test_file || tests.iter().any(|t| file.starts_with(t)) {
            continue;
        }
        let library: Vec<&str> = crate::check_logs::outside_tests(text)
            .map(|(_, l)| l)
            .collect();
        let rel = file.strip_prefix(root).unwrap_or(file);
        out.push((rel.to_string_lossy().replace('\\', "/"), library.join("\n")));
    }
    out
}

/// A lexed piece of Rust: a string literal's content, a bracket, or other code.
#[derive(Debug, PartialEq)]
pub(crate) enum Token {
    Str(usize, String),
    Open(usize, char),
    Close(usize, char),
}

/// String literals and brackets of `src`, comments and char literals skipped, and the
/// code with every literal and comment blanked (for finding names).
pub(crate) fn lex(src: &str) -> (Vec<Token>, String) {
    let b: Vec<char> = src.chars().collect();
    let mut tokens = Vec::new();
    let mut code = String::with_capacity(src.len());
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        let next = b.get(i + 1).copied();
        if c == '/' && next == Some('/') {
            while i < b.len() && b[i] != '\n' {
                code.push(' ');
                i += 1;
            }
        } else if c == '/' && next == Some('*') {
            let mut depth = 0;
            while i < b.len() {
                if b[i] == '/' && b.get(i + 1) == Some(&'*') {
                    depth += 1;
                    code.push_str("  ");
                    i += 2;
                } else if b[i] == '*' && b.get(i + 1) == Some(&'/') {
                    depth -= 1;
                    code.push_str("  ");
                    i += 2;
                    if depth == 0 {
                        break;
                    }
                } else {
                    code.push(if b[i] == '\n' { '\n' } else { ' ' });
                    i += 1;
                }
            }
        } else if c == '"' || (c == 'r' && matches!(next, Some('"' | '#')) && is_raw(&b, i)) {
            let start = i;
            let hashes = if c == 'r' {
                i += 1;
                let mut h = 0;
                while b.get(i) == Some(&'#') {
                    h += 1;
                    i += 1;
                }
                Some(h)
            } else {
                None
            };
            i += 1; // the opening quote
            let mut content = String::new();
            while i < b.len() {
                match hashes {
                    None if b[i] == '\\' => {
                        content.push(b[i]);
                        if let Some(&e) = b.get(i + 1) {
                            content.push(e);
                        }
                        i += 2;
                        continue;
                    }
                    None if b[i] == '"' => break,
                    Some(h) if b[i] == '"' && (1..=h).all(|k| b.get(i + k) == Some(&'#')) => {
                        i += h;
                        break;
                    }
                    _ => {}
                }
                content.push(b[i]);
                i += 1;
            }
            i += 1; // the closing quote
            for ch in &b[start..i.min(b.len())] {
                code.push(if *ch == '\n' { '\n' } else { ' ' });
            }
            tokens.push(Token::Str(start, content));
        } else if c == '\'' && is_char_literal(&b, i) {
            let end = b[i + 1..]
                .iter()
                .enumerate()
                .skip(1)
                .find(|(k, ch)| **ch == '\'' && b[i + *k] != '\\')
                .map_or(i + 1, |(k, _)| i + 1 + k);
            for _ in i..=end {
                code.push(' ');
            }
            i = end + 1;
        } else {
            if matches!(c, '(' | '[' | '{') {
                tokens.push(Token::Open(i, c));
            } else if matches!(c, ')' | ']' | '}') {
                tokens.push(Token::Close(i, c));
            }
            code.push(c);
            i += 1;
        }
    }
    (tokens, code)
}

/// `r"` or `r#"` that starts a raw string, not the end of a name such as `for`.
fn is_raw(b: &[char], i: usize) -> bool {
    let before = i.checked_sub(1).map(|k| b[k]);
    if before.is_some_and(|p| p.is_alphanumeric() || p == '_') {
        return false;
    }
    let mut k = i + 1;
    while b.get(k) == Some(&'#') {
        k += 1;
    }
    b.get(k) == Some(&'"')
}

/// A char literal (`'a'`, `'\n'`, `'"'`), not a lifetime (`'a`).
fn is_char_literal(b: &[char], i: usize) -> bool {
    matches!(
        (b.get(i + 1), b.get(i + 2)),
        (Some('\\'), _) | (Some(_), Some('\''))
    )
}

/// The char offsets covered by the arguments of the log macros and `expect`, and by
/// `impl … Display for …` and `impl … Debug for …` bodies.
pub(crate) fn excluded(tokens: &[Token], code: &str) -> Vec<(usize, usize)> {
    let chars: Vec<char> = code.chars().collect();
    let text: String = chars.iter().collect();
    let mut starts = Vec::new();
    let at = |byte: usize| text[..byte].chars().count();
    for name in LOG_MACROS.iter().chain([&".expect"]) {
        let mut from = 0;
        while let Some(found) = text[from..].find(name) {
            let byte = from + found;
            from = byte + name.len();
            let ok_before = text[..byte]
                .chars()
                .next_back()
                .is_none_or(|p| !(p.is_alphanumeric() || p == '_'))
                || name.starts_with('.');
            if ok_before {
                starts.push((at(byte + name.len()), '('));
            }
        }
    }
    let mut from = 0;
    while let Some(found) = text[from..].find("impl") {
        let byte = from + found;
        from = byte + 4;
        let head_end = text[byte..].find('{').map_or(text.len(), |k| byte + k);
        let head = &text[byte..head_end];
        if head.contains("Display for") || head.contains("Debug for") {
            starts.push((at(head_end), '{'));
        }
    }
    let mut spans = Vec::new();
    for (start, open) in starts {
        // The first opening bracket of that kind at or after `start`, on code.
        let Some(idx) = tokens
            .iter()
            .position(|t| matches!(t, Token::Open(p, c) if *p >= start && *c == open))
        else {
            continue;
        };
        // Skip whitespace only between the name and its bracket.
        if let Token::Open(p, _) = tokens[idx]
            && chars[start..p].iter().any(|c| !c.is_whitespace())
        {
            continue;
        }
        let mut depth = 0i32;
        for t in &tokens[idx..] {
            match t {
                Token::Open(..) => depth += 1,
                Token::Close(p, _) => {
                    depth -= 1;
                    if depth == 0 {
                        if let Token::Open(s, _) = tokens[idx] {
                            spans.push((s, *p));
                        }
                        break;
                    }
                }
                Token::Str(..) => {}
            }
        }
    }
    spans
}

/// Whether a literal's content reads as a sentence.
pub(crate) fn is_sentence(content: &str) -> bool {
    let t = content.trim();
    t.chars().next().is_some_and(|c| c.is_ascii_uppercase())
        && t.contains(' ')
        && t.ends_with(['.', '?', '!'])
}

/// The sentence literals of `src` outside the excluded spans.
fn sentences(src: &str) -> u32 {
    let (tokens, code) = lex(src);
    let spans = excluded(&tokens, &code);
    let n = tokens
        .iter()
        .filter(|t| match t {
            Token::Str(at, content) => {
                is_sentence(content) && !spans.iter().any(|(s, e)| at > s && at < e)
            }
            _ => false,
        })
        .count();
    u32::try_from(n).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_each_sentence_literal_once() {
        let src = r##"
fn f() -> Refusal {
    Refusal::Invalid("There is no scene.".into());
    Refusal::Conflict(format!("End the stream {} first!", 1).into());
    let q = "Is this a question?";
    let multi = "The first line
        and the second.";
    let raw = r#"A raw sentence."#;
}
"##;
        assert_eq!(sentences(src), 5);
    }

    #[test]
    fn leaves_out_what_is_not_a_sentence() {
        let src = r##"
// "A sentence in a comment."
/// "A sentence in a doc comment."
/* "A sentence in a block comment." */
fn f() {
    let a = "lower case start.";
    let b = "NoSpace.";
    let c = "No full stop";
    let d = "{name} is gone.";
    let e = '"';
    let f = "Ends with a quote \" here.";
}
"##;
        assert_eq!(sentences(src), 1, "only the escaped-quote literal counts");
    }

    #[test]
    fn leaves_out_log_macros_expect_and_display() {
        let src = r#"
fn f() {
    rbs_core::warn!(Area::Studio, "The device went away.");
    debug!(Area::Studio, "Something {} happened.", x);
    let v = thing.expect("The list is never empty.");
    let w = "This one counts.";
}
impl fmt::Display for E {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("A log sentence.")
    }
}
impl std::fmt::Display for F {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Another log sentence.")
    }
}
"#;
        assert_eq!(sentences(src), 1);
    }

    #[test]
    fn a_lifetime_is_not_a_char_literal() {
        let src = r#"
fn f<'a>(x: &'a str) -> &'a str {
    "It still counts."
}
"#;
        assert_eq!(sentences(src), 1);
    }

    /// A tree with one file of each kind that is scanned, and a test module that is
    /// declared in one scanned file and lives in another.
    #[test]
    fn scans_the_window_and_the_registry_but_not_their_tests() {
        let root = std::env::temp_dir().join(format!("rbs-check-text-{}", std::process::id()));
        let write = |path: &str, text: &str| {
            let p = root.join(path);
            fs::create_dir_all(p.parent().expect("a parent")).expect("a folder");
            fs::write(p, text).expect("a file");
        };
        write(
            "crates/rbs-ui/src/command.rs",
            "#[cfg(test)]\nmod tests;\nconst A: &str = \"One sentence here.\";\n",
        );
        write(
            "crates/rbs-ui/src/command/tests.rs",
            "const T: &str = \"A test sentence.\";\n",
        );
        write(
            "crates/rbs-ui/src/command/labels.rs",
            "const B: &str = \"Another sentence here.\";\n",
        );
        write(
            "crates/rbs-ui/src/shortcut.rs",
            "const S: &str = \"The shortcut sentence.\";\n",
        );
        write(
            "crates/rbs-ui/src/settings_index.rs",
            "const I: &str = \"Not a sentence\";\n",
        );
        write(
            "crates/rbs-ui/src/other.rs",
            "const O: &str = \"Not scanned at all.\";\n",
        );
        write(
            "crates/rbs-app/src/studio_ui.rs",
            "fn f() { let _ = (\"First one.\", \"Second one.\"); }\n#[cfg(test)]\nmod tests {\n    const X: &str = \"Inline test.\";\n}\n",
        );
        let found = counts(&root);
        fs::remove_dir_all(&root).expect("a clean-up");
        let found: Vec<(&str, u32)> = found.iter().map(|(k, v)| (k.as_str(), *v)).collect();
        assert_eq!(
            found,
            [
                ("crates/rbs-app/src/studio_ui.rs", 2),
                ("crates/rbs-ui/src/command.rs", 1),
                ("crates/rbs-ui/src/command/labels.rs", 1),
                ("crates/rbs-ui/src/shortcut.rs", 1),
            ]
        );
    }
}
