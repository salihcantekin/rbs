//! A share's picture fitted to the host's limit and the guest's own *Send at most*
//! (ADR-0244 decisions 3 and 5), and the small rate ring both sides read their
//! connection line from (decision 8).

use std::collections::VecDeque;

use rbs_core::time::Timestamp;
use rbs_core::timing::FrameRate;

use super::guest_return::PictureLimit;
use super::guest_share::{MIN_SIDES, ShareVideo, default_bitrate};

/// The shorter sides *Send at most* takes (`guest.share` `max_short_side`).
pub const MAX_SHORT_SIDES: [u32; 4] = [360, 540, 720, 1080];
/// Long sides tried, largest first, when no encoder takes the fitted size.
const STEP_DOWN: [u32; 6] = [2560, 1920, 1280, 960, 640, 320];

/// `(w, h)` scaled down, aspect kept, so it fits the box `limit` and its shorter side
/// is at most `max_short`, rounded down to even. The minimums of [`MIN_SIDES`] win over
/// both: then the smallest even size with the aspect that meets them, never larger
/// than `(w, h)`.
pub fn fit_size(
    (w, h): (u32, u32),
    limit: Option<(u32, u32)>,
    max_short: Option<u32>,
) -> (u32, u32) {
    let (w64, h64) = (u64::from(w.max(1)), u64::from(h.max(1)));
    // scale = num / den, the least of 1, Lw / w, Lh / h and M / min(w, h).
    let (mut num, mut den) = (1_u64, 1_u64);
    let mut take = |n: u64, d: u64| {
        if n * den < num * d {
            (num, den) = (n, d);
        }
    };
    if let Some((lw, lh)) = limit {
        take(u64::from(lw), w64);
        take(u64::from(lh), h64);
    }
    if let Some(m) = max_short {
        take(u64::from(m), w64.min(h64));
    }
    let even = |v: u64| u32::try_from((v * num / den) & !1).unwrap_or(u32::MAX);
    let (fw, fh) = (even(w64), even(h64));
    let (long, short) = (fw.max(fh), fw.min(fh));
    if long >= MIN_SIDES.0 && short >= MIN_SIDES.1 {
        return (fw, fh);
    }
    // The least scale that meets both minimums: max(320 / long, 180 / short).
    let (pl, ps) = (w64.max(h64), w64.min(h64));
    let (n, d) = if u64::from(MIN_SIDES.0) * ps >= u64::from(MIN_SIDES.1) * pl {
        (u64::from(MIN_SIDES.0), pl)
    } else {
        (u64::from(MIN_SIDES.1), ps)
    };
    let up = |v: u64| {
        let s = (v * n).div_ceil(d);
        u32::try_from((s + 1) & !1).unwrap_or(u32::MAX)
    };
    (up(w64).min(w), up(h64).min(h))
}

/// How many canvas frames at `rate` the share sends one of: at least `step` (the
/// 60 fps cap of ADR-0205 decision 2), and for a host limit of `fps` the most whole
/// frames that keep the rate at or above it within 1 % (60 to 30 sends 30, 30 to 25
/// sends 30, 144 to 30 sends 36).
pub fn limit_step(rate: FrameRate, step: u32, fps: Option<u32>) -> u32 {
    let r = rate.per_second();
    let by_limit = fps.map_or(1, |l| {
        let n = u64::from(r.num()) * 101;
        let d = u64::from(r.den().max(1)) * u64::from(l.max(1)) * 100;
        u32::try_from(n / d).unwrap_or(u32::MAX)
    });
    step.max(by_limit).max(1)
}

/// The rate a share of a canvas at `rate` sends with `step`.
pub fn sent_rate(rate: FrameRate, step: u32) -> FrameRate {
    let r = rate.per_second();
    let den = u64::from(r.den()) * u64::from(step.max(1));
    let (mut num, mut den) = (u64::from(r.num()), den);
    let g = gcd(num, den);
    (num, den) = (num / g, den / g);
    // Kept as a 16-bit fraction for the info message: reduced, then scaled down.
    while num > u64::from(u16::MAX) || den > u64::from(u16::MAX) {
        num = num.div_ceil(2);
        den = den.div_ceil(2);
    }
    let ok = |v: u64| u32::try_from(v.max(1)).unwrap_or(1);
    FrameRate::new(ok(num), ok(den)).unwrap_or(rate)
}

