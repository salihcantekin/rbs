// Blur (org.rbs.filter.blur), pass 1: the input once at the working size, decoded to
// linear light (ADR-0256). Half size: one bilinear fetch per texel, the 2x2 input pixels
// under it. Quarter size: four fetches one input pixel off the texel's centre, the 4x4
// input pixels under it. Each fetch is decoded once, so an sRGB input costs one decode
// per fetch here instead of one per tap in every blur tap.
// u[0].x: 0 half size, 1 quarter size. u[15].xy: input texel size.
@fragment
fn fs_main(in: FilterIn) -> @location(0) vec4<f32> {
    if (u[0].x < 0.5) {
        return sample_linear(in.uv);
    }
    let d = u[15].xy;
    let e = vec2<f32>(d.x, -d.y);
    return 0.25 * (sample_linear(in.uv - d) + sample_linear(in.uv + e)
        + sample_linear(in.uv - e) + sample_linear(in.uv + d));
}
