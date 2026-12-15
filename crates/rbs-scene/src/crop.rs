//! Crop edits that keep the picture's scale (ADR-0058), and the source-region
//! size those edits use (ADR-0103, ADR-0104).

use std::collections::BTreeMap;

use crate::arrange::FitMode;
use crate::collection::SceneCollection;
use crate::flatten::Affine2;
use crate::model::{CanvasId, ChromeFill, Crop, DisplayChrome, Layout, SourceId, SourceRegion};

/// The part of a source's picture an item shows: the source region merged with the
/// item crop (ADR-0204). Both are full-picture edge insets; the wider inset on each
/// edge wins, which is the one crop `flatten` hands the compositor.
///
/// Stored insets are never rewritten. [`Self::insets`] is the unclamped merge (so the
/// compositor's empty-crop skip behaves as before); [`Self::rect`] and
/// [`Self::size`] are clamped to the picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VisibleArea {
    region: Option<SourceRegion>,
    crop: Crop,
}

impl VisibleArea {
    /// The area of `region` (absent: the whole picture) cut by `crop`.
    pub const fn new(region: Option<SourceRegion>, crop: Crop) -> Self {
        Self { region, crop }
    }

    /// The merged insets, as `flatten` gives them to the compositor.
    pub fn insets(self) -> Crop {
        match self.region {
            Some(region) => region.intersect_crop(self.crop),
            None => self.crop,
        }
    }

    /// `[x, y, w, h]` of the shown part of a `picture`, clamped to it. `None` when
    /// no pixel is left (the compositor skips such a layer).
    pub fn rect(self, picture: (u32, u32)) -> Option<[u32; 4]> {
        let (pw, ph) = picture;
        let c = self.insets();
        let left = c.left.min(pw);
        let right = c.right.min(pw - left);
        let top = c.top.min(ph);
        let bottom = c.bottom.min(ph - top);
        let (w, h) = (pw - left - right, ph - top - bottom);
        (w >= 1 && h >= 1).then_some([left, top, w, h])
    }

    /// Width and height of [`Self::rect`].
    pub fn size(self, picture: (u32, u32)) -> Option<(u32, u32)> {
        self.rect(picture).map(|r| (r[2], r[3]))
    }
}

impl SceneCollection {
    /// The insets of the part of every source the program draws on `canvas`
    /// (ADR-0204 decision 1): for each source, the crop of the first layer
    /// [`Self::flatten`] emits for it in the canvas's program scene, nested scenes and
    /// the canvas's global scene included. The layer's crop already is the source
    /// region merged with the item crop. A source with no layer (hidden everywhere, or
    /// not in the program scene) is absent: its area is [`Self::shown_area`]'s
    /// fallback. The Studio-mode preview scene and other canvases are not read.
    /// Control thread; flattens once for all sources.
    pub fn shown_areas(&self, canvas: CanvasId) -> BTreeMap<SourceId, Crop> {
        let mut out = BTreeMap::new();
        let Some(program) = self.canvas(canvas).and_then(|c| c.program) else {
            return out;
        };
        for layer in self.flatten(canvas, program).unwrap_or_default() {
            out.entry(layer.source).or_insert(layer.crop);
        }
        out
    }

    /// The insets of the part of `source` the program shows on `canvas`, for filters
    /// and other features that follow the visible part: its entry in
    /// [`Self::shown_areas`], else its region alone, else the whole picture.
    pub fn shown_area(&self, source: SourceId, canvas: CanvasId) -> Crop {
        self.shown_area_in(&self.shown_areas(canvas), source)
    }

    /// [`Self::shown_area`] for a map [`Self::shown_areas`] already built, so a caller
    /// with many sources flattens once.
    pub fn shown_area_in(&self, areas: &BTreeMap<SourceId, Crop>, source: SourceId) -> Crop {
        areas.get(&source).copied().unwrap_or_else(|| {
            VisibleArea::new(self.source(source).and_then(|s| s.region), Crop::default()).insets()
        })
    }
}

