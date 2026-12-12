//! Procedural still and seamlessly-tileable animated backgrounds for the built-in
//! Library samples (ADR-0074 decision 6, ADR-0150).
//!
//! Every animated background is mathematically periodic along its scroll axis so the
//! compositor's looping wrap has no visible seam at any resolution.

use std::f32::consts::TAU;

use crate::still::{coverage, fill, lerp};

fn clamp01(v: f32) -> f32 {
    v.clamp(0.0, 1.0)
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = clamp01((x - edge0) / (edge1 - edge0));
    t * t * (3.0 - 2.0 * t)
}

/// Shortest signed distance on the unit circle `[0, 1)`.
fn wrap_delta(a: f32, b: f32) -> f32 {
    let mut d = a - b;
    if d > 0.5 {
        d -= 1.0;
    } else if d < -0.5 {
        d += 1.0;
    }
    d
}

/// Adds a premultiplied-like soft colour tint onto an opaque sRGB base.
fn add_glow(base: [u8; 4], glow: [u8; 3], weight: f32) -> [u8; 4] {
    let w = clamp01(weight);
    [
        (f32::from(base[0]) + f32::from(glow[0]) * w)
            .min(255.0)
            .round() as u8,
        (f32::from(base[1]) + f32::from(glow[1]) * w)
            .min(255.0)
            .round() as u8,
        (f32::from(base[2]) + f32::from(glow[2]) * w)
            .min(255.0)
            .round() as u8,
        255,
    ]
}

/// Generates one of the extended built-in backgrounds, or `None` if `id` is not here.
pub(crate) fn background_picture(id: &str, w: u32, h: u32) -> Option<Vec<u8>> {
    Some(match id {
        "midnight" => midnight(w, h),
        "studio-warm" => studio_warm(w, h),
        "forest" => forest(w, h),
        "blueprint" => blueprint(w, h),
        "drift-aurora" => drift_aurora(w, h),
        "moving-grid" => moving_grid(w, h),
        "starfield" => starfield(w, h),
        "flowing-waves" => flowing_waves(w, h),
        "floating-bokeh" => floating_bokeh(w, h),
        _ => return None,
    })
}

fn midnight(w: u32, h: u32) -> Vec<u8> {
    let (wf, hf) = (w as f32, h as f32);
    fill(w, h, |x, y| {
        let u = (x as f32 + 0.5) / wf;
        let v = (y as f32 + 0.5) / hf;
        let base = lerp([10, 14, 34, 255], [18, 22, 48, 255], v);
        let dx = (u - 0.5) * 1.15;
        let dy = (v - 0.36) * 1.45;
        let glow = (1.0 - (dx * dx + dy * dy).sqrt()).max(0.0).powf(1.8);
        let px = lerp(base, [42, 82, 162, 255], glow * 0.72);
        let corner_dx = (u - 0.85) * 1.4;
        let corner_dy = (v - 0.88) * 1.6;
        let accent = (1.0 - (corner_dx * corner_dx + corner_dy * corner_dy).sqrt())
            .max(0.0)
            .powf(2.0);
        add_glow(px, [66, 48, 130], accent * 0.35)
    })
}

fn studio_warm(w: u32, h: u32) -> Vec<u8> {
    let (wf, hf) = (w as f32, h as f32);
    fill(w, h, |x, y| {
        let u = (x as f32 + 0.5) / wf;
        let v = (y as f32 + 0.5) / hf;
        let base = lerp([28, 20, 22, 255], [16, 13, 18, 255], v);
        let kx = (u - 0.24) * 1.2;
        let ky = (v - 0.26) * 1.35;
        let key = (1.0 - (kx * kx + ky * ky).sqrt()).max(0.0).powf(1.7);
        let px = lerp(base, [178, 96, 46, 255], key * 0.55);
        let fx = (u - 0.82) * 1.35;
        let fy = (v - 0.80) * 1.5;
        let fill_glow = (1.0 - (fx * fx + fy * fy).sqrt()).max(0.0).powf(2.0);
        add_glow(px, [98, 46, 86], fill_glow * 0.4)
    })
}

fn forest(w: u32, h: u32) -> Vec<u8> {
    let (wf, hf) = (w as f32, h as f32);
    fill(w, h, |x, y| {
        let u = (x as f32 + 0.5) / wf;
        let v = (y as f32 + 0.5) / hf;
        let t = clamp01(u * 0.55 + v * 0.45);
        let base = if t < 0.55 {
            lerp([10, 28, 26, 255], [18, 56, 48, 255], t / 0.55)
        } else {
            lerp([18, 56, 48, 255], [14, 36, 44, 255], (t - 0.55) / 0.45)
        };
        let dx = (u - 0.72) * 1.25;
        let dy = (v - 0.25) * 1.45;
        let mist = (1.0 - (dx * dx + dy * dy).sqrt()).max(0.0).powf(1.9);
        add_glow(base, [46, 148, 126], mist * 0.45)
    })
}

