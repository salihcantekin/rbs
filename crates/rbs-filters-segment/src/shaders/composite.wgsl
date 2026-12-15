// Background removal (org.rbs.filter.background-removal): the picture over a new
// background, cut by the refined matte. Group 2 is the matte's fast guided filter
// coefficients (a in rgb, b in alpha; `guided_coef.wgsl`, `guided_mean.wgsl`) at the
// matte's size, sampled bilinearly. Output: linear light, premultiplied.
// u[0]: low edge, high edge (matte values), fade from the plain picture (1) or from
//       nothing (0), 0.
// u[1]: background colour, linear light, premultiplied (mode 2).
// u[2]: mode (0 transparent, 1 blur, 2 colour), blur radius in uv along x and along y,
//       fade-in (0 to 1: the result is mixed with the plain picture or scaled by it).
@group(2) @binding(0) var coef: texture_2d<f32>;
@group(2) @binding(1) var coef_sampler: sampler;

// The blurred room (colour * weight, weight) at 1/8 size, from the picture being drawn
// (the one the matte was made from).
@group(3) @binding(0) var room: texture_2d<f32>;
@group(3) @binding(1) var room_sampler: sampler;

// The matte is smaller than the picture, so its edge is blocky. The fast guided filter
// made a linear model of the matte in the picture's colours around each matte texel;
// applied to this pixel's own colour (sRGB-encoded, as the guide), the edge follows the
// picture's edges at full size: one picture read and one coefficient read per pixel.
fn guided_matte(uv: vec2<f32>, c: vec4<f32>) -> f32 {
    let k = textureSampleLevel(coef, coef_sampler, uv, 0.0);
    let here = clamp(linear_to_srgb(unpremultiply(c)), vec3<f32>(0.0), vec3<f32>(1.0));
    return clamp(dot(k.rgb, here) + k.a, 0.0, 1.0);
}

// The result faded in: from the plain picture `c` just after the filter was turned on
// (ADR-0199), else from nothing. Premultiplied, so both are a plain mix.
fn faded(c: vec4<f32>, result: vec4<f32>) -> vec4<f32> {
    let start = c * u[0].z;
    return mix(start, result, u[2].w);
}

@fragment
fn fs_main(in: FilterIn) -> @location(0) vec4<f32> {
    let c = sample_linear(in.uv);
    let m = guided_matte(in.uv, c);
    let a = smoothstep(u[0].x, u[0].y, m);
    if (u[2].x < 0.5) {
        return faded(c, c * a);
    }
    var bg = u[1];
    if (u[2].x < 1.5) {
        let r = textureSampleLevel(room, room_sampler, in.uv, 0.0);
        // The smallest strengths fade to the sharp picture: the room is drawn at 1/8 size,
        // so it cannot be less blurred than about 8 pixels.
        let keep = smoothstep(0.006, 0.03, u[2].z);
        bg = vec4<f32>(mix(c.rgb, r.rgb / max(r.a, 1e-3), keep), 1.0);
    }
    return faded(c, c * a + bg * (1.0 - a));
}
