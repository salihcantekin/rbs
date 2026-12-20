//! The translation template and the committed `.po` files (ADR-0273 decisions 5 and 9).
//!
//! `translations/rbs.pot` is written by `cargo xtask i18n-export`, which runs
//! `slint-tr-extractor` and then this test with `RBS_I18N_WRITE=1` to rewrite the part
//! built in Rust. Without that variable the test only compares.

#![allow(clippy::expect_used)] // Tests fail by panicking.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use rbs_app::i18n;
use rbs_ui::text::po::{EntryKey, Required, Translation, audit, entry_keys};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn translations() -> PathBuf {
    root().join("translations")
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn pot_text() -> String {
    read(&translations().join("rbs.pot"))
}

fn slint_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("the ui folder") {
        let path = entry.expect("a directory entry").path();
        if path.is_dir() {
            slint_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "slint") {
            out.push(path);
        }
    }
}

#[test]
fn the_rust_part_of_the_template_is_current() {
    let path = translations().join("rbs.pot");
    let fresh = i18n::rust_part();
    if std::env::var_os("RBS_I18N_WRITE").is_some() {
        let current = std::fs::read_to_string(&path).unwrap_or_default();
        let (slint, _) = i18n::split(&current);
        std::fs::write(&path, i18n::join(slint, &fresh)).expect("write rbs.pot");
        return;
    }
    let pot = read(&path);
    let (_, rust) = i18n::split(&pot);
    let rust =
        rust.unwrap_or_else(|| panic!("rbs.pot has no Rust part: run `cargo xtask i18n-export`"));
    assert!(
        rust == fresh,
        "translations/rbs.pot is out of date for text built in Rust: run `cargo xtask i18n-export`"
    );
}

#[test]
fn the_template_has_every_text_the_slint_files_mark() {
    let pot = pot_text();
    let (slint_part, _) = i18n::split(&pot);
    let known: BTreeSet<String> = entry_keys(slint_part)
        .expect("the Slint part is valid .pot")
        .into_iter()
        .map(|k| k.msgid)
        .collect();
    let mut files = Vec::new();
    slint_files(&root().join("crates/rbs-app/ui"), &mut files);
    assert!(!files.is_empty(), "no .slint files found");
    let mut missing = BTreeSet::new();
    for file in files {
        for text in i18n::slint_msgids(&read(&file)) {
            if !known.contains(&text) {
                missing.insert(text);
            }
        }
    }
    assert!(
        missing.is_empty(),
        "rbs.pot lacks texts the .slint files mark; run `cargo xtask i18n-export`: {missing:?}"
    );
}

#[test]
fn the_template_is_valid_and_has_no_repeated_entry() {
    let keys = entry_keys(&pot_text()).expect("rbs.pot is valid .pot");
    assert!(!keys.is_empty());
    let unique: BTreeSet<&EntryKey> = keys.iter().collect();
    assert_eq!(
        unique.len(),
        keys.len(),
        "an entry appears twice in rbs.pot"
    );
}

#[test]
fn required_names_something_in_the_template() {
    let required = Required::parse(&read(&translations().join("required.toml")))
        .expect("required.toml is valid");
    let keys = entry_keys(&pot_text()).expect("rbs.pot is valid .pot");
    assert!(
        !required.entries(&keys).is_empty(),
        "required.toml lists no entry of rbs.pot (a misspelled component or prefix?)"
    );
}

/// Every committed `translations/<tag>/<n>.po`, newest `n` last for each tag.
fn committed_po_files() -> Vec<(String, u32, PathBuf)> {
    let mut out = Vec::new();
    let Ok(dirs) = std::fs::read_dir(translations()) else {
        return out;
    };
    for dir in dirs.flatten().filter(|d| d.path().is_dir()) {
        let tag = dir.file_name().to_string_lossy().into_owned();
        for file in std::fs::read_dir(dir.path())
            .expect("a language folder")
            .flatten()
        {
            let path = file.path();
            if path.extension().is_some_and(|e| e == "po")
                && let Some(n) = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .and_then(|s| s.parse().ok())
            {
                out.push((tag.clone(), n, path));
            }
        }
    }
    out.sort();
    out
}

#[test]
fn every_committed_po_file_is_sound() {
    let pot = entry_keys(&pot_text()).expect("rbs.pot is valid .pot");
    for (tag, n, path) in committed_po_files() {
        let name = format!("{tag}/{n}.po");
        let audit =
            audit(&tag, &read(&path), &pot).unwrap_or_else(|e| panic!("{name} is refused: {e}"));
        assert!(
            audit.refused.is_empty(),
            "{name}: entries fail the checks (placeholders, plural forms, length or characters): {:?}",
            audit
                .refused
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
        );
        // Reported, not failed (decision 9): the id or the English text has moved on.
        if !audit.unknown.is_empty() {
            rbs_crash::errln!(
                "{name}: {} entries are no longer in rbs.pot",
                audit.unknown.len()
            );
        }
    }
}

