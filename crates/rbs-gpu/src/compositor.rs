//! Draws a flat list of layers into a linear `Rgba16Float` canvas.
//!
//! Hot path: [`Compositor::render`] records one render pass with one draw call per
//! layer. RBS code in it does not allocate; all pipelines, layouts and buffers are
//! created in [`Compositor::new`] and [`Compositor::reserve_layers`].
//!
//! A layer whose texture is a 4:2:0 slot (NV12 or P010, a multi-planar texture or a
//! plane pair) is sampled as it is: its own pipelines read Y' and CbCr and apply the
//! layer's [`Layer::ycbcr`] colour space, so no decoded RGB copy exists (perf audit R-11
//! step b).

use bytemuck::{Pod, Zeroable};

use crate::context::GpuContext;
use crate::error::GpuError;
use crate::math::{Affine2, UvRect};
use crate::pool::TexturePool;
use crate::scroll::ScrollGpu;
use crate::yuv_decode::{Params as YuvGpu, params as yuv_params};
use rbs_core::media::{ColorSpace, TextureId};
use rbs_core::time::Timestamp;

/// How a source texture encodes colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Transfer {
    /// Already linear light (for example an `*Srgb` texture format, decoded by the sampler).
    #[default]
    Linear,
    /// sRGB-encoded values with premultiplied alpha in a non-sRGB format; decoded to
    /// linear in the shader.
    Srgb,
    /// sRGB-encoded values with straight alpha in a non-sRGB format (`Rgba8` uploads:
    /// stills, text, browser pages, media and slide show pictures); decoded to linear and
    /// premultiplied in the shader.
    SrgbStraight,
}

impl Transfer {
    /// How a frame of `format` held in a texture of `texture` format is sampled. `Rgba8`
    /// frames are straight alpha by contract (gpu-compositor spec, "Source alpha");
    /// every other sRGB-tagged layout is premultiplied or opaque.
    pub fn of(format: &rbs_core::media::VideoFormat, texture: wgpu::TextureFormat) -> Self {
        use rbs_core::media::{PixelFormat, TransferFunction};
        if format.color.transfer != TransferFunction::Srgb || texture.is_srgb() {
            Transfer::Linear
        } else if format.pixel_format == PixelFormat::Rgba8 {
            Transfer::SrgbStraight
        } else {
            Transfer::Srgb
        }
    }

    /// The shader's code for this transfer: 0 linear, 1 sRGB premultiplied, 2 sRGB
    /// straight (`composite.wgsl`, `wrap.wgsl`, the filter prelude).
    pub fn code(self) -> f32 {
        match self {
            Transfer::Linear => 0.0,
            Transfer::Srgb => 1.0,
            Transfer::SrgbStraight => 2.0,
        }
    }
}

/// The size of a canvas. The format is always [`crate::CANVAS_FORMAT`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CanvasDesc {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
}

/// The outline of a layer's picture inside its box (ADR-0053).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum LayerShape {
    /// The box as it is (square corners).
    #[default]
    Box,
    /// The box with corners rounded by `radius` canvas pixels; a radius past half the
    /// shorter side is drawn as half the shorter side.
    Rounded {
        /// Corner radius in canvas pixels.
        radius: f32,
    },
    /// The largest circle centred in the box.
    Circle,
    /// The ellipse that fills the box.
    Ellipse,
    /// An isosceles triangle with its tip on the top edge and its base on the bottom.
    Triangle,
    /// An arrow pointing right: a shaft and a head, filling the box.
    Arrow,
}

/// Shape and border of a layer (ADR-0053). Lengths are in the layer's own box units:
/// the shader evaluates the shape on the unit square scaled by `box_size`, so it
/// rotates, flips, scales and shears with the picture. A layer whose style draws
/// nothing extra ([`LayerStyle::is_plain`]) is drawn by the plain pipeline, exactly as
/// without a style.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LayerStyle {
    /// The outline.
    pub shape: LayerShape,
    /// Width of the border inside the outline's edge, in box units; 0 for none.
    pub border_width: f32,
    /// Border colour, linear light, premultiplied alpha.
    pub border_color: [f32; 4],
    /// The border's gradient, if it has one (ADR-0214).
    pub gradient: Option<LayerGradient>,
    /// The box's fill under the picture, if it has one (ADR-0274): a solid fill is a
    /// gradient whose two colours are the same.
    pub background: Option<LayerGradient>,
    /// The box size in its own units (the item's layout size, before nesting).
    pub box_size: [f32; 2],
}

/// A border's two-colour linear gradient (ADR-0214): the colours as the user chose them,
/// sRGB with straight alpha, and the angle in degrees (0 top to bottom, 90 left to
/// right). Drawn only when the device has the gradient pipelines
/// ([`GpuContext::prepare_gradients`]); until then the border draws `start` alone.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LayerGradient {
    /// The start colour, sRGB, straight alpha.
    pub start: [u8; 4],
    /// The end colour, sRGB, straight alpha.
    pub end: [u8; 4],
    /// Direction in degrees.
    pub angle: f32,
    /// A motion of the gradient; resolved to `phase` and `angle` for one draw by
    /// [`LayerStyle::at`] (ADR-0214 phase 2).
    pub motion: Option<LayerMotion>,
    /// Slide only: the shift along the axis in gradient lengths, 0 to 2 (one cycle goes
    /// there and back). Set by [`LayerStyle::at`].
    pub phase: f32,
}

/// How a layer's border gradient moves, as the scene stores it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LayerMotion {
    /// True: the angle turns, at `speed` degrees per second. False: the colours slide
    /// along the axis and back, at `speed` cycles per second.
    pub rotate: bool,
    /// The speed in the unit of its kind.
    pub speed: f32,
}

impl LayerStyle {
    /// A style with `shape` and a border of `width` box units in `srgb8` (sRGB,
    /// straight alpha), converted to the canvas's linear premultiplied colour, for a box
    /// of `box_size` units.
    pub fn new(shape: LayerShape, width: f32, srgb8: [u8; 4], box_size: [f32; 2]) -> Self {
        Self {
            shape,
            border_width: width,
            border_color: linear_premultiplied(srgb8),
            gradient: None,
            background: None,
            box_size,
        }
    }

    /// The same style with a border gradient from the border colour `start` to `end`
    /// (sRGB, straight alpha) at `angle` degrees (ADR-0214).
    pub fn with_gradient(mut self, start: [u8; 4], end: [u8; 4], angle: f32) -> Self {
        self.gradient = Some(LayerGradient {
            start,
            end,
            angle,
            motion: None,
            phase: 0.0,
        });
        self
    }

    /// The same style with the border gradient moving (no effect without a gradient).
    pub fn with_motion(mut self, motion: LayerMotion) -> Self {
        if let Some(g) = &mut self.gradient {
            g.motion = Some(motion);
        }
        self
    }

    /// The same style with a box fill under the picture from `start` to `end` (sRGB,
    /// straight alpha) at `angle` degrees; `start == end` fills with one colour
    /// (ADR-0274).
    pub fn with_background(mut self, start: [u8; 4], end: [u8; 4], angle: f32) -> Self {
        self.background = Some(LayerGradient {
            start,
            end,
            angle,
            motion: None,
            phase: 0.0,
        });
        self
    }

