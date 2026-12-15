//! Canvas to NV12 or P010 conversion for encoders (BT.709, limited range).
//!
//! Two outputs: one multi-planar texture ([`surface_desc`],
//! [`YuvConverter::convert_to_surface`]) where the device supports the format
//! (capability `gpu.nv12_surface` or `gpu.p010_surface`), which hardware encoders consume
//! directly, or two plane textures ([`luma_desc`], [`chroma_desc`], [`YuvConverter::convert`])
//! everywhere else.
//!
//! Hot path: both conversions record two render passes (luma at full size,
//! chroma at half size) and submit them. It does not allocate in RBS code. Render
//! passes are used instead of a compute pass because the plane formats are render targets,
//! while storage writes to them need optional features. NV12 and P010 share one shader
//! module per colour mode and scale kernel. Prepare compiles `vs_fullscreen` and that
//! pair, and another converter of the same pair on the same device reuses the module.
//! The code levels are pipeline-overridable constants. The scale kernel is chosen when
//! the converter is created ([`scale_kernel`]); a frame does not branch on another kernel.

use std::sync::{Arc, Mutex, OnceLock, Weak};

use crate::context::{CAP_NV12_SURFACE, CAP_P010, CAP_P010_SURFACE, CAP_SOFTWARE, GpuContext};
use crate::error::GpuError;
use crate::pool::{TextureDesc, TexturePool};
use rbs_core::media::{ColorSpace, PixelFormat, TextureId};

/// The encoder format a [`YuvConverter`] writes: 4:2:0 with interleaved chroma.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum YuvFormat {
    /// 8-bit: `R8Unorm` luma, `Rg8Unorm` chroma.
    Nv12,
    /// 10-bit in the high bits of 16-bit words: `R16Unorm` luma, `Rg16Unorm` chroma.
    /// Needs `gpu.p010`.
    P010,
}

impl YuvFormat {
    /// The `rbs-core` pixel format of the converted frame.
    pub fn pixel_format(self) -> PixelFormat {
        match self {
            Self::Nv12 => PixelFormat::Nv12,
            Self::P010 => PixelFormat::P010,
        }
    }

    pub(crate) fn luma_format(self) -> wgpu::TextureFormat {
        match self {
            Self::Nv12 => wgpu::TextureFormat::R8Unorm,
            Self::P010 => wgpu::TextureFormat::R16Unorm,
        }
    }

    pub(crate) fn chroma_format(self) -> wgpu::TextureFormat {
        match self {
            Self::Nv12 => wgpu::TextureFormat::Rg8Unorm,
            Self::P010 => wgpu::TextureFormat::Rg16Unorm,
        }
    }

    fn surface_format(self) -> wgpu::TextureFormat {
        match self {
            Self::Nv12 => wgpu::TextureFormat::NV12,
            Self::P010 => wgpu::TextureFormat::P010,
        }
    }

    /// Bytes per luma sample (and per chroma component).
    fn sample_bytes(self) -> u32 {
        match self {
            Self::Nv12 => 1,
            Self::P010 => 2,
        }
    }

