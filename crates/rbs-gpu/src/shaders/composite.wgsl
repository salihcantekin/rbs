// Layer compositor (spec docs/specs/gpu-compositor.md).
// One instance per layer; six vertices per instance form the layer quad.
// Output is linear light with premultiplied alpha; blending is "source over".

struct LayerGpu {
    // Affine columns: a, b, c, d.
    m: vec4<f32>,
    // tx, ty, canvas width, canvas height.
    t: vec4<f32>,
    // Crop: u0, v0, u1, v1.
    crop: vec4<f32>,
    // opacity, source is sRGB (1.0) or linear (0.0), source alpha is ignored (1.0),
    // index of the style record (styled pipeline only).
    params: vec4<f32>,
};

@group(0) @binding(0) var<storage, read> layers: array<LayerGpu>;
@group(1) @binding(0) var source: texture_2d<f32>;
@group(1) @binding(1) var source_sampler: sampler;

struct VsOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) @interpolate(flat) layer: u32,
};

@vertex
fn vs_main(@builtin(vertex_index) vi: u32, @builtin(instance_index) ii: u32) -> VsOut {
    // Two triangles: (0,0) (1,0) (0,1) and (0,1) (1,0) (1,1).
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 0.0), vec2<f32>(0.0, 1.0),
        vec2<f32>(0.0, 1.0), vec2<f32>(1.0, 0.0), vec2<f32>(1.0, 1.0),
    );
    let unit = corners[vi];
    let l = layers[ii];
    let px = l.m.x * unit.x + l.m.z * unit.y + l.t.x;
    let py = l.m.y * unit.x + l.m.w * unit.y + l.t.y;
    var out: VsOut;
    out.position = vec4<f32>(px / l.t.z * 2.0 - 1.0, 1.0 - py / l.t.w * 2.0, 0.0, 1.0);
    out.uv = mix(l.crop.xy, l.crop.zw, unit);
    out.layer = ii;
    return out;
}

fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let lo = c / 12.92;
    let hi = pow((c + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
    return select(hi, lo, c <= vec3<f32>(0.04045));
}

// The source's colour at `uv`: linear, premultiplied (XRGB alpha forced to 1, sRGB
// decoded).
fn layer_colour(l: LayerGpu, uv: vec2<f32>) -> vec4<f32> {
    var c = textureSample(source, source_sampler, uv);
    if (l.params.z > 0.5) {
        // XRGB sources: the fourth channel is undefined, the colour is not premultiplied.
        c = vec4<f32>(c.rgb, 1.0);
    }
    if (l.params.y > 1.5) {
        // Straight alpha (`Rgba8` uploads): decode the colour, then premultiply.
        c = vec4<f32>(srgb_to_linear(c.rgb) * c.a, c.a);
    } else if (l.params.y > 0.5) {
        // Premultiplied: decode the colour, not the coverage.
        let a = max(c.a, 1e-6);
        c = vec4<f32>(srgb_to_linear(c.rgb / a) * c.a, c.a);
    }
    return c;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let l = layers[in.layer];
    return layer_colour(l, in.uv) * l.params.x;
}

// 4:2:0 layers (perf audit R-11 step b): Y' and CbCr are sampled where the layer is drawn,
// with no decoded copy. Drawn by their own pipelines, whose group 1 holds the Y' plane
// (`source`), the sampler and the CbCr plane; RGB layers never pay for this.

struct YuvGpu {
    // R', G', B' = dot(row, vec4(luma, cb, cr, 1)) on the stored normalized values: code
    // scale, range and matrix folded together (the decode's parameters).
    rows: array<vec4<f32>, 3>,
    // x: 0 = linear, 2 = sRGB EOTF (SDR video is display-referred, ADR-0174).
    transfer: vec4<u32>,
};

@group(0) @binding(2) var<storage, read> yuvs: array<YuvGpu>;
@group(1) @binding(2) var chroma: texture_2d<f32>;

// The colour of 4:2:0 layer `ii` at `uv`: linear, opaque. Y' and CbCr are filtered
// bilinearly at the same point (centre siting, as the encoder writes it), then
// converted: the matrix is affine, so this equals filtering R'G'B'.
fn yuv_colour(ii: u32, uv: vec2<f32>) -> vec4<f32> {
    let y = textureSample(source, source_sampler, uv).r;
    let c = textureSample(chroma, source_sampler, uv).rg;
    let p = yuvs[ii];
    let v = vec4<f32>(y, c, 1.0);
    let prime = clamp(
        vec3<f32>(dot(p.rows[0], v), dot(p.rows[1], v), dot(p.rows[2], v)),
        vec3<f32>(0.0),
        vec3<f32>(1.0),
    );
    var lin = prime;
    if (p.transfer.x == 2u) {
        lin = srgb_to_linear(prime);
    }
    return vec4<f32>(lin, 1.0);
}

@fragment
fn fs_yuv(in: VsOut) -> @location(0) vec4<f32> {
    let l = layers[in.layer];
    return yuv_colour(in.layer, in.uv) * l.params.x;
}

// Styled layers (ADR-0053): shape, border, antialiased edge. Drawn by their own
// pipeline, so unstyled layers above never pay for any of this.

struct StyleGpu {
    // Kind (1 rectangle, 2 circle, 3 ellipse), corner radius, border width (box units),
    // the gradient variant's slide phase.
    shape: vec4<f32>,
    // Box size in its own units, unused, unused.
    size: vec4<f32>,
    // Border colour, linear, premultiplied. In the gradient variant (`GRADIENT`, ADR-0214)
    // it holds the start colour in sRGB with straight alpha instead.
    border: vec4<f32>,
    // Gradient variant only: the end colour, sRGB, straight alpha. Unused otherwise.
    border2: vec4<f32>,
    // Background variant only (`BACKGROUND`, ADR-0274): the background's start and end
    // colours, sRGB, straight alpha, and (sin, cos) of its angle, its slide phase,
    // unused. Unused otherwise.
    bg: vec4<f32>,
    bg2: vec4<f32>,
    bg_dir: vec4<f32>,
};

// A border gradient (ADR-0214): set by the pipeline, so the solid pipelines compile
// without any of it. In that variant `size.zw` holds (sin, cos) of the angle.
override GRADIENT: bool = false;

// A box background under the picture (ADR-0274): set by the pipeline, so pipelines
// without it compile without any of it.
override BACKGROUND: bool = false;

@group(0) @binding(1) var<storage, read> styles: array<StyleGpu>;

struct StyledOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) @interpolate(flat) layer: u32,
    // Position in the cropped box: (0,0) top left, (1,1) bottom right; slightly
    // outside on the grown quad.
    @location(2) unit: vec2<f32>,
};