    /// The same style with the background gradient moving (no effect without a
    /// background).
    pub fn with_background_motion(mut self, motion: LayerMotion) -> Self {
        if let Some(g) = &mut self.background {
            g.motion = Some(motion);
        }
        self
    }

    /// True if the border gradient or the background moves, so the layer changes with
    /// every tick.
    pub fn is_moving(&self) -> bool {
        self.gradient.is_some_and(|g| g.motion.is_some())
            || self.background.is_some_and(|g| g.motion.is_some())
    }

    /// The style at `now` (ADR-0214 decision 11): a closed form of the clock, reduced
    /// in f64 so a long run keeps its precision. Slide sets `phase`, rotate adds to
    /// `angle`; a style that stands still is returned as it is.
    pub fn at(mut self, now: Timestamp) -> Self {
        if let Some(g) = &mut self.gradient {
            g.advance(now);
        }
        if let Some(g) = &mut self.background {
            g.advance(now);
        }
        self
    }

    /// True if the border has a gradient with finite numbers.
    pub fn has_gradient(&self) -> bool {
        self.gradient.is_some_and(|g| g.angle.is_finite())
    }

    /// True if the box has a background with a finite angle (ADR-0274).
    pub fn has_background(&self) -> bool {
        self.background.is_some_and(|g| g.angle.is_finite())
    }

    /// True if it draws nothing extra: a box without a border or background, or values
    /// that are not finite or a box with no area.
    pub fn is_plain(&self) -> bool {
        self.gpu(false, self.has_background()).is_none()
    }

    /// The shader's style record, `None` when the plain pipeline draws the layer.
    ///
    /// With `gradient` (and a gradient in the style) the record is the gradient
    /// variant's: sRGB colours and the direction in `size.zw`; the solid variant's
    /// `border` is linear premultiplied. The same field holds two units, chosen by the
    /// pipeline the layer draws with.
    ///
    /// With `background` (and a background in the style) the record carries the
    /// background for the `BACKGROUND` variant, and a plain box with no border still
    /// gets a record, since it draws its background (ADR-0274).
    fn gpu(&self, gradient: bool, background: bool) -> Option<StyleGpu> {
        let [w, h] = self.box_size;
        if !(w.is_finite() && h.is_finite() && w.abs() > 0.0 && h.abs() > 0.0) {
            return None;
        }
        let width = if self.border_width.is_finite() {
            self.border_width.max(0.0)
        } else {
            0.0
        };
        let (kind, radius) = match self.shape {
            LayerShape::Box => (1.0, 0.0),
            LayerShape::Rounded { radius } if radius.is_finite() => (1.0, radius.max(0.0)),
            LayerShape::Rounded { .. } => (1.0, 0.0),
            LayerShape::Circle => (2.0, 0.0),
            LayerShape::Ellipse => (3.0, 0.0),
            LayerShape::Triangle => (4.0, 0.0),
            LayerShape::Arrow => (5.0, 0.0),
        };
        let fill = self
            .background
            .filter(|g| background && g.angle.is_finite());
        if kind == 1.0 && radius == 0.0 && width == 0.0 && fill.is_none() {
            return None;
        }
        let srgb = |c: [u8; 4]| c.map(|v| f32::from(v) / 255.0);
        let (bg, bg2, bg_dir) = match fill {
            Some(g) => {
                let (sin, cos) = g.angle.to_radians().sin_cos();
                (srgb(g.start), srgb(g.end), [sin, cos, g.phase, 0.0])
            }
            None => ([0.0; 4], [0.0; 4], [0.0; 4]),
        };
        let record = |shape, size, border, border2| StyleGpu {
            shape,
            size,
            border,
            border2,
            bg,
            bg2,
            bg_dir,
        };
        Some(
            match self.gradient.filter(|g| gradient && g.angle.is_finite()) {
                Some(g) => {
                    let (sin, cos) = g.angle.to_radians().sin_cos();
                    record(
                        [kind, radius, width, g.phase],
                        [w.abs(), h.abs(), sin, cos],
                        srgb(g.start),
                        srgb(g.end),
                    )
                }
                None => record(
                    [kind, radius, width, 0.0],
                    [w.abs(), h.abs(), 0.0, 0.0],
                    self.border_color,
                    [0.0; 4],
                ),
            },
        )
    }
}

impl LayerGradient {
    /// Resolves the motion for the draw at `now` (ADR-0214 decision 11): a closed form
    /// of the clock, reduced in f64 so a long run keeps its precision. Slide sets
    /// `phase`, rotate adds to `angle`; a gradient that stands still is unchanged.
    fn advance(&mut self, now: Timestamp) {
        let Some(m) = self.motion else {
            return;
        };
        let secs = now.as_nanos() as f64 / 1e9;
        let run = secs * f64::from(m.speed);
        if m.rotate {
            self.angle = (f64::from(self.angle) + run % 360.0) as f32;
        } else {
            self.phase = (2.0 * run.rem_euclid(1.0)) as f32;
        }
    }
}

/// An sRGB colour with straight alpha as linear light with premultiplied alpha.
pub fn linear_premultiplied(srgb8: [u8; 4]) -> [f32; 4] {
    let lin = |v: u8| {
        let c = f32::from(v) / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    let a = f32::from(srgb8[3]) / 255.0;
    [lin(srgb8[0]) * a, lin(srgb8[1]) * a, lin(srgb8[2]) * a, a]
}

/// One layer to draw. Source textures hold premultiplied alpha.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Layer {
    /// The source texture.
    pub texture: TextureId,
    /// Maps the unit square to canvas pixels.
    pub transform: Affine2,
    /// The part of the source to show.
    pub crop: UvRect,
    /// 0.0..=1.0; values outside are clamped.
    pub opacity: f32,
    /// How the source encodes colour.
    pub source_transfer: Transfer,
    /// The source's alpha channel carries no coverage (XRGB/BGRX layouts, whose fourth
    /// byte is undefined): every texel is drawn as fully opaque.
    pub opaque: bool,
    /// Shape and border (ADR-0053).
    pub style: LayerStyle,
    /// The colour space of a 4:2:0 texture (matrix, range, transfer, as
    /// [`crate::YuvDecoder::decode`] takes it). Ignored for RGB textures, whose colour is
    /// `source_transfer`. A colour space the decode cannot handle skips the layer.
    pub ycbcr: ColorSpace,
    /// The box is a window onto a scrolling strip of the picture (ADR-0150). Drawn by the
    /// wrap pipelines; without a [`ScrollBinding`] or the device's wrap pipelines the
    /// layer draws nothing for that call (counted), never the squeezed picture.
    pub scroll: Option<ScrollGpu>,
}

