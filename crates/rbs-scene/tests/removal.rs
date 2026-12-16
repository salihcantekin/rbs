//! Remove from scene with companion sounds (ADR-0065 decision 7, ADR-0142).

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use std::collections::BTreeMap;

use rbs_core::media::Size;
use rbs_core::timing::FrameRate;
use rbs_graph::node::NodeTypeId;
use rbs_scene::model::{
    ItemContent, ItemId, Layout, SceneId, SceneLevel, SceneScope, Settings, SourceId,
};
use rbs_scene::{COMPANION_OF_HINT, SceneAudio, SceneCollection};

fn ty(name: &str) -> NodeTypeId {
    NodeTypeId::new(format!("org.rbs.source.{name}"))
}

fn full() -> Layout {
    Layout::new([0.0, 0.0], [1920.0, 1080.0])
}

struct Fixture {
    col: SceneCollection,
    a: SceneId,
    b: SceneId,
    picture: SourceId,
    sound: SourceId,
}

/// A window and its companion sound, both placed in scenes A and B (as Duplicate scene
/// leaves them).
fn fixture() -> Fixture {
    let mut col = SceneCollection::new();
    col.add_canvas("Main", Size::new(1920, 1080), FrameRate::FPS_60)
        .unwrap();
    let (a, _) = col.add_scene("A", SceneScope::Shared).unwrap();
    let (picture, _) = col
        .add_source("Chrome", ty("window-capture"), Settings::new())
        .unwrap();
    let (sound, _) = col
        .add_source("Chrome sound", ty("audio-input"), Settings::new())
        .unwrap();
    companion(&mut col, sound, picture);
    col.add_item(a, ItemContent::Source(picture), full(), None)
        .unwrap();
    col.add_item(a, ItemContent::Source(sound), full(), None)
        .unwrap();
    let (b, _) = col.duplicate_scene(a, "B").unwrap();
    Fixture {
        col,
        a,
        b,
        picture,
        sound,
    }
}

fn companion(col: &mut SceneCollection, sound: SourceId, picture: SourceId) {
    let mut hints = BTreeMap::new();
    hints.insert(COMPANION_OF_HINT.to_owned(), picture.get().to_string());
    col.set_source_settings_and_hints(sound, Settings::new(), hints)
        .unwrap();
}

fn item_of(col: &SceneCollection, scene: SceneId, source: SourceId) -> ItemId {
    col.scene(scene)
        .unwrap()
        .items
        .iter()
        .find(|i| i.content == ItemContent::Source(source))
        .unwrap()
        .id
}

fn contents(col: &SceneCollection, scene: SceneId) -> Vec<ItemContent> {
    col.scene(scene)
        .unwrap()
        .items
        .iter()
        .map(|i| i.content)
        .collect()
}

/// Undo, redo and undo again give back exactly `before` and `after`.
fn round_trip(col: &mut SceneCollection, before: &SceneCollection, undo: rbs_scene::Undo) {
    let after = col.clone();
    let redo = col.undo(undo).unwrap();
    assert_eq!(col, before);
    let undo = col.undo(redo).unwrap();
    assert_eq!(*col, after);
    col.undo(undo).unwrap();
    assert_eq!(col, before);
}

#[test]
fn the_companion_leaves_the_scene_with_its_picture_and_other_scenes_stay() {
    let mut f = fixture();
    let before = f.col.clone();
    let b_before = contents(&f.col, f.b);
    let pic = item_of(&f.col, f.a, f.picture);
    let snd = item_of(&f.col, f.a, f.sound);
    let (removed, undo) = f.col.remove_from_scene(pic).unwrap();
    assert!(!removed.source_deleted);
    assert!(removed.deleted_sources.is_empty());
    assert_eq!(removed.removed_items, vec![pic, snd]);
    assert!(contents(&f.col, f.a).is_empty());
    assert_eq!(contents(&f.col, f.b), b_before, "B is untouched");
    round_trip(&mut f.col, &before, undo);
}