@vertex
fn vs_styled(@builtin(vertex_index) vi: u32, @builtin(instance_index) ii: u32) -> StyledOut {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 0.0), vec2<f32>(0.0, 1.0),
        vec2<f32>(0.0, 1.0), vec2<f32>(1.0, 0.0), vec2<f32>(1.0, 1.0),
    );
    let l = layers[ii];
    // Grow the quad by one canvas pixel on every side, so the antialiasing ramp centred
    // on an edge that touches the box keeps its outer half.
    let grow = vec2<f32>(1.0 / max(length(l.m.xy), 1e-3), 1.0 / max(length(l.m.zw), 1e-3));
    let unit = mix(-grow, vec2<f32>(1.0) + grow, corners[vi]);
    let px = l.m.x * unit.x + l.m.z * unit.y + l.t.x;
    let py = l.m.y * unit.x + l.m.w * unit.y + l.t.y;
    var out: StyledOut;
    out.position = vec4<f32>(px / l.t.z * 2.0 - 1.0, 1.0 - py / l.t.w * 2.0, 0.0, 1.0);
    out.uv = mix(l.crop.xy, l.crop.zw, unit);
    out.layer = ii;
    out.unit = unit;
    return out;
}

// One polygon edge from `a` to `b`: the squared distance from `p` to the segment, and
// -1.0 when the edge flips the inside/outside parity of the point (even-odd crossing test,
// `a` is the later point of the pair, `b` the one before it), else 1.0. The polygon helpers below unroll their edges by hand instead of looping over a
// local array with a dynamic index: Direct3D's software rasteriser (WARP) answered such a
// loop wrongly for a pixel near the arrow tip, so the arrow was missing there.
fn edge_d2(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>) -> f32 {
    let e = b - a;
    let w = p - a;
    let q = w - e * clamp(dot(w, e) / max(dot(e, e), 1e-6), 0.0, 1.0);
    return dot(q, q);
}

