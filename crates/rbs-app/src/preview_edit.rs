//! Selecting, moving, resizing and cropping sources on the picture panel (ADR-0048,
//! ADR-0058): the pointer and keys become source boxes or crops, sent to the studio one
//! at a time, and the selection becomes marks. The geometry is `rbs_ui::transform`; this keeps the state of one drag
//! and of the boxes on their way to the studio.
//!
//! UI thread only. Coordinates are the panel's, in logical pixels.

use rbs_ui::align::{self, Hit, Snap};
use rbs_ui::group_transform;
use rbs_ui::layout::Rect;
use rbs_ui::transform::{
    self, Drag, DragKeys, Grip, MAX_MARKS, MAX_PLACEHOLDERS, Mark, SNAP_DISTANCE, SourceBox,
    Viewport,
};

/// A source with a picture as the panel sees it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placed {
    /// Its id.
    pub id: i32,
    /// Its box on the canvas.
    pub at: SourceBox,
    /// Source pixels cut from the left, top, right and bottom by the item's own crop.
    pub crop: [u32; 4],
    /// The same edges cut by the source's region (ADR-0204), all zero without one.
    /// The box shows the wider of the two on each edge.
    pub region: [u32; 4],
    /// Its picture's size in pixels, once known (a crop drag needs it).
    pub picture: Option<(u32, u32)>,
}

/// A drag of several selected sources as one: they move or scale together inside the
/// box that covers them all (multi-selection).
#[derive(Debug, Clone, PartialEq)]
struct GroupDrag {
    /// Each source and its box when the drag started.
    starts: Vec<(i32, SourceBox)>,
    /// The covering rectangle when the drag started.
    from: Rect,
    /// The drag of the covering box.
    drag: Drag,
}

/// What goes to the studio for one source.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Edit {
    /// A new box.
    Box(SourceBox),
    /// A new crop (left, top, right, bottom), keeping the scale.
    Crop([u32; 4]),
}

/// A crop drag's start: the item crop, the source region and the picture's size.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Cropping {
    crop: [u32; 4],
    region: [u32; 4],
    picture: (u32, u32),
}

impl Cropping {
    /// What the box shows now: the wider of region and crop on each edge.
    fn shown(&self) -> [u32; 4] {
        std::array::from_fn(|i| self.crop[i].max(self.region[i]))
    }

    /// The item crop for a drag result `merged` (region and crop merged). An edge
    /// the drag left at or inside the region keeps the item's own value when that is
    /// inside the region too, else it is uncut (0): the region is not copied into the
    /// item crop, so clearing the region later shows what the item crop says.
    fn item_crop(&self, merged: [u32; 4]) -> [u32; 4] {
        std::array::from_fn(|i| {
            if merged[i] > self.region[i] {
                merged[i]
            } else if self.crop[i] <= self.region[i] {
                self.crop[i]
            } else {
                0
            }
        })
    }
}

/// What a pointer or key event asks of the studio.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Effect {
    /// Nothing for the studio.
    None,
    /// Select this source (-1: none).
    Select(i32),
    /// Send this box for this source, as request `seq`; the studio answers it with the
    /// same `seq` whether or not anything changed. The last number is the gesture: the
    /// boxes of one drag share one, so they are one undo step; 0 for a box of its own
    /// (arrow keys).
    Send(u64, i32, SourceBox, u64),
    /// Send this crop for this source, as request `seq`, like [`Effect::Send`].
    SendCrop(u64, i32, [u32; 4], u64),
}

/// The editing state of the picture panel.
#[derive(Debug, Default)]
pub struct PreviewEdit {
    panel: [f32; 2],
    /// The picture's zoom and pan (ADR-0228).
    zoom: rbs_ui::transform::Zoom,
    drag: Option<(i32, Drag, Option<Cropping>)>,
    /// A drag of several sources together, instead of `drag`.
    group: Option<GroupDrag>,
    keys: DragKeys,
    /// The boxes of the other visible sources a drag may align to (canvas pixels, turned
    /// ones as their bounds), with their ids; set by the studio before a press.
    targets: Vec<(i32, Rect)>,
    /// `targets` without the dragged sources, frozen when the drag starts (ADR-0232).
    frozen: Vec<Rect>,
    /// The lines and sizes the dragged box shares with its targets right now.
    hit: Hit,
    /// Alignment to other sources is off (the canvas snap stays).
    no_align: bool,
    /// Boxes shown for sources while the studio has not caught up with them (one per
    /// source).
    live: Vec<(i32, SourceBox)>,
    /// The request with the studio, if any.
    in_flight: Option<(u64, i32)>,
    /// The newest edit per source waiting for the one in flight, oldest source first,
    /// with its gesture.
    waiting: Vec<(i32, Edit, u64)>,
    next_seq: u64,
    /// The current drag's gesture number (see [`Effect::Send`]).
    gesture: u64,
    next_gesture: u64,
}

