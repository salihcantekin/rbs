//! Which language the windows speak (ADR-0273 decisions 5 and 6): the languages this
//! run can offer, the user's choice as stored in `app.toml`, and the one it picks.
//!
//! English is compiled in and is never a file. A language is offered when its `.po`
//! file is in the package's `translations` folder (`<tag>.po`), or installed as an
//! add-on pack (decision 10, given to [`available`] by the add-ons code). "Use the
//! system language" takes the operating system's locale: the full tag first, then the
//! language alone, else English (owner, 2026-12-18: a system language RBS does not
//! offer shows English).
//!
//! Nothing here runs while the choice resolves to English on an English system, apart
//! from one folder listing: no file is read and no translator is installed (P13).

use std::path::{Path, PathBuf};

use rbs_ui::text::{PoError, Translation, po::language_rules};

/// Overrides the shipped folder (dev runs and tests), as `RBS_SAMPLES_DIR` does for
/// samples.
pub const DIR_ENV: &str = "RBS_TRANSLATIONS_DIR";

/// The stored value of the English choice. Absent means "use the system language".
pub const ENGLISH: &str = "en";

/// The folder the package ships, if this run has one: `RBS_TRANSLATIONS_DIR`, else
/// `translations` next to the program, else (macOS bundle) `../Resources/translations`
/// (decision 5).
pub fn dir() -> Option<PathBuf> {
    if let Some(from_env) = std::env::var_os(DIR_ENV) {
        let p = PathBuf::from(from_env);
        return p.is_dir().then_some(p);
    }
    let exe = std::env::current_exe().ok()?;
    let here = exe.parent()?;
    [
        here.join("translations"),
        here.join("../Resources/translations"),
    ]
    .into_iter()
    .find(|p| p.is_dir())
}

/// A language this run can show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Language {
    /// The tag as RBS knows it, lower case (`tr`, `pt-br`).
    pub tag: &'static str,
    /// Its own name (`Türkçe`), shown the same in every language.
    pub name: &'static str,
    /// The `.po` file.
    pub path: PathBuf,
}

/// An installed language pack (decision 10), as the add-ons code resolved it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pack {
    /// The pack's language tag.
    pub tag: String,
    /// The pack's version.
    pub version: u32,
    /// The `.po` file.
    pub path: PathBuf,
}

/// A language's own name, for the tags `rbs_ui::text` has rules for.
#[must_use]
pub fn own_name(tag: &str) -> Option<&'static str> {
    // tr: none (each language's own name is shown as it is in every language).
    const NAMES: &[(&str, &str)] = &[
        ("en", "English"),    // tr: none (each language by its own name)
        ("tr", "Türkçe"),     // tr: none (each language by its own name)
        ("de", "Deutsch"),    // tr: none (each language by its own name)
        ("es", "Español"),    // tr: none (each language by its own name)
        ("it", "Italiano"),   // tr: none (each language by its own name)
        ("nl", "Nederlands"), // tr: none (each language by its own name)
        ("pt", "Português"),  // tr: none (each language by its own name)
        ("pt-br", "Português (Brasil)"),
        ("fr", "Français"), // tr: none (each language by its own name)
        ("ru", "Русский"),
        ("uk", "Українська"),
        ("pl", "Polski"), // tr: none (each language by its own name)
        ("ja", "日本語"),
        ("ko", "한국어"),
        ("zh", "中文"),
    ];
    let rules = language_rules(tag)?;
    NAMES.iter().find(|(t, _)| *t == rules.tag).map(|(_, n)| *n)
}

/// The `X-RBS-Pack-Version` of a shipped file, read from its header only.
fn shipped_version(path: &Path) -> Option<u32> {
    use std::io::Read as _;
    let mut head = Vec::with_capacity(4096);
    std::fs::File::open(path)
        .ok()?
        .take(4096)
        .read_to_end(&mut head)
        .ok()?;
    let text = String::from_utf8_lossy(&head);
    text.split("\\n")
        .flat_map(|part| part.split('\n'))
        .find_map(|line| {
            let line = line.trim().trim_start_matches('"');
            line.strip_prefix("X-RBS-Pack-Version:")
                .and_then(|v| v.trim().parse().ok())
        })
}

