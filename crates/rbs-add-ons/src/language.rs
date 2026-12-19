//! The `language` kind: one `.po` file per language, listed in the repository's
//! `translations/index.toml` (ADR-0273 decision 10, [add-ons spec] "Language packs").
//!
//! A language pack is a data kind: one text file, no code, no unpack. Its list is
//! fetched only on a user action ([`fetch_index`]), and an installed pack is found from
//! the disk alone ([`AddOns::installed_language`]), so it needs no catalog entry once
//! installed.
//!
//! ```text
//! <root>/org.rbs.language.<tag>/<version>/<tag>.po
//! <root>/org.rbs.language.<tag>/<version>/.complete   version, sha256, file, name
//! ```
//!
//! [add-ons spec]: https://github.com/salihcantekin/rbs/blob/main/docs/specs/add-ons.md

use std::io::{Read, Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::sync::atomic::Ordering;

use serde::{Deserialize, Serialize};

use crate::catalog::{CatalogError, https_host};
use crate::fetch::Fetch;
use crate::id::AddOnId;
use crate::names::RelPath;
use crate::status::{InstallError, Status};
use crate::store::{
    AddOns, DOWNLOAD, InstallControl, LOCK, MARKER, OUT, STAGING, download, fs_err, hex, open,
    sha256,
};
use crate::version::Version;

/// The id prefix of every language pack (`org.rbs.language.tr`).
pub const LANGUAGE_PREFIX: &str = "org.rbs.language.";

/// The only `format` of `translations/index.toml` this build reads. A breaking change
/// moves to a new path (`translations/v2/index.toml`).
pub const INDEX_FORMAT: u32 = 1;

/// Largest language file accepted (ADR-0273 decision 10, the same cap as the reader's).
pub const MAX_PACK_BYTES: u64 = 4 * 1024 * 1024;

/// Largest `index.toml` read.
pub const MAX_INDEX_BYTES: u64 = 256 * 1024;

/// The header a packaged or installed file carries its version in.
pub const PACK_VERSION_HEADER: &str = "X-RBS-Pack-Version";

/// Longest language tag accepted (BCP 47 allows 35 for the parts RBS uses).
const MAX_TAG: usize = 35;

/// One language of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanguagePack {
    /// The BCP 47 tag as the list writes it (`tr`, `pt-BR`).
    pub tag: String,
    /// `org.rbs.language.<tag in lower case>`.
    pub id: AddOnId,
    /// The language's own name (`Türkçe`).
    pub name: String,
    /// The file's version, a whole number raised on each change.
    pub version: Version,
    /// The package carries this language.
    pub shipped: bool,
    /// The file's path in the repository (`translations/tr/7.po`), never rewritten.
    pub path: RelPath,
    /// Exact file size in bytes.
    pub size: u64,
    /// SHA-256 of the file.
    pub sha256: [u8; 32],
}

impl LanguagePack {
    /// The file's URL under `base` (the repository's raw `main`, no trailing `/`).
    pub fn url(&self, base: &str) -> String {
        format!("{base}/{}", self.path)
    }
}

/// `translations/index.toml`, read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LanguageIndex {
    /// The languages that parsed, in the list's order.
    pub languages: Vec<LanguagePack>,
    /// One line per entry that did not parse (logged by the caller, never fatal).
    pub skipped: Vec<String>,
}

impl LanguageIndex {
    /// The language whose id is `id`.
    pub fn get(&self, id: &AddOnId) -> Option<&LanguagePack> {
        self.languages.iter().find(|l| l.id == *id)
    }
}

#[derive(Deserialize)]
struct RawIndex {
    format: u32,
    #[serde(default)]
    language: Vec<toml::Value>,
}

// Unknown fields are ignored (decision 10): no `deny_unknown_fields`.
#[derive(Deserialize)]
struct RawPack {
    tag: String,
    name: String,
    version: u32,
    #[serde(default)]
    shipped: bool,
    path: String,
    size: u64,
    sha256: String,
}

