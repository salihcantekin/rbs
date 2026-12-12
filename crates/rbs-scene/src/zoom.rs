//! Zoom as a view of one scope's visible area (ADR-0242). A scope has a base rectangle
//! (the whole picture for the source region, the region's rectangle for the item crop);
//! a zoom factor and a centre inside it describe the rectangle the scope shows. Pure
//! maths, no state: the host turns the rectangle into the stored insets.

use crate::model::Crop;

/// The largest zoom factor (ADR-0242 decision 3).
pub const MAX_ZOOM: f32 = 8.0;

/// A factor and a centre in 0..1 of the base rectangle (x, then y).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ZoomView {
    /// 1 is the largest rectangle of the aspect that fits the base.
    pub factor: f32,
    /// The rectangle's centre, in 0..1 of the base.
    pub centre: [f32; 2],
}

/// The aspect (width over height) a zoom keeps: that of the rectangle a scope holds
/// now (read once when a gesture starts, so rounding cannot make it drift), else the
/// base's own. `None` for an empty base.
pub fn zoom_aspect(base: [u32; 4], current: Option<[u32; 4]>) -> Option<f64> {
    let r = current.filter(|r| r[2] > 0 && r[3] > 0).unwrap_or(base);
    (r[2] > 0 && r[3] > 0).then(|| f64::from(r[2]) / f64::from(r[3]))
}

/// The largest `(w, h)` of `aspect` inside the base: the 1x rectangle.
fn full_size(base: [u32; 4], aspect: f64) -> (f64, f64) {
    let (bw, bh) = (f64::from(base[2]), f64::from(base[3]));
    if bw / bh > aspect {
        (bh * aspect, bh)
    } else {
        (bw, bw / aspect)
    }
}

/// The rectangle `[x, y, w, h]` (picture pixels) for `factor` and `centre` inside `base`,
/// of `aspect`, and the factor and centre actually applied (the factor is held to
/// 1..=[`MAX_ZOOM`], and the centre moved the least needed to keep the rectangle inside
/// the base). `None` for an empty base or a bad aspect.
pub fn zoom_rect(base: [u32; 4], aspect: f64, view: ZoomView) -> Option<([u32; 4], ZoomView)> {
    if base[2] == 0 || base[3] == 0 || !aspect.is_finite() || aspect <= 0.0 {
        return None;
    }
    let factor = if view.factor.is_finite() {
        view.factor.clamp(1.0, MAX_ZOOM)
    } else {
        1.0
    };
    let (fw, fh) = full_size(base, aspect);
    let w = ((fw / f64::from(factor)).round() as u32).clamp(1, base[2]);
    let h = ((fh / f64::from(factor)).round() as u32).clamp(1, base[3]);
    let at = |c: f32, origin: u32, len: u32, size: u32| {
        let c = if c.is_finite() {
            f64::from(c.clamp(0.0, 1.0))
        } else {
            0.5
        };
        let start = (f64::from(origin) + c * f64::from(len) - f64::from(size) / 2.0).round();
        start.clamp(f64::from(origin), f64::from(origin + len - size)) as u32
    };
    let x = at(view.centre[0], base[0], base[2], w);
    let y = at(view.centre[1], base[1], base[3], h);
    let rect = [x, y, w, h];
    Some((rect, zoom_of(base, aspect, rect)))
}

/// The factor and centre of `rect` inside `base` for `aspect` (for display; an area
/// typed by hand gives an approximate factor).
pub fn zoom_of(base: [u32; 4], aspect: f64, rect: [u32; 4]) -> ZoomView {
    let (fw, _) = full_size(base, aspect);
    let factor = if rect[2] == 0 {
        1.0
    } else {
        (fw / f64::from(rect[2])).clamp(1.0, f64::from(MAX_ZOOM)) as f32
    };
    let centre = |start: u32, size: u32, origin: u32, len: u32| {
        ((f64::from(start) + f64::from(size) / 2.0 - f64::from(origin)) / f64::from(len.max(1)))
            .clamp(0.0, 1.0) as f32
    };
    ZoomView {
        factor,
        centre: [
            centre(rect[0], rect[2], base[0], base[2]),
            centre(rect[1], rect[3], base[1], base[3]),
        ],
    }
}