fn blueprint(w: u32, h: u32) -> Vec<u8> {
    let (wf, hf) = (w as f32, h as f32);
    let scale = hf / 1080.0;
    let cell = (48.0 * scale).max(6.0);
    let major = cell * 4.0;
    let line_w = (1.25 * scale).max(0.75);
    fill(w, h, |x, y| {
        let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
        let (u, v) = (px / wf, py / hf);
        let dx = (u - 0.5) * 1.2;
        let dy = (v - 0.5) * 1.2;
        let vig = (1.0 - (dx * dx + dy * dy).sqrt() * 0.75).clamp(0.35, 1.0);
        let base = lerp([12, 18, 30, 255], [22, 34, 56, 255], vig);
        let dist = |pos: f32, step: f32| {
            let m = pos % step;
            m.min(step - m)
        };
        let minor_cov = coverage(dist(px, cell).min(dist(py, cell)) - line_w * 0.5);
        let major_cov = coverage(dist(px, major).min(dist(py, major)) - line_w * 0.85);
        let c1 = lerp(base, [44, 68, 108, 255], minor_cov * 0.45 * vig);
        lerp(c1, [82, 134, 204, 255], major_cov * 0.65 * vig)
    })
}

/// Horizontally periodic aurora ribbons (100% seamless along X).
fn drift_aurora(w: u32, h: u32) -> Vec<u8> {
    let (wf, hf) = (w as f32, h as f32);
    fill(w, h, |x, y| {
        let u = (x as f32 + 0.5) / wf;
        let v = (y as f32 + 0.5) / hf;
        let a = u * TAU;
        let sky = lerp([9, 13, 32, 255], [16, 22, 46, 255], v);

        // First curtain: emerald-teal wave.
        let c1_y = 0.42 + 0.12 * a.sin() + 0.05 * (2.0 * a + 1.1).sin();
        let d1 = (v - c1_y).abs() / 0.22;
        let band1 = (1.0 - d1).max(0.0).powf(2.2) * (0.65 + 0.35 * (a + 0.7).cos());

        // Second curtain: violet-indigo wave.
        let c2_y = 0.56 + 0.10 * (a + 2.2).sin() + 0.06 * (3.0 * a - 0.6).sin();
        let d2 = (v - c2_y).abs() / 0.24;
        let band2 = (1.0 - d2).max(0.0).powf(2.0) * (0.6 + 0.4 * (2.0 * a - 1.0).sin());

        let px = add_glow(sky, [32, 208, 178], band1 * 0.62);
        add_glow(px, [132, 74, 232], band2 * 0.52)
    })
}

/// Vertically periodic glowing studio grid (100% seamless along Y).
fn moving_grid(w: u32, h: u32) -> Vec<u8> {
    let (wf, hf) = (w as f32, h as f32);
    let cells_y = 12.0_f32;
    let cells_x = (cells_y * (wf / hf)).round().max(4.0);
    let cell_h = hf / cells_y;
    let cell_w = wf / cells_x;
    let line_w = (cell_h * 0.022).max(0.75);
    let node_r = (cell_h * 0.055).max(1.2);
    fill(w, h, |x, y| {
        let u = (x as f32 + 0.5) / wf;
        let v = (y as f32 + 0.5) / hf;
        let wave = 0.5 + 0.5 * (v * TAU).sin();
        let base = lerp([12, 16, 28, 255], [20, 28, 50, 255], wave * 0.65);

        let gx = (u * cells_x).fract();
        let gy = (v * cells_y).fract();
        let dx = gx.min(1.0 - gx) * cell_w;
        let dy = gy.min(1.0 - gy) * cell_h;

        let line = coverage(dx.min(dy) - line_w);
        let node = coverage((dx * dx + dy * dy).sqrt() - node_r);

        let brightness = 0.55 + 0.45 * wave;
        let c1 = lerp(base, [46, 108, 178, 255], line * 0.55 * brightness);
        add_glow(c1, [96, 192, 255], node * 0.75 * brightness)
    })
}