    /// Shader constants: limited-range code levels and the code-to-unorm scale.
    fn constants(self) -> [(&'static str, f64); 5] {
        let (bits, scale) = match self {
            Self::Nv12 => (8, 1.0 / 255.0),
            // A 10-bit code shifted into the high bits of a 16-bit unorm word.
            Self::P010 => (10, 64.0 / 65535.0),
        };
        let k = f64::from(1u32 << (bits - 8));
        [
            ("y_black", 16.0 * k),
            ("y_range", 219.0 * k),
            ("c_mid", 128.0 * k),
            ("c_range", 224.0 * k),
            ("code_scale", scale),
        ]
    }

    /// Full-range code levels for the sRGB entry points, plus `code_max`.
    fn screen_constants(self) -> [(&'static str, f64); 6] {
        let (bits, scale) = match self {
            Self::Nv12 => (8, 1.0 / 255.0),
            Self::P010 => (10, 64.0 / 65535.0),
        };
        let max = f64::from((1u32 << bits) - 1);
        let mid = f64::from(1u32 << (bits - 1));
        [
            ("y_black", 0.0),
            ("y_range", max),
            ("c_mid", mid),
            ("c_range", max),
            ("code_scale", scale),
            ("code_max", max),
        ]
    }
}

/// Description of the luma plane: `width x height`.
pub fn luma_desc(format: YuvFormat, width: u32, height: u32) -> TextureDesc {
    TextureDesc {
        width,
        height,
        format: format.luma_format(),
        usage: plane_usage(),
    }
}

/// Description of the interleaved chroma plane (Cb, Cr): `width/2 x height/2`.
pub fn chroma_desc(format: YuvFormat, width: u32, height: u32) -> TextureDesc {
    TextureDesc {
        width: width / 2,
        height: height / 2,
        format: format.chroma_format(),
        usage: plane_usage(),
    }
}

/// Description of a single multi-planar texture with both planes, for encoders.
///
/// Needs capability `gpu.nv12_surface` (NV12) or `gpu.p010_surface` (P010).
pub fn surface_desc(format: YuvFormat, width: u32, height: u32) -> TextureDesc {
    TextureDesc {
        width,
        height,
        format: format.surface_format(),
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::COPY_DST,
    }
}

fn plane_usage() -> wgpu::TextureUsages {
    wgpu::TextureUsages::RENDER_ATTACHMENT
        | wgpu::TextureUsages::TEXTURE_BINDING
        | wgpu::TextureUsages::COPY_SRC
}

/// Converts canvases of one size to NV12 or P010.
pub struct YuvConverter {
    format: YuvFormat,
    width: u32,
    height: u32,
    /// Canvas size; equal to the output size except for scaled converters.
    src_width: u32,
    src_height: u32,
    /// Chosen at creation. `convert` does not read it.
    kernel: ScaleKernel,
    /// Keeps the shared module alive so another converter of this pair can reuse it.
    /// The pipelines already reference the wgpu module; this handle is the share.
    #[allow(dead_code)]
    shader: Arc<SharedShader>,
    luma: wgpu::RenderPipeline,
    chroma: wgpu::RenderPipeline,
    /// Equal-size NV12: one compute dispatch into a packed buffer. `None` for P010
    /// and for every scaled kernel.
    packed: Option<Packed>,
    /// Software adapters only: planes and a buffer for the staged surface path.
    staged: Option<Staged>,
}

/// Intermediate planes for adapters where rendering into plane views is not
/// reliable (software adapters: lavapipe writes plane 1 over plane 0). The planes are
/// rendered as usual and copied into the multi-planar texture through one GPU buffer; nothing
/// reaches the CPU.
struct Staged {
    luma: wgpu::Texture,
    luma_view: wgpu::TextureView,
    chroma: wgpu::Texture,
    chroma_view: wgpu::TextureView,
    buffer: wgpu::Buffer,
    /// Bytes per row in `buffer`, aligned for copies (luma and chroma rows are equally wide).
    pitch: u32,
}

impl Staged {
    fn new(ctx: &GpuContext, format: YuvFormat, width: u32, height: u32) -> Self {
        let plane = |d: TextureDesc| {
            let texture = ctx.device().create_texture(&wgpu::TextureDescriptor {
                label: Some("rbs-gpu yuv staged plane"),
                size: wgpu::Extent3d {
                    width: d.width,
                    height: d.height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: d.format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            (texture, view)
        };
        let (luma, luma_view) = plane(luma_desc(format, width, height));
        let (chroma, chroma_view) = plane(chroma_desc(format, width, height));
        // A luma row is `width` samples; a chroma row is `width / 2` texels of two samples.
        let row = width * format.sample_bytes();
        let pitch =
            row.div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let buffer = ctx.device().create_buffer(&wgpu::BufferDescriptor {
            label: Some("rbs-gpu yuv staged"),
            size: u64::from(pitch) * u64::from(height + height / 2),
            usage: wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            luma,
            luma_view,
            chroma,
            chroma_view,
            buffer,
            pitch,
        }
    }

    /// Copies both planes into `surface` (a multi-planar texture of the same size).
    fn copy_into(&self, encoder: &mut wgpu::CommandEncoder, surface: &wgpu::Texture) {
        let planes = [
            (&self.luma, wgpu::TextureAspect::Plane0, 0u64),
            (
                &self.chroma,
                wgpu::TextureAspect::Plane1,
                u64::from(self.pitch) * u64::from(self.luma.height()),
            ),
        ];
        for (texture, aspect, offset) in planes {
            let size = texture.size();
            let layout = wgpu::TexelCopyBufferLayout {
                offset,
                bytes_per_row: Some(self.pitch),
                rows_per_image: Some(size.height),
            };
            encoder.copy_texture_to_buffer(
                texture.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &self.buffer,
                    layout,
                },
                size,
            );
            encoder.copy_buffer_to_texture(
                wgpu::TexelCopyBufferInfo {
                    buffer: &self.buffer,
                    layout,
                },
                wgpu::TexelCopyTextureInfo {
                    texture: surface,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect,
                },
                size,
            );
        }
    }
}

/// Equal-size NV12 written by one compute dispatch. Each invocation writes whole words
/// of a 4x2 block, so the buffer needs no clear; it is then copied into the download's
/// staging buffer.
struct Packed {
    pipeline: wgpu::ComputePipeline,
    buffer: wgpu::Buffer,
    bind: wgpu::BindGroup,
    len: u64,
    groups_x: u32,
    groups_y: u32,
}

impl Packed {
    fn new(
        ctx: &GpuContext,
        module: &wgpu::ShaderModule,
        constants: &[(&str, f64)],
        width: u32,
        height: u32,
        screen: bool,
        open_shadows: bool,
    ) -> Self {
        let stride =
            width.div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let len = u64::from(stride) * u64::from(height + height / 2);
        let buffer = ctx.device().create_buffer(&wgpu::BufferDescriptor {
            label: Some("rbs-gpu yuv packed"),
            size: len,
            usage: wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_SRC
                | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let layout = ctx
            .device()
            .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("rbs-gpu yuv packed"),
                entries: &[wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: false },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                }],
            });
        let bind = ctx.device().create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("rbs-gpu yuv packed"),
            layout: &layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: buffer.as_entire_binding(),
            }],
        });
        let pipeline_layout =
            ctx.device()
                .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("rbs-gpu yuv packed"),
                    bind_group_layouts: &[Some(ctx.sampled_layout()), Some(&layout)],
                    immediate_size: 0,
                });
        let entry = if screen {
            "cs_nv12_srgb"
        } else if open_shadows {
            "cs_nv12_open"
        } else {
            "cs_nv12"
        };
        let mut constants = constants.to_vec();
        constants.push(("out_stride", f64::from(stride)));
        let pipeline = ctx
            .device()
            .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("rbs-gpu yuv packed"),
                layout: Some(&pipeline_layout),
                module,
                entry_point: Some(entry),
                compilation_options: wgpu::PipelineCompilationOptions {
                    constants: &constants,
                    ..Default::default()
                },
                cache: None,
            });
        Self {
            pipeline,
            buffer,
            bind,
            len,
            groups_x: width.div_ceil(4).div_ceil(8),
            groups_y: (height / 2).div_ceil(8),
        }
    }
}

