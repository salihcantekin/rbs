//! Durability of the user's files (user data spec; ADR-0051 and the `bump-format`
//! skill). Three properties:
//!
//! 1. **Every kept fixture still loads.** `tests/fixtures/documents/<kind>/fNN-*.toml`
//!    holds files as a build wrote them (or as the spec documents them). They are
//!    never edited or deleted: each one is a file a user may still have. Each loads,
//!    and what loads writes back to text that loads to the same document. A fixture in
//!    the current format is also the writer's exact output, so a silent change to
//!    what the writer puts on disk is caught here.
//! 2. **Each kind has a fixture of its newest format.** A format bump without a new
//!    fixture fails, so the next bump starts from a kept file of this one.
//! 3. **Damaged files never panic.** Seeded line- and byte-level damage of every
//!    fixture gives a typed error, or a document that writes and reads back the same.
//!
//! The fast tier runs in well under a second; `slow_*` runs many more seeds (ADR-0032).
//! `regenerate_fixtures` (ignored) adds a missing current-format fixture; it never
//! overwrites one.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use std::fmt::Debug;
use std::path::{Path, PathBuf};

use rbs_core::media::Size;
use rbs_core::timing::FrameRate;
use rbs_graph::node::NodeTypeId;
use rbs_scene::model::{
    Background, Border, BorderGradient, BusId, Crop, DisplayChrome, Fallback, GlideEasing,
    GradientMotion, ItemContent, ItemStyle, Layout, LeftOut, MotionKind, SHOW_MOTION_SLIDE,
    SceneScope, SettingValue, Settings, Shadow, Shape, ShowMotion, ShowStyle, SourceMonitor,
    SourceRegion, SwipeDirection,
};
use rbs_scene::{SceneCollection, SceneError, Undo};
use rbs_ui::shortcut::ShortcutsDoc;
use rbs_ui::tokens::ThemeBody;
use rbs_user_data::document::{self, Document};
use rbs_user_data::{Appearance, AutomationRules, Current, DataError, OutputProfile, PanelFilters};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/documents")
}

/// Every fixture: (kind directory, file name, text).
fn all_fixtures() -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    for kind in std::fs::read_dir(fixtures()).unwrap() {
        let kind = kind.unwrap();
        for file in std::fs::read_dir(kind.path()).unwrap() {
            let path = file.unwrap().path();
            if path.extension().is_some_and(|e| e == "toml") {
                out.push((
                    kind.file_name().to_string_lossy().into_owned(),
                    path.file_name().unwrap().to_string_lossy().into_owned(),
                    std::fs::read_to_string(&path).unwrap(),
                ));
            }
        }
    }
    out.sort();
    out
}

/// What one kind's checks need, without naming its type at the call site.
struct Kind {
    name: &'static str,
    newest: u32,
    /// Loads a fixture and checks it; `Err` with the reason when it fails.
    check_fixture: fn(&str) -> Result<u32, String>,
    /// Damaged text: never panics; a document that loads round trips.
    check_damaged: fn(&str) -> Result<(), String>,
}

fn kind<T: Document + PartialEq + Debug>() -> Kind {
    Kind {
        name: T::KIND,
        newest: T::FORMAT,
        check_fixture: check_fixture::<T>,
        check_damaged: check_damaged::<T>,
    }
}

fn kinds() -> Vec<Kind> {
    vec![
        kind::<SceneCollection>(),
        kind::<OutputProfile>(),
        kind::<AutomationRules>(),
        kind::<Current>(),
        kind::<ShortcutsDoc>(),
        kind::<ThemeBody>(),
        kind::<Appearance>(),
        kind::<PanelFilters>(),
    ]
}

/// Writes `doc` and reads it back: the same document, and the second write is the
/// same text (the writer is stable).
fn round_trip<T: Document + PartialEq + Debug>(
    doc: &T,
    name: Option<&str>,
) -> Result<String, String> {
    let text = document::render(doc, name).map_err(|e| format!("does not write: {e}"))?;
    let back =
        document::parse::<T>(&text).map_err(|e| format!("written text fails: {e}\n{text}"))?;
    // Compared by their debug text too, so a NaN read from a hand-edited file (which
    // never equals itself) still counts as the same value.
    if &back.document != doc && format!("{:?}", back.document) != format!("{doc:?}") {
        return Err(format!(
            "reads back different:\n{text}\nwritten: {doc:?}\nread:    {:?}",
            back.document
        ));
    }
    let again = document::render(&back.document, back.name.as_deref()).unwrap();
    if again != text {
        return Err(format!("second write differs:\n{text}\n---\n{again}"));
    }
    Ok(text)
}

