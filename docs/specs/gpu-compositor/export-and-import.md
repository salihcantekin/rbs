# GPU compositor: Export and import

Part of the [GPU compositor spec](../gpu-compositor.md): native export, the cross-process preview export and native import.

## Contract

### Native export

Implements [ADR-0025](../../adr/0025-encoder-surface-export.md): encoders get the converted frame as a native frame they are the only consumer of, and never depend on `rbs-gpu`. The IOSurface exporter lives in `rbs_gpu::export` (macOS), the shared D3D12 buffer exporter in `rbs_gpu::export_d3d12` (Windows, [ADR-0147](../../adr/0147-native-encoder-input.md) decision 6), both marked low-level modules (P11). `rbs_gpu::native_export::PlatformExporter` names this platform's exporter; both have the calls below. Vulkan has none yet.

```rust
impl SurfaceExporter {
    /// Creates `surfaces` (2..=MAX_EXPORT_SURFACES = 32) IOSurfaces and aliases their planes.
    /// Non-real-time. P010 needs `gpu.p010`; width and height must be even; the device must
    /// have unified memory, else `GpuError::Unsupported`.
    pub fn new(ctx: &GpuContext, format: YuvFormat, width: u32, height: u32, surfaces: usize)
        -> Result<SurfaceExporter, GpuError>;
    /// Converts `canvas` (a pool canvas) into the next free surface. `GpuError::ExportBusy`
    /// when every surface is pending or held by the encoder: the caller drops the frame.
    pub fn export(&mut self, ctx: &GpuContext, pool: &TexturePool, canvas: TextureId, timestamp: Timestamp, sequence: u64)
        -> Result<(), GpuError>;
    /// The oldest converted frame whose GPU work completed, or `None`. Never blocks.
    /// `GpuError::DeviceLost` once the device is lost (pending frames are discarded).
    pub fn take_ready(&mut self, ctx: &GpuContext) -> Result<Option<VideoFrame>, GpuError>;
    pub fn format(&self) -> &VideoFormat;   // NV12 or P010, the colour passed to `new` or `with_color`
    pub fn stats(&self) -> ExportStats;     // converted, delivered, busy
    pub fn held(&self) -> usize;            // frames the encoder still holds
    pub fn lease_owner(&self) -> Arc<dyn LeaseOwner>; // kept by the engine until encoder shutdown
    // ADR-0147:
    pub fn scaled_tone(ctx, format, src_width, src_height, width, height, surfaces, color, open_shadows)
        -> Result<SurfaceExporter, GpuError>; // as YuvDownload::scaled_tone (ADR-0102)
    pub fn kernel(&self) -> ScaleKernel;
    pub fn in_flight(&self) -> usize;       // conversions not taken yet
    pub fn take_oldest(&mut self, ctx: &GpuContext) -> Result<Option<VideoFrame>, GpuError>; // ending path
    pub fn black(&mut self, ctx: &GpuContext, timestamp: Timestamp) -> Result<VideoFrame, GpuError>; // waits; not real time
}

// rbs_gpu::export_d3d12 (Windows): the same calls as `SurfaceExporter` from `scaled_tone` on
// (`scaled_tone`, `export`, `take_ready`, `take_oldest`, `black`, `kernel`, `in_flight`,
// `format`, `stats`, `held`, `lease_owner`).
impl D3dBufferExporter { /* .. */ }

// rbs_gpu::native_export: the readback's entry rules over an exporter
pub type PlatformExporter = SurfaceExporter /* macOS */ | D3dBufferExporter /* Windows */;
impl NativeDownload {
    pub fn new(exporter: PlatformExporter, entries: usize) -> Self;
    pub fn submit_at(..) / submit(..) / submit_repeat(t, seq) -> bool;
    pub fn take_ready(&mut self, ctx) / take_oldest(&mut self, ctx) -> Result<Option<VideoFrame>, GpuError>;
    pub fn in_flight(&self) -> usize; pub fn stats(&self) -> DownloadStats; pub fn forget_last(&mut self);
}
```