impl PreviewEdit {
    /// The panel's size (from the layout, or from the last press).
    pub fn set_panel(&mut self, w: f32, h: f32) {
        self.panel = [w, h];
    }

    /// Sets the picture's zoom and pan.
    pub fn set_zoom(&mut self, zoom: rbs_ui::transform::Zoom) {
        self.zoom = zoom;
    }

    /// The panel's size as last set.
    pub fn panel(&self) -> [f32; 2] {
        self.panel
    }

    /// Forgets every drag and every box on its way (the studio stopped or started: no
    /// answer will come for what was sent).
    pub fn reset(&mut self) {
        self.drag = None;
        self.group = None;
        self.live.clear();
        self.in_flight = None;
        self.waiting.clear();
    }

    /// The boxes a drag that starts next may align to (ADR-0232).
    pub fn set_targets(&mut self, targets: Vec<(i32, Rect)>) {
        self.targets = targets;
    }

    /// Turns alignment to other sources off or on.
    pub fn set_no_align(&mut self, off: bool) {
        self.no_align = off;
    }

    /// Freezes the targets for a drag of `ids`: nothing runs per pointer event but a loop.
    fn freeze(&mut self, ids: &[i32]) {
        self.frozen.clear();
        self.hit = Hit::default();
        if !self.no_align {
            self.frozen.extend(
                self.targets
                    .iter()
                    .filter(|(id, _)| !ids.contains(id))
                    .map(|(_, r)| *r),
            );
        }
    }

    /// The alignment lines of the drag now, as marks over the picture; nothing while no
    /// drag aligns to anything.
    pub fn align_marks(&self, canvas: [f32; 2], out: &mut Vec<Mark>) {
        if !self.hit.is_empty() {
            align::marks(&self.view(canvas), &self.hit, out);
        }
    }

    fn view(&self, canvas: [f32; 2]) -> Viewport {
        Viewport {
            area: Rect::sized(self.panel[0], self.panel[1]),
            canvas,
            zoom: self.zoom,
        }
    }

    fn live_of(&self, id: i32) -> Option<SourceBox> {
        self.live.iter().find(|(i, _)| *i == id).map(|(_, b)| *b)
    }

    fn set_live(&mut self, id: i32, b: SourceBox) {
        match self.live.iter_mut().find(|(i, _)| *i == id) {
            Some(l) => l.1 = b,
            None => self.live.push((id, b)),
        }
    }

    /// The box to show for `p`: the one being dragged or sent, else the studio's.
    fn current(&self, p: &Placed) -> SourceBox {
        self.live_of(p.id).unwrap_or(p.at)
    }

    /// A press at `point`: a handle or the inside of the selected source starts a drag
    /// of it; elsewhere the topmost source under the pointer is selected and dragged;
    /// outside every source the selection clears. `placed` is bottom first.
    pub fn press(
        &mut self,
        point: [f32; 2],
        canvas: [f32; 2],
        placed: &[Placed],
        selected: i32,
        keys: DragKeys,
    ) -> Effect {
        let view = self.view(canvas);
        let Some(at) = view.to_canvas(point) else {
            return Effect::None;
        };
        self.keys = keys;
        // A source above the selected one that covers the point wins over the selected
        // source's inside; only its handles keep priority.
        let boxes: Vec<SourceBox> = placed.iter().map(|p| self.current(p)).collect();
        let above = transform::topmost_at(&view, &boxes, point)
            .and_then(|i| placed.get(i))
            .filter(|p| p.id != selected);
        if let Some(p) = placed.iter().find(|p| p.id == selected) {
            let b = self.current(p);
            let grip = transform::grip_at(&view, &b, point)
                .filter(|g| above.is_none() || matches!(g, Grip::Handle(_)));
            if let Some(grip) = grip {
                // Alt on a handle crops, once the picture's size is known.
                let cropping = match (grip, p.picture) {
                    // A turned box resizes instead: its crop is measured on the canvas axes.
                    (Grip::Handle(_), Some(picture)) if keys.crop && !b.is_turned() => {
                        Some(Cropping {
                            crop: p.crop,
                            region: p.region,
                            picture,
                        })
                    }
                    _ => None,
                };
                if cropping.is_some() {
                    // Each edge on its own: corners keep no aspect ratio.
                    self.keys.free = true;
                }
                self.freeze(&[p.id]);
                self.drag = Some((p.id, Drag::new(grip, at, b), cropping));
                self.new_gesture();
                return Effect::None;
            }
        }
        match above
            .or_else(|| transform::topmost_at(&view, &boxes, point).and_then(|i| placed.get(i)))
        {
            Some(p) => {
                self.freeze(&[p.id]);
                self.drag = Some((p.id, Drag::new(Grip::Move, at, self.current(p)), None));
                self.new_gesture();
                Effect::Select(p.id)
            }
            None => {
                self.drag = None;
                Effect::Select(-1)
            }
        }
    }