/// The full-picture insets that show `rect` of a `picture`; `None` (clear the scope)
/// when `rect` is the base itself.
pub fn zoom_insets(picture: (u32, u32), base: [u32; 4], rect: [u32; 4]) -> Option<Crop> {
    if rect == base {
        return None;
    }
    let right = picture.0.saturating_sub(rect[0] + rect[2]);
    let bottom = picture.1.saturating_sub(rect[1] + rect[3]);
    Some(Crop::new(rect[0], rect[1], right, bottom))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PIC: [u32; 4] = [0, 0, 1920, 1080];

    fn view(factor: f32, x: f32, y: f32) -> ZoomView {
        ZoomView {
            factor,
            centre: [x, y],
        }
    }

    #[test]
    fn one_x_is_the_base_and_clears_the_scope() {
        let a = zoom_aspect(PIC, None).expect("aspect");
        let (rect, applied) = zoom_rect(PIC, a, view(1.0, 0.3, 0.7)).expect("rect");
        assert_eq!(rect, PIC);
        assert_eq!(applied.factor, 1.0);
        assert_eq!(zoom_insets((1920, 1080), PIC, rect), None);
    }

    #[test]
    fn two_x_at_the_centre_halves_both_sides() {
        let a = zoom_aspect(PIC, None).expect("aspect");
        let (rect, _) = zoom_rect(PIC, a, view(2.0, 0.5, 0.5)).expect("rect");
        assert_eq!(rect, [480, 270, 960, 540]);
        assert_eq!(
            zoom_insets((1920, 1080), PIC, rect),
            Some(Crop::new(480, 270, 480, 270))
        );
    }

    #[test]
    fn the_centre_moves_the_least_needed_near_an_edge() {
        let a = zoom_aspect(PIC, None).expect("aspect");
        let (rect, applied) = zoom_rect(PIC, a, view(4.0, 0.0, 1.0)).expect("rect");
        assert_eq!(rect, [0, 810, 480, 270]);
        assert!(applied.centre[0] > 0.0 && applied.centre[1] < 1.0);
    }

    #[test]
    fn a_crop_of_another_aspect_is_kept_and_reaches_one_x() {
        // A 9:16 crop of a 16:9 picture: 1x is the largest 9:16 rectangle.
        let current = [656, 0, 608, 1080];
        let a = zoom_aspect(PIC, Some(current)).expect("aspect");
        let (rect, applied) = zoom_rect(PIC, a, view(1.0, 0.5, 0.5)).expect("rect");
        assert_eq!(rect[3], 1080);
        assert!((i64::from(rect[2]) - 608).abs() <= 1);
        assert_eq!(applied.factor, 1.0);
        let (two, _) = zoom_rect(PIC, a, view(2.0, 0.5, 0.5)).expect("rect");
        assert_eq!(two[3], 540);
    }

    #[test]
    fn repeated_commits_do_not_drift_the_aspect() {
        let a = zoom_aspect(PIC, Some([100, 50, 1001, 563])).expect("aspect");
        let mut view = view(3.0, 0.4, 0.6);
        let mut first = None;
        for _ in 0..50 {
            let (rect, applied) = zoom_rect(PIC, a, view).expect("rect");
            first.get_or_insert(rect);
            assert_eq!(Some(rect), first, "the rectangle must settle");
            view = applied;
        }
    }

    #[test]
    fn it_works_inside_a_region_base_and_stays_inside_it() {
        let region = [200, 100, 1000, 600];
        let a = zoom_aspect(region, None).expect("aspect");
        for step in 0..=20 {
            let factor = 1.0 + step as f32 * 0.35;
            for (x, y) in [(0.0, 0.0), (1.0, 1.0), (0.5, 0.2), (0.9, 0.9)] {
                let (r, applied) = zoom_rect(region, a, view(factor, x, y)).expect("rect");
                assert!(r[0] >= 200 && r[1] >= 100, "{r:?}");
                assert!(r[0] + r[2] <= 1200 && r[1] + r[3] <= 700, "{r:?}");
                assert!(applied.factor >= 1.0 && applied.factor <= MAX_ZOOM);
                // Reading it back gives the same rectangle again (within a pixel).
                let back = zoom_of(region, a, r);
                let (again, _) = zoom_rect(region, a, back).expect("rect");
                for i in 0..4 {
                    assert!(
                        (i64::from(again[i]) - i64::from(r[i])).abs() <= 1,
                        "{r:?} {again:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn bad_input_is_held_or_refused() {
        assert!(zoom_rect([0, 0, 0, 100], 1.0, view(2.0, 0.5, 0.5)).is_none());
        assert!(zoom_rect(PIC, f64::NAN, view(2.0, 0.5, 0.5)).is_none());
        let a = zoom_aspect(PIC, None).expect("aspect");
        let (_, applied) = zoom_rect(PIC, a, view(99.0, f32::NAN, 0.5)).expect("rect");
        assert_eq!(applied.factor, MAX_ZOOM);
        assert!((applied.centre[0] - 0.5).abs() < 0.07);
    }
}
