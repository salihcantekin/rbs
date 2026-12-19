# Spec: Video capture port

- Status: Draft
- Owner crate(s): `rbs-capture` (port), adapters `rbs-capture-*`
- Related ADRs: [0003](../adr/0003-ports-and-adapters.md), [0004](../adr/0004-single-master-clock.md), [0005](../adr/0005-gpu-compositing-with-wgpu.md), [0013](../adr/0013-zero-cost-when-unused.md), [0018](../adr/0018-media-frame-representation.md)
- Related specs: [backend-ports.md](backend-ports.md), [media-types.md](media-types.md), [media-graph.md](media-graph.md)

## Purpose

The port through which RBS gets video from the operating system: displays (screens), windows and cameras. Every OS capture API (Windows Graphics Capture, DXGI desktop duplication, Media Foundation, ScreenCaptureKit, AVFoundation, the PipeWire screen-cast portal, X11, V4L2) is an adapter behind this one contract, so adapters can be added, replaced and chosen at runtime by capability.

## Scope

In scope:

- Discovering capture targets (displays, windows, cameras), or asking the system picker for one where the OS does not allow listing, and the permission state for each kind.
- Opening a capture session on one target, starting, stopping and reconfiguring it, and pulling frames from it.
- Frame hand-off: master-clock timestamps, sequence numbers, GPU-resident frames by native handle on the consumer's device, CPU frames as a fallback.
- Errors, capability keys and the conformance suite every capture adapter passes.

Out of scope:

- Audio input and application or system audio loopback: `rbs-audio-io` port ([audio-io-port.md](audio-io-port.md)).
- Importing native GPU surfaces into `wgpu` textures: `rbs-gpu` (ADR-0005). Capture adapters never depend on `wgpu`.
- Compressed camera modes (MJPEG, H.264). Most USB webcams deliver 1080p30 and above only compressed, so this limits early cameras to their uncompressed modes (typically up to 720p30, or 1080p at low rates over USB 2). They will be added in a later minor version as compressed `CameraMode`s delivered as packets to a decoder node through the codec port; the cost is one decode per camera frame, on the GPU where the platform allows.
- Media files, browser sources, remote guests: separate source node types, not OS capture.
- Device hot-plug watching: one shared watcher owned by the registry (ADR-0013 rule 2). The port only offers `enumerate` on demand.
- Cropping (including region capture), scaling and colour conversion: compositor and filters. ADR-0058 keeps it so; a capture request region is a later minor version with its own ADR if a measurement shows the whole surface costs too much.

## Contract

Media types (`VideoFormat`, `PixelFormat`, `ColorSpace`, `Size`, `MemoryKind`, `VideoFrame`, `SystemFrame`, `NativeSurface`, `SurfaceSync`, `Lease`, `LeaseOwner`) come from `rbs_core::media`, and `FrameRate`, `Cadence`, `DriftEstimator` and `ClockMapping` from `rbs_core::timing` and `rbs_core::time` ([media-types.md](media-types.md)). This port does not define its own copies. The Rust types in `rbs_capture` are the source of truth; the signatures below are kept in sync with them.

### Targets and permissions

```rust
#[non_exhaustive] pub enum TargetKind { Display, Window, Camera, Application }
// Application (ADR-0212): the windows of one application on one display, with its menus
// and pop-ups, other applications left out, at the display's size.

/// Opaque, adapter-defined id. Stable for the lifetime of the target; for displays
/// and cameras also across restarts where the OS allows it, because scenes store it.
/// Exception: ids carrying a single-use restore token change after every start, and
/// the session names the new one (`CaptureSession::target_to_store`).
/// Ids returned by `pick` carry the OS restore token (PipeWire portal restore token,
/// macOS content filter archive), so `open` can reuse them without a new prompt.
pub struct TargetId(String);

#[non_exhaustive]
pub struct CaptureTarget { pub id, pub kind, pub name: String,
    pub size: Option<(u32, u32)>, pub modes: Vec<CameraMode>,
    pub app: Option<String>,
    pub scale: Option<DisplayScale>,
    pub related: Option<RelatedDevice>,
    pub work_rect: Option<WorkRect>,
    pub presence: Option<Presence>,     // ADR-0212: where a window or application is at enumerate
    pub display: Option<TargetId> }     // ADR-0212: the display an application target's picture is from
    // + new / with_size / with_scale / with_modes / with_app / with_related / with_work_rect
    //   / with_presence / with_display

/// Where a listed window or application is when `enumerate` ran (ADR-0212): a snapshot,
/// `None` when the adapter cannot tell. The picker shows a badge for the last two and the
/// host prefers a single `Shown` match when it matches by hints; nothing else branches
/// on it. Control API symbols `shown`, `full_screen`, `not_shown` (`as_str`).
#[non_exhaustive] #[derive(Copy, Eq)]
pub enum Presence { Shown, FullScreenElsewhere, NotShown }

/// A display work area in the same pixels as `CaptureTarget::size` (ADR-0104; minor
/// additive field). Origin is the top-left of the framebuffer. `None` for windows,
/// cameras, the PipeWire portal, ScreenCaptureKit in this version, and any adapter
/// that did not read one. Windows Graphics Capture fills it from `rcWork` versus
/// `rcMonitor`, scaled into the framebuffer when those rectangles are not already
/// in capture pixels (`work_rect_in_framebuffer`). "Reset to system" is a no-op
/// when this is `None`.
#[non_exhaustive]
pub struct WorkRect { pub x: u32, pub y: u32, pub width: u32, pub height: u32 }

/// OS pixels per logical point of a display (ADR-0102 decision 8). Windows:
/// effective DPI over 96 (`from_dpi`, scale = dpi / 96). macOS: framebuffer width
/// over the point width (`from_pixels_per_point`). `None` when the adapter did not
/// read it. Hosts show [`DisplayScale::percent`] on the main-display canvas row.
/// They must not multiply `size` by the scale. `choose_framebuffer` picks the size:
/// the pixel mode (`EnumDisplaySettings` / `CGDisplayMode`) when it was read,
/// otherwise the monitor rectangle, and never a size scaled by the percent.
/// On macOS the startup reading of the main display's framebuffer and point width
/// uses Core Graphics and does not open shareable content.
#[derive(Copy, Eq)] pub struct DisplayScale; // from_dpi / from_pixels_per_point / percent
pub struct DisplayReading { pub monitor: Option<(u32, u32)>, pub mode: Option<(u32, u32)>, pub scale: Option<DisplayScale> }
pub struct FramebufferChoice { pub width, pub height, pub percent: Option<u32> } // label()
pub fn choose_framebuffer(reading: DisplayReading) -> Option<FramebufferChoice>;

/// ADR-0096 decision 5. Opaque id of a device of another kind that belongs with a target
/// (a camera's built-in microphone). `#[non_exhaustive]`, additive.
#[non_exhaustive] pub enum RelatedKind { Audio }
#[non_exhaustive] pub struct RelatedDevice { pub kind: RelatedKind, pub id: String }
// The id is adapter-defined and opaque: hosts pass it to the audio adapter of the same
// platform, never parse it and never branch on vendor or model names (P3). If the audio
// adapter cannot resolve it, no suggestion is shown. Lookup runs only while the Add source
// dialog is open (P13). `None` is always valid.