#[test]
fn the_newest_file_of_each_language_covers_what_required_lists() {
    let required = Required::parse(&read(&translations().join("required.toml")))
        .expect("required.toml is valid");
    let pot = entry_keys(&pot_text()).expect("rbs.pot is valid .pot");
    let mut newest = std::collections::BTreeMap::new();
    for (tag, n, path) in committed_po_files() {
        newest.insert(tag, (n, path));
    }
    for (tag, (n, path)) in newest {
        let translation = Translation::parse(&tag, &read(&path))
            .unwrap_or_else(|e| panic!("{tag}/{n}.po is refused: {e}"));
        let missing = required.missing(&pot, &translation);
        assert!(
            missing.is_empty(),
            "{tag}/{n}.po lacks {} entries required for the first-run page and menus, such as {:?}",
            missing.len(),
            missing
                .iter()
                .take(5)
                .map(ToString::to_string)
                .collect::<Vec<_>>()
        );
    }
}

/// The tags `translations/index.toml` marks `shipped = true`.
fn shipped_tags() -> Vec<String> {
    let index = read(&translations().join("index.toml"));
    index
        .split("[[language]]")
        .skip(1)
        .filter(|block| block.lines().any(|l| l.trim() == "shipped = true"))
        .filter_map(|block| {
            block.lines().find_map(|l| {
                l.trim()
                    .strip_prefix("tag = \"")
                    .and_then(|t| t.strip_suffix('"'))
                    .map(str::to_owned)
            })
        })
        .collect()
}

/// A language the package carries is complete: every text of the template, from the
/// Slint files and from the Rust catalogue, has a translation in its newest file. With
/// `the_rust_part_of_the_template_is_current`, a new English sentence cannot reach
/// `main` without its words in each shipped language.
#[test]
fn a_shipped_language_translates_every_text_of_the_template() {
    let pot = entry_keys(&pot_text()).expect("rbs.pot is valid .pot");
    let mut newest = std::collections::BTreeMap::new();
    for (tag, n, path) in committed_po_files() {
        newest.insert(tag, (n, path));
    }
    let shipped = shipped_tags();
    assert!(!shipped.is_empty(), "index.toml ships no language");
    for tag in shipped {
        let (n, path) = newest
            .get(&tag)
            .unwrap_or_else(|| panic!("{tag} is shipped but has no file"));
        let translation = Translation::parse(&tag, &read(path))
            .unwrap_or_else(|e| panic!("{tag}/{n}.po is refused: {e}"));
        let missing: Vec<String> = pot
            .iter()
            .filter(|k| {
                translation
                    .forms(k.context.as_deref(), &k.msgid, k.msgid_plural.as_deref())
                    .is_none()
            })
            .map(ToString::to_string)
            .collect();
        assert!(
            missing.is_empty(),
            "{tag}/{n}.po lacks {} texts of rbs.pot (add them in a new numbered file), such as {:?}",
            missing.len(),
            missing.iter().take(8).collect::<Vec<_>>()
        );
    }
}

/// The words the owner found in English in a Turkish window (2026-12-19): the
/// right-click submenus, Library looks, the Add source picker and the Outputs card
/// summary. Each now goes through the catalogue, and Turkish has its words.
#[test]
fn turkish_shows_the_menu_groups_looks_and_output_words() {
    let path = committed_po_files()
        .into_iter()
        .rfind(|(tag, _, _)| tag == "tr")
        .map(|(_, _, path)| path)
        .expect("a Turkish file");
    let tr = Translation::parse("tr", &read(&path)).expect("the Turkish file is valid");
    let label = |context: &str, english: &str| rbs_ui::text::label_in(Some(&tr), context, english);
    for (english, turkish) in [
        ("Transform", "Dönüştür"),
        ("Arrange", "Sırala"),
        ("Source", "Kaynak"),
        ("Attributes", "Özellikler"),
    ] {
        assert!(
            rbs_ui::command::group_titles().contains(&english),
            "{english}"
        );
        assert_eq!(
            label(&rbs_ui::command::group_context(english), english),
            turkish
        );
    }
    assert_eq!(label("look.builtin:warm", "Warm"), "Sıcak");
    assert_eq!(
        label("picker.what.screen-capture", "screen capture"),
        "ekran yakalama"
    );
    let catalogue = rbs_ui::text::Catalogue::from_translation(&tr);
    let shown = |m: &rbs_ui::text::Message| rbs_ui::text::show_in(m, Some(&catalogue));
    assert_eq!(
        shown(&rbs_ui::text::Message::app_best_encoder()),
        "en iyi kodlayıcı"
    );
    assert_eq!(
        shown(&rbs_ui::text::Message::app_video_cbr(12000u32)),
        "video 12000 kbit/sn"
    );
    // Every word the window builds from a table is in the template's Rust part.
    let rust = i18n::rust_part();
    for entry in rbs_app::shown_words::label_entries() {
        assert!(
            rust.contains(&format!("msgctxt \"{}\"", entry.context)),
            "{}",
            entry.context
        );
    }
}