impl Layer {
    /// A fully opaque, uncropped layer filling `rect` (x, y, w, h in canvas pixels).
    pub fn new(texture: TextureId, x: f32, y: f32, w: f32, h: f32) -> Self {
        Self {
            texture,
            transform: Affine2::rect(x, y, w, h),
            crop: UvRect::FULL,
            opacity: 1.0,
            source_transfer: Transfer::Linear,
            opaque: false,
            style: LayerStyle::default(),
            ycbcr: ColorSpace::BT709_LIMITED,
            scroll: None,
        }
    }
}

/// What one [`Compositor::render`] call did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RenderStats {
    /// Layers drawn.
    pub drawn_layers: u32,
    /// Layers skipped because their texture was stale, unknown or not sampleable, or a
    /// 4:2:0 texture's colour space cannot be decoded (P7).
    pub skipped_layers: u32,
    /// Layers skipped because their crop leaves no picture (`u1 <= u0` or `v1 <= v0`,
    /// ADR-0058).
    pub empty_crop_layers: u32,
    /// Scrolling layers not drawn: no [`ScrollBinding`], no wrap pipelines yet, or more
    /// than [`MAX_SCROLL_LAYERS`] (ADR-0150 decision 7).
    pub unscrolled_layers: u32,
    /// Layers not drawn because a later layer covers the whole target with an opaque
    /// picture at full opacity (perf audit R-06).
    pub culled_layers: u32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct LayerGpu {
    m: [f32; 4],
    t: [f32; 4],
    crop: [f32; 4],
    params: [f32; 4],
}

/// A styled layer's record (ADR-0053): kind (1 rectangle, 2 circle, 3 ellipse), radius
/// and border width in box units; box size (and, for a gradient, the angle's sine and
/// cosine); border colour (linear, premultiplied; for a gradient the start colour in
/// sRGB, straight alpha); the gradient's end colour (sRGB, straight alpha); the
/// background's start and end colours (sRGB, straight alpha) and its angle's sine,
/// cosine and slide phase, read only by the `BACKGROUND` variant (ADR-0274).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
struct StyleGpu {
    shape: [f32; 4],
    size: [f32; 4],
    border: [f32; 4],
    border2: [f32; 4],
    bg: [f32; 4],
    bg2: [f32; 4],
    bg_dir: [f32; 4],
}

const STYLE_GPU_SIZE: u64 = std::mem::size_of::<StyleGpu>() as u64;

const LAYER_GPU_SIZE: u64 = std::mem::size_of::<LayerGpu>() as u64;

const YUV_GPU_SIZE: u64 = std::mem::size_of::<YuvGpu>() as u64;

/// A drawn layer's pipeline: bit 0 styled, bit 1 4:2:0, bit 2 scrolling (wrap).
const STYLED: u8 = 1;
const YUV: u8 = 2;
const WRAP: u8 = 4;
/// With `STYLED`: the layer's border has a gradient, drawn by the gradient variant of
/// its pipeline (ADR-0214).
const GRADIENT: u8 = 8;
/// With no other bit or with `YUV` alone: every pixel the layer draws is opaque at full
/// opacity, so it is drawn by the no-blend variant, which does not read the target
/// (perf audit R-06).
const OPAQUE: u8 = 16;
/// With `STYLED`: the layer has a background under its picture, drawn by the background
/// variant of its pipeline (ADR-0274).
const BACKGROUND: u8 = 32;

/// How far, in target pixels, a covering layer's edge may sit inside the target and still
/// cover every pixel centre (perf audit R-06). Below half a pixel; the skew allowance
/// keeps the sum there.
const COVER_EDGE: f32 = 0.25;
const COVER_SKEW: f32 = 0.01;

/// The most scrolling layers one compositor draws per call, or per tick over all the
/// passes of a list with group spans (ADR-0150 decision 7, ADR-0193 decision 2).
pub const MAX_SCROLL_LAYERS: u32 = 64;

/// Bytes between two scroll records: the dynamic offset alignment WebGPU guarantees.
const SCROLL_STRIDE: u64 = 256;

const SCROLL_GPU_SIZE: u64 = std::mem::size_of::<ScrollGpu>() as u64;

/// The compositor of one canvas.
pub struct Compositor {
    canvas: CanvasDesc,
    /// Draws layers without a style (ADR-0053 decision 3: unchanged by styles).
    pipeline: wgpu::RenderPipeline,
    /// Draws styled layers: shape, border, a quad grown by one pixel.
    styled: wgpu::RenderPipeline,
    /// Draws 4:2:0 layers without a style, sampling Y' and CbCr (R-11 step b).
    yuv: wgpu::RenderPipeline,
    /// Draws styled 4:2:0 layers.
    yuv_styled: wgpu::RenderPipeline,
    /// `pipeline` without blending, for opaque layers at full opacity (R-06).
    opaque: wgpu::RenderPipeline,
    /// `yuv` without blending, for 4:2:0 layers at full opacity (R-06).
    yuv_opaque: wgpu::RenderPipeline,
    layers_buffer: wgpu::Buffer,
    styles_buffer: wgpu::Buffer,
    /// One colour record per drawn layer, read only by the 4:2:0 pipelines.
    yuv_buffer: wgpu::Buffer,
    layers_bind_group: wgpu::BindGroup,
    staging: Vec<LayerGpu>,
    style_staging: Vec<StyleGpu>,
    yuv_staging: Vec<YuvGpu>,
    /// Per drawn layer: its pipeline (`STYLED`, `YUV`, `WRAP` bits). Room for `reserved`.
    kinds: Vec<u8>,
    /// Per drawn layer: its index in the call's layer slice. Room for `reserved`.
    order: Vec<u32>,
    reserved: u32,
}

fn storage_entry(binding: u32, min: u64) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only: true },
            has_dynamic_offset: false,
            min_binding_size: wgpu::BufferSize::new(min),
        },
        count: None,
    }
}

/// The compositor's group 0 layout: layers (0), styles (1), 4:2:0 colour records (2).
/// One per device, on [`GpuContext`].
pub(crate) fn layers_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("rbs-gpu layers"),
        entries: &[
            storage_entry(0, LAYER_GPU_SIZE),
            storage_entry(1, STYLE_GPU_SIZE),
            storage_entry(2, YUV_GPU_SIZE),
        ],
    })
}

/// The scrolling pipelines of one device (ADR-0150 decision 7): a wrap variant of the
/// plain, styled, 4:2:0 and styled 4:2:0 pipelines, with group 2 holding one scroll
/// record bound at a dynamic offset. Built once, by
/// [`GpuContext::prepare_scrolling`].
pub(crate) struct WrapSet {
    scroll_layout: wgpu::BindGroupLayout,
    /// Indexed by `STYLED | YUV` bits.
    pipelines: [wgpu::RenderPipeline; 4],
}

