//! Sample output profiles and scene collections shipped with the app (ADR-0227).
//!
//! The release package holds a read-only `samples` folder next to the program (in the
//! app bundle's `Resources` on macOS): `profiles/*.toml` and `scenes/*.toml`, ordinary
//! library documents. This module finds that folder and lists what the user does not
//! have yet; the studio's writer thread adds each file with the library's own import,
//! which never overwrites (a clashing name gets a number). Nothing here runs until the
//! first-run page or the Add sample scenes command asks, so installed samples cost
//! nothing (rule 10).
//!
//! Media files (ADR-0238): `media/` holds files a sample collection plays, such as
//! the Stinger animation. A collection names them by a path relative to the samples
//! folder (`media/rbs-stinger.png`); when it is added, [`with_media`] copies each named
//! file into the user's data folder (`sample-media/`, never overwriting) and the
//! collection is added with its paths pointing there.

use std::path::{Path, PathBuf};

use rbs_scene::SceneCollection;
use rbs_scene::model::SettingValue;
use rbs_user_data::document::{self, peek};
use rbs_user_data::{BodyError, DataError, OutputProfile};

/// The samples folder's media files, and the prefix their relative paths start with.
pub const MEDIA: &str = "media";

/// Where sample media files are copied in the user's data folder `root` (ADR-0238).
pub fn media_home(root: &Path) -> PathBuf {
    root.join("sample-media")
}

/// The collection sample `sample` as it is added: its wanted name and document, with
/// each relative `path` setting (`media/<file>`) pointing into `media_home`. Each named
/// file is copied there from `samples/media` first when `media_home` has nothing of
/// that name (a file or link already there is kept). A file name other than letters,
/// digits, `.`, `_` and `-` (not starting with `.`) is refused. Runs on the writer
/// thread ([`rbs_studio_host`]'s `add_collection_later`).
pub fn with_media(
    samples: &Path,
    sample: &Path,
    media_home: &Path,
) -> Result<(String, SceneCollection), DataError> {
    let read = document::read::<SceneCollection>(sample)?
        .ok_or_else(|| DataError::NotFound(sample.display().to_string()))?;
    let wanted = read
        .name
        .or_else(|| sample.file_stem().map(|s| s.to_string_lossy().into_owned()))
        .unwrap_or_default();
    let mut collection = read.document;
    let mut changes = Vec::new();
    for source in collection.sources() {
        let Some(SettingValue::Text(path)) = source.settings.get("path") else {
            continue;
        };
        let Some(file) = path.strip_prefix(&format!("{MEDIA}/")) else {
            continue;
        };
        if !plain_file_name(file) {
            return Err(invalid(format!(
                "sample media path {path} is not a plain file name"
            )));
        }
        let mut settings = source.settings.clone();
        let target = media_home.join(file);
        settings.insert(
            "path".to_owned(),
            SettingValue::Text(target.to_string_lossy().into_owned()),
        );
        changes.push((source.id, settings, samples.join(MEDIA).join(file), target));
    }
    if changes.is_empty() {
        return Ok((wanted, collection));
    }
    std::fs::create_dir_all(media_home)?;
    for (id, settings, from, to) in changes {
        copy_if_absent(&from, &to)?;
        collection
            .set_source_settings(id, settings)
            .map_err(|e| invalid(e.to_string()))?;
    }
    Ok((wanted, collection))
}

fn invalid(text: String) -> DataError {
    DataError::Invalid(BodyError::Value(text))
}

/// Letters, digits, `.`, `_` and `-`, not starting with `.`: one file in one folder on
/// every platform (no separator, drive, stream or parent part).
fn plain_file_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// Copies `from` to `to` unless something (a file or a link) is already at `to`. The
/// copy is written beside it as `<to>.part` and renamed, so a cut-short copy never
/// takes the name.
fn copy_if_absent(from: &Path, to: &Path) -> std::io::Result<()> {
    if std::fs::symlink_metadata(to).is_ok() {
        return Ok(());
    }
    let mut part = to.as_os_str().to_owned();
    part.push(".part");
    let part = PathBuf::from(part);
    let _ = std::fs::remove_file(&part);
    let copied = (|| {
        let mut source = std::fs::File::open(from)?;
        let mut out = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&part)?;
        std::io::copy(&mut source, &mut out)?;
        out.sync_all()?;
        drop(out);
        std::fs::rename(&part, to)
    })();
    if copied.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    copied
}