fn gcd(a: u64, b: u64) -> u64 {
    if b == 0 { a.max(1) } else { gcd(b, a % b) }
}

/// A share's picture after the host's `limit` and `max_short` (ADR-0244 decision 3):
/// the fitted size, stepped down until `takes` holds (the planned size when none
/// does), the frame step for the limit's rate, and the default bitrate of the result;
/// `explicit` keeps a lower bitrate the share asked for. Unchanged without a limit
/// and without `max_short`.
pub fn fitted(
    planned: ShareVideo,
    rate: FrameRate,
    limit: Option<PictureLimit>,
    max_short: Option<u32>,
    explicit: bool,
    takes: &dyn Fn(u32, u32) -> bool,
) -> ShareVideo {
    if limit.is_none() && max_short.is_none() {
        return planned;
    }
    let first = fit_size(
        (planned.width, planned.height),
        limit.map(|l| (l.width, l.height)),
        max_short,
    );
    let long = first.0.max(first.1);
    let (width, height) = std::iter::once(first)
        .chain(
            STEP_DOWN
                .iter()
                .filter(|l| **l < long)
                .map(|l| fit_size(first, Some((*l, *l)), Some(*l * 9 / 16)))
                .filter(|(w, h)| w.max(h) >= &MIN_SIDES.0 && w.min(h) >= &MIN_SIDES.1),
        )
        .find(|(w, h)| takes(*w, *h))
        .unwrap_or((planned.width, planned.height));
    let step = limit_step(rate, planned.step, limit.map(|l| l.fps));
    let default = default_bitrate(width, height, sent_rate(rate, step));
    let bitrate_bps = if explicit {
        default.min(planned.bitrate_bps)
    } else {
        default
    };
    ShareVideo {
        width,
        height,
        bitrate_bps,
        step,
    }
}

/// The last samples of a byte counter, one per live look, and the rate over them
/// (ADR-0244 decision 8: five samples, 2 s at the 500 ms look).
#[derive(Debug, Default, Clone)]
pub struct RateRing {
    samples: VecDeque<(Timestamp, u64)>,
}

/// Samples a [`RateRing`] keeps.
const RING: usize = 5;

impl RateRing {
    /// Adds the counter's value at `now`. A counter that went back starts again.
    pub fn push(&mut self, now: Timestamp, bytes: u64) {
        if self.samples.back().is_some_and(|(_, b)| *b > bytes) {
            self.samples.clear();
        }
        if self.samples.len() == RING {
            self.samples.pop_front();
        }
        self.samples.push_back((now, bytes));
    }

    /// The rate over the kept samples in kbit/s, `None` before two samples.
    pub fn kbps(&self) -> Option<u32> {
        let (t0, b0) = *self.samples.front()?;
        let (t1, b1) = *self.samples.back()?;
        let micros = t1.saturating_since(t0).as_micros();
        if micros == 0 {
            return None;
        }
        // bytes * 8 bits / (micros / 1e6) / 1000 = bytes * 8000 / micros.
        let kbps = u128::from(b1 - b0) * 8_000 / micros;
        Some(u32::try_from(kbps).unwrap_or(u32::MAX))
    }