/// The picture size fit and recrop use: the region size when `region` is set,
/// otherwise `picture`. The item crop is then taken inside that rectangle.
/// `None` when the intersection leaves no pixel.
pub fn visible_size(
    picture: (u32, u32),
    region: Option<SourceRegion>,
    crop: Crop,
) -> Option<(u32, u32)> {
    let (base, crop) = match region {
        Some(region) => (region.size(picture)?, region.crop_inside(crop)),
        None => (picture, crop),
    };
    if !crop.fits(base.0, base.1) {
        return None;
    }
    Some((
        base.0 - crop.left - crop.right,
        base.1 - crop.top - crop.bottom,
    ))
}

/// [`Layout::recrop`] against the region size when a region is set.
///
/// The crop stored on the layout stays the full-picture item crop. The box is
/// computed from the region size and the part of the item crop that lies inside
/// the region, so a source pixel of the sampled picture keeps its place.
pub fn recrop_keeping(
    layout: Layout,
    picture: (u32, u32),
    region: Option<SourceRegion>,
    crop: Crop,
) -> Option<Layout> {
    let (base, old_crop, new_crop) = match region {
        Some(region) => (
            region.size(picture)?,
            region.crop_inside(layout.crop),
            region.crop_inside(crop),
        ),
        None => (picture, layout.crop, crop),
    };
    let mut adjusted = layout;
    adjusted.crop = old_crop;
    let mut out = adjusted.recrop(base, new_crop)?;
    out.crop = crop;
    Some(out)
}

/// Places `layout`'s box with the chrome fill, using the region size as the
/// picture. The crop is unchanged. `None` when the region leaves no pixel.
/// Cover and fit are layout placements, not a compositor scale (ADR-0104).
pub fn place_chrome(
    chrome: DisplayChrome,
    canvas: (u32, u32),
    picture: (u32, u32),
    layout: Layout,
) -> Option<Layout> {
    let size = chrome.region().size(picture)?;
    let mode = match chrome.fill {
        ChromeFill::Cover => FitMode::Fill,
        ChromeFill::Fit => FitMode::Fit,
    };
    layout.fitted(canvas, size, mode)
}

impl Crop {
    /// True when the crop leaves at least one pixel in each direction of a
    /// `width x height` picture.
    pub fn fits(&self, width: u32, height: u32) -> bool {
        u64::from(self.left) + u64::from(self.right) < u64::from(width)
            && u64::from(self.top) + u64::from(self.bottom) < u64::from(height)
    }
}

impl Layout {
    /// The same layout with `crop` on a `source` (width, height) picture in pixels,
    /// keeping the size of a source pixel on the canvas and the place of the part of
    /// the picture that stays (rotation and flips included). `None` when `crop` leaves
    /// less than one pixel, `source` is empty, or a value is not finite.
    ///
    /// If the current crop does not fit `source` (the picture shrank), the scale is
    /// taken from the whole picture and the new box keeps the current centre.
    pub fn recrop(&self, source: (u32, u32), crop: Crop) -> Option<Layout> {
        let (w, h) = source;
        if !crop.fits(w, h) {
            return None;
        }
        let (wf, hf) = (w as f64, h as f64);
        let old = self.crop;
        // The new picture's span in the unit square of the current (cropped) picture.
        let (a0, a1, b0, b1) = if old.fits(w, h) {
            let w0 = wf - f64::from(old.left) - f64::from(old.right);
            let h0 = hf - f64::from(old.top) - f64::from(old.bottom);
            (
                (f64::from(crop.left) - f64::from(old.left)) / w0,
                (wf - f64::from(crop.right) - f64::from(old.left)) / w0,
                (f64::from(crop.top) - f64::from(old.top)) / h0,
                (hf - f64::from(crop.bottom) - f64::from(old.top)) / h0,
            )
        } else {
            let nw = wf - f64::from(crop.left) - f64::from(crop.right);
            let nh = hf - f64::from(crop.top) - f64::from(crop.bottom);
            let (a, b) = (nw / wf, nh / hf);
            (0.5 - a / 2.0, 0.5 + a / 2.0, 0.5 - b / 2.0, 0.5 + b / 2.0)
        };
        let size = [
            (f64::from(self.size[0]) * (a1 - a0)) as f32,
            (f64::from(self.size[1]) * (b1 - b0)) as f32,
        ];
        let (cx, cy) =
            Affine2::of_layout(self).apply(((a0 + a1) / 2.0) as f32, ((b0 + b1) / 2.0) as f32);
        let position = [cx - size[0] / 2.0, cy - size[1] / 2.0];
        if !position.iter().chain(size.iter()).all(|v| v.is_finite()) {
            return None;
        }
        let mut out = *self;
        out.position = position;
        out.size = size;
        out.crop = crop;
        Some(out)
    }