// `app` is a display-grade label for the application that owns a window, when the OS
// tells it. Hosts group and label targets with it ("Same application", ADR-0077) and may
// compare two values for equality (case-insensitive), but it is not an identity: it is not
// unique across installs, not a process id, and differs by platform (ScreenCaptureKit: the
// localised application name; WGC: the executable file name without extension, so UWP
// windows share "ApplicationFrameHost"). Hosts never branch on its value (P3), never match
// it across platforms, and it is UI-only: it is not part of the control API and is not
// logged. Added in 1.x as a compatible field of a `#[non_exhaustive]` struct.

#[non_exhaustive]
pub struct CameraMode { pub width, pub height, pub pixel_format,
    pub min_frame_rate: FrameRate, pub max_frame_rate: FrameRate } // + fixed / ranged

#[non_exhaustive] pub enum Permission { Granted, Denied, NotDetermined, Restricted, Unknown }
// Restricted: the OS or an administrator forbids it and the user cannot change it.
// Unknown: the OS has a permission but no way to read it before use. Both ADR-0141.
```

### Factory

```rust
pub trait CaptureFactory: AdapterFactory {
    /// Targets of `kind` available now. Not real-time; up to 100 ms. Never prompts:
    /// returns PermissionNotDetermined / PermissionDenied instead. Unsupported for
    /// kinds only offered through `pick`. Keeps no resources afterwards.
    fn enumerate(&self, kind: TargetKind) -> Result<Vec<CaptureTarget>, CaptureError>;

    /// A session in Standby. Never prompts and never activates the device (a camera's
    /// light stays off): no threads, OS streams, device handles or GPU resources
    /// until `start`. Negotiates the format from what enumerate/pick reported.
    fn open(&self, request: &CaptureRequest) -> Result<Box<dyn CaptureSession>, CaptureError>;

    /// Shows the OS picker and blocks until the user chooses (control thread only).
    /// Cancel returns Cancelled (not a permission denial). Default: Unsupported.
    fn pick(&self, kind: TargetKind) -> Result<CaptureTarget, CaptureError>;

    /// Current permission state; fast, never prompts. Default: Granted.
    fn permission(&self, kind: TargetKind) -> Permission;

    /// Shows the OS permission prompt if not determined and the adapter declares the
    /// kind's `.prompt` capability; blocks. Any thread that is neither the UI thread
    /// nor a real-time thread (ADR-0141).
    fn request_permission(&self, kind: TargetKind) -> Result<Permission, CaptureError>;

    /// One small sRGB RGBA8 picture of a target for a browsing list (ADR-0077; a
    /// minor version of the port, additive). Scaled to fit in min(max, THUMBNAIL_MAX
    /// = 192 x 108), aspect kept, never upscaled, at least 1 x 1; empty `max` ->
    /// FormatUnsupported. Needs no session: grabs one frame and releases everything
    /// before returning. Never prompts. Returns within ~1 s (~3 s for an adapter's
    /// first grab in a process, where its section says so) or a recoverable Backend
    /// error; the host cannot cancel, it abandons the call. Any non-real-time thread,
    /// concurrent calls and open sessions allowed. No user-visible side effect (no
    /// prompt, capture border, indicator or camera light); an adapter that cannot
    /// avoid one, and every camera or microphone, returns Unsupported (also the
    /// default). TargetNotFound if gone. No target names or pixels in logs.
    fn thumbnail(&self, target: &TargetId, max: Size) -> Result<Thumbnail, CaptureError>;

    /// One sRGB RGBA8 picture for the source Region section (ADR-0103 decision 4).
    /// Not `thumbnail`: the long side is at most `REGION_GRAB_LONG` (960), and
    /// `THUMBNAIL_MAX` is not raised. Scaled to fit in a square of
    /// `min(max_long, 960)`, aspect kept, never upscaled. Empty `max_long` ->
    /// FormatUnsupported. Same privacy and no-session rules as `thumbnail`. The
    /// host keeps one grab in flight and drops it when the section closes. Default
    /// and cameras: Unsupported; on Unsupported the host shows one frame of the
    /// running source from the studio instead (ADR-0176). The test adapter
    /// implements it for displays and windows.
    fn region_grab(&self, target: &TargetId, max_long: u32) -> Result<RegionGrab, CaptureError>;

    /// `region_grab` of a target the OS does not draw now (a full-screen window or
    /// application on a desktop that is not shown, ADR-0212, owner decision
    /// 2026-12-03): brings the target's application forward so the OS shows its
    /// desktop, waits for a picture, grabs it and brings this application forward
    /// again. The user sees the switch, so a host calls it only on the user's request
    /// ("Show it and take a picture" in Source settings › Visible area). Declared per
    /// kind by `capture.region_grab.show`; default `Unsupported`. Blocks up to a few
    /// seconds; any thread that is neither the UI thread nor real-time. Never prompts;
    /// nothing is kept. No picture while shown, or the OS refusing to bring the app
    /// forward, is a recoverable `Backend` error, never an empty picture. The host
    /// runs one at a time and lists the target's `presence` for Source settings on the
    /// grab worker, never on the control thread. The test adapter implements it for
    /// windows and applications and counts the calls.
    fn region_grab_shown(&self, target: &TargetId, max_long: u32) -> Result<RegionGrab, CaptureError>;

    /// Tells the host when a missing target may be back (ADR-0212, ADR-0264), so it can
    /// reload a source without polling of its own. Declared per kind by
    /// `capture.target.return_event`; default `Unsupported`. `wake` fires when the target
    /// goes from absent to present (an application starts, a camera is plugged in again)
    /// and once at registration when it is present already; never again while it stays
    /// present. An adapter may register a well-formed id that is absent now (the watch
    /// then never fires if the target never comes back), and answers `TargetNotFound`
    /// only for an id it cannot parse. An adapter may need the host's main run loop to
    /// deliver its wake; its adapter notes say so. It runs on an adapter thread, must not
    /// block, and may fire more than once over the watch's life. Dropping the
    /// `ReturnWatch` unregisters; no call to `wake` starts after the drop returns.
    /// Threads or OS handles for it exist only while a watch is held (P13). Never
    /// prompts; any non-real-time thread.
    fn watch_return(&self, target: &TargetId, wake: ReturnWake) -> Result<ReturnWatch, CaptureError>;
}

pub type ReturnWake = Arc<dyn Fn() + Send + Sync>;
pub struct ReturnWatch;   // new(stop: impl FnOnce() + Send): the drop runs `stop`, which waits until no wake runs

#[non_exhaustive]
pub struct CaptureRequest {
    pub target: TargetId,
    pub pixel_formats: Vec<PixelFormat>,   // best first; first natively deliverable wins
    pub memory: Vec<MemoryKind>,           // best first; same rule
    pub gpu: Option<GpuImportTarget>,      // required for any GPU memory kind
    pub frame_rate: Option<FrameRate>,     // displays/windows: upper bound; cameras: clamped to the mode range
    pub size: Option<Size>,                // cameras only
    pub cursor: bool,
    pub clock: Arc<dyn Clock>,             // master clock (ADR-0004)
    pub mapping: Option<MappingSwitch>,    // host's switch for the picture mapping (ADR-0165); None by default
    pub color_matrix: Option<MatrixCoefficients>, // user's matrix for Y'CbCr camera frames (ADR-0175); None: Automatic
    pub color_range: Option<ColorRange>,  // user's range for Y'CbCr camera frames (ADR-0175); None: Automatic
    pub options: CaptureOptions,           // picture options of displays and applications (ADR-0212)
}   // + new / with_* builders (with_mapping, with_options)

