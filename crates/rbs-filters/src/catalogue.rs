//! The built-in filter types (spec `video-filters.md`, "Catalogue"); the registry
//! ([`crate::registry()`]) lists them.

use std::borrow::Cow;

use rbs_graph::node::NodeTypeId;

use crate::types::{Field, FilterType, Pass, PassSource, Scale, UNIFORM_VECS, Uniforms, Values};

/// Type id of colour correction.
pub const COLOR_CORRECTION: &str = "org.rbs.filter.color-correction";
/// Type id of chroma key.
pub const CHROMA_KEY: &str = "org.rbs.filter.chroma-key";
/// Type id of blur.
pub const BLUR: &str = "org.rbs.filter.blur";
/// Type id of sharpen.
pub const SHARPEN: &str = "org.rbs.filter.sharpen";

/// sRGB-encoded value of an 8-bit channel.
fn unit(c: u8) -> f32 {
    f32::from(c) / 255.0
}

/// BT.709 chroma (Cb, Cr) of sRGB-encoded `rgb`, as the shader computes it.
fn chroma(rgb: [f32; 3]) -> [f32; 2] {
    let y = 0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2];
    [(rgb[2] - y) / 1.8556, (rgb[0] - y) / 1.5748]
}

/// Colour correction: brightness, contrast, saturation, gamma and hue.
#[derive(Debug, Clone, Copy, Default)]
pub struct ColorCorrection;

static COLOR_FIELDS: [Field; 5] = [
    Field::number("brightness", "Brightness", -1.0, 1.0, 0.0, 0.01, ""),
    Field::number("contrast", "Contrast", -1.0, 1.0, 0.0, 0.01, ""),
    Field::number("saturation", "Saturation", 0.0, 3.0, 1.0, 0.01, ""),
    Field::number("gamma", "Gamma", 0.1, 4.0, 1.0, 0.01, ""),
    Field::number("hue", "Hue", -180.0, 180.0, 0.0, 1.0, "°"),
];
static COLOR_PASSES: [Pass; 1] = [Pass {
    shader: Cow::Borrowed(include_str!("shaders/color_correction.wgsl")),
    target: Scale::Full,
    source: PassSource::Input,
}];

impl FilterType for ColorCorrection {
    fn type_id(&self) -> NodeTypeId {
        NodeTypeId::new_static(COLOR_CORRECTION)
    }
    fn name(&self) -> &str {
        "Colour correction"
    }
    fn fields(&self) -> &[Field] {
        &COLOR_FIELDS
    }
    fn passes(&self) -> &[Pass] {
        &COLOR_PASSES
    }
    fn uniforms(&self, values: &Values, _input: [u32; 2], out: &mut [Uniforms]) {
        let Some(u) = out.first_mut() else { return };
        let gamma = values.number(3).max(0.1);
        let hue = values.number(4).to_radians();
        u.0[0] = [
            values.number(0),
            values.number(1),
            values.number(2),
            1.0 / gamma,
        ];
        u.0[1] = [hue.cos(), hue.sin(), 0.0, 0.0];
    }
}

/// The colour-correction grade is a no-op: brightness 0, contrast 0, saturation 1,
/// gamma 1, hue 0. `u[0]` is brightness, contrast, saturation and `1 / gamma`; `u[1]`
/// is `cos(hue)`, `sin(hue)`. Slots `u[2]`..`u[14]` stay zero. The node owns `u[15]`
/// (texel size and the sRGB decode flag), which this does not read.
pub(crate) fn colour_correction_is_identity(u: &Uniforms) -> bool {
    u.0[0] == [0.0, 0.0, 1.0, 1.0]
        && u.0[1] == [1.0, 0.0, 0.0, 0.0]
        && u.0[2..UNIFORM_VECS - 1]
            .iter()
            .all(|row| *row == [0.0, 0.0, 0.0, 0.0])
}

/// Chroma key: makes a colour (green by default) transparent.
#[derive(Debug, Clone, Copy, Default)]
pub struct ChromaKey;

