//! The visible area of an item: `area.get` and `area.set` (protocol 1.126, ADR-0204).
//!
//! One read and one write over the two stored values: the source's region and the
//! item's crop. `area.set` calls the same host functions as `source.set_region`,
//! `item.set_crop` and `item.set_shown_region`; the both-scopes form writes the region
//! first, then the crop against the re-fitted layout, as one undo step.

use rbs_api::request::{AreaGet, AreaInfo, AreaPart, AreaScope, SetArea, ShownRegion, Zoom};
use rbs_scene::{VisibleArea, ZoomView, zoom_aspect, zoom_insets, zoom_of, zoom_rect};
use rbs_ui::text::Message;

use super::*;

fn crop_region(region: ShownRegion) -> CropRegion {
    match region {
        ShownRegion::Full => CropRegion::Full,
        ShownRegion::CanvasCentred => CropRegion::CanvasCentred,
        ShownRegion::LeftHalf => CropRegion::LeftHalf,
        ShownRegion::RightHalf => CropRegion::RightHalf,
    }
}

/// The refusal `item.set_crop` gives for the same crop error (no picture is `failed`).
fn crop_refusal(e: CropRefusal) -> Refusal {
    let text = e.text();
    match e {
        CropRefusal::NotFound(_) => Refusal::NotFound(text),
        CropRefusal::Invalid(_) => Refusal::Invalid(text),
        CropRefusal::Conflict(_) => Refusal::Conflict(text),
        CropRefusal::NoPicture | CropRefusal::Failed(_) => Refusal::Failed(text),
    }
}

fn invalid(m: Message) -> Refusal {
    Refusal::Invalid(m)
}

/// One validated part of an `area.set`.
#[derive(Debug, Clone, Copy)]
enum Write {
    Insets(Option<[u32; 4]>),
    Preset(CropRegion),
    Zoom(Zoom),
}

/// `allow_preset_zoom` is false for the scene part of the both-scopes form: a preset
/// or a zoom there would depend on the region the same call writes.
fn write_of(part: &AreaPart, allow_preset_zoom: bool) -> Result<Write, Refusal> {
    let given = usize::from(part.insets.is_some())
        + usize::from(part.preset.is_some())
        + usize::from(part.zoom.is_some());
    if given != 1 {
        return Err(invalid(Message::item_give_exactly_one_insets_preset()));
    }
    if let Some(insets) = part.insets {
        return Ok(Write::Insets(insets));
    }
    match (part.preset, part.zoom) {
        (Some(_), _) if !allow_preset_zoom => {
            Err(invalid(Message::item_preset_accepted_scene_part_send()))
        }
        (_, Some(_)) if !allow_preset_zoom => {
            Err(invalid(Message::item_zoom_accepted_scene_part_send()))
        }
        (Some(preset), _) => Ok(Write::Preset(crop_region(preset))),
        (_, Some(zoom)) => Ok(Write::Zoom(zoom)),
        _ => Err(invalid(Message::item_give_exactly_one_insets_preset())),
    }
}

fn to_view(z: Zoom) -> ZoomView {
    ZoomView {
        factor: z.factor,
        centre: z.centre,
    }
}

fn to_zoom(v: ZoomView) -> Zoom {
    Zoom {
        factor: v.factor,
        centre: v.centre,
    }
}

/// The base rectangle of each scope and the zoom of a scope's rectangle inside it.
fn scope_zoom(
    picture: (u32, u32),
    region: Option<SourceRegion>,
    crop: Crop,
    scene: bool,
) -> Option<Zoom> {
    let whole = [0, 0, picture.0, picture.1];
    let region_rect = VisibleArea::new(region, Crop::default()).rect(picture);
    let (base, current) = if scene {
        let base = region_rect.unwrap_or(whole);
        (base, VisibleArea::new(region, crop).rect(picture))
    } else {
        (whole, region_rect)
    };
    let aspect = zoom_aspect(base, current)?;
    Some(to_zoom(zoom_of(base, aspect, current.unwrap_or(base))))
}

