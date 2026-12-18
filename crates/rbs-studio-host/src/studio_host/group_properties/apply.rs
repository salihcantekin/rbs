//! `group.get` and `group.apply` (protocol 1.111, ADR-0184, ADR-0193): every check
//! runs on the control thread before any state changes, and a saved change is one
//! undo step; the live Scroll operations act on the studio's run and are not undoable.
//! Routed by `control_api/api_group.rs`.

use rbs_ui::text::Message;
use std::collections::BTreeSet;

use rbs_api::request::{
    ApplyGroup, GetGroup, GroupBounds, GroupMemberState, GroupOperation, GroupRenderFailure,
    GroupRenderFailureReason, GroupRenderRole, GroupRunState, GroupScroll as ApiGroupScroll,
    GroupState,
};
use rbs_api::types::OutputCanvas;
use rbs_record::{GroupFailure, GroupFailureReason, GroupOccurrence};
use rbs_scene::MAX_CANVAS_SIDE;
use rbs_scene::model::{Group, GroupId, GroupScroll, show_for_is_valid};

use super::super::api_convert::{api_show_style, scene_show_style};
use rbs_ui::group_transform;
use rbs_ui::layout::Rect;
use rbs_ui::transform::SourceBox;

use super::super::arrange::drawn_box;
use super::super::*;

/// The most pixels one group Scroll intermediate may have (ADR-0193 decision 4).
const MAX_GROUP_PIXELS: u64 = 8_388_608;

/// A member's current layout on the named canvas.
struct Member {
    id: ItemId,
    layout: Layout,
    own: Option<CanvasId>,
    picture: bool,
    locked: bool,
}

fn crop_refusal(e: CropRefusal) -> Refusal {
    match e {
        CropRefusal::NotFound(t) => Refusal::NotFound(t),
        CropRefusal::Invalid(t) => Refusal::Invalid(t),
        CropRefusal::Conflict(t) => Refusal::Conflict(t),
        CropRefusal::NoPicture | CropRefusal::Failed(_) => Refusal::Failed(e.text()),
    }
}

fn valid(r: Rect) -> Option<Rect> {
    [r.x, r.y, r.w, r.h]
        .iter()
        .all(|v| v.is_finite())
        .then_some(r)
        .filter(|r| r.w > 0.0 && r.h > 0.0)
}

fn bounds(r: Rect) -> GroupBounds {
    GroupBounds {
        x: r.x,
        y: r.y,
        width: r.w,
        height: r.h,
    }
}

fn scene_group_scroll(s: &ApiGroupScroll) -> Result<GroupScroll, Refusal> {
    let scroll = scene_scroll(&api::ItemScroll {
        direction: s.direction,
        speed: s.speed,
        gap: s.gap,
        repeat: s.repeat,
        start: s.start,
        fade: s.fade,
        ramp_ms: s.ramp_ms,
        on_return: api::ScrollReturn::Restart,
    })?;
    Ok(GroupScroll::from_scroll(scroll))
}

/// The studio's failures as `group.get` reports them; an occurrence id is its role
/// and its place among that role's failures.
pub(super) fn api_failures(failures: Vec<GroupFailure>) -> Vec<GroupRenderFailure> {
    let mut seen = BTreeMap::new();
    failures
        .into_iter()
        .map(|f| {
            let role = match f.occurrence {
                GroupOccurrence::Program => GroupRenderRole::Program,
                GroupOccurrence::Preview => GroupRenderRole::Preview,
                GroupOccurrence::Incoming => GroupRenderRole::Incoming,
                GroupOccurrence::Outgoing => GroupRenderRole::Outgoing,
                GroupOccurrence::Hold => GroupRenderRole::Hold,
            };
            let n = seen.entry(f.occurrence).or_insert(0u32);
            *n += 1;
            GroupRenderFailure {
                occurrence: format!("{:?}-{n}", f.occurrence).to_lowercase(),
                role,
                reason: match f.reason {
                    GroupFailureReason::InvalidBounds => GroupRenderFailureReason::InvalidBounds,
                    GroupFailureReason::TooLarge => GroupRenderFailureReason::TooLarge,
                    GroupFailureReason::Capped => GroupRenderFailureReason::Budget,
                    GroupFailureReason::Allocation => GroupRenderFailureReason::Allocation,
                    GroupFailureReason::Render => GroupRenderFailureReason::Render,
                },
            }
        })
        .collect()
}

