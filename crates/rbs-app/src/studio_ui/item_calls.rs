//! Item operations of the window, sent as control API commands (ADR-0163 step 2,
//! ADR-0164 step 2): the Sources row's eye, lock and layer buttons and drags, Add
//! existing source, the timed show of an item, Undo and Redo, the Show buttons, Fit
//! box to text and a shape's fill.

use rbs_api::Command as C;
use rbs_api::request as rq;
use rbs_api::types::OutputCanvas;

use rbs_app::studio_host::{ApiReply, SourceRow, TransformOp};

use super::StudioUi;

impl StudioUi {
    /// The placement of source `id` an edit acts on (ADR-0189): the selected
    /// placement when it places `id`, else the source's first row in the scene being
    /// edited (a source named from outside the selection).
    pub(crate) fn placement_item(&self, id: i32) -> Option<u32> {
        self.placement_row(id).map(|r| r.item.get())
    }

    /// The Sources row of [`Self::placement_item`].
    pub(super) fn placement_row(&self, id: i32) -> Option<&SourceRow> {
        let picked = self.selected_item();
        self.rows
            .iter()
            .find(|r| r.id.get() == id as u32 && r.item.get() as i32 == picked && picked >= 0)
            .or_else(|| self.rows.iter().find(|r| r.id.get() == id as u32))
    }

    /// The selected placement's item id (-1 none): the one picked with the selected
    /// source while it still places it, else that source's first row (a selection
    /// made by source, such as a menu or a just-added source).
    pub(crate) fn selected_item(&self) -> i32 {
        if self.selected < 0 {
            return -1;
        }
        let of_selected = |r: &&SourceRow| r.id.get() as i32 == self.selected;
        self.rows
            .iter()
            .filter(of_selected)
            .find(|r| r.item.get() as i32 == self.picked.item())
            .or_else(|| self.rows.iter().find(of_selected))
            .map_or(-1, |r| r.item.get() as i32)
    }

    /// The source a Sources row's item belongs to (-1 when no row has it).
    pub(crate) fn source_of_item(&self, item: i32) -> i32 {
        self.rows
            .iter()
            .find(|r| r.item.get() as i32 == item)
            .map_or(-1, |r| r.id.get() as i32)
    }

    /// Selects placement `item` alone (a Sources row, ADR-0189); -1 clears.
    pub(crate) fn select_placement(&mut self, item: i32) {
        let source = self.source_of_item(item);
        self.select_one(source);
        self.picked.set_item(if source >= 0 { item } else { -1 });
    }

    /// Pause (0), Resume (1) or Restart (2) of a source's scroll on the canvas
    /// Properties edits: live, not an undo step (`item.scroll_*`).
    pub fn scroll_live(&mut self, id: i32, action: i32) {
        let Some(item) = self.placement_item(id) else {
            return;
        };
        let at = rq::ScrollItem {
            item,
            canvas: self.props_target(id),
        };
        self.call(match action {
            0 => C::ItemScrollPause(at),
            1 => C::ItemScrollResume(at),
            _ => C::ItemScrollRestart(at),
        });
    }

    /// Locks or unlocks the selected placement of source `id`.
    pub fn set_source_locked(&mut self, id: i32, locked: bool) {
        self.deleted.clear();
        if let Some(item) = self.placement_item(id) {
            self.call(C::ItemSetLocked(rq::SetItemLocked {
                item,
                locked,
                gesture: 0,
            }));
        }
    }

    /// Show or hide a source in the program scene (the Sources row's eye button).
    pub fn set_source_visible(&mut self, id: i32, visible: bool) {
        self.deleted.clear();
        if let Some(item) = self.placement_item(id) {
            self.call(C::ItemSetVisible(rq::SetItemVisible {
                item,
                visible,
                gesture: 0,
            }));
        }
    }

    /// One layer up (drawn over the source above it in the list) or down.
    pub fn move_source(&mut self, id: i32, direction: rq::LayerDirection) {
        self.deleted.clear();
        if let Some(item) = self.placement_item(id) {
            self.call(C::ItemMove(rq::MoveItem {
                item,
                direction: Some(direction),
                to_item: None,
            }));
        }
    }