    /// Forgets the samples (the session ended).
    pub fn clear(&mut self) {
        self.samples.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rate(num: u32, den: u32) -> FrameRate {
        FrameRate::new(num, den).unwrap()
    }

    #[test]
    fn the_size_fits_the_box_and_the_shorter_side() {
        assert_eq!(fit_size((1920, 1080), Some((1280, 720)), None), (1280, 720));
        assert_eq!(
            fit_size((1080, 1920), Some((1920, 1080)), None),
            (606, 1080)
        );
        assert_eq!(
            fit_size((1920, 1080), Some((3840, 2160)), None),
            (1920, 1080)
        );
        assert_eq!(
            fit_size((1920, 1080), Some((1920, 1920)), Some(720)),
            (1280, 720)
        );
        assert_eq!(fit_size((1920, 1080), None, Some(540)), (960, 540));
        assert_eq!(fit_size((1920, 1080), None, None), (1920, 1080));
    }

    #[test]
    fn the_minimums_win_over_the_box() {
        // A 100 x 100 box would give 100 x 56: the least 16:9 size is 320 x 180.
        assert_eq!(fit_size((1920, 1080), Some((100, 100)), None), (320, 180));
        // A tall picture: the short side 180 wins, the long side follows the aspect.
        assert_eq!(fit_size((1080, 1920), Some((100, 100)), None), (180, 320));
    }

    #[test]
    fn every_fitted_size_is_even_and_inside_the_box_unless_the_minimums_win() {
        for (w, h) in [
            (1920, 1080),
            (1080, 1920),
            (3840, 2160),
            (1280, 1024),
            (2560, 1080),
        ] {
            for (lw, lh) in [
                (1920, 1080),
                (1280, 720),
                (1080, 1920),
                (640, 360),
                (7680, 4320),
            ] {
                let (fw, fh) = fit_size((w, h), Some((lw, lh)), None);
                assert!(
                    fw % 2 == 0 && fh % 2 == 0,
                    "{w}x{h} in {lw}x{lh}: {fw}x{fh}"
                );
                assert!(fw <= w && fh <= h);
                let minimum = fw.max(fh) <= MIN_SIDES.0 + 2 || fw.min(fh) <= MIN_SIDES.1 + 2;
                assert!(
                    minimum || (fw <= lw && fh <= lh),
                    "{w}x{h} in {lw}x{lh}: {fw}x{fh}"
                );
            }
        }
    }

    #[test]
    fn the_step_keeps_the_rate_at_or_above_the_limit() {
        assert_eq!(limit_step(rate(60, 1), 1, Some(30)), 2);
        assert_eq!(limit_step(rate(60_000, 1_001), 1, Some(30)), 2);
        assert_eq!(limit_step(rate(30, 1), 1, Some(30)), 1);
        assert_eq!(
            limit_step(rate(30, 1), 1, Some(25)),
            1,
            "15 fps would look worse"
        );
        assert_eq!(limit_step(rate(144, 1), 3, Some(30)), 4, "36 fps");
        assert_eq!(limit_step(rate(120, 1), 2, None), 2, "the 60 fps cap stays");
        assert_eq!(sent_rate(rate(60_000, 1_001), 2), rate(30_000, 1_001));
        assert_eq!(sent_rate(rate(144, 1), 4), rate(36, 1));
    }

    #[test]
    fn the_fitted_picture_steps_down_for_the_encoder_and_takes_its_bitrate() {
        let planned = ShareVideo {
            width: 3840,
            height: 2160,
            bitrate_bps: 16_000_000,
            step: 1,
        };
        let limit = Some(PictureLimit {
            width: 1920,
            height: 1080,
            fps: 30,
        });
        let all = |_: u32, _: u32| true;
        let v = fitted(planned, rate(60, 1), limit, None, false, &all);
        assert_eq!(
            (v.width, v.height, v.step, v.bitrate_bps),
            (1920, 1080, 2, 5_000_000)
        );
        let small = |w: u32, _: u32| w <= 1280;
        let v = fitted(planned, rate(60, 1), limit, None, false, &small);
        assert_eq!((v.width, v.height), (1280, 720));
        let none = |_: u32, _: u32| false;
        let v = fitted(planned, rate(60, 1), limit, None, false, &none);
        assert_eq!(
            (v.width, v.height),
            (3840, 2160),
            "no smaller size fits: planned"
        );
        let low = ShareVideo {
            bitrate_bps: 1_000_000,
            ..planned
        };
        let v = fitted(low, rate(30, 1), limit, None, true, &all);
        assert_eq!(
            v.bitrate_bps, 1_000_000,
            "an explicit lower bitrate is kept"
        );
        assert_eq!(
            fitted(planned, rate(30, 1), None, None, false, &all),
            planned
        );
    }

    #[test]
    fn the_ring_rate_is_over_its_last_five_samples() {
        let t = |ms: u64| Timestamp::from_nanos(ms * 1_000_000);
        let mut ring = RateRing::default();
        assert_eq!(ring.kbps(), None);
        ring.push(t(0), 0);
        assert_eq!(ring.kbps(), None);
        for i in 1..=6 {
            ring.push(t(i * 500), i * 62_500);
        }
        // 1 Mbit/s: 62 500 bytes per 500 ms.
        assert_eq!(ring.kbps(), Some(1_000));
        ring.push(t(3_500), 10);
        assert_eq!(ring.kbps(), None, "a counter that went back starts again");
    }
}
