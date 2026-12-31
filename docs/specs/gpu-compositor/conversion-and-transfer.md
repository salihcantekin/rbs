# GPU compositor: Conversion, upload and download

Part of the [GPU compositor spec](../gpu-compositor.md): encoder conversion, YUV source decode, uploads, downloads and the motion probe.

## Contract

### Encoder conversion (NV12, P010)

```rust
pub enum YuvFormat { Nv12, P010 }

/// Kernel a converter builds (ADR-0102, ADR-0257). One converter holds that kernel's two pipelines only.
pub enum ScaleKernel {
    OneToOne,    // sizes equal: fs_luma / fs_chroma
    Box(u32),    // integer N >= 2: fs_luma_box / fs_chroma_box; the value is N
    CatmullRom,  // upscale: fs_luma_catmull / fs_chroma_catmull
    Area,        // any other scale: fs_luma_area / fs_chroma_area (mean of the covered canvas area)
}
/// The kernel [`YuvConverter::scaled`] builds. Equal sizes are [`ScaleKernel::OneToOne`].
pub fn scale_kernel(src_width: u32, src_height: u32, width: u32, height: u32) -> ScaleKernel;

impl YuvConverter {
    /// P010 needs `gpu.p010`; otherwise `GpuError::Unsupported`.
    pub fn new(ctx: &GpuContext, format: YuvFormat, width: u32, height: u32) -> Result<YuvConverter, GpuError>;
    /// `src` canvases to `width x height` planes (ADR-0066 decision 4, kernels in ADR-0102 and ADR-0257).
    /// Equal sizes are `new` (pixel for pixel, `textureLoad`). Otherwise the kernel is chosen
    /// once, from the fitted picture: integer downscale (`N >= 2`) is a box average in linear
    /// light, upscale is Catmull-Rom, and any other scale is the mean of the covered canvas area.
    /// A recording or stream fills the output (its aspect matches the canvas, so no bars).
    /// The virtual camera still fits with aspect kept (`fit_rect`, centred) and black outside
    /// that rectangle (Y 16, C 128). Chroma is the mean of the four luma-pixel centres of its
    /// 2x2 block after that kernel.
    pub fn scaled(ctx: &GpuContext, format: YuvFormat, src_width: u32, src_height: u32, width: u32, height: u32)
        -> Result<YuvConverter, GpuError>;
    /// The kernel this converter built (`scale_kernel` of its sizes).
    pub fn kernel(&self) -> ScaleKernel;
    /// Both return the submission of their GPU work, so callers can tell when it completed.
    pub fn convert(&mut self, ctx: &GpuContext, pool: &TexturePool, canvas: TextureId, luma: TextureId, chroma: TextureId)
        -> Result<wgpu::SubmissionIndex, GpuError>;
    /// Needs `gpu.nv12_surface` (NV12) or `gpu.p010_surface` (P010).
    pub fn convert_to_surface(&mut self, ctx: &GpuContext, pool: &TexturePool, canvas: TextureId, surface: TextureId)
        -> Result<wgpu::SubmissionIndex, GpuError>;
}
pub fn luma_desc(format: YuvFormat, width: u32, height: u32) -> TextureDesc;    // R8Unorm / R16Unorm, w x h
pub fn chroma_desc(format: YuvFormat, width: u32, height: u32) -> TextureDesc;  // Rg8Unorm / Rg16Unorm, w/2 x h/2
pub fn surface_desc(format: YuvFormat, width: u32, height: u32) -> TextureDesc; // NV12 / P010, both planes
// PooledTexture::plane_view(plane) gives the plane views of a multi-planar pool texture;
// readback::read_plane(ctx, pool, id, plane) reads one plane (fallback and tests).
```