/// Overrides the folder: a developer's checkout (`samples` at its root) or a test.
pub const DIR_ENV: &str = "RBS_SAMPLES_DIR";

/// Which library a sample goes into.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// An output profile (`profiles/`).
    Profile,
    /// A scene collection (`scenes/`).
    Collection,
}

/// One sample file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sample {
    /// The library it goes into.
    pub kind: Kind,
    /// The name inside the file: what the entry is called once added.
    pub name: String,
    /// The file in the samples folder.
    pub path: PathBuf,
}

/// The folder the package ships, if this run has one: `RBS_SAMPLES_DIR`, else `samples`
/// next to the program, else (macOS bundle) `../Resources/samples`.
pub fn dir() -> Option<PathBuf> {
    if let Some(from_env) = std::env::var_os(DIR_ENV) {
        let p = PathBuf::from(from_env);
        return p.is_dir().then_some(p);
    }
    let exe = std::env::current_exe().ok()?;
    let here = exe.parent()?;
    [here.join("samples"), here.join("../Resources/samples")]
        .into_iter()
        .find(|p| p.is_dir())
}

/// Every readable sample in `dir`, profiles then collections, each sorted by name. A
/// file that is not a document of its kind (or is newer than this build reads) is
/// skipped: a bad sample must not stop the others.
pub fn list(dir: &Path) -> Vec<Sample> {
    let mut found = Vec::new();
    for (sub, kind) in [("profiles", Kind::Profile), ("scenes", Kind::Collection)] {
        let Ok(entries) = std::fs::read_dir(dir.join(sub)) else {
            continue;
        };
        let mut part: Vec<Sample> = entries
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "toml"))
            .filter_map(|path| {
                let name = name_of(kind, &path)?;
                Some(Sample { kind, name, path })
            })
            .collect();
        part.sort_by_key(|s| s.name.to_lowercase());
        found.extend(part);
    }
    found
}

fn name_of(kind: Kind, path: &Path) -> Option<String> {
    let envelope = match kind {
        Kind::Profile => peek::<OutputProfile>(path),
        Kind::Collection => peek::<SceneCollection>(path),
    };
    match envelope {
        Ok(Some(e)) => e.name.filter(|n| !n.trim().is_empty()),
        _ => {
            rbs_core::warn!(
                rbs_core::log::Area::UserData,
                "sample {} is not readable",
                path.display()
            );
            None
        }
    }
}

/// The samples whose names the user's libraries lack (compared ignoring case, as
/// library names are). A sample the user deleted comes back; one they renamed is added
/// again under its own name, which is what "add from samples" promises.
pub fn missing(samples: Vec<Sample>, profiles: &[String], collections: &[String]) -> Vec<Sample> {
    let has =
        |names: &[String], n: &str| names.iter().any(|m| m.to_lowercase() == n.to_lowercase());
    samples
        .into_iter()
        .filter(|s| match s.kind {
            Kind::Profile => !has(profiles, &s.name),
            Kind::Collection => !has(collections, &s.name),
        })
        .collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)] // Tests fail by panicking.
mod tests {
    use super::*;

    fn write(dir: &Path, sub: &str, file: &str, text: &str) {
        std::fs::create_dir_all(dir.join(sub)).unwrap();
        std::fs::write(dir.join(sub).join(file), text).unwrap();
    }

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rbs-samples-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    const PROFILE: &str = "format = 1\nkind = \"output-profile\"\nname = \"Zed\"\n";
    const COLLECTION: &str = "format = 15\nkind = \"scene-collection\"\nname = \"Alpha\"\n\n[next]\ncanvas = 0\nfilter = 0\nitem = 0\nscene = 0\nsource = 0\n";

    #[test]
    fn lists_both_kinds_and_skips_bad_files() {
        let d = temp("list");
        write(&d, "profiles", "zed.toml", PROFILE);
        write(&d, "profiles", "broken.toml", "not a document");
        write(&d, "scenes", "alpha.toml", COLLECTION);
        write(&d, "scenes", "notes.txt", "ignored");
        let got = list(&d);
        let _ = std::fs::remove_dir_all(&d);
        let names: Vec<_> = got.iter().map(|s| (s.kind, s.name.as_str())).collect();
        assert_eq!(
            names,
            vec![(Kind::Profile, "Zed"), (Kind::Collection, "Alpha")]
        );
    }