impl YuvConverter {
    /// Creates a converter to `format` for `width x height` canvases. Both must be even and
    /// non-zero. P010 needs capability `gpu.p010`. Colour is BT.709 limited range.
    pub fn new(
        ctx: &GpuContext,
        format: YuvFormat,
        width: u32,
        height: u32,
    ) -> Result<Self, GpuError> {
        Self::with_color(ctx, format, width, height, ColorSpace::BT709_LIMITED)
    }

    /// [`Self::new`] for `color`: [`ColorSpace::BT709_LIMITED`] or [`ColorSpace::SRGB_VIDEO`].
    pub fn with_color(
        ctx: &GpuContext,
        format: YuvFormat,
        width: u32,
        height: u32,
        color: ColorSpace,
    ) -> Result<Self, GpuError> {
        Self::scaled_color(ctx, format, width, height, width, height, color)
    }

    /// [`Self::with_color`] with the open-shadows grade. It applies only to
    /// [`ColorSpace::BT709_LIMITED`]; the frames stay tagged with that colour.
    pub fn with_tone(
        ctx: &GpuContext,
        format: YuvFormat,
        width: u32,
        height: u32,
        color: ColorSpace,
        open_shadows: bool,
    ) -> Result<Self, GpuError> {
        Self::scaled_tone(
            ctx,
            format,
            width,
            height,
            width,
            height,
            color,
            open_shadows,
        )
    }

    /// Creates a converter from `src_width x src_height` canvases to `width x height`
    /// planes. Equal sizes are [`YuvConverter::new`] (pixel for pixel, `textureLoad`).
    /// Otherwise the kernel is chosen once from the fitted picture ([`scale_kernel`],
    /// ADR-0102, ADR-0257): an integer downscale of `N >= 2` on both axes is a box
    /// average in linear light, an upscale is Catmull-Rom, and any other scale is the
    /// Keys cubic widened by the downscale ratio. The canvas keeps its aspect ratio and is centred ([`fit_rect`],
    /// ADR-0066); the rest of the output is black. Every size must be even and non-zero.
    pub fn scaled(
        ctx: &GpuContext,
        format: YuvFormat,
        src_width: u32,
        src_height: u32,
        width: u32,
        height: u32,
    ) -> Result<Self, GpuError> {
        Self::scaled_color(
            ctx,
            format,
            src_width,
            src_height,
            width,
            height,
            ColorSpace::BT709_LIMITED,
        )
    }

    /// [`Self::scaled`] for `color`: [`ColorSpace::BT709_LIMITED`] or [`ColorSpace::SRGB_VIDEO`].
    pub fn scaled_color(
        ctx: &GpuContext,
        format: YuvFormat,
        src_width: u32,
        src_height: u32,
        width: u32,
        height: u32,
        color: ColorSpace,
    ) -> Result<Self, GpuError> {
        Self::scaled_tone(
            ctx, format, src_width, src_height, width, height, color, false,
        )
    }