/// Horizontally periodic deep-space starfield with nebula (100% seamless along X).
fn starfield(w: u32, h: u32) -> Vec<u8> {
    // Deterministic star catalogue: (u, v, radius_fraction_of_h, warm_tint, brightness).
    const STARS: [(f32, f32, f32, f32, f32); 36] = [
        (0.03, 0.14, 0.0028, 0.1, 0.95),
        (0.07, 0.62, 0.0020, 0.8, 0.70),
        (0.11, 0.34, 0.0036, 0.3, 1.00),
        (0.14, 0.81, 0.0018, 0.5, 0.65),
        (0.18, 0.21, 0.0024, 0.9, 0.85),
        (0.22, 0.49, 0.0032, 0.2, 0.90),
        (0.26, 0.74, 0.0022, 0.6, 0.75),
        (0.29, 0.12, 0.0019, 0.4, 0.68),
        (0.33, 0.57, 0.0040, 0.15, 1.00),
        (0.36, 0.29, 0.0021, 0.85, 0.72),
        (0.40, 0.88, 0.0026, 0.3, 0.80),
        (0.43, 0.42, 0.0018, 0.5, 0.62),
        (0.47, 0.17, 0.0034, 0.75, 0.92),
        (0.50, 0.68, 0.0023, 0.2, 0.78),
        (0.54, 0.37, 0.0029, 0.9, 0.88),
        (0.58, 0.84, 0.0020, 0.4, 0.70),
        (0.61, 0.09, 0.0035, 0.1, 0.95),
        (0.65, 0.53, 0.0022, 0.7, 0.74),
        (0.68, 0.26, 0.0019, 0.3, 0.65),
        (0.72, 0.76, 0.0038, 0.85, 0.96),
        (0.75, 0.44, 0.0025, 0.2, 0.82),
        (0.79, 0.15, 0.0021, 0.6, 0.72),
        (0.82, 0.64, 0.0031, 0.15, 0.90),
        (0.86, 0.31, 0.0023, 0.8, 0.76),
        (0.89, 0.89, 0.0027, 0.4, 0.84),
        (0.93, 0.51, 0.0019, 0.5, 0.68),
        (0.96, 0.22, 0.0033, 0.25, 0.92),
        (0.98, 0.71, 0.0021, 0.9, 0.74),
        (0.05, 0.43, 0.0017, 0.3, 0.58),
        (0.16, 0.66, 0.0026, 0.7, 0.80),
        (0.31, 0.82, 0.0018, 0.2, 0.60),
        (0.45, 0.59, 0.0024, 0.85, 0.76),
        (0.56, 0.19, 0.0020, 0.4, 0.66),
        (0.70, 0.39, 0.0027, 0.1, 0.84),
        (0.84, 0.79, 0.0018, 0.6, 0.64),
        (0.91, 0.11, 0.0022, 0.8, 0.72),
    ];
    let (wf, hf) = (w as f32, h as f32);
    let aspect = wf / hf;
    fill(w, h, |x, y| {
        let u = (x as f32 + 0.5) / wf;
        let v = (y as f32 + 0.5) / hf;
        let a = u * TAU;
        let sky = lerp([7, 10, 22, 255], [12, 16, 34, 255], v);
        let neb1 = (0.5 + 0.5 * (a + 0.4).sin()) * (1.0 - ((v - 0.38) / 0.38).abs()).max(0.0);
        let neb2 = (0.5 + 0.5 * (2.0 * a - 0.9).cos()) * (1.0 - ((v - 0.64) / 0.34).abs()).max(0.0);
        let mut px = add_glow(sky, [32, 46, 108], neb1 * neb1 * 0.55);
        px = add_glow(px, [20, 74, 96], neb2 * neb2 * 0.42);

        for &(su, sv, sr, tint, bright) in &STARS {
            let dx = wrap_delta(u, su) * aspect;
            let dy = v - sv;
            let r = sr.max(1.0 / hf);
            let dist = (dx * dx + dy * dy).sqrt();
            if dist < r * 4.0 {
                let core = smoothstep(r * 1.1, 0.0, dist);
                let halo = smoothstep(r * 4.0, 0.0, dist).powf(2.2) * 0.45;
                let glow_col = if tint > 0.65 {
                    [255, 224, 178]
                } else if tint < 0.3 {
                    [175, 214, 255]
                } else {
                    [236, 240, 255]
                };
                px = add_glow(px, glow_col, (core + halo) * bright);
            }
        }
        px
    })
}