impl WrapSet {
    pub(crate) fn new(ctx: &GpuContext) -> Self {
        let device = ctx.device();
        let source = concat!(
            include_str!("shaders/composite.wgsl"),
            "\n",
            include_str!("shaders/wrap.wgsl")
        );
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("rbs-gpu composite wrap"),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
        let scroll_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("rbs-gpu scroll record"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: wgpu::BufferSize::new(SCROLL_GPU_SIZE),
                },
                count: None,
            }],
        });
        let rgb = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("rbs-gpu composite wrap"),
            bind_group_layouts: &[
                Some(&ctx.layers_layout),
                Some(&ctx.sampled_layout),
                Some(&scroll_layout),
            ],
            immediate_size: 0,
        });
        let yuv = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("rbs-gpu composite wrap 4:2:0"),
            bind_group_layouts: &[
                Some(&ctx.layers_layout),
                Some(&ctx.yuv_layout),
                Some(&scroll_layout),
            ],
            immediate_size: 0,
        });
        let pipelines = [
            pipeline(device, &rgb, &module, "rbs-gpu wrap", "vs_wrap", "fs_wrap"),
            pipeline(
                device,
                &rgb,
                &module,
                "rbs-gpu wrap styled",
                "vs_styled",
                "fs_wrap_styled",
            ),
            pipeline(
                device,
                &yuv,
                &module,
                "rbs-gpu wrap 4:2:0",
                "vs_wrap",
                "fs_yuv_wrap",
            ),
            pipeline(
                device,
                &yuv,
                &module,
                "rbs-gpu wrap 4:2:0 styled",
                "vs_styled",
                "fs_yuv_wrap_styled",
            ),
        ];
        Self {
            scroll_layout,
            pipelines,
        }
    }
}

/// The border gradient pipelines of one device (ADR-0214): the styled pipelines compiled
/// with the shader's `GRADIENT` constant set, so a solid border never pays for any of it.
/// Built once, by [`GpuContext::prepare_gradients`], and only after a border gets a
/// gradient (P13); the scrolling ones only once something with a gradient scrolls.
pub(crate) struct GradientSet {
    /// Indexed by the `YUV` bit: styled, styled 4:2:0.
    pub(crate) plain: [wgpu::RenderPipeline; 2],
}

impl GradientSet {
    pub(crate) fn new(ctx: &GpuContext) -> Self {
        Self::with(ctx, &[("GRADIENT", 1.0)])
    }

    /// The styled pipelines with the shader constants `on` set (the background
    /// variants, ADR-0274, set `BACKGROUND` and maybe `GRADIENT`).
    pub(crate) fn with(ctx: &GpuContext, on: &[(&str, f64)]) -> Self {
        let device = ctx.device();
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("rbs-gpu composite gradient"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/composite.wgsl").into()),
        });
        let rgb = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("rbs-gpu composite gradient"),
            bind_group_layouts: &[Some(&ctx.layers_layout), Some(&ctx.sampled_layout)],
            immediate_size: 0,
        });
        let yuv = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("rbs-gpu composite gradient 4:2:0"),
            bind_group_layouts: &[Some(&ctx.layers_layout), Some(&ctx.yuv_layout)],
            immediate_size: 0,
        });
        Self {
            plain: [
                pipeline_with(
                    device,
                    &rgb,
                    &module,
                    "rbs-gpu composite gradient styled",
                    "vs_styled",
                    "fs_styled",
                    on,
                ),
                pipeline_with(
                    device,
                    &yuv,
                    &module,
                    "rbs-gpu composite gradient 4:2:0 styled",
                    "vs_styled",
                    "fs_yuv_styled",
                    on,
                ),
            ],
        }
    }
}

/// The scrolling border gradient pipelines (ADR-0214 with ADR-0150): the wrap styled
/// pipelines with `GRADIENT` set. Needs the scroll record layout, so only after
/// [`GpuContext::prepare_scrolling`].
pub(crate) struct GradientWrapSet {
    /// Indexed by the `YUV` bit: wrap styled, wrap styled 4:2:0.
    pub(crate) pipelines: [wgpu::RenderPipeline; 2],
}

impl GradientWrapSet {
    pub(crate) fn new(ctx: &GpuContext, wrap: &WrapSet) -> Self {
        Self::with(ctx, wrap, &[("GRADIENT", 1.0)])
    }

    /// The wrap styled pipelines with the shader constants `on` set (ADR-0274).
    pub(crate) fn with(ctx: &GpuContext, wrap: &WrapSet, on: &[(&str, f64)]) -> Self {
        let device = ctx.device();
        let source = concat!(
            include_str!("shaders/composite.wgsl"),
            "\n",
            include_str!("shaders/wrap.wgsl")
        );
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("rbs-gpu composite wrap gradient"),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
        let layout = |label: &str, group1: &wgpu::BindGroupLayout| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: &[
                    Some(&ctx.layers_layout),
                    Some(group1),
                    Some(&wrap.scroll_layout),
                ],
                immediate_size: 0,
            })
        };
        let rgb = layout("rbs-gpu wrap gradient", &ctx.sampled_layout);
        let yuv = layout("rbs-gpu wrap gradient 4:2:0", &ctx.yuv_layout);
        Self {
            pipelines: [
                pipeline_with(
                    device,
                    &rgb,
                    &module,
                    "rbs-gpu wrap gradient styled",
                    "vs_styled",
                    "fs_wrap_styled",
                    on,
                ),
                pipeline_with(
                    device,
                    &yuv,
                    &module,
                    "rbs-gpu wrap gradient 4:2:0 styled",
                    "vs_styled",
                    "fs_yuv_wrap_styled",
                    on,
                ),
            ],
        }
    }
}

/// One compositor's scroll records (ADR-0150 decision 7): a uniform buffer of
/// [`MAX_SCROLL_LAYERS`] records 256 bytes apart and its group 2 bind group. Built on
/// the control thread with [`ScrollBinding::new`] and handed to the compositor's node,
/// with a staging array so a draw writes every record in one queue write.
#[derive(Debug)]
pub struct ScrollBinding {
    buffer: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    /// Room for every record, 256 bytes apart; reserved here, never grown.
    staging: Vec<u8>,
}

impl ScrollBinding {
    /// Builds the scrolling pipelines of `ctx`'s device if needed
    /// ([`GpuContext::prepare_scrolling`]) and a record buffer for one compositor.
    /// Allocates and may compile shaders: control thread only.
    pub fn new(ctx: &GpuContext) -> Self {
        ctx.prepare_scrolling();
        let device = ctx.device();
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("rbs-gpu scroll records"),
            size: SCROLL_STRIDE * u64::from(MAX_SCROLL_LAYERS),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let layout = match ctx.wrap.get() {
            Some(set) => &set.scroll_layout,
            // `prepare_scrolling` just filled it; kept total for the type system.
            None => &ctx.layers_layout,
        };
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("rbs-gpu scroll records"),
            layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &buffer,
                    offset: 0,
                    size: wgpu::BufferSize::new(SCROLL_GPU_SIZE),
                }),
            }],
        });
        let staging = Vec::with_capacity((SCROLL_STRIDE * u64::from(MAX_SCROLL_LAYERS)) as usize);
        Self {
            buffer,
            bind_group,
            staging,
        }
    }
}

fn pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    module: &wgpu::ShaderModule,
    label: &str,
    vs: &str,
    fs: &str,
) -> wgpu::RenderPipeline {
    pipeline_with(device, layout, module, label, vs, fs, &[])
}