    /// [`Self::scaled_color`] with the open-shadows grade. `open_shadows` applies only
    /// to [`ColorSpace::BT709_LIMITED`] and builds that grade's entry points; the default
    /// path is unchanged when it is false.
    #[allow(clippy::too_many_arguments)]
    pub fn scaled_tone(
        ctx: &GpuContext,
        format: YuvFormat,
        src_width: u32,
        src_height: u32,
        width: u32,
        height: u32,
        color: ColorSpace,
        open_shadows: bool,
    ) -> Result<Self, GpuError> {
        if format == YuvFormat::P010 && !ctx.has(&CAP_P010) {
            return Err(GpuError::Unsupported(
                "P010 needs 16-bit normalized render targets (gpu.p010)",
            ));
        }
        let max = ctx.max_texture_dimension();
        if width == 0
            || height == 0
            || !width.is_multiple_of(2)
            || !height.is_multiple_of(2)
            || width > max
            || height > max
        {
            return Err(GpuError::InvalidSize { width, height });
        }
        if src_width == 0
            || src_height == 0
            || !src_width.is_multiple_of(2)
            || !src_height.is_multiple_of(2)
            || src_width > max
            || src_height > max
        {
            return Err(GpuError::InvalidSize {
                width: src_width,
                height: src_height,
            });
        }
        let screen = color == ColorSpace::SRGB_VIDEO;
        if open_shadows && color != ColorSpace::BT709_LIMITED {
            return Err(GpuError::Unsupported(
                "open shadows applies only to Rec. 709 limited range",
            ));
        }
        if color != ColorSpace::BT709_LIMITED && !screen {
            return Err(GpuError::Unsupported(
                "encoder colour (BT.709 limited or sRGB full range)",
            ));
        }
        let kernel = scale_kernel(src_width, src_height, width, height);
        let device = ctx.device();
        let shader = shared_shader(ctx, kernel, screen, open_shadows);
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("rbs-gpu yuv"),
            bind_group_layouts: &[Some(&ctx.sampled_layout)],
            immediate_size: 0,
        });
        let mut constants: Vec<(&str, f64)> = if screen {
            format.screen_constants().to_vec()
        } else {
            format.constants().to_vec()
        };
        // Fit constants only on a scaled kernel. The 1:1 entry points do not sample
        // and do not read them. Box uses the exact `src / N` rectangle, which matches
        // [`fit_rect`] when the ratio is an integer (no `1/N` rounding).
        let fit = match kernel {
            ScaleKernel::OneToOne => None,
            ScaleKernel::Box(n) => Some(box_fit(src_width, src_height, width, height, n)),
            ScaleKernel::CatmullRom | ScaleKernel::Cubic => {
                Some(fit_rect(src_width, src_height, width, height))
            }
        };
        if let Some(fit) = fit {
            constants.extend([
                ("fit_x", fit[0]),
                ("fit_y", fit[1]),
                ("fit_w", fit[2]),
                ("fit_h", fit[3]),
            ]);
        }
        if let ScaleKernel::Box(n) = kernel {
            constants.push(("box_n", f64::from(n)));
        }
        let pipeline = |entry: &str, target: wgpu::TextureFormat| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("rbs-gpu yuv"),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &shader.module,
                    entry_point: Some("vs_fullscreen"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader.module,
                    entry_point: Some(entry),
                    compilation_options: wgpu::PipelineCompilationOptions {
                        constants: &constants,
                        ..Default::default()
                    },
                    targets: &[Some(wgpu::ColorTargetState {
                        format: target,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let surface_cap = match format {
            YuvFormat::Nv12 => &CAP_NV12_SURFACE,
            YuvFormat::P010 => &CAP_P010_SURFACE,
        };
        // Chosen once, at creation. One luma pipeline and one chroma pipeline.
        // The module has `vs_fullscreen` and that pair only. Open shadows and sRGB
        // are their own entry points, so the default path does not test them.
        let (luma_entry, chroma_entry) = entry_points(kernel, screen, open_shadows);
        let luma = pipeline(luma_entry, format.luma_format());
        let chroma = pipeline(chroma_entry, format.chroma_format());
        let packed = (format == YuvFormat::Nv12 && kernel == ScaleKernel::OneToOne).then(|| {
            Packed::new(
                ctx,
                &shader.module,
                &constants,
                width,
                height,
                screen,
                open_shadows,
            )
        });
        Ok(Self {
            format,
            width,
            height,
            src_width,
            src_height,
            kernel,
            shader,
            luma,
            chroma,
            packed,
            staged: (ctx.has(surface_cap) && ctx.has(&CAP_SOFTWARE))
                .then(|| Staged::new(ctx, format, width, height)),
        })
    }

    /// The format this converter writes.
    pub fn format(&self) -> YuvFormat {
        self.format
    }

    /// The scale kernel this converter was built with. One pair of pipelines.
    pub fn kernel(&self) -> ScaleKernel {
        self.kernel
    }

    /// Writes the planes of `canvas` into `luma` and `chroma` and returns the submission,
    /// so a caller can tell when the planes are complete (for example before a native
    /// encoder reads them).
    ///
    /// Hot path. The planes must match [`luma_desc`] and [`chroma_desc`] for this size.
    pub fn convert(
        &mut self,
        ctx: &GpuContext,
        pool: &TexturePool,
        canvas: TextureId,
        luma: TextureId,
        chroma: TextureId,
    ) -> Result<wgpu::SubmissionIndex, GpuError> {
        let luma_tex = plane(pool, luma, &luma_desc(self.format, self.width, self.height))?;
        let chroma_tex = plane(
            pool,
            chroma,
            &chroma_desc(self.format, self.width, self.height),
        )?;
        self.convert_views(ctx, pool, canvas, luma_tex, chroma_tex)
    }

    /// Writes both planes of `canvas` into the single multi-planar texture `surface` and
    /// returns the submission.
    ///
    /// Hot path. `surface` must match [`surface_desc`] for this format and size; without
    /// the surface capability such a texture cannot be created and [`Self::convert`] is used.
    pub fn convert_to_surface(
        &mut self,
        ctx: &GpuContext,
        pool: &TexturePool,
        canvas: TextureId,
        surface: TextureId,
    ) -> Result<wgpu::SubmissionIndex, GpuError> {
        let source = self.source(pool, canvas)?;
        let tex = pool.get(surface).ok_or(GpuError::StaleTexture(surface))?;
        let expected = surface_desc(self.format, self.width, self.height);
        let d = tex.desc();
        if d.format != expected.format
            || d.width != expected.width
            || d.height != expected.height
            || !d.usage.contains(wgpu::TextureUsages::RENDER_ATTACHMENT)
        {
            return Err(GpuError::TargetMismatch(surface));
        }
        let (Some(luma), Some(chroma)) = (tex.plane_view(0), tex.plane_view(1)) else {
            return Err(GpuError::TargetMismatch(surface));
        };
        let encoder = match &self.staged {
            None => self.record(ctx, source, luma, chroma),
            Some(staged) => {
                let mut encoder = self.record(ctx, source, &staged.luma_view, &staged.chroma_view);
                staged.copy_into(&mut encoder, tex.texture());
                encoder
            }
        };
        Ok(ctx.queue().submit(Some(encoder.finish())))
    }

    /// Writes the planes of `canvas` into two views the caller created for this format
    /// and size (luma and chroma render targets, for example aliased native surfaces).
    /// The views are not checked. Hot path.
    pub(crate) fn convert_views(
        &mut self,
        ctx: &GpuContext,
        pool: &TexturePool,
        canvas: TextureId,
        luma: &wgpu::TextureView,
        chroma: &wgpu::TextureView,
    ) -> Result<wgpu::SubmissionIndex, GpuError> {
        let source = self.source(pool, canvas)?;
        let encoder = self.record(ctx, source, luma, chroma);
        Ok(ctx.queue().submit(Some(encoder.finish())))
    }

    pub(crate) fn source<'p>(
        &self,
        pool: &'p TexturePool,
        canvas: TextureId,
    ) -> Result<&'p wgpu::BindGroup, GpuError> {
        let canvas_tex = pool.get(canvas).ok_or(GpuError::StaleTexture(canvas))?;
        let d = canvas_tex.desc();
        canvas_tex
            .sampled_bind_group()
            .filter(|_| {
                d.format == crate::CANVAS_FORMAT
                    && d.width == self.src_width
                    && d.height == self.src_height
            })
            .ok_or(GpuError::TargetMismatch(canvas))
    }

    /// Records the luma and chroma passes into the two views.
    pub(crate) fn record(
        &self,
        ctx: &GpuContext,
        source: &wgpu::BindGroup,
        luma: &wgpu::TextureView,
        chroma: &wgpu::TextureView,
    ) -> wgpu::CommandEncoder {
        let mut encoder = ctx
            .device()
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("rbs-gpu yuv"),
            });
        for (pipeline, view) in [(&self.luma, luma), (&self.chroma, chroma)] {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("rbs-gpu yuv"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, source, &[]);
            pass.draw(0..3, 0..1);
        }
        encoder
    }

    /// Equal-size NV12: one compute dispatch into `dst`, which must be at least the
    /// packed length. `None` when this converter still uses the two render passes.
    pub(crate) fn record_packed(
        &self,
        ctx: &GpuContext,
        source: &wgpu::BindGroup,
        dst: &wgpu::Buffer,
    ) -> Option<wgpu::CommandEncoder> {
        let packed = self.packed.as_ref()?;
        if dst.size() < packed.len {
            return None;
        }
        let mut encoder = ctx
            .device()
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("rbs-gpu yuv"),
            });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("rbs-gpu yuv"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&packed.pipeline);
            pass.set_bind_group(0, source, &[]);
            pass.set_bind_group(1, &packed.bind, &[]);
            pass.dispatch_workgroups(packed.groups_x, packed.groups_y, 1);
        }
        encoder.copy_buffer_to_buffer(&packed.buffer, 0, dst, 0, packed.len);
        Some(encoder)
    }
}