    /// Shows a part of a video source's picture (Properties' Show buttons): 0 the whole
    /// picture, 1 canvas size centred, 2 left half, 3 right half. Main canvas only.
    pub fn set_source_region(&mut self, id: i32, region: i32) {
        let region = match region {
            0 => rq::ShownRegion::Full,
            1 => rq::ShownRegion::CanvasCentred,
            2 => rq::ShownRegion::LeftHalf,
            3 => rq::ShownRegion::RightHalf,
            _ => return,
        };
        self.deleted.clear();
        if let Some(item) = self.placement_item(id) {
            self.call(C::ItemSetShownRegion(rq::SetItemShownRegion {
                item,
                region,
                canvas: OutputCanvas::Main,
            }));
        }
    }

    /// Fit box to text.
    pub fn fit_text_box(&mut self, id: i32) {
        if !self.text_settings.contains_key(&id) {
            return;
        }
        self.deleted.clear();
        if let Some(item) = self.placement_item(id) {
            self.call(C::ItemFitTextBox(rq::FitTextBox {
                item,
                canvas: OutputCanvas::Main,
            }));
        }
    }

    /// Turns a colour source's fill on or off. Off leaves the inside empty.
    pub fn set_source_filled(&mut self, id: i32, on: bool) {
        self.deleted.clear();
        if let Some(item) = self.placement_item(id) {
            self.call(C::ItemSetFilled(rq::SetItemFilled {
                item,
                on,
                canvas: OutputCanvas::Main,
            }));
        }
    }

    /// Flip, turn, fit or centre a source's picture (ADR-0084), on `canvas`, or
    /// without one on the canvas Properties edits: the item method of `op`.
    pub fn transform_source(&mut self, id: i32, op: TransformOp, canvas: Option<OutputCanvas>) {
        use rbs_scene::{CenterAxis, FitMode};
        self.deleted.clear();
        let Some(item) = self.placement_item(id) else {
            return;
        };
        let canvas = canvas.unwrap_or_else(|| self.props_target(id));
        let gesture = 0;
        let flip = |axis| {
            C::ItemFlip(rq::FlipItem {
                item,
                axis,
                canvas,
                gesture,
            })
        };
        self.call(match op {
            TransformOp::FlipHorizontal => flip(rq::Axis::Horizontal),
            TransformOp::FlipVertical => flip(rq::Axis::Vertical),
            TransformOp::Turn(degrees) => C::ItemRotate(rq::RotateItem {
                item,
                degrees: degrees.round() as i32,
                canvas,
                gesture,
            }),
            TransformOp::SetAngle(degrees) => match rotation_call(item, degrees, canvas, gesture) {
                Some(call) => call,
                None => return,
            },
            TransformOp::Fit(mode) => C::ItemFit(rq::FitItem {
                item,
                mode: match mode {
                    FitMode::Fill => rq::FitKind::Fill,
                    FitMode::Stretch => rq::FitKind::Stretch,
                    _ => rq::FitKind::Fit,
                },
                canvas,
                gesture,
            }),
            TransformOp::Center(axis) => C::ItemAlign(rq::AlignItem {
                item,
                axis: Some(match axis {
                    CenterAxis::Horizontal => rq::AlignAxis::Horizontal,
                    CenterAxis::Vertical => rq::AlignAxis::Vertical,
                    _ => rq::AlignAxis::Both,
                }),
                canvas,
                gesture,
            }),
            TransformOp::Reset => C::ItemResetTransform(rq::ResetItemTransform {
                item,
                canvas,
                gesture,
            }),
        });
    }

    /// Sets the picture's rotation in degrees clockwise (Properties' rotation field
    /// and its drag, ADR-0166). Moves that share `gesture` are one undo step, and one
    /// of them at a time is with the studio (`drag_pace`).
    pub fn set_source_rotation(&mut self, id: i32, degrees: f32, gesture: i32) {
        self.deleted.clear();
        let Some(item) = self.placement_item(id) else {
            return;
        };
        let gesture = super::ui_gesture(gesture);
        if let Some(call) = rotation_call(item, degrees, self.props_target(id), gesture) {
            let what = "item.set_rotation";
            self.call_paced(
                super::drag_pace::StepKey {
                    item,
                    what,
                    gesture,
                },
                call,
            );
        }
    }