/// The languages this run offers, sorted by their own names: each `<tag>.po` in the
/// shipped folder `shipped` whose tag RBS has rules for, and each pack. A pack wins
/// over the shipped file of its language when its version is higher (decision 10).
/// English is never listed: it is built in.
#[must_use]
pub fn available(shipped: Option<&Path>, packs: &[Pack]) -> Vec<Language> {
    let mut found: Vec<Language> = Vec::new();
    let entries = shipped.and_then(|d| std::fs::read_dir(d).ok());
    for path in entries
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok().map(|e| e.path()))
    {
        if path.extension().is_none_or(|x| x != "po") {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        add(&mut found, stem, path.clone());
    }
    for pack in packs {
        let Some(rules) = language_rules(&pack.tag) else {
            continue;
        };
        let shipped_at = found.iter().position(|l| l.tag == rules.tag);
        match shipped_at {
            Some(i) if shipped_version(&found[i].path).unwrap_or(0) >= pack.version => {}
            Some(i) => found[i].path = pack.path.clone(),
            None => add(&mut found, &pack.tag, pack.path.clone()),
        }
    }
    found.sort_by(|a, b| a.name.cmp(b.name));
    found
}

fn add(found: &mut Vec<Language>, tag: &str, path: PathBuf) {
    let Some(rules) = language_rules(tag) else {
        return;
    };
    // `de.po` only: a file named for a region RBS has no rules for is not `de`.
    if rules.tag != tag.replace('_', "-").to_ascii_lowercase() || rules.tag == ENGLISH {
        return;
    }
    let Some(name) = own_name(rules.tag) else {
        return;
    };
    if found.iter().all(|l| l.tag != rules.tag) {
        found.push(Language {
            tag: rules.tag,
            name,
            path,
        });
    }
}

/// The user's choice, as stored in `app.toml` (`language`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Choice {
    /// Follow the operating system (the key is absent).
    System,
    /// English (`"en"`).
    English,
    /// A language by tag (`"tr"`).
    Tag(String),
}

impl Choice {
    /// The choice a stored value means.
    #[must_use]
    pub fn from_stored(value: Option<&str>) -> Self {
        match value.map(str::trim) {
            None | Some("") => Self::System,
            Some(v) if v.eq_ignore_ascii_case(ENGLISH) => Self::English,
            Some(v) => Self::Tag(v.to_ascii_lowercase()),
        }
    }

    /// The value to store.
    #[must_use]
    pub fn stored(&self) -> Option<String> {
        match self {
            Self::System => None,
            Self::English => Some(ENGLISH.to_owned()),
            Self::Tag(t) => Some(t.clone()),
        }
    }
}

/// The language the operating system asks for (`sys-locale`), if it says.
#[must_use]
pub fn system_locale() -> Option<String> {
    sys_locale::get_locale()
}

/// The offered language that matches `locale`: the full tag first (`pt-BR`), then the
/// language alone (`pt`). `None` means English.
#[must_use]
pub fn for_locale<'a>(locale: &str, offered: &'a [Language]) -> Option<&'a Language> {
    let tag = locale
        .split(['.', '@'])
        .next()
        .unwrap_or_default()
        .replace('_', "-")
        .to_ascii_lowercase();
    let lang = tag.split('-').next().unwrap_or_default();
    offered
        .iter()
        .find(|l| l.tag == tag)
        .or_else(|| offered.iter().find(|l| l.tag == lang))
}

/// The language `choice` shows with `offered` and the system's `locale`; `None` means
/// English. A chosen language that is no longer offered shows English.
#[must_use]
pub fn pick<'a>(
    choice: &Choice,
    locale: Option<&str>,
    offered: &'a [Language],
) -> Option<&'a Language> {
    match choice {
        Choice::English => None,
        Choice::System => locale.and_then(|l| for_locale(l, offered)),
        Choice::Tag(t) => offered.iter().find(|l| l.tag == t.as_str()),
    }
}

/// Reads `language`'s file.
///
/// # Errors
/// The file cannot be read, or [`PoError`] refused it.
pub fn load(language: &Language) -> Result<Translation, LoadError> {
    let bytes = std::fs::read(&language.path).map_err(|e| LoadError::Read(e.to_string()))?;
    Translation::from_bytes(language.tag, &bytes).map_err(LoadError::Refused)
}

