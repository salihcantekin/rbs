//! The live state RBS shows while no window does, and the tray icon's picture of it on
//! Windows (ADR-0056 decisions 7 and 8). Pure: the Windows adapter draws the icon from
//! these pixels, and `rbs-app` keeps the settings and the quit rules.

/// The live state shown without a window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LiveState {
    /// A stream runs.
    pub streaming: bool,
    /// A recording runs.
    pub recording: bool,
    /// A problem went to the error bar and the window has not been shown since.
    pub problem: bool,
    /// Every running recording is paused (ADR-0124).
    pub paused: bool,
    /// The stream is on hold (ADR-0124).
    pub held: bool,
}

/// What the app's icon shows (ADR-0056 decision 7 and its 2026-12-16 addition).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Badge {
    /// Words on a red pill: [`badge_text`].
    Text(&'static str),
    /// A pause sign on a yellow disc: everything that runs is paused or on hold.
    Paused,
}

/// The badge for `state`, `None` for the plain icon. A stream that is not on hold
/// shows "LIVE", else a recording that is not paused "REC"; when every running output
/// is paused or on hold, the pause sign. A problem shows as words with "!" ("REC !"
/// also while paused), so it is never hidden behind the pause sign.
pub fn badge(state: LiveState) -> Option<Badge> {
    let flowing = (state.streaming && !state.held) || (state.recording && !state.paused);
    if (state.streaming || state.recording) && !flowing && !state.problem {
        return Some(Badge::Paused);
    }
    if !state.problem && state.streaming && state.held {
        // On hold, with a recording that runs: the recording is what is live.
        return Some(Badge::Text("REC"));
    }
    badge_text(state).map(Badge::Text)
}

/// The tray icon's variant on Windows: shapes, not colour alone (ADR-0056 decision 7).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayGlyph {
    /// The RBS icon: nothing live.
    Idle,
    /// With a recording dot.
    Recording,
    /// With a broadcast glyph.
    Live,
}

/// The tray icon's variant and whether it carries the warning mark.
pub fn tray_state(state: LiveState) -> (TrayGlyph, bool) {
    let glyph = if state.streaming {
        TrayGlyph::Live
    } else if state.recording {
        TrayGlyph::Recording
    } else {
        TrayGlyph::Idle
    };
    (glyph, state.problem)
}

/// The live red of the tray icon and the taskbar badge.
const LIVE_RGBA: [u8; 4] = [0xe5, 0x48, 0x4d, 0xff];

/// Width and height of the tray icon's pixels.
pub const TRAY_ICON_SIZE: u32 = 32;

/// The tray icon's RGBA pixels (ADR-0056 decision 7): a neutral disc for RBS, a filled
/// dot while recording, a dot with a ring around it (broadcast) while live, and a
/// warning triangle for a problem. The marks differ in shape, not only in colour (U7).
pub fn tray_pixels(glyph: TrayGlyph, warning: bool) -> Vec<u8> {
    const NEUTRAL: [u8; 4] = [0x9c, 0xa3, 0xaf, 0xff];
    const OUTLINE: [u8; 4] = [0x37, 0x41, 0x51, 0xff];
    const LIVE: [u8; 4] = LIVE_RGBA;
    const WARN: [u8; 4] = [0xf5, 0xa5, 0x24, 0xff];
    const WHITE: [u8; 4] = [0xff, 0xff, 0xff, 0xff];
    let n = TRAY_ICON_SIZE as usize;
    let mut px = vec![0u8; n * n * 4];
    let dist = |x: usize, y: usize, cx: f32, cy: f32| {
        let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
        (dx * dx + dy * dy).sqrt()
    };
    for y in 0..n {
        for x in 0..n {
            let mut c = [0u8; 4];
            // RBS: a disc with an outline.
            let d = dist(x, y, 14.0, 14.0);
            if d <= 13.0 {
                c = if d > 11.5 { OUTLINE } else { NEUTRAL };
            }
            // The live state, bottom right, on a white backing so it reads on any
            // taskbar.
            let b = dist(x, y, 24.0, 24.0);
            match glyph {
                TrayGlyph::Idle => {}
                TrayGlyph::Recording => {
                    if b <= 8.0 {
                        c = if b > 6.0 { WHITE } else { LIVE };
                    }
                }
                TrayGlyph::Live => {
                    if b <= 8.0 {
                        c = if b <= 3.0 || (5.0..=7.0).contains(&b) {
                            LIVE
                        } else {
                            WHITE
                        };
                    }
                }
            }
            // A problem: a triangle at the top right.
            if warning {
                let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
                // Apex (25, 1), base y = 13 from x = 18 to 32.
                if (1.0..=13.0).contains(&fy) && (fx - 25.0).abs() <= (fy - 1.0) * 7.0 / 12.0 {
                    c = WARN;
                }
            }
            let i = (y * n + x) * 4;
            px[i..i + 4].copy_from_slice(&c);
        }
    }
    px
}