    /// A press while several sources are selected (`ids`, two or more): a handle of the
    /// box that covers them, or inside it, starts moving or scaling all of them
    /// together. `None` when the press is elsewhere: the caller handles it as a press
    /// on one source, which ends the multi-selection.
    pub fn press_group(
        &mut self,
        point: [f32; 2],
        canvas: [f32; 2],
        placed: &[Placed],
        ids: &[i32],
        keys: DragKeys,
    ) -> Option<Effect> {
        let view = self.view(canvas);
        let at = view.to_canvas(point)?;
        let starts: Vec<(i32, SourceBox)> = placed
            .iter()
            .filter(|p| ids.contains(&p.id))
            .map(|p| (p.id, self.current(p)))
            .collect();
        if starts.len() < 2 {
            return None;
        }
        let boxes: Vec<SourceBox> = starts.iter().map(|s| s.1).collect();
        let from = group_transform::union(&boxes)?;
        let cover = SourceBox::new([from.x, from.y], [from.w, from.h]);
        let grip = transform::grip_at(&view, &cover, point)?;
        self.keys = keys;
        // Alt-crop is for one source; a group scales.
        self.keys.crop = false;
        self.drag = None;
        self.freeze(ids);
        self.group = Some(GroupDrag {
            starts,
            from,
            drag: Drag::new(grip, at, cover),
        });
        self.new_gesture();
        Some(Effect::None)
    }

    fn group_drag_to(&mut self, point: [f32; 2], canvas: [f32; 2]) -> Effect {
        let view = self.view(canvas);
        let (Some(g), Some(at)) = (self.group.as_ref(), view.to_canvas(point)) else {
            return Effect::None;
        };
        let scale = view.scale();
        let snap = if scale > 0.0 {
            SNAP_DISTANCE / scale
        } else {
            0.0
        };
        let aligned = Snap {
            canvas,
            dist: snap,
            targets: &self.frozen,
        };
        let (cover, hit) = g.drag.update_aligned(at, &aligned, self.keys);
        let cover = cover.visual();
        self.hit = hit;
        let sources: Vec<SourceBox> = g.starts.iter().map(|s| s.1).collect();
        let moved = group_transform::scaled(&sources, g.from, cover);
        let ids: Vec<i32> = g.starts.iter().map(|s| s.0).collect();
        let starts = g.starts.clone();
        let mut first = Effect::None;
        for ((id, b), (_, from)) in ids.iter().zip(moved).zip(starts) {
            if self.live_of(*id).unwrap_or(from) == b {
                continue;
            }
            self.set_live(*id, b);
            let e = self.send(*id, Edit::Box(b), self.gesture);
            if first == Effect::None {
                first = e;
            }
        }
        first
    }

    /// Arrow keys with several sources selected: all move by `dx`, `dy`, as one undo
    /// step. The first box goes now; the rest follow as the studio answers.
    pub fn nudge_group(&mut self, placed: &[Placed], ids: &[i32], dx: f32, dy: f32) -> Effect {
        self.new_gesture();
        let mut first = Effect::None;
        for p in placed.iter().filter(|p| ids.contains(&p.id)) {
            let b = self.current(p).nudged(dx, dy);
            self.set_live(p.id, b);
            let e = self.send(p.id, Edit::Box(b), self.gesture);
            if first == Effect::None {
                first = e;
            }
        }
        first
    }

    /// The marks of several selected sources: one covering box with handles, and an
    /// outline for each of the first [`MAX_PLACEHOLDERS`] sources inside it.
    pub fn group_marks(
        &self,
        canvas: [f32; 2],
        placed: &[Placed],
        ids: &[i32],
        out: &mut Vec<Mark>,
    ) {
        out.clear();
        let view = self.view(canvas);
        let boxes: Vec<SourceBox> = placed
            .iter()
            .filter(|p| ids.contains(&p.id))
            .map(|p| self.current(p))
            .collect();
        let Some(u) = group_transform::union(&boxes) else {
            return;
        };
        out.reserve(MAX_MARKS + 4 * MAX_PLACEHOLDERS);
        transform::marks(&view, &SourceBox::new([u.x, u.y], [u.w, u.h]), true, out);
        for b in boxes.iter().take(MAX_PLACEHOLDERS) {
            transform::placeholder_marks(&view, b, out);
        }
    }

    /// The topmost source whose picture is under `point` (a right-click: nothing is
    /// pressed or dragged).
    pub fn source_at(&self, point: [f32; 2], canvas: [f32; 2], placed: &[Placed]) -> Option<i32> {
        let view = self.view(canvas);
        view.to_canvas(point)?;
        let boxes: Vec<SourceBox> = placed.iter().map(|p| self.current(p)).collect();
        transform::topmost_at(&view, &boxes, point)
            .and_then(|i| placed.get(i))
            .map(|p| p.id)
    }

