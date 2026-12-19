//! `cargo xtask pack-translations <dir>`: copies the newest version of every shipped
//! language into a package's `translations` folder (ADR-0273 decisions 5 and 10).
//!
//! It reads `translations/index.toml`, takes each entry with `shipped = true`, checks
//! the file's size and that it is under `translations/`, and writes it as `<tag>.po`
//! with `X-RBS-Pack-Version: <version>` and `X-RBS-Language-Name: <name>` in its header,
//! so the app knows the shipped version for its status and Update action. The folder
//! is emptied first. A package with no shipped language gets an empty folder.

use std::fs;
use std::path::Path;

/// How the command is called.
pub const USAGE: &str = "usage: cargo xtask pack-translations <dir>
  writes the newest file of every shipped language as <dir>/<tag>.po (ADR-0273)";

const INDEX: &str = "translations/index.toml";
const PACK_VERSION: &str = "X-RBS-Pack-Version";
const LANGUAGE_NAME: &str = "X-RBS-Language-Name";

/// Runs the command.
pub fn run(root: &Path, args: &[String]) -> Result<usize, String> {
    let [out] = args else {
        return Err(USAGE.into());
    };
    let out = Path::new(out);
    // The folder is emptied first: refuse anything but a `translations` folder.
    if out.file_name().and_then(|n| n.to_str()) != Some("translations") {
        return Err(format!(
            "{}: the folder must be named `translations`",
            out.display()
        ));
    }
    let text = fs::read_to_string(root.join(INDEX)).map_err(|e| format!("{INDEX}: {e}"))?;
    let shipped = shipped(&text)?;
    if out.exists() {
        fs::remove_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
    }
    fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
    for lang in &shipped {
        let source = root.join(&lang.path);
        let bytes = fs::read(&source).map_err(|e| format!("{}: {e}", lang.path))?;
        if bytes.len() as u64 != lang.size {
            return Err(format!(
                "{}: {} bytes, but {INDEX} says {}",
                lang.path,
                bytes.len(),
                lang.size
            ));
        }
        let sha = sha_hex(&bytes);
        if sha != lang.sha256 {
            return Err(format!(
                "{}: SHA-256 {sha}, but {INDEX} says {}",
                lang.path, lang.sha256
            ));
        }
        let po = String::from_utf8(bytes).map_err(|_| format!("{}: not UTF-8", lang.path))?;
        let stamped = stamp(
            &po,
            &[
                (PACK_VERSION, &lang.version.to_string()),
                (LANGUAGE_NAME, &lang.name),
            ],
        )
        .map_err(|e| format!("{}: {e}", lang.path))?;
        let target = out.join(format!("{}.po", lang.tag));
        fs::write(&target, stamped).map_err(|e| format!("{}: {e}", target.display()))?;
    }
    Ok(shipped.len())
}

/// One shipped language of the index.
#[derive(Debug, PartialEq, Eq)]
struct Shipped {
    tag: String,
    name: String,
    version: u32,
    path: String,
    size: u64,
    sha256: String,
}

fn sha_hex(bytes: &[u8]) -> String {
    use sha2::Digest as _;
    sha2::Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The entries with `shipped = true`. A shipped entry that breaks a rule fails the
/// package build (the app would skip it, but a package must not ship a broken file).
fn shipped(index: &str) -> Result<Vec<Shipped>, String> {
    let value: toml::Value = toml::from_str(index).map_err(|e| format!("{INDEX}: {e}"))?;
    if value.get("format").and_then(toml::Value::as_integer) != Some(1) {
        return Err(format!("{INDEX}: format must be 1"));
    }
    let empty = Vec::new();
    let entries = value
        .get("language")
        .and_then(toml::Value::as_array)
        .unwrap_or(&empty);
    let mut out = Vec::new();
    for e in entries {
        if e.get("shipped").and_then(toml::Value::as_bool) != Some(true) {
            continue;
        }
        let text = |k: &str| e.get(k).and_then(toml::Value::as_str).map(str::to_owned);
        let number = |k: &str| e.get(k).and_then(toml::Value::as_integer);
        let (Some(tag), Some(name), Some(version), Some(path), Some(size), Some(sha256)) = (
            text("tag"),
            text("name"),
            number("version"),
            text("path"),
            number("size"),
            text("sha256"),
        ) else {
            return Err(format!(
                "{INDEX}: a shipped entry lacks tag, name, version, path or size"
            ));
        };
        // The same rule as `rbs_add_ons::language::check_tag`.
        let mut parts = tag.split('-');
        let tag_ok = tag.len() <= 35
            && parts.next().is_some_and(|p| {
                (2..=3).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_alphabetic())
            })
            && parts.all(|p| {
                (1..=8).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_alphanumeric())
            });
        if out
            .iter()
            .any(|s: &Shipped| s.tag.eq_ignore_ascii_case(&tag))
        {
            return Err(format!("{INDEX}: `{tag}` is shipped twice"));
        }
        let path_ok = path.starts_with("translations/")
            && path.ends_with(".po")
            && !path
                .split('/')
                .any(|p| p.is_empty() || p == "." || p == "..");
        if !tag_ok || !path_ok || name.contains(['\n', '\r', '"', '\\']) {
            return Err(format!("{INDEX}: shipped entry `{tag}` breaks a rule"));
        }
        let version = u32::try_from(version).map_err(|_| format!("{INDEX}: `{path}` version"))?;
        let size = u64::try_from(size).map_err(|_| format!("{INDEX}: `{path}` size"))?;
        out.push(Shipped {
            tag,
            name,
            version,
            path,
            size,
            sha256,
        });
    }
    Ok(out)
}