/// Horizontally periodic layered ocean-indigo waves (100% seamless along X).
fn flowing_waves(w: u32, h: u32) -> Vec<u8> {
    let (wf, hf) = (w as f32, h as f32);
    let edge = (2.0 / hf).max(0.0025);
    fill(w, h, |x, y| {
        let u = (x as f32 + 0.5) / wf;
        let v = (y as f32 + 0.5) / hf;
        let a = u * TAU;
        let mut px = lerp([13, 19, 41, 255], [22, 34, 68, 255], v);

        let layers: [(f32, [u8; 4], [u8; 3]); 4] = [
            (
                0.34 + 0.055 * a.sin() + 0.025 * (2.0 * a + 0.8).cos(),
                [24, 44, 88, 255],
                [76, 138, 224],
            ),
            (
                0.50 + 0.060 * (a + 1.8).sin() + 0.022 * (3.0 * a - 0.5).sin(),
                [20, 62, 108, 255],
                [64, 176, 232],
            ),
            (
                0.67 + 0.050 * (2.0 * a + 0.5).sin() + 0.028 * (a - 1.1).cos(),
                [18, 78, 112, 255],
                [56, 204, 212],
            ),
            (
                0.83 + 0.042 * (a + 3.4).sin() + 0.018 * (2.0 * a - 1.4).cos(),
                [14, 52, 82, 255],
                [88, 196, 220],
            ),
        ];

        for (crest, fill_col, rim_col) in layers {
            let below = smoothstep(crest - edge, crest + edge, v);
            let depth = clamp01((v - crest) / 0.35);
            let shaded = lerp(fill_col, [10, 18, 36, 255], depth * 0.35);
            px = lerp(px, shaded, below);
            let rim = (1.0 - ((v - crest).abs() / (edge * 5.0))).max(0.0).powi(2);
            px = add_glow(px, rim_col, rim * 0.55);
        }
        px
    })
}

/// Vertically periodic warm twilight bokeh circles (100% seamless along Y).
fn floating_bokeh(w: u32, h: u32) -> Vec<u8> {
    // Deterministic bokeh discs: (u, v, radius_fraction_of_h, color_index, opacity).
    const DISCS: [(f32, f32, f32, u8, f32); 20] = [
        (0.09, 0.12, 0.085, 0, 0.24),
        (0.21, 0.44, 0.060, 1, 0.28),
        (0.32, 0.78, 0.095, 2, 0.22),
        (0.45, 0.22, 0.070, 3, 0.26),
        (0.58, 0.62, 0.105, 0, 0.20),
        (0.71, 0.15, 0.065, 2, 0.28),
        (0.84, 0.48, 0.090, 1, 0.24),
        (0.92, 0.85, 0.075, 3, 0.25),
        (0.14, 0.72, 0.050, 3, 0.30),
        (0.27, 0.18, 0.045, 0, 0.32),
        (0.39, 0.54, 0.055, 1, 0.26),
        (0.52, 0.90, 0.062, 2, 0.28),
        (0.64, 0.34, 0.048, 3, 0.30),
        (0.77, 0.74, 0.058, 0, 0.26),
        (0.88, 0.26, 0.044, 2, 0.32),
        (0.05, 0.50, 0.052, 1, 0.24),
        (0.48, 0.42, 0.036, 0, 0.34),
        (0.68, 0.88, 0.040, 1, 0.30),
        (0.24, 0.86, 0.038, 2, 0.32),
        (0.81, 0.08, 0.046, 3, 0.28),
    ];
    const PALETTE: [[u8; 3]; 4] = [
        [244, 152, 108], // warm peach
        [216, 102, 158], // soft rose
        [136, 114, 232], // lavender
        [72, 186, 212],  // soft cyan
    ];
    let (wf, hf) = (w as f32, h as f32);
    let aspect = wf / hf;
    fill(w, h, |x, y| {
        let u = (x as f32 + 0.5) / wf;
        let v = (y as f32 + 0.5) / hf;
        let bg_t = 0.5 + 0.5 * (v * TAU).sin();
        let mut px = lerp([24, 16, 42, 255], [18, 24, 52, 255], bg_t * 0.7 + u * 0.3);

        for &(du, dv, r, ci, alpha) in &DISCS {
            let dx = (u - du) * aspect;
            let dy = wrap_delta(v, dv);
            let dist = (dx * dx + dy * dy).sqrt();
            if dist < r * 1.15 {
                let soft_disc = smoothstep(r * 1.05, r * 0.72, dist);
                let ring = smoothstep(r * 1.05, r * 0.88, dist)
                    * smoothstep(r * 0.62, r * 0.86, dist)
                    * 0.35;
                px = add_glow(px, PALETTE[ci as usize], (soft_disc + ring) * alpha);
            }
        }
        px
    })
}