/// Reads `translations/index.toml`.
///
/// # Errors
/// [`CatalogError::Toml`] when the text is not TOML with a whole-number `format`, and
/// [`CatalogError::Invalid`] for a `format` other than [`INDEX_FORMAT`]. An entry that
/// breaks a rule is skipped and named in [`LanguageIndex::skipped`]; so is a second
/// entry for a tag already listed.
pub fn parse_index(text: &str) -> Result<LanguageIndex, CatalogError> {
    let raw: RawIndex = toml::from_str(text).map_err(|e| CatalogError::Toml(e.to_string()))?;
    if raw.format != INDEX_FORMAT {
        return Err(CatalogError::Invalid(format!(
            "language list format {} is not {INDEX_FORMAT}",
            raw.format
        )));
    }
    let mut out = LanguageIndex::default();
    for (i, value) in raw.language.into_iter().enumerate() {
        match parse_pack(value) {
            Ok(pack) if out.get(&pack.id).is_some() => out
                .skipped
                .push(format!("language {i}: `{}` is listed twice", pack.tag)),
            Ok(pack) => out.languages.push(pack),
            Err(e) => out.skipped.push(format!("language {i}: {e}")),
        }
    }
    Ok(out)
}

fn parse_pack(value: toml::Value) -> Result<LanguagePack, String> {
    let raw: RawPack = value
        .try_into()
        .map_err(|e: toml::de::Error| e.to_string())?;
    let id = language_id(&raw.tag).map_err(|e| e.to_string())?;
    if raw.name.trim().is_empty() || raw.name.chars().any(char::is_control) {
        return Err(format!("`{}`: name must be plain text", raw.tag));
    }
    if raw.version == 0 {
        return Err(format!("`{}`: version must be above zero", raw.tag));
    }
    let version = Version::parse(&raw.version.to_string())
        .ok_or_else(|| format!("`{}`: version does not parse", raw.tag))?;
    let path = RelPath::parse(&raw.path)?;
    let parts = path.components();
    if parts.first().map(String::as_str) != Some("translations")
        || !parts.last().is_some_and(|f| f.ends_with(".po"))
    {
        return Err(format!(
            "`{}`: path must be a `.po` file under translations/",
            raw.tag
        ));
    }
    if raw.size == 0 || raw.size > MAX_PACK_BYTES {
        return Err(format!(
            "`{}`: size must be 1 to {MAX_PACK_BYTES} bytes",
            raw.tag
        ));
    }
    Ok(LanguagePack {
        sha256: crate::catalog::parse_sha256(&raw.sha256)?,
        tag: raw.tag,
        id,
        name: raw.name,
        version,
        shipped: raw.shipped,
        path,
        size: raw.size,
    })
}

/// Checks a BCP 47 tag as RBS uses it (`tr`, `pt-BR`, `zh-Hant`): ASCII letters and
/// digits in `-`-separated parts, the first two or three letters, at most 35 bytes.
pub fn check_tag(tag: &str) -> bool {
    let mut parts = tag.split('-');
    let first_ok = parts
        .next()
        .is_some_and(|p| (2..=3).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_alphabetic()));
    first_ok
        && tag.len() <= MAX_TAG
        && parts.all(|p| (1..=8).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_alphanumeric()))
}

/// The add-on id of the language `tag`: `org.rbs.language.<tag in lower case>`.
///
/// # Errors
/// [`CatalogError::Invalid`] when `tag` is not a tag [`check_tag`] accepts.
pub fn language_id(tag: &str) -> Result<AddOnId, CatalogError> {
    if !check_tag(tag) {
        return Err(CatalogError::Invalid(format!(
            "`{tag}` is not a language tag"
        )));
    }
    AddOnId::new(&format!("{LANGUAGE_PREFIX}{}", tag.to_ascii_lowercase()))
}

/// Fetches and reads the list at `url` (only on a user action: `addon.check`).
/// Redirects stay within `hosts`; more than [`MAX_INDEX_BYTES`] is `TooLarge`.
///
/// # Errors
/// The transfer's [`InstallError`]; a list that does not parse is
/// [`InstallError::Network`] with the reason, as a broken transfer would be.
pub fn fetch_index(
    fetch: &dyn Fetch,
    url: &str,
    hosts: &[String],
) -> Result<LanguageIndex, InstallError> {
    let host = https_host(url).map_err(|_| InstallError::NotHttps)?;
    if !hosts.contains(&host) {
        return Err(InstallError::HostNotAllowed(host));
    }
    let body = open(fetch, url, hosts)?;
    let mut bytes = Vec::new();
    body.take(MAX_INDEX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| InstallError::Network(e.to_string()))?;
    if bytes.len() as u64 > MAX_INDEX_BYTES {
        return Err(InstallError::TooLarge);
    }
    let text = String::from_utf8(bytes)
        .map_err(|_| InstallError::Network("the language list is not UTF-8".into()))?;
    parse_index(&text).map_err(|e| InstallError::Network(e.to_string()))
}

/// An installed language pack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledLanguage {
    /// Its id.
    pub id: AddOnId,
    /// The version.
    pub version: Version,
    /// The `.po` file.
    pub file: PathBuf,
    /// The language's own name, as the list gave it at install.
    pub name: String,
}