fn check_fixture<T: Document + PartialEq + Debug>(text: &str) -> Result<u32, String> {
    let read = document::parse::<T>(text).map_err(|e| format!("no longer loads: {e}"))?;
    let written = round_trip(&read.document, read.name.as_deref())?;
    // A current-format fixture is exactly what the writer makes of it.
    if read.format == T::FORMAT && read.document.write_format() == T::FORMAT && written != text {
        return Err(format!(
            "the writer's output changed; if on purpose, bump the format (bump-format skill):\n{written}"
        ));
    }
    Ok(read.format)
}

fn check_damaged<T: Document + PartialEq + Debug>(text: &str) -> Result<(), String> {
    let Ok(read) = document::parse::<T>(text) else {
        return Ok(());
    };
    match document::render(&read.document, read.name.as_deref()) {
        // A file read at the size limit can grow past it when written again.
        Err(DataError::Invalid(rbs_user_data::BodyError::WouldBeTooLarge { .. })) => Ok(()),
        Err(e) => Err(format!("loads but cannot be saved: {e}")),
        Ok(_) => round_trip(&read.document, read.name.as_deref()).map(|_| ()),
    }
}

#[test]
fn every_kept_fixture_still_loads_and_round_trips() {
    let kinds = kinds();
    let mut failures = Vec::new();
    let mut count = 0;
    for (dir, file, text) in all_fixtures() {
        let k = kinds
            .iter()
            .find(|k| k.name == dir)
            .unwrap_or_else(|| panic!("fixtures/documents/{dir}: no such document kind"));
        let format = (k.check_fixture)(&text);
        match format {
            Ok(f) => {
                let named = format!("f{f:02}-");
                if !file.starts_with(&named) {
                    failures.push(format!(
                        "{dir}/{file}: holds format {f}, name it {named}..."
                    ));
                }
            }
            Err(e) => failures.push(format!("{dir}/{file}: {e}")),
        }
        count += 1;
    }
    assert!(count >= kinds.len(), "only {count} fixtures");
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

#[test]
fn every_kind_has_a_fixture_of_its_newest_format() {
    let all = all_fixtures();
    let missing: Vec<String> = kinds()
        .iter()
        .filter(|k| {
            let newest = format!("f{:02}-", k.newest);
            !all.iter()
                .any(|(d, f, _)| d == k.name && f.starts_with(&newest))
        })
        .map(|k| format!("{} format {}", k.name, k.newest))
        .collect();
    assert!(
        missing.is_empty(),
        "no kept fixture of {missing:?}: run `UPDATE_FIXTURES=1 cargo test -p rbs-user-data \
         --test durability_documents regenerate_fixtures -- --ignored`, review and commit it"
    );
}

#[test]
fn an_empty_collection_of_every_older_format_still_loads() {
    for format in 1..=SceneCollection::FORMAT {
        let text = format!("format = {format}\nkind = \"scene-collection\"\n");
        let read = document::parse::<SceneCollection>(&text)
            .unwrap_or_else(|e| panic!("format {format}: {e}"));
        assert_eq!(read.document, SceneCollection::new(), "format {format}");
    }
}

/// SplitMix64: tiny, seeded, the same sequence on every platform.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            (self.next() % n as u64) as usize
        }
    }
}