    /// The pointer moved to `point` with the button down.
    pub fn drag_to(&mut self, point: [f32; 2], canvas: [f32; 2]) -> Effect {
        let view = self.view(canvas);
        if self.group.is_some() {
            return self.group_drag_to(point, canvas);
        }
        let (Some((id, drag, cropping)), Some(at)) = (self.drag, view.to_canvas(point)) else {
            return Effect::None;
        };
        let scale = view.scale();
        let snap = if scale > 0.0 {
            SNAP_DISTANCE / scale
        } else {
            0.0
        };
        // A crop drag keeps to the canvas: its edges are the picture's, not a box's.
        let targets: &[Rect] = if cropping.is_some() {
            &[]
        } else {
            &self.frozen
        };
        let aligned = Snap {
            canvas,
            dist: snap,
            targets,
        };
        let (b, hit) = drag.update_aligned(at, &aligned, self.keys);
        self.hit = hit;
        let (b, edit) = match cropping {
            None => (b, Edit::Box(b)),
            Some(c) => {
                match transform::crop_for_floor(drag.from(), c.shown(), c.region, c.picture, b) {
                    Some((merged, shown)) => (shown, Edit::Crop(c.item_crop(merged))),
                    None => return Effect::None,
                }
            }
        };
        if self.live_of(id).unwrap_or(drag.from()) == b {
            return Effect::None;
        }
        self.set_live(id, b);
        self.send(id, edit, self.gesture)
    }

    fn new_gesture(&mut self) {
        self.next_gesture += 1;
        // Marked as the window's, so a client's drag never joins it (ADR-0164).
        self.gesture = rbs_app::studio_host::WINDOW_GESTURE | self.next_gesture;
    }

    /// The button went up or the press was cancelled: the drag ends (its last box is
    /// already on its way).
    pub fn release(&mut self) {
        self.hit = Hit::default();
        self.frozen.clear();
        if self.group.take().is_some() {
            let waiting = &self.waiting;
            let flight = self.in_flight;
            self.live.retain(|(i, _)| {
                waiting.iter().any(|(w, ..)| w == i) || flight.is_some_and(|(_, f)| f == *i)
            });
        }
        if let Some((id, ..)) = self.drag.take() {
            // Nothing more on its way for it: the studio's box shows again (it is the
            // drag's last box, or what an undo made of it since).
            let busy = self.in_flight.is_some_and(|(_, i)| i == id)
                || self.waiting.iter().any(|(w, ..)| *w == id);
            if !busy {
                self.live.retain(|(i, _)| *i != id);
            }
        }
    }

    /// Arrow keys: the selected source moves by `dx`, `dy` canvas pixels.
    pub fn nudge(&mut self, placed: &[Placed], selected: i32, dx: f32, dy: f32) -> Effect {
        let Some(p) = placed.iter().find(|p| p.id == selected) else {
            return Effect::None;
        };
        let b = self.current(p).nudged(dx, dy);
        self.set_live(p.id, b);
        self.send(p.id, Edit::Box(b), 0)
    }

    /// At most one edit is with the studio; newer ones wait, the newest per source.
    fn send(&mut self, id: i32, edit: Edit, gesture: u64) -> Effect {
        if self.in_flight.is_some() {
            match self.waiting.iter_mut().find(|(i, ..)| *i == id) {
                Some(w) => {
                    w.1 = edit;
                    w.2 = gesture;
                }
                None => self.waiting.push((id, edit, gesture)),
            }
            return Effect::None;
        }
        self.next_seq += 1;
        self.in_flight = Some((self.next_seq, id));
        match edit {
            Edit::Box(b) => Effect::Send(self.next_seq, id, b, gesture),
            Edit::Crop(c) => Effect::SendCrop(self.next_seq, id, c, gesture),
        }
    }

    /// The studio answered request `seq` (`ok`: it took the box or found it unchanged;
    /// else it refused it). Answers to other requests are ignored. The next waiting box
    /// goes; a source with nothing more on its way shows the studio's box again, unless
    /// it is being dragged. A refused box drops what waits for that source.
    pub fn answered(&mut self, seq: u64, ok: bool) -> Effect {
        let Some((sent, id)) = self.in_flight else {
            return Effect::None;
        };
        if sent != seq {
            return Effect::None;
        }
        self.in_flight = None;
        if !ok {
            self.waiting.retain(|(i, ..)| *i != id);
        }
        let dragged = self.drag.map(|(d, ..)| d);
        let waiting = &self.waiting;
        let group = &self.group;
        self.live.retain(|(i, _)| {
            Some(*i) == dragged
                || group
                    .as_ref()
                    .is_some_and(|g| g.starts.iter().any(|(s, _)| s == i))
                || waiting.iter().any(|(w, ..)| w == i)
        });
        if self.waiting.is_empty() {
            return Effect::None;
        }
        let (id, edit, gesture) = self.waiting.remove(0);
        self.send(id, edit, gesture)
    }

