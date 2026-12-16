//! The fast guided filter that refines the matte (child of `node`; He and Sun, "Fast
//! Guided Filter", 2015, with the colour guide of He, Sun and Tang).
//!
//! Three small passes at the matte's size, recorded before the composite each time a
//! picture is drawn: the picture drawn down to the matte's size (the guide, sRGB-encoded),
//! the per-texel linear model `matte = dot(a, guide) + b` over a 5x5 window, and that
//! model averaged over the same window. The composite then reads one coefficient texel
//! per pixel and applies it to the pixel's own colour, so the edge follows the picture
//! at full size. It replaced a 3x3 joint bilateral upsample that read nine picture and
//! nine matte texels per full-size pixel (2026-12-15).
//!
//! The two textures are taken from the pool for one draw only, like the blur's.

use super::blur::pass;
use super::*;

const GUIDE: &str = include_str!("../shaders/guide.wgsl");
const COEF: &str = include_str!("../shaders/guided_coef.wgsl");
const MEAN: &str = include_str!("../shaders/guided_mean.wgsl");

/// The three pipelines and their uniforms.
pub(super) struct GuidedPass {
    guide: wgpu::RenderPipeline,
    coef: wgpu::RenderPipeline,
    mean: wgpu::RenderPipeline,
    buffers: [wgpu::Buffer; 3],
    groups: [wgpu::BindGroup; 3],
}

impl GuidedPass {
    /// `one` takes the uniforms and one sampled texture, `two` a second one (the matte).
    pub(super) fn new(
        gpu: &GpuContext,
        uniforms: &wgpu::BindGroupLayout,
        (one, two): (&wgpu::PipelineLayout, &wgpu::PipelineLayout),
    ) -> Result<Self, NodeError> {
        let device = gpu.device();
        let (b0, g0) = uniform(device, uniforms);
        let (b1, g1) = uniform(device, uniforms);
        let (b2, g2) = uniform(device, uniforms);
        // The coefficient passes read their textures as they are (transfer 0, linear)
        // and need nothing else: their uniforms are written once, here.
        let zero: UniformBlock = [[0.0; 4]; 16];
        gpu.queue().write_buffer(&b1, 0, bytemuck::bytes_of(&zero));
        gpu.queue().write_buffer(&b2, 0, bytemuck::bytes_of(&zero));
        let format = rbs_gpu::CANVAS_FORMAT;
        Ok(Self {
            guide: pipeline(gpu, one, GUIDE, format)?,
            coef: pipeline(gpu, two, COEF, format)?,
            mean: pipeline(gpu, one, MEAN, format)?,
            buffers: [b0, b1, b2],
            groups: [g0, g1, g2],
        })
    }
}

/// The guide pass's uniforms: the matte's texel size and the input's size and transfer.
/// Written with the composite's, when one of them changes.
pub(super) fn write(
    gpu: &GpuContext,
    prepared: &Prepared,
    matte: [u32; 2],
    size: [u32; 2],
    decode: Transfer,
) {
    let mut u: UniformBlock = [[0.0; 4]; 16];
    u[0] = [
        1.0 / matte[0].max(1) as f32,
        1.0 / matte[1].max(1) as f32,
        0.0,
        0.0,
    ];
    u[15] = [
        1.0 / size[0] as f32,
        1.0 / size[1] as f32,
        0.0,
        decode.code(),
    ];
    gpu.queue()
        .write_buffer(&prepared.guided.buffers[0], 0, bytemuck::bytes_of(&u));
}

/// Records the three passes: the guide into `a`, the coefficients into `b`, their window
/// mean back into `a`, which the composite then reads. Both are canvas textures of the
/// matte's size.
pub(super) fn record(
    encoder: &mut wgpu::CommandEncoder,
    prepared: &Prepared,
    (src, matte): (&wgpu::BindGroup, &wgpu::BindGroup),
    a: (&wgpu::TextureView, &wgpu::BindGroup),
    b: (&wgpu::TextureView, &wgpu::BindGroup),
) {
    let g = &prepared.guided;
    pass(encoder, &g.guide, a.0, &[&g.groups[0], src]);
    pass(encoder, &g.coef, b.0, &[&g.groups[1], a.1, matte]);
    pass(encoder, &g.mean, a.0, &[&g.groups[2], b.1]);
}
