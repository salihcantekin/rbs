//! Builds the Scenes panel's `SceneData` rows from the host's `SceneList`: the list's
//! fields, the grid's layout sketch and its remembered picture (ADR-0251).

use rbs_app::studio_host::{SKETCH_SCALE, SketchBox};
use slint::{ModelRc, VecModel};

use super::scene_pictures::ScenePictures;
use super::source_look::source_icon;
use super::*;
use crate::ui::SceneSketchBox;

impl StudioUi {
    pub(super) fn scene_rows(&self, list: &SceneList) -> Vec<SceneData> {
        scene_rows(
            list,
            self.filters.show_inactive_scenes,
            &self.scene_pictures,
        )
    }

    /// The program scene's id, and whether the preview scene may not go to program.
    pub(super) fn push_scene_marks(&self, g: &Globals<'_>) {
        let list = self.scene_list.as_ref();
        g.set_program_scene(list.map_or(-1, |l| l.program.get() as i32));
        g.set_preview_inactive(list.is_some_and(preview_inactive));
    }

    /// A scene's shrunk picture is ready (ADR-0251): kept, and the rows show it. A
    /// picture of a scene removed meanwhile is dropped.
    pub(crate) fn scene_picture_ready(&mut self, scene: u32, picture: slint::Image) {
        let Some(list) = self.scene_list.take() else {
            return;
        };
        if list.scenes.iter().any(|s| s.id.get() == scene) {
            self.scene_pictures.put(scene, picture);
            set_rows(&self.scenes, self.scene_rows(&list));
        }
        self.scene_list = Some(list);
    }
}

/// Whether the preview scene is another scene than the program and inactive: it may
/// not be sent to program (ADR-0195 decision 2).
pub(super) fn preview_inactive(list: &SceneList) -> bool {
    list.preview
        .is_some_and(|p| p != list.program && list.scenes.iter().any(|s| s.id == p && !s.active))
}

/// The rows the Scenes panel lists: every active scene, the inactive ones when they
/// are shown, and always the program and preview scenes.
pub(super) fn scene_rows(
    list: &SceneList,
    show_inactive: bool,
    pictures: &ScenePictures,
) -> Vec<SceneData> {
    let shown = |s: &rbs_app::studio_host::SceneRow| {
        show_inactive || s.active || s.id == list.program || Some(s.id) == list.preview
    };
    list.scenes
        .iter()
        .enumerate()
        .filter(|(_, s)| shown(s))
        .map(|(i, s)| {
            let picture = pictures.get(s.id.get());
            SceneData {
                id: s.id.get() as i32,
                name: s.name.as_str().into(),
                live: s.id == list.program,
                preview: Some(s.id) == list.preview,
                number: i as i32 + 1,
                own_levels: s.own_audio,
                active: s.active,
                transition_kind: s
                    .transition_in
                    .and_then(|t| t.kind)
                    .map_or(-1, |k| TRANSITION_KINDS.index(k)),
                transition_missing: s.transition_in_missing.is_some(),
                transition_ms: s
                    .transition_in
                    .and_then(|t| t.duration_ms)
                    .map_or(-1, |ms| ms as i32),
                sketch: sketch_model(&s.sketch),
                has_picture: picture.is_some(),
                picture: picture.cloned().unwrap_or_default(),
            }
        })
        .collect()
}

/// A scene's sketch boxes as fractions of the canvas, with the Sources row's icon.
fn sketch_model(boxes: &[SketchBox]) -> ModelRc<SceneSketchBox> {
    // Thousandths of the canvas: exact in f32.
    #[allow(clippy::cast_precision_loss)]
    let f = |v: i32| v as f32 / SKETCH_SCALE as f32;
    let rows: Vec<SceneSketchBox> = boxes
        .iter()
        .map(|b| SceneSketchBox {
            x: f(b.x),
            y: f(b.y),
            w: f(b.w),
            h: f(b.h),
            icon: source_icon(b.kind).into(),
        })
        .collect();
    ModelRc::new(VecModel::from(rows))
}