fn api_group_scroll(s: GroupScroll) -> ApiGroupScroll {
    let a = api_scroll(&s.as_scroll());
    ApiGroupScroll {
        speed: a.speed,
        direction: a.direction,
        gap: a.gap,
        repeat: a.repeat,
        start: a.start,
        fade: a.fade,
        ramp_ms: a.ramp_ms,
    }
}

impl Host {
    /// The group's id and its members, bottom first. `NotFound` for an unknown scene
    /// or group.
    fn group_members(
        &self,
        scene: u32,
        group: u32,
    ) -> Result<(SceneId, GroupId, Vec<ItemId>), Refusal> {
        let scene = SceneId::from_raw(scene);
        self.group_scene(scene)?;
        let group = GroupId::from_raw(group);
        let s = self
            .collection
            .scene(scene)
            .ok_or_else(|| Refusal::NotFound(Message::group_there_scene(scene.get())))?;
        if !s.groups.iter().any(|g| g.id == group) {
            return Err(Refusal::NotFound(Message::group_there_group(group.get())));
        }
        let items = s
            .items
            .iter()
            .filter(|i| i.group == Some(group))
            .map(|i| i.id)
            .collect();
        Ok((scene, group, items))
    }

    fn members_on(&self, items: &[ItemId], on: OutputCanvas) -> Result<Vec<Member>, Refusal> {
        items
            .iter()
            .map(|&id| {
                let (_, item) = self
                    .collection
                    .item(id)
                    .ok_or_else(|| Refusal::NotFound(Message::group_there_item(id.get())))?;
                let (picture, locked) = (self.has_picture(item), item.locked);
                let (_, layout, own) = self.crop_target_on(id, on).map_err(crop_refusal)?;
                Ok(Member {
                    id,
                    layout,
                    own,
                    picture,
                    locked,
                })
            })
            .collect()
    }

    /// The position-and-size union of the picture members, without rotations.
    fn transform_box(members: &[Member]) -> Option<Rect> {
        let boxes: Vec<SourceBox> = members
            .iter()
            .filter(|m| m.picture)
            .map(|m| SourceBox::new(m.layout.position, m.layout.size))
            .collect();
        group_transform::union(&boxes).and_then(valid)
    }

    /// The rotated and flipped picture union: the group Scroll window.
    fn scroll_window(members: &[Member]) -> Option<Rect> {
        let boxes: Vec<SourceBox> = members
            .iter()
            .filter(|m| m.picture)
            .map(|m| drawn_box(m.layout.position, m.layout.size, m.layout.rotation))
            .collect();
        group_transform::union(&boxes).and_then(valid)
    }

    /// `group.get`: the edited scene's group state on one canvas, with its live run
    /// and render failures from the studio.
    pub(in crate::studio_host) fn group_get(&self, p: &GetGroup) -> Result<GroupState, Refusal> {
        let (scene, group, items) = self.group_members(p.scene, p.group)?;
        let canvas = self.edit_canvas(p.canvas)?;
        let found = self
            .collection
            .groups(scene)
            .map_err(|e| Refusal::of(&e))?
            .iter()
            .find(|g| g.id == group)
            .ok_or_else(|| Refusal::NotFound(Message::group_there_group(group.get())))?;
        let members = self.members_on(&items, p.canvas)?;
        let now = self.clock.now();
        let states = items
            .iter()
            .rev()
            .filter_map(|&id| self.collection.item(id))
            .map(|(_, item)| {
                let left = self
                    .studio
                    .cue_remaining_ms(item.id, now)
                    .filter(|ms| *ms > 0);
                GroupMemberState {
                    item: item.id.get(),
                    visible: item.visible,
                    locked: item.locked,
                    show_for_ms: item.show_for_ms,
                    cued: left.is_some(),
                    remaining_ms: left,
                    has_picture: self.has_picture(item),
                }
            })
            .collect();
        Ok(GroupState {
            scene: scene.get(),
            group: group.get(),
            name: found.name.clone(),
            items: items.iter().rev().map(|i| i.get()).collect(),
            members: states,
            canvas: p.canvas,
            bounds: Self::transform_box(&members).map(bounds),
            scroll_bounds: Self::scroll_window(&members).map(bounds),
            scroll: found.scrolls.get(&canvas).copied().map(api_group_scroll),
            run: self
                .studio
                .group_run(scene, group, canvas)
                .map(|r| GroupRunState {
                    id: r.id,
                    paused: r.paused,
                    speed: r.speed as f32,
                }),
            render_failures: api_failures(self.studio.group_render_failures(scene, group, canvas)),
            opacity: found.opacity,
            show_style: found.show_style.as_ref().map(api_show_style),
        })
    }