    /// The same box after the source's picture went from `old` to `new` pixels (a
    /// camera set to another mode). The box never moves or changes size. A mode of
    /// the same shape scales the crop. A mode of another shape cuts the new picture
    /// to the box's shape, centred where the old crop was and as far zoomed in, so
    /// nothing is stretched and going back gives the same picture again.
    pub fn refit_to_picture(&self, old: (u32, u32), new: (u32, u32)) -> Layout {
        let mut out = *self;
        if old == new || old.0 == 0 || old.1 == 0 || new.0 == 0 || new.1 == 0 {
            return out;
        }
        let (w0, h0) = (f64::from(old.0), f64::from(old.1));
        let (w1, h1) = (f64::from(new.0), f64::from(new.1));
        let c = if self.crop.fits(old.0, old.1) {
            self.crop
        } else {
            Crop::default()
        };
        let vw = w0 - f64::from(c.left) - f64::from(c.right);
        let vh = h0 - f64::from(c.top) - f64::from(c.bottom);
        let same_shape = u64::from(old.0) * u64::from(new.1) == u64::from(old.1) * u64::from(new.0);
        let (width, height) = if same_shape {
            (vw * w1 / w0, vh * h1 / h0)
        } else {
            let shape = f64::from(self.size[0].abs()) / f64::from(self.size[1].abs());
            if !(shape.is_finite() && shape > 0.0) {
                return out;
            }
            let (lw, lh) = if w1 / h1 > shape {
                (h1 * shape, h1)
            } else {
                (w1, w1 / shape)
            };
            let zoom = (vw / w0).max(vh / h0);
            (lw * zoom, lh * zoom)
        };
        // Both are within `1..=new`, so the casts are exact.
        let width = width.round().clamp(1.0, w1);
        let height = height.round().clamp(1.0, h1);
        let cx = (f64::from(c.left) + vw / 2.0) / w0 * w1;
        let cy = (f64::from(c.top) + vh / 2.0) / h0 * h1;
        let left = (cx - width / 2.0).round().clamp(0.0, w1 - width);
        let top = (cy - height / 2.0).round().clamp(0.0, h1 - height);
        out.crop = Crop::new(
            left as u32,
            top as u32,
            (w1 - width - left) as u32,
            (h1 - height - top) as u32,
        );
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mode_of_another_shape_crops_to_the_box_and_comes_back() {
        let mut full = Layout::new([10.0, 20.0], [1280.0, 720.0]);
        let narrow = full.refit_to_picture((1280, 720), (640, 480));
        assert_eq!(narrow.crop, Crop::new(0, 60, 0, 60));
        assert_eq!((narrow.position, narrow.size), (full.position, full.size));
        assert_eq!(narrow.refit_to_picture((640, 480), (1280, 720)), full);
        // A zoomed crop keeps its zoom; a mode of the same shape scales it.
        full.crop = Crop::new(320, 180, 320, 180);
        let scaled = full.refit_to_picture((1280, 720), (1920, 1080));
        assert_eq!(scaled.crop, Crop::new(480, 270, 480, 270));
        let narrow = full.refit_to_picture((1280, 720), (640, 480));
        assert_eq!(narrow.crop, Crop::new(160, 150, 160, 150));
    }

    #[test]
    fn an_already_stretched_item_is_healed_by_the_next_shape_change() {
        let item = Layout::new([0.0, 0.0], [1280.0, 720.0]);
        let healed = item.refit_to_picture((640, 480), (1280, 720));
        assert_eq!(healed.crop, Crop::default());
    }

    fn close(a: [f32; 2], b: [f32; 2]) -> bool {
        (a[0] - b[0]).abs() < 1e-3 && (a[1] - b[1]).abs() < 1e-3
    }

    /// Where a source pixel (x, y) of a `source` picture lands on the canvas.
    fn pixel(l: &Layout, source: (u32, u32), x: f32, y: f32) -> [f32; 2] {
        let c = l.crop;
        let w0 = source.0 as f32 - c.left as f32 - c.right as f32;
        let h0 = source.1 as f32 - c.top as f32 - c.bottom as f32;
        let (px, py) =
            Affine2::of_layout(l).apply((x - c.left as f32) / w0, (y - c.top as f32) / h0);
        [px, py]
    }

    #[test]
    fn the_visible_area_matches_the_inline_merge_and_the_fit_size() {
        // A small deterministic generator: no sleeping, no external crate.
        let mut x = 0x2545_f491_u32;
        let mut next = |m: u32| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            x % m
        };
        for _ in 0..2000 {
            let picture = (next(40), next(40));
            let region =
                (next(3) != 0).then(|| SourceRegion::new(next(60), next(60), next(60), next(60)));
            let crop = Crop::new(next(60), next(60), next(60), next(60));
            let area = VisibleArea::new(region, crop);
            let inline = region.map_or(crop, |r| r.intersect_crop(crop));
            assert_eq!(area.insets(), inline);
            let rect = area.rect(picture);
            // Exact where nothing needs clamping: the same size the fit helpers use.
            if inline.fits(picture.0, picture.1) {
                assert_eq!(area.size(picture), visible_size(picture, region, crop));
            }
            // Never a rectangle outside the picture, and `None` means no pixel.
            match rect {
                Some([x0, y0, w, h]) => {
                    assert!(w >= 1 && h >= 1);
                    assert!(x0 + w <= picture.0 && y0 + h <= picture.1);
                }
                None => {
                    assert!(!inline.fits(picture.0, picture.1) || picture.0 == 0 || picture.1 == 0)
                }
            }
        }
    }