/// Writes `headers` into the header entry (`msgid ""`, `msgstr ""` and its continued
/// lines), replacing lines of the same names.
fn stamp(po: &str, headers: &[(&str, &str)]) -> Result<String, String> {
    let lines: Vec<&str> = po.lines().collect();
    let start = lines
        .iter()
        .position(|l| l.trim() == "msgid \"\"")
        .ok_or("no header entry (msgid \"\")")?;
    if lines.get(start + 1).map(|l| l.trim()) != Some("msgstr \"\"") {
        return Err("the header's msgstr must be \"\" followed by its lines".into());
    }
    let is_ours = |l: &str| {
        headers.iter().any(|(k, _)| {
            l.trim().strip_prefix('"').is_some_and(|rest| {
                rest.to_ascii_lowercase()
                    .starts_with(&format!("{}:", k.to_ascii_lowercase()))
            })
        })
    };
    let mut out: Vec<String> = Vec::with_capacity(lines.len() + headers.len());
    out.extend(lines[..=start + 1].iter().map(|l| (*l).to_owned()));
    let mut i = start + 2;
    while let Some(l) = lines.get(i)
        && l.trim_start().starts_with('"')
    {
        if !is_ours(l) {
            out.push((*l).to_owned());
        }
        i += 1;
    }
    for (k, v) in headers {
        out.push(format!("\"{k}: {v}\\n\""));
    }
    out.extend(lines[i..].iter().map(|l| (*l).to_owned()));
    let mut text = out.join("\n");
    text.push('\n');
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::{shipped, stamp};

    #[test]
    fn stamps_the_header_once() {
        let po = "# Turkish\nmsgid \"\"\nmsgstr \"\"\n\"Content-Type: text/plain; charset=UTF-8\\n\"\n\"X-RBS-Pack-Version: 1\\n\"\n\nmsgid \"Open\"\nmsgstr \"Aç\"\n";
        let out = stamp(
            po,
            &[
                ("X-RBS-Pack-Version", "7"),
                ("X-RBS-Language-Name", "Türkçe"),
            ],
        )
        .unwrap();
        assert_eq!(
            out,
            "# Turkish\nmsgid \"\"\nmsgstr \"\"\n\"Content-Type: text/plain; charset=UTF-8\\n\"\n\"X-RBS-Pack-Version: 7\\n\"\n\"X-RBS-Language-Name: Türkçe\\n\"\n\nmsgid \"Open\"\nmsgstr \"Aç\"\n"
        );
        assert!(stamp("msgid \"Open\"\nmsgstr \"Aç\"\n", &[]).is_err());
    }

    #[test]
    fn takes_only_shipped_entries() {
        let index = "format = 1\n\n[[language]]\ntag = \"tr\"\nname = \"Türkçe\"\nversion = 3\nshipped = true\npath = \"translations/tr/3.po\"\nsize = 10\nsha256 = \"x\"\n\n[[language]]\ntag = \"de\"\nname = \"Deutsch\"\nversion = 1\npath = \"translations/de/1.po\"\nsize = 10\nsha256 = \"x\"\n";
        let got = shipped(index).unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].tag, "tr");
        assert_eq!(got[0].version, 3);
        assert!(shipped("format = 2\n").is_err());
        assert_eq!(shipped("format = 1\n").unwrap(), []);
        assert!(shipped(&index.replace("translations/tr/3.po", "../tr/3.po")).is_err());
        let twice = index.replace("tag = \"de\"", "tag = \"TR\"").replace(
            "path = \"translations/de/1.po\"",
            "shipped = true\npath = \"translations/de/1.po\"",
        );
        assert!(shipped(&twice).is_err());
    }
}