    /// `group.apply`: one all-or-none group operation. `Ok(false)` when nothing
    /// changed; the caller reconciles the studio after `Ok(true)`.
    pub(in crate::studio_host) fn group_apply(&mut self, p: &ApplyGroup) -> Result<bool, Refusal> {
        if p.operation.is_live() && p.gesture != 0 {
            return Err(Refusal::Invalid(
                Message::group_live_group_action_takes_gesture(),
            ));
        }
        if p.items.is_empty() {
            return Err(Refusal::Invalid(Message::group_name_group_s_members()));
        }
        let wanted: BTreeSet<u32> = p.items.iter().copied().collect();
        if wanted.len() != p.items.len() {
            return Err(Refusal::Invalid(Message::item_item_named_twice()));
        }
        let (scene, group, items) = self.group_members(p.scene, p.group)?;
        if items.iter().map(|i| i.get()).collect::<BTreeSet<_>>() != wanted {
            return Err(Refusal::Conflict(
                Message::group_group_s_members_changed_read(),
            ));
        }
        let canvas = self.edit_canvas(p.canvas)?;
        let name = self.group_name(scene, group)?;
        match &p.operation {
            GroupOperation::SetShowFor { show_for_ms } => {
                if !show_for_is_valid(*show_for_ms) {
                    return Err(Refusal::Invalid(
                        Message::group_show_duration_1_600000_milliseconds(),
                    ));
                }
                if self
                    .member_items(&items)
                    .all(|i| i.show_for_ms == *show_for_ms)
                {
                    return Ok(false);
                }
                let undo = self
                    .collection
                    .set_group_show_for(scene, group, &items, *show_for_ms)
                    .map_err(|e| Refusal::of(&e))?;
                self.edits
                    .history
                    .record(EditKind::ShowFor, &name, p.gesture, vec![undo]);
                Ok(true)
            }
            GroupOperation::Show {} => self.group_show(&items),
            GroupOperation::SetVisible { visible } => {
                self.group_flags(&items, &name, p.gesture, Some(*visible), None)
            }
            GroupOperation::SetLocked { locked } => {
                self.group_flags(&items, &name, p.gesture, None, Some(*locked))
            }
            GroupOperation::SetOpacity { opacity } => {
                if !Group::opacity_is_valid(*opacity) {
                    return Err(Refusal::Invalid(Message::group_opacity_range()));
                }
                if self.group_of(scene, group)?.opacity == *opacity {
                    return Ok(false);
                }
                let undo = self
                    .collection
                    .set_group_opacity(scene, group, &items, *opacity)
                    .map_err(|e| Refusal::of(&e))?;
                self.edits
                    .history
                    .record(EditKind::Opacity, &name, p.gesture, vec![undo]);
                Ok(true)
            }
            GroupOperation::SetShowStyle { show_style } => {
                let style = show_style.as_ref().map(scene_show_style);
                let found = self.group_of(scene, group)?;
                if found.show_style == style {
                    return Ok(false);
                }
                if style.is_some() && !found.scrolls.is_empty() {
                    return Err(Refusal::Conflict(Message::group_style_or_scroll()));
                }
                let undo = self
                    .collection
                    .set_group_show_style(scene, group, &items, style)
                    .map_err(|e| Refusal::of(&e))?;
                self.edits
                    .history
                    .record(EditKind::ShowStyle, &name, p.gesture, vec![undo]);
                Ok(true)
            }
            GroupOperation::Rotate { degrees } if !(-360.0..=360.0).contains(degrees) => {
                Err(Refusal::Invalid(Message::group_rotate_range()))
            }
            GroupOperation::Move { .. }
            | GroupOperation::Resize { .. }
            | GroupOperation::Flip { .. }
            | GroupOperation::Rotate { .. } => {
                self.group_transform(scene, &items, &name, p.canvas, p.gesture, &p.operation)
            }
            GroupOperation::SetScroll { scroll } => {
                if scroll.is_some() && self.group_of(scene, group)?.show_style.is_some() {
                    return Err(Refusal::Conflict(Message::group_style_or_scroll()));
                }
                let Some((draft, undo)) =
                    self.group_scroll_draft(scene, group, &items, p.canvas, scroll.as_ref())?
                else {
                    return Ok(false);
                };
                self.commit_group_scroll(draft, &name, p.gesture, undo)
            }
            GroupOperation::RemoveMembers {} => {
                // The whole group with the companions and sources `item.remove` would
                // take, as one edit and undo step (ADR-0184).
                let mut draft = self.collection.clone();
                let (removed, undo) = draft
                    .remove_group_members(scene, group, &items)
                    .map_err(|e| Refusal::of(&e))?;
                self.collection = draft;
                let kind = if removed.source_deleted {
                    EditKind::Delete
                } else {
                    EditKind::Remove
                };
                self.edits
                    .history
                    .record(kind, &name, p.gesture, vec![undo]);
                Ok(true)
            }
            GroupOperation::ScrollSpeed { speed }
                if !(MIN_SCROLL_SPEED..=MAX_SCROLL_SPEED).contains(speed) =>
            {
                Err(Refusal::Invalid(Message::item_scroll_numbers()))
            }
            GroupOperation::ScrollPause {} => {
                self.group_scroll(scene, group, canvas, ScrollControl::Pause)
            }
            GroupOperation::ScrollResume {} => {
                self.group_scroll(scene, group, canvas, ScrollControl::Resume)
            }
            GroupOperation::ScrollRestart {} => {
                self.group_scroll(scene, group, canvas, ScrollControl::Restart)
            }
            GroupOperation::ScrollSpeed { speed } => self.group_scroll(
                scene,
                group,
                canvas,
                ScrollControl::Speed(f64::from(*speed)),
            ),
        }
    }

