# Spec: GPU context, texture pool and compositor

- Status: Draft
- Owner crate(s): `rbs-gpu`
- Related ADRs: [0005](../adr/0005-gpu-compositing-with-wgpu.md), [0013](../adr/0013-zero-cost-when-unused.md), [0022](../adr/0022-native-ui-toolkit.md), [0025](../adr/0025-encoder-surface-export.md), [0028](../adr/0028-cross-process-preview-surfaces.md), [0102](../adr/0102-output-size-distinct-from-canvas.md), [0193](../adr/0193-simple-group-show-and-scroll-resources.md)
- Related specs: [media-graph.md](media-graph.md), [performance-budgets.md](performance-budgets.md)

## Purpose

`rbs-gpu` owns every GPU resource of the engine. It gives the render loop a device, a pool of reusable textures addressed by small ids, a compositor that draws a flat list of layers into a canvas texture, and the conversion of a canvas into encoder formats. Higher layers (`rbs-scene`, `rbs-graph`) decide *what* to draw; this crate decides *how*, without allocating per frame in its own code.

## Scope

In scope:

- Device creation and adapter selection by capability (headless, no window).
- Texture pool with allocation-free reuse, stale-id detection and leases for consumers on other threads.
- Compositor: one per canvas; draws layers with a 2D affine transform, source crop, opacity and premultiplied alpha blending, in linear light on `Rgba16Float`.
- Conversion of a canvas to NV12 or P010 (two planes, or one multi-planar texture; BT.709) on the GPU.
- Native export of converted frames to encoders (IOSurface for VideoToolbox), preview export to a UI in another process, and native import of producer surfaces, all below.
- Explicit, counted CPU readback (fallback and tests only).

Out of scope (later specs or PRs):

- Export on D3D12 (NT handle) and Vulkan (exportable memory, DMA-BUF); same frame shape as the macOS exporter (ADR-0025). Cross-process preview on Linux and Windows (ADR-0028).
- Scene layout, grouping and animation evaluation: `rbs-scene` supplies the layer list below. The source-only scene restriction in ADR-0188 is pending implementation after independent review of the combined contracts.
- Filters, image masks, blend modes other than "normal" and HDR output (PQ, HLG, BT.2020). Analytic shapes and borders of layers are in scope (ADR-0053). Scene transitions draw with what is here: another compositor's canvas as one layer with a fade (ADR-0128); no transition shader is in scope yet.

## Contract

### Device

```rust
pub struct GpuRequest {
    pub power: PowerPreference,        // LowPower | HighPerformance
    pub allow_software: bool,          // permit CPU adapters (WARP, lavapipe, llvmpipe)
}

impl GpuContext {
    pub fn new(request: &GpuRequest) -> Result<GpuContext, GpuError>;
    pub fn capabilities(&self) -> &CapabilitySet;   // rbs-core capability model (P3)
    pub fn metrics(&self) -> &Arc<GpuMetrics>;
    pub fn poll(&self);                              // non-blocking, once per render tick
    pub fn wait_idle(&self) -> Result<(), GpuError>; // blocking, never on real-time threads
    pub fn sibling(&self) -> Result<GpuContext, GpuError>;            // new device, same adapter
    pub fn wait_until(&self, timeout: Duration) -> Result<bool, GpuError>; // bounded wait
    pub fn adapter_key(&self) -> String;             // calibration validity key
}
```