static KEY_FIELDS: [Field; 4] = [
    Field::color("key_color", "Key colour", [0, 255, 0, 255]),
    Field::number("similarity", "Similarity", 0.0, 1.0, 0.4, 0.01, ""),
    Field::number("smoothness", "Smoothness", 0.0, 1.0, 0.08, 0.01, ""),
    Field::number("spill", "Spill reduction", 0.0, 1.0, 0.1, 0.01, ""),
];
static KEY_PASSES: [Pass; 1] = [Pass {
    shader: Cow::Borrowed(include_str!("shaders/chroma_key.wgsl")),
    target: Scale::Full,
    source: PassSource::Input,
}];

impl FilterType for ChromaKey {
    fn type_id(&self) -> NodeTypeId {
        NodeTypeId::new_static(CHROMA_KEY)
    }
    fn name(&self) -> &str {
        "Chroma key"
    }
    fn fields(&self) -> &[Field] {
        &KEY_FIELDS
    }
    fn passes(&self) -> &[Pass] {
        &KEY_PASSES
    }
    fn uniforms(&self, values: &Values, _input: [u32; 2], out: &mut [Uniforms]) {
        let Some(u) = out.first_mut() else { return };
        let k = values.color(0);
        let [cb, cr] = chroma([unit(k[0]), unit(k[1]), unit(k[2])]);
        let len = (cb * cb + cr * cr).sqrt();
        let dir = if len > 1e-6 {
            [cb / len, cr / len]
        } else {
            [0.0, 0.0]
        };
        u.0[0] = [cb, cr, values.number(1), values.number(2)];
        u.0[1] = [values.number(3), dir[0], dir[1], 0.0];
    }
}

/// Blur: the input decoded once at a working size (half, or a quarter for a large
/// radius), a separable Gaussian along x then y on that size, then a bilinear upsample
/// back to full size (perf audit R-14, ADR-0224, ADR-0256).
#[derive(Debug, Clone, Copy, Default)]
pub struct Blur;

/// Taps on each side of the centre, at most.
pub const MAX_BLUR_TAPS: usize = 31;

/// From this radius (source pixels) on, blur works at a quarter of the input's size.
/// Below it the half-size kernel needs at most 30 taps on each side, above it the
/// quarter-size one at most 24, so the 31-tap cut never trims either; the kernel gives
/// back the extra spread of the 4x4 averaging and the coarser upsample (ADR-0256
/// decision 3). Above the slider's midpoint (32), so a radius moved around the middle
/// keeps one working size.
pub const BLUR_QUARTER_FROM: f32 = 40.0;

/// Fetches on each side of the centre in a blur pass: two taps share one bilinear fetch.
const MAX_BLUR_PAIRS: usize = MAX_BLUR_TAPS.div_ceil(2);

static BLUR_FIELDS: [Field; 1] = [Field::number("radius", "Radius", 0.0, 64.0, 8.0, 1.0, "px")];
static BLUR_PASSES: [Pass; 4] = [
    Pass {
        shader: Cow::Borrowed(include_str!("shaders/blur_reduce.wgsl")),
        target: Scale::Half,
        source: PassSource::Input,
    },
    Pass {
        shader: Cow::Borrowed(include_str!("shaders/blur_paired.wgsl")),
        target: Scale::Half,
        source: PassSource::Previous,
    },
    Pass {
        shader: Cow::Borrowed(include_str!("shaders/blur_paired.wgsl")),
        target: Scale::Half,
        source: PassSource::Previous,
    },
    Pass {
        shader: Cow::Borrowed(include_str!("shaders/normalise.wgsl")),
        target: Scale::Full,
        source: PassSource::Previous,
    },
];

/// The working size of a blur of `radius` source pixels.
fn blur_scale(radius: f32) -> Scale {
    if radius >= BLUR_QUARTER_FROM {
        Scale::Quarter
    } else {
        Scale::Half
    }
}