/// [`pipeline`] with values for the shader's overridable constants (the border gradient
/// variant sets `GRADIENT`).
fn pipeline_with(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    module: &wgpu::ShaderModule,
    label: &str,
    vs: &str,
    fs: &str,
    constants: &[(&str, f64)],
) -> wgpu::RenderPipeline {
    let blend = Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING);
    build_pipeline(device, layout, module, [label, vs, fs], constants, blend)
}

/// A compositor pipeline with `blend`; `None` writes the fragment as it is (R-06's
/// opaque variants).
fn build_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    module: &wgpu::ShaderModule,
    [label, vs, fs]: [&str; 3],
    constants: &[(&str, f64)],
    blend: Option<wgpu::BlendState>,
) -> wgpu::RenderPipeline {
    let options = wgpu::PipelineCompilationOptions {
        constants,
        ..Default::default()
    };
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module,
            entry_point: Some(vs),
            compilation_options: options.clone(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some(fs),
            compilation_options: options,
            targets: &[Some(wgpu::ColorTargetState {
                format: crate::CANVAS_FORMAT,
                blend,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

impl Compositor {
    /// Creates the compositor for a canvas and reserves room for `max_layers` layers.
    pub fn new(ctx: &GpuContext, canvas: CanvasDesc, max_layers: u32) -> Result<Self, GpuError> {
        let max = ctx.max_texture_dimension();
        if canvas.width == 0 || canvas.height == 0 || canvas.width > max || canvas.height > max {
            return Err(GpuError::InvalidSize {
                width: canvas.width,
                height: canvas.height,
            });
        }
        let device = ctx.device();
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("rbs-gpu composite"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/composite.wgsl").into()),
        });
        let layers_layout = &ctx.layers_layout;
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("rbs-gpu composite"),
            bind_group_layouts: &[Some(layers_layout), Some(&ctx.sampled_layout)],
            immediate_size: 0,
        });
        let plain = pipeline(
            device,
            &pipeline_layout,
            &module,
            "rbs-gpu composite",
            "vs_main",
            "fs_main",
        );
        let styled = pipeline(
            device,
            &pipeline_layout,
            &module,
            "rbs-gpu composite styled",
            "vs_styled",
            "fs_styled",
        );
        let yuv_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("rbs-gpu composite 4:2:0"),
            bind_group_layouts: &[Some(layers_layout), Some(&ctx.yuv_layout)],
            immediate_size: 0,
        });
        let yuv = pipeline(
            device,
            &yuv_layout,
            &module,
            "rbs-gpu composite 4:2:0",
            "vs_main",
            "fs_yuv",
        );
        let yuv_styled = pipeline(
            device,
            &yuv_layout,
            &module,
            "rbs-gpu composite 4:2:0 styled",
            "vs_styled",
            "fs_yuv_styled",
        );
        let opaque = build_pipeline(
            device,
            &pipeline_layout,
            &module,
            ["rbs-gpu composite opaque", "vs_main", "fs_main"],
            &[],
            None,
        );
        let yuv_opaque = build_pipeline(
            device,
            &yuv_layout,
            &module,
            ["rbs-gpu composite 4:2:0 opaque", "vs_main", "fs_yuv"],
            &[],
            None,
        );
        let reserved = max_layers.max(1);
        let (buffers, layers_bind_group) = create_layers_buffer(ctx, layers_layout, reserved);
        Ok(Self {
            canvas,
            pipeline: plain,
            styled,
            yuv,
            yuv_styled,
            opaque,
            yuv_opaque,
            layers_buffer: buffers.layers,
            styles_buffer: buffers.styles,
            yuv_buffer: buffers.yuv,
            layers_bind_group,
            staging: Vec::with_capacity(reserved as usize),
            style_staging: Vec::with_capacity(reserved as usize),
            yuv_staging: Vec::with_capacity(reserved as usize),
            kinds: Vec::with_capacity(reserved as usize),
            order: Vec::with_capacity(reserved as usize),
            reserved,
        })
    }

    /// The canvas this compositor renders.
    pub fn canvas(&self) -> CanvasDesc {
        self.canvas
    }

    /// Layers that fit without calling [`Compositor::reserve_layers`].
    pub fn reserved_layers(&self) -> u32 {
        self.reserved
    }

    /// Grows the layer capacity. Allocates; call from the control thread on scene change.
    pub fn reserve_layers(&mut self, ctx: &GpuContext, max_layers: u32) -> Result<(), GpuError> {
        if max_layers <= self.reserved {
            return Ok(());
        }
        let (buffers, bind_group) = create_layers_buffer(ctx, &ctx.layers_layout, max_layers);
        self.layers_buffer = buffers.layers;
        self.styles_buffer = buffers.styles;
        self.yuv_buffer = buffers.yuv;
        self.layers_bind_group = bind_group;
        self.staging.clear();
        self.staging.reserve(max_layers as usize);
        self.style_staging.clear();
        self.style_staging.reserve(max_layers as usize);
        self.yuv_staging.clear();
        self.yuv_staging.reserve(max_layers as usize);
        self.kinds.clear();
        self.kinds.reserve(max_layers as usize);
        self.order.clear();
        self.order.reserve(max_layers as usize);
        self.reserved = max_layers;
        Ok(())
    }

    /// Clears `target` to transparent black and draws `layers` bottom to top. Layers with
    /// a scroll draw nothing here (counted); see [`Compositor::render_scrolled`].
    ///
    /// Hot path. Layers whose texture is stale or not sampleable are skipped and counted.
    pub fn render(
        &mut self,
        ctx: &GpuContext,
        pool: &TexturePool,
        layers: &[Layer],
        target: TextureId,
    ) -> Result<RenderStats, GpuError> {
        self.render_scrolled(ctx, pool, layers, target, None, 0)
    }

    /// [`Compositor::render`] with this compositor's scroll records (ADR-0150): layers
    /// with [`Layer::scroll`] are drawn by the device's wrap pipelines, each with its
    /// record, from record slot `base` on (ADR-0193 decision 2: several passes of one
    /// tick write distinct slots, so a later pass never overwrites an earlier pass's
    /// records before its submit). Without `scroll`, without the device's wrap pipelines
    /// ([`GpuContext::prepare_scrolling`]) or past [`MAX_SCROLL_LAYERS`], a scrolling
    /// layer draws nothing and counts in `unscrolled_layers`.
    ///
    /// Hot path: one queue write for all scroll records, no allocation in RBS code.
    pub fn render_scrolled(
        &mut self,
        ctx: &GpuContext,
        pool: &TexturePool,
        layers: &[Layer],
        target: TextureId,
        scroll: Option<&mut ScrollBinding>,
        base: u32,
    ) -> Result<RenderStats, GpuError> {
        self.pass(ctx, pool, layers, target, scroll, base, true)
    }

    /// [`Compositor::render_scrolled`] into an intermediate of its own size (a group
    /// span, ADR-0193 decision 3): any `Rgba16Float` render target; layer transforms map
    /// to the target's pixels (the span's window space). The canvas-size check does not
    /// apply.
    pub fn render_intermediate(
        &mut self,
        ctx: &GpuContext,
        pool: &TexturePool,
        layers: &[Layer],
        target: TextureId,
        scroll: Option<&mut ScrollBinding>,
        base: u32,
    ) -> Result<RenderStats, GpuError> {
        self.pass(ctx, pool, layers, target, scroll, base, false)
    }

    /// Writes the staged layer, colour, style and scroll records of one pass: one queue
    /// write each, and none for an empty array.
    fn write_records(
        &self,
        ctx: &GpuContext,
        scroll: Option<&ScrollBinding>,
        base: u32,
        any_yuv: bool,
    ) {
        if !self.staging.is_empty() {
            ctx.queue()
                .write_buffer(&self.layers_buffer, 0, bytemuck::cast_slice(&self.staging));
        }
        if any_yuv {
            ctx.queue()
                .write_buffer(&self.yuv_buffer, 0, bytemuck::cast_slice(&self.yuv_staging));
        }
        if !self.style_staging.is_empty() {
            ctx.queue().write_buffer(
                &self.styles_buffer,
                0,
                bytemuck::cast_slice(&self.style_staging),
            );
        }
        if let Some(binding) = scroll
            && !binding.staging.is_empty()
        {
            let at = u64::from(base) * SCROLL_STRIDE;
            ctx.queue()
                .write_buffer(&binding.buffer, at, &binding.staging);
        }
    }

    /// The pass's render target, checked: room for `layers`, the canvas format and a
    /// render attachment, and with `canvas`, the canvas size.
    fn target<'p>(
        &self,
        pool: &'p TexturePool,
        layers: usize,
        target: TextureId,
        canvas: bool,
    ) -> Result<&'p crate::pool::PooledTexture, GpuError> {
        let count = u32::try_from(layers).unwrap_or(u32::MAX);
        if count > self.reserved {
            return Err(GpuError::TooManyLayers {
                requested: count,
                reserved: self.reserved,
            });
        }
        let tex = pool.get(target).ok_or(GpuError::StaleTexture(target))?;
        let desc = tex.desc();
        if desc.format != crate::CANVAS_FORMAT
            || (canvas && (desc.width != self.canvas.width || desc.height != self.canvas.height))
            || !desc.usage.contains(wgpu::TextureUsages::RENDER_ATTACHMENT)
        {
            return Err(GpuError::TargetMismatch(target));
        }
        Ok(tex)
    }

    #[allow(clippy::too_many_arguments)] // The two public passes above name them.
    fn pass(
        &mut self,
        ctx: &GpuContext,
        pool: &TexturePool,
        layers: &[Layer],
        target: TextureId,
        mut scroll: Option<&mut ScrollBinding>,
        base: u32,
        canvas: bool,
    ) -> Result<RenderStats, GpuError> {
        let target_tex = self.target(pool, layers.len(), target, canvas)?;
        let desc = target_tex.desc();
        let free_records = MAX_SCROLL_LAYERS.saturating_sub(base);
        let wrap = ctx.wrap.get();
        if wrap.is_none() {
            scroll = None;
        }
        if let Some(binding) = scroll.as_deref_mut() {
            binding.staging.clear();
        }

        let (w, h) = (desc.width as f32, desc.height as f32);
        let mut stats = RenderStats::default();
        // Capacity is `reserved`, so these pushes never allocate.
        self.staging.clear();
        self.style_staging.clear();
        self.yuv_staging.clear();
        self.kinds.clear();
        self.order.clear();
        let mut any_yuv = false;
        let mut scrolled = 0u32;
        // Layers under the topmost one that covers the whole target are never seen
        // (R-06): CPU checks only, from the top down, before any other skip.
        let first = layers
            .iter()
            .rposition(|layer| covers(pool, layer, w, h))
            .unwrap_or(0);
        stats.culled_layers = first as u32;
        for (index, layer) in layers.iter().enumerate().skip(first) {
            // A fully transparent layer blends to nothing. Skip it before sampling
            // (docs/specs/gpu-compositor.md). A later frame with opacity above 0 draws
            // the same texture; the source stays scheduled.
            if layer.opacity <= 0.0 {
                stats.skipped_layers += 1;
                continue;
            }
            let Some((_, colour)) = sampled(pool, layer) else {
                stats.skipped_layers += 1;
                continue;
            };
            let t = &layer.transform;
            let c = &layer.crop;
            // A crop larger than the picture (a window that shrank under it) draws
            // nothing rather than a mirrored strip (ADR-0058).
            if !has_picture(c) {
                stats.empty_crop_layers += 1;
                continue;
            }
            let mut kind = 0;
            if let Some(record) = layer.scroll {
                // Draws nothing rather than the whole picture squeezed into the window.
                let Some(binding) = scroll.as_deref_mut().filter(|_| scrolled < free_records)
                else {
                    stats.unscrolled_layers += 1;
                    continue;
                };
                // Within the capacity reserved in `ScrollBinding::new`: no allocation.
                binding
                    .staging
                    .extend_from_slice(bytemuck::bytes_of(&record));
                let pad = SCROLL_STRIDE as usize - std::mem::size_of::<ScrollGpu>();
                binding.staging.resize(binding.staging.len() + pad, 0);
                scrolled += 1;
                kind |= WRAP;
            }
            // A singular transform (a nested scene of no size) has no pixel to grow
            // the quad by: the plain pipeline draws it, which draws nothing.
            let singular = (t.a * t.d - t.b * t.c).abs() < 1e-6;
            let (style, gradient, background) = layer_style_record(ctx, layer, singular);
            // Styled layers name their style record; the plain shader never reads it.
            let style_index = match style {
                Some(record) => {
                    self.style_staging.push(record);
                    (self.style_staging.len() - 1) as f32
                }
                None => 0.0,
            };
            if style.is_some() {
                kind |= STYLED;
                if gradient {
                    kind |= GRADIENT;
                }
                if background {
                    kind |= BACKGROUND;
                }
            }
            let is_yuv = colour.is_some();
            if let Some(record) = colour {
                kind |= YUV;
                any_yuv = true;
                self.yuv_staging.push(record);
            } else {
                // Keeps the records in step with the instances; never read.
                self.yuv_staging.push(YuvGpu::zeroed());
            }
            if (kind == 0 || kind == YUV) && draws_opaque(layer, is_yuv) {
                kind |= OPAQUE;
            }
            self.kinds.push(kind);
            self.order.push(index as u32);
            self.staging.push(LayerGpu {
                m: [t.a, t.b, t.c, t.d],
                t: [t.tx, t.ty, w, h],
                crop: [c.u0, c.v0, c.u1, c.v1],
                params: [
                    layer.opacity.clamp(0.0, 1.0),
                    layer.source_transfer.code(),
                    if layer.opaque { 1.0 } else { 0.0 },
                    style_index,
                ],
            });
        }
        stats.drawn_layers = self.staging.len() as u32;
        self.write_records(ctx, scroll.as_deref(), base, any_yuv);
        let records = scroll.as_deref();

        let mut encoder = ctx
            .device()
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("rbs-gpu composite"),
            });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("rbs-gpu composite"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target_tex.view(),
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.layers_bind_group, &[]);
            let mut bound = 0u8;
            let mut slot = base;
            for (instance, (&kind, &index)) in self.kinds.iter().zip(&self.order).enumerate() {
                let Some(bind_group) = layers
                    .get(index as usize)
                    .and_then(|layer| sampled_bind_group(pool, layer))
                else {
                    continue;
                };
                if kind != bound {
                    let wrap_pipeline =
                        |bits: u8| wrap.map(|set| &set.pipelines[usize::from(bits & 3)]);
                    let next = match kind {
                        k if k & BACKGROUND != 0 => background_pipeline(ctx, k),
                        k if k & GRADIENT != 0 => gradient_pipeline(ctx, k),
                        0 => Some(&self.pipeline),
                        STYLED => Some(&self.styled),
                        YUV => Some(&self.yuv),
                        3 => Some(&self.yuv_styled),
                        OPAQUE => Some(&self.opaque),
                        k if k == OPAQUE | YUV => Some(&self.yuv_opaque),
                        bits => wrap_pipeline(bits),
                    };
                    let Some(next) = next else {
                        continue;
                    };
                    pass.set_pipeline(next);
                    bound = kind;
                }
                pass.set_bind_group(1, bind_group, &[]);
                if kind & WRAP != 0 {
                    let Some(binding) = records else {
                        continue;
                    };
                    let offset = slot * SCROLL_STRIDE as u32;
                    pass.set_bind_group(2, &binding.bind_group, &[offset]);
                    slot += 1;
                }
                let instance = instance as u32;
                pass.draw(0..6, instance..instance + 1);
            }
        }
        ctx.queue().submit(Some(encoder.finish()));
        Ok(stats)
    }
}