    #[test]
    fn a_crop_keeps_the_scale_and_the_place_of_what_stays() {
        // A 3440x1440 display fitted to a 1920 wide canvas.
        let src = (3440, 1440);
        let l = Layout::new([0.0, 0.0], [1920.0, 803.72]);
        let crop = Crop::new(760, 180, 760, 180);
        let n = l.recrop(src, crop).expect("fits");
        for (x, y) in [(760.0, 180.0), (2680.0, 1260.0), (1720.0, 720.0)] {
            assert!(close(pixel(&l, src, x, y), pixel(&n, src, x, y)), "{x},{y}");
        }
        assert!((n.size[0] - 1920.0 * 1920.0 / 3440.0).abs() < 1e-2);
        assert_eq!(n.crop, crop);
    }

    #[test]
    fn rotated_and_flipped_pictures_stay_in_place() {
        let src = (1000, 500);
        let l = Layout::new([100.0, 50.0], [-400.0, 200.0])
            .with_rotation(30.0)
            .with_crop(Crop::new(100, 0, 0, 50));
        let n = l.recrop(src, Crop::new(300, 100, 200, 0)).expect("fits");
        for (x, y) in [(300.0, 100.0), (800.0, 450.0), (550.0, 275.0)] {
            assert!(close(pixel(&l, src, x, y), pixel(&n, src, x, y)), "{x},{y}");
        }
        assert!(n.size[0] < 0.0, "the flip stays");
        assert_eq!(n.rotation, 30.0);
    }

    #[test]
    fn removing_the_crop_grows_the_box_back() {
        let src = (1920, 1080);
        let full = Layout::new([0.0, 0.0], [1920.0, 1080.0]);
        let cut = full.recrop(src, Crop::new(960, 0, 0, 540)).expect("fits");
        assert!(close(cut.position, [960.0, 0.0]));
        assert!(close(cut.size, [960.0, 540.0]));
        let back = cut.recrop(src, Crop::default()).expect("fits");
        assert!(close(back.position, full.position));
        assert!(close(back.size, full.size));
    }

    #[test]
    fn a_crop_that_leaves_no_picture_is_refused() {
        let l = Layout::new([0.0, 0.0], [100.0, 100.0]);
        assert!(l.recrop((100, 100), Crop::new(50, 0, 50, 0)).is_none());
        assert!(l.recrop((100, 100), Crop::new(0, 99, 0, 0)).is_some());
        assert!(l.recrop((0, 100), Crop::default()).is_none());
        assert!(
            l.recrop((100, 100), Crop::new(u32::MAX, 0, u32::MAX, 0))
                .is_none()
        );
    }