/// The Gaussian's sigma in working-size texels for `radius` source pixels (sigma =
/// radius / 2 source pixels). At quarter size the 4x4 averaging and the upsample spread
/// about 3 square source pixels more than at half size, so the kernel gives that back
/// and both sizes spread the same (ADR-0256 decision 3).
fn blur_sigma(radius: f32) -> f32 {
    let sigma = radius / 2.0;
    match blur_scale(radius) {
        Scale::Quarter => (sigma * sigma - 3.0).max(0.0).sqrt() / 4.0,
        _ => sigma / 2.0,
    }
}

/// Writes one paired blur pass's block: pairs, step in uv and centre weight.
fn paired_block(u: &mut Uniforms, weights: &[f32; MAX_BLUR_TAPS + 1], n: usize, step: [f32; 2]) {
    let mut pairs = [(0.0, 0.0); MAX_BLUR_PAIRS];
    let m = paired(weights, n, &mut pairs);
    for (k, (w, o)) in pairs.iter().enumerate() {
        u.0[k / 4][k % 4] = *w;
        u.0[4 + k / 4][k % 4] = *o;
    }
    u.0[8] = [m as f32, step[0], step[1], weights[0]];
}

/// Normalised one-sided Gaussian weights for `sigma` (in half-size texels) and the
/// number of taps on each side.
fn gaussian(sigma: f32, weights: &mut [f32; MAX_BLUR_TAPS + 1]) -> usize {
    *weights = [0.0; MAX_BLUR_TAPS + 1];
    if sigma < 0.25 {
        weights[0] = 1.0;
        return 0;
    }
    let n = ((3.0 * sigma).ceil() as usize).min(MAX_BLUR_TAPS);
    let mut sum = 0.0;
    for (k, w) in weights.iter_mut().enumerate().take(n + 1) {
        let x = k as f32;
        *w = (-(x * x) / (2.0 * sigma * sigma)).exp();
        sum += if k == 0 { *w } else { 2.0 * *w };
    }
    for w in weights.iter_mut().take(n + 1) {
        *w /= sum;
    }
    n
}

/// Taps `1..=n` of `weights` merged in pairs (`2j-1`, `2j`) into one bilinear fetch
/// each: the pair's weight sum at the offset that splits it in the taps' ratio. Exact,
/// up to bilinear filter precision, when the fetches land on a texture of the taps' own spacing (the half-size pass).
/// Returns the number of pairs; pair `j` is `(weight, offset)` at index `j - 1`.
fn paired(
    weights: &[f32; MAX_BLUR_TAPS + 1],
    n: usize,
    out: &mut [(f32, f32); MAX_BLUR_PAIRS],
) -> usize {
    *out = [(0.0, 0.0); MAX_BLUR_PAIRS];
    let pairs = n.div_ceil(2);
    for (j, slot) in out.iter_mut().enumerate().take(pairs) {
        let (a, b) = (2 * j + 1, 2 * j + 2);
        let wa = weights[a];
        let wb = if b <= n { weights[b] } else { 0.0 };
        let sum = wa + wb;
        let offset = if sum > 0.0 {
            (a as f32 * wa + b as f32 * wb) / sum
        } else {
            a as f32
        };
        *slot = (sum, offset);
    }
    pairs
}

impl FilterType for Blur {
    fn type_id(&self) -> NodeTypeId {
        NodeTypeId::new_static(BLUR)
    }
    fn name(&self) -> &str {
        "Blur"
    }
    fn fields(&self) -> &[Field] {
        &BLUR_FIELDS
    }
    fn passes(&self) -> &[Pass] {
        &BLUR_PASSES
    }
    fn target(&self, values: &Values, pass: usize) -> Scale {
        if pass + 1 < BLUR_PASSES.len() {
            blur_scale(values.number(0))
        } else {
            Scale::Full
        }
    }
    fn uniforms(&self, values: &Values, input: [u32; 2], out: &mut [Uniforms]) {
        let radius = values.number(0);
        let scale = blur_scale(radius);
        let mut weights = [0.0; MAX_BLUR_TAPS + 1];
        let n = gaussian(blur_sigma(radius), &mut weights);
        let work = scale.of(input);
        // Pass 1: decode and average the input once at the working size.
        if let Some(u) = out.first_mut() {
            u.0[0][0] = if scale == Scale::Quarter { 1.0 } else { 0.0 };
        }
        // Passes 2 and 3: along x, then along y, taps merged in pairs.
        if let Some(u) = out.get_mut(1) {
            paired_block(u, &weights, n, [1.0 / work[0] as f32, 0.0]);
        }
        if let Some(u) = out.get_mut(2) {
            paired_block(u, &weights, n, [0.0, 1.0 / work[1] as f32]);
        }
        // Pass 4 (the upsample) has no settings.
    }
}