    /// Sets how opaque the picture is drawn, 0 to 1 (Properties' Opacity slider,
    /// protocol 1.155). Moves that share `gesture` are one undo step, and one of them
    /// at a time is with the studio (`drag_pace`).
    pub fn set_source_opacity(&mut self, id: i32, opacity: f32, gesture: i32) {
        self.deleted.clear();
        let Some(item) = self.placement_item(id) else {
            return;
        };
        let gesture = super::ui_gesture(gesture);
        if let Some(call) = opacity_call(item, opacity, self.props_target(id), gesture) {
            self.call_paced(
                super::drag_pace::StepKey {
                    item,
                    what: "item.set_opacity",
                    gesture,
                },
                call,
            );
        }
    }

    /// The Sources row's eye on its own placement (ADR-0189), selected or not.
    pub fn row_visible(&mut self, item: i32, visible: bool) {
        self.deleted.clear();
        if let Ok(item) = u32::try_from(item) {
            self.call(C::ItemSetVisible(rq::SetItemVisible {
                item,
                visible,
                gesture: 0,
            }));
        }
    }

    /// The Sources row's lock on its own placement (ADR-0189).
    pub fn row_locked(&mut self, item: i32, locked: bool) {
        self.deleted.clear();
        if let Ok(item) = u32::try_from(item) {
            self.call(C::ItemSetLocked(rq::SetItemLocked {
                item,
                locked,
                gesture: 0,
            }));
        }
    }

    /// Alt+Up or Alt+Down on a Sources row: that placement one layer up or down.
    pub fn row_move(&mut self, item: i32, direction: rq::LayerDirection) {
        self.deleted.clear();
        if let Ok(item) = u32::try_from(item) {
            self.call(C::ItemMove(rq::MoveItem {
                item,
                direction: Some(direction),
                to_item: None,
            }));
        }
    }

    /// A Sources row dragged onto another: placement `item` takes the place of row
    /// `to`, or of its picture when `to` is an open sound row (ADR-0173).
    pub fn row_move_to(&mut self, item: i32, to: i32) {
        self.deleted.clear();
        let to = self.picture_row_of(to);
        if let (Ok(item), Ok(to)) = (u32::try_from(item), u32::try_from(to)) {
            if item == to {
                return;
            }
            self.call_as(
                C::ItemMove(rq::MoveItem {
                    item,
                    direction: None,
                    to_item: Some(to),
                }),
                ApiReply::QuietIf(rbs_api::ErrorKind::InvalidParams),
            );
        }
    }

    /// The item of the picture row a sound row `item` is nested under, else `item`.
    fn picture_row_of(&self, item: i32) -> i32 {
        use slint::Model as _;
        let rows: Vec<_> = self.sources.iter().collect();
        let Some(at) = rows.iter().position(|d| d.item_id == item) else {
            return item;
        };
        if !rows[at].nested {
            return item;
        }
        let parent = rows[at].parent;
        rows[..at]
            .iter()
            .rev()
            .find(|d| !d.nested && d.id == parent)
            .map_or(item, |d| d.item_id)
    }

    /// Remove from scene of one placement: the confirmed Sources row's own item.
    pub fn row_remove(&mut self, item: i32) {
        self.deleted.clear();
        if let Ok(item) = u32::try_from(item) {
            self.call(C::ItemRemove(rq::ItemRef { item, gesture: 0 }));
        }
    }

    /// Remove from scene (ADR-0065) by source: the selected placement of `id`.
    pub fn remove_from_scene(&mut self, id: i32) {
        self.deleted.clear();
        if let Some(item) = self.placement_item(id) {
            self.call(C::ItemRemove(rq::ItemRef { item, gesture: 0 }));
        }
    }