/// Why a language file was not used.
#[derive(Debug)]
pub enum LoadError {
    /// The file could not be read.
    Read(String),
    /// The file was refused as a whole.
    Refused(PoError),
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Read(e) => write!(f, "cannot be read: {e}"),
            Self::Refused(e) => write!(f, "refused: {e}"),
        }
    }
}

/// What the Language row shows: its entries, in the language shown, and the one in use.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    /// "Use the system language", English, each offered language, "More languages…".
    pub options: Vec<String>,
    /// The entry in use: the system entry, or the language shown.
    pub index: i32,
}

/// What picking an entry of the Language row asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Picked {
    /// Store and show this choice.
    Choice(Choice),
    /// Open Settings › Add-ons; the choice stays.
    More,
}

/// The Language row for `choice`, with `offered` languages and the system's `locale`.
#[must_use]
pub fn row(choice: &Choice, locale: Option<&str>, offered: &[Language]) -> Row {
    use rbs_ui::text::Message;
    let system = match locale {
        Some(l) => Message::app_language_system_is(
            for_locale(l, offered).map_or(own_name(ENGLISH).unwrap_or_default(), |x| x.name),
        ),
        None => Message::app_language_system(),
    };
    let mut options = Vec::with_capacity(offered.len() + 3);
    options.push(crate::host_text::text(&system));
    options.push(own_name(ENGLISH).unwrap_or_default().to_owned());
    options.extend(offered.iter().map(|l| l.name.to_owned()));
    options.push(crate::host_text::text(&Message::app_language_more()));
    let index = match choice {
        Choice::System => 0,
        Choice::English => 1,
        Choice::Tag(t) => offered
            .iter()
            .position(|l| l.tag == t.as_str())
            .and_then(|i| i32::try_from(i + 2).ok())
            // Chosen but no longer offered: English shows.
            .unwrap_or(1),
    };
    Row { options, index }
}

/// What entry `index` of [`row`] asks for; `None` for an index the row does not have.
#[must_use]
pub fn picked(index: i32, offered: &[Language]) -> Option<Picked> {
    let i = usize::try_from(index).ok()?;
    match i {
        0 => Some(Picked::Choice(Choice::System)),
        1 => Some(Picked::Choice(Choice::English)),
        i if i - 2 < offered.len() => {
            Some(Picked::Choice(Choice::Tag(offered[i - 2].tag.to_owned())))
        }
        i if i - 2 == offered.len() => Some(Picked::More),
        _ => None,
    }
}

/// Shows every window in `language`, or in English with `None`, at once (decision 6):
/// `@tr` text through [`crate::translator`], the app's own messages through
/// [`crate::host_text`]. Text the app pushed into the windows is built again by its
/// next push. UI thread only, after the first window.
///
/// # Errors
/// The file could not be used ([`LoadError`]) or the UI toolkit is not started; the
/// windows then show English.
pub fn show(language: Option<&Language>) -> Result<(), ShowError> {
    let translation = match language.map(load) {
        None => None,
        Some(Ok(t)) => Some(std::sync::Arc::new(t)),
        Some(Err(e)) => {
            english();
            return Err(ShowError::Load(e));
        }
    };
    if let Err(e) = crate::translator::set_language(translation.clone()) {
        english();
        return Err(ShowError::Toolkit(e));
    }
    rbs_ui::text::set_language(translation);
    Ok(())
}

fn english() {
    rbs_ui::text::set_language(None);
    let _ = crate::translator::set_language(None);
}

/// Why [`show`] showed English.
#[derive(Debug)]
pub enum ShowError {
    /// The language file was not used.
    Load(LoadError),
    /// The UI toolkit is not started on this thread.
    Toolkit(crate::translator::TranslatorError),
}