/// Sharpen: an unsharp mask on the four neighbours.
#[derive(Debug, Clone, Copy, Default)]
pub struct Sharpen;

static SHARPEN_FIELDS: [Field; 1] = [Field::number("amount", "Amount", 0.0, 2.0, 0.3, 0.01, "")];
static SHARPEN_PASSES: [Pass; 1] = [Pass {
    shader: Cow::Borrowed(include_str!("shaders/sharpen.wgsl")),
    target: Scale::Full,
    source: PassSource::Input,
}];

impl FilterType for Sharpen {
    fn type_id(&self) -> NodeTypeId {
        NodeTypeId::new_static(SHARPEN)
    }
    fn name(&self) -> &str {
        "Sharpen"
    }
    fn fields(&self) -> &[Field] {
        &SHARPEN_FIELDS
    }
    fn passes(&self) -> &[Pass] {
        &SHARPEN_PASSES
    }
    fn uniforms(&self, values: &Values, _input: [u32; 2], out: &mut [Uniforms]) {
        if let Some(u) = out.first_mut() {
            u.0[0] = [values.number(0), 0.0, 0.0, 0.0];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gaussian_weights_sum_to_one() {
        let mut w = [0.0; MAX_BLUR_TAPS + 1];
        for sigma in [0.0, 0.3, 1.0, 4.0, 16.0] {
            let n = gaussian(sigma, &mut w);
            let sum: f32 = w[0] + 2.0 * w[1..=n].iter().sum::<f32>();
            assert!((sum - 1.0).abs() < 1e-5, "{sigma}: {sum}");
            assert!(n <= MAX_BLUR_TAPS);
        }
    }

    #[test]
    fn paired_taps_keep_the_weight_and_the_centre_of_mass() {
        let mut w = [0.0; MAX_BLUR_TAPS + 1];
        let mut pairs = [(0.0, 0.0); MAX_BLUR_PAIRS];
        for sigma in [0.3, 1.0, 2.5, 4.0, 16.0] {
            let n = gaussian(sigma, &mut w);
            let m = paired(&w, n, &mut pairs);
            assert_eq!(m, n.div_ceil(2));
            let side: f32 = w[1..=n].iter().sum();
            let paired_side: f32 = pairs[..m].iter().map(|p| p.0).sum();
            assert!((side - paired_side).abs() < 1e-6, "{sigma}");
            let moment: f32 = (1..=n).map(|k| k as f32 * w[k]).sum();
            let paired_moment: f32 = pairs[..m].iter().map(|(pw, o)| pw * o).sum();
            assert!((moment - paired_moment).abs() < 1e-5, "{sigma}");
            for (j, (_, o)) in pairs[..m].iter().enumerate() {
                let a = (2 * j + 1) as f32;
                assert!(*o >= a && *o <= a + 1.0, "{sigma}: offset {o}");
            }
        }
    }

    #[test]
    fn blur_works_at_quarter_size_only_for_a_large_radius() {
        use crate::types::Value;

        let ty: &dyn FilterType = &Blur;
        let at = |radius: f32| {
            let Ok(v) = Values::defaults(ty).with(ty, [("radius", Value::Number(radius))]) else {
                panic!("in-range radius {radius}");
            };
            v
        };
        for (radius, want) in [
            (0.0, Scale::Half),
            (8.0, Scale::Half),
            (32.0, Scale::Half),
            (39.0, Scale::Half),
            (40.0, Scale::Quarter),
            (64.0, Scale::Quarter),
        ] {
            let v = at(radius);
            for pass in 0..3 {
                assert_eq!(ty.target(&v, pass), want, "radius {radius}, pass {pass}");
            }
            assert_eq!(ty.target(&v, 3), Scale::Full, "radius {radius}");
        }
    }

    #[test]
    fn blur_kernel_is_never_cut_and_fits_the_pair_slots() {
        // ADR-0256 decision 3: neither working size needs the 31-tap cut, so the
        // whole radius range keeps its Gaussian.
        let mut w = [0.0; MAX_BLUR_TAPS + 1];
        for step in 0..=128 {
            let radius = step as f32 * 0.5;
            let sigma = blur_sigma(radius);
            let n = gaussian(sigma, &mut w);
            if sigma >= 0.25 {
                assert_eq!(n, (3.0 * sigma).ceil() as usize, "radius {radius}: cut");
            }
            assert!(n <= 30, "radius {radius}: {n} taps");
            assert!(n.div_ceil(2) <= MAX_BLUR_PAIRS);
        }
    }

    #[test]
    fn blur_spreads_about_the_same_on_both_sides_of_the_switch() {
        // Spread in square source pixels: kernel, plus the averaging under one texel
        // and the bilinear upsample (ADR-0256 decision 3).
        let spread = |radius: f32| {
            let (k, extra) = match blur_scale(radius) {
                Scale::Quarter => (4.0_f32, 1.25 + 16.0 / 6.0),
                _ => (2.0_f32, 0.25 + 4.0 / 6.0),
            };
            let s = blur_sigma(radius) * k;
            s * s + extra
        };
        let below = spread(BLUR_QUARTER_FROM - 0.01);
        let above = spread(BLUR_QUARTER_FROM);
        assert!(
            (below.sqrt() - above.sqrt()).abs() < 0.05,
            "below {below}, above {above}"
        );
    }

    #[test]
    fn blur_uniforms_step_along_x_then_y_at_the_working_size() {
        use crate::types::Value;

        let ty: &dyn FilterType = &Blur;
        let mut out = [Uniforms::default(); 4];
        for (radius, div, quarter) in [(8.0, 2, 0.0), (48.0, 4, 1.0)] {
            let Ok(v) = Values::defaults(ty).with(ty, [("radius", Value::Number(radius))]) else {
                panic!("in-range radius");
            };
            ty.uniforms(&v, [1920, 1080], &mut out);
            assert_eq!(out[0].0[0][0], quarter, "radius {radius}");
            let (w, h) = ((1920 / div) as f32, (1080 / div) as f32);
            assert_eq!(out[1].0[8][1..3], [1.0 / w, 0.0], "radius {radius}");
            assert_eq!(out[2].0[8][1..3], [0.0, 1.0 / h], "radius {radius}");
            assert_eq!(out[1].0[..8], out[2].0[..8], "same pairs both ways");
        }
    }

    #[test]
    fn colour_correction_defaults_are_the_identity_grade() {
        use crate::types::Value;

        let ty: &dyn FilterType = &ColorCorrection;
        let defaults = Values::defaults(ty);
        let mut out = [Uniforms::default()];
        ty.uniforms(&defaults, [16, 8], &mut out);
        assert!(colour_correction_is_identity(&out[0]));
        // The node's decode flag and texel size are not part of the grade.
        out[0].0[UNIFORM_VECS - 1] = [1.0 / 16.0, 1.0 / 8.0, 0.0, 1.0];
        assert!(colour_correction_is_identity(&out[0]));
        let patches = [
            ("brightness", 0.1),
            ("contrast", 0.1),
            ("saturation", 1.1),
            ("gamma", 1.1),
            ("hue", 10.0),
        ];
        for (key, number) in patches {
            let Ok(values) = defaults.with(ty, [(key, Value::Number(number))]) else {
                panic!("in-range {key}");
            };
            ty.uniforms(&values, [16, 8], &mut out);
            assert!(
                !colour_correction_is_identity(&out[0]),
                "{key} still looked like the identity"
            );
        }
    }
}
