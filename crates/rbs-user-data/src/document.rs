//! Versioned documents: one TOML file each, with `format` and `kind` at the top.
//!
//! Reading checks the kind, refuses a newer format and upgrades an older one in memory,
//! one step at a time. Writing replaces the file in one step (a temporary file renamed
//! over it), never overwrites a file of a newer format, and keeps a copy of a file of an
//! older format the first time it is rewritten.

use std::fmt;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use rbs_core::log::Area;
use serde::Serialize;
use serde::de::DeserializeOwned;

/// Key of the format version in every document.
pub const FORMAT_KEY: &str = "format";
/// Key of the document kind in every document.
pub const KIND_KEY: &str = "kind";
/// Key of the display name in library entries.
pub const NAME_KEY: &str = "name";

/// A kind of document: how its body maps to and from TOML, and how older formats are
/// upgraded.
pub trait Document: Sized {
    /// The `kind` written into every file, for example `"scene-collection"`. Reading a
    /// file of another kind fails.
    const KIND: &'static str;
    /// The format version this build writes. Files with a higher version are refused;
    /// files with a lower one are upgraded with [`Document::upgrade`].
    const FORMAT: u32;
    /// Largest file of this kind read or written, in bytes; at most [`MAX_FILE`]. Kinds
    /// that are small by nature and often shared (themes) set a lower limit.
    const MAX_SIZE: u64 = MAX_FILE;

    /// Validates invariants that must be checked before upgrades.
    fn check_before_upgrade(_body: &toml::Table) -> Result<(), BodyError> {
        Ok(())
    }

    /// Upgrades `body` (the file without `format`, `kind` and `name`) from format `from`
    /// to `from + 1`. The default refuses: a kind starts at format 1 with nothing to
    /// upgrade.
    fn upgrade(from: u32, body: &mut toml::Table) -> Result<(), BodyError> {
        let _ = body;
        Err(BodyError::NoUpgrade(from))
    }

    /// The document from its body in the current format.
    fn from_body(body: toml::Table) -> Result<Self, BodyError>;

    /// The body in the current format. Must not use the keys `format`, `kind` or `name`.
    fn to_body(&self) -> Result<toml::Table, BodyError>;

    /// The `format` [`render`] writes for this value. At least 1 and at most
    /// [`Document::FORMAT`]. The default is [`Document::FORMAT`]. A scene collection
    /// writes an earlier format when it does not use a later key, so a file that
    /// never records a source separately stays readable by the previous build.
    fn write_format(&self) -> u32 {
        Self::FORMAT
    }
}

/// A body from a serde type (helper for [`Document::to_body`]).
pub fn body_of<T: Serialize>(value: &T) -> Result<toml::Table, BodyError> {
    match toml::Value::try_from(value).map_err(|e| BodyError::Encode(e.to_string()))? {
        toml::Value::Table(t) => Ok(t),
        _ => Err(BodyError::NotATable),
    }
}

/// A serde type from a body (helper for [`Document::from_body`]).
pub fn from_body<T: DeserializeOwned>(body: toml::Table) -> Result<T, BodyError> {
    toml::Value::Table(body)
        .try_into()
        .map_err(|e: toml::de::Error| BodyError::Shape(e.message().to_owned()))
}

/// Why a document's contents are not valid: its body could not be read, upgraded or
/// written, or the file around it breaks a limit. Carried by [`DataError::Invalid`].
/// The text of each kind is the one shown to the user.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BodyError {
    /// A key is unknown or missing, or a value has the wrong type (the TOML reader's
    /// reason).
    Shape(String),
    /// A value breaks a rule of this kind of document (the reason in words, naming the
    /// value).
    Value(String),
    /// A body could not be turned into TOML (the TOML writer's reason).
    Encode(String),
    /// A body is not a TOML table.
    NotATable,
    /// The `name` is not text.
    NameNotText,
    /// No upgrade step from this format exists.
    NoUpgrade(u32),
    /// A file of an older format uses keys that only a later format has. Such a file
    /// was not written by RBS and is refused rather than upgraded.
    LaterKey {
        /// The file's format.
        found: u32,
        /// The keys, as shown to the user, for example ``source `monitor` ``.
        keys: &'static str,
        /// The format that added them.
        since: u32,
    },
    /// The body uses `format`, `kind` or `name`.
    ReservedKey(String),
    /// [`Document::write_format`] is outside `1..=FORMAT`.
    WriteFormat {
        /// The format asked for.
        format: u32,
        /// The newest format of the kind.
        newest: u32,
    },
    /// The file is larger than the kind allows.
    TooLarge {
        /// Its size in bytes, if known (`None` when it grew while being read).
        size: Option<u64>,
        /// The limit in bytes.
        max: u64,
    },
    /// The document would be written larger than the kind allows.
    WouldBeTooLarge {
        /// Its size in bytes.
        size: u64,
        /// The limit in bytes.
        max: u64,
    },
    /// The scene model refused the collection.
    Scene(rbs_scene::SceneError),
    /// A theme body is not valid.
    Theme(rbs_ui::tokens::ThemeBodyError),
    /// A shortcuts document is not valid.
    Shortcuts(rbs_ui::shortcut::ShortcutsDocError),
}