    /// The selection of `selected` as marks in panel coordinates, written into `out`.
    pub fn marks(&self, canvas: [f32; 2], placed: &[Placed], selected: i32, out: &mut Vec<Mark>) {
        out.clear();
        out.reserve(MAX_MARKS + 4 * MAX_PLACEHOLDERS);
        if let Some(p) = placed.iter().find(|p| p.id == selected) {
            transform::marks(&self.view(canvas), &self.current(p), true, out);
        }
    }

    /// Adds the view guides over the canvas picture to `out`.
    pub fn guides(&self, canvas: [f32; 2], guides: transform::Guides, out: &mut Vec<Mark>) {
        transform::guide_marks(&self.view(canvas), guides, out);
    }

    /// Adds placeholder outlines (added to `out`, not cleared) for the sources in
    /// `empty` that draw nothing yet: at most [`MAX_PLACEHOLDERS`], topmost first, the
    /// selection left out because its own outline already shows it.
    pub fn placeholders(
        &self,
        canvas: [f32; 2],
        placed: &[Placed],
        empty: impl Fn(i32) -> bool,
        selected: i32,
        out: &mut Vec<Mark>,
    ) {
        let view = self.view(canvas);
        for p in placed
            .iter()
            .filter(|p| p.id != selected && empty(p.id))
            .take(MAX_PLACEHOLDERS)
        {
            transform::placeholder_marks(&view, &self.current(p), out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CANVAS: [f32; 2] = [1920.0, 1080.0];

    fn edit() -> PreviewEdit {
        let mut e = PreviewEdit::default();
        // Scale 0.5: the 1920 x 1080 canvas fills a 960 x 540 panel.
        e.set_panel(960.0, 540.0);
        e
    }

    fn scene() -> Vec<Placed> {
        vec![
            Placed {
                id: 1,
                at: SourceBox::new([0.0, 0.0], [1920.0, 1080.0]),
                crop: [0; 4],
                region: [0; 4],
                picture: Some((3840, 2160)),
            },
            Placed {
                id: 2,
                at: SourceBox::new([1400.0, 700.0], [480.0, 270.0]),
                crop: [0; 4],
                region: [0; 4],
                picture: None,
            },
        ]
    }

    fn sent(e: Effect) -> (u64, i32, SourceBox) {
        match e {
            Effect::Send(s, i, b, _) => (s, i, b),
            other => panic!("expected a send, got {other:?}"),
        }
    }

    #[test]
    fn a_press_selects_the_topmost_source_and_a_drag_moves_it() {
        let mut e = edit();
        let s = scene();
        // On the camera (top).
        let pick = e.press([800.0, 400.0], CANVAS, &s, -1, DragKeys::default());
        assert_eq!(pick, Effect::Select(2));
        let (_, id, b) = sent(e.drag_to([750.0, 400.0], CANVAS));
        assert_eq!(
            (id, b),
            (2, SourceBox::new([1300.0, 700.0], [480.0, 270.0]))
        );
        // Outside every source: nothing is selected.
        let mut e = edit();
        let only = [s[1]];
        assert_eq!(
            e.press([10.0, 10.0], CANVAS, &only, 2, DragKeys::default()),
            Effect::Select(-1)
        );
    }

    #[test]
    fn a_press_on_a_source_above_the_selected_one_selects_the_upper_one() {
        let mut e = edit();
        let s = scene();
        // Source 1 (the whole canvas, underneath) is selected; the press lands on the
        // camera (2) above it: the camera is picked, not the selected one's inside.
        let pick = e.press([800.0, 400.0], CANVAS, &s, 1, DragKeys::default());
        assert_eq!(pick, Effect::Select(2));
        // Elsewhere inside the selected source, nothing above: it stays and drags.
        let mut e = edit();
        let stay = e.press([100.0, 100.0], CANVAS, &s, 1, DragKeys::default());
        assert_eq!(stay, Effect::None);
    }

    fn gesture_of(e: Effect) -> u64 {
        match e {
            Effect::Send(.., g) => g,
            other => panic!("expected a send, got {other:?}"),
        }
    }

    #[test]
    fn the_boxes_of_one_drag_share_a_gesture_and_keys_have_none() {
        let mut e = edit();
        let s = scene();
        e.press([800.0, 400.0], CANVAS, &s, 2, DragKeys::default());
        let first = e.drag_to([790.0, 400.0], CANVAS);
        let g = gesture_of(first);
        assert_ne!(g, 0);
        let (seq, ..) = sent(first);
        e.drag_to([780.0, 400.0], CANVAS);
        // The waiting box keeps the drag's gesture.
        let next = e.answered(seq, true);
        assert_eq!(gesture_of(next), g);
        let (seq, ..) = sent(next);
        e.release();
        e.answered(seq, true);
        // A new press is a new gesture.
        e.press([700.0, 400.0], CANVAS, &s, 2, DragKeys::default());
        let other = e.drag_to([690.0, 400.0], CANVAS);
        let g2 = gesture_of(other);
        assert!(g2 != 0 && g2 != g);
        let (seq, ..) = sent(other);
        e.release();
        e.answered(seq, true);
        // Arrow keys: each box is its own step.
        assert_eq!(gesture_of(e.nudge(&s, 2, 1.0, 0.0)), 0);
    }

    #[test]
    fn a_release_after_the_last_answer_shows_the_studios_box() {
        let mut e = edit();
        let s = scene();
        e.press([800.0, 400.0], CANVAS, &s, 2, DragKeys::default());
        let (seq, ..) = sent(e.drag_to([790.0, 400.0], CANVAS));
        // Answered while the button is still down: the dragged box stays shown.
        assert_eq!(e.answered(seq, true), Effect::None);
        assert_ne!(e.current(&s[1]), s[1].at);
        // After the release the studio's box shows, so an undo is seen at once.
        e.release();
        assert_eq!(e.current(&s[1]), s[1].at);
    }

    #[test]
    fn one_box_at_a_time_goes_to_the_studio_and_the_newest_waits() {
        let mut e = edit();
        let s = scene();
        e.press([800.0, 400.0], CANVAS, &s, 2, DragKeys::default());
        let (first, _, _) = sent(e.drag_to([790.0, 400.0], CANVAS));
        assert_eq!(e.drag_to([780.0, 400.0], CANVAS), Effect::None);
        assert_eq!(e.drag_to([770.0, 400.0], CANVAS), Effect::None);
        // An answer to something else changes nothing.
        assert_eq!(e.answered(first + 100, true), Effect::None);
        // Only the newest box goes next.
        let (second, id, b) = sent(e.answered(first, true));
        assert_eq!(
            (id, b),
            (2, SourceBox::new([1340.0, 700.0], [480.0, 270.0]))
        );
        e.release();
        assert_eq!(e.answered(second, true), Effect::None);
        // Caught up: the studio's box shows again.
        assert_eq!(e.current(&s[1]), s[1].at);
    }

    #[test]
    fn a_box_the_studio_already_has_is_answered_and_nothing_stays_in_flight() {
        let mut e = edit();
        let s = scene();
        e.press([800.0, 400.0], CANVAS, &s, 2, DragKeys::default());
        let (a, _, box_a) = sent(e.drag_to([790.0, 400.0], CANVAS));
        // Away and back while A is with the studio: A waits again.
        e.drag_to([700.0, 400.0], CANVAS);
        e.drag_to([790.0, 400.0], CANVAS);
        let (again, _, b) = sent(e.answered(a, true));
        assert_eq!(b, box_a);
        // The studio answers the unchanged box too, so the next one goes at once.
        assert_eq!(e.answered(again, true), Effect::None);
        assert!(matches!(
            e.drag_to([600.0, 400.0], CANVAS),
            Effect::Send(..)
        ));
    }

    #[test]
    fn switching_source_keeps_the_first_sources_last_box() {
        let mut e = edit();
        let s = scene();
        let (first, _, _) = sent(e.nudge(&s, 2, 10.0, 0.0));
        e.nudge(&s, 2, 10.0, 0.0);
        e.nudge(&s, 1, 0.0, 5.0);
        let (second, id, b) = sent(e.answered(first, true));
        assert_eq!((id, b.position), (2, [1420.0, 700.0]));
        let (_, id, b) = sent(e.answered(second, true));
        assert_eq!((id, b.position), (1, [0.0, 5.0]));
    }

    #[test]
    fn a_refused_box_drops_what_waits_and_a_reset_forgets_everything() {
        let mut e = edit();
        let s = scene();
        let (seq, _, _) = sent(e.nudge(&s, 2, 10.0, 0.0));
        assert_eq!(e.nudge(&s, 2, 10.0, 0.0), Effect::None);
        assert_eq!(e.answered(seq, false), Effect::None);
        assert_eq!(e.current(&s[1]), s[1].at);
        // A send with no answer (the studio stopped): after a reset the next one goes.
        sent(e.nudge(&s, 2, 10.0, 0.0));
        e.reset();
        assert!(matches!(e.nudge(&s, 2, 10.0, 0.0), Effect::Send(..)));
        assert_eq!(e.nudge(&s, -1, 1.0, 0.0), Effect::None);
    }

    #[test]
    fn marks_follow_the_shown_box() {
        let mut e = edit();
        let s = scene();
        let mut out = Vec::new();
        e.marks(CANVAS, &s, 2, &mut out);
        assert_eq!(out.len(), MAX_MARKS);
        assert_eq!(out[0].rect.x, 700.0);
        e.nudge(&s, 2, 20.0, 0.0);
        e.marks(CANVAS, &s, 2, &mut out);
        assert_eq!(out[0].rect.x, 710.0);
        e.marks(CANVAS, &s, -1, &mut out);
        assert!(out.is_empty());
    }

    #[test]
    fn an_empty_source_gets_a_placeholder_unless_it_is_selected() {
        use rbs_ui::transform::MarkKind;
        let e = edit();
        let s = scene();
        let mut out = Vec::new();
        e.marks(CANVAS, &s, 1, &mut out);
        e.placeholders(CANVAS, &s, |id| id == 2, 1, &mut out);
        assert_eq!(out.len(), MAX_MARKS + 4);
        let sides: Vec<_> = out
            .iter()
            .filter(|m| m.kind == MarkKind::Placeholder)
            .collect();
        assert_eq!(sides.len(), 4);
        assert_eq!(sides[0].rect.x, 700.0, "at source 2, in panel coordinates");
        e.marks(CANVAS, &s, 2, &mut out);
        e.placeholders(CANVAS, &s, |id| id == 2, 2, &mut out);
        assert_eq!(out.len(), MAX_MARKS, "the selection's own outline shows it");
    }

    #[test]
    fn alt_on_a_handle_crops_at_the_picture_scale_and_answers_share_the_flow() {
        let mut e = edit();
        let s = scene();
        let alt = DragKeys {
            crop: true,
            ..DragKeys::default()
        };
        // The display (3840 x 2160 at half size on the canvas): its left edge handle is
        // at panel (0, 270); 100 panel px is 200 canvas px, 400 source px.
        assert_eq!(e.press([0.0, 270.0], CANVAS, &s, 1, alt), Effect::None);
        let Effect::SendCrop(seq, 1, crop, gesture) = e.drag_to([100.0, 270.0], CANVAS) else {
            panic!("expected a crop");
        };
        assert_eq!(crop, [400, 0, 0, 0]);
        assert_ne!(gesture, 0);
        // The marks show the cropped box at once.
        let mut out = Vec::new();
        e.marks(CANVAS, &s, 1, &mut out);
        assert_eq!(out[0].rect.x, 100.0);
        // The next one waits for the answer, then goes with the same gesture.
        assert_eq!(e.drag_to([150.0, 270.0], CANVAS), Effect::None);
        let Effect::SendCrop(_, 1, crop, g) = e.answered(seq, true) else {
            panic!("expected the waiting crop");
        };
        assert_eq!((crop, g), ([600, 0, 0, 0], gesture));
        e.release();

        // Without a known picture size, Alt resizes as before.
        e.reset();
        e.press([700.0, 350.0], CANVAS, &s, 2, alt);
        assert!(matches!(
            e.drag_to([650.0, 350.0], CANVAS),
            Effect::Send(..)
        ));
    }

    /// A display whose source region cuts its left half (ADR-0204): the box shows the
    /// right half only, 1920 source px at 0.5 canvas px each.
    fn region_scene(at_x: f32) -> Vec<Placed> {
        vec![Placed {
            id: 1,
            at: SourceBox::new([at_x, 0.0], [960.0, 1080.0]),
            crop: [0; 4],
            region: [1920, 0, 0, 0],
            picture: Some((3840, 2160)),
        }]
    }

    #[test]
    fn alt_crop_after_a_region_cuts_from_what_the_box_shows() {
        let mut e = edit();
        let s = region_scene(0.0);
        let alt = DragKeys {
            crop: true,
            ..DragKeys::default()
        };
        // 100 panel px is 200 canvas px, which is 400 shown source px: the crop edge
        // lands 400 px inside the region, so 1920 + 400 from the picture's left.
        assert_eq!(e.press([0.0, 270.0], CANVAS, &s, 1, alt), Effect::None);
        let Effect::SendCrop(_, 1, crop, _) = e.drag_to([100.0, 270.0], CANVAS) else {
            panic!("expected a crop");
        };
        assert_eq!(crop, [2320, 0, 0, 0]);
        let mut out = Vec::new();
        e.marks(CANVAS, &s, 1, &mut out);
        assert_eq!(out[0].rect.x, 100.0, "the box follows the pointer");
    }

    #[test]
    fn alt_crop_cannot_uncut_beyond_the_region_and_keeps_the_item_crop_clean() {
        let mut e = edit();
        let s = region_scene(100.0);
        let alt = DragKeys {
            crop: true,
            ..DragKeys::default()
        };
        // Pulling the left edge outward past the region's edge changes nothing: the
        // picture has no more to show there, and the region is not copied into the crop.
        assert_eq!(e.press([50.0, 270.0], CANVAS, &s, 1, alt), Effect::None);
        assert_eq!(e.drag_to([0.0, 270.0], CANVAS), Effect::None);
        // A later inward drag then cuts from the region's edge: the box starts at
        // canvas x 100, so the pointer at panel 100 (canvas 200) is 100 canvas px in.
        let Effect::SendCrop(seq, 1, crop, _) = e.drag_to([100.0, 270.0], CANVAS) else {
            panic!("expected a crop");
        };
        assert_eq!(crop, [2120, 0, 0, 0]);
        // Back to the region's edge: the item crop is uncut, not 1920.
        assert_eq!(e.drag_to([50.0, 270.0], CANVAS), Effect::None, "waits");
        let Effect::SendCrop(_, 1, crop, _) = e.answered(seq, true) else {
            panic!("expected the waiting crop");
        };
        assert_eq!(crop, [0; 4]);
    }

    #[test]
    fn a_group_drag_moves_every_source_as_one_undo_step() {
        let mut e = edit();
        let s = scene();
        let ids = [1, 2];
        // Inside the covering box (it is the whole canvas here), away from the handles.
        assert_eq!(
            e.press_group([480.0, 270.0], CANVAS, &s, &ids, DragKeys::default()),
            Some(Effect::None)
        );
        let first = e.drag_to([440.0, 270.0], CANVAS);
        let (seq, id, _) = sent(first);
        let g = gesture_of(first);
        // The second box waits for the studio's answer and goes with the same gesture.
        let next = e.answered(seq, true);
        let (_, id2, _) = sent(next);
        assert_ne!(id, id2);
        assert_eq!(gesture_of(next), g);
    }

    #[test]
    fn a_press_outside_the_group_is_not_a_group_press() {
        let mut e = edit();
        let s = scene();
        let only = [s[1]];
        assert_eq!(
            e.press_group([10.0, 10.0], CANVAS, &only, &[2, 3], DragKeys::default()),
            None
        );
    }

    #[test]
    fn a_turned_source_is_selected_in_its_turned_shape_and_keeps_its_turn() {
        let mut e = edit();
        let s = vec![Placed {
            id: 1,
            at: SourceBox::new([800.0, 400.0], [400.0, 200.0]).with_rotation(90.0),
            crop: [0; 4],
            region: [0; 4],
            picture: None,
        }];
        // The unturned rectangle's left end is outside the quarter-turned shape.
        let outside = e.press([400.0 + 4.0, 250.0], CANVAS, &s, -1, DragKeys::default());
        assert_eq!(outside, Effect::Select(-1));
        let inside = e.press([500.0, 250.0], CANVAS, &s, -1, DragKeys::default());
        assert_eq!(inside, Effect::Select(1));
        let Effect::Send(_, _, b, _) = e.drag_to([520.0, 250.0], CANVAS) else {
            panic!("a move sends a box");
        };
        assert_eq!(b.rotation, 90.0);
    }

    fn other() -> Vec<(i32, Rect)> {
        vec![
            (
                3,
                Rect {
                    x: 100.0,
                    y: 100.0,
                    w: 300.0,
                    h: 200.0,
                },
            ),
            // The dragged source itself: never a target.
            (
                2,
                Rect {
                    x: 1400.0,
                    y: 700.0,
                    w: 480.0,
                    h: 270.0,
                },
            ),
        ]
    }

    #[test]
    fn a_drag_aligns_to_another_source_and_draws_its_line_until_release() {
        let mut e = edit();
        let s = scene();
        e.set_targets(other());
        e.press([800.0, 400.0], CANVAS, &s, -1, DragKeys::default());
        // The left edge would be 403: 3 canvas px from the other source's right edge.
        let (_, _, b) = sent(e.drag_to([301.5, 400.0], CANVAS));
        assert_eq!(b.position[0], 400.0);
        let mut marks = Vec::new();
        e.align_marks(CANVAS, &mut marks);
        assert!(!marks.is_empty());
        assert!(marks.iter().all(|m| m.kind == transform::MarkKind::Align));
        e.release();
        marks.clear();
        e.align_marks(CANVAS, &mut marks);
        assert!(marks.is_empty());
    }

    #[test]
    fn alignment_off_or_ctrl_leaves_only_the_canvas_snap() {
        let s = scene();
        let mut e = edit();
        e.set_no_align(true);
        e.set_targets(other());
        e.press([800.0, 400.0], CANVAS, &s, -1, DragKeys::default());
        let (_, _, b) = sent(e.drag_to([301.5, 400.0], CANVAS));
        assert_eq!(b.position[0], 403.0);
        let mut marks = Vec::new();
        e.align_marks(CANVAS, &mut marks);
        assert!(marks.is_empty());
        let mut e = edit();
        e.set_targets(other());
        let ctrl = DragKeys {
            no_snap: true,
            ..DragKeys::default()
        };
        e.press([800.0, 400.0], CANVAS, &s, -1, ctrl);
        let (_, _, b) = sent(e.drag_to([301.5, 400.0], CANVAS));
        assert_eq!(b.position[0], 403.0);
    }
}