/// One change: a line dropped, doubled or moved; a value replaced by an odd one; the
/// format number changed; bytes flipped or cut.
fn damage(text: &str, rng: &mut Rng) -> String {
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    if lines.is_empty() {
        return text.to_owned();
    }
    let i = rng.below(lines.len());
    match rng.below(8) {
        0 => {
            lines.remove(i);
        }
        1 => {
            let copy = lines[i].clone();
            lines.insert(rng.below(lines.len() + 1), copy);
        }
        2 => {
            let moved = lines.remove(i);
            lines.insert(rng.below(lines.len() + 1), moved);
        }
        3 | 4 => {
            if let Some((key, _)) = lines[i].split_once(" = ") {
                let odd = [
                    "-1",
                    "0",
                    "9223372036854775807",
                    "-9223372036854775808",
                    "nan",
                    "inf",
                    "-0.0",
                    "1e39",
                    "\"\"",
                    "\"\\u0000\\u202e\"",
                    "true",
                    "[]",
                    "{}",
                    "[[[[[[[[1]]]]]]]]",
                    "\"org.rbs.unknown\"",
                    "4294967296",
                ];
                lines[i] = format!("{key} = {}", odd[rng.below(odd.len())]);
            }
        }
        5 => {
            if let Some(l) = lines.iter_mut().find(|l| l.starts_with("format = ")) {
                *l = format!("format = {}", rng.below(40));
            }
        }
        6 => {
            let mut bytes = lines.join("\n").into_bytes();
            bytes.truncate(rng.below(bytes.len() + 1));
            return String::from_utf8_lossy(&bytes).into_owned();
        }
        _ => {
            let mut bytes = lines.join("\n").into_bytes();
            for _ in 0..=rng.below(4) {
                let at = rng.below(bytes.len());
                if let Some(b) = bytes.get_mut(at) {
                    *b ^= 1 << rng.below(7);
                }
            }
            return String::from_utf8_lossy(&bytes).into_owned();
        }
    }
    lines.join("\n") + "\n"
}

