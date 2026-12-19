//! The `language` kind (ADR-0273 decision 10, add-ons spec "Language packs"): the list
//! fetched on demand, a single-file install with its size, hash and parse checks, the
//! highest version resolved from the disk alone, clean keeping two versions, and remove.
//! In-memory fetch, `std::fs` in a temporary directory.

#![cfg(unix)] // The shared test file system uses Unix permissions.
#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

mod support;

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use rbs_add_ons::language::{self, LANGUAGE_PREFIX};
use rbs_add_ons::{AddOns, InstallControl, InstallError, InstalledLanguage, LanguagePack};
use rbs_core::time::TestClock;
use support::{Answer, MemFetch, TestFs, sha_hex};
use tempfile::TempDir;

const BASE: &str = "https://raw.githubusercontent.com/salihcantekin/rbs/main";
const HOST: &str = "raw.githubusercontent.com";

fn po(word: &str) -> Vec<u8> {
    format!(
        "msgid \"\"\nmsgstr \"\"\n\"Content-Type: text/plain; charset=UTF-8\\n\"\n\"Plural-Forms: nplurals=2; plural=(n != 1);\\n\"\n\nmsgid \"Open\"\nmsgstr \"{word}\"\n"
    )
    .into_bytes()
}

fn index(entries: &[(&str, u32, &[u8])]) -> String {
    let mut text = String::from("format = 1\n");
    for (tag, version, bytes) in entries {
        text.push_str(&format!(
            "\n[[language]]\ntag = \"{tag}\"\nname = \"Türkçe\"\nversion = {version}\nshipped = false\npath = \"translations/{tag}/{version}.po\"\nsize = {}\nsha256 = \"{}\"\n",
            bytes.len(),
            sha_hex(bytes)
        ));
    }
    text
}

fn pack(tag: &str, version: u32, bytes: &[u8]) -> LanguagePack {
    language::parse_index(&index(&[(tag, version, bytes)]))
        .unwrap()
        .languages
        .remove(0)
}

/// Accepts a file that names the word "Aç" or "Açık"; refuses anything else.
fn check(bytes: &[u8]) -> Result<(), String> {
    let text = std::str::from_utf8(bytes).map_err(|e| e.to_string())?;
    if text.contains("msgstr \"A") {
        Ok(())
    } else {
        Err("not a translation".into())
    }
}

struct Rig {
    tmp: TempDir,
    addons: AddOns,
    clock: TestClock,
}

impl Rig {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let clock = TestClock::new();
        let fs = Arc::new(TestFs::new(clock.clone()));
        let addons = AddOns::new(tmp.path().join("add-ons"), fs as _);
        Self { tmp, addons, clock }
    }

    fn install(
        &self,
        pack: &LanguagePack,
        fetch: &MemFetch,
    ) -> Result<InstalledLanguage, InstallError> {
        let cancel = AtomicBool::new(false);
        self.addons.install_language(
            pack,
            &pack.url(BASE),
            &[HOST.to_owned()],
            fetch,
            &check,
            InstallControl {
                cancel: &cancel,
                clock: &self.clock,
                progress: &mut |_| {},
            },
        )
    }

    fn serve_and_install(&self, tag: &str, version: u32, bytes: &[u8]) -> InstalledLanguage {
        let p = pack(tag, version, bytes);
        self.install(&p, &MemFetch::serving(&p.url(BASE), bytes))
            .unwrap()
    }

    fn versions(&self, id: &str) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(self.tmp.path().join("add-ons").join(id))
            .unwrap()
            .filter_map(|e| e.ok()?.file_name().into_string().ok())
            .filter(|n| !n.starts_with('.'))
            .collect();
        v.sort();
        v
    }
}