impl fmt::Display for BodyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BodyError::Shape(why) | BodyError::Value(why) | BodyError::Encode(why) => why.fmt(f),
            BodyError::NotATable => f.write_str("a document body must be a table"),
            BodyError::NameNotText => f.write_str("name must be text"),
            BodyError::NoUpgrade(from) => write!(f, "format {from} cannot be read"),
            BodyError::LaterKey { found, keys, since } => {
                write!(f, "format {found} has no {keys} (format {since})")
            }
            BodyError::ReservedKey(k) => write!(f, "the key {k:?} is reserved"),
            BodyError::WriteFormat { format, newest } => {
                write!(f, "write format {format} is outside 1..={newest}")
            }
            BodyError::TooLarge {
                size: Some(size),
                max,
            } => write!(f, "the file is {size} bytes; at most {max} are read"),
            BodyError::TooLarge { size: None, max } => {
                write!(f, "the file is larger than {max} bytes")
            }
            BodyError::WouldBeTooLarge { size, max } => write!(
                f,
                "the document would be {size} bytes; at most {max} are allowed"
            ),
            BodyError::Scene(e) => e.fmt(f),
            BodyError::Theme(e) => e.fmt(f),
            BodyError::Shortcuts(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for BodyError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            BodyError::Scene(e) => Some(e),
            BodyError::Theme(e) => Some(e),
            BodyError::Shortcuts(e) => Some(e),
            _ => None,
        }
    }
}

impl From<rbs_scene::SceneError> for BodyError {
    fn from(e: rbs_scene::SceneError) -> Self {
        BodyError::Scene(e)
    }
}

impl From<BodyError> for DataError {
    fn from(e: BodyError) -> Self {
        DataError::Invalid(e)
    }
}

/// Why user data could not be read or written.
#[non_exhaustive]
#[derive(Debug)]
pub enum DataError {
    /// Reading or writing failed.
    Io(io::Error),
    /// The file is not valid TOML.
    Syntax(String),
    /// The file has no `format` number, or no `kind`.
    NoVersion,
    /// The file holds another kind of document.
    WrongKind {
        /// Its kind.
        found: String,
        /// The kind asked for.
        expected: &'static str,
    },
    /// The file was written by a newer RBS. It is never overwritten.
    Newer {
        /// Its format.
        found: u32,
        /// The newest format this build reads.
        supported: u32,
    },
    /// The document's contents are not valid.
    Invalid(BodyError),
    /// A name is empty, too long or has control characters.
    BadName(String),
    /// Another entry already has this name (compared ignoring case).
    NameTaken(String),
    /// No entry with this id.
    NotFound(String),
}

impl fmt::Display for DataError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DataError::Io(e) => e.fmt(f),
            DataError::Syntax(e) => write!(f, "not a valid settings file: {e}"),
            DataError::NoVersion => f.write_str("not an RBS file: no format version or kind"),
            DataError::WrongKind { found, expected } => {
                write!(f, "holds a {found}, not a {expected}")
            }
            DataError::Newer { found, supported } => write!(
                f,
                "made by a newer RBS (format {found}; this version reads up to {supported})"
            ),
            DataError::Invalid(e) => e.fmt(f),
            DataError::BadName(why) => why.fmt(f),
            DataError::NameTaken(n) => write!(f, "the name {n:?} is already used"),
            DataError::NotFound(id) => write!(f, "{id:?} does not exist"),
        }
    }
}