- Surfaces: bi-planar IOSurfaces. Video (limited range) is `'420v'` (`kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange`, NV12) or `'x420'` (`kCVPixelFormatType_420YpCbCr10BiPlanarVideoRange`, P010). Screen (full range) is `'420f'` or `'xf20'`. `new` allocates the limited-range surfaces. Row pitch is aligned to IOSurface's row alignment and Metal's minimum linear texture alignment for the plane format; plane offsets are page aligned (4096). After creation the plane count, sizes, bytes per element and row pitch are checked against the request.
- Each plane is aliased as a Metal render target (`R8Unorm`/`RG8Unorm`, or `R16Unorm`/`RG16Unorm`) owned by the exporter; it uses no pool slots. The two-plane conversion renders into them, so there is no copy and no CPU readback.
- Unified memory only (Apple silicon) for now: whether GPU writes to an IOSurface-backed texture are visible to VideoToolbox on a discrete GPU without a synchronize step is not verified. Intel Macs with a discrete GPU fall back to the CPU path until it is.
- The lease owner is the ring: it retains every IOSurface and keeps one atomic count per surface. A frame's lease keeps the ring, and so its surface, alive whatever is dropped first (exporter, pool, device). All surfaces are created in `new`; the ring never grows. A surface is written only when it is not pending and its count is zero (`Acquire` load, paired with the `Release` decrement of the encoder's last lease).
- `take_ready` polls the conversion's submission without waiting (`PollError::Timeout` means not yet). When it has completed and the device is not lost, the frame is `VideoFrame::exported(format, t, NativeSurface::io_surface(ptr), SurfaceSync::Ready, lease)` (marked, so it can be shared; ADR-0147 decision 2) with the exporter's sequence number. Metal reports a failed command buffer as completed. The device-lost check stops delivery after a loss; a non-fatal command buffer error (for example a GPU timeout that does not lose the device) is not detected and can deliver a frame with wrong contents (memory-safe; residual risk until wgpu exposes command buffer status).
- Frames come out in conversion order. Call `take_ready` until `None` once per render tick; a frame is normally ready on the tick after its conversion. The poll is the same non-blocking `device.poll` the importer's `retire` already runs every tick.
- Ring size ([ADR-0147](../../adr/0147-native-encoder-input.md) decision 4): the export node passes `NATIVE_HOLDERS` (conversions in flight, its output slot, the queue writer's held frame, the mailbox, the reader's output slot) plus the encoder's `VideoEncoder::max_frames_held()`, plus two (pinned picture and black surface) when the export has a hold. Never a constant.
- `NativeDownload` gives the export node the readback's behaviour over an exporter (`ExportQueue`): repeat entries share the previous exported frame again with a new time and sequence (no conversion), `busy` when the ring is full, conversion order kept behind repeats, and `take_oldest` and `in_flight` for the ending path.
- `black` clears a free surface to black in the ring's colour (limited or full range codes, NV12 or P010), waits for that GPU work, and hands it out as an exported frame. The export node calls it in `prepare` when it has a hold, and keeps the frame as the hold's black picture.
- Consumer rules (encoder adapters): wrap the surface with `CVPixelBufferCreateWithIOSurface`, set the colour attachments from the frame's `ColorSpace`, and drop the frame once VideoToolbox has finished with it: after its output callback, including when the frame was dropped (`kVTEncodeInfo_FrameDropped`) or the session was invalidated. A cache of pixel buffers keyed by surface address is allowed only while it also holds the frame's lease or retains the surface; clear it when the encoder stops, so it never keeps a ring alive.
- The export node puts each exporter's `lease_owner()` into the chain's `LeaseOwners`; the composition root keeps it until the chain's export and encoder nodes are released and drops it on the control thread (ADR-0147 decision 8), so the last ring reference, which releases the surfaces, is never dropped on a real-time thread.
- Installed but unused costs nothing: an exporter exists only while an encoder that takes Metal memory is Active (P13). Dropping it frees its GPU objects; surfaces live on only while frames hold them.

D3D12 buffer exporter (`D3dBufferExporter`, Windows; memory kind `d3d12_buffer`):