/// A layer's style record and whether it is the gradient variant's. A gradient draws only
/// when the device has its pipelines; until then the border draws its start colour
/// (`GpuContext::prepare_gradients` runs before a list with a gradient is sent). A
/// singular transform has no pixel to grow the quad by: no record, the plain pipeline.
/// The same holds for a background (ADR-0274): until `GpuContext::prepare_backgrounds`
/// has built its pipelines the layer draws without it.
fn layer_style_record(
    ctx: &GpuContext,
    layer: &Layer,
    singular: bool,
) -> (Option<StyleGpu>, bool, bool) {
    let scrolls = layer.scroll.is_some();
    let gradient = layer.style.has_gradient() && ctx.gradients_ready(scrolls);
    let background = layer.style.has_background() && ctx.backgrounds_ready(scrolls);
    let record = if singular {
        None
    } else {
        layer.style.gpu(gradient, background)
    };
    (record, gradient, background)
}

/// The background pipeline of a layer of kind `kind` (`BACKGROUND` set, ADR-0274),
/// with the border gradient when `GRADIENT` is set too.
fn background_pipeline(ctx: &GpuContext, kind: u8) -> Option<&wgpu::RenderPipeline> {
    let yuv = usize::from(kind & YUV != 0);
    let gradient = usize::from(kind & GRADIENT != 0);
    if kind & WRAP != 0 {
        ctx.background_wrap
            .get()
            .map(|sets| &sets[gradient].pipelines[yuv])
    } else {
        ctx.background.get().map(|sets| &sets[gradient].plain[yuv])
    }
}