- Input: a linear `Rgba16Float` canvas, composited over black (alpha is ignored). Output: Y plane (w x h) and interleaved CbCr plane (w/2 x h/2), both render targets: `R8Unorm` and `Rg8Unorm` for NV12, `R16Unorm` and `Rg16Unorm` for P010. Width and height must be even.
- Colour, chosen when the converter is created (two pipelines, no per-frame test of the other). The scale kernel is chosen the same way (ADR-0102): the pipeline's entry point is the one pair for that colour mode and that kernel, so a frame never branches on a kernel or a colour mode it is not using. Prepare compiles `vs_fullscreen` and that pair into one module, and converters on the same device that use the same pair share it.
  - **1:1** (`ScaleKernel::OneToOne`, source size equals output size): `fs_luma` / `fs_chroma`, `textureLoad`, unchanged. `YuvConverter::new` builds only this.
  - **Integer downscale** (`ScaleKernel::Box`, the canvas is an integer `N >= 2` times the fitted picture on both axes): `fs_luma_box` / `fs_chroma_box`. Each output pixel is the equal-weight mean of its `N×N` canvas texels in linear light, then the colour mode's curve and matrix. `N` is a pipeline constant.
  - **Upscale** (`ScaleKernel::CatmullRom`, the fitted picture is larger than the canvas on both axes): `fs_luma_catmull` / `fs_chroma_catmull`. Keys Catmull-Rom (`a = -0.5`) in linear light, samples clamped to the canvas edge, then the colour mode's curve and matrix. No Lanczos entry point.
  - **Other scale** (`ScaleKernel::Area`, ADR-0257: a non-integer downscale, or a letterbox whose picture is not scaled): `fs_luma_area` / `fs_chroma_area`. The mean of the covered canvas area in linear light: canvas texel `k` spans `[k, k + 1)` per axis, the output pixel's footprint `[a, b)` (`b - a` is the ratio), each texel weighted by its overlap over the footprint; then the colour mode's curve and matrix. Two neighbouring texels per axis are read by one fetch through the linear clamp sampler, placed between them in the ratio of their weights (`ceil(n / 2)` fetches per axis for `n` texels; 4 per luma pixel at 3/2; exact to the GPU's sub-texel precision). Chroma, unlike the other kernels, is the same mean over its whole 2×2 block in linear light, then the curve (4 fetches at 3/2); a block crossing the fitted picture's edge uses the mean of its four luma values with black outside. At an integer ratio it equals the box; `r = 1` returns each texel unchanged. One pass, no intermediate picture (ADR-0102 decision 3).
  - **Video** (the default, `ColorSpace::BT709_LIMITED`): linear light is encoded with the sRGB curve (SDR video is display-referred, so camera, file and screen codes pass through unchanged and match the preview; [ADR-0174](../../adr/0174-sdr-video-is-display-referred.md); before it the BT.709 OETF was used), then converted with BT.709 coefficients to limited range; the frame stays tagged BT.709: Y 16-235 and CbCr 16-240 for NV12; Y 64-940 and CbCr 64-960 for P010. `YuvConverter::new` and `scaled` build only this colour mode's pipeline.
  - **Open shadows** (Video only, off unless `with_tone` / `scaled_tone` is asked for it): before the Video curve, linear light below middle grey (0.18) is raised as `0.18 * (L / 0.18) ^ 0.7`. Black, middle grey and every lighter value are unchanged. The codes and the frame tag stay Rec. 709 limited range, on NV12 and on P010. Separate entry points (`fs_luma_open` / `fs_chroma_open`, and `fs_luma_open_box` / `fs_chroma_open_box`, `fs_luma_open_catmull` / `fs_chroma_open_catmull`, `fs_luma_open_area` / `fs_chroma_open_area`), built only for the grade and the kernel in use, so the default path does not test it. Asking for it with any other colour space is `GpuError::Unsupported`.
  - **Screen** (`ColorSpace::SRGB_VIDEO`: sRGB transfer, BT.709 primaries and matrix, full range): the same matrix with the sRGB OETF and full-range codes (Y and CbCr 0-255 for NV12; 0-1023 for P010). Separate entry points (`fs_luma_srgb` / `fs_chroma_srgb`, and `fs_luma_srgb_box` / `fs_chroma_srgb_box`, `fs_luma_srgb_catmull` / `fs_chroma_srgb_catmull`, `fs_luma_srgb_area` / `fs_chroma_srgb_area`), created only by `with_color` / `scaled_color` for that colour space and kernel. Chroma codes are clamped to the legal range. Any other colour space is `GpuError::Unsupported`.
  - P010 stores each 10-bit code in the high bits of a 16-bit word (code << 6, low six bits zero); the shader rounds to whole codes before scaling so the low bits stay zero. The 10-bit Video output is SDR BT.709 (for example HEVC Main10); HDR transfer functions are out of scope. Chroma is the average of each 2x2 block (centre siting).
- The preview publisher's bilinear fit to the panel is not this converter and is unchanged (ADR-0102). It is not the encoded output.
- Two render passes per frame (luma at full size, chroma at half size), one full-screen triangle each, for every scaled kernel and for P010. Both pixel formats share the module of one colour mode and one scale kernel: prepare compiles `vs_fullscreen` and that pair, and another converter of the same pair on the same device reuses it. The code levels are pipeline-overridable constants and each mode and each kernel is a separate entry point, so a frame never branches on a mode that is not in use. Render passes are used for those kernels because the plane formats are render targets, while storage writes to them need optional features. An equal-size NV12 download (audit F-12) does not use those passes: one compute dispatch loads each 4×2 canvas block once and writes whole 32-bit words of packed NV12 codes (four luma codes per row, the block's two chroma pairs) into a buffer, which is then copied into the staging buffer. Every word is written by one invocation, so there are no atomics and no per-frame clear. A width that is not a multiple of four ends in a half block, whose extra column goes into the row padding. The surface path stays on the two render passes.
- The frame's colour fields (primaries, transfer, matrix, range) travel with the converted frame so encoders can write VUI information.
- Hand-off target: hardware encoders (NVENC, AMF, QSV, VideoToolbox, VA-API, Vulkan Video) consume one multi-planar NV12 or P010 surface. Where the device has `gpu.nv12_surface` or `gpu.p010_surface` (D3D12 and Vulkan), `convert_to_surface` writes a single pool texture of `surface_desc`.
  - Hardware adapters render straight into its two plane views.
  - Software adapters (`gpu.software`) render into converter-owned plane textures, then copy them into the multi-planar texture through one GPU buffer. Rendering into plane views is not reliable there: lavapipe writes plane 1 over plane 0. wgpu has no texture-to-texture copy into planes. The staged path costs about 7% more than the plain planes on lavapipe at 1080p (24.3 ms against 22.7 ms, `frame_1080p/nv12_surface` against `nv12_planes`). It never reaches the CPU.
  - Without the surface capability (Metal), the planes are rendered into an IOSurface that VideoToolbox reads; see [Native export](export-and-import.md#native-export).
  - Encoders receive the platform surface as a native frame from an exporter ([ADR-0025](../../adr/0025-encoder-surface-export.md)). D3D12 (NT handle) and Vulkan (exportable memory, DMA-BUF) exporters are follow-ups with the same frame shape.
- Lease: an exported frame holds a pool lease. The encoder releases it after it has finished reading (fence or semaphore signal, or an explicit release), and the pool never reuses a texture while a lease on it is open.
- CPU fallback for software encoders: on request per output, the converted planes are copied into a mapped staging buffer (NV12 or I420 with per-plane strides). It is opt-in, counted in `frames_cpu_copied`, and never on the default path. Encoders advertise what they accept with the `input.memory` and `input.pixel_format` capabilities of `rbs-codec`.

### YUV source decode

Cameras, hardware decoders and native capture surfaces can deliver 4:2:0 frames. Since perf audit R-11 step b (2026-11-18) such frames stay 4:2:0 through the graph: imported surfaces and uploads are 4:2:0 pool slots (pool invariant 11) tagged with the source's `Nv12` / `P010` pixel format and colour space, and the compositor samples them as they are ([Compositor](../gpu-compositor.md#compositor), "4:2:0 layers"). Consumers that need RGB (video filters, the separate-file normalisation pass, the sync picture probe) decode on demand with `YuvToRgb`, once per picture, into an RGB texture: `Rgba8UnormSrgb` for 8-bit NV12, the canvas format (`Rgba16Float`) for 10-bit P010. This lives in `rbs_gpu::yuv_decode`.

```rust
pub enum YuvSource { Planes { luma: TextureId, chroma: TextureId }, Surface(TextureId) }
impl YuvDecoder {
    pub fn new(ctx: &GpuContext) -> YuvDecoder;
    /// Decodes into `target` (a pool texture of `decoded_desc(w, h, source format)` at the luma size).
    pub fn decode(&mut self, ctx: &GpuContext, pool: &TexturePool, source: YuvSource, color: ColorSpace, target: TextureId)
        -> Result<wgpu::SubmissionIndex, GpuError>;
    /// Drops the cached bind group of a two-slot plane pair that includes `id`. Call when planes are released.
    pub fn forget(&mut self, id: TextureId);
}
pub struct YuvToRgb;                                   // holds nothing until the first 4:2:0 frame
impl YuvToRgb {
    pub fn new() -> YuvToRgb;
    pub fn needs_decode(pool: &TexturePool, frame: &VideoFrame) -> bool; // a texture frame of a 4:2:0 slot
    /// The RGB frame of the picture: decoded on the first call per (slot, time, sequence), kept until the next.
    pub fn rgb(&mut self, ctx: &GpuContext, pool: &mut TexturePool, frame: &VideoFrame) -> Result<&VideoFrame, GpuError>;
    pub fn release(&mut self);                         // drops the kept frame (cool / release)
}
pub fn check_color(color: ColorSpace, bits: u32) -> Result<(), GpuError>; // decodable? no GPU work
pub const DECODED_8BIT_FORMAT: wgpu::TextureFormat;            // Rgba8UnormSrgb
pub fn decoded_desc(width: u32, height: u32, pixel_format: PixelFormat) -> TextureDesc; // Nv12: DECODED_8BIT_FORMAT, else TextureDesc::canvas
pub fn decoded_pixel_format(pixel_format: PixelFormat) -> PixelFormat; // Nv12: Rgba8Srgb, else Rgba16Float
pub fn decoded_color(source: ColorSpace) -> ColorSpace;         // linear, source primaries
```

- Input: two sampleable planes, `R8Unorm` + `Rg8Unorm` (NV12) or `R16Unorm` + `Rg16Unorm` (P010, 10-bit codes in the high bits), with the chroma plane half the luma size. Alternatively, one sampleable 4:2:0 slot (`YuvSource::Surface`: a multi-planar `NV12` / `P010` texture or a plane pair) read through its plane views. Width and height must be even. Other formats are `GpuError::TargetMismatch`.
- Colour: the source's `ColorSpace` decides the matrix (BT.601, BT.709, BT.2020 NCL) and the range (limited: Y 16-235 and C 16-240, scaled by 4 for 10-bit; full: 0 to 2^bits - 1, chroma centred at 2^(bits-1)). It also decides the transfer that is undone: the sRGB EOTF for sRGB and for BT.709-tagged SDR video (BT.709 also stands for BT.601 and SDR BT.2020; SDR video is display-referred, so its codes are shown as they are and the round trip with the encoder conversion is exact, [ADR-0174](../../adr/0174-sdr-video-is-display-referred.md)), or none for linear. PQ and HLG (HDR) and an `Rgb` matrix are `GpuError::Unsupported`. The output is linear light with the source's primaries, alpha 1; draw it with `Transfer::Linear`. Gamut conversion between primaries is out of scope, as it is for RGB sources.
- Output format (perf audit R-11 step a, 2026-11-18): an 8-bit source decodes into `Rgba8UnormSrgb`. The GPU encodes the linear result to sRGB on store and decodes it to linear on every sample, so the frame is tagged `Rgba8Srgb` with the linear colour space of `decoded_color`, and the compositor, filters and image download treat it like the canvas format. This halves the bytes written by the decode and read by every consumer (1080p: 8.3 MB instead of 16.6 MB per frame). The 8-bit sRGB step is finer than the source's 8-bit codes in the darks and at most about one code step elsewhere, below what the 8-bit encode keeps. Values outside 0-1 (limited-range codes below black or above white) are clamped, as the 8-bit encode does. A 10-bit source keeps the canvas format. A target of the other format is `GpuError::TargetMismatch`.
- Chroma is sampled bilinearly at each pixel centre (centre siting, as the encoder conversion writes it). MPEG-2 left siting is a follow-up, if cameras need it.
- One render pass with one full-screen triangle, submitted per frame. The scale, range and matrix fold into a 3x4 affine matrix computed on the CPU. The transfer is a uniform branch, the same for every pixel of the draw. The planes are bound with the context's 4:2:0 layout (group 0), shared with the compositor; the parameters with a uniform (group 1) cached per colour space and bit depth (at most 8, least recently used replaced). A 4:2:0 slot brings its own plane bind group, so decoding one creates nothing per frame whatever its id (upload slots get a new generation per frame). Two-slot plane pairs (`YuvSource::Planes`) get a bind group cached by their ids (which carry a generation, at most `MAX_DECODE_SOURCES` = 64, least recently used replaced); it keeps its plane textures alive, so callers call `forget` when they release such planes; entries whose planes left the pool are also dropped on the next cache miss.
- `YuvToRgb` (hot path): one comparison for a picture already decoded; a new picture drops the kept frame, acquires a `decoded_desc` target, decodes, and keeps the frame (`decoded_pixel_format`, `decoded_color`, the source's time, sequence and source time). Each consumer owns one, so two RGB consumers of one source decode it twice; the compositor never decodes. Steady-state decoding allocates no more than wgpu's own recording and submission (`alloc_decode` test: 56 allocations per frame on lavapipe against 66 for one NV12 conversion; it must not grow and must stay within 4 of the conversion).
- Hot path (`Colour conversion` in [hot-paths.md](../../architecture/hot-paths.md)). Benchmarks: `frame_1080p/nv12_decode` (decode alone), `frame_1080p/nv12_cameras_4` (four 1080p cameras decoded, drawn as 2x2 tiles and converted for the encoder: the path before R-11 step b, and the path a filtered camera still takes) and `frame_1080p/nv12_cameras_4_direct` (the same four cameras sampled directly by the compositor; lavapipe 2026-11-18: 80.4 ms against 32.0 ms for `nv12_cameras_4`). The `alloc_per_frame` test checks that 4:2:0 layers cost a constant per frame (one buffer write) and nothing per layer.

### System-memory upload

Sources that deliver CPU buffers (Media Foundation cameras, the synthetic test adapter) are uploaded by `rbs_gpu::upload::SourceUpload` in the capture source node ([io-nodes.md](../io-nodes.md), ADR-0038).

```rust
pub const UPLOAD_FORMATS: [PixelFormat; 4] = [Nv12, P010, Bgra8, Rgba8];
pub fn supports(pf: PixelFormat) -> bool;
impl SourceUpload {
    pub fn new() -> SourceUpload;                       // holds nothing
    /// `System` frame -> `Texture` frame of the same timestamp, sequence and source time;
    /// other frames are returned unchanged. Hot path.
    pub fn upload(&mut self, ctx: &GpuContext, pool: &mut TexturePool, frame: VideoFrame)
        -> Result<VideoFrame, GpuError>;
    pub fn prepare_for(&mut self, ctx: &GpuContext, pool: &mut TexturePool, format: &VideoFormat)
        -> Result<(), GpuError>;                        // optional: creates what `upload` would on first use
    pub fn release(&mut self, pool: &mut TexturePool);  // drops the staging buffers; the pool gets nothing back
    pub fn uploaded(&self) -> u64;
}
```

- `Bgra8` / `Rgba8`: written (any row stride) into a pool texture acquired per frame (`Bgra8Unorm` / `Rgba8Unorm`, sampled, `COPY_DST | COPY_SRC`) and released at once, so the frame's lease keeps it, as for the canvas. The frame keeps its own format and colour space; the compositor applies the sRGB transfer when the colour space says so.
- `Nv12` / `P010` (perf audit R-11 step b): both planes are written into a 4:2:0 pool slot (`TextureDesc::planar` plus `COPY_SRC`, a plane pair) acquired per frame and released at once, like the single-plane formats. The frame keeps the source's pixel format and colour space; the compositor samples it as it is, and RGB consumers decode it (`YuvToRgb`). Colour spaces the decode cannot handle are refused before anything is written (`check_color`). `prepare_for` leaves a ring of three such slots on the free list.
- **Staging buffers.** A picture of up to 8 MiB (1080p in every format), and the first one of any size, goes through `Queue::write_texture`, for which wgpu makes a staging buffer and drops it; so a still keeps none. From the second picture on, a source with larger pictures writes all planes into a mapped buffer of its own (rows padded to 256 bytes, planes at multiples of 512), submits the copies to the textures and maps the buffer again. It keeps the buffers until the size changes or `release`: one per frame still on its way to the GPU, at most three. When none is free the picture goes through `write_texture`; the upload never waits. A new buffer of that size every frame would need a memory block of its own every frame ([memory settings of the device](../gpu-compositor.md#device)); for small pictures the extra submission costs more than it saves. Metal, which has no such blocks, always uses `write_texture`.
- Not real-time on first use: a new size or format creates its pool slots, and the next large pictures may create staging buffers. Later frames of that size allocate nothing in RBS code.
- Other system formats (YUY2, I420, ...) are `GpuError::Unsupported`.

### Reserved upload textures and the upload budget (ADR-0129)

A source whose picture changes now and then, but is always read in the tick that publishes it (the text source), keeps two textures of its box size acquired instead of taking one per frame:

```rust
impl ReservedUpload {
    /// Two `InUse` textures of `width` x `height` (`Rgba8` or `Bgra8`). Not real time,
    /// except after a size change (ADR-0062 decision 5).
    pub fn reserve(ctx: &GpuContext, pool: &mut TexturePool, width: u32, height: u32,
        format: PixelFormat) -> Result<ReservedUpload, GpuError>;
    pub fn size(&self) -> (u32, u32);
    /// Writes into the texture whose `lease_count` is 0; `Ok(None)` when both are read.
    /// Hot path: no allocation in RBS code.
    pub fn upload_into(&mut self, ctx: &GpuContext, pool: &mut TexturePool,
        system: &SystemFrame, time: Timestamp) -> Result<Option<VideoFrame>, GpuError>;
    /// Releases and forgets both, so their memory goes once no reader holds them.
    pub fn give_back(self, pool: &mut TexturePool);
}
```

The textures stay `InUse` from `reserve` to `give_back`, so `trim_idle` cannot drop them and no other source takes them. A failed second acquire releases and forgets the first.

`RenderLocal::upload_budget` (`rbs_gpu::budget::UploadBudget`) limits what such sources upload per render partition per tick: `try_take(tick, bytes, waiting_since)` allows the first upload of a tick whatever its size and further ones up to `UPLOAD_BUDGET_BYTES` (16 MiB). The state is stamped with the tick index and rolled over by the first caller of a new tick; `end_tick` does not touch it, so a partition with no such source does no work for it. Fairness: a refused caller reports the tick it first waited on; at the roll-over the earliest such tick becomes the gate, and while a gate is set only callers that first waited on that tick may upload (the first upload of the tick included). A gate whose callers left the schedule lasts one tick. Tests: `crates/rbs-gpu/src/budget.rs` (first upload always allowed, budget, twenty 1080p pictures within 12 ticks, a late node is not starved, a stale gate clears).

### Slide show change (ADR-0171)

A slide show source changes its picture with a fade, a slide or a swipe. Both pictures sit in the node's `ReservedUpload` textures at the output size, `Rgba8Unorm` holding sRGB codes with straight alpha. The change is drawn into one of two reserved render targets of the same size and format:

```rust
impl ReservedTargets {
    /// Two `InUse` render targets (render attachment, sampled, copy source). Not real time.
    pub fn reserve(ctx: &GpuContext, pool: &mut TexturePool, width: u32, height: u32)
        -> Result<ReservedTargets, GpuError>;
    pub fn size(&self) -> (u32, u32);
    /// The target whose `lease_count` is 0, or `None`.
    pub fn free_target(&self, pool: &TexturePool) -> Option<TextureId>;
    pub fn give_back(self, pool: &mut TexturePool);
}
impl SlidePass {
    /// Pipeline and a 16-byte uniform buffer. Not real time.
    pub fn new(ctx: &GpuContext) -> SlidePass;
    /// Draws `from` to `to` at progress `t` into a free target; `Ok(None)` when both
    /// targets are read. Hot path: one uniform write, one pass, one submit.
    pub fn draw(&self, ctx: &GpuContext, pool: &TexturePool, targets: &ReservedTargets,
        from: TextureId, to: TextureId, kind: SlideKind, t: f32, time: Timestamp)
        -> Result<Option<VideoFrame>, GpuError>;
}
```

`shaders/slide.wgsl` loads pixel for pixel, with no sampler. It decodes sRGB and premultiplies, then mixes (`Fade`) or offsets. `Slide` moves the incoming picture in from the right and pushes the outgoing one out; `Swipe` moves the incoming picture in over the outgoing one. It composites premultiplied and writes straight-alpha sRGB codes. A picture of another size or format is `TargetMismatch`. Tests: `crates/rbs-gpu/tests/all/slide.rs` cover:
- fade mixes in linear light (half is sRGB 188);
- slide and swipe at a quarter cover the right quarter;
- a held target is never drawn into, and a draw with both held is skipped;
- size mismatches are refused.

### System-memory download

`rbs_gpu::download::YuvDownload` is the CPU fallback of the encoder conversion, for encoders that take only system memory (NVENC and AMF on Windows today; ADR-0038). It is used by the video export node ([io-nodes.md](../io-nodes.md)).

```rust
pub const DOWNLOAD_RING: usize = 4;      // staging buffers in flight; entries per download
pub const DOWNLOAD_BUFFERS: usize = 6;   // recycled frame buffers
impl YuvDownload {
    pub fn new(ctx: &GpuContext, format: YuvFormat, width: u32, height: u32) -> Result<YuvDownload, GpuError>;
    /// Scaled (`YuvConverter::scaled`, kernel per ADR-0102) with `buffers` (>= 2) frame buffers: enough for
    /// every frame consumers may hold at once plus one, so recycling never allocates
    /// (the virtual camera holds up to five: ADR-0066 decision 3).
    pub fn scaled(ctx: &GpuContext, format: YuvFormat, src_width: u32, src_height: u32, width: u32, height: u32,
        buffers: usize) -> Result<YuvDownload, GpuError>;
    pub fn format(&self) -> &VideoFormat;  // size, NV12/P010, the colour passed to `new` or `with_color`
    pub fn kernel(&self) -> ScaleKernel;   // the converter's kernel (ADR-0102)
    pub fn stride(&self) -> usize;         // bytes per row of both planes, a multiple of 256
    /// Converts and starts the readback; `Ok(false)` (counted `busy`) when every staging
    /// buffer is in flight. Hot path, never waits.
    pub fn submit(&mut self, ctx: &GpuContext, pool: &TexturePool, canvas: &VideoFrame) -> Result<bool, GpuError>;
    /// The newest completed readback as a `System` frame; older completed ones are dropped
    /// (`stale`). Hot path, never waits.
    pub fn take_ready(&mut self, ctx: &GpuContext) -> Result<Option<VideoFrame>, GpuError>;
    pub fn take_oldest(&mut self, ctx: &GpuContext) -> Result<Option<VideoFrame>, GpuError>; // ADR-0045
    /// Render on change (R-03): queues the picture of the entry before it again with this
    /// stamp; no GPU work, no copy. `false` (counted `busy`) when every slot is in flight.
    pub fn submit_repeat(&mut self, timestamp: Timestamp, sequence: u64) -> bool;
    pub fn stats(&self) -> DownloadStats;  // converted, delivered, busy, stale, no_buffer, failed, repeated, joined
    pub fn in_flight(&self) -> usize;      // readbacks and repeat entries not yet taken
    /// `scaled_tone` through a share (perf audit R-01): joins the readback of a live download
    /// of the same shape made with `share`, else makes one that later downloads join.
    pub fn scaled_tone_shared(ctx: &GpuContext, share: &DownloadShare, format: YuvFormat, src_width: u32,
        src_height: u32, width: u32, height: u32, buffers: usize, color: ColorSpace,
        open_shadows: bool) -> Result<YuvDownload, GpuError>;
}
#[derive(Default)]
pub struct DownloadShare;                   // `new()`, `users()`
```

- `submit` records the conversion (the `YuvConverter` passes) into two plane textures the download owns, copies both planes into one staging buffer (luma rows, then chroma rows, both with `stride`), submits once and calls `map_async`; the callback only stores an atomic state.
- `take_ready` walks the ring from the oldest slot while slots are complete, after `GpuContext::poll` (the render runtime polls at the end of each tick). The newest mapped slot is copied (one `memcpy` of the whole buffer) into a frame buffer that no consumer holds (`Bytes::is_unique`, then `try_into_mut`; the buffers are created in the shared representation, so this keeps their allocation), unmapped, and returned as a `System` frame with the canvas frame's timestamp and sequence and plane layouts at offsets `0` and `stride * height`. With every buffer held by consumers the frame is dropped (`no_buffer`). `take_oldest` does the same for the oldest completed slot and leaves newer completed slots for later calls (no `stale` drops), for the end of a stream (ADR-0045); both share one implementation chosen at compile time.
- **Repeat entries (render on change, R-03; ADR-0143 R5).** `submit_repeat` takes the next ring slot without GPU work and marks it complete at once, so it keeps its place behind readbacks still in flight. A taken repeat is the frame delivered before it again (the download keeps a shared copy of the frame it delivered last; it shares the buffer the consumer holds, so it pins no extra buffer until a newer frame replaces it), stamped with the repeat's timestamp and sequence, counted in `delivered` and `repeated`, and not in `frames_cpu_copied`. Every frame read back gets a new `PictureId` where its bytes are made; a repeat and every download that shares the frame keep it, so an encoder can encode a repeat from the input it already holds (ADR-0146). A repeat is never merged into another entry: each is one frame of a constant frame rate output. When `take_ready` finds a readback and a repeat behind it complete in the same poll, it returns the readback, and the repeat comes out on the next take (only older readbacks count as `stale`). A failed readback forgets the frame delivered last, so a repeat behind it never shows an older picture: a repeat with no frame before it (the readback before it failed or found no buffer) delivers nothing and counts as `failed`.
- **Shared readback (perf audit R-01; ADR-0143 R4).** A download has two parts: its own entries (a ring of `DOWNLOAD_RING` readbacks and repeats in the order queued, with their stamps, the frame delivered last and the counters) and a readback (the converter, the two plane textures, the staging buffers and the frame buffers). Without a share the readback is its own and is used without a lock. Downloads made with one `DownloadShare` and the same shape (format, canvas size, output size, colour, grade) use one readback behind a `Mutex`; a download of another shape makes its own, and the share then lends that one. A joining download adds two staging buffers and `DOWNLOAD_BUFFERS / 2` frame buffers to it (not real-time). The lock follows ADR-0217 (decisions 3 to 5): joins (`prepare`) and drops (`release`) run on the control thread, which makes the new buffers before it locks and holds the lock only to move them in or hand slots back; the render thread only `try_lock`s it and never waits. A `submit` that finds it held queues a repeat entry (the picture before again, with this call's stamp) and a take returns nothing and leaves its entries for the next take (where `take_ready` keeps the newest and counts the older `stale`, so one frame is lost); both count `contended`. `submit_at` of a canvas picture (its timestamp and sequence) that a staging buffer of the readback already holds (in flight or read, not lost) joins that buffer instead of converting again (counted in `joined` and `converted`); any other picture takes a free staging buffer in ring order. The first download that takes a completed buffer copies it into a frame buffer and unmaps it (one `frames_cpu_copied`); later ones share that frame (`Bytes` clone), each stamped with its own timestamp and sequence. A buffer is free again when every download that queued it has taken it, dropped it as stale or been dropped. A copy that finds no free buffer is lost for every download that queued it (each counts `no_buffer`). Bench `two_outputs_1080p` (llvmpipe, 2026-11-18): two downloads of one picture with readbacks of their own 31.4 ms and 2 CPU copies per picture, shared 15.4 ms and 1; one download alone unchanged (15.0 against 15.2 ms on `main`).
- Every frame copied from a staging buffer increments `GpuMetrics::frames_cpu_copied` (P4).
- A map failure frees the slot and returns `GpuError::Readback` once.

### Image download (RGBA8)

`rbs_gpu::RgbaDownload` (ADR-0117 decision 5) reads one picture of a still source back for an image file: once per picture change, never on a steady tick.

```rust
impl RgbaDownload {
    pub fn new(ctx: &GpuContext, width: u32, height: u32) -> Result<Self, GpuError>;
    pub fn submit_at(&mut self, ctx: &GpuContext, pool: &TexturePool, picture: &VideoFrame,
        timestamp: Timestamp, sequence: u64) -> Result<bool, GpuError>;
    pub fn take(&mut self, ctx: &GpuContext) -> Result<Option<VideoFrame>, GpuError>;
    pub fn in_flight(&self) -> bool;
    pub fn stats(&self) -> RgbaStats; // converted, copied, delivered, busy, grown, failed
}
```

- `new` builds one pass (`shaders/rgba.wgsl`, `fs_rgba`) and one mappable staging buffer for a `width x height` picture (rows padded to `COPY_BYTES_PER_ROW_ALIGNMENT`). Not real time.
- `submit_at` takes a pool texture frame:
  - `Rgba16Float` (a filter's or the normalisation pass's output: linear, premultiplied) goes through the pass. It un-premultiplies (a pixel with zero alpha keeps no colour), encodes sRGB and writes `Rgba8Unorm` codes, pixel for pixel (`textureLoad`), into the top-left corner of a target as large as the largest such picture so far.
  - `Rgba8` frames in an `Rgba8Unorm` or `Rgba8UnormSrgb` texture with `COPY_SRC` (a still source's upload: sRGB, straight alpha) are copied as they are, with no pass.
  - Any other format is `GpuError::TargetMismatch`.
  - One readback at a time: while the previous one is in flight or not yet taken, the call returns `Ok(false)` and counts `busy`; the caller keeps the change for a later tick.
  - A picture larger than the staging buffer or the target replaces it on that call (`grown`; the ADR-0062 decision 5 exception, once per growth); a smaller one reuses it.
  - The copy is submitted and the buffer mapped without waiting.
- `take`, after `GpuContext::poll`: the completed picture as a `System` frame of its size, `Rgba8`, `ColorSpace::SRGB`, straight alpha, rows packed tightly, with the stamps given to `submit_at`. The rows are copied into one buffer the download keeps and reuses once the caller has dropped the previous frame (the first picture and a larger one may allocate; a frame still held is not overwritten). Every delivered frame increments `GpuMetrics::frames_cpu_copied` (P4; ADR-0038's readback exception, widened by ADR-0117 to once per picture change for image tracks). A map failure returns `GpuError::Readback` once and puts the kept buffer back.
- Tests: `crates/rbs-gpu/tests/all/rgba_download.rs` (premultiplied to straight sRGB within one code, transparent stays zero, straight `Rgba8` copied byte for byte, growth once and reuse, other formats refused, one readback at a time).

### Motion probe (ADR-0126)

`rbs_gpu::MotionProbe` measures how much a picture changed since the previous one, for a sync offset measurement. It exists only while a measurement runs.

```rust
pub const MOTION_GRID_W: u32 = 64; pub const MOTION_GRID_H: u32 = 36; pub const MOTION_RING: usize = 4;
impl MotionProbe {
    pub fn new(ctx: &GpuContext) -> Result<Self, GpuError>;          // pipeline, grid buffer, 4 staging slots
    pub fn submit(&mut self, ctx: &GpuContext, pool: &TexturePool, picture: &VideoFrame,
        time_ns: u64) -> Result<bool, GpuError>;                    // false: ring full, picture dropped
    pub fn take(&mut self, ctx: &GpuContext, emit: impl FnMut(u64, f32)); // completed, in order
    pub fn in_flight(&self) -> usize;
    pub fn stats(&self) -> MotionStats;                              // submitted, delivered, busy, failed
}
```

- **Pass** (`shaders/motion.wgsl`, one compute dispatch of 8 x 9 workgroups of 8 x 4). The picture is bound with its pool bind group (`GpuContext::sampled_layout`, visible to fragment and compute stages). Each of the 64 x 36 cells averages 4 x 4 bilinear samples, takes the luma `0.2126 R + 0.7152 G + 0.0722 B` of the clamped values as sampled, adds `|luma - previous luma|` in 16.16 fixed point to one atomic sum, and keeps its luma for the next call. The previous grid starts at 0.
- **Readback.** `submit` clears the sum, dispatches, copies the 4-byte sum into the next of `MOTION_RING` mappable slots, submits and maps it without waiting; the slot keeps `time_ns`. All slots in flight: `Ok(false)`, counted in `busy`, nothing dispatched (the next picture is compared with the last one dispatched). `take` reads completed slots oldest first and stops at the first one still mapping; it emits `sum / 65536 / 2304` (mean absolute luma change, `0..=1`) except for the first picture after `new`, which has nothing to compare with. A slot that failed to map is counted in `failed` and skipped. Each value emitted counts in `GpuMetrics::frames_cpu_copied` (4 bytes; the bounded P4 exception of ADR-0126).
- **Errors.** A frame that is not a pool texture: `Unsupported`; a stale id: `StaleTexture`; a texture with no sampled bind group: `TargetMismatch`.
- **Hot path** while a measurement runs, once per new picture on the render thread: RBS code does not allocate after `new`; wgpu allocates internally for the command buffer and the map callback, as for `YuvDownload`. `cargo bench -p rbs-gpu --bench motion`: `submit_1080p` (the render thread's share) at most 100 µs; measured 40 µs, and `round_trip_1080p` 340 µs, on llvmpipe in the cloud development container, 2026-11-16 (software: GPU time there is CPU time).

Tests: `crates/rbs-gpu/tests/all/motion.rs` (mean luma change between solid pictures: 0 for the same picture, 0.5 for linear 0.25 to 0.75; the first picture gives no value; a full ring refuses the next picture and values come in submission order with their times).