- `sibling` opens a new device and queue on the same `wgpu::Adapter` (same instance, same features, limits and capabilities), for throwaway work that must not share the live device's queue: ADR-0087's export measurement in *Test this computer* ([output-estimate.md](output-estimate.md#calibration-run)). On D3D12 the driver may give the same native device. Dropping a context may wait for its queue without a bound, so a caller whose sibling timed out or was lost drops it on a thread of its own.
- `wait_until` waits for the latest submission for at most `timeout` (`PollType::Wait` with a timeout): `Ok(true)` when the queue is idle, `Ok(false)` on timeout. Never on real-time threads.
- **Exit (Linux).** A context that is still alive when the process exits (kept in a `static`, or alive when `main` returns or `std::process::exit` runs) must not have work in flight while the C runtime's exit handlers run: Mesa's lavapipe compiles shader variants with LLVM on its queue thread during a submission, and LLVM's static destructors are among those handlers (a segfault or double free at exit, about 1 run in 100 with four test processes at once). Every context registers its device in a process-wide list while it lives; one `atexit` handler, installed when the first device exists (so it runs before the driver's), waits up to 5 s for each listed device's queue. Dropping a context removes it, so the list never extends a device's life. Work submitted from another thread after the handler ran is not covered; an engine stops its threads before exiting.
- `adapter_key` is `vendor:device:backend:driver:driver_info` from `wgpu::AdapterInfo` (numeric ids in hex), never the adapter name (P3). Two contexts on one adapter have the same key.

- Adapter choice uses capabilities only. Vendor or device names are reported for diagnostics and never branched on (P3).
- Among adapters of the same kind, the backend whose native interop RBS implements comes first: on Windows D3D12 before Vulkan (every shared surface there is a D3D12 object).
- Reported capability keys: `gpu.software` (bool), `gpu.max_texture_dimension` (int), `gpu.timestamp_query` (bool), `gpu.import.dmabuf` (bool: the importer accepts Linux DMA-BUFs), `gpu.import.sync_file` (bool: the importer accepts `SurfaceSync::SyncFile` with DMA-BUFs, see [Native import](gpu-compositor/export-and-import.md#native-import-interop)), `gpu.nv12_surface` (bool: the device creates multi-planar NV12 textures), `gpu.p010` (bool: `R16Unorm` and `Rg16Unorm` are render targets, needed for P010 planes; the 16-bit normalized feature alone guarantees only storage use, so the device also enables wgpu's adapter-specific format features and checks the adapter's format usages), `gpu.p010_surface` (bool: the device creates multi-planar P010 textures). Each optional feature is enabled on the device only when the adapter has it.
- A Vulkan device whose adapter supports `VK_KHR_external_semaphore_fd` with `SYNC_FD` semaphore import (Vulkan 1.1 instance and device), and on which DMA-BUF import is enabled, is opened through wgpu's HAL (`open_with_callback`, then `create_device_from_hal`) with the same features, limits and memory hints, so the importer can add that extension, which wgpu does not enable. This path skips wgpu-core's request-time checks, including the `WGPU_STRICT_WEBGPU_COMPLIANCE` filtering, which RBS does not use. `gpu.import.sync_file` is reported only for such devices. Every other device uses `request_device`, so CI (lavapipe) never takes the HAL path.
- Only the primary backends are used (Vulkan, Metal, D3D12); the adapter must support storage buffers in the vertex stage. `WGPU_BACKEND` can narrow them further.
- On Windows the instance is created with D3D12 alone first; only when no D3D12 adapter fits the request is a second instance created with Vulkan alone. A launch on a machine with a working D3D12 driver so never loads the Vulkan loader or its implicit layers (perf audit D-02). Other platforms create one instance with the primary backends.
- `GpuError::NoAdapter` is returned when no adapter satisfies the request. Callers and tests treat it as "hardware absent", not as a crash.
- **Memory settings of the device.** wgpu takes GPU memory in blocks. The device asks for blocks of 32 to 64 MiB (`MemoryHints::Manual`; blocks for buffers the CPU writes or reads are half of that) instead of wgpu's 128 to 256 MiB, of which a usual scene left more than half unused. On D3D12 it also asks for 65,536 bindings (`max_non_sampler_bindings`, never more than the adapter offers) instead of the adapter's 1,000,000: D3D12 reserves 32 bytes for each when the device is made. A buffer or texture in a live bind group takes one binding, so this is far more than the 256 pool slots, their plane pairs and all filters use; running out is an out-of-memory error from wgpu. Metal ignores both.
  - A resource larger than the current block gets a block of its own, freed with it, and an emptied block is freed too unless it is the last. Large memory that is made and dropped every frame is therefore slow with small blocks: keep it, as [System-memory upload](gpu-compositor/conversion-and-transfer.md#system-memory-upload) does with its staging buffers.

### Texture pool

```rust
// Ids are the core media type: rbs_core::media::TextureId { slot, generation }.
pub struct TextureDesc { pub width: u32, pub height: u32, pub format: TextureFormat, pub usage: TextureUsage }

impl TexturePool {
    pub fn new() -> TexturePool;                          // DEFAULT_POOL_SLOTS (256) slots
    pub fn with_capacity(slots: u32) -> TexturePool;
    pub fn acquire(&mut self, ctx: &GpuContext, desc: &TextureDesc) -> Result<TextureId, GpuError>;
    pub fn release(&mut self, id: TextureId) -> Result<(), GpuError>;
    pub fn lease(&self, id: TextureId) -> Result<Lease, GpuError>;
    pub fn frame(&self, id: TextureId, format: VideoFormat, t: Timestamp) -> Result<VideoFrame, GpuError>;
    pub fn get(&self, id: TextureId) -> Option<&PooledTexture>;
    pub fn trim(&mut self);                                // drop every free texture
    pub fn trim_idle(&mut self, idle_ticks: u64); // one tick of the pool's clock; drop free textures of descriptions unused for idle_ticks (ADR-0062)
    pub fn touch(&mut self, desc: &TextureDesc); // mark a description used this tick
    pub fn forget(&mut self, desc: &TextureDesc, count: usize); // drop free spares a node no longer needs
    pub fn forget_texture(&mut self, id: TextureId); // drop this texture once unread
    pub fn descriptions(&self) -> usize; // descriptions with at least one texture (tests, diagnostics)
}

impl PooledTexture {
    pub fn sampled_bind_group(&self) -> Option<&wgpu::BindGroup>; // public since ADR-0062
    pub fn plane_view(&self, plane: u32) -> Option<&wgpu::TextureView>;
    pub fn plane_texture(&self, plane: u32) -> Option<&wgpu::Texture>; // plane 1 of a plane pair is its CbCr texture
    pub fn is_planar(&self) -> bool;                     // a 4:2:0 slot (multi-planar texture or plane pair)
}
impl GpuContext { pub fn sampled_layout(&self) -> &wgpu::BindGroupLayout; }         // the layout those bind groups match

impl TextureDesc { pub fn planar(width: u32, height: u32, format: TextureFormat) -> TextureDesc; } // NV12 / P010, sampled, COPY_DST
pub fn is_plane_pair(desc: &TextureDesc) -> bool;      // 4:2:0 format without RENDER_ATTACHMENT
impl TexturePool {
    pub fn insert_external_planes(&mut self, ctx: &GpuContext, luma: wgpu::Texture, chroma: wgpu::Texture, desc: TextureDesc)
        -> Result<TextureId, GpuError>;                  // an imported bi-planar surface as one slot
}
```

A slot is **Free**, **InUse** (handed out by `acquire`, owner holds it) or **Retired** (the owner released it while leases were open). Invariants (each has a test):

1. `acquire` reuses a free texture with an equal `TextureDesc` before creating a new one. Reuse costs O(distinct descriptions + retired slots), both small, and performs no heap allocation; `release` and `lease` never allocate either (free-list and retired-list capacity is reserved up front).
2. When a slot becomes Free its generation increments, so every copy of the old id becomes stale: `get` returns `None`, `lease` and a second `release` return `GpuError::StaleTexture`.
3. Leases implement `rbs_core::media::LeaseOwner` with one atomic counter per slot (token = slot index). A slot whose owner called `release` stays Retired, and its id stays valid, until the last lease is dropped; only then is it reused. Leases may be cloned and dropped on any thread. Because a slot is never reused while a lease exists, the token needs no generation. `frame` builds a `VideoFrame::texture` carrying such a lease; `VideoFrame::share` adds a reference.
4. The pool holds at most its capacity of textures; past that `acquire` and `insert_external` evict free textures of descriptions not asked for in the current tick (invariant 9) and return `GpuError::PoolFull` only when none is left. A new pool owns no GPU memory, only one counter per slot. `trim` drops every free texture (P13); textures in use or retired are kept. A description whose format needs a device feature the device lacks (NV12 or P010 surfaces on Metal, 16-bit normalized formats) makes `acquire` return `GpuError::Unsupported` instead of reaching wgpu's validation, which would panic; callers check the capability (`gpu.nv12_surface`, `gpu.p010_surface`, `gpu.p010`) first.
5. The pool is owned and mutated by one render thread (`acquire`/`release` take `&mut self`). Other threads see pooled textures only through frames and leases. The engine drops a pool only after every consumer holding its leases has shut down, so the last reference to the lease counters is never dropped on a real-time thread (media-types spec, Lifetime).
6. Every sampleable texture carries a bind group for the shared sampled-texture layout, created with the texture, so passes never create bind groups per frame. Both are public, so other engine crates' passes (video filters, ADR-0062) bind pool textures the same way.
7. A consumer that reads a leased texture with its own GPU work (an encoder on another queue or device) drops the lease only after that work has completed. Work on the engine's queue is ordered, so the compositor and converter need no extra fence.
8. `trim_idle(idle_ticks)` advances the pool's clock by one (it counts its own calls, one per tick run, so a tick index that jumps after a stall never makes everything look idle), frees retired textures whose leases are gone, then drops the free textures of every description that `acquire` or `touch` has not asked for in the last `idle_ticks` calls; textures in use or retired, and descriptions asked for since, are kept. `acquire` and `touch` stamp descriptions with the clock, so acquires between ticks (in `warm`, on the executor thread) count. `GpuRuntime::end_tick` calls it every tick with `POOL_IDLE_TICKS` (120), so memory of sizes nobody draws any more (a removed filter, a resized source) is given back within about two seconds at 60 fps (P13). Cost per tick: one pass over the retired list and one comparison per description; it drops textures only on the tick a description turns idle. Every `idle_ticks` calls it also ends a low-water window (perf audit R-18): each description keeps the fewest free textures an `acquire` left in the window (0 when one had to be created; not measured when no `acquire` asked, so `touch` alone never makes textures spare), and when it stays above 0 for `SPARE_WINDOWS` (3) windows in a row, the fewest of those counts of free textures are dropped, least recently released first, as `forget` drops (ADR-0217 decision 2): they were spare all that time (a warmed texture nobody needed, decode targets left from a stall). A window without an `acquire` neither counts nor breaks the run; a window that needed every texture restarts it, so a need that comes back within six seconds keeps its texture. Cost: one compare per `acquire`, one countdown per call, and one pass over the descriptions per window.
9. `touch(desc)` marks a description used now without acquiring (a node that skipped a tick keeps its textures). `forget(desc, count)` drops up to `count` free textures of `desc` (a node's spares of a size it left). `forget_texture(id)` gives back one texture its owner released and readers may still hold: dropped at once if free, else when its last lease goes, instead of returning to the free list; a stale id does nothing. A node that leaves a size or the schedule (`cool`) uses both; other users of the description keep theirs, except that `forget` may take a texture another user released if the node's own spares were already gone (that user creates one once). When every slot holds a texture, creating one (`acquire` or `insert_external`) first drops the free textures of the description asked for least recently, never the one being created and never one asked for in the current tick; `PoolFull` is returned only when nothing else is left to evict. A description that holds no texture any more is removed, so the list of descriptions is bounded by what the pool holds. `touch`, `forget` and eviction do not allocate.
11. **4:2:0 slots (perf audit R-11 step b, 2026-11-18).** A description with a 4:2:0 format (`NV12`, `P010`) and without `RENDER_ATTACHMENT` (`is_plane_pair`, made by `TextureDesc::planar`) is backed by a **plane pair** in one slot: a Y' texture (`R8Unorm` / `R16Unorm`) and an interleaved CbCr texture (`Rg8Unorm` / `Rg16Unorm`) at half the width and height, both with the description's usage. Width and height must be even (`GpuError::InvalidSize`); only the plane formats' device features are needed (none for NV12, the 16-bit normalized feature for P010), so plane pairs exist on every device, Metal included. `texture()` and `view()` are the Y' plane, `plane_view(1)` and `plane_texture(1)` the CbCr plane. A 4:2:0 description with `RENDER_ATTACHMENT` (encoder surfaces) stays one multi-planar texture. Every sampleable 4:2:0 slot, either kind, has no RGB sampled bind group (`sampled_bind_group()` is `None`); it carries a bind group of its two plane views and the linear clamp sampler for the context's 4:2:0 layout (Y' at binding 0, sampler 1, CbCr 2), created with the slot like invariant 6's, so the compositor and the decoder bind it without creating anything per frame. `insert_external_planes` adds an imported bi-planar surface as such a slot (dropped instead of reused, like `insert_external`).
10. **Real-time exception (P6, ADR-0062 decision 5).** Creating a texture (a pool miss, a size change) and dropping one (`forget`, `forget_texture`, eviction, `trim_idle`) go through wgpu's device tracking and its locks, on the render thread. They happen only on those events, never on a steady tick, and are measured by the filter benchmark (a creating tick and a dropping tick at 1920x1080). `trim` drops every free texture at once and is not for real-time threads.

### Compositor

```rust
pub struct CanvasDesc { pub width: u32, pub height: u32 }   // format is always Rgba16Float, linear

pub struct Layer {
    pub texture: TextureId,
    pub transform: Affine2,      // maps the unit square (0,0)-(1,1) to canvas pixels
    pub crop: UvRect,            // source sub-rectangle in normalised texture coordinates
    pub opacity: f32,            // 0.0..=1.0, clamped
    pub source_transfer: Transfer, // Linear | Srgb: how the source texture encodes colour
    pub opaque: bool,            // ignore source alpha (XRGB layouts with an undefined 4th byte)
    pub style: LayerStyle,       // shape and border (ADR-0053); the default draws the picture as it is
    pub ycbcr: ColorSpace,       // colour space of a 4:2:0 texture (R-11 step b); ignored for RGB; Layer::new: BT709_LIMITED
    pub scroll: Option<ScrollGpu>, // the box is a window onto a scrolling strip (ADR-0150); Layer::new: None
}

pub enum LayerShape { Box, Rounded { radius: f32 }, Circle, Ellipse }
pub struct LayerStyle {
    pub shape: LayerShape,
    pub border_width: f32,       // box units, inside the shape's edge; 0 for none
    pub border_color: [f32; 4],  // linear, premultiplied (LayerStyle::new converts sRGB8 straight alpha)
    pub box_size: [f32; 2],      // the box in its own units (the item's |Layout::size|)
}

impl Compositor {
    pub fn new(ctx: &GpuContext, canvas: CanvasDesc, max_layers: u32) -> Result<Compositor, GpuError>;
    pub fn reserve_layers(&mut self, ctx: &GpuContext, max_layers: u32) -> Result<(), GpuError>;
    pub fn render(&mut self, ctx: &GpuContext, pool: &TexturePool, layers: &[Layer], target: TextureId)
        -> Result<RenderStats, GpuError>;   // render_scrolled(.., None)
    pub fn render_scrolled(&mut self, ctx: &GpuContext, pool: &TexturePool, layers: &[Layer],
        target: TextureId, scroll: Option<&mut ScrollBinding>) -> Result<RenderStats, GpuError>;
}
// RenderStats { drawn_layers, skipped_layers, empty_crop_layers, unscrolled_layers, culled_layers }
```

- Layers are drawn in slice order, first is bottom. Blending is premultiplied "source over". The target is cleared to transparent black first.
- Sampling is bilinear with clamp to edge. Sources with `Transfer::Srgb` or `Transfer::SrgbStraight` are decoded to linear in the shader before blending.
- **Source alpha.** `Transfer::of(format, texture_format)` picks the transfer for a frame: an sRGB-tagged frame in an sRGB texture format is `Linear` (the sampler decodes it); an sRGB `Rgba8` frame in a UNORM texture is `SrgbStraight`, because `Rgba8` uploads hold straight alpha by contract (stills, text, browser pages, media and slide show pictures, the image download below); every other sRGB-tagged layout (`Bgra8` captures and shared textures) is `Srgb`, premultiplied or opaque. `SrgbStraight` decodes the colour and then multiplies by alpha; `Srgb` divides by alpha, decodes and multiplies again. Treating a straight picture as premultiplied made every partly covered edge pixel fully opaque, so anti-aliased text looked jagged (fixed 2026-11-23). The graph compositor node, the scroll pipeline (`wrap.wgsl`) and the filter prelude (`u[15].w`: 0, 1 or 2, `Transfer::code`) use the same rule. Golden test: `straight_alpha_srgb_sources_keep_their_coverage`.
- `render` records one render pass with one draw call per layer and submits it. It never creates pipelines, buffers, bind group layouts or samplers. Bind groups for source textures are cached per pool slot and rebuilt only when the slot generation changes.
- `max_layers` sizes the per-layer uniform buffer. Growing it is a non-real-time call (`reserve_layers`), done by the control thread when the scene changes. `render` with more layers returns `GpuError::TooManyLayers` and draws nothing.
- A layer whose texture id is stale or missing is skipped and counted in `RenderStats::skipped_layers`; the rest of the canvas renders (P7).
- A layer whose opacity is 0 or below is skipped the same way, before its texture is sampled. The canvas matches a blend by zero. A later frame whose opacity is above 0 draws that texture; this skip does not remove the source from the schedule.
- **4:2:0 layers (perf audit R-11 step b, 2026-11-18).** A layer whose texture is a 4:2:0 slot (pool invariant 11: an NV12 or P010 plane pair or multi-planar texture) is sampled as it is, with no decoded RGB copy. Two more pipelines (`vs_main` + `fs_yuv`, `vs_styled` + `fs_yuv_styled`; same blend state and target) take the context's 4:2:0 layout as group 1 (Y' plane, sampler, CbCr plane: the slot's own bind group) and read a 64-byte colour record per drawn layer from a third storage binding in group 0, indexed by the instance: the decode's 3x4 matrix (code scale, range and matrix folded together, computed on the CPU from `Layer::ycbcr` and the bit depth, no allocation) and the transfer (linear, or the sRGB EOTF, which BT.709-tagged SDR video also uses: it is display-referred, [ADR-0174](../adr/0174-sdr-video-is-display-referred.md)). The shader filters Y' and CbCr bilinearly at the same texture coordinate (centre siting, as the encoder writes it), applies the matrix, clamps to 0-1 and linearises; the result is opaque, multiplied by opacity, and styled like an RGB layer. `source_transfer` and `opaque` do not apply. Because the matrix is affine, filtering Y'CbCr equals filtering R'G'B'; the difference to the decoded path is that a scaled layer is filtered before linearisation instead of after (sub-step at edges, invisible after the encode), and the 8-bit sRGB rounding of the decoded texture is gone. A colour space the decode cannot handle (`check_color`: PQ, HLG, an RGB matrix) skips the layer and counts it in `skipped_layers`. The colour array is written only when the list has a 4:2:0 layer; pipelines switch only between consecutive layers of different kinds (plain, styled, 4:2:0, styled 4:2:0). Benefit per 1080p 8-bit camera and new picture: no decode pass and submit, 8.3 MB less written and read (16.6 MB against `Rgba16Float` before step a), and no decoded texture held per picture; at 4K four times that.
- **Hidden layers and opaque draws (perf audit R-06, 2026-12-04).** Before recording, `render` looks from the top down for the topmost layer that covers the whole target: drawable (its texture samples, its crop has an area, for 4:2:0 its colour space decodes), no style that draws (`LayerStyle::is_plain`) and no scroll, opacity 1 or more, opaque (`opaque` set, or a 4:2:0 slot), axis-aligned (`|b| + |c|` at most 0.01 px) and reaching every edge of the target within 0.25 px, so every pixel centre is inside it. The layers below it are not drawn and are counted in `RenderStats::culled_layers` only (the cover check runs first, so a stale or empty-crop layer under a cover is not also counted in `skipped_layers` or `empty_crop_layers`); a transform that is not finite never covers; nothing below could show, so the canvas is the same. Any drawn plain or 4:2:0 layer that is opaque at opacity 1 (covering or not) is drawn by a no-blend variant of its pipeline (same shaders, `blend: None`), which writes the same colour as source-over without reading the target. The checks are CPU work on the layers (compares and pool lookups; a 4:2:0 candidate's colour record is computed once more); no allocation. Golden tests: `layers_under_an_opaque_full_target_layer_are_culled`, `a_layer_that_does_not_hide_everything_culls_nothing`, `an_opaque_layer_drawn_without_blending_matches_the_blend`. Cloud bench (llvmpipe, 1080p, background under a full-screen opaque capture, camera and overlay on top, `frame_1080p/composite_occluded_background`): 10.6 ms to 6.9 ms.
- `UvRect` is ordered (`u0 < u1`, `v0 < v1`). A layer whose crop is not (`u1 <= u0` or `v1 <= v0`, or NaN: a crop larger than the picture) is skipped in both loops of `render` and counted in `RenderStats::empty_crop_layers` (ADR-0058); without the skip, both pipelines would draw it mirrored.
- The target must be an `Rgba16Float` texture of the canvas size with render-attachment usage, else `GpuError::TargetMismatch`.
- **Styles (ADR-0053).** A layer whose style draws nothing extra (`LayerStyle::is_plain`: a box without a border, a box size with no area, values that are not finite) and a layer whose transform is singular are drawn by the plain pipeline exactly as before: same shader, same 64-byte record. Other layers are drawn by a second pipeline (`vs_styled`, `fs_styled`; same pipeline layout, blend state and target) that reads a 64-byte style record (kind, radius, border width; box size and, for a gradient, the angle's sine and cosine; border colour; the gradient's end colour, ADR-0214) from a second storage binding in group 0, indexed by the layer record's `params.w`; the plain shader never reads it. `render` fills both arrays in one loop over the drawn layers (skipped layers leave no record, so instance and style indices stay in step) and switches pipelines only between consecutive layers that differ. Both arrays are sized by `new` and `reserve_layers`. The styled vertex shader grows the quad by one canvas pixel on each side; the fragment shader clamps the texture coordinate to the crop, evaluates the signed distance to the shape on `unit × box_size` (rounded rectangle with the radius clamped to half the shorter side, the largest centred circle, an ellipse by its gradient-normalised implicit function, a triangle with its tip on the top edge, or an arrow pointing right; the last two are polygon distances of 3 and 7 edges, and the loop always runs 7 times), converts it to canvas pixels along the edge normal (`w = length(Jᵀ n)`, `J` from `dpdx`/`dpdy` of the box position taken before any branch, `n` by central differences) and computes `outer = clamp(0.5 - d / w)` and `inner` the same for `d + border_width`. The colour is `(border · t + content · (1 - border.a · t)) · outer · opacity` with `t = (outer - inner) / outer` (0 where `outer` is 0), after the XRGB and sRGB handling of plain layers.
- **Border gradient (ADR-0214).** A layer whose `LayerStyle` has a gradient (`LayerStyle::with_gradient`: start, end colour in sRGB with straight alpha, angle in degrees, 0 top to bottom, 90 left to right) draws with the gradient variant of its styled pipeline: the same shader compiled with the overridable constant `GRADIENT` set, so the solid pipelines contain none of it. The variant reads the colours as sRGB straight alpha (the record's `border` holds the start colour in that unit instead of linear premultiplied, `border2` the end colour, `size.zw` the direction), takes `t = clamp(dot(local - box/2, dir) / (2 · half_extent) + 0.5, 0, 1)` with `half_extent = (|w · sin| + |h · cos|) / 2` (0 when it is 0) from the box position, lerps in sRGB like the colour source, then converts to linear premultiplied. The gradient pipelines (plain and 4:2:0, and the scrolling ones) are built once per device by `GpuContext::prepare_gradients(scrolling)` from the control thread before the first layer list with a gradient is sent (`CompositorPort::send_list`); a device where no border has a gradient has none of them. A gradient layer drawn before they exist draws its start colour as a solid border. The kind bit `GRADIENT` (8) selects them; solid styled layers keep today's pipelines. **Motion (ADR-0214 phase 2).** `LayerGradient::motion` (`LayerMotion { rotate, speed }`) is a closed form of tick time, resolved by `LayerStyle::at(now)` in `draw_layer` only when the style has a gradient: the time is reduced in f64 (`secs * speed`, `rem_euclid(1)` for a slide, `% 360` for a rotation), a rotation adds degrees to `angle` (so `size.zw` carries the turned direction) and a slide sets `phase` (0 to 2 gradient lengths) in the record's `shape.w`; the shader folds `t + phase` back (`u = fract((t + phase) / 2) * 2; t = u > 1 ? 2 - u : u`), so one cycle runs start to end and back with no seam and phase 0 is the still gradient. Nothing about the phase is stored: program, preview and transitions agree because they use the same master clock, and a change of speed jumps the phase once. `is_moving` forces a draw while a moving layer has a picture and opacity above 0 (render on change, ADR-0117).
- **Item background (ADR-0274).** A layer whose `LayerStyle` has a background (`with_background(start, end, angle)`, sRGB straight alpha, equal colours for a solid fill; `with_background_motion` as the border's) draws with the background variant of its styled pipeline: the shader compiled with the overridable constant `BACKGROUND` set (and `GRADIENT` too when the border has a gradient), selected by the kind bit `BACKGROUND` (32). In `styled_at` the background colour, a gradient across the box from the box position exactly like the border's (`gradient_t`, the same phase fold), is put under the picture (`picture + background · (1 − picture.a)`, premultiplied) before the shape and border, so it is clipped by the shape and covered by the border. It is evaluated at the box position, so a scrolling layer keeps it in the gap and in a `Once` run (the wrap shader multiplies only the picture by its coverage), and a crop does not move it. `StyleGpu` is 112 bytes (`bg`, `bg2`, `bg_dir` after the border fields); a plain box with a background is a styled record. The background pipelines (4 per set: plain, 4:2:0 and with and without a border gradient; one set for normal and one for scrolling layers) are built once per device by `GpuContext::prepare_backgrounds(scrolling)` from the control thread before the first layer list with a background is sent (`CompositorPort::send_list`); `backgrounds_ready` tells whether they exist. A device where no item has a background has none of them, and a background layer drawn before they exist draws without its background. Tests: `rbs-gpu` `tests/all/item_background.rs`, `compositor::tests`.

[Scrolling](gpu-compositor/scrolling.md) describes scrolling layers and scrolling groups.

[Conversion, upload and download](gpu-compositor/conversion-and-transfer.md) describes encoder conversion, YUV source decode, uploads, downloads and the motion probe.

[Export and import](gpu-compositor/export-and-import.md) describes native export, the cross-process preview export and native import.

### Graph runtime and compositor node

`rbs_gpu::node` connects the GPU crate to the graph runtime of [media-graph.md, "Runtime"](media-graph.md) (ADR-0020). Following that ADR, `rbs-gpu` depends on `rbs-graph`; `rbs-graph` never names `wgpu`.

```rust
pub struct GpuRuntime;                       // Runtime { Shared = GpuContext, Local = RenderLocal }
pub struct RenderLocal { pub pool: TexturePool, pub importer: Importer }  // owned by the render executor

pub const COMPOSITOR_NODE_TYPE: &str = "org.rbs.compositor";
pub fn compositor_descriptor() -> NodeDescriptor;   // kind Compositor; input "layers" (many-link Video), output "canvas" (Video)

pub struct PixelCrop { pub left: u32, pub top: u32, pub right: u32, pub bottom: u32 }
pub enum Easing { Linear, EaseInOut }  // ADR-0100; EaseInOut is smoothstep u²(3−2u)
pub struct NodeLayer {
    pub producer: NodeId,     // the graph node whose video this layer draws (BoundLayer::producer)
    pub link: usize,          // hint: index of its link on the "layers" pin when the list was made
    pub transform: Affine2,   // unit square of the cropped source to canvas pixels
    pub crop: PixelCrop,      // in source pixels; turned into texture coordinates with the real source size
    pub opacity: f32,         // 0.0..=1.0; the value a fade ends at
    pub fade: Option<Fade>,   // animates opacity, evaluated against tick time
    pub slide: Option<Slide>, // animates the box from another place (ADR-0100)
    pub opaque: bool,         // ignore source alpha (XRGB sources)
    pub style: LayerStyle,    // shape and border (ADR-0053), converted from the scene's ItemStyle by rbs-sources
    pub scroll: Option<LayerScroll>, // a scroll and its run (ADR-0150), evaluated against tick time
}
pub struct Fade { pub from: f32, pub start: Timestamp, pub duration: Duration, pub easing: Easing }
pub struct Slide { pub from: Affine2, pub start: Timestamp, pub duration: Duration, pub easing: Easing,
                   pub from_crop: Option<PixelCrop> }  // the crop moves from `from_crop` with the box; None keeps `crop`
// While a slide runs, the node draws the layer with the moved box, the crop moved from
// `from_crop` (texture coordinates, same easing) and the style's `box_size` scaled on each
// axis by the moved box's column length over the end box's, so a circle stays round and a
// border keeps its width while the box's aspect changes (owner, 2026-11-23). A few
// multiplies per sliding layer, no allocation; layers without a slide are untouched.

pub type LayerSender = ParamSender<Vec<NodeLayer>>;
pub type ScrollSender = ParamSender<Option<ScrollBinding>>;  // CompositorNode::with_scroll; owned, so the node writes its staging

pub trait Redraw { const ON_CHANGE: bool; }  // a type parameter: no flag tested per tick
pub struct OnChange;   // the default: draw only when something changed (render on change)
pub struct EveryTick;  // draw every tick (diagnostics, A/B measurements)
pub const RENDER_EVERY_TICK_ENV: &str = "RBS_RENDER_EVERY_TICK";
pub fn render_every_tick() -> bool;  // the variable is set (not empty, not "0"); read once per process
pub struct CompositorStats { pub drawn: AtomicU64, pub unchanged: AtomicU64 }

impl CompositorNode {   // CompositorNode<R: ReadySignal = NoReady, D: Redraw = OnChange>
    /// `capacity` is the most layers the node draws; it sizes the compositor in `prepare`.
    pub fn new(canvas: CanvasDesc, capacity: u32, layers: Vec<NodeLayer>) -> (CompositorNode, LayerSender);
    pub fn capacity(&self) -> u32;
    /// ADR-0128 decision 7: after each tick on which every layer had a texture frame
    /// from the pool, stores that tick's index (at least 1) with `Release`.
    pub fn with_ready(self, ready: Arc<AtomicU64>) -> CompositorNode<ReadyCounter>;
    pub fn every_tick(self) -> CompositorNode<R, EveryTick>;
    /// ADR-0150 decision 7: a channel for this node's scroll records; send a ScrollBinding
    /// before the first list with a scrolling layer.
    pub fn with_scroll(self) -> (Self, ScrollSender);
    /// Boxed for the graph: `OnChange`, or `EveryTick` when `render_every_tick()`.
    pub fn into_node(self) -> Box<dyn Node<GpuRuntime>>;
    pub fn stats(&self) -> Arc<CompositorStats>;
}
```

- **Scrolling layers (ADR-0150).** For a layer with `scroll`, the node evaluates the box at tick time (slide included), the crop with the texture's size, and `LayerScroll::frame` at tick time; a frame without length or a finished `Once` draws nothing for that layer; otherwise the layer carries the frame's record. The scroll records come from the `ScrollBinding` last received on the `with_scroll` channel (one `Option` test per tick when the node has none); the binding and the list may arrive in either order, and the only effect is that a scrolling layer is blank for that tick. The node keeps no scroll state: every compositor drawing the same run shows the same offset.
- **List hold (ADR-0199 decisions 5 and 6, ADR-0252 decision 7).** A new list is taken only when every layer's producer is linked on the layers pin, or was unlinked in the current list too (a source that failed), or after `HOLD_LIMIT` (1 s, public). Until then the current list is drawn. A list taken after waiting has the fade and slide starts of its joining layers (those whose producer the current list does not draw) moved later by the wait, and the slide of a group span none of whose members the current list draws; a layer the current list already draws keeps its motion, so a running Appear or Disappear is not replayed. The move happens inside `ParamReceiver::update_with` under the exchange lock: no allocation, layers times current layers, only for a list that waited. Tests: `a_waited_list_delays_only_its_joining_layers`, `tests/all/node/hold.rs`.
- **List taken (ADR-0250 decision 8).** Every compositor shares a `ListTaken` with its `LayerSender`. The sender stamps each list with the next generation (`LayerList::generation`, from 1; `LayerSender::generation` is the last one sent). When the node takes a list it stores the generation, the tick time and whether every layer was linked (false when the list was taken because `HOLD_LIMIT` ran out): three atomic stores, only on a take, never per tick. `LayerSender::taken` reads them; a read racing a newer take may pair the older generation with the newer time, which is later, never earlier. The stream delay's scene cut joins at that tick time.
- **Ready counter (ADR-0128).** Only an incoming compositor of a scene transition has one. A tick on which any layer has no frame, a payload that is not a texture, or a texture not in the pool does not store. The control side reads it with `Acquire` and resets it to 0 when it reuses the node. Without `with_ready` the node does one `Option` test per tick and nothing else.

- `GpuRuntime::end_tick` retires imported surfaces with the tick's time (`Importer::retire(ctx, pool, tick.time)`) and polls the device (`GpuContext::poll`). `begin_tick` does nothing.
- `prepare` (control thread) builds the `Compositor` for the canvas and reserves room for the layer list. `release` drops it.
- `warm` (render thread) acquires and releases two canvas textures (`CANVAS_RING`, perf audit R-18): the one in the output slot and the one being drawn. Readers use a canvas within its tick, so `process` reuses the two without allocating; a reader that keeps a canvas past its tick makes the pool create a third, which the pool's low-water window (invariant 8) gives back once no tick needs it. `cool` does nothing: the textures stay in the pool's free list for the next user or a trim.
- `process` does the following each tick:
  1. Takes the newest layer list from the parameter channel, if one was sent (`ParamReceiver::update`; no allocation, no waiting).
  2. Builds the layer list in a reserved buffer. Each `NodeLayer` finds its link: the hint is used when `Inputs::source(LAYERS_PIN, link)` is its producer, else `Inputs::find(LAYERS_PIN, producer)` looks it up (a list can meet an older or newer schedule, and link positions shift when a producer leaves the plan). A layer whose producer is not scheduled, whose link has no frame, or whose frame is not a pool texture is skipped; native frames are imported by the source wrapper before they reach a link. Layers past `capacity` are not drawn.
  3. Converts the crop with the texture's size. The source transfer is `Srgb` when the frame's colour space says sRGB and the texture format does not decode it in the sampler. The layer's `ycbcr` is the frame's colour space (used only for a 4:2:0 texture).
  4. Evaluates a fade at the tick's time: before `start` the opacity is `from`, after `start + duration` it is `opacity`; between them the unit time `u` is mapped by the fade's `easing` (`Linear`: `u`, `EaseInOut`: smoothstep `u²(3−2u)`). A slide is evaluated the same way for the box. A program-scene change sets a slide on every source that was already on that canvas and whose box changed (duration and easing from the collection glide, or that source's override when set; ADR-0100), and a fade from 0 on a source that was not (collection **duration**, `Easing::Linear`, so fade-ins keep today's look). A source whose box is unchanged is left alone. The list is sent once; the node evaluates it (ADR-0023, decision 7).
  5. **Render on change (R-03, ADR-0143 R5; `OnChange` only).** The node keeps the key of its last draw: one entry per listed layer whose link resolves, the layer's `(TextureId, timestamp, sequence)` or none when it had no picture. When the list did not change this tick (`update` returned false), no layer has a fade or slide whose end was at or after the last draw's tick time, no scroll is moving at the last draw's tick time `drawn_at` (`(speed(drawn_at) > 0 && !(once && ended at drawn_at)) || (ramp > 0 && drawn_at <= ramp_end) || (fresh && drawn_at < anchor && to > 0)`, ADR-0150 decision 8, so one draw always follows the end of a ramp or a `Once` exit), and every entry equals the last draw's, the node compares that key before building the draw list and returns without building it: the canvas frame of the last draw stays on "canvas" with its timestamp and sequence, the canvas description is touched in the pool so the ring is not trimmed, and the ready counter is still stored. It counts `unchanged`. The key lives in two buffers reserved in `prepare` (no allocation). A failed draw makes the next tick draw again.
  6. Otherwise acquires a canvas texture, renders, and publishes it on "canvas": `Rgba16Float`, `ColorSpace::LINEAR_BT709`, the tick's time, and a new sequence from `next_generation()` (ADR-0117 decision 4), so a canvas's `(timestamp, sequence)` changes exactly when its picture does, and a node built anew never repeats an earlier key. It counts `drawn`. The pool slot is released at once, so the frame's lease keeps it alive.
  7. RBS code allocates nothing here (hot path). A ring larger than three only grows when consumers hold more frames than that.
- **Readers of a canvas.** A reader that only shows pictures (preview, a hold scene's export, a queue to another partition) keys on `(timestamp, sequence)` and does nothing for an unchanged canvas. A reader that must put out one frame per tick (the video export, the virtual camera) sends the last picture again with the tick's time without converting it ([io-nodes.md](io-nodes.md)). Every producer of a layer picture must change its key when its pixels change: capture sources take a new timestamp per frame; stills, text, browser pages and filters take a new generation per new picture (ADR-0117 decision 4).
- **A/B switch.** `RBS_RENDER_EVERY_TICK=1` makes `into_node` build `EveryTick` compositors, which draw every tick as before render on change. It is read once per process and is a diagnostic, not a user setting.
- Layer lists reach the node through the graph runtime's parameter channel ([ADR-0023](../adr/0023-node-parameter-channels.md)): the latest list wins, and the control side reuses the replaced list with `LayerSender::recycle` before `send`, so steady edits allocate nothing on either side. Fades are sent once as targets with timing (ADR-0023, decision 7), not as one list per frame.
- **Group Show (ADR-0193).** Group Show (`group.apply`) only starts member
  cues on the control thread, like `item.show`; the compositor receives ordinary
  layer lists. There is no staged bank, acknowledgment or commit epoch.
- Growing past `capacity` needs a new node (the compositor's layer buffer is sized in `prepare`, a non-real-time call). The application picks a capacity with room for the scene, for example the scene's layer count rounded up to a multiple of 16.

### Readback (fallback only)

`readback::read_bytes(ctx, pool, id) -> Result<Vec<u8>, GpuError>` (tightly packed rows) and `readback::read_rgba16f(ctx, pool, id) -> Result<Vec<[f32; 4]>, GpuError>` copy a texture to the CPU. They block, allocate and increment `GpuMetrics::frames_cpu_copied`. They are not on the default path; scenario tests assert the counter stays 0 (performance budgets, hard rules).

`readback::upload(ctx, pool, id, bytes)` writes tightly packed rows into a `COPY_DST` texture. It is for still images, test fixtures and sources without GPU sharing; it is not counted as a readback.

## Errors and failure behaviour

All fallible calls return `GpuError` (no panics, no `unwrap` in library code). Variants: `NoAdapter`, `DeviceRequest`, `StaleTexture`, `UnknownTexture`, `TargetMismatch`, `TooManyLayers`, `Unsupported`, `WrongAdapter`, `Import`, `ExportBusy`, `Export`, `DeviceLost`, `PoolFull`, `InvalidSize`, `Readback`. Errors on the render path carry only `Copy` data so building them does not allocate.

Device loss is reported by wgpu through the device-lost callback (one closure per device: it logs the loss at Error, or the release at Debug, and sets `GpuMetrics::device_lost`) and surfaced as a metric. Errors outside any error scope go to one uncaptured-error handler (wgpu's default panics): it counts them in `GpuMetrics::uncaptured_errors` and logs only the first at Error, and a debug build then still panics unless the device is already lost, so a validation bug fails its test; recovery (recreate context, re-warm sources) is a graph-level concern for a later spec.

## Performance requirements

- `Compositor::render`, `YuvConverter::convert`, `YuvConverter::convert_to_surface`, `SurfaceExporter::export` and `take_ready`, `PreviewPublisher::publish` and `tick`, and the pool's `acquire` (reuse), `release` and `get` are hot paths ([hot-paths.md](../architecture/hot-paths.md)). RBS code inside them does not allocate. wgpu allocates internally while recording and submitting command buffers (about 130 allocations per frame for render + NV12 in the first measurement); the `alloc_per_frame` test asserts this does not grow over time and adds at most a small constant per layer. Reducing it (for example re-recorded render bundles) is follow-up work with its own measurements. Separate queue submits are not merged into one encoder for the tick: on Apple M4 Pro, 2026-11-20, `cargo bench -p rbs-gpu --bench submit` measured four empty command buffers at 30.5 µs when submitted one by one and 25.8 µs when submitted together. The buffers hold no draw, so the gap is the submit itself, and it does not justify one shared encoder.
- No CPU readback on the default path (P4).
- Installed but unused: a `GpuContext` is created only when the first canvas becomes Active. A compositor or converter that is not Active is dropped, releasing its GPU objects (P13).
- Render on change: an unchanged tick of the compositor node costs one compare per layer and no GPU work; a tick with every input new stays within 5 % of `EveryTick` (`cargo bench -p rbs-nodes --bench render_on_change`: a 1080p tick of compositor and export for a static, a half live and a live scene, `every_tick` against `on_change`).
- Scrolling (ADR-0150): evaluating a scroll is pure f64 arithmetic (`benches/scroll.rs`, `scroll_eval/64`: 64 runs in 3.5 µs on the cloud runner, 2026-11-18). A list without a scrolling layer draws exactly as before (same pipelines, records and writes). `benches/scroll.rs` measures `compositor_new`, prints the one-time build of the wrap pipelines (74 ms on llvmpipe), and a 1080p frame of 8 layers plain, with an unscrolled 1920 × 80 bar, with that bar scrolling, and with all 8 scrolling.
- Benchmarks: `benches/preview.rs` (macOS) measures the CPU time of `PreviewPublisher::publish` and `tick` and the GPU frame time of the preview pass (1080p canvas to 720p). `benches/compositor.rs` measures 1080p frame time (render, render + NV12, waiting for the GPU) with 1, 8 and 32 layers, plain and with every tile styled (`composite_styled`), and the CPU cost of recording and submitting 32 layers, plain and half styled.

## Conformance tests

Run on any adapter, including software adapters in CI (lavapipe on Linux, WARP on Windows). Tests skip with a clear message when `GpuError::NoAdapter` is returned.

- Pool: reuse, generation and stale-id handling, trim, capacity, leases (a leased slot survives the owner's release, is reused after the last lease drops on another thread, frames share the lease).
- Golden images (sampled pixels with tolerance): single opaque layer placement, crop, opacity blend over a background layer, sRGB source decode, layer order, stale layer skipped, a fully transparent layer skipped, an `opaque` layer drawn opaque over a source whose alpha is 0.
- Border gradient (`tests/border_gradient.rs`, ADR-0214): 90 degrees runs left to right across the whole box (the same colour at the same column on the top and bottom border), 0 degrees top to bottom, the midpoint equals the colour source's sRGB lerp in linear light, and without the pipelines the border draws its start colour; the phase and the angle are closed forms of the clock (also after a day), a half-cycle slide shows the end colour at the left edge, a rotation of 90 degrees per second turns top-to-bottom into left-to-right after one second, and `is_moving` is true only while a moving layer is drawn (`node.rs` test).
- Styled layers (`tests/style.rs`, ADR-0053): rounded corners cut only the corners; a circle centred in a wide box; an ellipse filling the box; a triangle covering the base and leaving the top corners clear; an arrow pointing right and leaving the corners clear; a half-transparent border over the picture; opacity multiplying shape and border; a rotated circle staying round; a flipped layer keeping its corners; a circle under a 4:1 squash following the picture with a one-pixel edge (0.75 coverage a quarter pixel inside the edge, where a mean pixel width would give 1.0); a cropped styled layer sampling exactly what a plain one does; plain layers around styled ones unchanged; a border at least half the box wide covering the whole box (scene transitions draw a "via" colour this way, ADR-0128); boxes without area.
- NV12: known colours (black, white, mid grey, pure red) produce BT.709 limited-range values of the sRGB curve within ±1 (ADR-0174). Limited-range grey Y' 126 decodes to the sRGB EOTF of 110/219 (about 0.216 linear, code 128 on screen) within 0.01. The same colours through `ColorSpace::SRGB_VIDEO` produce sRGB full-range codes within ±1 (black is 0, white is 255), and decoding those planes with that colour space returns the linear colour. Any other colour space is rejected.
- Scaled conversion (ADR-0102): equal sizes match the 1:1 `textureLoad` path pixel for pixel (`kernel` is `OneToOne`). A 2× downscale of flat blocks is the linear box mean (a block of one colour stays that colour; a checker of two known colours becomes their mean) before the curve (`kernel` is `Box(2)`). An upscale of a one-pixel edge is sharper than the bilinear entry point on the same edge (`kernel` is `CatmullRom`). A non-integer downscale matches a CPU reference of the area mean on a 3/2 coloured stripe pattern, luma and block chroma, within one code (`kernel` is `Area`, ADR-0257); in that reference a one-texel line keeps `1/r` of its light at every position at 3/2 and 4.5 (bilinear does not), a flat field stays flat, and `r = 1` returns texels unchanged. A converter built for one kernel does not contain the other kernels' pipelines (`kernel` is that one choice).
- P010 (where `gpu.p010`; required on Linux CI): the same colours produce 10-bit values within ±2, and the low six bits of every word are zero.
- NV12 and P010 surfaces (where `gpu.nv12_surface` / `gpu.p010_surface`; required on Linux CI): both planes of `convert_to_surface` equal the two-plane output byte for byte on a two-colour canvas; a texture of another format is rejected.
- YUV source decode (any adapter): NV12 and P010 (where `gpu.p010`) planes from the encoder conversion of black, white, 18 % grey, red, green and a blue mix decode back to the linear colour within 0.02 (NV12, into `Rgba8UnormSrgb`) or 0.01 (P010, into `Rgba16Float`); BT.601 full-range codes decode to red; a multi-planar NV12 source (where `gpu.nv12_surface`) decodes like planes; a wrong target size, an NV12 source into a canvas-format target, swapped planes and a PQ colour space are rejected; one source caches one bind group. Uploaded NV12 system frames come out as `Nv12` texture frames of a plane pair that `YuvToRgb` decodes to the colour.
- 4:2:0 layers (any adapter, `tests/yuv_composite.rs`): NV12 and P010 (where `gpu.p010`) plane pairs holding the encoder conversion of the six colours above draw them within 0.02 / 0.01; RGB and 4:2:0 layers mix in one render with opacity; a styled 4:2:0 layer keeps its shape; a PQ colour space skips the layer; plane pairs need even sizes and have no RGB bind group; `YuvToRgb` decodes a picture once and again only for a new time or sequence.
- Scrolling layers (any adapter, `tests/scroll.rs`, `tests/yuv_composite.rs`, `tests/node.rs`, ADR-0150): a loop repeats the picture with a clean seam (last and first columns unblended); left and right scrolls move the window both ways; a gap is transparent; `Once` with `Outside` enters from the far edge and shows a single copy; the edge fade softens both ends; an up scroll moves along the height; a styled window keeps its shape; without a binding a scrolling layer draws nothing and others draw; plain layers beside scrolling ones draw as before; a 4:2:0 picture wraps with its gap; on the node, a moving scroll draws every tick, a paused one and a finished `Once` let render on change skip again (the finished one draws nothing). Unit tests of `scroll`: 30-day exactness, hold and extrapolation before the anchor, continuity of position and speed at changes (also during a ramp with a tick before the anchor), signed restart, geometry of both axes, `Once` end both ways.
- 4:2:0 import (macOS CI): `'420v'` and `'x420'` IOSurfaces from `SurfaceExporter` import as `Nv12` and `P010` frames that the compositor draws as the original canvas; the producer's surface is held while the frame lives and handed back once it is dropped; a ring of two surfaces is opened twice, then reused.
- Allocations per frame do not grow over time and grow by at most a small constant per layer; scrolling layers add a bounded constant each (8 layers: 134 plain, 149 scrolling per frame on llvmpipe, 2026-11-18).
- Readback increments `frames_cpu_copied`.
- Export (macOS CI, the runner's Metal device): NV12 and P010 (where `gpu.p010`) surface bytes, read through the IOSurface API with its plane strides, equal the two-plane output byte for byte on a two-colour canvas; the frame is an `IoSurface` frame with `Ready` sync, the right pixel format, time and sequence; the surface wraps as a `CVPixelBuffer` of the same format, size and plane count; held surfaces are not reused and a full ring returns `ExportBusy`; frames come out in order, and frames dropped on another thread free their surfaces; a frame stays valid and unchanged after both the exporter and the pool are dropped; odd sizes and ring sizes outside 2..=32 are rejected; a steady export loop allocates at most 4 more per frame than the same conversion into pool planes and does not grow.

- Preview export (macOS CI): a child process subscribes, aliases the surfaces on its own device and reads back each frame; colours match the canvas of the frame's sequence (sRGB encoded, within ±1), the IOSurface IDs it sees equal the engine's (same memory, no copy), frames arrive in order, and a held surface is not reused. A wrong token gets no surfaces; nothing is converted while nobody is subscribed; when the child exits the engine ends the subscription and frees every surface; the steady publish loop allocates at most a small constant per frame more than the conversion alone and does not grow.
- Preview export (Windows CI on WARP, ADR-0036, `tests/share_cross_process.rs`, `tests/share_alloc_metal.rs`): the same child-process checks without IOSurface IDs (the colours reach the child only through the shared textures); a second UI is refused while one is alive; after a UI exits holding every surface, a new UI subscribes and gets correct frames; the steady loop's allocations as above.
- Layer arithmetic (every platform, `share::geometry`): aspect fit (letterbox, pillarbox, exact, degenerate sizes) and ring size (6 at 60 fps with the macOS 34 ms rule, 5 with the Windows one-refresh-plus-poll rule).
- Preview layer on Windows: no CI coverage (WARP has no composition swapchain, so `PreviewLayer::new` returns `Unsupported` there). Manual run of `remote_preview` on the owner's Windows machine: frames on screen at 60 fps, placement and DPI, `IsAvailable` releases (engine `busy` stays near 0 with a ring of 6), the Slint fallback's colours, CPU. Passed 2026-11-03 on the physical console (Desktop Duplication capture: layer pixels equal the Slint path's, same placement after move and resize; `busy` 0); over remote desktop the layer is refused and Slint draws.
- Preview layer (macOS CI, ADR-0034, `tests/share_layer_metal.rs`): the layer's contents are the engine's surface of each shown frame (same IOSurface ID); with fake time at an ideal 60 fps and a ring of `surfaces_needed`, the engine never finds every surface busy and the UI holds the shown frame plus at most three; with jittered frame times and retirement at `next_retire` the UI still holds at most `surfaces_needed - 2`; a replaced frame is released at its retire time, not before; `detach` retires the shown frame by the same rule; a ring of 3 reports `engine_may_starve` and recovers after the retire time; placement converts the top-left rectangle for flipped and unflipped superlayers, follows a height change and is a no-op for an unchanged rectangle. The on-screen check (placement, colours, no tearing, CPU) is a manual run of `remote_preview` on a Mac.

## Open questions

- Whether the canvas working format should be configurable (`Rgba16Float` vs `Rgba8UnormSrgb` for low-end GPUs).
- DMA-BUF device identity on multi-GPU Linux (DRM render node or device UUID in `DmaBufSurface`).
- Waiting on an imported fence on Metal (`MTLSharedEvent`) through wgpu's HAL (D3D12 uses `ID3D12CommandQueue::Wait`, Vulkan imports sync files). Metal producers deliver `Ready` surfaces until then.
- DRM syncobj timeline points (PipeWire explicit sync, `linux-drm-syncobj-v1`): a producer can export a point as a sync file today (`DRM_IOCTL_SYNCOBJ_EXPORT_SYNC_FILE` after the point materialized); a timeline-semaphore import of the syncobj would avoid that step and needs a new `SurfaceSync` kind.
- The Vulkan sync-file wait has not run on hardware yet (no CI machine has a hardware Vulkan driver); it needs a run on a Linux machine with `RBS_REQUIRE_DMABUF=1`.
- D3D cache key: an NT handle value can be reused by the OS after the producer closes the handle, so a cached entry could alias a different texture. Producers keep ring handles open for the session today; validating entries (for example `CompareObjectHandles` on a duplicated handle) is a follow-up. IOSurface addresses cannot be reused while cached, because the Metal texture retains the surface.
- Encoder frames in flight: a capability (for example `codec.video.frames_in_flight`) so the export ring can be sized from the encoder instead of the adapter's documentation.
- IOSurface export on Macs with a discrete GPU (storage mode and synchronization), and a sync-object hand-off (`MTLSharedEvent`) instead of `Ready` to save the poll latency.
- Preview over the control API: how the UI gets the endpoint (a `preview.subscribe` query returning service and token), and multiple UI subscribers per publisher.
- Rotation and non-affine transforms (perspective, corner pin) as filters vs layer properties.