/// The border gradient pipeline of a layer of kind `kind` (`GRADIENT` set).
fn gradient_pipeline(ctx: &GpuContext, kind: u8) -> Option<&wgpu::RenderPipeline> {
    let yuv = usize::from(kind & YUV != 0);
    if kind & WRAP != 0 {
        ctx.gradient_wrap.get().map(|set| &set.pipelines[yuv])
    } else {
        ctx.gradient.get().map(|set| &set.plain[yuv])
    }
}

/// True when every pixel `layer` draws is opaque and at full opacity, when it is drawn
/// by the plain or 4:2:0 pipeline: blending it over the target gives the layer's own
/// colour, so its no-blend variant draws the same (R-06). An `opaque` RGB layer's alpha
/// is forced to 1; a 4:2:0 layer's colour is always opaque.
fn draws_opaque(layer: &Layer, yuv: bool) -> bool {
    layer.opacity >= 1.0 && (yuv || layer.opaque)
}

/// True when `layer` draws an opaque colour on every pixel centre of a `w x h` target
/// (R-06): drawable, plain (no style, no scroll), [`draws_opaque`], axis-aligned and
/// reaching each edge within [`COVER_EDGE`]. Then nothing below it shows. Pure
/// arithmetic and pool lookups (for a 4:2:0 candidate, its colour record is computed
/// once more here): no allocation. A transform that is not finite never covers.
fn covers(pool: &TexturePool, layer: &Layer, w: f32, h: f32) -> bool {
    let t = &layer.transform;
    let finite = [t.a, t.d, t.tx, t.ty].iter().all(|v| v.is_finite());
    let skew = t.b.abs() + t.c.abs();
    let skewed = skew.is_nan() || skew > COVER_SKEW;
    if layer.scroll.is_some()
        || !layer.style.is_plain()
        || !has_picture(&layer.crop)
        || !finite
        || skewed
    {
        return false;
    }
    let (x0, x1) = (t.tx.min(t.tx + t.a), t.tx.max(t.tx + t.a));
    let (y0, y1) = (t.ty.min(t.ty + t.d), t.ty.max(t.ty + t.d));
    if !(x0 <= COVER_EDGE && y0 <= COVER_EDGE && x1 >= w - COVER_EDGE && y1 >= h - COVER_EDGE) {
        return false;
    }
    let Some(tex) = pool.get(layer.texture) else {
        return false;
    };
    if tex.sampled_bind_group().is_some() {
        return draws_opaque(layer, false);
    }
    if tex.yuv_bind_group().is_some()
        && matches!(
            tex.desc().format,
            wgpu::TextureFormat::NV12 | wgpu::TextureFormat::P010
        )
    {
        return draws_opaque(layer, true);
    }
    false
}

/// Bind group lookup without recomputing `yuv_params` (for the draw loop, after
/// staging has already validated the layer and written its colour record).
fn sampled_bind_group<'p>(pool: &'p TexturePool, layer: &Layer) -> Option<&'p wgpu::BindGroup> {
    let tex = pool.get(layer.texture)?;
    tex.sampled_bind_group().or_else(|| tex.yuv_bind_group())
}

/// True when `crop` leaves an area of the texture; `!(a > b)` is also true for NaN.
fn has_picture(crop: &UvRect) -> bool {
    crop.u1 > crop.u0 && crop.v1 > crop.v0
}

/// The bind group a layer draws with and, for a 4:2:0 texture, its colour record; `None`
/// when the layer cannot be drawn. Pure arithmetic for the record: no allocation.
fn sampled<'p>(
    pool: &'p TexturePool,
    layer: &Layer,
) -> Option<(&'p wgpu::BindGroup, Option<YuvGpu>)> {
    let tex = pool.get(layer.texture)?;
    if let Some(group) = tex.sampled_bind_group() {
        return Some((group, None));
    }
    let group = tex.yuv_bind_group()?;
    let bits = match tex.desc().format {
        wgpu::TextureFormat::NV12 => 8,
        wgpu::TextureFormat::P010 => 10,
        _ => return None,
    };
    let record = yuv_params(layer.ycbcr, bits).ok()?;
    Some((group, Some(record)))
}