fn edge_flip(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>) -> f32 {
    let e = b - a;
    let w = p - a;
    let c0 = p.y >= a.y;
    let c1 = p.y < b.y;
    let c2 = e.x * w.y > e.y * w.x;
    if ((c0 && c1 && c2) || (!c0 && !c1 && !c2)) {
        return -1.0;
    }
    return 1.0;
}

// Signed distance to the triangle `a`, `b`, `c`. Negative inside.
fn triangle_distance(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>, c: vec2<f32>) -> f32 {
    let d = min(edge_d2(p, a, b), min(edge_d2(p, b, c), edge_d2(p, c, a)));
    let s = edge_flip(p, a, c) * edge_flip(p, b, a) * edge_flip(p, c, b);
    return s * sqrt(d);
}

// Signed distance to the seven-point arrow `v0..v6` (pointing right). Negative inside.
fn arrow_distance(p: vec2<f32>, half: vec2<f32>) -> f32 {
    let neck = half.x * 0.15;
    let shaft = half.y * 0.38;
    let v0 = vec2<f32>(half.x, 0.0);
    let v1 = vec2<f32>(neck, half.y);
    let v2 = vec2<f32>(neck, shaft);
    let v3 = vec2<f32>(-half.x, shaft);
    let v4 = vec2<f32>(-half.x, -shaft);
    let v5 = vec2<f32>(neck, -shaft);
    let v6 = vec2<f32>(neck, -half.y);
    var d = edge_d2(p, v0, v1);
    d = min(d, edge_d2(p, v1, v2));
    d = min(d, edge_d2(p, v2, v3));
    d = min(d, edge_d2(p, v3, v4));
    d = min(d, edge_d2(p, v4, v5));
    d = min(d, edge_d2(p, v5, v6));
    d = min(d, edge_d2(p, v6, v0));
    var s = edge_flip(p, v1, v0) * edge_flip(p, v2, v1) * edge_flip(p, v3, v2);
    s = s * edge_flip(p, v4, v3) * edge_flip(p, v5, v4);
    s = s * edge_flip(p, v6, v5) * edge_flip(p, v0, v6);
    return s * sqrt(d);
}

// Signed distance from `p` (relative to the box centre, box units) to the shape's edge,
// negative inside. `half` is half the box size.
fn shape_distance(kind: f32, radius: f32, p: vec2<f32>, half: vec2<f32>) -> f32 {
    let short = min(half.x, half.y);
    if (kind < 1.5) {
        // Rounded rectangle; a radius past half the shorter side is clamped there.
        let r = clamp(radius, 0.0, short);
        let q = abs(p) - half + vec2<f32>(r);
        return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - r;
    }
    if (kind < 2.5) {
        // The largest circle centred in the box.
        return length(p) - short;
    }
    if (kind < 3.5) {
        // Ellipse filling the box: the implicit function over its gradient's length, a
        // close distance estimate near the edge, where antialiasing needs it.
        let h = max(half, vec2<f32>(1e-3));
        let k = length(p / h);
        if (k < 0.5) {
            return -short;
        }
        return (k - 1.0) * k / max(length(p / (h * h)), 1e-6);
    }
    // Triangle (tip on the top edge) and arrow (pointing right). Both fill the box.
    if (kind < 4.5) {
        return triangle_distance(
            p,
            vec2<f32>(0.0, -half.y),
            vec2<f32>(half.x, half.y),
            vec2<f32>(-half.x, half.y),
        );
    }
    return arrow_distance(p, half);
}

// The grown quad samples past the crop; clamp to it.
fn styled_uv(l: LayerGpu, uv: vec2<f32>) -> vec2<f32> {
    let lo = min(l.crop.xy, l.crop.zw);
    let hi = max(l.crop.xy, l.crop.zw);
    return clamp(uv, lo, hi);
}

@fragment
fn fs_styled(in: StyledOut) -> @location(0) vec4<f32> {
    let l = layers[in.layer];
    return styled(in, layer_colour(l, styled_uv(l, in.uv)));
}

@fragment
fn fs_yuv_styled(in: StyledOut) -> @location(0) vec4<f32> {
    let l = layers[in.layer];
    return styled(in, yuv_colour(in.layer, styled_uv(l, in.uv)));
}

