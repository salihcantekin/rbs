// Guide of the matte refine (org.rbs.filter.background-removal): the picture at the
// matte's size, sRGB-encoded, straight colour. The fast guided filter (He and Sun, 2015)
// runs at this size, so the full-size pass reads one picture texel and one coefficient
// texel per pixel. sRGB-encoded rather than linear: an edge in the shadows (dark hair on
// a dark wall) weighs as much as one in the light.
// u[0].xy: the matte's texel size in uv units. Four taps cover each matte texel.
@fragment
fn fs_main(in: FilterIn) -> @location(0) vec4<f32> {
    let d = u[0].xy * 0.25;
    var sum = vec3<f32>(0.0);
    var weight = 0.0;
    for (var i = 0; i < 4; i = i + 1) {
        let sx = select(-1.0, 1.0, (i & 1) == 1);
        let sy = select(-1.0, 1.0, (i & 2) == 2);
        let c = sample_linear(in.uv + vec2<f32>(sx, sy) * d);
        sum = sum + c.rgb;
        weight = weight + c.a;
    }
    if (weight <= 1e-6) {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    return vec4<f32>(clamp(linear_to_srgb(sum / weight), vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}