/// A language pack's marker.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FileMarker {
    version: String,
    sha256: String,
    file: String,
    name: String,
}

impl AddOns {
    /// The highest installed version of the language pack `id` whose marker names
    /// that version and a file that is there (one listing and one marker read per
    /// version; add-ons spec "Language packs").
    pub fn installed_language(&self, id: &AddOnId) -> Option<InstalledLanguage> {
        let dir = self.id_dir(id);
        let mut versions: Vec<Version> = self
            .fs
            .list_dir(&dir)
            .unwrap_or_default()
            .iter()
            .filter_map(|n| Version::parse(n))
            .collect();
        versions.sort();
        versions.into_iter().rev().find_map(|v| {
            let path = dir.join(v.as_str());
            let marker: FileMarker = toml::from_str(&self.read_marker_text(&path)?).ok()?;
            if marker.version != v.as_str() {
                return None;
            }
            let file = RelPath::single(&marker.file).ok()?.under(&path);
            self.fs.exists(&file).then(|| InstalledLanguage {
                id: id.clone(),
                version: v,
                file,
                name: marker.name,
            })
        })
    }

    /// Every installed language pack, by id.
    pub fn installed_languages(&self) -> Vec<InstalledLanguage> {
        self.ids_on_disk(LANGUAGE_PREFIX)
            .iter()
            .filter_map(|id| self.installed_language(id))
            .collect()
    }

    /// Downloads, checks and installs `pack` (a single file, no unpack).
    ///
    /// `check` reads the downloaded bytes and refuses a file that does not parse as a
    /// `.po` for the language (the caller's `.po` reader; this crate knows no format).
    /// Runs on a thread the caller made. Never removes or replaces a version with a
    /// marker.
    ///
    /// # Errors
    /// [`InstallError`] as for [`AddOns::install`]; a file `check` refuses is
    /// [`InstallError::UnsafeArchive`] with its reason.
    pub fn install_language(
        &self,
        pack: &LanguagePack,
        url: &str,
        hosts: &[String],
        fetch: &dyn Fetch,
        check: &dyn Fn(&[u8]) -> Result<(), String>,
        control: InstallControl<'_>,
    ) -> Result<InstalledLanguage, InstallError> {
        let dir = self.id_dir(&pack.id);
        let root_rel = RelPath::single(pack.id.as_str()).map_err(InstallError::Io)?;
        self.fs
            .create_dir_beneath(&self.root, &root_rel)
            .map_err(fs_err)?;
        let _lock = self.fs.lock(&dir.join(LOCK)).map_err(fs_err)?;
        if let Some(done) = self
            .installed_language(&pack.id)
            .filter(|i| i.version == pack.version)
        {
            return Ok(done);
        }
        let staging = dir.join(STAGING);
        let result = self.install_language_locked(pack, url, hosts, fetch, check, control);
        let _ = self.fs.remove_all(&staging);
        result
    }