- Ring: `surfaces` committed buffers in a shared default heap (`D3D12_HEAP_FLAG_SHARED`), each with an NT handle (`CreateSharedHandle`, `GENERIC_ALL`), plus one shared fence (`D3D12_FENCE_FLAG_SHARED`) with its own NT handle. The buffers are wrapped as wgpu buffers (`COPY_DST`) through the D3D12 HAL. The ring owns the buffers, the fence and every handle and is the lease owner (one atomic count per buffer, as for IOSurfaces); handles are closed when the last reference to the ring goes, which the composition root arranges off the real-time threads (ADR-0147 decision 8).
- Layout, the readback's: luma rows from offset 0, the interleaved chroma rows right after `height` luma rows, both with the same stride, `width * sample` rounded up to 256 bytes (`COPY_BYTES_PER_ROW_ALIGNMENT`). NVENC reads a CUDA device pointer in exactly this shape. The frame's `NativeSurface::D3dSharedBuffer` carries the handle, the allocation size (`GetResourceAllocationInfo`), the adapter LUID and both plane layouts.
- `export` converts into two plane render targets the exporter owns and copies them into a free buffer in the same submission (two GPU copies, no CPU readback), then signals the shared fence with the next value on the render queue (`ID3D12CommandQueue::Signal` right after `submit`, so it follows the copy). A buffer is written only when it is not queued and its count is zero.
- `take_ready` hands the oldest queued conversion out at once, without polling: `VideoFrame::exported(format, t, NativeSurface::d3d_shared_buffer(..), SurfaceSync::timeline_fence(fence_handle, value), lease)`. The reader waits for `value` on its own GPU queue, so the render thread never waits for the GPU. A lost device (checked on each call) discards queued frames and returns `GpuError::DeviceLost`.
- `black` writes the black picture (limited or full range codes, NV12 or P010) into a free buffer with `write_buffer`, submits and signals the fence; it allocates the picture once and does not wait.
- Consumer rules: import each buffer once by handle (the handles stay open for the reader's session, decision 8), wait for the frame's fence value on the GPU before reading, never write the buffer, and drop the frame only after the encoder has read it.

### Preview export (cross-process)

Implements [ADR-0028](../../adr/0028-cross-process-preview-surfaces.md) and the export side required by [ADR-0022](../../adr/0022-native-ui-toolkit.md), decision 2: the engine shares program, preview and projector images with a UI in another process as native surfaces, never as pixels. Lives in `rbs_gpu::share`, a marked low-level module (P11). Backends: macOS (IOSurfaces over Mach, below) and Windows (shared D3D12 textures over a named pipe, [ADR-0036](../../adr/0036-windows-preview-layer.md), see [Windows](#windows-backend-adr-0036)); Linux (DMA-BUF over a Unix socket) follows with the same messages.

Engine side, owned by the render executor:

```rust
pub const MAX_PREVIEW_SURFACES: usize = 8;

pub struct PreviewDesc { pub width: u32, pub height: u32, pub surfaces: usize }

/// Ring size while frames are `frame_interval` apart and each replaced frame is held
/// for `hold`: one shown, `ceil(hold / frame_interval)` retiring, one being written
/// and one in flight. `PreviewLayer::surfaces_needed` is this with the layer's retire
/// time. A hold of zero is 3. The macOS default of 34 ms is 5 at 30 fps and 6 at
/// 60 fps; a ring of 3 drops frames at both rates (`ExportBusy`). Callers cap at
/// `MAX_PREVIEW_SURFACES` (8).
pub fn ring_needed(frame_interval: Duration, hold: Duration) -> usize;

impl PreviewPublisher {
    /// Creates `surfaces` (2..=8) 'RGBA' IOSurfaces, aliases them as render targets and
    /// registers a Mach service under a fresh name. Non-real-time.
    pub fn new(ctx: &GpuContext, desc: PreviewDesc) -> Result<PreviewPublisher, GpuError>;
    /// What a UI needs to connect: the service name and the access token.
    pub fn endpoint(&self) -> &PreviewEndpoint;          // { service: String, token: u64 }
    /// Scales `canvas` into the next free surface. Does nothing (counted in `skipped`)
    /// while no UI is subscribed. `GpuError::ExportBusy` when every surface is pending or
    /// held by the UI: the frame is dropped.
    pub fn publish(&mut self, ctx: &GpuContext, pool: &TexturePool, canvas: TextureId,
        timestamp: Timestamp, sequence: u64) -> Result<(), GpuError>;
    /// Handles subscribe and release messages and the UI's end, and sends every converted
    /// frame whose GPU work has completed. Never blocks. Once per render tick.
    pub fn tick(&mut self, ctx: &GpuContext) -> Result<(), GpuError>;
    pub fn size(&self) -> (u32, u32);
    pub fn subscribed(&self) -> bool;
    pub fn held(&self) -> usize;                         // surfaces the UI holds
    pub fn stats(&self) -> PreviewStats;                 // converted, sent, skipped, busy, dropped, subscribes, rejected
    pub fn surface_ids(&self) -> impl Iterator<Item = u32>; // IOSurfaceGetID, for tests
}
```

UI side, in the UI process:

```rust
impl PreviewSubscriber {
    /// Looks up the service, subscribes with the token and receives the surfaces.
    /// Blocks up to `timeout`; not for real-time threads.
    pub fn connect(endpoint: &PreviewEndpoint, timeout: Duration) -> Result<PreviewSubscriber, GpuError>;
    pub fn size(&self) -> (u32, u32);
    pub fn surfaces(&self) -> usize;
    pub fn surface_id(&self, slot: usize) -> Option<u32>;
    /// The next frame, waiting up to `timeout` (zero polls). `Ok(None)` on timeout,
    /// `GpuError::Disconnected` once the engine is gone.
    pub fn recv(&mut self, timeout: Duration) -> Result<Option<PreviewFrame>, GpuError>;
    /// Aliases every surface on the UI's device as `Rgba8UnormSrgb` with
    /// `TEXTURE_BINDING | RENDER_ATTACHMENT | COPY_SRC` (what Slint's `Image::try_from` takes).
    pub fn textures(&self, ctx: &GpuContext) -> Result<Vec<wgpu::Texture>, GpuError>;
}

impl PreviewFrame {                       // Send; dropping it releases the surface
    pub fn slot(&self) -> usize;
    pub fn sequence(&self) -> u64;
    pub fn timestamp(&self) -> Timestamp;
}
```

UI side, layer path (macOS, `rbs-gpu` feature `preview-layer`, [ADR-0034](../../adr/0034-preview-as-native-layer.md)); the default way to show the preview:

```rust
pub struct LayerRect { pub x: f64, pub y: f64, pub width: f64, pub height: f64 } // points, top-left origin
pub const DEFAULT_RETIRE_AFTER: Duration;  // 34 ms: two refresh periods at 60 Hz; defined on every platform without the feature (ADR-0159)

impl PreviewLayer {                       // not Send: the UI's main thread
    /// A Core Animation layer for the subscriber's surfaces (resize-aspect, above the
    /// toolkit's layer). Not in a window yet.
    pub fn new(subscriber: &PreviewSubscriber) -> PreviewLayer;
    pub fn surfaces(&self) -> usize;
    /// Ring the engine needs at this frame interval: shown + retiring + written + in flight.
    pub fn surfaces_needed(&self, frame_interval: Duration) -> usize;
    /// Adds it to an AppKit view's backing layer. Main thread, live layer-backed NSView.
    pub unsafe fn attach_to_ns_view(&mut self, ns_view: NonNull<c_void>) -> Result<(), GpuError>;
    /// Leaves the window; the shown frame retires by the normal rule.
    pub fn detach(&mut self, now: Timestamp);
    /// No-op when neither the rectangle nor the superlayer's height or flip changed.
    pub fn set_rect(&mut self, rect: LayerRect);
    pub fn set_hidden(&self, hidden: bool);        // while toolkit content overlaps it
    /// Filled rectangles over the picture (selection outline and handles, ADR-0048, and
    /// placeholder outlines of sources that draw nothing yet), in
    /// `set_rect`'s coordinates; replaces the last ones; empty removes them.
    pub fn set_marks(&mut self, marks: &[Mark]);
    pub fn set_retire_after(&mut self, after: Duration);
    /// Makes the frame's IOSurface the layer's contents and flushes the transaction to the
    /// window server. Never waits or allocates.
    pub fn show(&mut self, frame: PreviewFrame, now: Timestamp);
    /// Gives back replaced frames older than the retire time. Returns how many wait.
    pub fn retire(&mut self, now: Timestamp) -> usize;
    pub fn next_retire(&self) -> Option<Timestamp>;
    pub fn retiring(&self) -> usize;
    /// Diagnostics only: shown + retiring + one the engine writes fill the ring. The UI
    /// calls `retire` at `next_retire` while `retiring() > 0`: in `preview.rs` the
    /// frame thread holds the next frame to that time or posts a retire-only call
    /// (ADR-0216); `projector.rs` and `interact.rs` use a one-shot timer.
    pub fn engine_may_starve(&self) -> bool;
}
```

- **Marks (ADR-0048).** `Mark { x, y, width, height, rgba }` (sRGB, straight alpha) in the same coordinates as `set_rect`. A container sublayer of the preview layer holds up to `MAX_MARKS` (32) solid-colour sublayers, made on first use and reused; `set_marks` changes frames, colours and `hidden` in one transaction without implicit animations, edges on the superlayer's device pixel grid (`contentsScale`); `set_rect` redraws them in the new place. Marks that are not finite or have a negative size are skipped. Marks hide, detach and drop with the layer.
- **Surfaces.** Single-plane `'RGBA'` IOSurfaces of the preview size, 4 bytes per pixel, created in `new`; the ring never grows. Each is aliased on the engine device as an `Rgba8UnormSrgb` render target owned by the publisher (no pool slots). `publish` draws one full-screen triangle that samples the linear `Rgba16Float` canvas bilinearly (any canvas size, scaled to the preview size), composites it over opaque black and writes it with sRGB encoding by the render target. One render pass, one submission, no copy, no CPU readback.
- **Transport.** A Mach service in the user's bootstrap namespace, named `org.rbs.preview.<pid>.<n>.<random>` (unique per publisher; the random part keeps a stale name from being registered by another process and mistaken for this engine), with a random 64-bit token from the system CSPRNG (`arc4random_buf`). The engine hands both to the UI through the control API (for the demo, on the command line). Surfaces cross the process boundary as Mach send rights (`IOSurfaceCreateMachPort`, `IOSurfaceLookupFromMachPort`); IOSurface global IDs (`kIOSurfaceIsGlobal`) are not used.
- **Messages.** Fixed-size, version 1, little structs of 32-bit words:
  - `SUBSCRIBE` (UI to the service port): version, token, and a send right to the UI's reply port. A wrong version or token is ignored. One UI at a time: a subscription is refused while another is alive, so surfaces a UI holds are never freed behind its back.
  - `SURFACES` (engine to UI): version, generation, width, height, count, then port descriptors: first a send right to a **session port** created for this subscription, then one copied send right per surface (the engine keeps its own; unused descriptors are null).
  - `FRAME` (engine to UI): generation, slot, sequence, timestamp in nanoseconds.
  - `RELEASE` (UI to the session port): generation, slot. Only the subscribed UI holds a send right to the session port, so no other process can release a surface. The engine accepts releases only there.
- **End of a subscription.** The engine asks the kernel for a no-senders notice on the session port. It arrives once the UI's send right is gone: the UI dropped its subscriber and every frame, or exited (also while it held every surface and no `FRAME` could be sent). A `FRAME` send that finds the UI's port dead ends it too. Either way the UI holds no surface any more, so every surface is free again. The UI learns that the engine is gone from a dead-name notice on the service port (`GpuError::Disconnected`).
- **Never block the render thread.** Every engine-side `mach_msg` call uses a zero timeout: in `tick`, at most ring size + 1 receives on the session port and 2 on the service port (so strangers flooding the service port cannot lengthen a tick), and the sends of `SURFACES` and `FRAME`. A `FRAME` that cannot be queued is dropped and its surface stays free (counted in `dropped`); since a UI holds at most one frame per surface, that needs a UI that stopped receiving. Queue limits are raised to `MACH_PORT_QLIMIT_MAX`, so releases (at most one per surface) cannot fill the session port. A send that times out has its rights returned by the kernel (pseudo-receive); they are destroyed at once, so no reference leaks.
- **Lifetime.** The engine writes a surface only when it is not pending and the UI does not hold it. A slot is held from its `FRAME` until the UI's `RELEASE`. The UI releases a frame by dropping `PreviewFrame`, which it does only after nothing in the UI reads the surface: for Slint, after a later frame's submission is done; for `PreviewLayer`, best effort, a retire time after the frame was replaced as the layer's contents and the change was flushed to the window server (Core Animation applies it at the next refresh, or the one after, and reports no completion; IOSurface use counts and `IOSurfaceIsInUse` do not track layer contents). The retire time is two refresh periods of the slowest display (default 34 ms). Too short a time can show one torn monitoring frame, never a memory hazard. At 60 fps the layer holds up to four surfaces, so a UI using it needs a ring of `surfaces_needed` (6). At 30 fps the same 34 ms hold needs 5 (`ring_needed`: two frames still retiring, plus the one shown, the one being written and the one in flight). A ring of 3 only covers a hold of zero (shown, in flight, being written), so it drops frames at both 30 and 60 fps. A smaller ring than `surfaces_needed` makes the engine drop frames, never deadlock. The UI process retains every IOSurface it looked up, so a crashed or slow engine never leaves the UI with a dangling surface; at worst it shows a stale image. IOSurfaces are reference counted across processes and survive until both sides drop them.
- **Colour.** The surface holds sRGB-encoded, opaque RGBA8 (`ColorSpace::SRGB`), the format the UI composites. The preview is for monitoring; the program output to encoders stays on the encoder export path.
- **Security.** Any process of the same user can look up the service; without the token it gets nothing, and without the session port it cannot release a surface. The token must reach the UI through the control API in the product; the demo passes it on the command line, where other processes of the same user can read it. The token is not a defence against a process that can already read the engine's memory or control API.
- **Namespace.** Engine and UI must share a bootstrap namespace (the same login session). An engine started over ssh or as a LaunchDaemon cannot be reached this way, and a sandboxed UI needs a mach-lookup exception (or an app-group name prefix). Handing a port over at spawn or through the control API is the fallback for those set-ups.
- **Installed but unused costs nothing (P13).** A publisher exists only while a preview output is Active. While nobody is subscribed, `publish` returns at once without GPU work and `tick` makes one non-blocking receive call. The UI side starts its receive thread only while a preview panel is visible.
- **Layer placement and overlap (ADR-0034).** The UI sets the layer's rectangle before every toolkit redraw (layout changes always redraw). The layer is above the toolkit's content: while toolkit content (menus, popups, toasts, dialogs) intersects the preview area, the UI hides the layer. Showing a frame costs one Core Animation transaction on the UI thread and no toolkit redraw.
- **Same device, other process.** IOSurfaces are not tied to a device. The UI aliases them on its own Metal device with the same `interop::metal` code as the importer. Unified memory only, as for the encoder export.

#### Windows backend (ADR-0036)

Same types and semantics as above; the differences:

```rust
// Engine side: as on macOS, without `surface_ids`.
impl PreviewSubscriber {
    pub fn adapter_luid(&self) -> u64;                   // the surfaces open only on this adapter
    pub fn surface_handle(&self, slot: usize) -> Option<u64>; // NT handle in this process, owned by the subscriber
    /// Opens every surface on the UI's D3D12 device (same LUID, else `WrongAdapter`) as
    /// `Rgba8Unorm` holding sRGB-encoded values, `TEXTURE_BINDING | RENDER_ATTACHMENT | COPY_SRC`.
    pub fn textures(&self, ctx: &GpuContext) -> Result<Vec<wgpu::Texture>, GpuError>;
}

pub struct LayerRect { pub x: f64, pub y: f64, pub width: f64, pub height: f64 } // physical pixels, top-left origin
pub const DEFAULT_RETIRE_POLL: Duration;  // 4 ms; defined on every platform without the feature (ADR-0159)

impl PreviewLayer {                       // not Send: the window's thread
    /// D3D11 device on the engine's adapter, the shared textures as composition swapchain
    /// buffers, a DirectComposition visual showing them. `Unsupported` without a
    /// composition swapchain (WARP) or in a remote desktop session (`SM_REMOTESESSION`: the factory claims support there but nothing shows): use `textures` instead.
    pub fn new(subscriber: &PreviewSubscriber) -> Result<PreviewLayer, GpuError>;
    pub fn surfaces(&self) -> usize;
    pub fn surfaces_needed(&self, frame_interval: Duration) -> usize; // shown + retiring + written + in flight; 5 at 30 and 60 fps
    /// Topmost composition target of the window, above the toolkit's swapchain.
    pub unsafe fn attach_to_hwnd(&mut self, hwnd: NonZeroIsize) -> Result<(), GpuError>;
    pub fn detach(&mut self, now: Timestamp);
    pub fn set_rect(&mut self, rect: LayerRect);   // aspect fit; no-op when unchanged
    pub fn set_hidden(&self, hidden: bool);
    pub fn set_marks(&mut self, marks: &[Mark]);    // as on macOS, physical pixels
    pub fn set_retire_poll(&mut self, poll: Duration);
    /// `SetBuffer` + `Present` of the frame's buffer; on failure the frame is kept for
    /// a retry (ADR-0161). Never waits or allocates.
    pub fn show(&mut self, frame: PreviewFrame, now: Timestamp);
    /// Presents a kept frame again, then gives back replaced frames whose buffer
    /// `IsAvailable`. Returns how many wait, the kept one included.
    pub fn retire(&mut self, now: Timestamp) -> usize;
    pub fn next_retire(&self) -> Option<Timestamp>; // last check + poll, while a frame waits
    pub fn retiring(&self) -> usize;
    pub fn present_failures(&self) -> u64;          // failed presents so far
    pub fn frames_not_presented(&self) -> u64;      // kept frames never shown
    pub fn lost(&self) -> bool;                     // presentation manager lost: recreate or fall back
}
```

- **Surfaces.** Committed `R8G8B8A8_UNORM` textures on the render device's D3D12 device, `D3D12_HEAP_FLAG_SHARED`, `ALLOW_RENDER_TARGET | ALLOW_SIMULTANEOUS_ACCESS`, one unnamed NT handle each. The preview pass encodes sRGB in the shader (`fs_preview_encode`), since flip-model and composition presentation take no sRGB formats; the bytes equal the macOS surfaces'. The render device must be D3D12 (`GpuContext` prefers D3D12 on Windows), else `new` returns `Unsupported`.
- **Transport.** A message-mode named pipe `\\.\pipe\org.rbs.preview.<pid>.<n>.<nonce>`: one instance, created with `FILE_FLAG_FIRST_PIPE_INSTANCE`, remote clients rejected, a protected DACL granting only the engine process's user and a medium mandatory label without read, write or execute up (`D:P(A;;GA;;;<user SID>)S:(ML;;NWNRNX;;;ME)`; the engine runs at medium integrity or above). Token from `BCryptGenRandom`. The UI opens it with identification-level impersonation and checks that the server's process id is the pid in the name.
- **Messages.** Little-endian 32-bit words, version 1: `SUBSCRIBE` (id, version, token: 4 words), `SURFACES` (id, version, generation, width, height, count, adapter LUID, then 8 handle values of 2 words: 24 words), `FRAME` (id, generation, slot, sequence, timestamp: 7 words), `RELEASE` (id, generation, slot: 3 words), and `ACCEPT` (UI to engine after `SURFACES`, id `0x52425005`, generation: 2 words). Ids as on macOS. The first message on a connection must be a valid `SUBSCRIBE`, else the engine disconnects. On `SUBSCRIBE` the engine duplicates every surface handle into the client process (`OpenProcess(PROCESS_DUP_HANDLE)` on the pid the pipe reports, `DuplicateHandle`) and sends `SURFACES`. The duplicates stay the engine's until `ACCEPT`: a UI that has not written `ACCEPT` never closes them, and the engine closes them in the UI process (`DUPLICATE_CLOSE_SOURCE`) only when the connection ends before `ACCEPT` on a decisive signal (the engine's read finds the UI's end closed, or `SURFACES` could not be sent); an engine-side end while offered (publisher dropped, unexpected message) leaves them to the client, a bounded leak until it exits. After `ACCEPT` the UI owns and closes them. Frames are sent only after `ACCEPT`. Undecodable or over-long messages (`ERROR_MORE_DATA`) are counted in `rejected` and do not end a subscription.
- **Never block the render thread.** The connect, one read and ring size + 2 writes are overlapped operations with their own boxed `OVERLAPPED`, buffer and event; completion is checked by reading `OVERLAPPED::Internal` and collected without waiting. At most ring size + 1 messages are read per tick. A `FRAME` without a free write buffer is dropped (`dropped`), its surface stays free.
- **End of a subscription.** The engine's read fails once the UI's end is closed (subscriber and every frame dropped, or the process exited, also while holding every surface), or a write finds the pipe closed: every surface is free and the next tick listens again. The UI's read fails once the engine is gone (`Disconnected`).
- **Lifetime with the layer.** A replaced frame is released when its presentation buffer reports `IsAvailable` (the desktop compositor no longer reads it): a completion signal, so no torn frame from early release. Checked on every `show` and, while a frame waits, at `next_retire`, timed by the main window's preview frame thread (`preview.rs`, ADR-0216) or, in `projector.rs` and `interact.rs`, a one-shot UI timer. `detach` removes the visual and waits for commit completion; the last shown frame is kept until a later `show` replaces it (it then retires by `IsAvailable`) or the layer is lost or dropped. A frame shown while not attached goes back at once, unpresented. After `attach` the visual is added only at the first `show`; since presentation and the commit are separate channels, the old, complete frame can appear for one compositor frame at worst. A lost presentation manager (its lost event, checked before every present) releases every frame at once; `lost()` tells the UI to recreate the layer or fall back. A failed `SetBuffer` or `Present` is not a loss (ADR-0161, superseding that clause of ADR-0036 decision 7): the picture already showing stays, the new frame is kept (`PresentRetry`, `share/present_retry.rs`) and presented again at each `retire`, which the main window's preview frame thread (`preview.rs`, ADR-0216) and the projector and interact windows' one-shot timers call at every `next_retire` while it waits, until it shows, a newer frame replaces it (the kept one then retires by `IsAvailable`, counted in `frames_not_presented`), or one second (`RETRY_FOR`) has passed since its first failure (it goes back unseen, counted). The layer remembers the slot of its last successful `SetBuffer`; a retiring frame on that slot (set, then given up or detached) may stay unavailable until another buffer is set, so `next_retire` does not poll for it and it is checked at the next `show`. So a still page's newest picture is not lost to one busy present. Callers: `rbs-app` `preview.rs`, `projector.rs`, `interact.rs`. Tests: `present_retry` unit tests (every platform); the layer itself needs Windows hardware. Dropping the layer waits for commit completion, then releases everything.
- **Fallback.** Without a composition swapchain the UI uses `textures` (ADR-0028 path); the toolkit must treat the `Rgba8Unorm` values as sRGB-encoded.
- **Marks (ADR-0048).** The target's root is a container visual: the picture visual, and above it an overlay visual made at the first `set_marks`. Each mark is a child visual of the overlay whose content is a shared 1 x 1 premultiplied `B8G8R8A8_UNORM` surface of its colour (filled once: `BeginDraw`, `ClearView` of the one pixel at the returned atlas offset, `EndDraw`; at most 8 colours kept), scaled to the mark's rectangle (edges on whole pixels) with nearest-neighbour sampling. Unused mark visuals are scaled to zero. At most `MAX_MARKS` (32) visuals; one `Commit` per call. A failure to make a visual or surface leaves marks out, never the picture.
- **Placement and overlap.** As on macOS, but in physical pixels (the toolkit's logical rectangle times its scale factor); the visual is in a topmost target, so the UI hides it while toolkit content overlaps the preview.
- **Several layers in one window.** A window has at most one topmost target, so every layer of the UI thread uses one DirectComposition device, made from the first layer's D3D11 device on the engine's adapter and kept while a layer holds it (a new one after its device is removed or for another adapter). Each window with an attached layer has one topmost target whose root holds each layer's own root (picture, tiles, marks) as a child: made at the first `attach_to_hwnd`, cleared and released when the last layer of the window detaches or drops. Hiding a layer (`set_hidden`, a cover that is not finite) removes its root from the window's root. Layers in one window must not overlap (studio mode's Program and Preview, ADR-0061, sit side by side). Each layer keeps its own D3D11 device, presentation manager and buffers, so a lost manager affects only its layer.

### Native import (interop)

Implements the importer side of [media-types.md, Native surfaces](../media-types.md#native-surfaces). Lives in `rbs_gpu::interop`, a marked low-level module (P11) with one submodule per backend, compiled only on its platform.

```rust
impl Importer {
    pub fn new() -> Importer;   // holds no GPU objects until the first import
    /// Takes a native frame by value and returns a `Texture` frame of the same format and time.
    pub fn import(&mut self, ctx: &GpuContext, pool: &mut TexturePool, frame: VideoFrame)
        -> Result<VideoFrame, GpuError>;
    /// Releases native leases whose reading GPU work has completed. Once per render tick.
    /// `now` is the engine's monotonic time (the tick's master-clock time).
    pub fn retire(&mut self, ctx: &GpuContext, pool: &mut TexturePool, now: Timestamp);
    /// Closes cached surfaces that no frame and no producer lease use. Call when a source stops.
    pub fn close_unused(&mut self, pool: &mut TexturePool);
}
```

Backend matrix (implemented rows in bold):

| Surface | Render backend | Sync accepted | Notes |
| --- | --- | --- | --- |
| **`D3dSharedHandle` (NT)** | **D3D12** | **`Ready`, `TimelineFence` (shared D3D11/D3D12 fence)** | `OpenSharedHandle`; the adapter LUID must match the render device |
| `D3d12Resource` | D3D12 | `Ready`, `TimelineFence` | same-process resource |
| `D3d11Texture` | none | none | not importable: the producer must share it with an NT handle |
| **`IoSurface`** | **Metal** | **`Ready`** | `newTextureWithDescriptor:iosurface:plane:`; IOSurfaces are not tied to a device, so there is no identity check. Single-plane `'BGRA'`, `'RGBA'` and `'RGhA'` (RGBA half float) surfaces; bi-planar 4:2:0 `'420v'`, `'420f'` (8-bit) and `'x420'`, `'xf20'` (10-bit, needs `gpu.p010`), one plane-pair slot each, per rule 6 |
| `MetalTexture` | Metal | `Ready` | `device_registry_id` must match |
| **`DmaBuf`** | **Vulkan** | **`Ready`, `SyncFile` (with `gpu.import.sync_file`)** | wgpu-hal `texture_from_dmabuf_fd` (`VK_EXT_external_memory_dma_buf` with `VK_EXT_image_drm_format_modifier`), capability `gpu.import.dmabuf`. Single plane, `AR24`/`XR24` (ARGB8888/XRGB8888) and `AB24`/`XB24` (ABGR8888/XBGR8888). For the X formats the source sets `Layer::opaque`, because their fourth byte is undefined. The importer duplicates the producer's fd; the cache key is the buffer's inode, not the fd number. The size comes from the frame's `VideoFormat`. Device identity is not checked: an incompatible modifier fails the import |

`GpuContext` reports what the importer accepts, for capture requests (`GpuImportTarget { device, sync }` of the capture port spec): the render adapter's identity (D3D LUID as `u64` = `HighPart << 32 | LowPart`, from `GpuContext::adapter_luid`; Metal registry id for `MetalTexture`) and the sync kinds in the table below. Producers create surfaces on that adapter.

Rules:

1. **Alias, do not copy.** A supported surface is wrapped zero-copy as a pool texture (`create_texture_from_hal`). A surface that cannot be aliased (unsupported format or backend) is an error (`GpuError::Unsupported`), not a silent CPU path; the source falls back to its `System` payload if it offers one.
2. **Open once.** Producers reuse a small ring of surfaces. Shared fences come from a process-wide producer pool and are never closed, so the fence cache needs no eviction. The importer caches opened surfaces and fences by handle value or object address (at most 64 entries per importer, enough for about ten capture sessions with rings of 5 plus resize spares) and reuses the pool slot of a cached surface, so steady-state import does not open handles or allocate. First sight of a surface opens it (allocates, counted in `GpuMetrics::surfaces_opened`). Entries unseen for 8 s of engine time (`SURFACE_IDLE`, whatever the tick rate) are closed by `retire`; when every entry is in use and a new surface arrives, the importer returns `GpuError::Unsupported` rather than stall. Following [capture-port.md](../capture-port.md), "Native surface rules": a producer keeps a handed-out surface's handle open for at least 10 s after its last reference, also after the session stops, and never closes shared fences. The 8 s idle limit therefore forgets a handle value before the OS can reuse it. The owner may also call `close_unused` when a source stops, to free the surfaces early. As a cheap extra guard, a cached entry that arrives with a frame size other than the one it was first seen with is treated as a different object and reopened.
3. **Keyed mutexes are not supported on D3D12** (D3D12 cannot acquire them). D3D producers use a shared timeline fence. The importer makes its queue wait for the fence value before the first submission that reads the surface. The sync kind is checked before a surface is opened.
4. **Sync files are waited on by the GPU.** For `SurfaceSync::SyncFile` the importer first checks the file with a zero-timeout `poll` (a sync file is readable once signalled); a signalled file needs no GPU work. Otherwise it duplicates the fd, imports the duplicate into a pooled binary semaphore (`vkImportSemaphoreFdKHR`, `SYNC_FD`, temporary import, so Vulkan owns and closes the duplicate) and stages a wait for all commands with wgpu-hal's `Queue::add_wait_semaphore`. The queue's next submission consumes the wait; on the render thread that is the render that reads the frame, so the reading batch itself waits on the fence. A later reader in another batch is ordered after it only through wgpu-hal's submission chaining, which relies on drivers ordering whole submissions; this is to be verified on hardware. While the fence is pending, the whole render queue waits (other canvases and encoder conversions too), the same trade-off as the D3D12 fence wait. `retire` moves consumed waits to a busy list and submits one empty batch to get an index to poll (completion tracking only); a wait that no submission consumed yet is staged again. A semaphore is reused once that index has completed; only the oldest busy one is polled. At most 16 waits (`MAX_SYNC_WAITS`) are in flight, after which the frame is rejected with `GpuError::Unsupported` rather than stall. The semaphores are created on the first pending sync file (P13) and destroyed when the importer is dropped, after a bounded wait; any the GPU may still use, or whose wait was never submitted, are leaked instead. The producer's own fd is never closed or kept. The CPU never waits on a sync file (P6). A sync file whose fence signalled with an error is treated as signalled. A negative fd is `GpuError::Import`: producers deliver `Ready` instead of Vulkan's "-1 means signalled" convention.
5. **Lease hand-off.** The native lease moves into the importer's record for the pool slot. `import` returns a `Texture` frame whose own pool lease keeps the slot alive for downstream consumers. The native lease is dropped by `retire` once the last queue submission that read the slot has completed (checked without blocking) and no pool lease on the slot remains, so the producer never reuses a surface the GPU may still read. On D3D12 and Vulkan, `retire` records one hand-back command buffer per tick for all such surfaces and submits it, and polls its submission index; on D3D12 it returns the texture to the `COMMON` state (wgpu `TextureUses::PRESENT`), which other APIs expect for shared resources (on Vulkan the same transition moves the image to `PRESENT_SRC_KHR`; whether a DMA-BUF hand-back needs it is to be checked on hardware). Metal has no resource states, so `retire` submits nothing: it registers one `Queue::on_submitted_work_done` callback per tick, which covers every submission so far, and the callback stores a generation number that `retire` compares after one non-blocking poll. That saves wgpu's command encoder and submit per tick (21 heap allocations per tick on Apple M4 Pro, ADR-0167 follow-up); the callback is one boxed closure.
6. **Formats.** BGRA8/RGBA8 (UNORM or sRGB) surfaces are aliased as the matching wgpu format; the colour space of the native frame's `VideoFormat` decides `Transfer` for the compositor. 4:2:0 surfaces are aliased plane by plane (Y' as `R8Unorm` / `R16Unorm`, CbCr as `Rg8Unorm` / `Rg16Unorm`) into one pool slot, a plane pair (`insert_external_planes`, pool invariant 11), still opened once and cached. That includes bi-planar IOSurfaces and D3D12 NV12 / P010 resources opened from an NT shared handle (`DXGI_FORMAT_NV12` / `DXGI_FORMAT_P010`; P010 needs `gpu.p010`). Each plane is its own wgpu texture over the same resource, with the D3D12 plane slice pinned, and both are only sampled, always together. wgpu-hal issues a whole-texture barrier with `ALL_SUBRESOURCES` whatever the plane slice, so on D3D12 only the Y' wrapper transitions (it starts in `COMMON` and the hand-back returns only it); the CbCr wrapper is tracked as `RESOURCE` from the start and never transitions. Two transitioning wrappers made each barrier twice, the second with a stale before-state (debug-layer error #527, SC-PC 2026-11-21). Since perf audit R-11 step b (2026-11-18) nothing is decoded on import: `import` returns a frame of that slot with the frame's own `Nv12` / `P010` pixel format and `ColorSpace` (its range wins over the fourcc's), and the compositor samples it as it is; RGB consumers decode on demand (`YuvToRgb`). The frame references the surface's slot like a BGRA surface's, so `retire` hands the producer's lease back only once no frame holds the slot and the hand-back transition (which covers both planes) has completed. A producer therefore gets a 4:2:0 surface back one picture later than with the per-import decode (while the source's output slot shows it, and while a paused media picture keeps its share); producers' rings (WGC 5, camera pixel-buffer pools, the media picture ring) already allow for that, as they do for BGRA. A frame whose `ColorSpace` cannot be decoded (`check_color`) is rejected before anything is opened. A surface whose bit depth does not match the frame's `pixel_format` (`Nv12` for 8-bit, `P010` for 10-bit) is `GpuError::Unsupported`. The surface's range fourcc is not checked against the frame's `ColorSpace`, which wins. Multi-plane DMA-BUFs (`NV12`, `P010` fourccs) are a follow-up; wgpu-hal's DMA-BUF import takes one plane.
7. **Same adapter only.** A surface from another adapter (LUID or registry id mismatch) is `GpuError::WrongAdapter`; cross-adapter copies are out of scope.

Conformance (per backend, on CI where the platform allows; WARP on Windows, the runner's Metal device on macOS; DMA-BUF only on Linux machines with a hardware Vulkan driver and `/dev/udmabuf`, since lavapipe has no DMA-BUF import, with `RBS_REQUIRE_DMABUF` to make it mandatory): a producer-side test creates a shared texture (and fence where the backend uses one), fills it, signals; the importer aliases it; the compositor renders it; readback matches; the native lease is released only after `retire` follows GPU completion; a second frame on the same surface opens nothing new (`surfaces_opened` unchanged). Sync files (same machines, with `gpu.import.sync_file`): a signalled sync file exported from the udmabuf (`DMA_BUF_IOCTL_EXPORT_SYNC_FILE`, Linux 6.0+) is accepted and renders; where `sw_sync` is available (debugfs, `CONFIG_SW_SYNC`, root), the render submitted after a pending sync file has not completed 200 ms later and completes with the right pixels once the timeline is signalled. Without the capability, `SyncFile` is `GpuError::Unsupported`. CI's lavapipe has neither extension, so CI checks only the rejections; the HAL device path, the semaphore wait and its retirement run only on hardware.