/// Scale kernel a converter builds (ADR-0102). One converter holds that kernel's two
/// pipelines only. Its shader module has `vs_fullscreen` and that pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScaleKernel {
    /// Source size equals output size. `textureLoad`, no scaler.
    OneToOne,
    /// Integer downscale by `N` (`N >= 2`) on both axes of the fitted picture.
    Box(u32),
    /// Fitted picture is larger than the canvas on both axes. Keys Catmull-Rom.
    CatmullRom,
    /// Any other scale: a non-integer downscale, or a letterbox whose picture is not
    /// scaled. Keys cubic widened by the downscale ratio (ADR-0257).
    Cubic,
}

/// The kernel [`YuvConverter::scaled`] builds for these sizes.
///
/// Equal sizes are [`ScaleKernel::OneToOne`]. Otherwise the choice follows the fitted
/// picture ([`fit_rect`]): both canvas sides are an integer `N >= 2` times that picture
/// for [`ScaleKernel::Box`], both fitted sides are larger than the canvas for
/// [`ScaleKernel::CatmullRom`], and anything else (a non-integer downscale, or a
/// letterbox whose picture is not scaled) is [`ScaleKernel::Cubic`].
pub fn scale_kernel(src_width: u32, src_height: u32, width: u32, height: u32) -> ScaleKernel {
    if src_width == width && src_height == height {
        return ScaleKernel::OneToOne;
    }
    if let Some(n) = integer_downscale_n(src_width, src_height, width, height) {
        return ScaleKernel::Box(n);
    }
    // `fit_rect` uses one scale, so the fitted picture is larger on both axes exactly
    // when the output is larger on both axes.
    if width > src_width && height > src_height {
        return ScaleKernel::CatmullRom;
    }
    ScaleKernel::Cubic
}

/// `N >= 2` when the fitted picture is exactly `src / N` on both axes.
fn integer_downscale_n(src_w: u32, src_h: u32, dst_w: u32, dst_h: u32) -> Option<u32> {
    if dst_w == 0 || dst_h == 0 {
        return None;
    }
    // Width limits the fit when `dst_w / src_w <= dst_h / src_h`.
    let width_limits = u64::from(dst_w) * u64::from(src_h) <= u64::from(dst_h) * u64::from(src_w);
    let n = if width_limits {
        if !src_w.is_multiple_of(dst_w) {
            return None;
        }
        src_w / dst_w
    } else if !src_h.is_multiple_of(dst_h) {
        return None;
    } else {
        src_h / dst_h
    };
    if n >= 2
        && src_w.is_multiple_of(n)
        && src_h.is_multiple_of(n)
        && src_w / n <= dst_w
        && src_h / n <= dst_h
    {
        Some(n)
    } else {
        None
    }
}

/// Fitted rectangle for an integer downscale, in output pixels: `src / N`, centred.
///
/// Matches [`fit_rect`] when the scale is exactly `1/N`, without rounding `1/N`.
fn box_fit(src_width: u32, src_height: u32, width: u32, height: u32, n: u32) -> [f64; 4] {
    let fw = f64::from(src_width / n);
    let fh = f64::from(src_height / n);
    [
        (f64::from(width) - fw) / 2.0,
        (f64::from(height) - fh) / 2.0,
        fw,
        fh,
    ]
}