/// ADR-0212. `None` keeps the adapter's default. An adapter honours an option only for
/// the kinds it declares in the option's capability and ignores it otherwise: `open`
/// never refuses a request over an option (a scene saved on a newer OS still opens).
/// Changing an option replaces the session, like a target change.
#[non_exhaustive] #[derive(Default)]
pub struct CaptureOptions {
    pub menu_bar: Option<bool>,        // the system menu bar; it belongs to the frontmost app
    pub window_shadows: Option<bool>,  // window shadows
}   // + new(menu_bar, window_shadows)

/// Where native frames are imported; filled in by rbs-gpu (P4).
#[non_exhaustive]
pub struct GpuImportTarget {
    pub device: GpuDeviceId,               // Luid | Uuid | DrmRenderNode { major, minor } | MetalRegistryId
    pub dmabuf_modifiers: Vec<(u32, u64)>, // accepted (fourcc, modifier); empty = linear only
    pub sync: Vec<SyncKind>,               // Ready | KeyedMutex | TimelineFence | SyncFile, best first
}
```

Zero-copy negotiation: a GPU memory kind is only delivered when the adapter can produce surfaces the device in `gpu` can open directly (same adapter LUID, same DRM device, an accepted modifier, an accepted sync primitive). Otherwise that memory kind is skipped in the request order, and if nothing is left `open` returns `FormatUnsupported`. On Windows Graphics Capture this means creating the frame pool on a D3D11 device of the same adapter and handing out NT shared handles with a shared timeline fence (D3D12 importers cannot acquire keyed mutexes, see gpu-compositor.md, Native import); on PipeWire it means offering exactly the importer's modifiers in the stream negotiation.

Native surface rules for producers:

- **LUID encoding.** `GpuDeviceId::Luid` holds the eight bytes of the Windows `LUID` struct in memory order (`LowPart` then `HighPart`, both little-endian). The `adapter_luid: u64` of a `NativeSurface` is the same bytes read as a little-endian integer, that is `(HighPart as u32 as u64) << 32 | LowPart as u64`, the value `rbs_gpu::GpuContext::adapter_luid` reports.
- **Handle values.** Importers cache opened surfaces and fences by handle value, so a producer must not let a value it handed out name another object while an importer may still cache it. A surface whose handle was handed out in a frame stays open while any frame references it and for at least 10 s after the last reference ends (importers forget an idle cached handle within 8 s, whatever their tick rate), including after `stop` and after the session is dropped; the release happens off the render thread. A fence is never closed while the process runs; sessions reuse pooled fences and keep signalling increasing values, so a cached fence stays correct. Surfaces never handed out may be released at once. The importer also reopens a cached surface delivered with a different frame size and closes unused cached surfaces when a source stops (`Importer::close_unused`).
- **Surface budget.** Each session hands out at most `capture.frames.in_flight + 2` surfaces at a time (Windows Graphics Capture: 5), plus replaced surfaces during a resize. A resize that would keep more than 512 MiB of replaced surfaces waiting drops frames instead of allocating.

`Thumbnail` is an owned picture with private fields: `Thumbnail::new(width, height, rgba) -> Option<_>` checks a non-zero size inside `THUMBNAIL_MAX` (a `Size`, 192 x 108, about 80 KiB) and that `rgba` holds `width * height * 4` bytes; `width()`, `height()`, `rgba()` and `into_rgba()` read it. A bounded exception to P4: one picture on request, never on the frame path.

### Session

```rust
pub trait CaptureSession: Send {
    fn format(&self) -> VideoFormat;                       // changes only on resize (invariant 6)
    fn start(&mut self) -> Result<(), CaptureError>;       // Standby -> Active, may block up to 500 ms; no-op when Active
    fn stop(&mut self);                                    // Active -> Standby, idempotent
    fn latest_frame(&mut self) -> Result<Option<VideoFrame>, CaptureError>; // REAL-TIME
    fn frame_for_tick(&mut self, tick: Timestamp) -> Result<Option<VideoFrame>, CaptureError>; // REAL-TIME; default latest_frame (ADR-0265)
    fn stats(&self) -> CaptureStats;                       // delivered, dropped, cpu_copied
    fn reconfigure(&mut self, change: CaptureChange) -> Result<(), CaptureError>; // Cursor | FrameRate; default Unsupported
    fn target_to_store(&self) -> Option<TargetId>;         // id to store from now on; default None
    fn latest_mapping(&self) -> Option<PictureMapping>;    // REAL-TIME; mapping of the newest frame; default None
}
```

Dropping a session releases everything it holds, including what `start` acquired.

`CaptureStats` is non-exhaustive; adapters start from `CaptureStats::default()`.

`target_to_store` exists because some restore tokens are single use: the PipeWire screen-cast portal invalidates the token it restored and hands out a new one at every `start`. Contract:

- The host reads it after every successful `start` (on a control thread; not real-time). `Some(id)` is the id carrying the newest token of the same choice (for every session on that choice, also one started earlier); the host replaces the id it stores (in the scene) with it, otherwise the next run would show the picker again. `open(id)` succeeds for it; the conformance suite checks this.
- `None` means the opened id stays valid. After `start` returned `TargetNotFound`, nothing restores the choice any more and the user picks again.
- Within one process the adapter keeps accepting every id that ever named the choice, so sessions opened from an older stored id keep working until the process ends.
- Adapters whose ids never change keep the default `None`. Adding the method with a default is a minor version.
- Cost: a scene that stores such ids is rewritten after starts (a dirty project). The alternative, a stable id with the token kept by the adapter, needs adapter-owned persistence, which the port does not have. No host calls the method yet; wiring it into the scene binder is open.

### Picture mapping

ADR-0165 decision 5. A pointer filter turns a desktop point from the input port into a pixel of the captured picture with the mapping of the frame it draws on. Types in `rbs_capture` (`mapping.rs`):

```rust
#[non_exhaustive] pub enum Cover { Unknown, Clear, Covered }

#[non_exhaustive] #[derive(Clone, Copy)]
pub struct PictureMapping {
    pub frame_time: Timestamp,   // the VideoFrame timestamp this mapping belongs to
    pub origin: [f64; 2],        // desktop point of the picture's top-left pixel corner
    pub scale: [f64; 2],         // picture pixels per desktop unit
    pub picture: Size,           // the picture's size in pixels
    pub cover: Cover,            // window captures: the covered test at the adapter's last check
}   // new(frame_time, origin, scale, picture), with_cover, to_picture(desktop) -> [f64; 2], contains(desktop)

#[derive(Clone)] pub struct MappingSwitch;   // new, is_on, set(bool), register(callback) -> MappingRegistration
pub struct MappingRegistration;               // Drop unregisters

