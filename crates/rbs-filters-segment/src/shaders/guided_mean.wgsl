// Fast guided filter, step 2 of 2 (org.rbs.filter.background-removal): each texel's
// coefficients averaged over the same (2R+1)^2 window as step 1 (every window a texel is
// in votes for it), so the full-size matte dot(a, picture) + b has no seams. Group 1 is
// step 1's output, read texel by texel, the window clamped at the borders.
const R: i32 = 2;

@fragment
fn fs_main(in: FilterIn) -> @location(0) vec4<f32> {
    let size = vec2<i32>(textureDimensions(src));
    let here = vec2<i32>(in.position.xy);
    var sum = vec4<f32>(0.0);
    for (var y = -R; y <= R; y = y + 1) {
        for (var x = -R; x <= R; x = x + 1) {
            let at = clamp(here + vec2<i32>(x, y), vec2<i32>(0), size - vec2<i32>(1));
            sum = sum + textureLoad(src, at, 0);
        }
    }
    return sum / f32((2 * R + 1) * (2 * R + 1));
}