impl std::error::Error for DataError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            DataError::Io(e) => Some(e),
            DataError::Invalid(e) => Some(e),
            _ => None,
        }
    }
}

impl From<io::Error> for DataError {
    fn from(e: io::Error) -> Self {
        DataError::Io(e)
    }
}

/// A document as read: its display name (library entries have one) and contents.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct Read<T> {
    /// The `name` in the file, if any.
    pub name: Option<String>,
    /// The format the file had before upgrading (equal to `T::FORMAT` if none was
    /// needed).
    pub format: u32,
    /// The contents, in the current format.
    pub document: T,
}

/// Parses a document from text: checks `kind`, refuses a newer `format`, upgrades an
/// older one.
pub fn parse<T: Document>(text: &str) -> Result<Read<T>, DataError> {
    // A newer RBS may use syntax this build cannot parse; say "newer", not "broken".
    if let Some(found) = scan_format(text)
        && found > T::FORMAT
    {
        return Err(DataError::Newer {
            found,
            supported: T::FORMAT,
        });
    }
    let mut table: toml::Table =
        toml::from_str(text).map_err(|e: toml::de::Error| DataError::Syntax(e.to_string()))?;
    let format = match table.remove(FORMAT_KEY) {
        Some(toml::Value::Integer(v)) => u32::try_from(v).map_err(|_| DataError::NoVersion)?,
        _ => return Err(DataError::NoVersion),
    };
    match table.remove(KIND_KEY) {
        Some(toml::Value::String(k)) if k == T::KIND => {}
        Some(toml::Value::String(k)) => {
            return Err(DataError::WrongKind {
                found: k,
                expected: T::KIND,
            });
        }
        _ => return Err(DataError::NoVersion),
    }
    if format > T::FORMAT {
        return Err(DataError::Newer {
            found: format,
            supported: T::FORMAT,
        });
    }
    if format == 0 {
        return Err(DataError::NoVersion);
    }
    let name = match table.remove(NAME_KEY) {
        None => None,
        Some(toml::Value::String(n)) => Some(n),
        Some(_) => return Err(BodyError::NameNotText.into()),
    };
    T::check_before_upgrade(&table)?;
    for from in format..T::FORMAT {
        T::upgrade(from, &mut table)?;
    }
    let document = T::from_body(table)?;
    Ok(Read {
        name,
        format,
        document,
    })
}

/// The text of a document in the current format, with `name` if given.
pub fn render<T: Document>(document: &T, name: Option<&str>) -> Result<String, DataError> {
    let body = document.to_body()?;
    let format = document.write_format();
    if format == 0 || format > T::FORMAT {
        return Err(BodyError::WriteFormat {
            format,
            newest: T::FORMAT,
        }
        .into());
    }
    let mut table = toml::Table::new();
    table.insert(
        FORMAT_KEY.to_owned(),
        toml::Value::Integer(i64::from(format)),
    );
    table.insert(KIND_KEY.to_owned(), toml::Value::String(T::KIND.to_owned()));
    if let Some(n) = name {
        table.insert(NAME_KEY.to_owned(), toml::Value::String(n.to_owned()));
    }
    for (k, v) in body {
        if table.contains_key(&k) {
            return Err(BodyError::ReservedKey(k).into());
        }
        table.insert(k, v);
    }
    let text = toml::to_string(&table).map_err(|e| BodyError::Encode(e.to_string()))?;
    // Never write what could not be read back.
    let max = T::MAX_SIZE.min(MAX_FILE);
    if text.len() as u64 > max {
        return Err(BodyError::WouldBeTooLarge {
            size: text.len() as u64,
            max,
        }
        .into());
    }
    Ok(text)
}

/// Largest document file read, in bytes. Shared files are untrusted input; a scene
/// collection with thousands of objects is well below this.
pub const MAX_FILE: u64 = 16 * 1024 * 1024;

/// The text of a file; `Ok(None)` if there is none. Files larger than `max` (at most
/// [`MAX_FILE`]) are refused.
fn read_text(path: &Path, max: u64) -> Result<Option<String>, DataError> {
    let max = max.min(MAX_FILE);
    let f = match fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let len = f.metadata()?.len();
    if len > max {
        return Err(BodyError::TooLarge {
            size: Some(len),
            max,
        }
        .into());
    }
    let mut text = String::new();
    io::Read::read_to_string(&mut io::Read::take(f, max + 1), &mut text)?;
    if text.len() as u64 > max {
        return Err(BodyError::TooLarge { size: None, max }.into());
    }
    Ok(Some(text))
}

