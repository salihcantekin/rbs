// Blur (org.rbs.filter.blur), passes 2 and 3: one direction of the Gaussian on pass 1's
// linear texels, two taps per bilinear fetch (perf audit R-14, ADR-0256). Pass 2 runs it
// along x, pass 3 along y, both at the working size.
// u[0..4]: pair weights 1..16 (four per vector); u[4..8]: pair offsets in texels;
// u[8]: pairs on each side, step in uv (x, y), centre weight.
fn pair(k: i32) -> vec2<f32> {
    let i = u32(k);
    return vec2<f32>(u[i / 4u][i % 4u], u[4u + i / 4u][i % 4u]);
}

@fragment
fn fs_main(in: FilterIn) -> @location(0) vec4<f32> {
    let m = i32(u[8].x);
    let step = u[8].yz;
    var sum = sample_linear(in.uv) * u[8].w;
    for (var k = 0; k < m; k = k + 1) {
        let p = pair(k);
        sum = sum + (sample_linear(in.uv + step * p.y) + sample_linear(in.uv - step * p.y)) * p.x;
    }
    return sum;
}