#[derive(Clone, Default)] pub struct MappingCell;   // new, publish(Option<PictureMapping>), get() -> Option<PictureMapping>, generation() -> u64
```

Desktop units are the input port's (Windows physical pixels of the virtual screen, macOS global points); `picture = (desktop - origin) * scale`. ADR-0165 names the window frame and the buffer placement (offset and fit scaling inside the output buffer) as parts of the mapping; both are affine, so the adapter folds them into `origin` and `scale` and the type needs no field for them.

Rules:

1. **Opt-in.** The host owns one `MappingSwitch` per source entry, kept across reopened sessions, and passes it with `CaptureRequest::with_mapping`. It sets it on the control thread to "any pointer filter of this source is scheduled". Off by default: an adapter does no mapping work (no thread, no OS query, no window event hook) while it is off or missing (P13).
2. **Registration.** A session whose adapter declares `capture.mapping` for the target's kind registers one callback on the switch on the control path (`start`), and holds the returned `MappingRegistration` until `stop` or drop. `register` calls the callback once with the current state under the switch's lock, and `set` calls it on each change under the same lock, so no flip is lost between reading the state and registering; the callback starts or stops the adapter's mapping thread there (starting is a spawn, or a signal to a thread that runs; never a join or a wait). A later registration replaces an earlier one; dropping an old registration never removes a newer one. The callback runs under the switch's lock, so it only signals (stores an atomic, unparks or posts to the mapping thread): it never joins a thread, never waits on a lock the adapter holds while it drops a registration, never calls back into the switch and never panics, and it holds only weak references to adapter state. The adapter joins its mapping thread itself, after dropping the registration. A registration that replaces another first calls the old callback with `false`. `stop` and drop end all mapping work, whatever the switch's state.
3. **Real-time read.** `latest_mapping` follows the `latest_frame` rules below (no allocation, lock, wait, I/O or logging). It returns the mapping of the newest frame `latest_frame` returned, with that frame's `timestamp` as `frame_time`, so a reader can tell when the two do not match; `None` while the switch is off, before the first mapped frame (an adapter that starts its mapping work when the switch turns on maps within 10 frames; the conformance check allows that), after `stop`, and for kinds outside `capture.mapping` (the default method).
4. **Covered test.** `cover` answers for the pointer position at the adapter's last check, not for each click, and not for the frame: `latest_mapping` returns the newest frame's origin and scale with the newest covered test (one atomic the mapping thread writes), because WGC and ScreenCaptureKit send no frame while a window's content stands still and the pointer still moves over it (the capture source node publishes it again on such ticks, io-nodes spec) (macOS: the existing 50 ms window-list poll; Windows: a 50 ms `GetCursorPos` poll that skips while the pointer stands still, plus `EVENT_OBJECT_LOCATIONCHANGE` and `EVENT_SYSTEM_FOREGROUND` for the target). Displays report `Unknown`.
5. **DPI (Windows).** Monitor rectangles and window frames are read per-monitor DPI aware v2, the same as the input adapter's thread, so the two coordinate sets match.
6. **Lending.** The host's source entry also owns one `MappingCell`, kept across rebuilt capture nodes. The capture source node publishes `latest_mapping` into it after each new frame while the switch is on, publishes `None` once when the switch goes off and on `release` (only while the cell still holds its own last mapping, so a released node never clears its replacement's), and never writes it without a switch ([io-nodes spec](io-nodes.md#capture-source-node)). The source's pointer filters read it with `get`; a `None` from a read that lost to a publish means "keep the last mapping", not "hide the effect". A source entry replaced by the binder (changed settings) hands its mapping to the replacement, so the switch's state and the cell survive the rebuild. `generation` is the publish count (it moves on every publish, the frame-less republish too), so a cold reader such as the cursor track tells a scheduled source whose content stands still from a stopped one (ADR-0247 decision 6). Both are lock-free and real-time: a sequence number written before and after each publish; a read that sees a publish in progress tries again at most 4 times and then reports `None` for that read; a publish that finds another publish in progress is skipped, so two writers (an old node and its replacement) never tear it. Measured (cloud container, `cargo bench -p rbs-capture --bench mapping`, 2026-11-21): the switch check 0.6 ns, `publish` 10 ns, `get` 8 ns.

Implementation status: the types, the trait method, the cell, the conformance check and the reference adapter (display at `DISPLAY_ORIGIN` left of the primary, window at `WINDOW_ORIGIN`, scale 1, the window `Clear`). ScreenCaptureKit declares `capture.mapping` for displays and windows (see its adapter notes; conformance and device tests passed on a Mac, 2026-11-22). Windows Graphics Capture does not declare it yet (a later PR, built and checked on a device).

`latest_frame` rules (real-time, called by the render thread on every tick):

- No allocation, no freeing, no blocking, no I/O, no logging, no locks of any kind. The hand-off from the adapter's capture thread or OS callback is lock-free, for example an atomic latest-slot swap over a pre-allocated slot ring.
- It returns the newest frame received since the previous call. Frames it replaced are counted in `dropped`; their OS objects (WGC `Direct3D11CaptureFrame`, `CVPixelBuffer`, PipeWire buffers) are released by the producer's own thread, never inside this call.
- `LeaseOwner::release` on a capture surface does not free either; it marks the slot free. When `stop` finds frames still held, the adapter keeps their slot ring alive until it is started again or dropped (the reference adapter) or until a thread of its own releases it once no frame references it (hardware adapters, see the native surface rules), so dropping the last held frame on the render thread never frees the ring there. A ring still referenced when the session is dropped must not be freed by the last lease on the render thread: hardware adapters hand it to their own thread; the reference adapter accepts that cost because it only runs in tests. The engine drops sessions on a background thread (media graph spec, live editing).
- Native frames have exactly one consumer, the `rbs-gpu` importer, which releases the lease only after its GPU work on the surface has completed.

`frame_for_tick` rules ([ADR-0265](../adr/0265-camera-frames-are-chosen-by-timestamp-on-the-render-tick.md), real-time like `latest_frame`, called by the capture source node with its tick time):

- It returns the frame to show at render tick `tick`: the newest waiting frame whose paced time is at or before `tick` minus the learned delay. Older waiting frames are released and counted in `dropped`; newer ones wait for a later tick. `None` keeps the last frame. When no frame is due and the next claim would take the oldest waiting frame back (the ring holds its pending limit, or no slot is free), the oldest is returned, so the picture never stalls.
- The default implementation returns `latest_frame`. Adapters that pace: Media Foundation, AVFoundation and PipeWire camera nodes (not its portal casts), each through its consumer's `next_due` and a ring with `PACED_PENDING_LIMIT` (3 waiting frames; the ring has `paced_ring_slots(in_flight)` = 7 slots: the consumer's 3 in-flight frames, 3 waiting, 1 being filled, so a consumer holding its in-flight frames still leaves room to wait). Screen, window and application adapters (Windows Graphics Capture, ScreenCaptureKit) keep the default (ADR-0265 decision 6).
- The pacing is `rbs_capture::handoff::FramePacing`, held by the consumer: paced time from an alpha-beta tracker of the timestamps (phase gain 1/8, period gain 1/128, the first 16 frames' mean interval as the first period; a gap of whole periods advances the track, more than half a period off or a gap over 8 periods restarts it); a delay that starts at 0 per session, with the target `second largest lateness of the last 32 to 64 frames (two blocks of 32, kept in constant time) + 2 ms` (lateness = `previous tick - paced time` of a frame first seen at a tick, 0 when on time), capped at `(pending limit - 1)` periods and 100 ms, reached at once when higher and by 1/512 of the gap per frame when lower; and a hysteresis of an eighth of the shortest tick interval seen around the deadline, so timestamp noise cannot move a frame between two ticks. A frame's own `timestamp` is unchanged. Pacing helps only while the timestamp-to-arrival latency stays under the cap; `FramePacing::capped` counts frames above it and `max_delay` keeps the session's largest delay, and Media Foundation logs both at stop (`camera pacing (...)`, Info).
- Invariants 2 to 4 and 6 to 10 hold for `frame_for_tick` as for `latest_frame`; invariant 5 ("latest wins") applies to `latest_frame` only. The suite checks them through `frame_for_tick` with `Options::paced_reads` (the camera adapters' conformance tests, on devices; the synthetic adapter's `conformance_paced` covers only the default method), and checks invariant 5 through `latest_frame` either way.

### Invariants

Each is checked by the conformance suite, with the hook it needs in brackets. Without the hook the check is skipped and reported; with `strict` (hardware runners) a skip fails the run.

1. **Zero cost before start.** A factory and an opened but not started session own no threads, OS capture streams, device handles or GPU resources (P13). [`resources`] Exception, recorded for the owner: a PipeWire portal pick without a restore token keeps its started cast in the factory until a session starts it: at most four, each closed at the factory's first portal call more than 60 s after the pick, or when the factory is dropped (see the portal notes). Not yet accepted by the owner.
2. **Master time, at capture.** Every frame's timestamp is the capture instant in master time, converted at the edge from the OS timestamp (QPC / `SystemRelativeTime`, `mach_absolute_time` / host time, `CLOCK_MONOTONIC`, V4L2 buffer time) with a `DriftEstimator` fed by `(OS time, clock.now())` pairs taken back to back, and its `ClockMapping`. Timestamps are clamped with `min(mapped, now)`, then kept monotonic (`max(previous + 1 ns, clamped)`). When the previous stamp is already `now`, the floor wins and the next stamp is `now + 1 ns`. Stamping at delivery time instead of capture time is a bug even though the suite cannot always tell; the reference adapter has its own offset and drifting clock domain and a unit test that bounds the conversion error. Adapters do not paste this conversion. One function, the video counterpart of the audio `EdgeClock`, observes, maps, clamps to now and applies the 1 ns floor. Skew rejection is that function's policy, not an adapter's. A new adapter calls it. ScreenCaptureKit and Windows Graphics Capture call `rbs_capture::edge::EdgeClock`, and AVFoundation, Media Foundation, and PipeWire still keep their own copies because they reject or age-filter a skew. Until then they keep the steps above and do not add a second skew rule. The video counterpart is `rbs_capture::edge::EdgeClock`: clamp to `now`, then the 1 ns floor, and no separate skew rejection. Since ADR-0165 it lives in `rbs_core::timing::EdgeClock` (input adapters use it too) and `rbs_capture::edge` re-exports it.
3. **Monotonic and accounted.** Timestamps and sequence numbers of delivered frames strictly increase within a session, across `stop` and `start`. `sequence` counts frames received from the OS; every skipped sequence number is either counted in `dropped` or was delivered to another call. The suite checks this once over the whole run after `stop`, when the adapter is quiet (`sequence span <= delivered + dropped`), because per-frame checks would race with the OS thread counting drops between `latest_frame` and `stats`. Frames the OS drops internally (for example inside a WGC frame pool) are invisible to the adapter and not counted.
4. **Format honoured.** Every delivered frame matches `format()` (size, pixel format, colour) and its memory kind is in the request. The pixel format and memory kind are the first entries of the request lists the adapter supports for that target.
5. **Latest wins.** After a pause, the frame returned is the newest one: its age at the call is at most one frame interval (the largest gap the suite observed between consecutive frames) plus `max_latency` (default 100 ms), and a second call right away returns nothing or a frame captured after the first call (`timestamp > time of the first call`, no slack), never an older queued one.
6. **Size changes are visible in the frame.** A resized window or display produces frames with the new `format.size`; `format()` returns the new format from the first such frame on. Consumers detect the change by comparing formats. Pixel format and memory kind never change mid-session. [`resize`]
7. **Target loss is an error, not silence.** A closed window or unplugged display or camera makes `latest_frame` return `Err(TargetLost)` within `frame_timeout`. [`remove`]
8. **Stop and drop release.** After `stop` (with no frames held), and after dropping the session, resources return to the level before `open` (ADR-0013 rule 5). Exception: native surfaces kept for the handle-value grace of the native surface rules are released by the adapter's own thread within that grace, and pooled shared fences (one per session that was Active at the same time) live for the process. `start` after `stop` delivers frames again. Dropping a frame held across `stop` neither allocates nor frees. [`resources`, `process_threads`]
9. **Frame lifetime.** The consumer can hold up to `capture.frames.in_flight` frames. Holding fewer never stops delivery; holding all of them makes the adapter drop frames (counted: a ring adapter takes back its oldest waiting frame, or drops the new one when nothing waits, ADR-0265) and `latest_frame` still returns promptly.
10. **Declared means real.** Every declared pixel format and memory kind is delivered by at least one enumerable target. Exception, accepted by the owner on 2026-11-03: a camera adapter that delivers native formats without OS conversion (Media Foundation) cannot ask devices in its probe, so it declares every format it can deliver, and a target's `modes` say which that camera offers; the suite checks the declaration narrowed to the connected cameras. Hosts choose camera formats from `modes`, not from `capture.pixel_formats`. The rejected alternative was letting the OS convert missing formats (Media Foundation's video processor, one more CPU pass per frame).

### Capability keys

Constants in `rbs_capture::caps`.

| Key | Value | Meaning |
| --- | --- | --- |
| `capture.target.kinds` | Set of `display`, `window`, `camera`, `application` | Kinds `open` accepts |
| `capture.target.enumerate` | Set of kinds | Kinds `enumerate` can list |
| `capture.target.picker` | Set of kinds | Kinds `pick` supports |
| `capture.pixel_formats` | Set of `PixelFormat::as_str` names | Formats the adapter can deliver natively |
| `capture.memory` | Set of `MemoryKind::as_str` names | Memory kinds frames can be delivered in |
| `capture.cursor` | Flag | Cursor can be composited by the OS |
| `capture.mapping` | Set of kinds | Kinds for which `latest_mapping` gives a desktop to picture mapping while the request's switch is on (ADR-0165) |
| `capture.frame_rate.max` | Int (frames per second) | Highest rate the adapter can deliver |
| `capture.frames.in_flight` | Int | Frames the consumer may hold at once |
| `capture.color.override` | Flag | Honours `CaptureRequest::color_matrix` and `color_range` for cameras that deliver Y'CbCr (ADR-0175): the session's `format().color`, and every frame's, carries the user's matrix and range (`CaptureRequest::color_for`, applied once when the format is built, never per frame); RGB frames are unchanged. Absent: they are ignored and a UI does not offer them. Media Foundation and the test adapter declare it. AVFoundation does not yet: its `'420v'` frames come from an OS conversion that is always limited range, so a range tag alone would mis-decode them (follow-up: request `'420f'` for Full). PipeWire delivers RGB only |
| `capture.window_areas` | Flag | `window_areas(display)` lists the windows on a display (and, where the adapter lists applications, `window_areas(application)` the on-screen windows of that application on its display, matched by process, never by the app label; ADR-0212) and their frames (ADR-0210), in framebuffer pixels of that display's capture picture, clipped to it with `desktop_rect_in_framebuffer`; the result carries the picture size they are relative to. Not real-time, any non-UI thread, no handles kept, never prompts, titles neither logged nor stored. Absent: `Unsupported`, and a UI does not offer *Crop to window*. Windows Graphics Capture and ScreenCaptureKit declare it; the test adapter only when built `with_window_areas` |
| `capture.region_grab.show` | Set of kinds | Kinds for which `region_grab_shown` can show a target the OS does not draw now and grab it (ADR-0212). Absent for a kind: `Unsupported`, and a UI does not offer "Show it and take a picture". ScreenCaptureKit and the test adapter declare {window, application} |
| `capture.one_session` | Set of kinds | Target kinds whose device serves one session at a time: a second `open` of the same target takes the device from the first, which fails as `DeviceBusy`. Media Foundation declares `camera`; AVFoundation does not (several sessions share a camera). The studio host lets one source per such device run (scene-sources spec, "One running source per camera"); a source with no `adapter` setting counts when any registered adapter declares it |
| `capture.hdr` | Flag | Can deliver HDR (`rgba16f`, PQ or scRGB) for HDR displays |
| `capture.start.instant` | Flag | `open` and `start` return at once, without waiting on the OS or a device (the synthetic test adapter). The capture source node then opens in `prepare` on the control thread; without it the node opens on a thread of its own and `prepare` does not wait (ADR-0152 decision 5, io-nodes spec). No OS adapter declares it |
| `capture.target.return_event` | Set of kinds | Kinds for which `watch_return` tells the host that a missing target may be back (ADR-0212, ADR-0264). Absent: `Unsupported`. ScreenCaptureKit declares `application`; AVFoundation `camera`; Media Foundation `camera`; the test adapter `camera` and `application` |
| `capture.option.menu_bar` | Set of kinds | Kinds that honour `CaptureOptions::menu_bar` (ADR-0212). Absent for a kind: the option is ignored and a UI does not offer it. ScreenCaptureKit: `application` on macOS 14.2 and later |
| `capture.option.window_shadows` | Set of kinds | Kinds that honour `CaptureOptions::window_shadows`, same rules. ScreenCaptureKit: `application` on macOS 14.0 and later |
| `capture.permission.<camera\|display\|window\|application>` | Flag | The OS has a user permission for this kind (ADR-0141). Absent: `permission` is always `Granted` and a UI says no permission is needed |
| `capture.permission.<kind>.restart` | Flag | A grant made while the app runs applies only after it restarts (macOS screen recording) |
| `capture.permission.<kind>.prompt` | Flag | `request_permission(kind)` can show the OS prompt in this process now. Absent: it never prompts |
| `capture.pick.consent` | Flag | The OS asks the user in its own dialog on every `pick` (the desktop portal), so there is no standing permission for the picked kinds |
| `adapter.hardware` | Flag | `true` for OS/GPU capture paths (from `rbs-core`) |

Selection example: "display capture, zero-copy on D3D11" is `capture.target.kinds includes display` and `capture.memory includes d3d11`; whether frames are zero-copy on the engine's device is decided at `open` by `GpuImportTarget`.

## Errors and failure behaviour

```rust
#[non_exhaustive]
pub enum CaptureError {
    Unsupported(&'static str),     // kind, call or feature not offered
    TargetNotFound,                // id no longer exists
    TargetLost,                    // target went away while Active
    PermissionDenied,              // user or OS refused (macOS privacy, portal policy)
    PermissionNotDetermined,       // call request_permission first
    Cancelled,                     // user closed the picker; the UI must not show it as a denial
    FormatUnsupported,             // no requested format / memory kind / shareable device
    DeviceBusy,                    // camera opened exclusively elsewhere
    Backend { domain: ErrorDomain, code: i64, recoverable: bool }, // HResult | Errno | OsStatus | Library
}
impl CaptureError { pub const fn is_recoverable(&self) -> bool; }
```

- `TargetLost` and `DeviceBusy` are recoverable: the source node shows its last good frame (P7) and the engine retries with back-off. Permission errors are never retried automatically; they are surfaced to the user.
- Errors carry no heap data, so building them never allocates on the render thread.
- Adapters never panic across the port boundary; the host wraps calls with `catch_unwind` as a last resort.

## Evolution and semver

The port follows semver like the plugin SDK (ADR-0003).

- Enums and structs are `#[non_exhaustive]` and have constructors or builders, so variants (a new `TargetKind` such as per-application capture, a new error) and fields (HDR metadata) can be added in a minor version.
- New trait methods come with a default implementation that returns `Unsupported` (or the conservative answer, like `Permission::Granted` for adapters without a permission model), so existing adapters keep compiling. Changing or removing a method is a major version.
- New capability keys are minor; changing the meaning of a key is major.
- The conformance suite (`rbs_capture::conformance`) is a test helper used by adapter crates in this workspace, not a stable API yet: it may change in a minor version while the port is `0.x`. 2026-11-03: `Options.process_threads` changed from a thread count to a list of thread ids (`process_thread_count` became `process_thread_ids`).

## Performance requirements

- `latest_frame` is on the render loop and listed in [hot paths](../architecture/hot-paths.md). Its rules are above. The benchmark `cargo bench -p rbs-capture-test --bench latest_frame` measures the port's per-frame overhead with the reference adapter. First measurement (release build, cloud container, 2026-11-02): about 230 ns per delivered frame including the drift estimate and dropping the frame, about 40 ns when there is no new frame.
- GPU adapters deliver frames in GPU memory whenever the consumer accepts it; system-memory delivery is counted in `cpu_copied`.
- Glass-to-delivery latency for display capture: at most one frame interval on the reference machines ([performance-budgets.md](performance-budgets.md)).
- Idle cost: Installed adapters cost nothing; opened sessions in Standby own nothing (invariant 1), checked by the suite and by the idle-cost checks of the performance budgets.

## Hand-off helpers

`rbs_capture::handoff` holds the platform-independent building blocks that hardware adapters share, so the rules above are implemented and tested once:

`rbs_capture::handoff` is an adapter-support module: it is versioned with the port crate but outside the port contract above, and may change in a minor version (third-party adapters that use it pin `rbs-capture` to a minor version). Its structs are still `#[non_exhaustive]` with constructors. Users outside the capture adapters: the native-picture slots of the media-decode adapters `rbs-media-avf` and `rbs-media-mf` (`Ring` with `claim` and `Lease::adopt`, and `Graveyard`; media-decode-port.md, Adapters).

```rust
pub struct Ring;                 // fixed slots, each naming one surface by a u64 value
impl Ring {
    pub fn new(handles: &[u64]) -> Ring;               // allocates: at start, not per frame
    pub fn len(&self) -> usize;  pub fn is_empty(&self) -> bool;
    pub fn handle(&self, slot: usize) -> Option<u64>;
    pub fn claim(&self) -> Option<usize>;              // producer: a free slot
    pub fn set_handle(&self, slot: usize, handle: u64);// producer, claimed slot only
    pub fn with_pending_limit(self, limit: usize) -> Ring; // frames that may wait (1..=len-1, default 1)
    pub fn pending_limit(&self) -> usize;
    pub fn publish(&self, slot: usize, meta: FrameMeta);// producer: queues; past the limit the oldest waiting = dropped
    pub fn abandon(&self, slot: usize);
    pub fn count_drop(&self);
    pub fn take(&self) -> Option<(usize, FrameMeta)>;  // consumer: newest, older waiting = dropped, moves one reference
    pub fn take_due(&self, pacing: &mut FramePacing, tick: Timestamp) -> Option<(usize, FrameMeta)>; // consumer: due at tick (ADR-0265)
    pub fn retain(&self, slot: u64);  pub fn release(&self, slot: u64);
    pub fn misuses(&self) -> u64;                      // refused unmatched releases
    pub fn clear(&self) -> bool;      pub fn is_idle(&self) -> bool;
    pub fn handed_out(&self, slot: usize) -> bool;     // a consumer took the current value
    pub fn is_free(&self, slot: usize) -> bool;  pub fn dropped(&self) -> u64;
}
#[non_exhaustive]
pub struct FrameMeta { pub timestamp: u64, pub sequence: u64, pub source_time: u64,
                       pub sync_value: u64, pub width: u32, pub height: u32 }
impl FrameMeta {
    pub const fn new(timestamp: u64, sequence: u64, source_time: u64, width: u32, height: u32) -> FrameMeta;
    pub const fn with_sync_value(self, sync_value: u64) -> FrameMeta;
}

pub trait Grave: Send { fn is_idle(&self) -> bool; fn bytes(&self) -> u64; } // both required
pub struct Graveyard;            // usually a `static` of the adapter
impl Graveyard {
    pub const fn new(name: &'static str, grace: Duration, period: Duration) -> Graveyard;
    pub fn bury(&'static self, grave: Box<dyn Grave>); // starts the janitor thread `name` if needed
    pub fn grace(&self) -> Duration;
    pub fn bytes(&self) -> u64;  pub fn len(&self) -> usize;  pub fn is_empty(&self) -> bool;
}

pub struct SurfaceConsumer<O>; // O: AsRef<Ring> + LeaseOwner
impl<O> SurfaceConsumer<O> {
    pub unsafe fn new(shared: Arc<O>, format: VideoFormat) -> Self;
    pub fn format(&self) -> VideoFormat;
    pub fn delivered(&self) -> u64;
    pub fn next(&mut self) -> Option<VideoFrame>; // newest slot, Ready IOSurface, no alloc
    pub fn next_due(&mut self, tick: Timestamp) -> Option<VideoFrame>; // the slot due at tick (ADR-0265)
}

pub struct FramePacing;          // per consumer and session, fixed size (ADR-0265)
impl FramePacing {
    pub const fn new() -> FramePacing;  pub fn reset(&mut self);
    pub fn delay(&self) -> u64;  pub fn period(&self) -> Option<u64>;   // ns
    pub fn track(&mut self, timestamp: u64) -> u64;                       // paced time, ns
}
pub const PACED_PENDING_LIMIT: usize = 3;
```

- Waiting frames (ADR-0265): a published slot carries its publish order until a consumer takes it. Up to `pending_limit` wait (1 by default, the old "newest replaces the waiting one"); past it `publish` releases the oldest. A `claim` that finds no free slot takes the oldest waiting slot back (counted as dropped) instead of losing the new frame. Consumers take a slot by compare-and-swap of its order, so a slot taken back and published again is never taken under old metadata; `publish` issues a release fence before writing the metadata and a scan rereads the order after an acquire fence (a sequence lock). Every call scans the fixed slots a bounded number of times and never waits.
- `Ring` only counts; it owns no surfaces and does not implement `LeaseOwner`. The adapter wraps it with the surfaces it names and makes the `LeaseOwner` promises there. Every method except `new` is lock-free and allocation-free.
- `SurfaceConsumer` is the render-thread half of an IOSurface hand-off (ScreenCaptureKit and AVFoundation). `next` takes the newest slot and returns a `Ready` `IoSurface` frame of the published size, keeping the pixel format and colour it was opened with. It does not allocate, lock, or touch the surface. The adapter retains the surface for the lease.
- Calling protocol, which an adapter's `LeaseOwner` relies on: `set_handle`, `publish` and `abandon` only on a slot returned by `claim` and not yet published or abandoned; `release` exactly once per reference from `take` or `retain`. Breaking it is not undefined behaviour in `Ring` but voids the adapter's promises. An unmatched `release` is refused (the count never goes below zero), never panics, and is counted in `misuses`, which tests check is 0.
- `Graveyard` keeps a grave while it is referenced and for `grace` after it became idle, then drops it on its janitor thread, which exists only while the graveyard holds something (P13). `is_idle` is sampled once per period, so the grace starts at the first idle sample; it must stay true once true. `bytes` is read once at `bury`. A panic in a grave ends the janitor without losing the byte count, and the next `bury` starts a new one. Adapters bury stopped surface sets and replaced surfaces in it, which implements the native surface rules and keeps frees off the render thread.
- Benchmark: `cargo bench -p rbs-capture --bench handoff`. Release build, cloud container, 2026-11-02: about 29 ns per publish, take and release; about 8 ns for a take with no new frame (unchanged from the WGC-local ring it replaced: 29 ns and 8 ns). With waiting frames (ADR-0265, cloud container, 2026-12-17, same machine before and after): publish, take and release 30.7 -> 43.2 ns; take with no new frame 6.5 -> 5.6 ns; publish, `take_due` and release on a camera ring 54.1 ns; `take_due` with nothing due 9.7 ns.

## Camera helpers

`rbs_capture::camera` is an adapter-support module like `handoff` (versioned with the port crate, outside the port contract). It turns the modes a device reports into the port's `CameraMode` list and picks the mode for a request, so every camera adapter applies the same rules.

```rust
#[non_exhaustive]
pub struct NativeMode { pub width, pub height, pub pixel_format, pub min_rate, pub max_rate,
                        pub index: usize }   // + new; index = the adapter's own format handle
#[non_exhaustive]
pub struct ModeChoice { pub index, pub size: Size, pub pixel_format, pub rate: FrameRate }
pub fn camera_modes(modes: &[NativeMode]) -> Vec<CameraMode>;   // distinct, in listed order
pub fn choose_mode(modes: &[NativeMode], pixel_formats: &[PixelFormat],
                   size: Option<Size>, rate: Option<FrameRate>) -> Result<ModeChoice, CaptureError>;
pub fn rate_cmp(a: FrameRate, b: FrameRate) -> Ordering;        // exact
```

- `pixel_format` of a native mode is what the adapter delivers for it, after any conversion the OS does on the way; a device format deliverable in several pixel formats is listed once per format.
- Rules of `choose_mode`: the pixel format is the first requested one that some mode delivers (invariant 4), else `FormatUnsupported`; the size is the nearest to `request.size` (sum of width and height differences, ties to the larger picture), or the largest without one; among modes of that size, one whose rate range contains the requested rate, else the closest range, or the highest maximum rate without one; ties go to the mode listed first, so adapters list preferred device formats first. The rate is the request clamped into the range (exactly one of its bounds when clamped, so an adapter can hand the OS its own value back), or the range's maximum.
- Unit tests in the module cover each rule; it is platform independent and never runs on the render thread.

## Pull, not push

The render tick pulls with `frame_for_tick` (`latest_frame` for adapters that do not pace); adapters do not push frames into the graph.

- **Chosen: pull.** The compositor needs exactly one frame per source per tick, the newest one (ADR-0004: a late source contributes its previous frame and never blocks the tick). Pull makes that the only thing the hot path does, keeps OS callback threads out of the graph, and lets a source with a rate above the canvas rate cost nothing extra on the render thread.
- **Alternative: push callback** (the adapter calls into the graph per frame). It would run graph code on OS threads with unknown priority, need a queue per source anyway, and invite allocation and locking in callbacks.
- `latest_frame` takes no tick time: the render thread calls it at its tick, so "newest at the moment of the call" equals "newest at or before the tick" up to the tick's own scheduling delay. A consumer that needs frames for an earlier time (for example frame-accurate replay) uses a separate buffering node, not a port change. This answers the pull-vs-push open question of the media graph spec for capture sources.
- Superseded in part by [ADR-0265](../adr/0265-camera-frames-are-chosen-by-timestamp-on-the-render-tick.md): "newest at the tick" lets a camera whose frames arrive near the tick, with jitter, repeat one frame and skip the next (about 13% repeated frames on a Cam Link at 30 fps). The capture source node therefore calls `frame_for_tick` with its tick time, and pacing adapters keep a short queue in the ring and show the frame due by timestamp. `latest_frame` is unchanged.

## Conformance tests

`rbs_capture::conformance::run(&factory, &mut pacer, &options) -> Result<Report, Failure>`.

- `pacer`: `TestPacer` for software adapters (a `TestClock` that advances on each wait, so runs are deterministic), `RealTimePacer` for hardware adapters, bounded by `options.frame_timeout`.
- `options.measure_allocations`: runs a closure and returns the allocations plus frees it made on the calling thread (adapter tests use `allocation-counter`). Without it the allocation check is skipped.
- `options.hooks: Option<&dyn TestHooks>`: `stimulate(id)` (change content, for APIs that only deliver frames on change; called before every poll), `resize(id, w, h)`, `remove(id)` and `resources()` (threads, handles and GPU allocations the adapter owns). Hardware tests implement them with a helper window the test owns.
- `options.gpu: Option<&GpuImportTarget>`: the device the test imports into, used for every GPU memory kind. For each declared GPU memory kind the suite also checks that opening it without an import target, and for a foreign device, returns `FormatUnsupported`. Without `options.gpu`, delivery of GPU memory kinds is skipped (a failure in strict mode). An adapter that declares only GPU memory kinds cannot open a session without an import target, so without `options.gpu` all session checks are skipped for it; the refusal checks still run.
- `options.process_threads`: the process's threads, listed by the suite itself rather than reported by the adapter. Only meaningful when the test binary runs one test at a time; the reference adapter's conformance test is alone in its binary for that reason. `process_threads` returns thread ids (`conformance::process_thread_ids` reads `/proc/self/task`). The suite compares ids, not counts: threads that existed before `open` may end meanwhile, and a thread that did not exist before fails the check unless the kernel marks it exiting (`PF_EXITING` in `/proc/self/task/<id>/stat`). A joined thread can still be listed for a moment, because the kernel wakes the joiner before it removes the exiting task; counting it made the PipeWire conformance test fail on CI now and then, in both directions (an earlier session's exiting thread in the baseline, or the session's own joined thread after `drop`). No waiting is involved; checked over 20,000 spawn-and-join rounds on Linux 6.18, every joined thread still listed was marked exiting.
- `options.strict`: every skip is a failure. Self-hosted hardware runners use it.

Checks: probe returns within 1 s (the fastest of up to three calls, so one-time process costs do not count; a hang guard; the 50 ms probe budget is a performance budget, not a pass/fail check, and is an open measurement item in [performance budgets](performance-budgets.md) until a probe benchmark exists, ADR-0032) and never panics; `enumerate` agrees with `capture.target.enumerate` and returns only the asked kind; `pick` returns `Unsupported` when not declared (declared pickers need a user and are skipped); unknown id returns `TargetNotFound`; GPU memory kinds are refused without a matching import target; every declared pixel format and memory kind is delivered, and request order decides both; then for each enumerable target: no frames and no resources in Standby, an id from `target_to_store` opens, timestamps and sequence numbers per invariants 2 and 3, latest wins after a pause, no allocation or free in `latest_frame` plus drop, frames in flight, resize, stop, restart, resources back to baseline after stop and after drop; the picture mapping (none while the switch is off, the newest frame's time and size while it is on for a kind in `capture.mapping`, none for other kinds, none after it goes off or after `stop`, and a mapping again for a session opened while the switch is already on; the check holds one frame at a time); and finally target loss.

`rbs-capture-test` runs the suite strictly against the reference adapter and against wrappers that each break one invariant (allocates per frame, frames before start, delivers after stop, hides drops, lags one frame behind the newest, keeps a three-frame queue, leaks a frame on drop, ignores target loss, stale format after resize, keeps a mapping after the switch went off, tags the mapping with another frame's time) to prove each check fails.

## Adapters planned

| Adapter crate | Platform | Targets | Memory | Phase |
| --- | --- | --- | --- | --- |
| `rbs-capture-test` | all | synthetic display, window, camera | system | 0 (CI and conformance reference) |
| `rbs-capture-wgc` | Windows 10 1903+ | display, window | d3d11 (NT shared texture + shared fence) | 0 (implemented) |
| `rbs-capture-dxgi` | Windows | display | d3d11 | 1 (fallback) |
| `rbs-capture-mf` | Windows | camera | system (native NV12, YUY2, I420, BGRA); d3d11 later | 2 (implemented, system memory; hardware run pending) |
| `rbs-capture-sck` | macOS 12.3+ | display, window, application (ADR-0212; picker on 14+ planned) | metal (IOSurface, ready on delivery) | 0 (implemented; hardware run passed 2026-11-03) |
| `rbs-capture-avf` | macOS | camera | metal (IOSurface: NV12 or BGRA, ready on delivery) | 2 (implemented; hardware run pending) |
| `rbs-capture-pipewire` | Linux (Wayland, X11 via portal) | camera (PipeWire `Video/Source` nodes); display, window (screen-cast portal picker) | dmabuf (ready), system | 0 (implemented; portal tested against a test portal, desktop run pending) |
| `rbs-capture-v4l2` | Linux | camera | system, dmabuf | 2 |

[Adapter notes](capture-port/adapter-notes.md) describes the notes of each capture adapter (Windows Graphics Capture, ScreenCaptureKit, AVFoundation, Media Foundation, PipeWire).

[Review](capture-port/review.md) describes the review record of this spec.

## Implementation status

What is built, as the status page summarised it on 2026-12-04.

- **Application source (macOS)** (from the status page, 2026-12-04): ADR-0212 Accepted 2026-12-03, protocol 1.128. One application's windows with menus and pop-ups through ScreenCaptureKit (`rbs-capture-sck`), windows on other Spaces in the window list, Show and grab for a hidden app, Visible area under its switch. Not built: the picker's "N windows" detail and the "Recent" and "Running applications" bands (ADR-0212 implementation notes). No Windows version
- **OS permissions** (from the status page, 2026-12-04): ADR-0141 Accepted 2026-11-17. Ports report `Restricted` and `Unknown` and the permission capabilities; AVFoundation, ScreenCaptureKit and Core Audio prompt only when RBS is its own responsible app with the usage key; Media Foundation and WASAPI read the Windows privacy switches; PipeWire marks consent per pick. Settings › Permissions (rows, Allow, Open system settings, who gets these permissions, Check again), the prompt before the first add of a kind, reopening refused sources on Allow, Allow or Fix permission in Properties' Source tab, and the first-run access step. Not built: control API methods (decision 13)

## Open questions

- Per-application capture (all windows of a process, as ScreenCaptureKit offers): a new `TargetKind` in a minor version.
- How the registry's device watcher tells consumers that the target list changed (event type lives in the registry spec).
- Whether `rbs_capture::handoff` should move to `rbs-core` (and under a semver guarantee) once another port (camera-less video inputs, NDI) needs it. The media-decode adapters already use it.