/// The text of a file of any size (the file about to be replaced); `Ok(None)` if
/// there is none. Not valid UTF-8 counts as unreadable, so it is moved aside.
/// A file larger than [`MAX_FILE`] (say, a video exported over by mistake) is not read
/// whole: only its first bytes, enough for [`scan_format`].
fn read_text_unbounded(path: &Path) -> Result<Option<String>, DataError> {
    let f = match fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let limit = if f.metadata()?.len() > MAX_FILE {
        HEAD_BYTES
    } else {
        MAX_FILE
    };
    let mut bytes = Vec::new();
    io::Read::read_to_end(&mut io::Read::take(f, limit), &mut bytes)?;
    Ok(Some(String::from_utf8_lossy(&bytes).into_owned()))
}

/// How much of an oversized file is read to look for its format line.
const HEAD_BYTES: u64 = 4096;

/// Reads a document file; `Ok(None)` if there is none.
pub fn read<T: Document>(path: &Path) -> Result<Option<Read<T>>, DataError> {
    let read = match read_text(path, T::MAX_SIZE)? {
        Some(text) => parse(&text).map(Some),
        None => Ok(None),
    };
    // The file by name only (ADR-0158 spec, "What is logged": file details at Debug).
    let file = file_name(path);
    match &read {
        Ok(Some(_)) => rbs_core::debug!(Area::UserData, "read {file}"),
        Ok(None) => rbs_core::debug!(Area::UserData, "no {file} yet"),
        Err(e) => rbs_core::debug!(Area::UserData, "{file} not read: {e}"),
    }
    read
}

/// A path's last part, for a log line.
fn file_name(path: &Path) -> std::borrow::Cow<'_, str> {
    path.file_name().unwrap_or_default().to_string_lossy()
}

/// A document's envelope: what [`peek`] reads without the body.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Envelope {
    /// Its format.
    pub format: u32,
    /// Its kind.
    pub kind: String,
    /// Its name, if any.
    pub name: Option<String>,
}

/// The `format` of a document text, found without parsing the rest: the first
/// top-level `format = <integer>` line ([`render`] always writes it first). Lets a
/// file that a newer RBS wrote in syntax this build cannot parse still be recognised
/// as newer.
pub fn scan_format(text: &str) -> Option<u32> {
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            return None;
        }
        if let Some(rest) = line.strip_prefix(FORMAT_KEY)
            && let Some(value) = rest.trim_start().strip_prefix('=')
        {
            let digits: String = value
                .trim_start()
                .chars()
                .take_while(char::is_ascii_digit)
                .collect();
            return digits.parse().ok();
        }
    }
    None
}

/// Reads only the envelope of a document file (`format`, `kind`, `name`), checking
/// the kind and refusing newer formats, without building the body. `Ok(None)` if
/// there is no file. A file whose body is broken can pass; [`read`] reports it.
pub fn peek<T: Document>(path: &Path) -> Result<Option<Envelope>, DataError> {
    let Some(text) = read_text(path, T::MAX_SIZE)? else {
        return Ok(None);
    };
    if let Some(found) = scan_format(&text)
        && found > T::FORMAT
    {
        return Err(DataError::Newer {
            found,
            supported: T::FORMAT,
        });
    }
    // Files RBS writes have the envelope before the first table: parse only that part
    // (listing a library of large collections stays fast). Hand-written files may
    // order keys differently; then the whole file is parsed.
    let head: String = text
        .lines()
        .take_while(|l| !l.trim_start().starts_with('['))
        .flat_map(|l| [l, "\n"])
        .collect();
    let table = match toml::from_str::<toml::Table>(&head) {
        Ok(t)
            if [FORMAT_KEY, KIND_KEY, NAME_KEY]
                .iter()
                .all(|k| t.contains_key(*k)) =>
        {
            t
        }
        _ => {
            toml::from_str(&text).map_err(|e: toml::de::Error| DataError::Syntax(e.to_string()))?
        }
    };
    let format = match table.get(FORMAT_KEY) {
        Some(toml::Value::Integer(v)) => u32::try_from(*v).map_err(|_| DataError::NoVersion)?,
        _ => return Err(DataError::NoVersion),
    };
    let kind = match table.get(KIND_KEY) {
        Some(toml::Value::String(k)) => k.clone(),
        _ => return Err(DataError::NoVersion),
    };
    if kind != T::KIND {
        return Err(DataError::WrongKind {
            found: kind,
            expected: T::KIND,
        });
    }
    if format == 0 {
        return Err(DataError::NoVersion);
    }
    if format > T::FORMAT {
        return Err(DataError::Newer {
            found: format,
            supported: T::FORMAT,
        });
    }
    let name = match table.get(NAME_KEY) {
        None => None,
        Some(toml::Value::String(n)) => Some(n.clone()),
        Some(_) => return Err(BodyError::NameNotText.into()),
    };
    Ok(Some(Envelope { format, kind, name }))
}