    fn install_language_locked(
        &self,
        pack: &LanguagePack,
        url: &str,
        hosts: &[String],
        fetch: &dyn Fetch,
        check: &dyn Fn(&[u8]) -> Result<(), String>,
        control: InstallControl<'_>,
    ) -> Result<InstalledLanguage, InstallError> {
        let InstallControl {
            cancel,
            clock,
            progress,
        } = control;
        let dir = self.id_dir(&pack.id);
        let staging = dir.join(STAGING);
        self.fs.remove_all(&staging).map_err(fs_err)?;
        let staging_rel = RelPath::single(STAGING).map_err(InstallError::Io)?;
        self.fs
            .create_dir_beneath(&dir, &staging_rel)
            .map_err(fs_err)?;
        if self.fs.free_space(&dir).map_err(fs_err)? < pack.size.saturating_mul(2) {
            return Err(InstallError::NoSpace);
        }
        let download_rel = RelPath::single(DOWNLOAD).map_err(InstallError::Io)?;
        let mut file = self
            .fs
            .create_file_beneath(&staging, &download_rel, 0o600)
            .map_err(fs_err)?;
        let mut body = open(fetch, url, hosts)?;
        download(&mut *body, &mut file, pack.size, cancel, clock, progress)?;
        self.fs.sync_file(&file).map_err(fs_err)?;
        progress(Status::Verifying);
        file.seek(SeekFrom::Start(0))
            .map_err(|e| InstallError::Io(e.to_string()))?;
        if sha256(&mut file, cancel)? != pack.sha256 {
            return Err(InstallError::HashMismatch);
        }
        progress(Status::Installing);
        file.seek(SeekFrom::Start(0))
            .map_err(|e| InstallError::Io(e.to_string()))?;
        let mut bytes = Vec::new();
        Read::by_ref(&mut file)
            .take(MAX_PACK_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| InstallError::Io(e.to_string()))?;
        drop(file);
        check(&bytes).map_err(InstallError::UnsafeArchive)?;
        // The file and its marker go into `out/`, which is renamed into place.
        let out_rel = RelPath::single(OUT).map_err(InstallError::Io)?;
        self.fs
            .create_dir_beneath(&staging, &out_rel)
            .map_err(fs_err)?;
        let out = staging.join(OUT);
        let name = format!("{}.po", pack.tag);
        let name_rel = RelPath::single(&name).map_err(InstallError::Io)?;
        self.write_synced(&out, &name_rel, &bytes)?;
        let marker = FileMarker {
            version: pack.version.as_str().to_owned(),
            sha256: hex(&pack.sha256),
            file: name,
            name: pack.name.clone(),
        };
        let text = toml::to_string(&marker).map_err(|e| InstallError::Io(e.to_string()))?;
        let marker_rel = RelPath::single(MARKER).map_err(InstallError::Io)?;
        self.write_synced(&out, &marker_rel, text.as_bytes())?;
        self.fs.sync_dir(&out).map_err(fs_err)?;
        if cancel.load(Ordering::Relaxed) {
            return Err(InstallError::Cancelled);
        }
        let target = dir.join(pack.version.as_str());
        if self.fs.exists(&target) {
            // No marker for this version (checked under the lock): never used.
            self.fs.remove_all(&target).map_err(fs_err)?;
        }
        self.rename_with_retry(&out, &target)?;
        self.fs.sync_dir(&dir).map_err(fs_err)?;
        self.installed_language(&pack.id)
            .filter(|i| i.version == pack.version)
            .ok_or_else(|| InstallError::Io("the installed language cannot be read back".into()))
    }

    fn write_synced(
        &self,
        dir: &std::path::Path,
        rel: &RelPath,
        bytes: &[u8],
    ) -> Result<(), InstallError> {
        let mut f = self
            .fs
            .create_file_beneath(dir, rel, 0o644)
            .map_err(fs_err)?;
        f.write_all(bytes)
            .map_err(|e| InstallError::Io(e.to_string()))?;
        self.fs.sync_file(&f).map_err(fs_err)
    }

    /// Clean for a language pack: keeps the highest installed version and the one
    /// before it (and every directory whose name is not a version).
    ///
    /// # Errors
    /// [`InstallError::Busy`] while another process holds the lock, or a file error.
    pub fn clean_language(&self, id: &AddOnId) -> Result<(), InstallError> {
        let Some(highest) = self.installed_language(id) else {
            return Ok(());
        };
        self.clean_below(id, &highest.version, |p| {
            self.read_marker_text(p)
                .is_some_and(|t| toml::from_str::<FileMarker>(&t).is_ok())
        })
    }

    /// Ends a language pack's update: cleans as [`clean_language`] does, then deletes
    /// the note. A failed install changed nothing, so the clean is safe either way.
    /// True when there was a note.
    ///
    /// [`clean_language`]: AddOns::clean_language
    ///
    /// # Errors
    /// As [`clean_language`](AddOns::clean_language).
    pub fn finish_language_update(&self, id: &AddOnId) -> Result<bool, InstallError> {
        if !self.clean_pending_id(id) {
            return Ok(false);
        }
        self.clean_language(id)?;
        self.drop_clean_pending(id)?;
        Ok(true)
    }
}

/// The value of the header `key` in the header entry (`msgid ""`) of the `.po` text
/// `head`; reads only up to the next entry, so a caller may pass the first few KB.
pub fn po_header(head: &str, key: &str) -> Option<String> {
    let mut in_header = false;
    for line in head.lines().map(str::trim) {
        if line.starts_with("msgid ") || line.starts_with("msgctxt ") {
            if in_header || line != "msgid \"\"" {
                // The header is the first entry; anything else ends the search.
                return None;
            }
            in_header = true;
            continue;
        }
        if !in_header {
            continue;
        }
        let Some(inner) = line
            .trim_start_matches("msgstr ")
            .strip_prefix('"')
            .and_then(|l| l.strip_suffix('"'))
        else {
            continue;
        };
        let inner = inner.trim_end_matches("\\n");
        if let Some((k, v)) = inner.split_once(':')
            && k.trim().eq_ignore_ascii_case(key)
        {
            return Some(v.trim().to_owned());
        }
    }
    None
}