/// One compiled `yuv.wgsl` pair. Held by every live converter that uses it, so a
/// second converter does not compile that pair again. The cache keeps only a weak
/// handle: after the last converter of the pair drops, the module drops with it and
/// does not keep the device.
struct SharedShader {
    /// [`GpuContext::uid`] of the context that compiled it. Not the `wgpu::Device`:
    /// devices of two contexts (two instances) can compare equal.
    context: u64,
    module: wgpu::ShaderModule,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct ShaderKey {
    screen: bool,
    open_shadows: bool,
    kind: ShaderKind,
}

/// The scale family. `Box(2)` and `Box(3)` are one family: `box_n` is a pipeline constant.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ShaderKind {
    OneToOne,
    Box,
    Catmull,
    Cubic,
}

fn shader_kind(kernel: ScaleKernel) -> ShaderKind {
    match kernel {
        ScaleKernel::OneToOne => ShaderKind::OneToOne,
        ScaleKernel::Box(_) => ShaderKind::Box,
        ScaleKernel::CatmullRom => ShaderKind::Catmull,
        ScaleKernel::Cubic => ShaderKind::Cubic,
    }
}

fn shader_key(kernel: ScaleKernel, screen: bool, open_shadows: bool) -> ShaderKey {
    ShaderKey {
        screen,
        // sRGB entry points ignore the open-shadows flag, matching [`entry_points`].
        open_shadows: open_shadows && !screen,
        kind: shader_kind(kernel),
    }
}

const YUV_WGSL: &str = include_str!("shaders/yuv.wgsl");

/// The WGSL between `// BEGIN {name}` and `// END {name}`.
fn wgsl_part(name: &str) -> &'static str {
    let begin = format!("// BEGIN {name}\n");
    let Some(start) = YUV_WGSL.find(&begin) else {
        debug_assert!(false, "yuv.wgsl has no part {name}");
        return "";
    };
    let rest = &YUV_WGSL[start + begin.len()..];
    let end = format!("// END {name}\n");
    match rest.find(&end) {
        Some(at) => &rest[..at],
        None => {
            debug_assert!(false, "yuv.wgsl part {name} has no end");
            ""
        }
    }
}

/// `vs_fullscreen` plus the two fragment entry points for this colour mode and kernel,
/// and the helpers those entry points call. Nothing else from `yuv.wgsl`.
fn shader_source(kernel: ScaleKernel, screen: bool, open_shadows: bool) -> String {
    let key = shader_key(kernel, screen, open_shadows);
    let parts: &[&str] = match (key.screen, key.open_shadows, key.kind) {
        (false, false, ShaderKind::OneToOne) => {
            &["header", "luma", "oetf", "prime", "cs_store", "cs_nv12"]
        }
        (false, false, ShaderKind::Cubic) => &[
            "header", "luma", "oetf", "fit", "keys", "cubic_fn", "cubic_fs",
        ],
        (false, false, ShaderKind::Box) => {
            &["header", "luma", "oetf", "fit", "box_n", "box_fn", "box_fs"]
        }
        (false, false, ShaderKind::Catmull) => &[
            "header",
            "luma",
            "oetf",
            "fit",
            "keys",
            "catmull_fn",
            "catmull_fs",
        ],
        (false, true, ShaderKind::OneToOne) => &[
            "header",
            "luma",
            "oetf",
            "open_fn",
            "open_prime",
            "cs_store",
            "cs_nv12_open",
        ],
        (false, true, ShaderKind::Cubic) => &[
            "header",
            "luma",
            "oetf",
            "fit",
            "keys",
            "cubic_fn",
            "open_fn",
            "open_cubic",
        ],
        (false, true, ShaderKind::Box) => &[
            "header", "luma", "oetf", "fit", "box_n", "box_fn", "open_fn", "open_box",
        ],
        (false, true, ShaderKind::Catmull) => &[
            "header",
            "luma",
            "oetf",
            "fit",
            "keys",
            "catmull_fn",
            "open_fn",
            "open_catmull",
        ],
        (true, _, ShaderKind::OneToOne) => &[
            "header",
            "luma",
            "srgb",
            "srgb_prime",
            "cs_store",
            "cs_nv12_srgb",
        ],
        (true, _, ShaderKind::Cubic) => &[
            "header",
            "luma",
            "fit",
            "keys",
            "cubic_fn",
            "srgb",
            "srgb_cubic",
        ],
        (true, _, ShaderKind::Box) => &[
            "header", "luma", "fit", "box_n", "box_fn", "srgb", "srgb_box",
        ],
        (true, _, ShaderKind::Catmull) => &[
            "header",
            "luma",
            "fit",
            "keys",
            "catmull_fn",
            "srgb",
            "srgb_catmull",
        ],
    };
    let mut src = String::new();
    for name in parts {
        src.push_str(wgsl_part(name));
    }
    src
}

type ShaderCache = Mutex<Vec<(ShaderKey, Weak<SharedShader>)>>;

fn shader_cache() -> &'static ShaderCache {
    static CACHE: OnceLock<ShaderCache> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(Vec::new()))
}