impl Host {
    /// `area.get`: the stored region and crop of an item and what they leave.
    pub(super) fn area_info(&self, get: &AreaGet) -> Result<AreaInfo, Refusal> {
        let item = ItemId::from_raw(get.item);
        let (source, layout, _) = self
            .crop_target_on(item, get.canvas)
            .map_err(crop_refusal)?;
        let stored = self.collection.source(source);
        if stored.is_some_and(|s| SourceKind::of(&s.type_id).is_some_and(|k| k.is_audio())) {
            return Err(invalid(Message::item_sound_source_has_picture()));
        }
        let region = stored.and_then(|s| s.region);
        let picture = self.sizes.get(&source).copied();
        Ok(AreaInfo {
            item: get.item,
            picture_size: picture.map(|(w, h)| [w, h]),
            region: region.map(SourceRegion::to_array),
            crop: [
                layout.crop.left,
                layout.crop.top,
                layout.crop.right,
                layout.crop.bottom,
            ],
            visible: picture.and_then(|p| VisibleArea::new(region, layout.crop).rect(p)),
            source_zoom: picture.and_then(|p| scope_zoom(p, region, layout.crop, false)),
            scene_zoom: picture.and_then(|p| scope_zoom(p, region, layout.crop, true)),
        })
    }

    /// `area.set`; `Ok(false)` when nothing changes.
    pub(super) fn set_area(&mut self, p: &SetArea) -> Result<bool, Refusal> {
        let item = ItemId::from_raw(p.item);
        let both = p.source_part.is_some() || p.scene_part.is_some();
        let short = p.scope.is_some()
            || p.insets.is_some()
            || p.preset.is_some()
            || p.zoom.is_some()
            || p.keep_scale.is_some();
        let (source_write, scene_write) = if both {
            if short || p.gesture != 0 {
                return Err(invalid(Message::item_give_scope_insets_preset_source()));
            }
            (
                p.source_part.map(|x| write_of(&x, true)).transpose()?,
                p.scene_part.map(|x| write_of(&x, false)).transpose()?,
            )
        } else {
            let scope = p
                .scope
                .ok_or_else(|| invalid(Message::item_give_scope_source_part_scene()))?;
            let write = write_of(
                &AreaPart {
                    insets: p.insets,
                    preset: p.preset,
                    zoom: p.zoom,
                },
                true,
            )?;
            match scope {
                AreaScope::Source => {
                    if p.canvas != OutputCanvas::Main || p.keep_scale.is_some() || p.gesture != 0 {
                        return Err(invalid(Message::item_scene_scope_fields_only()));
                    }
                    (Some(write), None)
                }
                AreaScope::Scene => (None, Some(write)),
            }
        };
        let (source, _, _) = self.crop_target_on(item, p.canvas).map_err(crop_refusal)?;
        if self
            .collection
            .source(source)
            .is_some_and(|s| SourceKind::of(&s.type_id).is_some_and(|k| k.is_audio()))
        {
            return Err(invalid(Message::item_sound_source_has_picture()));
        }
        match (source_write, scene_write) {
            (Some(write), None) => {
                let region = self.region_of(source, write)?;
                self.set_capture_region_for(source, region, Some(item))
            }
            (None, Some(Write::Preset(region))) => self
                .set_shown_region(item, region, p.canvas)
                .map_err(crop_refusal),
            (None, Some(Write::Zoom(zoom))) => {
                // A zoom never changes the item's box: the crop is written without
                // keeping the scale, so the kept part fills the box (ADR-0242).
                let crop = self.zoomed_scene(item, source, zoom, p.canvas)?;
                self.set_item_crop(item, crop, false, p.gesture, p.canvas)
                    .map_err(crop_refusal)
            }
            (None, Some(Write::Insets(insets))) => self
                .set_item_crop(
                    item,
                    crop_of(insets),
                    p.keep_scale.unwrap_or(true),
                    p.gesture,
                    p.canvas,
                )
                .map_err(crop_refusal),
            (Some(source_write), Some(Write::Insets(insets))) => {
                self.set_both(item, source, source_write, crop_of(insets), p.canvas)
            }
            // `write_of` refuses a preset in the scene part of the both form.
            (Some(_), Some(Write::Preset(_) | Write::Zoom(_))) | (None, None) => {
                Err(invalid(Message::item_give_part_change()))
            }
        }
    }