/// The `X-RBS-Pack-Version` of a shipped file, from its first bytes.
pub fn pack_version(head: &str) -> Option<Version> {
    let n: u32 = po_header(head, PACK_VERSION_HEADER)?.parse().ok()?;
    (n > 0).then(|| Version::parse(&n.to_string())).flatten()
}

#[cfg(test)]
mod tests {
    use super::{check_tag, language_id, pack_version, parse_index, po_header};

    const SHA: &str = "abababababababababababababababababababababababababababababababab";

    fn index(entries: &str) -> String {
        format!("format = 1\n{entries}")
    }

    fn entry(tag: &str, version: u32, path: &str) -> String {
        format!(
            "\n[[language]]\ntag = \"{tag}\"\nname = \"Name\"\nversion = {version}\nshipped = true\npath = \"{path}\"\nsize = 10\nsha256 = \"{SHA}\"\n"
        )
    }

    #[test]
    fn reads_the_list_and_skips_bad_entries() {
        let text = index(&format!(
            "{}{}{}{}{}",
            entry("tr", 7, "translations/tr/7.po"),
            entry("pt-BR", 1, "translations/pt-BR/1.po"),
            entry("tr", 8, "translations/tr/8.po"),
            entry("x", 1, "translations/x/1.po"),
            entry("de", 1, "../de/1.po"),
        ));
        let list = parse_index(&text).unwrap_or_else(|e| panic!("{e}"));
        let ids: Vec<&str> = list.languages.iter().map(|l| l.id.as_str()).collect();
        assert_eq!(ids, ["org.rbs.language.tr", "org.rbs.language.pt-br"]);
        assert_eq!(list.languages[0].version.as_str(), "7");
        assert_eq!(list.skipped.len(), 3, "{:?}", list.skipped);
        assert_eq!(
            list.languages[1].url("https://raw.githubusercontent.com/o/r/main"),
            "https://raw.githubusercontent.com/o/r/main/translations/pt-BR/1.po"
        );
    }

    #[test]
    fn ignores_unknown_fields_and_refuses_other_formats() {
        let text = index(&entry("tr", 1, "translations/tr/1.po"))
            .replace("shipped = true", "shipped = true\ntranslators = [\"a\"]");
        assert_eq!(parse_index(&text).map(|l| l.languages.len()), Ok(1));
        assert!(parse_index("format = 2\n").is_err());
        assert!(parse_index("languages = []\n").is_err());
        for (from, to) in [
            ("size = 10", "size = 0"),
            ("size = 10", "size = 4194305"),
            ("version = 1", "version = 0"),
            ("name = \"Name\"", "name = \"\""),
            (".po\"", ".txt\""),
            (SHA, "ab"),
        ] {
            let bad = index(&entry("tr", 1, "translations/tr/1.po")).replace(from, to);
            let list = parse_index(&bad).unwrap_or_else(|e| panic!("{e}"));
            assert!(list.languages.is_empty(), "{to}");
        }
    }

    #[test]
    fn tags_make_valid_ids() {
        for tag in ["tr", "pt-BR", "zh-Hant", "es-419"] {
            assert!(check_tag(tag), "{tag}");
            assert!(language_id(tag).is_ok(), "{tag}");
        }
        assert_eq!(
            language_id("pt-BR").map(|i| i.as_str().to_owned()),
            Ok("org.rbs.language.pt-br".to_owned())
        );
        for tag in ["", "t", "tr_TR", "1r", "tr-", "tr/..", "turkish"] {
            assert!(!check_tag(tag), "{tag}");
        }
    }

    #[test]
    fn reads_the_pack_version_from_the_header_only() {
        let po = "# comment\nmsgid \"\"\nmsgstr \"\"\n\"Content-Type: text/plain; charset=UTF-8\\n\"\n\"X-RBS-Pack-Version: 7\\n\"\n\nmsgid \"Open\"\nmsgstr \"X-RBS-Pack-Version: 9\"\n";
        assert_eq!(
            pack_version(po).map(|v| v.as_str().to_owned()),
            Some("7".into())
        );
        assert_eq!(
            po_header(po, "content-type").as_deref(),
            Some("text/plain; charset=UTF-8")
        );
        let no_header = "msgid \"Open\"\nmsgstr \"X-RBS-Pack-Version: 9\"\n";
        assert_eq!(pack_version(no_header), None);
        assert_eq!(pack_version(&po.replace(": 7", ": 0")), None);
    }
}