    /// A live call on the group's run (ADR-0185): not saved, not undoable. `Ok(true)`
    /// so the caller publishes the views.
    fn group_scroll(
        &mut self,
        scene: SceneId,
        group: GroupId,
        canvas: CanvasId,
        control: ScrollControl,
    ) -> Result<bool, Refusal> {
        match self
            .studio
            .group_scroll_control(scene, group, canvas, control)
        {
            Ok(()) => Ok(true),
            Err(ScrollRefused::NoScroll) => {
                Err(Refusal::Invalid(Message::group_group_has_scroll_canvas()))
            }
            Err(ScrollRefused::NoRun) => {
                Err(Refusal::Conflict(Message::group_group_s_scroll_running()))
            }
        }
    }

    fn member_items<'a>(&'a self, items: &'a [ItemId]) -> impl Iterator<Item = &'a SceneItem> {
        items
            .iter()
            .filter_map(|&id| self.collection.item(id).map(|(_, item)| item))
    }

    /// Show (ADR-0193): every hidden member needs a duration, else nothing starts;
    /// then each member follows the press rule at one clock instant, with the group's
    /// style or else its own (ADR-0252 decision 13, ADR-0272 decision 4).
    fn group_show(&mut self, items: &[ItemId]) -> Result<bool, Refusal> {
        let mut cues = Vec::with_capacity(items.len());
        // The document, not `member_items`, so the studio stays free to borrow.
        let members = items
            .iter()
            .filter_map(|&id| self.collection.item(id).map(|(_, item)| item))
            .filter(|i| !i.visible);
        for item in members {
            match item.show_for_ms {
                Some(ms) if show_for_is_valid(Some(ms)) => {
                    // The group's style when it has one (ADR-0272 decision 4).
                    let style = self.collection.effective_show_style(item.id);
                    cues.push((item.id, ms, style));
                }
                _ => {
                    return Err(Refusal::Conflict(
                        Message::group_every_hidden_member_needs_show(),
                    ));
                }
            }
        }
        Ok(!cues.is_empty() && self.studio.show_cues(&cues) > 0)
    }