/// The badge text for the live state (ADR-0056 decisions 7 and 8): "LIVE" while a
/// stream runs, "REC" while only a recording runs, with "!" added for a problem;
/// `None` when nothing is live and nothing is wrong; the pause flag is not read here
/// (see [`badge`]). The Dock tile shows it on macOS;
/// on Windows [`badge_pixels`] draws it on the taskbar button's icon (a window icon
/// carries no text for screen readers; the tray tooltip still names the state).
pub fn badge_text(state: LiveState) -> Option<&'static str> {
    match (state.streaming, state.recording, state.problem) {
        (true, _, false) => Some("LIVE"),
        (true, _, true) => Some("LIVE !"),
        (false, true, false) => Some("REC"),
        (false, true, true) => Some("REC !"),
        (false, false, true) => Some("!"),
        (false, false, false) => None,
    }
}

/// Badge text as the system's font drew it: coverage from 0 (none) to 255 (full),
/// `width` x `height`, rows top to bottom, cropped to its ink.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextMask {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// One coverage byte per pixel.
    pub coverage: Vec<u8>,
}

/// The font size (em height, pixels) the badge text is drawn at for an icon of
/// `size` pixels: a quarter of the icon, so the RBS icon stays visible.
pub fn badge_font_px(size: u32) -> u32 {
    ((size as f32 * 0.25).round() as u32).max(6)
}

/// The taskbar button's picture on Windows, the Dock badge's counterpart (ADR-0056
/// decision 7, addition of 2026-12-16): `base`, the RBS icon as `size` x `size` RGBA
/// pixels (straight alpha), with `text` ([`badge_text`] drawn by the system's font at
/// [`badge_font_px`]) in white on a red pill at the top right, as the Dock draws it on
/// macOS. `None` when `base` or `text` has the wrong length. The pill's round ends are
/// smoothed with 4 x 4 samples per pixel; the text keeps the font's own smoothing,
/// placed on whole pixels. It runs only when the state changes.
pub fn badge_pixels(base: &[u8], size: u32, text: &TextMask, look: BadgeLook) -> Option<Vec<u8>> {
    let n = size as usize;
    let area = |w: usize, h: usize| w.checked_mul(h);
    if n == 0 || area(n, n).and_then(|v| v.checked_mul(4)) != Some(base.len()) {
        return None;
    }
    let (tw, th) = (text.width as usize, text.height as usize);
    if area(tw, th) != Some(text.coverage.len()) {
        return None;
    }
    // The pill: the ink plus padding, at least as wide as high, never past the icon.
    let pad_y = ((th as f32 * 0.4).round() as usize).max(1);
    let h = (th + 2 * pad_y).min(n);
    let pad_x = ((h as f32 * 0.28).round() as usize).max(1);
    let w = (tw + 2 * pad_x).max(h).min(n);
    let left = n - w;
    let (ox, oy) = (
        left as isize + (w as isize - tw as isize) / 2,
        ((h - th.min(h)) / 2) as isize,
    );
    let rad = h as f32 / 2.0;
    let mut px = base.to_vec();
    const SUB: usize = 4;
    for y in 0..h {
        for x in left..n {
            // The pill's coverage of this pixel.
            let mut inside = 0;
            for sy in 0..SUB {
                for sx in 0..SUB {
                    let fx = x as f32 + (sx as f32 + 0.5) / SUB as f32;
                    let fy = y as f32 + (sy as f32 + 0.5) / SUB as f32;
                    let cx = fx.clamp(left as f32 + rad, (n as f32 - rad).max(left as f32 + rad));
                    if (fx - cx).powi(2) + (fy - rad).powi(2) <= rad * rad {
                        inside += 1;
                    }
                }
            }
            if inside == 0 {
                continue;
            }
            let a = inside as f32 / (SUB * SUB) as f32;
            // White text over the red, by the font's coverage.
            let (tx, ty) = (x as isize - ox, y as isize - oy);
            let t = if (0..tw as isize).contains(&tx) && (0..th as isize).contains(&ty) {
                f32::from(text.coverage[ty as usize * tw + tx as usize]) / 255.0
            } else {
                0.0
            };
            let i = (y * n + x) * 4;
            let ba = f32::from(px[i + 3]) / 255.0;
            let out_a = a + ba * (1.0 - a);
            for k in 0..3 {
                let top = f32::from(look.fill[k]) * (1.0 - t) + f32::from(look.ink[k]) * t;
                let c = (top * a + f32::from(px[i + k]) * ba * (1.0 - a)) / out_a;
                px[i + k] = c.round() as u8;
            }
            px[i + 3] = (out_a * 255.0).round() as u8;
        }
    }
    Some(px)
}