    fn media_collection(path: &str) -> String {
        format!(
            "{COLLECTION}\n[[sources]]\nid = 0\nname = \"Stinger\"\ntype = \"org.rbs.source.media\"\n\n[sources.settings]\npath = \"{path}\"\n"
        )
        .replace("source = 0", "source = 1")
    }

    fn path_in(collection: &SceneCollection) -> String {
        let source = collection.sources().next().unwrap();
        match source.settings.get("path") {
            Some(SettingValue::Text(t)) => t.clone(),
            other => panic!("no path: {other:?}"),
        }
    }

    /// ADR-0238 decision 4: a relative `media/` path is copied once into the user's
    /// folder and the added collection points there; a user's copy is never overwritten.
    #[test]
    fn with_media_copies_once_and_points_the_collection_at_it() {
        let d = temp("media");
        write(&d, "media", "clip.png", "shipped");
        write(&d, "scenes", "a.toml", &media_collection("media/clip.png"));
        let home = d.join("user/sample-media");
        let sample = d.join("scenes/a.toml");
        let (name, collection) = with_media(&d, &sample, &home).unwrap();
        assert_eq!(name, "Alpha");
        assert_eq!(
            path_in(&collection),
            home.join("clip.png").to_string_lossy()
        );
        let read = |p: &Path| std::fs::read_to_string(p).unwrap();
        assert_eq!(read(&home.join("clip.png")), "shipped");
        assert!(!home.join("clip.png.part").exists());
        std::fs::write(home.join("clip.png"), "user's").unwrap();
        with_media(&d, &sample, &home).unwrap();
        assert_eq!(read(&home.join("clip.png")), "user's");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn with_media_leaves_other_samples_and_refuses_names_that_are_not_plain() {
        let d = temp("media-refuse");
        write(&d, "scenes", "plain.toml", COLLECTION);
        let home = d.join("home");
        let (_, plain) = with_media(&d, &d.join("scenes/plain.toml"), &home).unwrap();
        assert_eq!(plain.sources().count(), 0);
        for bad in [
            "media/../secret",
            "media/C:x",
            "media/a:b",
            "media/.hidden",
            "media/a/b",
            "media/",
        ] {
            write(&d, "scenes", "bad.toml", &media_collection(bad));
            assert!(
                with_media(&d, &d.join("scenes/bad.toml"), &home).is_err(),
                "{bad}"
            );
        }
        assert!(!home.exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_missing_folder_lists_nothing() {
        assert!(list(Path::new("/nonexistent/rbs-samples")).is_empty());
    }

    #[test]
    fn missing_compares_names_ignoring_case_per_library() {
        let d = temp("missing");
        write(&d, "profiles", "zed.toml", PROFILE);
        write(&d, "scenes", "alpha.toml", COLLECTION);
        let all = list(&d);
        let _ = std::fs::remove_dir_all(&d);
        let left = missing(all.clone(), &["zed".into()], &[]);
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].kind, Kind::Collection);
        // A profile named like a collection does not hide the collection.
        let left = missing(all, &["Alpha".into()], &["Zed".into()]);
        assert_eq!(left.len(), 2);
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)] // Tests fail by panicking.
mod shipped {
    use super::*;
    use rbs_user_data::UserData;

    /// Every shipped sample reads in this build and imports into a fresh user data
    /// folder under its own name; a second import never overwrites (a number is added).
    #[test]
    fn every_shipped_sample_imports_and_never_overwrites() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples");
        let found = list(&dir);
        let on_disk = |sub: &str| {
            std::fs::read_dir(dir.join(sub))
                .unwrap()
                .filter(|e| {
                    e.as_ref()
                        .unwrap()
                        .path()
                        .extension()
                        .is_some_and(|x| x == "toml")
                })
                .count()
        };
        let profiles = found.iter().filter(|s| s.kind == Kind::Profile).count();
        assert_eq!(
            profiles,
            on_disk("profiles"),
            "a profile sample is unreadable"
        );
        assert_eq!(
            found.len() - profiles,
            on_disk("scenes"),
            "a scene collection sample is unreadable"
        );
        assert!(profiles > 0 && found.len() > profiles);