/// The copy kept of a file of an older format before it is first rewritten:
/// `<file>.format<N>.bak`.
pub fn backup_path(path: &Path, format: u32) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".format{format}.bak"));
    path.with_file_name(name)
}

/// Where a file that could not be read is moved before it is replaced:
/// `<file>.unreadable.bak`, or `<file>.unreadable-N.bak` if that is taken.
pub fn unreadable_path(path: &Path) -> PathBuf {
    aside_path(path, "unreadable")
}

/// A free backup name for `path`: `<file>.<why>.bak`, or `<file>.<why>-N.bak` if that
/// is taken.
pub fn aside_path(path: &Path, why: &str) -> PathBuf {
    let base = path.file_name().unwrap_or_default().to_os_string();
    let mut n = 1u32;
    loop {
        let mut name = base.clone();
        if n == 1 {
            name.push(format!(".{why}.bak"));
        } else {
            name.push(format!(".{why}-{n}.bak"));
        }
        let candidate = path.with_file_name(name);
        if !candidate.exists() || n == u32::MAX {
            return candidate;
        }
        n += 1;
    }
}

/// Writes a document file in one step, without ever losing the file it replaces:
///
/// - a file of a newer format is refused ([`DataError::Newer`]) and left untouched,
///   even when this build cannot parse it ([`scan_format`]);
/// - a file of an older format is copied to [`backup_path`] once;
/// - a file that does not load as a document of this kind (broken by hand, also only
///   in its body, or another kind) is moved to [`unreadable_path`] first;
/// - a file that already holds exactly the rendered bytes is left as it is.
pub fn write<T: Document>(path: &Path, document: &T, name: Option<&str>) -> Result<(), DataError> {
    write_known(path, document, name, &mut Written::default())
}

/// [`write()`] for the one writer that keeps a [`Written`]: a file that still holds the
/// bytes this writer last wrote there is not parsed again (audit F-09). Rendering is
/// deterministic and only a valid document of this build is rendered, so such a file
/// loads; a file changed since, by hand or by another program, is checked as
/// [`write()`] checks it.
pub fn write_known<T: Document>(
    path: &Path,
    document: &T,
    name: Option<&str>,
    written: &mut Written,
) -> Result<(), DataError> {
    let text = render(document, name)?;
    if let Some(old) = read_text_unbounded(path)? {
        if old == text {
            written.note(path, &text);
            return Ok(());
        }
        if !written.holds(path, &old) {
            check_previous::<T>(path, &old, document.write_format())?;
        }
    }
    // A failed write may leave either file: check it again next time.
    written.forget(path);
    write_atomic(path, text.as_bytes())?;
    written.note(path, &text);
    rbs_core::debug!(Area::UserData, "wrote {}", file_name(path));
    Ok(())
}

/// The [`write`] rules for the file about to be replaced, whose text is `old`.
fn check_previous<T: Document>(path: &Path, old: &str, writing: u32) -> Result<(), DataError> {
    // The whole document, not only its envelope: a hand edit that breaks the body
    // (a typo'd key, a broken invariant) must be kept too.
    match peek_text::<T>(old).and_then(|f| parse::<T>(old).map(|_| f)) {
        Ok(found) if found < writing => {
            let backup = backup_path(path, found);
            if !backup.exists() {
                write_atomic(&backup, old.as_bytes())?;
                rbs_core::info!(Area::UserData, "kept a copy of a format {found} file");
                rbs_core::debug!(Area::UserData, "copy at {}", backup.display());
            }
            Ok(())
        }
        Ok(_) => Ok(()),
        Err(e @ DataError::Newer { .. }) => {
            rbs_core::warn!(Area::UserData, "a newer file is kept read only: {e}");
            rbs_core::debug!(Area::UserData, "newer file {}", path.display());
            Err(e)
        }
        Err(
            e @ DataError::Invalid(BodyError::Scene(rbs_scene::SceneError::NestingUnsupported)),
        ) => Err(e),
        Err(e) => {
            rbs_core::warn!(Area::UserData, "an unreadable file was set aside: {e}");
            rbs_core::debug!(Area::UserData, "set aside {}", path.display());
            Ok(fs::rename(path, unreadable_path(path))?)
        }
    }
}