/// The compositor's per-layer storage buffers.
struct LayerBuffers {
    layers: wgpu::Buffer,
    styles: wgpu::Buffer,
    yuv: wgpu::Buffer,
}

fn create_layers_buffer(
    ctx: &GpuContext,
    layout: &wgpu::BindGroupLayout,
    max_layers: u32,
) -> (LayerBuffers, wgpu::BindGroup) {
    let buffer = |label: &str, size: u64| {
        ctx.device().create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: size * u64::from(max_layers),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    };
    let layers = buffer("rbs-gpu layers", LAYER_GPU_SIZE);
    let styles = buffer("rbs-gpu layer styles", STYLE_GPU_SIZE);
    let yuv = buffer("rbs-gpu layer 4:2:0 colour", YUV_GPU_SIZE);
    let bind_group = ctx.device().create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("rbs-gpu layers"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: layers.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: styles.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: yuv.as_entire_binding(),
            },
        ],
    });
    (
        LayerBuffers {
            layers,
            styles,
            yuv,
        },
        bind_group,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOX: [f32; 2] = [320.0, -180.0];

    fn shape(s: LayerStyle) -> [f32; 4] {
        s.gpu(false, false).map(|g| g.shape).unwrap_or([0.0; 4])
    }

    #[test]
    fn a_plain_box_takes_the_plain_pipeline() {
        assert!(LayerStyle::default().is_plain());
        let s = LayerStyle::new(LayerShape::Rounded { radius: 0.0 }, 0.0, [0; 4], BOX);
        assert!(s.is_plain());
        let s = LayerStyle::new(
            LayerShape::Rounded { radius: f32::NAN },
            f32::INFINITY,
            [0; 4],
            BOX,
        );
        assert!(s.is_plain());
        // A circle in a box with no area draws nothing extra either.
        assert!(LayerStyle::new(LayerShape::Circle, 0.0, [0; 4], [0.0, 10.0]).is_plain());
    }

    #[test]
    fn a_plain_box_with_a_background_is_styled_only_once_its_pipelines_exist() {
        let s = LayerStyle::new(LayerShape::Box, 0.0, [0; 4], BOX).with_background(
            [255, 0, 0, 255],
            [0, 0, 255, 255],
            90.0,
        );
        assert!(!s.is_plain());
        // Without the background pipelines the layer keeps the plain pipeline.
        assert!(s.gpu(false, false).is_none());
        let record = s.gpu(false, true).unwrap();
        assert_eq!(record.bg, [1.0, 0.0, 0.0, 1.0]);
        assert_eq!(record.bg2, [0.0, 0.0, 1.0, 1.0]);
        assert!((record.bg_dir[0] - 1.0).abs() < 1e-6 && record.bg_dir[1].abs() < 1e-6);
        assert_eq!(STYLE_GPU_SIZE, 112);
    }

    #[test]
    fn a_moving_background_alone_moves_the_layer() {
        let still = LayerStyle::new(LayerShape::Box, 0.0, [0; 4], BOX).with_background(
            [255, 0, 0, 255],
            [0, 0, 255, 255],
            0.0,
        );
        assert!(!still.is_moving());
        let moving = still.with_background_motion(LayerMotion {
            rotate: false,
            speed: 0.25,
        });
        assert!(moving.is_moving());
        // One second at a quarter cycle per second: phase 0.5 of 2.
        let at = moving.at(Timestamp::from_nanos(1_000_000_000));
        assert!((at.background.unwrap().phase - 0.5).abs() < 1e-6);
        assert_eq!(at.gradient, None);
    }

    #[test]
    fn shapes_and_borders_reach_the_shader() {
        let s = LayerStyle::new(LayerShape::Rounded { radius: 12.0 }, 0.0, [0; 4], BOX);
        assert_eq!(shape(s), [1.0, 12.0, 0.0, 0.0]);
        assert_eq!(
            s.gpu(false, false).map(|g| g.size),
            Some([320.0, 180.0, 0.0, 0.0])
        );
        let s = LayerStyle::new(LayerShape::Box, 4.0, [255; 4], BOX);
        assert_eq!(shape(s), [1.0, 0.0, 4.0, 0.0]);
        let s = LayerStyle::new(LayerShape::Circle, -3.0, [255; 4], BOX);
        assert_eq!(shape(s), [2.0, 0.0, 0.0, 0.0]);
        assert_eq!(
            shape(LayerStyle::new(LayerShape::Ellipse, 0.0, [0; 4], BOX))[0],
            3.0
        );
        assert_eq!(
            shape(LayerStyle::new(LayerShape::Triangle, 0.0, [0; 4], BOX))[0],
            4.0
        );
        assert_eq!(
            shape(LayerStyle::new(LayerShape::Arrow, 0.0, [0; 4], BOX))[0],
            5.0
        );
        assert!(!LayerStyle::new(LayerShape::Triangle, 0.0, [0; 4], BOX).is_plain());
        assert!(!LayerStyle::new(LayerShape::Arrow, 0.0, [0; 4], BOX).is_plain());
    }

    #[test]
    fn rgba8_uploads_are_straight_and_other_srgb_layouts_premultiplied() {
        use rbs_core::media::{PixelFormat, Size, VideoFormat};
        use wgpu::TextureFormat as T;
        let f = |p| VideoFormat::new(Size::new(2, 2), p, ColorSpace::SRGB);
        let rgba = f(PixelFormat::Rgba8);
        let bgra = f(PixelFormat::Bgra8);
        assert_eq!(Transfer::of(&rgba, T::Rgba8Unorm), Transfer::SrgbStraight);
        assert_eq!(Transfer::of(&bgra, T::Bgra8Unorm), Transfer::Srgb);
        assert_eq!(Transfer::of(&rgba, T::Rgba8UnormSrgb), Transfer::Linear);
        let mut linear = rgba;
        linear.color = ColorSpace::LINEAR_BT709;
        assert_eq!(Transfer::of(&linear, T::Rgba16Float), Transfer::Linear);
        assert_eq!(
            [Transfer::Linear, Transfer::Srgb, Transfer::SrgbStraight].map(Transfer::code),
            [0.0, 1.0, 2.0]
        );
    }

    #[test]
    fn border_colours_are_linear_and_premultiplied() {
        assert_eq!(linear_premultiplied([255, 255, 255, 255]), [1.0; 4]);
        let [r, g, b, a] = linear_premultiplied([255, 0, 188, 128]);
        assert!((a - 128.0 / 255.0).abs() < 1e-6);
        assert!((r - a).abs() < 1e-6 && g == 0.0);
        // sRGB 188 is about 0.5 linear.
        assert!((b / a - 0.5).abs() < 0.01);
    }
}
