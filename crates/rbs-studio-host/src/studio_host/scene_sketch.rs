//! A scene's layout sketch for the Scenes grid (ADR-0251 decision 5): the boxes of its
//! visible picture items, so a tile shows the scene's layout before the scene has been
//! shown once. Pure data from the collection: nothing is rendered and no source opens.

use rbs_core::media::Size;
use rbs_scene::model::{CanvasId, ItemContent, Scene, SourceId};

use super::SourceKind;

/// The sketch's coordinates are thousandths of the canvas's layout space, so the row
/// stays `Eq` and a tile of any size scales them.
pub const SKETCH_SCALE: i32 = 1000;

/// One box of a scene's layout sketch: a visible picture item's unrotated box in
/// thousandths of the canvas ([`SKETCH_SCALE`]), clamped to the canvas, and its
/// source's kind for the icon the Sources row shows (`None`: a type this build does
/// not know, or a scene placed in the scene).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SketchBox {
    /// Left edge.
    pub x: i32,
    /// Top edge.
    pub y: i32,
    /// Width.
    pub w: i32,
    /// Height.
    pub h: i32,
    /// The source's kind, for the box's icon.
    pub kind: Option<SourceKind>,
}

/// The sketch of `scene` on `canvas`, bottom item first. `space` is the canvas's
/// layout space (ADR-0110), `source_kind` a source's kind, `None` for a sound-only or
/// missing source (no box). A group's members are drawn as their own boxes (ADR-0182).
pub(super) fn sketch(
    scene: &Scene,
    canvas: CanvasId,
    space: Size,
    source_kind: impl Fn(SourceId) -> Option<Option<SourceKind>>,
) -> Vec<SketchBox> {
    if space.width == 0 || space.height == 0 {
        return Vec::new();
    }
    // Canvas sizes are at most a few thousand pixels: exact in f32.
    #[allow(clippy::cast_precision_loss)]
    let (cw, ch) = (space.width as f32, space.height as f32);
    scene
        .items
        .iter()
        .filter(|item| item.visible)
        .filter_map(|item| {
            let kind = match item.content {
                ItemContent::Source(id) => source_kind(id)?,
                _ => None,
            };
            let l = item.layout_on(canvas);
            // A negative size flips the picture; the box is the same.
            let (x0, x1) = span(l.position[0], l.size[0], cw);
            let (y0, y1) = span(l.position[1], l.size[1], ch);
            (x1 > x0 && y1 > y0).then_some(SketchBox {
                x: x0,
                y: y0,
                w: x1 - x0,
                h: y1 - y0,
                kind,
            })
        })
        .collect()
}

/// One axis of a box in thousandths of `full`, clamped to the canvas.
fn span(start: f32, size: f32, full: f32) -> (i32, i32) {
    let (a, b) = if size < 0.0 {
        (start + size, start)
    } else {
        (start, start + size)
    };
    let to = |v: f32| {
        // Clamped to 0..=SKETCH_SCALE first, so the cast cannot overflow.
        #[allow(clippy::cast_possible_truncation)]
        let p = ((v / full) * SKETCH_SCALE as f32)
            .round()
            .clamp(0.0, SKETCH_SCALE as f32) as i32;
        p
    };
    (to(a), to(b))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rbs_scene::model::{ItemId, Layout, SceneId, SceneItem, SceneScope};

    fn scene(items: Vec<SceneItem>) -> Scene {
        let mut s = Scene::new(SceneId::from_raw(1), "S", SceneScope::Shared);
        s.items = items;
        s
    }

    fn item(id: u32, source: u32, layout: Layout) -> SceneItem {
        SceneItem::new(
            ItemId::from_raw(id),
            ItemContent::Source(SourceId::from_raw(source)),
            layout,
        )
    }

    const HD: Size = Size {
        width: 1920,
        height: 1080,
    };

    #[test]
    fn boxes_come_from_visible_picture_items_bottom_first() {
        let mut hidden = item(3, 30, Layout::new([0.0, 0.0], [960.0, 540.0]));
        hidden.visible = false;
        let s = scene(vec![
            item(1, 10, Layout::new([0.0, 0.0], [1920.0, 1080.0])),
            item(2, 20, Layout::new([960.0, 540.0], [960.0, 540.0])),
            hidden,
            // A sound-only source has no box.
            item(4, 40, Layout::new([0.0, 0.0], [100.0, 100.0])),
        ]);
        let kinds = |id: SourceId| match id.get() {
            10 => Some(Some(SourceKind::Screen)),
            20 => Some(Some(SourceKind::Camera)),
            30 => Some(Some(SourceKind::Image)),
            _ => None,
        };
        let boxes = sketch(&s, CanvasId::from_raw(1), HD, kinds);
        assert_eq!(
            boxes,
            vec![
                SketchBox {
                    x: 0,
                    y: 0,
                    w: 1000,
                    h: 1000,
                    kind: Some(SourceKind::Screen)
                },
                SketchBox {
                    x: 500,
                    y: 500,
                    w: 500,
                    h: 500,
                    kind: Some(SourceKind::Camera)
                },
            ]
        );
    }

    #[test]
    fn flipped_and_off_canvas_boxes_are_clamped_and_empty_ones_dropped() {
        let s = scene(vec![
            // Flipped horizontally: the box runs left from its position.
            item(1, 10, Layout::new([960.0, 0.0], [-480.0, 540.0])),
            // Half off the right edge.
            item(2, 10, Layout::new([1440.0, 0.0], [960.0, 1080.0])),
            // Wholly off the canvas.
            item(3, 10, Layout::new([2000.0, 0.0], [100.0, 100.0])),
        ]);
        let boxes = sketch(&s, CanvasId::from_raw(1), HD, |_| Some(None));
        assert_eq!(
            boxes,
            vec![
                SketchBox {
                    x: 250,
                    y: 0,
                    w: 250,
                    h: 500,
                    kind: None
                },
                SketchBox {
                    x: 750,
                    y: 0,
                    w: 250,
                    h: 1000,
                    kind: None
                },
            ]
        );
    }

    #[test]
    fn a_canvas_override_wins_and_a_zero_space_has_no_sketch() {
        let mut it = item(1, 10, Layout::new([0.0, 0.0], [1920.0, 1080.0]));
        it.overrides.insert(
            CanvasId::from_raw(2),
            Layout::new([0.0, 0.0], [960.0, 1080.0]),
        );
        let s = scene(vec![it]);
        let on_two = sketch(&s, CanvasId::from_raw(2), HD, |_| Some(None));
        assert_eq!(on_two[0].w, 500);
        let none = sketch(
            &s,
            CanvasId::from_raw(1),
            Size {
                width: 0,
                height: 0,
            },
            |_| Some(None),
        );
        assert!(none.is_empty());
    }
}