    /// Sets the eye or the lock of every member as one undo step.
    fn group_flags(
        &mut self,
        items: &[ItemId],
        name: &str,
        gesture: u64,
        visible: Option<bool>,
        locked: Option<bool>,
    ) -> Result<bool, Refusal> {
        let mut draft = self.collection.clone();
        let mut undos = Vec::new();
        for item in self.member_items(items) {
            let undo = match (visible, locked) {
                (Some(v), _) if item.visible != v => draft.set_item_visible(item.id, v),
                (_, Some(l)) if item.locked != l => draft.set_item_locked(item.id, l),
                _ => continue,
            };
            undos.push(undo.map_err(|e| Refusal::of(&e))?);
        }
        if undos.is_empty() {
            return Ok(false);
        }
        self.collection = draft;
        let kind = if visible.is_some() {
            EditKind::Visibility
        } else {
            EditKind::Lock
        };
        self.edits.history.record(kind, name, gesture, undos);
        // Opening the eye drops running cues, as for one item (ADR-0105).
        if visible == Some(true) {
            for &item in items {
                self.studio.drop_cue(item);
            }
        }
        Ok(true)
    }

    /// Move, resize or flip every member on one canvas (ADR-0184). The box comes
    /// from the picture members; the mapping applies to every member's layout.
    fn group_transform(
        &mut self,
        scene: SceneId,
        items: &[ItemId],
        name: &str,
        on: OutputCanvas,
        gesture: u64,
        op: &GroupOperation,
    ) -> Result<bool, Refusal> {
        let shown = match on {
            OutputCanvas::Main => Some(self.edited()),
            OutputCanvas::Vertical => self.vertical_shown(),
        };
        if shown != Some(scene) {
            return Err(Refusal::Conflict(
                Message::group_canvas_edits_another_scene_so(),
            ));
        }
        let members = self.members_on(items, on)?;
        if members.iter().any(|m| m.locked) {
            return Err(Refusal::Conflict(
                Message::group_member_locked_unlock_move_group(),
            ));
        }
        let from = Self::transform_box(&members)
            .ok_or_else(|| Refusal::Conflict(Message::group_group_has_picture_place()))?;
        let (cx, cy) = (from.x + from.w / 2.0, from.y + from.h / 2.0);
        // Rotate turns about the rotated union, whose centre stays put under any
        // multiple of 90 (ADR-0272 decision 2).
        let pivot =
            Self::scroll_window(&members).map_or([cx, cy], |w| [w.x + w.w / 2.0, w.y + w.h / 2.0]);
        let map = |l: Layout| -> Result<Layout, Refusal> {
            let mut out = l;
            match *op {
                GroupOperation::Move { dx, dy } if dx.is_finite() && dy.is_finite() => {
                    out.position = [l.position[0] + dx, l.position[1] + dy];
                }
                GroupOperation::Resize {
                    x,
                    y,
                    width,
                    height,
                } if [x, y, width, height].iter().all(|v| v.is_finite())
                    && width > 0.0
                    && height > 0.0 =>
                {
                    let to = Rect {
                        x,
                        y,
                        w: width,
                        h: height,
                    };
                    let b =
                        group_transform::scaled(&[SourceBox::new(l.position, l.size)], from, to);
                    out.position = b[0].position;
                    out.size = b[0].size;
                }
                GroupOperation::Rotate { degrees } if degrees.is_finite() => {
                    out = l.turned(degrees);
                    let c = l.centre();
                    let (sin, cos) = degrees.to_radians().sin_cos();
                    let (dx, dy) = (c[0] - pivot[0], c[1] - pivot[1]);
                    // Clockwise on a y-down canvas, as `Layout::turned`.
                    let to = [
                        pivot[0] + dx * cos - dy * sin,
                        pivot[1] + dx * sin + dy * cos,
                    ];
                    out.position = [
                        out.position[0] + to[0] - c[0],
                        out.position[1] + to[1] - c[1],
                    ];
                }
                GroupOperation::Flip { axis } => {
                    out = match axis {
                        Axis::Horizontal => l.flipped_horizontally(),
                        Axis::Vertical => l.flipped_vertically(),
                    };
                    let c = out.centre();
                    let to = match axis {
                        Axis::Horizontal => [2.0 * cx - c[0], c[1]],
                        Axis::Vertical => [c[0], 2.0 * cy - c[1]],
                    };
                    out.position = [
                        out.position[0] + to[0] - c[0],
                        out.position[1] + to[1] - c[1],
                    ];
                }
                _ => {
                    return Err(Refusal::Invalid(
                        Message::group_group_box_needs_finite_values(),
                    ));
                }
            }
            Ok(out)
        };
        // Rotate leaves members without a picture where they are (ADR-0272 decision 2).
        let turns = matches!(op, GroupOperation::Rotate { .. });
        let placed = members
            .iter()
            .map(|m| {
                if turns && !m.picture {
                    Ok(m.layout)
                } else {
                    map(m.layout)
                }
            })
            .collect::<Result<Vec<_>, _>>()?;
        let mut undos = Vec::new();
        for (m, layout) in members.iter().zip(placed) {
            if layout == m.layout {
                continue;
            }
            match self.save_live_layout(m.id, m.own, layout) {
                Ok(u) => undos.push(u),
                Err(e) => {
                    // All or nothing: put back what was written.
                    while let Some(u) = undos.pop() {
                        if self.collection.undo(u).is_err() {
                            rbs_core::warn!(
                                rbs_core::log::Area::Studio,
                                "a group transform step could not be put back"
                            );
                        }
                    }
                    return Err(Refusal::of(&e));
                }
            }
        }
        if undos.is_empty() {
            return Ok(false);
        }
        let kind = if matches!(op, GroupOperation::Move { .. }) {
            EditKind::Place
        } else {
            EditKind::Transform
        };
        self.edits.history.record(kind, name, gesture, undos);
        Ok(true)
    }