#[test]
fn the_last_placement_deletes_the_picture_and_its_companion() {
    let mut f = fixture();
    let pic_a = item_of(&f.col, f.a, f.picture);
    f.col.remove_from_scene(pic_a).unwrap();
    let before = f.col.clone();
    let pic_b = item_of(&f.col, f.b, f.picture);
    let snd_b = item_of(&f.col, f.b, f.sound);
    let (removed, undo) = f.col.remove_from_scene(pic_b).unwrap();
    assert!(removed.source_deleted);
    assert_eq!(removed.deleted_sources, vec![f.sound, f.picture]);
    assert_eq!(removed.removed_items, vec![pic_b, snd_b]);
    assert!(f.col.source(f.picture).is_none() && f.col.source(f.sound).is_none());
    round_trip(&mut f.col, &before, undo);
}

#[test]
fn a_second_item_of_the_picture_in_the_scene_keeps_the_companion() {
    let mut f = fixture();
    let (second, _) = f
        .col
        .add_item(f.a, ItemContent::Source(f.picture), full(), None)
        .unwrap();
    f.col.set_item_visible(second, false).unwrap();
    let pic = item_of(&f.col, f.a, f.picture);
    let (removed, _) = f.col.remove_from_scene(pic).unwrap();
    assert_eq!(
        removed.removed_items,
        vec![pic],
        "a hidden item still draws it"
    );
    assert!(contents(&f.col, f.a).contains(&ItemContent::Source(f.sound)));
}

#[test]
fn a_picture_in_another_scene_keeps_its_companion_there() {
    let mut f = fixture();
    let (n, _) = f.col.add_scene("Nested", SceneScope::Shared).unwrap();
    let (nested_pic, _) = f
        .col
        .add_item(n, ItemContent::Source(f.picture), full(), None)
        .unwrap();
    let pic = item_of(&f.col, f.a, f.picture);
    let sound = item_of(&f.col, f.a, f.sound);
    let (removed, _) = f.col.remove_from_scene(pic).unwrap();
    assert_eq!(removed.removed_items, vec![pic, sound]);
    let (removed, _) = f.col.remove_from_scene(nested_pic).unwrap();
    assert_eq!(removed.removed_items, vec![nested_pic]);
    assert!(contents(&f.col, f.b).contains(&ItemContent::Source(f.sound)));
}

#[test]
fn a_companion_in_another_scene_stays() {
    let mut f = fixture();
    let (n, _) = f.col.add_scene("Nested", SceneScope::Shared).unwrap();
    let (nested_snd, _) = f
        .col
        .add_item(n, ItemContent::Source(f.sound), full(), None)
        .unwrap();
    let pic = item_of(&f.col, f.a, f.picture);
    let (removed, _) = f.col.remove_from_scene(pic).unwrap();
    assert!(!removed.removed_items.contains(&nested_snd));
    assert!(f.col.item(nested_snd).is_some());
}

#[test]
fn a_companion_placed_only_beside_the_removed_picture_is_deleted() {
    let mut f = fixture();
    // B keeps the picture but not the sound.
    let snd_b = item_of(&f.col, f.b, f.sound);
    f.col.remove_item(snd_b).unwrap();
    let before = f.col.clone();
    let pic = item_of(&f.col, f.a, f.picture);
    let snd = item_of(&f.col, f.a, f.sound);
    let (removed, undo) = f.col.remove_from_scene(pic).unwrap();
    assert!(!removed.source_deleted);
    assert_eq!(removed.deleted_sources, vec![f.sound]);
    assert_eq!(removed.removed_items, vec![pic, snd]);
    assert!(f.col.source(f.sound).is_none());
    assert!(f.col.source(f.picture).is_some());
    round_trip(&mut f.col, &before, undo);
}

#[test]
fn two_companions_and_two_items_of_one_go_together() {
    let mut f = fixture();
    let (cam_mic, _) = f
        .col
        .add_source("Cam mic", ty("audio-input"), Settings::new())
        .unwrap();
    companion(&mut f.col, cam_mic, f.picture);
    f.col
        .add_item(f.a, ItemContent::Source(cam_mic), full(), None)
        .unwrap();
    f.col
        .add_item(f.a, ItemContent::Source(f.sound), full(), None)
        .unwrap();
    let before = f.col.clone();
    let pic = item_of(&f.col, f.a, f.picture);
    let (removed, undo) = f.col.remove_from_scene(pic).unwrap();
    assert_eq!(removed.removed_items.len(), 4);
    assert_eq!(removed.deleted_sources, vec![cam_mic], "placed only in A");
    assert!(contents(&f.col, f.a).is_empty());
    round_trip(&mut f.col, &before, undo);
}

