// Fast guided filter, step 1 of 2 (org.rbs.filter.background-removal): for each matte
// texel, the linear model matte = dot(a, guide) + b that fits the matte best in the
// (2R+1)^2 window around it (colour guided filter, He, Sun and Tang). Group 1 is the
// guide (the picture at the matte's size, sRGB-encoded), group 2 the matte; both are
// the same size and read texel by texel, the window clamped at the borders.
// Output: a in rgb, b in alpha (the target is `Rgba16Float`).
@group(2) @binding(0) var matte: texture_2d<f32>;
@group(2) @binding(1) var matte_sampler: sampler;

// Window radius in matte texels and the regulariser: a larger EPS keeps the matte smooth
// where the picture has texture (the highlights in hair) instead of copying it.
const R: i32 = 2;
const EPS: f32 = 0.01;

@fragment
fn fs_main(in: FilterIn) -> @location(0) vec4<f32> {
    let size = vec2<i32>(textureDimensions(matte));
    let here = vec2<i32>(in.position.xy);
    var mean_i = vec3<f32>(0.0);
    var mean_p = 0.0;
    var mean_ip = vec3<f32>(0.0);
    // The guide's second moments: rr, rg, rb, gg, gb, bb.
    var ii_a = vec3<f32>(0.0);
    var ii_b = vec3<f32>(0.0);
    for (var y = -R; y <= R; y = y + 1) {
        for (var x = -R; x <= R; x = x + 1) {
            let at = clamp(here + vec2<i32>(x, y), vec2<i32>(0), size - vec2<i32>(1));
            let g = textureLoad(src, at, 0).rgb;
            let p = textureLoad(matte, at, 0).r;
            mean_i = mean_i + g;
            mean_p = mean_p + p;
            mean_ip = mean_ip + g * p;
            ii_a = ii_a + vec3<f32>(g.r * g.r, g.r * g.g, g.r * g.b);
            ii_b = ii_b + vec3<f32>(g.g * g.g, g.g * g.b, g.b * g.b);
        }
    }
    let n = f32((2 * R + 1) * (2 * R + 1));
    mean_i = mean_i / n;
    mean_p = mean_p / n;
    let cov = mean_ip / n - mean_i * mean_p;
    ii_a = ii_a / n;
    ii_b = ii_b / n;
    // The guide's covariance plus EPS on the diagonal: symmetric, positive definite.
    let rr = ii_a.x - mean_i.r * mean_i.r + EPS;
    let rg = ii_a.y - mean_i.r * mean_i.g;
    let rb = ii_a.z - mean_i.r * mean_i.b;
    let gg = ii_b.x - mean_i.g * mean_i.g + EPS;
    let gb = ii_b.y - mean_i.g * mean_i.b;
    let bb = ii_b.z - mean_i.b * mean_i.b + EPS;
    // a = inverse(sigma) * cov, by the adjugate.
    let c00 = gg * bb - gb * gb;
    let c01 = rb * gb - rg * bb;
    let c02 = rg * gb - rb * gg;
    let c11 = rr * bb - rb * rb;
    let c12 = rb * rg - rr * gb;
    let c22 = rr * gg - rg * rg;
    let det = rr * c00 + rg * c01 + rb * c02;
    let a = vec3<f32>(
        c00 * cov.r + c01 * cov.g + c02 * cov.b,
        c01 * cov.r + c11 * cov.g + c12 * cov.b,
        c02 * cov.r + c12 * cov.g + c22 * cov.b,
    ) / max(det, 1e-12);
    let b = mean_p - dot(a, mean_i);
    return vec4<f32>(a, b);
}