/// What one writer last wrote to each file ([`write_known`]): the length and a hash of
/// the bytes, never the text, so it stays small. A file whose bytes give the same
/// length and hash is taken as unchanged; a 64-bit hash makes a hand edit that keeps
/// both vanishingly unlikely.
#[derive(Debug, Default)]
pub struct Written {
    files: std::collections::HashMap<PathBuf, (usize, u64)>,
}

impl Written {
    fn print(text: &str) -> (usize, u64) {
        use std::hash::{Hash, Hasher};
        // Fixed keys: the same bytes give the same hash in every run.
        let mut h = std::hash::DefaultHasher::new();
        text.hash(&mut h);
        (text.len(), h.finish())
    }

    fn note(&mut self, path: &Path, text: &str) {
        self.files.insert(path.to_path_buf(), Self::print(text));
    }

    fn forget(&mut self, path: &Path) {
        self.files.remove(path);
    }

    /// Whether `path`, whose text is now `text`, still holds what was last written.
    fn holds(&self, path: &Path, text: &str) -> bool {
        self.files
            .get(path)
            .is_some_and(|&(len, _)| len == text.len())
            && self.files.get(path) == Some(&Self::print(text))
    }
}

/// The format of a document text of kind `T`, or why it is not one.
fn peek_text<T: Document>(text: &str) -> Result<u32, DataError> {
    if let Some(found) = scan_format(text)
        && found > T::FORMAT
    {
        return Err(DataError::Newer {
            found,
            supported: T::FORMAT,
        });
    }
    let table: toml::Table =
        toml::from_str(text).map_err(|e: toml::de::Error| DataError::Syntax(e.to_string()))?;
    let format = match table.get(FORMAT_KEY) {
        Some(toml::Value::Integer(v)) if *v >= 1 => {
            u32::try_from(*v).map_err(|_| DataError::NoVersion)?
        }
        _ => return Err(DataError::NoVersion),
    };
    match table.get(KIND_KEY) {
        Some(toml::Value::String(k)) if k == T::KIND => {}
        _ => return Err(DataError::NoVersion),
    }
    if format > T::FORMAT {
        return Err(DataError::Newer {
            found: format,
            supported: T::FORMAT,
        });
    }
    Ok(format)
}

/// Writes `bytes` to `path` through a temporary file of its own in the same directory
/// (unique per process and call, created new), flushed to disk and renamed over
/// `path`, so a crash leaves the old file or the new one, never half of one, and two
/// writers never share a temporary file. On Unix the directory is flushed too, so the
/// rename survives a power loss. On Windows a rename refused because another program
/// (an indexer, antivirus, an editor) briefly holds the file is tried again a few
/// times.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), DataError> {
    static WRITES: AtomicU64 = AtomicU64::new(0);
    let dir = path.parent().filter(|d| !d.as_os_str().is_empty());
    if let Some(dir) = dir {
        fs::create_dir_all(dir)?;
    }
    let n = WRITES.fetch_add(1, Ordering::Relaxed);
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{}-{n}.tmp", std::process::id()));
    let tmp = path.with_file_name(name);
    let result = (|| {
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        rename_replacing(&tmp, path)?;
        #[cfg(unix)]
        if let Some(dir) = dir {
            fs::File::open(dir)?.sync_all()?;
        }
        Ok::<(), io::Error>(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result.map_err(DataError::from)
}

fn rename_replacing(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        // ERROR_ACCESS_DENIED (5) and ERROR_SHARING_VIOLATION (32): another program
        // has the target open for a moment. Not a hot path; a short wait is fine.
        for _ in 0..10 {
            match fs::rename(from, to) {
                Err(e) if matches!(e.raw_os_error(), Some(5 | 32)) => {
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
                other => return other,
            }
        }
    }
    fs::rename(from, to)
}