impl std::fmt::Display for ShowError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Load(e) => e.fmt(f),
            Self::Toolkit(e) => e.fmt(f),
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn lang(tag: &'static str) -> Language {
        Language {
            tag,
            name: own_name(tag).unwrap(),
            path: PathBuf::from(format!("{tag}.po")),
        }
    }

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rbs-languages-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn the_system_language_matches_full_tag_then_language_else_english() {
        let offered = [lang("pt-br"), lang("pt"), lang("tr")];
        let tag = |l: Option<&str>| pick(&Choice::System, l, &offered).map(|l| l.tag);
        assert_eq!(tag(Some("pt-BR")), Some("pt-br"));
        assert_eq!(tag(Some("pt_PT")), Some("pt"));
        assert_eq!(tag(Some("tr-TR")), Some("tr"));
        assert_eq!(tag(Some("tr_TR.UTF-8")), Some("tr"));
        // Not offered: English (owner, 2026-12-18).
        assert_eq!(tag(Some("de-DE")), None);
        assert_eq!(tag(Some("en-US")), None);
        assert_eq!(tag(None), None);
    }

    #[test]
    fn a_chosen_language_wins_over_the_system_and_falls_back_to_english() {
        let offered = [lang("tr")];
        let tr = Choice::from_stored(Some("tr"));
        assert_eq!(
            pick(&tr, Some("en-US"), &offered).map(|l| l.tag),
            Some("tr")
        );
        let en = Choice::from_stored(Some("en"));
        assert_eq!(pick(&en, Some("tr-TR"), &offered), None);
        let gone = Choice::from_stored(Some("de"));
        assert_eq!(pick(&gone, Some("tr-TR"), &offered), None);
    }

    #[test]
    fn the_choice_round_trips_through_its_stored_value() {
        for c in [Choice::System, Choice::English, Choice::Tag("tr".into())] {
            assert_eq!(Choice::from_stored(c.stored().as_deref()), c);
        }
        assert_eq!(Choice::from_stored(Some("TR")), Choice::Tag("tr".into()));
        assert_eq!(Choice::from_stored(Some("")), Choice::System);
    }

    #[test]
    fn shipped_files_are_listed_by_own_name_and_english_and_unknown_tags_are_not() {
        let d = dir("shipped");
        for f in ["tr.po", "de.po", "en.po", "xx.po", "tr.txt", "de-ch.po"] {
            std::fs::write(d.join(f), "").unwrap();
        }
        let got: Vec<_> = available(Some(&d), &[])
            .into_iter()
            .map(|l| l.name)
            .collect();
        assert_eq!(got, ["Deutsch", "Türkçe"]);
        assert!(available(None, &[]).is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_pack_wins_over_the_shipped_file_only_when_newer() {
        let d = dir("packs");
        std::fs::write(
            d.join("tr.po"),
            "msgid \"\"\nmsgstr \"Language: tr\\n\"\n\"X-RBS-Pack-Version: 3\\n\"\n",
        )
        .unwrap();
        let pack = |version| Pack {
            tag: "tr".into(),
            version,
            path: PathBuf::from("pack/tr.po"),
        };
        let path = |packs: &[Pack]| available(Some(&d), packs)[0].path.clone();
        assert_eq!(path(&[pack(3)]), d.join("tr.po"));
        assert_eq!(path(&[pack(4)]), PathBuf::from("pack/tr.po"));
        let only_pack = available(None, &[pack(1)]);
        assert_eq!(only_pack[0].tag, "tr");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_row_lists_system_english_languages_and_more_and_picks_back() {
        let offered = [lang("de"), lang("tr")];
        let r = row(&Choice::System, Some("tr-TR"), &offered);
        assert_eq!(
            r.options,
            [
                "Use the system language (Türkçe)",
                "English",
                "Deutsch",
                "Türkçe",
                "More languages…"
            ]
        );
        assert_eq!(r.index, 0);
        let unknown = row(&Choice::System, Some("ja-JP"), &offered);
        assert_eq!(unknown.options[0], "Use the system language (English)");
        assert_eq!(
            row(&Choice::System, None, &offered).options[0],
            "Use the system language"
        );
        assert_eq!(row(&Choice::Tag("tr".into()), None, &offered).index, 3);
        assert_eq!(row(&Choice::Tag("fr".into()), None, &offered).index, 1);
        for i in 0..4 {
            let Some(Picked::Choice(c)) = picked(i, &offered) else {
                panic!("entry {i} is a choice");
            };
            assert_eq!(row(&c, None, &offered).index, i);
        }
        assert_eq!(picked(4, &offered), Some(Picked::More));
        assert_eq!(picked(5, &offered), None);
        assert_eq!(picked(-1, &offered), None);
    }
}