#[test]
fn own_levels_are_kept_for_a_removed_companion_and_restored_for_a_deleted_one() {
    let mut f = fixture();
    let mut levels = BTreeMap::new();
    let level = SceneLevel::new(Some(0.5), Some(false));
    levels.insert(f.sound, level);
    levels.insert(f.picture, level);
    f.col
        .set_scene_own_levels(f.a, SceneAudio::new(levels))
        .unwrap();
    let before = f.col.clone();
    let pic = item_of(&f.col, f.a, f.picture);
    let (_, undo) = f.col.remove_from_scene(pic).unwrap();
    let audio = f.col.scene(f.a).unwrap().audio.clone().unwrap();
    assert_eq!(audio.levels.get(&f.sound), Some(&level));
    round_trip(&mut f.col, &before, undo);
}

#[test]
fn a_companion_removed_on_its_own_goes_alone() {
    let mut f = fixture();
    let snd = item_of(&f.col, f.a, f.sound);
    let (removed, _) = f.col.remove_from_scene(snd).unwrap();
    assert_eq!(removed.removed_items, vec![snd]);
    assert!(contents(&f.col, f.a).contains(&ItemContent::Source(f.picture)));
}

#[test]
fn remove_item_still_removes_one_item() {
    let mut f = fixture();
    let pic = item_of(&f.col, f.a, f.picture);
    f.col.remove_item(pic).unwrap();
    assert_eq!(contents(&f.col, f.a), vec![ItemContent::Source(f.sound)]);
}

#[test]
fn a_global_picture_takes_its_companion_items_in_the_global_scene() {
    let mut f = fixture();
    let canvas = f.col.canvases().next().unwrap().id;
    let (g, _) = f
        .col
        .add_scene("Globals", SceneScope::Canvas(canvas))
        .unwrap();
    f.col.set_globals(canvas, Some(g)).unwrap();
    let (gpic, _) = f
        .col
        .add_item(g, ItemContent::Source(f.picture), full(), None)
        .unwrap();
    let (gsnd, _) = f
        .col
        .add_item(g, ItemContent::Source(f.sound), full(), None)
        .unwrap();
    let before = f.col.clone();
    // Still placed in A and B: only the global scene's items go.
    let (removed, undo) = f.col.remove_from_scene(gpic).unwrap();
    assert_eq!(removed.removed_items, vec![gpic, gsnd]);
    assert!(removed.deleted_sources.is_empty());
    assert!(contents(&f.col, g).is_empty());
    assert_eq!(contents(&f.col, f.a).len(), 2);
    round_trip(&mut f.col, &before, undo);
}

// Removing a scene deletes the sources it leaves placed nowhere (ADR-0260).

use rbs_scene::model::SettingValue;

fn source(col: &mut SceneCollection, name: &str, kind: &str) -> SourceId {
    col.add_source(name, ty(kind), Settings::new()).unwrap().0
}

fn place(col: &mut SceneCollection, scene: SceneId, source: SourceId) {
    col.add_item(scene, ItemContent::Source(source), full(), None)
        .unwrap();
}

/// Scenes A and B on a canvas that shows A: a window only in A, a camera in both, and a
/// leftover placed nowhere from before.
struct Scenes {
    col: SceneCollection,
    a: SceneId,
    b: SceneId,
    window: SourceId,
    camera: SourceId,
    leftover: SourceId,
}

fn scenes() -> Scenes {
    let mut col = SceneCollection::new();
    let (canvas, _) = col
        .add_canvas("Main", Size::new(1920, 1080), FrameRate::FPS_60)
        .unwrap();
    let (a, _) = col.add_scene("A", SceneScope::Shared).unwrap();
    let (b, _) = col.add_scene("B", SceneScope::Shared).unwrap();
    let window = source(&mut col, "Window", "window-capture");
    let camera = source(&mut col, "Camera", "camera");
    let leftover = source(&mut col, "Old window", "window-capture");
    place(&mut col, a, window);
    place(&mut col, a, camera);
    place(&mut col, b, camera);
    col.set_program(canvas, Some(a)).unwrap();
    Scenes {
        col,
        a,
        b,
        window,
        camera,
        leftover,
    }
}