/// The module for this pair on `ctx`. The first converter compiles it; a later
/// converter of the same pair on that context takes the same module.
fn shared_shader(
    ctx: &GpuContext,
    kernel: ScaleKernel,
    screen: bool,
    open_shadows: bool,
) -> Arc<SharedShader> {
    let key = shader_key(kernel, screen, open_shadows);
    let mut cache = shader_cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    cache.retain(|(_, weak)| weak.strong_count() > 0);
    if let Some(found) = cache.iter().find_map(|(cached, weak)| {
        if *cached != key {
            return None;
        }
        let shared = weak.upgrade()?;
        (shared.context == ctx.uid()).then_some(shared)
    }) {
        return found;
    }
    let module = ctx
        .device()
        .create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("rbs-gpu yuv"),
            source: wgpu::ShaderSource::Wgsl(shader_source(kernel, screen, open_shadows).into()),
        });
    let shared = Arc::new(SharedShader {
        context: ctx.uid(),
        module,
    });
    cache.push((key, Arc::downgrade(&shared)));
    shared
}

/// Entry points for one colour mode and one kernel. The open-shadows and sRGB names
/// infix the same way as the 1:1 pair (`_open`, `_srgb`).
fn entry_points(
    kernel: ScaleKernel,
    screen: bool,
    open_shadows: bool,
) -> (&'static str, &'static str) {
    match (screen, open_shadows, kernel) {
        (true, _, ScaleKernel::OneToOne) => ("fs_luma_srgb", "fs_chroma_srgb"),
        (true, _, ScaleKernel::Box(_)) => ("fs_luma_srgb_box", "fs_chroma_srgb_box"),
        (true, _, ScaleKernel::CatmullRom) => ("fs_luma_srgb_catmull", "fs_chroma_srgb_catmull"),
        (true, _, ScaleKernel::Cubic) => ("fs_luma_srgb_cubic", "fs_chroma_srgb_cubic"),
        (false, true, ScaleKernel::OneToOne) => ("fs_luma_open", "fs_chroma_open"),
        (false, true, ScaleKernel::Box(_)) => ("fs_luma_open_box", "fs_chroma_open_box"),
        (false, true, ScaleKernel::CatmullRom) => {
            ("fs_luma_open_catmull", "fs_chroma_open_catmull")
        }
        (false, true, ScaleKernel::Cubic) => ("fs_luma_open_cubic", "fs_chroma_open_cubic"),
        (false, false, ScaleKernel::OneToOne) => ("fs_luma", "fs_chroma"),
        (false, false, ScaleKernel::Box(_)) => ("fs_luma_box", "fs_chroma_box"),
        (false, false, ScaleKernel::CatmullRom) => ("fs_luma_catmull", "fs_chroma_catmull"),
        (false, false, ScaleKernel::Cubic) => ("fs_luma_cubic", "fs_chroma_cubic"),
    }
}

/// The picture's rectangle `[x, y, w, h]` in output pixels when a `src` canvas is fitted
/// into a `dst` output with its aspect ratio kept and centred.
pub fn fit_rect(src_width: u32, src_height: u32, width: u32, height: u32) -> [f64; 4] {
    let (sw, sh) = (f64::from(src_width), f64::from(src_height));
    let (dw, dh) = (f64::from(width), f64::from(height));
    let scale = (dw / sw).min(dh / sh);
    let (w, h) = (sw * scale, sh * scale);
    [(dw - w) / 2.0, (dh - h) / 2.0, w, h]
}