    /// The group `group` of `scene`. `NotFound` when it is gone.
    fn group_of(&self, scene: SceneId, group: GroupId) -> Result<&Group, Refusal> {
        self.collection
            .groups(scene)
            .map_err(|e| Refusal::of(&e))?
            .iter()
            .find(|g| g.id == group)
            .ok_or_else(|| Refusal::NotFound(Message::group_there_group(group.get())))
    }

    /// The collection with the group's Scroll set or cleared on one canvas, after
    /// the picture and window checks. `None` when it already has that setting.
    pub(super) fn group_scroll_draft(
        &self,
        scene: SceneId,
        group: GroupId,
        items: &[ItemId],
        on: OutputCanvas,
        scroll: Option<&ApiGroupScroll>,
    ) -> Result<Option<(SceneCollection, Undo)>, Refusal> {
        let canvas = self.edit_canvas(on)?;
        let settings = scroll.map(scene_group_scroll).transpose()?;
        let current = self
            .collection
            .groups(scene)
            .map_err(|e| Refusal::of(&e))?
            .iter()
            .find(|g| g.id == group)
            .and_then(|g| g.scrolls.get(&canvas).copied());
        if current == settings {
            return Ok(None);
        }
        if settings.is_some() {
            let members = self.members_on(items, on)?;
            if members.iter().any(|m| !m.picture) {
                return Err(Refusal::Conflict(
                    Message::group_member_has_picture_so_group(),
                ));
            }
            let w = Self::scroll_window(&members)
                .ok_or_else(|| Refusal::Conflict(Message::group_group_has_valid_picture_area()))?;
            let side = |a: f32, b: f32| (b.ceil() - a.floor()) as u64;
            let (width, height) = (side(w.x, w.x + w.w), side(w.y, w.y + w.h));
            let max = u64::from(MAX_CANVAS_SIDE);
            if width > max || height > max || width * height > MAX_GROUP_PIXELS {
                return Err(Refusal::Conflict(
                    Message::group_group_too_large_scroll_most(&MAX_GROUP_PIXELS, max),
                ));
            }
        }
        let mut draft = self.collection.clone();
        let undo = draft
            .set_group_scroll(scene, group, items, canvas, settings)
            .map_err(|e| Refusal::of(&e))?;
        Ok(Some((draft, undo)))
    }

    /// Publishes a group Scroll draft as one undo step; the studio issues the new
    /// settings generation when it sees the change (ADR-0187).
    pub(super) fn commit_group_scroll(
        &mut self,
        draft: SceneCollection,
        name: &str,
        gesture: u64,
        undo: Undo,
    ) -> Result<bool, Refusal> {
        self.collection = draft;
        self.edits
            .history
            .record(EditKind::Scroll, name, gesture, vec![undo]);
        Ok(true)
    }
}