#[test]
fn removing_a_scene_deletes_only_what_it_leaves_placed_nowhere() {
    let mut s = scenes();
    let before = s.col.clone();
    let (removed, undo) = s.col.remove_scene(s.a, &[]).unwrap();
    assert_eq!(removed.deleted_sources, vec![s.window]);
    assert!(removed.source_deleted);
    assert!(removed.removed_items.is_empty());
    assert!(s.col.source(s.window).is_none());
    assert!(s.col.source(s.camera).is_some(), "placed in B, kept");
    assert!(
        s.col.source(s.leftover).is_some(),
        "an older leftover is kept"
    );
    assert!(s.col.scene(s.b).is_some());
    round_trip(&mut s.col, &before, undo);
}

#[test]
fn removing_a_scene_keeps_what_the_host_names() {
    let mut s = scenes();
    let keep = [s.window];
    let (removed, _) = s.col.remove_scene(s.a, &keep).unwrap();
    assert!(removed.deleted_sources.is_empty());
    assert!(s.col.source(s.window).is_some());
}

#[test]
fn removing_a_scene_takes_a_deleted_pictures_companions_everywhere() {
    let mut s = scenes();
    let sound = source(&mut s.col, "Window sound", "audio-input");
    companion(&mut s.col, sound, s.window);
    place(&mut s.col, s.a, sound);
    place(&mut s.col, s.b, sound);
    let sound_in_b = item_of(&s.col, s.b, sound);
    // A second companion already placed nowhere goes with its picture (decision 4).
    let quiet = source(&mut s.col, "Window sound 2", "audio-input");
    companion(&mut s.col, quiet, s.window);
    let before = s.col.clone();
    let (removed, undo) = s.col.remove_scene(s.a, &[]).unwrap();
    let mut want = vec![s.window, sound, quiet];
    want.sort_unstable();
    assert_eq!(removed.deleted_sources, want);
    assert_eq!(removed.removed_items, vec![sound_in_b]);
    assert_eq!(contents(&s.col, s.b), vec![ItemContent::Source(s.camera)]);
    round_trip(&mut s.col, &before, undo);
}

#[test]
fn a_kept_pictures_companion_placed_only_in_the_scene_is_deleted_unless_kept() {
    let mut s = scenes();
    let sound = source(&mut s.col, "Camera sound", "audio-input");
    companion(&mut s.col, sound, s.camera);
    place(&mut s.col, s.a, sound);
    let mut col = s.col.clone();
    let (removed, undo) = col.remove_scene(s.a, &[]).unwrap();
    assert_eq!(removed.deleted_sources, vec![s.window, sound]);
    assert!(col.source(s.camera).is_some(), "the picture is placed in B");
    round_trip(&mut col, &s.col, undo);
    // The held program copy still hears it: the host keeps it.
    let (removed, _) = s.col.remove_scene(s.a, &[sound]).unwrap();
    assert_eq!(removed.deleted_sources, vec![s.window]);
    assert!(s.col.source(sound).is_some());
}

#[test]
fn a_picture_with_a_kept_companion_is_kept() {
    let mut s = scenes();
    let sound = source(&mut s.col, "Window sound", "audio-input");
    companion(&mut s.col, sound, s.window);
    place(&mut s.col, s.a, sound);
    let (removed, _) = s.col.remove_scene(s.a, &[sound]).unwrap();
    assert!(removed.deleted_sources.is_empty(), "{removed:?}");
    assert!(s.col.source(s.window).is_some());
}

#[test]
fn undo_of_a_scene_removal_brings_back_a_filter_key_that_names_a_deleted_source() {
    let mut s = scenes();
    let mut key = Settings::new();
    key.insert(
        "key_source".to_owned(),
        SettingValue::Int(i64::from(s.window.get())),
    );
    let (filter, _) = s
        .col
        .add_filter(s.camera, NodeTypeId::new("org.rbs.filter.ducker"), key)
        .unwrap();
    let before = s.col.clone();
    let (_, undo) = s.col.remove_scene(s.a, &[]).unwrap();
    assert!(s.col.source(s.window).is_none());
    s.col.undo(undo).unwrap();
    assert_eq!(s.col, before);
    let camera = s.col.source(s.camera).unwrap();
    let kept = camera.filters.iter().find(|f| f.id == filter).unwrap();
    assert_eq!(
        kept.settings.get("key_source"),
        Some(&SettingValue::Int(i64::from(s.window.get()))),
        "the key names the restored source again"
    );
}