fn plane<'p>(
    pool: &'p TexturePool,
    id: TextureId,
    expected: &TextureDesc,
) -> Result<&'p wgpu::TextureView, GpuError> {
    let tex = pool.get(id).ok_or(GpuError::StaleTexture(id))?;
    let d = tex.desc();
    if d.format != expected.format
        || d.width != expected.width
        || d.height != expected.height
        || !d.usage.contains(wgpu::TextureUsages::RENDER_ATTACHMENT)
    {
        return Err(GpuError::TargetMismatch(id));
    }
    Ok(tex.view())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Integer `N` when the fitted picture is a whole number of pixels on both
    /// sides and each canvas side is `N` times that picture.
    fn n_from_fit(src_w: u32, src_h: u32, dst_w: u32, dst_h: u32) -> Option<u32> {
        let fit = fit_rect(src_w, src_h, dst_w, dst_h);
        let fw = fit[2].round();
        let fh = fit[3].round();
        if (fit[2] - fw).abs() > 1e-6 || (fit[3] - fh).abs() > 1e-6 || fw < 1.0 || fh < 1.0 {
            return None;
        }
        let nw = f64::from(src_w) / fw;
        let nh = f64::from(src_h) / fh;
        let n = nw.round();
        if n >= 2.0 && (nw - n).abs() < 1e-6 && (nh - n).abs() < 1e-6 {
            Some(n as u32)
        } else {
            None
        }
    }

    #[test]
    fn scale_kernel_matches_the_fitted_picture() {
        let samples = [
            (1920, 1080, 1920, 1080, ScaleKernel::OneToOne),
            (3840, 2160, 1920, 1080, ScaleKernel::Box(2)),
            (1920, 1080, 640, 360, ScaleKernel::Box(3)),
            (1920, 1080, 3840, 2160, ScaleKernel::CatmullRom),
            (1920, 1080, 2560, 1440, ScaleKernel::CatmullRom),
            (1920, 1080, 1280, 720, ScaleKernel::Cubic),
            (2560, 1440, 1920, 1080, ScaleKernel::Cubic),
            (32, 16, 16, 16, ScaleKernel::Box(2)),
            (1920, 1080, 960, 720, ScaleKernel::Box(2)),
            (8, 8, 16, 8, ScaleKernel::Cubic),
        ];
        for (sw, sh, dw, dh, want) in samples {
            assert_eq!(scale_kernel(sw, sh, dw, dh), want, "{sw}x{sh} -> {dw}x{dh}");
        }
        for sw in (2..=32).step_by(2) {
            for sh in (2..=32).step_by(2) {
                for dw in (2..=32).step_by(2) {
                    for dh in (2..=32).step_by(2) {
                        let kernel = scale_kernel(sw, sh, dw, dh);
                        let fit = fit_rect(sw, sh, dw, dh);
                        let larger = fit[2] > f64::from(sw) && fit[3] > f64::from(sh);
                        match kernel {
                            ScaleKernel::OneToOne => assert_eq!((sw, sh), (dw, dh)),
                            ScaleKernel::Box(n) => {
                                assert_eq!(
                                    n_from_fit(sw, sh, dw, dh),
                                    Some(n),
                                    "{sw}x{sh} -> {dw}x{dh}"
                                );
                                let exact = box_fit(sw, sh, dw, dh, n);
                                for (got, want) in fit.iter().zip(exact) {
                                    assert!(
                                        (got - want).abs() < 1e-6,
                                        "fit {fit:?} vs box {exact:?} for {sw}x{sh} -> {dw}x{dh}"
                                    );
                                }
                                assert!(!larger);
                            }
                            ScaleKernel::CatmullRom => {
                                assert!(larger, "{sw}x{sh} -> {dw}x{dh}");
                            }
                            ScaleKernel::Cubic => {
                                assert!(
                                    n_from_fit(sw, sh, dw, dh).is_none(),
                                    "{sw}x{sh} -> {dw}x{dh} fit {fit:?} looked like {:?}",
                                    n_from_fit(sw, sh, dw, dh)
                                );
                                assert!(!larger, "{sw}x{sh} -> {dw}x{dh} fit {fit:?}");
                                assert!(sw != dw || sh != dh);
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn each_kernel_has_its_own_entry_points() {
        let kernels = [
            ScaleKernel::OneToOne,
            ScaleKernel::Box(2),
            ScaleKernel::CatmullRom,
            ScaleKernel::Cubic,
        ];
        assert_eq!(
            kernels.map(|k| entry_points(k, false, false)),
            [
                ("fs_luma", "fs_chroma"),
                ("fs_luma_box", "fs_chroma_box"),
                ("fs_luma_catmull", "fs_chroma_catmull"),
                ("fs_luma_cubic", "fs_chroma_cubic"),
            ]
        );
        for (screen, open) in [(false, false), (false, true), (true, false)] {
            let mut seen = Vec::new();
            for kernel in kernels {
                let pair = entry_points(kernel, screen, open);
                assert!(!pair.0.contains("lanczos") && !pair.1.contains("lanczos"));
                assert!(
                    !seen.contains(&pair),
                    "{pair:?} repeated for one colour mode"
                );
                seen.push(pair);
            }
        }
        // The 1:1 names are the textureLoad entries.
        assert_eq!(
            entry_points(ScaleKernel::OneToOne, false, false).0,
            "fs_luma"
        );
        assert_eq!(
            entry_points(ScaleKernel::OneToOne, false, true).0,
            "fs_luma_open"
        );
        assert_eq!(
            entry_points(ScaleKernel::OneToOne, true, false).0,
            "fs_luma_srgb"
        );
    }

    #[test]
    fn each_pair_shader_source_contains_only_that_pair() {
        let kernels = [
            ScaleKernel::OneToOne,
            ScaleKernel::Box(2),
            ScaleKernel::Box(4),
            ScaleKernel::CatmullRom,
            ScaleKernel::Cubic,
        ];
        let modes = [(false, false), (false, true), (true, false), (true, true)];
        let mut all_entries = Vec::new();
        for kernel in kernels {
            for (screen, open) in modes {
                let pair = entry_points(kernel, screen, open);
                all_entries.push(pair.0);
                all_entries.push(pair.1);
            }
        }
        all_entries.sort_unstable();
        all_entries.dedup();
        for kernel in kernels {
            for (screen, open) in modes {
                let (luma, chroma) = entry_points(kernel, screen, open);
                let src = shader_source(kernel, screen, open);
                assert!(
                    src.len() < YUV_WGSL.len(),
                    "{luma}/{chroma} compiled the whole of yuv.wgsl"
                );
                assert_eq!(src.matches("@vertex").count(), 1, "{luma}/{chroma}");
                assert!(src.contains("fn vs_fullscreen("), "{luma}/{chroma}");
                assert_eq!(src.matches("@fragment").count(), 2, "{luma}/{chroma}");
                assert!(
                    src.contains(&format!("fn {luma}(")),
                    "{luma} missing from its module"
                );
                assert!(
                    src.contains(&format!("fn {chroma}(")),
                    "{chroma} missing from its module"
                );
                for other in &all_entries {
                    if *other != luma && *other != chroma {
                        assert!(
                            !src.contains(&format!("fn {other}(")),
                            "{other} leaked into {luma}/{chroma}"
                        );
                    }
                }
            }
        }
        assert_eq!(
            shader_source(ScaleKernel::Box(2), false, false),
            shader_source(ScaleKernel::Box(4), false, false)
        );
        assert_eq!(
            shader_source(ScaleKernel::OneToOne, true, false),
            shader_source(ScaleKernel::OneToOne, true, true)
        );
    }
}