    /// The crop a This-scene zoom of `item` writes: the zoom is taken against the region's
    /// rectangle (the whole picture when there is no region), keeps the aspect of the
    /// crop the item holds now, and is written back as full-picture insets.
    fn zoomed_scene(
        &self,
        item: ItemId,
        source: SourceId,
        zoom: Zoom,
        on: OutputCanvas,
    ) -> Result<Crop, Refusal> {
        let picture = self
            .sizes
            .get(&source)
            .copied()
            .ok_or_else(|| Refusal::Failed(Message::item_zoom_needs_picture()))?;
        let (_, layout, _) = self.crop_target_on(item, on).map_err(crop_refusal)?;
        let region = self.collection.source(source).and_then(|s| s.region);
        let base = VisibleArea::new(region, Crop::default())
            .rect(picture)
            .unwrap_or([0, 0, picture.0, picture.1]);
        let current = VisibleArea::new(region, layout.crop).rect(picture);
        let aspect = zoom_aspect(base, current)
            .ok_or_else(|| Refusal::Failed(Message::item_zoom_needs_picture()))?;
        let (rect, _) = zoom_rect(base, aspect, to_view(zoom))
            .ok_or_else(|| Refusal::Failed(Message::item_zoom_needs_picture()))?;
        Ok(zoom_insets(picture, base, rect).unwrap_or_default())
    }

    /// The region a source write describes. A preset needs the picture size.
    fn region_of(&self, source: SourceId, write: Write) -> Result<Option<SourceRegion>, Refusal> {
        match write {
            Write::Insets(insets) => Ok(insets.map(SourceRegion::from_array)),
            Write::Zoom(zoom) => {
                let picture = self
                    .sizes
                    .get(&source)
                    .copied()
                    .ok_or_else(|| Refusal::Failed(Message::item_zoom_needs_picture()))?;
                let whole = [0, 0, picture.0, picture.1];
                let current = self
                    .collection
                    .source(source)
                    .and_then(|s| s.region)
                    .and_then(|r| VisibleArea::new(Some(r), Crop::default()).rect(picture));
                let aspect = zoom_aspect(whole, current)
                    .ok_or_else(|| Refusal::Failed(Message::item_zoom_needs_picture()))?;
                let (rect, _) = zoom_rect(whole, aspect, to_view(zoom))
                    .ok_or_else(|| Refusal::Failed(Message::item_zoom_needs_picture()))?;
                Ok(zoom_insets(picture, whole, rect)
                    .map(|c| SourceRegion::new(c.left, c.top, c.right, c.bottom)))
            }
            Write::Preset(preset) => {
                let size =
                    self.sizes.get(&source).copied().ok_or_else(|| {
                        Refusal::Conflict(Message::item_source_has_picture_yet_so())
                    })?;
                let canvas = self
                    .collection
                    .canvas(self.canvas)
                    .map(|c| (c.size.width, c.size.height))
                    .ok_or_else(|| Refusal::Failed(Message::canvas_canvas_gone()))?;
                let c = preset.crop(size, canvas);
                Ok((c != Crop::default())
                    .then(|| SourceRegion::new(c.left, c.top, c.right, c.bottom)))
            }
        }
    }

    /// The both-scopes write: region first (with the item's re-fit), then the crop
    /// against the re-fitted layout and the new region, as one undo step. All or
    /// nothing: the parts are checked before anything is written, and a failure after
    /// the first write takes it back.
    fn set_both(
        &mut self,
        item: ItemId,
        source: SourceId,
        source_write: Write,
        crop: Crop,
        on: OutputCanvas,
    ) -> Result<bool, Refusal> {
        let region = self.region_of(source, source_write)?;
        if let Some(picture) = self.sizes.get(&source).copied()
            && visible_size(picture, region, crop).is_none()
        {
            return Err(Refusal::Invalid(Message::item_no_area()));
        }
        let mut name = self.name_of(source);
        let mut undos = Vec::new();
        if let Some((n, steps)) = self.region_steps(source, region, Some(item))? {
            name = n;
            undos.extend(steps);
        }
        match self.crop_step(item, crop, true, on) {
            Ok(Some((_, undo))) => undos.push(undo),
            Ok(None) => {}
            Err(e) => {
                for undo in undos.into_iter().rev() {
                    // Taking the first write back cannot fail: nothing else ran.
                    let _ = self.collection.undo(undo);
                }
                return Err(crop_refusal(e));
            }
        }
        if undos.is_empty() {
            return Ok(false);
        }
        self.edits
            .history
            .record(EditKind::VisibleArea, &name, 0, undos);
        Ok(true)
    }
}

fn crop_of(insets: Option<[u32; 4]>) -> Crop {
    insets.map_or(Crop::default(), |[l, t, r, b]| Crop::new(l, t, r, b))
}