fn run_damaged(first_seed: u64, per_fixture: u64) {
    let kinds = kinds();
    let mut failures = Vec::new();
    for (n, (dir, file, text)) in all_fixtures().into_iter().enumerate() {
        let k = kinds.iter().find(|k| k.name == dir).unwrap();
        for s in 0..per_fixture {
            let seed = first_seed + n as u64 * 1_000_003 + s;
            let mut rng = Rng(seed);
            let mut bad = text.clone();
            for _ in 0..=rng.below(3) {
                bad = damage(&bad, &mut rng);
            }
            if let Err(e) = (k.check_damaged)(&bad) {
                failures.push(format!("{dir}/{file} seed {seed}: {e}\n{bad}"));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

#[test]
fn damaged_files_give_errors_or_documents_that_round_trip() {
    run_damaged(0, 300);
}

/// Regression (found by the damaged-file tests, 2026-12-04): a theme length past the
/// `f32` range loaded as an infinite length, which the next read then refused.
#[test]
fn a_theme_length_past_the_f32_range_is_invalid_on_first_read() {
    let text = MIDNIGHT.replace("\"radius.md\" = 8", "\"radius.md\" = 1e39");
    let theme = document::parse::<ThemeBody>(&text).unwrap().document;
    assert!(theme.length.is_empty(), "{theme:?}");
    assert!(theme.invalid.contains_key("radius.md"), "{theme:?}");
    round_trip(&theme, None).unwrap();
}

#[test]
#[ignore = "slow: 4 000 damaged copies of every fixture"]
fn slow_damaged_files_give_errors_or_documents_that_round_trip() {
    run_damaged(70_000_000, 4_000);
}

// ----- edits, undo and saving -----

/// One edit from the newer parts of the model (groups, buses, filters, regions,
/// chrome, gradients, scene order and activity) and the older ones.
fn random_edit(col: &mut SceneCollection, rng: &mut Rng, step: usize) -> Result<Undo, SceneError> {
    let canvases: Vec<_> = col.canvases().map(|c| c.id).collect();
    let sources: Vec<_> = col.sources().map(|s| s.id).collect();
    let filters: Vec<_> = col
        .sources()
        .flat_map(|s| s.filters.iter().map(move |f| (s.id, f.id)))
        .collect();
    let scenes: Vec<_> = col.scenes().map(|s| s.id).collect();
    let items: Vec<_> = col
        .scenes()
        .flat_map(|s| s.items.iter().map(move |i| (s.id, i.id)))
        .collect();
    let none = SceneError::UndoConflict;
    let pick = |rng: &mut Rng, n: usize| rng.below(n);
    let canvas = *canvases
        .get(pick(rng, canvases.len()))
        .ok_or(none.clone())?;
    let source = sources.get(pick(rng, sources.len())).copied();
    let scene = scenes.get(pick(rng, scenes.len())).copied();
    let item = items.get(pick(rng, items.len())).copied();
    let filter = filters.get(pick(rng, filters.len())).copied();
    let n = rng.next();
    match rng.below(24) {
        0 => col
            .add_source(&format!("S{step}"), ty("camera"), Settings::new())
            .map(|x| x.1),
        1 => col.delete_source(source.ok_or(none)?),
        2 => col
            .add_scene(&format!("Sc{step}"), SceneScope::Shared)
            .map(|x| x.1),
        3 => col.remove_scene(scene.ok_or(none)?, &[]).map(|x| x.1),
        4 => col
            .add_item(
                scene.ok_or(none.clone())?,
                ItemContent::Source(source.ok_or(none)?),
                Layout::new([(n % 100) as f32, 0.5], [10.0, 7.25]),
                None,
            )
            .map(|x| x.1),
        5 => col.remove_item(item.ok_or(none)?.1),
        6 => {
            // Two or three neighbours of one scene become a group.
            let (s, _) = item.ok_or(none.clone())?;
            let members: Vec<_> = items
                .iter()
                .filter(|(sc, _)| *sc == s)
                .map(|(_, i)| *i)
                .take(2 + (n % 2) as usize)
                .collect();
            col.group_items(s, &members, None).map(|x| x.1)
        }
        7 => {
            let s = scene.ok_or(none.clone())?;
            let g = col.groups(s)?.first().map(|g| g.id).ok_or(none)?;
            col.ungroup(s, g)
        }
        8 => {
            let s = scene.ok_or(none.clone())?;
            let g = col.groups(s)?.first().map(|g| g.id).ok_or(none)?;
            col.rename_group(s, g, &format!("G{step}"))
        }
        9 => col.add_bus(canvas, &format!("B{step}")).map(|x| x.1),
        10 => {
            let b = col.buses(canvas)?.first().map(|b| b.id).ok_or(none)?;
            col.remove_bus(canvas, b)
        }
        11 => {
            let b = col.buses(canvas)?.first().map_or(BusId::MAIN, |b| b.id);
            col.set_send(canvas, source.ok_or(none)?, b, (n % 5) as f32 * 0.25)
        }
        12 => col
            .add_filter(
                source.ok_or(none)?,
                NodeTypeId::new("org.rbs.filter.blur"),
                Settings::new(),
            )
            .map(|x| x.1),
        13 => {
            let (s, f) = filter.ok_or(none)?;
            col.remove_filter(s, f)
        }
        14 => {
            let (s, f) = filter.ok_or(none)?;
            col.move_filter(s, f, (n % 3) as usize)
        }
        15 => {
            let (s, f) = filter.ok_or(none)?;
            col.set_filter_enabled(s, f, n.is_multiple_of(2))
        }
        16 => {
            let (s, f) = filter.ok_or(none)?;
            col.set_filter_live(s, f, "amount", n.is_multiple_of(2))
        }
        17 => col.set_source_region(
            source.ok_or(none)?,
            (!n.is_multiple_of(3)).then(|| SourceRegion::new(1, 2, 3, (n % 7) as u32)),
        ),
        18 => col.set_display_chrome(
            source.ok_or(none)?,
            (!n.is_multiple_of(3)).then(|| DisplayChrome::new(0, 24, 0, (n % 50) as u32)),
        ),
        19 => {
            let border = Border::new(4.0, [255, 0, 0, 255]).with_gradient(
                (!n.is_multiple_of(3)).then(|| {
                    BorderGradient::new([0, 0, 255, 255], (n % 360) as f32).with_motion(
                        n.is_multiple_of(2)
                            .then(|| GradientMotion::new(MotionKind::Slide, 0.5)),
                    )
                }),
            );
            let layout = Layout::new([0.0, 0.0], [64.0, 36.0])
                .with_style(ItemStyle::new(Shape::Circle).with_border(Some(border)));
            let on = n.is_multiple_of(2).then_some(canvas);
            col.set_item_layout(item.ok_or(none)?.1, on, layout)
        }
        20 => col.set_scene_active(scene.ok_or(none)?, n.is_multiple_of(2)),
        21 => col
            .move_scene(canvas, scene.ok_or(none.clone())?, n.is_multiple_of(2))?
            .ok_or(none),
        22 => col.set_program(canvas, scene),
        _ => col.rename_scene(scene.ok_or(none)?, &format!("R{step}")),
    }
}

/// Saves and loads `col`: the same collection, written in the format it needs.
fn saved(col: &SceneCollection, at: &str) {
    let text = document::render(col, Some("Show")).unwrap();
    let read =
        document::parse::<SceneCollection>(&text).unwrap_or_else(|e| panic!("{at}: {e}\n{text}"));
    assert_eq!(&read.document, col, "{at}");
    assert_eq!(read.document.id_counters(), col.id_counters(), "{at}");
    assert_eq!(read.format, col.write_format(), "{at}");
}

/// Random edits from the show; every state saves and loads; then undo goes back
/// through every state to the first, and redo forward again, each state saving.
fn edits_undo_and_save(seed: u64, steps: usize) {
    let mut rng = Rng(seed);
    let mut col = show();
    let mut states = vec![col.clone()];
    let mut undos = Vec::new();
    for step in 0..steps {
        let before = col.clone();
        match random_edit(&mut col, &mut rng, step) {
            Ok(undo) => {
                undos.push(undo);
                states.push(col.clone());
            }
            Err(_) => assert_eq!(
                col, before,
                "seed {seed} step {step}: a refused edit changed it"
            ),
        }
        saved(&col, &format!("seed {seed} step {step}"));
    }
    assert!(
        undos.len() * 4 >= steps,
        "seed {seed}: only {} edits applied",
        undos.len()
    );
    let mut redos = Vec::new();
    while let Some(undo) = undos.pop() {
        states.pop();
        redos.push(col.undo(undo).unwrap());
        assert_eq!(&col, states.last().unwrap(), "seed {seed}: undo");
        saved(&col, &format!("seed {seed} undo {}", undos.len()));
    }
    while let Some(redo) = redos.pop() {
        col.undo(redo).unwrap();
        saved(&col, &format!("seed {seed} redo {}", redos.len()));
    }
}

#[test]
fn every_state_of_random_edits_undo_and_redo_saves_and_loads() {
    for seed in 0..6 {
        edits_undo_and_save(seed, 50);
    }
}

// The 100 sequences run as two tests of 50, so each stays well inside the CI
// timeout on a slow runner (one test of 100 took over 60 s there on 2026-12-14).
#[test]
#[ignore = "slow: 50 edit sequences of 150 steps, about 15 s"]
fn slow_every_state_of_random_edits_undo_and_redo_saves_and_loads() {
    for seed in 90_000_000..90_000_050 {
        edits_undo_and_save(seed, 150);
    }
}

#[test]
#[ignore = "slow: 50 edit sequences of 150 steps, about 15 s"]
fn slow_every_state_of_more_random_edits_undo_and_redo_saves_and_loads() {
    for seed in 90_000_050..90_000_100 {
        edits_undo_and_save(seed, 150);
    }
}

// ----- the documents the generator keeps -----

fn ty(name: &str) -> NodeTypeId {
    NodeTypeId::new(format!("org.rbs.source.{name}"))
}

/// Two canvases, shared and canvas-scoped scenes, filters, every setting type,
/// per-canvas layouts with crop, shape, border and shadow, a hidden and locked item,
/// studio mode, a followed canvas, global sources, buses and sends, a group, a
/// moving gradient border, a source left out of a device send and a group with its own
/// opacity and Show and hide: the newest format.
fn show() -> SceneCollection {
    let mut col = SceneCollection::new();
    let (wide, _) = col
        .add_canvas("Horizontal", Size::new(1920, 1080), FrameRate::FPS_59_94)
        .unwrap();
    let (tall, _) = col
        .add_canvas("Vertical", Size::new(1080, 1920), FrameRate::FPS_30)
        .unwrap();
    let mut settings = Settings::new();
    settings.insert("cursor".to_owned(), SettingValue::Bool(true));
    settings.insert("fps".to_owned(), SettingValue::Int(60));
    settings.insert("scale".to_owned(), SettingValue::Float(0.1));
    settings.insert(
        "target".to_owned(),
        SettingValue::Text("display:1 \"main\"".to_owned()),
    );
    let (screen, _) = col.add_source("Screen", ty("display"), settings).unwrap();
    let (cam, _) = col
        .add_source("Camera", ty("camera"), Settings::new())
        .unwrap();
    let (blur, _) = col
        .add_filter(cam, NodeTypeId::new("org.rbs.filter.blur"), Settings::new())
        .unwrap();
    col.set_filter_enabled(cam, blur, false).unwrap();
    let (mic, _) = col
        .add_source("Mic", ty("audio-input"), Settings::new())
        .unwrap();
    col.set_source_volume(mic, 0.3).unwrap();
    col.set_source_muted(mic, true).unwrap();
    col.set_source_sync_offset(mic, -40).unwrap();
    col.set_source_monitor(mic, SourceMonitor::Only).unwrap();
    col.set_canvas_master_volume(wide, 0.5).unwrap();

    let (talk, _) = col.add_scene("Talk", SceneScope::Shared).unwrap();
    let moving = Border::new(6.5, [255, 0, 128, 200]).with_gradient(Some(
        BorderGradient::new([180, 60, 255, 255], 135.0)
            .with_motion(Some(GradientMotion::new(MotionKind::Rotate, 90.0))),
    ));
    let (cam_item, _) = col
        .add_item(
            talk,
            ItemContent::Source(cam),
            Layout::new([0.0, 0.0], [1920.0, 1080.0])
                .with_style(ItemStyle::new(Shape::Circle).with_border(Some(moving))),
            None,
        )
        .unwrap();
    col.set_item_layout(
        cam_item,
        Some(tall),
        Layout::new([0.0, 420.0], [1080.0, 1080.0])
            .with_crop(Crop::new(420, 0, 420, 0))
            .with_style(
                ItemStyle::new(Shape::Rectangle { radius: 24.0 })
                    .with_shadow(Some(Shadow::new([4.0, 6.0], 12.0, [0, 0, 0, 128])))
                    // An item background with a sliding gradient (format 40, ADR-0274).
                    .with_background(Some(
                        Background::new([16, 24, 48, 200]).with_gradient(Some(
                            BorderGradient::new([60, 20, 90, 200], 90.0)
                                .with_motion(Some(GradientMotion::new(MotionKind::Slide, 0.5))),
                        )),
                    )),
            ),
    )
    .unwrap();
    let (mic_item, _) = col
        .add_item(
            talk,
            ItemContent::Source(mic),
            Layout::new([0.0, 0.0], [1.0, 1.0]),
            None,
        )
        .unwrap();
    let (host, _) = col
        .group_items(talk, &[cam_item, mic_item], Some("Host"))
        .unwrap();
    // The group's own opacity and Show and hide (format 39, ADR-0272).
    col.set_group_opacity(talk, host, &[cam_item, mic_item], 0.8)
        .unwrap();
    let slide = ShowMotion {
        direction: SwipeDirection::Up,
        ..ShowMotion::new(rbs_scene::SHOW_MOTION_SLIDE, 400)
    };
    let group_style = ShowStyle {
        enter: slide.clone(),
        exit: ShowMotion {
            direction: SwipeDirection::Down,
            ..slide
        },
    };
    col.set_group_show_style(talk, host, &[cam_item, mic_item], Some(group_style))
        .unwrap();

    let (game, _) = col.add_scene("Game", SceneScope::Canvas(wide)).unwrap();
    col.add_item(
        game,
        ItemContent::Source(screen),
        Layout::new([0.0, 0.0], [1920.0, 1080.0]),
        None,
    )
    .unwrap();
    let (pip, _) = col
        .add_item(
            game,
            ItemContent::Source(cam),
            Layout::new([1440.5, 810.25], [-480.0, 270.0])
                .with_rotation(12.5)
                .with_opacity(0.75),
            None,
        )
        .unwrap();
    col.set_item_visible(pip, false).unwrap();
    col.set_item_locked(pip, true).unwrap();
    col.set_item_show_for(pip, Some(5000)).unwrap();
    let mut exit = ShowMotion::new(SHOW_MOTION_SLIDE, 500);
    exit.easing = GlideEasing::Linear;
    exit.direction = SwipeDirection::Right;
    let style = ShowStyle {
        exit,
        ..ShowStyle::default_fade()
    };
    col.set_item_show_style(pip, Some(style)).unwrap();
    col.set_program(wide, Some(game)).unwrap();
    col.set_preview(wide, Some(talk)).unwrap();
    col.set_program(tall, Some(talk)).unwrap();
    col.set_canvas_follow(tall, Some(wide), Fallback::Scene(talk))
        .unwrap();
    let (vod, _) = col.add_bus(wide, "VOD safe").unwrap();
    col.set_send(wide, mic, vod, 0.8).unwrap();
    col.set_send(wide, screen, BusId::MAIN, 0.0).unwrap();
    col.set_left_out(wide, screen, LeftOut::of([1]).unwrap())
        .unwrap();
    // A master chain (format 38) and a bus chain with a disabled filter.
    let mut ceiling = Settings::new();
    ceiling.insert("ceiling".to_owned(), SettingValue::Float(-2.0));
    col.add_bus_filter(
        wide,
        BusId::MAIN,
        NodeTypeId::new("org.rbs.audio-filter.limiter"),
        ceiling,
    )
    .unwrap();
    let (gain, _) = col
        .add_bus_filter(
            wide,
            vod,
            NodeTypeId::new("org.rbs.audio-filter.gain"),
            Settings::new(),
        )
        .unwrap();
    col.set_bus_filter_enabled(wide, vod, gain, false).unwrap();
    let (gone, _) = col.add_scene("Gone", SceneScope::Shared).unwrap();
    col.remove_scene(gone, &[]).unwrap();
    col
}

fn profile() -> OutputProfile {
    let mut p = OutputProfile::new();
    let section = |pairs: &[(&str, toml::Value)]| -> toml::Table {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), v.clone()))
            .collect()
    };
    p.set(
        "record",
        &section(&[
            ("format_version", toml::Value::Integer(2)),
            ("container", toml::Value::String("matroska".into())),
            ("quality", toml::Value::Integer(23)),
        ]),
    )
    .unwrap();
    p.set(
        "stream",
        &section(&[(
            "server",
            toml::Value::String("rtmp://example.invalid/live".into()),
        )]),
    )
    .unwrap();
    p
}

const SHORTCUTS: &str = r#"format = 1
kind = "shortcuts"

[[binding]]
command = "scene.select?collection=3f2a9c&scene=7"
keys = "Ctrl+Shift+F7"
scope = "global"

[[removed]]
command = "edit.redo"
keys = "Ctrl+Y"
"#;

const MIDNIGHT: &str = r##"format = 1
kind = "theme"
name = "Midnight"
base = "dark"
author = "Salih"
description = "Deep blue with a warm accent"

[colors]
"color.accent" = "#ff9f43"
"color.surface.base" = "#0b1020"

[font]
"font.family" = ["Inter", "Segoe UI"]

[length]
"radius.md" = 8
"##;

/// Writes `fixtures/documents/<kind>/fNN-<label>.toml` unless a file of that format and
/// label is there already.
fn keep<T: Document>(doc: &T, name: Option<&str>, label: &str) {
    let text = document::render(doc, name).unwrap();
    let format = document::parse::<T>(&text).unwrap().format;
    let dir = fixtures().join(T::KIND);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("f{format:02}-{label}.toml"));
    if !path.exists() {
        std::fs::write(&path, text).unwrap();
        println!("kept {}", path.display());
    }
}

#[test]
#[ignore = "writes fixture files; run with UPDATE_FIXTURES=1 after a format bump"]
fn regenerate_fixtures() {
    if std::env::var_os("UPDATE_FIXTURES").is_none() {
        return;
    }
    keep(&show(), Some("Evening show"), "show");
    keep(&SceneCollection::new(), None, "empty");
    keep(&profile(), Some("Streaming"), "sections");
    keep(&AutomationRules::default(), None, "default");
    keep(&Current::default(), None, "default");
    keep(&Appearance::default(), None, "default");
    keep(&PanelFilters::default(), None, "default");
    keep(
        &document::parse::<ShortcutsDoc>(SHORTCUTS).unwrap().document,
        None,
        "spec",
    );
    let theme = document::parse::<ThemeBody>(MIDNIGHT).unwrap();
    keep(&theme.document, theme.name.as_deref(), "midnight");
}