// The border colour at box position `local` (box units): the record's colour, or in the
// gradient variant the sRGB lerp from the start to the end colour along the angle across
// the whole box, converted to linear premultiplied, as the colour source draws it.
fn border_colour(st: StyleGpu, local: vec2<f32>) -> vec4<f32> {
    if (!GRADIENT) {
        return st.border;
    }
    let dir = st.size.zw;
    let half_extent = (abs(st.size.x * dir.x) + abs(st.size.y * dir.y)) * 0.5;
    var t = 0.0;
    if (half_extent > 1e-6) {
        t = clamp(dot(local - st.size.xy * 0.5, dir) / (2.0 * half_extent) + 0.5, 0.0, 1.0);
    }
    // A sliding gradient (ADR-0214 phase 2): `shape.w` shifts t by 0 to 2 and folds it
    // back, so one cycle runs start to end and back; 0 leaves t as it is.
    let c = mix(st.border, st.border2, gradient_t(t, st.shape.w));
    return vec4<f32>(srgb_to_linear(c.rgb) * c.a, c.a);
}

// A gradient position `t` (0 to 1) shifted by a slide `phase` (0 to 2) and folded back,
// so one cycle runs start to end and back; phase 0 leaves t as it is (ADR-0214).
fn gradient_t(t: f32, phase: f32) -> f32 {
    let u = fract((t + phase) * 0.5) * 2.0;
    return select(u, 2.0 - u, u > 1.0);
}

// The background colour at box position `local` (ADR-0274): the sRGB lerp from the
// start to the end colour along the angle across the whole box, as the border gradient,
// converted to linear premultiplied. A solid background has two equal colours.
fn background_colour(st: StyleGpu, local: vec2<f32>) -> vec4<f32> {
    let dir = st.bg_dir.xy;
    let half_extent = (abs(st.size.x * dir.x) + abs(st.size.y * dir.y)) * 0.5;
    var t = 0.0;
    if (half_extent > 1e-6) {
        t = clamp(dot(local - st.size.xy * 0.5, dir) / (2.0 * half_extent) + 0.5, 0.0, 1.0);
    }
    let c = mix(st.bg, st.bg2, gradient_t(t, st.bg_dir.z));
    return vec4<f32>(srgb_to_linear(c.rgb) * c.a, c.a);
}

// Shape, border and coverage of a styled layer over its picture colour `c`.
fn styled(in: StyledOut, c: vec4<f32>) -> vec4<f32> {
    return styled_at(in, in.unit, c);
}

// `styled` with the shape evaluated at box position `shape_unit` (a scrolling fill's
// shape moves with its picture, ADR-0177); the pixel footprint still comes from the
// box position, so a wrapped `shape_unit` keeps edges sharp at the seam.
fn styled_at(in: StyledOut, shape_unit: vec2<f32>, c: vec4<f32>) -> vec4<f32> {
    let l = layers[in.layer];
    let st = styles[u32(l.params.w)];
    // Screen-space derivatives of the box position, taken before any branch (WGSL
    // uniformity).
    let dx = dpdx(in.unit * st.size.xy);
    let dy = dpdy(in.unit * st.size.xy);
    let local = shape_unit * st.size.xy;
    let half = st.size.xy * 0.5;
    let p = local - half;
    let kind = st.shape.x;
    let radius = st.shape.y;
    let d = shape_distance(kind, radius, p, half);
    // Unit normal by central differences, then how many box units one canvas pixel
    // spans along it: exact under rotation, non-uniform scale and shear.
    let e = max(0.5 * max(length(dx), length(dy)), 1e-4);
    let g = vec2<f32>(
        shape_distance(kind, radius, p + vec2<f32>(e, 0.0), half)
            - shape_distance(kind, radius, p - vec2<f32>(e, 0.0), half),
        shape_distance(kind, radius, p + vec2<f32>(0.0, e), half)
            - shape_distance(kind, radius, p - vec2<f32>(0.0, e), half),
    );
    let n = g / max(length(g), 1e-6);
    let w = max(length(vec2<f32>(dot(n, dx), dot(n, dy))), 1e-6);
    let outer = clamp(0.5 - d / w, 0.0, 1.0);
    let inner = clamp(0.5 - (d + st.shape.z) / w, 0.0, 1.0);
    // Border over the picture inside the shape, nothing outside it.
    let t = select(0.0, (outer - inner) / outer, outer > 0.0);
    let border = border_colour(st, local);
    // The background under the picture, at the shape position (ADR-0274).
    var under = c;
    if (BACKGROUND) {
        under = c + background_colour(st, local) * (1.0 - c.a);
    }
    return (border * t + under * (1.0 - border.a * t)) * outer * l.params.x;
}