    /// Places a source of another scene into the scene on air (Add source, Existing
    /// source); it is selected once it is there.
    pub fn add_existing_source(&mut self, id: i32) {
        self.deleted.clear();
        self.adding = true;
        self.call(C::ItemAdd(rq::AddItem {
            source: id as u32,
            scene: None,
        }));
    }

    /// Stored timed-show duration on the item (ADR-0105). `show_for_ms` 0 clears.
    pub fn set_item_show_for(&mut self, item: i32, show_for_ms: i32) {
        let show_for_ms = if show_for_ms <= 0 {
            None
        } else {
            Some((show_for_ms as u32).min(rbs_scene::MAX_SHOW_FOR_MS))
        };
        self.call(C::ItemSetShowFor(rq::SetItemShowFor {
            item: item as u32,
            show_for_ms,
        }));
    }

    /// Stored Appear and Disappear of an item (ADR-0252) from the Timed show rows'
    /// indexes; both Cut clears the style.
    pub fn set_item_show_style(&mut self, item: i32, enter: [i32; 4], exit: [i32; 4]) {
        self.call(C::ItemSetShowStyle(rq::SetItemShowStyle {
            item: item as u32,
            show_style: super::source_rows::show_style::style_of(enter, exit)
                .as_ref()
                .map(rbs_app::studio_host::show_style_for_api),
        }));
    }

    /// Live timed show for a hidden item (ADR-0105).
    pub fn show_item(&mut self, item: i32) {
        self.call(C::ItemShow(rq::ShowItem { item: item as u32 }));
    }

    /// Undo (`back`) or redo the newest scene edit (Ctrl/Cmd+Z, the Undo and Redo
    /// buttons). A box on its way is still applied first: the studio takes commands
    /// in order.
    pub fn undo_edit(&mut self, back: bool) {
        self.deleted.clear();
        let call = if back { C::EditUndo } else { C::EditRedo };
        // Nothing to undo says nothing (the buttons are disabled then); a refused
        // step is shown.
        self.call_as(call, ApiReply::QuietIf(rbs_api::ErrorKind::Conflict));
    }
}

impl StudioUi {
    /// `item.set_style` for the row's item on the canvas Properties edits.
    pub(super) fn send_style(&self, id: i32, style: &rbs_scene::model::ItemStyle, gesture: u64) {
        if let Some(item) = self.placement_item(id) {
            self.call(C::ItemSetStyle(rq::SetItemStyle {
                item,
                style: rbs_app::studio_host::style_for_api(style),
                canvas: self.props_target(id),
                gesture,
            }));
        }
    }

    /// `item.set_scroll` for the row's item on the canvas Properties edits; `None`
    /// stops it.
    pub(super) fn send_scroll(
        &self,
        id: i32,
        scroll: Option<&rbs_scene::model::Scroll>,
        gesture: u64,
    ) {
        if let Some(item) = self.placement_item(id) {
            self.call(C::ItemSetScroll(rq::SetItemScroll {
                item,
                scroll: scroll.map(rbs_app::studio_host::scroll_for_api),
                canvas: self.props_target(id),
                gesture,
            }));
        }
    }
}

/// `item.set_rotation`, wrapped into `0..360` first as the field's value always was; a
/// value that is not finite changes nothing (`None`).
/// `item.set_opacity` for a slider value: clamped into 0..=1, rounded to whole percent
/// so a drag ends on the number it shows; `None` for a value that is not a number.
fn opacity_call(item: u32, opacity: f32, canvas: OutputCanvas, gesture: u64) -> Option<C> {
    opacity.is_finite().then(|| {
        C::ItemSetOpacity(rq::SetItemOpacity {
            item,
            opacity: (f64::from(opacity.clamp(0.0, 1.0)) * 100.0).round() / 100.0,
            canvas,
            gesture,
        })
    })
}

fn rotation_call(item: u32, degrees: f32, canvas: OutputCanvas, gesture: u64) -> Option<C> {
    degrees.is_finite().then(|| {
        C::ItemSetRotation(rq::SetItemRotation {
            item,
            degrees: f64::from(degrees.rem_euclid(360.0)),
            canvas,
            gesture,
        })
    })
}