/// A badge's pill colour and its mark's colour, sRGB.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BadgeLook {
    /// The pill.
    pub fill: [u8; 3],
    /// The words or the pause sign.
    pub ink: [u8; 3],
}

impl BadgeLook {
    /// White words on the tray icon's live red, like the Dock's badge.
    pub const TEXT: Self = Self {
        fill: [LIVE_RGBA[0], LIVE_RGBA[1], LIVE_RGBA[2]],
        ink: [0xff, 0xff, 0xff],
    };
    /// A dark pause sign on yellow (macOS system yellow): paused, not live.
    pub const PAUSED: Self = Self {
        fill: [0xff, 0xcc, 0x00],
        ink: [0x1c, 0x1c, 0x1e],
    };

    /// The look of `badge`.
    pub const fn of(badge: Badge) -> Self {
        match badge {
            Badge::Text(_) => Self::TEXT,
            Badge::Paused => Self::PAUSED,
        }
    }
}

/// The pause sign as a mark for [`badge_pixels`], the size of the badge words' capital
/// letters for an icon of `size`: two upright bars.
pub fn pause_mask(size: u32) -> TextMask {
    let h = ((badge_font_px(size) as f32 * 0.72).round() as u32).max(4);
    let bar = ((h as f32 * 0.3).round() as u32).max(1);
    let gap = bar;
    let width = 2 * bar + gap;
    let coverage = (0..h)
        .flat_map(|_| (0..width).map(|x| if x < bar || x >= bar + gap { 255 } else { 0 }))
        .collect();
    TextMask {
        width,
        height: h,
        coverage,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_variants_differ_in_shape() {
        let n = TRAY_ICON_SIZE as usize;
        let len = n * n * 4;
        // Opaque pixels only, so colour alone cannot tell the variants apart.
        let shape = |px: &[u8]| -> Vec<bool> { px.chunks(4).map(|p| p[3] != 0).collect() };
        let colours =
            |px: &[u8]| -> Vec<[u8; 3]> { px.chunks(4).map(|p| [p[0], p[1], p[2]]).collect() };
        let idle = tray_pixels(TrayGlyph::Idle, false);
        let rec = tray_pixels(TrayGlyph::Recording, false);
        let live = tray_pixels(TrayGlyph::Live, false);
        let warn = tray_pixels(TrayGlyph::Live, true);
        for p in [&idle, &rec, &live, &warn] {
            assert_eq!(p.len(), len);
        }
        assert_ne!(shape(&idle), shape(&rec));
        assert_ne!(shape(&idle), shape(&warn));
        // Recording and live share an outline, so their inner shapes must differ:
        // count the live-coloured pixels.
        let red = |px: &[u8]| {
            colours(px)
                .iter()
                .filter(|c| **c == [0xe5, 0x48, 0x4d])
                .count()
        };
        assert_ne!(red(&rec), red(&live));
        // The warning keeps the live mark.
        assert!(red(&warn) > 0);
    }

    fn every_state() -> Vec<LiveState> {
        let mut all = Vec::new();
        for streaming in [false, true] {
            for recording in [false, true] {
                for problem in [false, true] {
                    for paused in [false, true] {
                        for held in [false, true] {
                            all.push(LiveState {
                                streaming,
                                recording,
                                problem,
                                paused,
                                held,
                            });
                        }
                    }
                }
            }
        }
        all
    }

    /// A grey opaque square as the icon.
    fn base(size: u32) -> Vec<u8> {
        [0x40, 0x40, 0x40, 0xff].repeat((size * size) as usize)
    }

    /// A stand-in for the system font: full ink, `chars` letters of 0.6 em each, cap
    /// height 0.72 em.
    fn mask(chars: usize, size: u32) -> TextMask {
        let em = badge_font_px(size) as f32;
        let (width, height) = (((chars as f32) * em * 0.6) as u32, (em * 0.72) as u32);
        TextMask {
            width,
            height,
            coverage: vec![255; (width * height) as usize],
        }
    }

    #[test]
    fn badge_text_matches_the_dock() {
        let s = |streaming, recording, problem| LiveState {
            streaming,
            recording,
            problem,
            paused: false,
            held: false,
        };
        assert_eq!(badge_text(s(false, false, false)), None);
        assert_eq!(badge_text(s(false, true, false)), Some("REC"));
        assert_eq!(badge_text(s(true, false, false)), Some("LIVE"));
        assert_eq!(badge_text(s(true, true, false)), Some("LIVE"));
        assert_eq!(badge_text(s(true, true, true)), Some("LIVE !"));
        assert_eq!(badge_text(s(false, true, true)), Some("REC !"));
        assert_eq!(badge_text(s(false, false, true)), Some("!"));
        // 7 of the 8 states without the pause flag have words.
        let words = every_state()
            .into_iter()
            .filter(|s| !s.paused && !s.held && badge_text(*s).is_some())
            .count();
        assert_eq!(words, 7);
    }

    #[test]
    fn pause_shows_only_for_a_quiet_paused_recording() {
        let s = |streaming, recording, problem, paused| LiveState {
            streaming,
            recording,
            problem,
            paused,
            held: false,
        };
        assert_eq!(badge(s(false, true, false, true)), Some(Badge::Paused));
        // A stream wins, a problem shows its words, no recording means no pause.
        assert_eq!(badge(s(true, true, false, true)), Some(Badge::Text("LIVE")));
        assert_eq!(
            badge(s(false, true, true, true)),
            Some(Badge::Text("REC !"))
        );
        assert_eq!(badge(s(false, false, false, true)), None);
        assert_eq!(
            badge(s(false, true, false, false)),
            Some(Badge::Text("REC"))
        );
        // Stream on hold.
        let h = |recording, paused| LiveState {
            streaming: true,
            recording,
            paused,
            held: true,
            problem: false,
        };
        assert_eq!(badge(h(false, false)), Some(Badge::Paused));
        assert_eq!(badge(h(true, true)), Some(Badge::Paused));
        assert_eq!(badge(h(true, false)), Some(Badge::Text("REC")));
        assert_eq!(
            badge(LiveState {
                problem: true,
                ..h(false, false)
            }),
            Some(Badge::Text("LIVE !"))
        );
        // Stopped: nothing, whatever stale pause or hold flags say.
        for st in every_state()
            .into_iter()
            .filter(|s| !s.streaming && !s.recording)
        {
            assert_eq!(badge(st).is_some(), st.problem, "{st:?}");
        }
        assert_eq!(BadgeLook::of(Badge::Paused), BadgeLook::PAUSED);
        assert_eq!(BadgeLook::of(Badge::Text("REC")), BadgeLook::TEXT);
        assert_ne!(BadgeLook::PAUSED.fill, BadgeLook::TEXT.fill);
    }

    #[test]
    fn badge_picture_sits_top_right_and_keeps_the_icon() {
        for size in [16, 20, 24, 32, 40, 48, 64, 256] {
            let n = size as usize;
            let b = base(size);
            assert_eq!(
                badge_pixels(&b[4..], size, &mask(4, size), BadgeLook::TEXT),
                None
            );
            let mut bad = mask(4, size);
            bad.coverage.pop();
            assert_eq!(badge_pixels(&b, size, &bad, BadgeLook::TEXT), None);
            for chars in [1, 3, 4] {
                let px =
                    badge_pixels(&b, size, &mask(chars, size), BadgeLook::TEXT).expect("a badge");
                assert_eq!(px.len(), b.len());
                let (mut left, mut bottom, mut white) = (n, 0, 0);
                let (mut top_right, mut right_edge) = (false, false);
                for y in 0..n {
                    for x in 0..n {
                        let i = (y * n + x) * 4;
                        if px[i..i + 4] != b[i..i + 4] {
                            left = left.min(x);
                            bottom = bottom.max(y);
                            top_right |= y == 0 && x >= n / 2;
                            right_edge |= x == n - 1;
                        }
                        if px[i + 1] > 0x90 {
                            white += 1;
                        }
                    }
                }
                // Top right, at most about a third of the icon high, and the RBS
                // icon stays visible: the lower part, and from 32 px the left fifth
                // (a 24 px icon has room for little more than the word).
                assert!(top_right && right_edge, "{chars} {size}");
                // The 16 px small icon keeps a readable font, so half of it.
                let limit = if size < 24 { 52 } else { 36 };
                assert!(bottom * 100 < n * limit, "{chars} {size}: bottom {bottom}");
                assert!(size < 32 || left * 5 >= n, "{chars} {size}: left {left}");
                assert!(white > 0, "{chars} {size}");
                assert!(px.chunks(4).all(|p| p[3] == 0xff));
            }
        }
    }

    #[test]
    fn pause_sign_is_two_bars_on_a_yellow_disc() {
        for size in [16, 24, 32, 48, 256] {
            let m = pause_mask(size);
            assert_eq!(m.coverage.len(), (m.width * m.height) as usize);
            // A gap column between two bars.
            let row = &m.coverage[..m.width as usize];
            assert_eq!(row[0], 255);
            assert_eq!(row[row.len() - 1], 255);
            assert!(row.contains(&0));
            let px = badge_pixels(&base(size), size, &m, BadgeLook::PAUSED).expect("a badge");
            let n = size as usize;
            // The top right corner area holds yellow; the bottom left is the icon.
            let yellow = px
                .chunks(4)
                .filter(|p| p[..3] == BadgeLook::PAUSED.fill)
                .count();
            assert!(yellow > 0, "{size}");
            let last = (n * n - n) * 4;
            assert_eq!(px[last..last + 4], base(size)[last..last + 4]);
        }
    }

    #[test]
    fn badge_text_wider_than_the_icon_is_clipped_not_a_panic() {
        let wide = TextMask {
            width: 100,
            height: 30,
            coverage: vec![128; 3000],
        };
        for size in [16, 24] {
            let px = badge_pixels(&base(size), size, &wide, BadgeLook::TEXT).expect("a badge");
            assert_eq!(px.len(), (size * size * 4) as usize);
        }
        let empty = TextMask {
            width: 0,
            height: 0,
            coverage: Vec::new(),
        };
        assert!(badge_pixels(&base(32), 32, &empty, BadgeLook::TEXT).is_some());
    }
}
