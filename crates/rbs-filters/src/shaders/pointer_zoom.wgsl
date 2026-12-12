// Pointer zoom (org.rbs.filter.pointer-zoom). Effect 0, half 0: the view rectangle in
// input pixels (x, y, width, height); half 1: the zoom scale and the origin (x, y) of
// the area the zoom works on (the source's region, else the whole picture; its size is
// the view's times the scale). With no effect the input passes through. The view
// is sampled with Catmull-Rom (nine bilinear taps), so text stays sharper than bilinear
// when enlarged; each pixel is then clamped to 0..alpha (premultiplied) because the
// filter's negative lobes can ring.
fn catmull_rom(uv: vec2<f32>) -> vec4<f32> {
    let dims = vec2<f32>(1.0 / u[15].x, 1.0 / u[15].y);
    let pos = uv * dims;
    let centre = floor(pos - vec2<f32>(0.5)) + vec2<f32>(0.5);
    let f = pos - centre;
    let w0 = f * (vec2<f32>(-0.5) + f * (vec2<f32>(1.0) - 0.5 * f));
    let w1 = vec2<f32>(1.0) + f * f * (vec2<f32>(-2.5) + 1.5 * f);
    let w2 = f * (vec2<f32>(0.5) + f * (vec2<f32>(2.0) - 1.5 * f));
    let w3 = f * f * (vec2<f32>(-0.5) + 0.5 * f);
    let w12 = w1 + w2;
    let p0 = (centre - vec2<f32>(1.0)) / dims;
    let p3 = (centre + vec2<f32>(2.0)) / dims;
    let p12 = (centre + w2 / w12) / dims;
    var c = sample_linear(vec2<f32>(p0.x, p0.y)) * w0.x * w0.y;
    c += sample_linear(vec2<f32>(p12.x, p0.y)) * w12.x * w0.y;
    c += sample_linear(vec2<f32>(p3.x, p0.y)) * w3.x * w0.y;
    c += sample_linear(vec2<f32>(p0.x, p12.y)) * w0.x * w12.y;
    c += sample_linear(vec2<f32>(p12.x, p12.y)) * w12.x * w12.y;
    c += sample_linear(vec2<f32>(p3.x, p12.y)) * w3.x * w12.y;
    c += sample_linear(vec2<f32>(p0.x, p3.y)) * w0.x * w3.y;
    c += sample_linear(vec2<f32>(p12.x, p3.y)) * w12.x * w3.y;
    c += sample_linear(vec2<f32>(p3.x, p3.y)) * w3.x * w3.y;
    let a = clamp(c.a, 0.0, 1.0);
    return vec4<f32>(clamp(c.rgb, vec3<f32>(0.0), vec3<f32>(a)), a);
}

@fragment
fn fs_main(in: FilterIn) -> @location(0) vec4<f32> {
    if (effect_count() == 0u) {
        return sample_linear(in.uv);
    }
    let view = effect(0u, 0u);
    let area = effect(0u, 1u);
    let texel = vec2<f32>(u[15].x, u[15].y);
    // The area's pixel at this output pixel maps to the view's; with the whole picture
    // as the area this is `view.xy + uv * view.zw`.
    let src = view.xy + (in.uv / texel - area.yz) / area.x;
    return catmull_rom(src * texel);
}