#[test]
fn the_list_is_fetched_within_its_host_and_read() {
    let url = format!("{BASE}/translations/index.toml");
    let text = index(&[("tr", 3, &po("Aç"))]);
    let fetch = MemFetch::serving(&url, text.as_bytes());
    let list = language::fetch_index(&fetch, &url, &[HOST.to_owned()]).unwrap();
    assert_eq!(list.languages[0].id.as_str(), "org.rbs.language.tr");

    let away = MemFetch::default();
    away.answer(
        &url,
        Answer::Redirect("https://evil.example/index.toml".into()),
    );
    assert!(matches!(
        language::fetch_index(&away, &url, &[HOST.to_owned()]),
        Err(InstallError::HostNotAllowed(_))
    ));
    let big = MemFetch::serving(&url, &vec![b'#'; 300 * 1024]);
    assert_eq!(
        language::fetch_index(&big, &url, &[HOST.to_owned()]),
        Err(InstallError::TooLarge)
    );
    let broken = MemFetch::serving(&url, b"format = 2\n");
    assert!(matches!(
        language::fetch_index(&broken, &url, &[HOST.to_owned()]),
        Err(InstallError::Network(_))
    ));
}

#[test]
fn a_pack_installs_as_one_file_and_resolves_from_the_disk() {
    let rig = Rig::new();
    let done = rig.serve_and_install("pt-BR", 2, &po("Abrir"));
    assert_eq!(done.version.as_str(), "2");
    assert!(done.file.ends_with("org.rbs.language.pt-br/2/pt-BR.po"));
    assert_eq!(std::fs::read(&done.file).unwrap(), po("Abrir"));
    assert_eq!(done.name, "Türkçe");
    // A fresh AddOns over the same root (a restart) finds it with no list.
    let again = AddOns::new(
        rig.tmp.path().join("add-ons"),
        Arc::new(TestFs::new(TestClock::new())) as _,
    );
    let all = again.installed_languages();
    assert_eq!(all.len(), 1);
    assert!(all[0].id.as_str().starts_with(LANGUAGE_PREFIX));
    // Installing the same version again fetches nothing.
    let p = pack("pt-BR", 2, &po("Abrir"));
    let fetch = MemFetch::default();
    assert!(rig.install(&p, &fetch).is_ok());
    assert_eq!(fetch.request_count(), 0);
}

#[test]
fn a_bad_file_installs_nothing() {
    let rig = Rig::new();
    let good = po("Aç");
    let p = pack("tr", 1, &good);
    let url = p.url(BASE);
    for (served, want) in [
        (po("Aş"), InstallError::HashMismatch),
        (
            [good.clone(), b"more".to_vec()].concat(),
            InstallError::TooLarge,
        ),
    ] {
        let got = rig.install(&p, &MemFetch::serving(&url, &served));
        assert_eq!(got, Err(want));
    }
    // The right size and hash, but the reader refuses it.
    let junk = po("Zz");
    let p = pack("tr", 1, &junk);
    assert!(matches!(
        rig.install(&p, &MemFetch::serving(&url, &junk)),
        Err(InstallError::UnsafeArchive(_))
    ));
    let id = rbs_add_ons::language::language_id("tr").unwrap();
    assert_eq!(rig.addons.installed_language(&id), None);
}

#[test]
fn the_highest_version_wins_and_clean_keeps_two() {
    let rig = Rig::new();
    for v in 1..=4 {
        rig.serve_and_install("tr", v, &po(&format!("A{v}")));
    }
    let id = language::language_id("tr").unwrap();
    assert_eq!(
        rig.addons.installed_language(&id).unwrap().version.as_str(),
        "4"
    );
    // A directory with no marker is never used.
    std::fs::create_dir_all(rig.tmp.path().join("add-ons/org.rbs.language.tr/9")).unwrap();
    assert_eq!(
        rig.addons.installed_language(&id).unwrap().version.as_str(),
        "4"
    );
    rig.addons.mark_clean_pending_id(&id).unwrap();
    assert_eq!(rig.addons.finish_language_update(&id), Ok(true));
    assert_eq!(rig.versions("org.rbs.language.tr"), ["3", "4", "9"]);
    assert!(!rig.addons.clean_pending_id(&id));
    rig.addons.remove_id(&id).unwrap();
    assert_eq!(rig.addons.installed_language(&id), None);
    assert!(rig.addons.installed_languages().is_empty());
}