    #[test]
    fn a_region_sizes_the_picture_and_intersects_the_item_crop() {
        use crate::model::SourceRegion;

        let picture = (1920, 1080);
        let region = SourceRegion::new(0, 40, 0, 80);
        assert_eq!(region.size(picture), Some((1920, 960)));
        // A picture smaller than the insets leaves nothing; the stored region stays.
        assert_eq!(region.size((100, 50)), None);
        let item = Crop::new(10, 0, 0, 100);
        assert_eq!(region.intersect_crop(item), Crop::new(10, 40, 0, 100));
        assert_eq!(region.crop_inside(item), Crop::new(10, 0, 0, 20));
        assert_eq!(visible_size(picture, Some(region), item), Some((1910, 940)));
        assert_eq!(visible_size(picture, None, item), Some((1910, 980)));
    }

    #[test]
    fn recrop_keeps_the_full_picture_crop_and_the_region_scale() {
        let picture = (1000, 500);
        let region = SourceRegion::new(100, 0, 100, 0);
        let layout = Layout::new([0.0, 0.0], [800.0, 500.0]);
        let next =
            recrop_keeping(layout, picture, Some(region), Crop::new(200, 0, 100, 0)).expect("fits");
        assert_eq!(next.crop, Crop::new(200, 0, 100, 0));
        // Region is 800 wide. The extra 100 on the left shrinks the box by 100/800.
        assert!((next.size[0] - 700.0).abs() < 1e-2);
        assert!((next.position[0] - 100.0).abs() < 1e-2);
    }

    #[test]
    fn chrome_insets_become_the_region_and_a_missing_work_area_is_absent() {
        use crate::model::ChromeFill;

        let picture = (1920, 1080);
        assert!(DisplayChrome::from_work(picture, None, ChromeFill::Cover).is_none());
        let chrome = DisplayChrome::from_work(picture, Some((0, 25, 1920, 1000)), ChromeFill::Fit)
            .expect("work area");
        assert_eq!(chrome.region(), SourceRegion::new(0, 25, 0, 55));
        assert_eq!(chrome.fill, ChromeFill::Fit);
        assert_eq!(chrome.region().size(picture), Some((1920, 1000)));
        // Menu bar and Dock are two edges of the same four fields.
        assert_eq!(
            (chrome.top, chrome.bottom, chrome.left, chrome.right),
            (25, 55, 0, 0)
        );
    }

    #[test]
    fn cover_and_fit_place_the_box_and_leave_the_crop() {
        use crate::model::ChromeFill;

        let chrome = DisplayChrome::new(40, 0, 0, 0).with_fill(ChromeFill::Cover);
        let layout = Layout::new([10.0, 10.0], [100.0, 80.0]).with_crop(Crop::new(1, 2, 3, 4));
        let cover = place_chrome(chrome, (1920, 1080), (1920, 1080), layout).expect("place");
        assert_eq!(cover.crop, layout.crop);
        assert!(cover.size[0] >= 1920.0 - 1e-2);
        assert!(cover.size[1] >= 1080.0 - 1e-2);
        let fit = place_chrome(
            chrome.with_fill(ChromeFill::Fit),
            (1920, 1080),
            (1920, 1080),
            layout,
        )
        .expect("place");
        assert_eq!(fit.crop, layout.crop);
        assert!(fit.size[0] <= 1920.0 + 1e-2);
        assert!(fit.size[1] <= 1080.0 + 1e-2);
        assert!(fit.size[0] < cover.size[0] || fit.size[1] < cover.size[1]);
    }

    #[test]
    fn an_old_crop_larger_than_the_picture_keeps_the_centre() {
        let l = Layout::new([0.0, 0.0], [200.0, 100.0]).with_crop(Crop::new(500, 0, 500, 0));
        let n = l
            .recrop((800, 400), Crop::new(200, 0, 200, 0))
            .expect("fits");
        assert!(close(n.position, [50.0, 0.0]));
        assert!(close(n.size, [100.0, 100.0]));
    }
}