        let config =
            std::env::temp_dir().join(format!("rbs-samples-import-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&config);
        let data = UserData::new(&config);
        let lock = data.try_lock().unwrap().unwrap();
        for round in 0..2 {
            for s in &found {
                let name = match s.kind {
                    Kind::Profile => data.profiles().import(&lock, &s.path),
                    Kind::Collection => data.scene_collections().import(&lock, &s.path),
                }
                .unwrap()
                .1;
                let expected = if round == 0 {
                    s.name.clone()
                } else {
                    format!("{} 2", s.name)
                };
                assert_eq!(name, expected);
            }
        }
        drop(lock);
        let _ = std::fs::remove_dir_all(&config);
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)] // Tests fail by panicking.
mod stinger_sample {
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;
    use std::time::Duration;

    use super::*;
    use rbs_scene::model::TransitionKind;
    use rbs_sources::stinger::{StingerAlpha, look};
    use rbs_user_data::UserData;

    /// ADR-0238: adding "Starter show" as the writer thread does (`with_media`, then a
    /// free name and `create`, as `add_collection_later`) gives a Stinger transition
    /// whose source is the user's copy of the shipped file.
    #[test]
    fn adding_the_starter_show_points_its_stinger_at_the_users_copy() {
        let samples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples");
        let root = std::env::temp_dir().join(format!("rbs-stinger-sample-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let sample = list(&samples)
            .into_iter()
            .find(|s| s.name == "Starter show")
            .unwrap();
        let data = UserData::new(&root);
        let lock = data.try_lock().unwrap().unwrap();
        let (wanted, document) =
            with_media(&samples, &sample.path, &media_home(data.root())).unwrap();
        let library = data.scene_collections();
        let id = library
            .create(&lock, &library.free_name(&wanted).unwrap(), &document)
            .unwrap();
        let collection = library.load(&id).unwrap().document;
        drop(lock);

        let transition = collection.transition();
        assert_eq!(transition.kind, TransitionKind::Stinger);
        assert_eq!(transition.direct, TransitionKind::Stinger);
        let source = collection
            .sources()
            .find(|s| Some(s.id) == transition.stinger.source)
            .unwrap();
        let Some(SettingValue::Text(path)) = source.settings.get("path") else {
            panic!("the stinger has no path");
        };
        let path = PathBuf::from(path);
        assert_eq!(path, media_home(&root).join("rbs-stinger.png"));

        assert!(path.is_file());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The cut RBS finds in the shipped file with the decoder every platform has: the
    /// frame the iris shuts, 0.4 s (ADR-0238 decision 1). Decodes 13 pictures of 1080p.
    #[test]
    #[ignore = "slow: decodes 13 full-size pictures in a debug build (about 1.5 s)"]
    fn slow_the_shipped_stinger_cut_is_where_the_iris_shuts() {
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/media/rbs-stinger.png");
        let factories = [Arc::new(rbs_media_anim::AnimFactory::new()) as _];
        let cancel = AtomicBool::new(false);
        let found = look(
            &factories,
            &path,
            (Duration::ZERO, None),
            (1920, 1080),
            &cancel,
        )
        .unwrap();
        assert_eq!(found.alpha, StingerAlpha::Kept);
        // Frame 12 of a 30 fps timeline; APNG delays are fractions of a second.
        let cut = found.cut.unwrap();
        assert!(
            cut.abs_diff(Duration::from_millis(400)) < Duration::from_millis(1),
            "cut at {cut:?}"
        );
        let length = found.duration.unwrap();
        assert!(length.abs_diff(Duration::from_millis(1100)) < Duration::from_millis(1));
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)] // Tests fail by panicking.
mod format_policy {
    use super::*;
    use rbs_user_data::document::render;

    /// A shipped scene collection is what this build would save for it (ADR-0227,
    /// version policy): a format bump that upgrades a stored key makes this fail until
    /// the samples are rewritten with `RBS_REGEN_SAMPLES=1 cargo test -p rbs-app --lib
    /// samples::format_policy`.
    #[test]
    fn shipped_scene_collections_are_in_the_format_this_build_saves() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/scenes");
        let regen = std::env::var_os("RBS_REGEN_SAMPLES").is_some();
        for e in std::fs::read_dir(&dir).unwrap() {
            let path = e.unwrap().path();
            if path.extension().is_none_or(|x| x != "toml") {
                continue;
            }
            let read = document::read::<SceneCollection>(&path).unwrap().unwrap();
            let text = render(&read.document, read.name.as_deref()).unwrap();
            if regen {
                std::fs::write(&path, &text).unwrap();
            }
            let shipped = std::fs::read_to_string(&path)
                .unwrap()
                .replace("\r\n", "\n");
            assert_eq!(shipped, text, "{}", path.display());
        }
    }
}
