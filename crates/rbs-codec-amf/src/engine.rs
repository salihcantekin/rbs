//! The AMF engine: one AMF context (D3D11 on Windows, Vulkan on Linux) and one
//! encoder component in it, fed from pooled host pixel buffers wrapped as
//! host-memory surfaces (`CreateSurfaceFromHostNative`), with `AllocSurface` as
//! fallback when a driver refuses host-native wrapping.
//!
//! `SubmitInput` converts a host surface in place to the context's device memory
//! (its memory type, planes and pitch change), so a submitted `AMFSurface` is never
//! rewritten directly; instead its backing host buffer is recycled once AMF drops
//! its reference to the surface.
//!
//! AMF keeps its own queue: `SubmitInput` takes a surface and `QueryOutput` returns
//! finished pictures in decode order: input order without B-frames, and with H.264
//! B-frames (ADR-0211, ADR-0219) a reference before the B pictures shown ahead of it.
//! The engine uses the slot only for its surface; `output` returns the next picture
//! of the queue and the session matches its token (any in-flight frame's with a
//! reorder depth). AMF objects may be used from any thread as long as calls are
//! not concurrent (`&mut self`).

use std::ptr::{self, NonNull};
use std::time::{Duration, Instant};

use rbs_codec::CreateError;
use rbs_codec_hw::copy::{DstPlane, copy_420};
use rbs_codec_hw::device::{CodecCaps, DeviceCaps, Profiles};
use rbs_codec_hw::plan::{Plan, Rc};
use rbs_codec_hw::session::{Engine, EngineError, Output, max_b_frames_for_slots};
use rbs_core::media::{
    Bytes, CodecId, ColorSpace, PixelFormat, PlaneLayout, Size, SystemFrame, VideoFormat,
};
use rbs_media_format::nal;

use crate::loader::{Api, api};
use crate::params::{self, Value, names};
use crate::sys::{self, Name, Names};
use crate::{FRAMES_IN_FLIGHT, FRAMES_IN_FLIGHT_B_FRAMES};

/// Longest wait for one picture. A picture is waited for only when it was
/// submitted a full set of slots earlier, at `flush` and in `Drop`.
const WAIT: Duration = Duration::from_secs(10);

/// Calls method `$m` of the AMF interface `$p`: `Ok(result)`, or `Err(name)` when
/// the vtable has no such entry. Must be used inside `unsafe` with a live `$p`.
macro_rules! vcall {
    ($p:expr, $m:ident $(, $a:expr)* $(,)?) => {{
        let p = $p;
        match (*(*p).pVtbl).$m {
            Some(f) => Ok(f(p $(, $a)*)),
            None => Err(stringify!($m)),
        }
    }};
}

/// An AMF interface whose reference this crate owns.
trait Interface {
    /// Releases one reference.
    ///
    /// # Safety
    ///
    /// `this` must be a live interface with a reference owned by the caller.
    unsafe fn release(this: *mut Self);
}

macro_rules! interface {
    ($($t:ident),*) => {$(
        impl Interface for sys::$t {
            unsafe fn release(this: *mut Self) {
                // SAFETY: the caller owns a reference of the live interface `this`.
                let _ = unsafe { vcall!(this, Release) };
            }
        }
    )*};
}
interface!(
    AMFContext,
    AMFContext1,
    AMFComponent,
    AMFSurface,
    AMFData,
    AMFBuffer,
    AMFCaps,
    AMFIOCaps
);

/// One owned reference to an AMF interface, released on drop.
struct Com<T: Interface>(NonNull<T>);

impl<T: Interface> Com<T> {
    /// Takes ownership of the reference `p` (from a `Create`, `Alloc`, `Query` or
    /// `Get` call that returned a referenced interface). `None` for null.
    fn new(p: *mut T) -> Option<Self> {
        NonNull::new(p).map(Com)
    }

    fn ptr(&self) -> *mut T {
        self.0.as_ptr()
    }
}

impl Com<sys::AMFSurface> {
    /// True when this handle is the sole remaining reference to the surface (AMF
    /// has released its own reference after encoding).
    fn is_unique(&self) -> bool {
        // SAFETY: `self` owns one reference to the live surface; `Acquire` then
        // `Release` is net-zero on the refcount and returns the count after
        // `Release`.
        unsafe {
            if vcall!(self.ptr(), Acquire).is_err() {
                return false;
            }
            vcall!(self.ptr(), Release) == Ok(1)
        }
    }
}

/// One host surface staged for `SubmitInput` (or held in flight until AMF releases
/// its reference). `surface` is declared before `host_buffer` so the AMF surface is
/// always released before its backing host memory is dropped.
struct StagedSurface {
    surface: Com<sys::AMFSurface>,
    host_buffer: Option<Box<[u8]>>,
}

impl<T: Interface> Drop for Com<T> {
    fn drop(&mut self) {
        // SAFETY: this value owns one reference of the live interface.
        unsafe { T::release(self.0.as_ptr()) };
    }
}

fn int(v: i64) -> sys::AMFVariantStruct {
    sys::AMFVariantStruct {
        type_: sys::AMF_VARIANT_INT64,
        __bindgen_anon_1: sys::AMFVariantStruct__bindgen_ty_1 { int64Value: v },
    }
}

fn variant(v: Value) -> sys::AMFVariantStruct {
    let value = match v {
        Value::Int(i) => return int(i),
        Value::Bool(b) => {
            return sys::AMFVariantStruct {
                type_: sys::AMF_VARIANT_BOOL,
                __bindgen_anon_1: sys::AMFVariantStruct__bindgen_ty_1 {
                    boolValue: u8::from(b),
                },
            };
        }
        Value::Size(width, height) => (
            sys::AMF_VARIANT_SIZE,
            sys::AMFVariantStruct__bindgen_ty_1 {
                sizeValue: sys::AMFSize { width, height },
            },
        ),
        Value::Rate(num, den) => (
            sys::AMF_VARIANT_RATE,
            sys::AMFVariantStruct__bindgen_ty_1 {
                rateValue: sys::AMFRate { num, den },
            },
        ),
    };
    sys::AMFVariantStruct {
        type_: value.0,
        __bindgen_anon_1: value.1,
    }
}

/// Sets property `$name` (a [`Name`]) of interface `$p` to the variant `$v`; the
/// `AMF_RESULT`, or `Err` for a missing vtable entry. Inside `unsafe`.
macro_rules! set_property {
    ($p:expr, $name:expr, $v:expr) => {
        vcall!($p, SetProperty, $name.as_ptr(), $v)
    };
}

/// Reads an integer property of interface `$p`; `None` when it is missing or not
/// an integer. Inside `unsafe`.
macro_rules! int_property {
    ($p:expr, $name:expr) => {{
        let mut v = sys::AMFVariantStruct::default();
        match vcall!($p, GetProperty, $name.as_ptr(), &mut v) {
            Ok(sys::AMF_OK) if v.type_ == sys::AMF_VARIANT_INT64 => {
                Some(v.__bindgen_anon_1.int64Value)
            }
            _ => None,
        }
    }};
}

/// Reads a boolean property of interface `$p` (some drivers report caps as
/// integers); `None` when it is missing or of another type. Inside `unsafe`.
macro_rules! bool_property {
    ($p:expr, $name:expr) => {{
        let mut v = sys::AMFVariantStruct::default();
        match vcall!($p, GetProperty, $name.as_ptr(), &mut v) {
            Ok(sys::AMF_OK) if v.type_ == sys::AMF_VARIANT_BOOL => {
                Some(v.__bindgen_anon_1.boolValue != 0)
            }
            Ok(sys::AMF_OK) if v.type_ == sys::AMF_VARIANT_INT64 => {
                Some(v.__bindgen_anon_1.int64Value != 0)
            }
            _ => None,
        }
    }};
}

/// Maps a failed AMF result to the engine's error.
fn engine_error(call: &'static str, r: sys::AMF_RESULT) -> EngineError {
    match r {
        sys::AMF_INPUT_FULL => EngineError::Busy,
        sys::AMF_NO_DEVICE | sys::AMF_DIRECTX_FAILED | sys::AMF_VULKAN_FAILED => {
            EngineError::DeviceLost
        }
        other => EngineError::Failed(call, i64::from(other)),
    }
}

fn create_error(call: &str, r: sys::AMF_RESULT) -> CreateError {
    match r {
        sys::AMF_NOT_SUPPORTED
        | sys::AMF_INVALID_ARG
        | sys::AMF_OUT_OF_RANGE
        | sys::AMF_INVALID_FORMAT
        | sys::AMF_INVALID_RESOLUTION
        | sys::AMF_CODEC_NOT_SUPPORTED
        | sys::AMF_SURFACE_FORMAT_NOT_SUPPORTED
        | sys::AMF_ENCODER_NOT_PRESENT => CreateError::Unsupported {
            what: format!("{call} refused the configuration (result {r})"),
        },
        // No AMD device behind the context (for example a leftover runtime on a
        // machine without an AMD GPU, or one that is not the default adapter):
        // definitive, so the probe caches an empty set.
        sys::AMF_NO_DEVICE | sys::AMF_DIRECTX_FAILED | sys::AMF_VULKAN_FAILED => {
            CreateError::Unsupported {
                what: format!("{call}: no AMD device (result {r})"),
            }
        }
        sys::AMF_OUT_OF_MEMORY => CreateError::ResourceExhausted,
        _ => CreateError::Device(format!("{call} failed with result {r}")),
    }
}

fn missing(name: &'static str) -> CreateError {
    CreateError::Device(format!("AMF vtable entry {name} missing"))
}

/// An AMF context on the GPU (D3D11 on Windows, Vulkan on Linux). Dropping
/// terminates and releases it.
struct Context {
    context: Com<sys::AMFContext>,
}

impl Context {
    fn open(api: &'static Api) -> Result<Self, CreateError> {
        let mut raw: *mut sys::AMFContext = ptr::null_mut();
        // SAFETY: the runtime's live factory and a valid out-pointer.
        let r = unsafe { vcall!(api.factory, CreateContext, &mut raw) }.map_err(missing)?;
        let context = Com::new(raw)
            .filter(|_| r == sys::AMF_OK)
            .ok_or_else(|| create_error("CreateContext", r))?;
        let context = Context { context };
        #[cfg(target_os = "windows")]
        {
            // SAFETY: a live, uninitialised context; null asks AMF to create its own
            // D3D11 device on the default adapter.
            let r = unsafe {
                vcall!(
                    context.context.ptr(),
                    InitDX11,
                    ptr::null_mut(),
                    sys::AMF_DX11_0
                )
            }
            .map_err(missing)?;
            if r != sys::AMF_OK {
                return Err(create_error("InitDX11", r));
            }
        }
        #[cfg(target_os = "linux")]
        {
            let mut raw1: *mut core::ffi::c_void = ptr::null_mut();
            // SAFETY: a live context, a valid IID and out-pointer.
            let r = unsafe {
                vcall!(
                    context.context.ptr(),
                    QueryInterface,
                    &sys::IID_AMF_CONTEXT1,
                    &mut raw1
                )
            }
            .map_err(missing)?;
            let context1 = Com::new(raw1.cast::<sys::AMFContext1>())
                .filter(|_| r == sys::AMF_OK)
                .ok_or_else(|| create_error("QueryInterface(AMFContext1)", r))?;
            // SAFETY: a live, uninitialised context; null asks AMF to create its own
            // Vulkan device.
            let r =
                unsafe { vcall!(context1.ptr(), InitVulkan, ptr::null_mut()) }.map_err(missing)?;
            if r != sys::AMF_OK {
                return Err(create_error("InitVulkan", r));
            }
        }
        Ok(context)
    }

    fn ptr(&self) -> *mut sys::AMFContext {
        self.context.ptr()
    }

    /// Creates the encoder component of `names`.
    fn component(
        &self,
        api: &'static Api,
        names: &Names,
    ) -> Result<Com<sys::AMFComponent>, CreateError> {
        let mut raw: *mut sys::AMFComponent = ptr::null_mut();
        // SAFETY: the live factory, a live context, a NUL-terminated wide id and a
        // valid out-pointer.
        let r = unsafe {
            vcall!(
                api.factory,
                CreateComponent,
                self.ptr(),
                names.component.as_ptr(),
                &mut raw
            )
        }
        .map_err(missing)?;
        Com::new(raw)
            .filter(|_| r == sys::AMF_OK)
            .ok_or_else(|| create_error("CreateComponent", r))
    }
}

impl Drop for Context {
    fn drop(&mut self) {
        // SAFETY: a live context; its components were terminated and released
        // before (`Encoder` drops its component first).
        let _ = unsafe { vcall!(self.ptr(), Terminate) };
        // `context` releases the last reference after this.
    }
}

/// What the encoder of `codec` can do, or `None` when it is absent.
fn codec_caps(api: &'static Api, context: &Context, codec: CodecId) -> Option<CodecCaps> {
    let n = names(codec);
    let component = context.component(api, n).ok()?;
    let mut raw: *mut sys::AMFCaps = ptr::null_mut();
    // SAFETY: a live component and a valid out-pointer.
    let r = unsafe { vcall!(component.ptr(), GetCaps, &mut raw) }.ok()?;
    let caps = Com::new(raw).filter(|_| r == sys::AMF_OK)?;
    // SAFETY: live caps.
    let max_profile = unsafe { int_property!(caps.ptr(), n.max_profile_cap) };
    // SAFETY: live caps.
    let throughput = unsafe { int_property!(caps.ptr(), n.throughput_cap) };
    // AMF's HEVC encoder has no B pictures; the H.264 one says in a cap.
    // SAFETY: live caps.
    let b_pictures = codec == CodecId::H264
        && unsafe { bool_property!(caps.ptr(), sys::H264_CAP_B_FRAMES) } == Some(true);
    let mut raw: *mut sys::AMFIOCaps = ptr::null_mut();
    // SAFETY: live caps and a valid out-pointer.
    let r = unsafe { vcall!(caps.ptr(), GetInputCaps, &mut raw) }.ok()?;
    let input = Com::new(raw).filter(|_| r == sys::AMF_OK)?;
    let (mut min_w, mut max_w, mut min_h, mut max_h) = (0i32, 0i32, 0i32, 0i32);
    // SAFETY: live input caps and valid out-pointers.
    unsafe {
        vcall!(input.ptr(), GetWidthRange, &mut min_w, &mut max_w).ok()?;
        vcall!(input.ptr(), GetHeightRange, &mut min_h, &mut max_h).ok()?;
    }
    // SAFETY: live input caps.
    let formats = unsafe { vcall!(input.ptr(), GetNumOfFormats) }.unwrap_or(0);
    let mut nv12 = false;
    let mut p010 = false;
    for i in 0..formats.min(64) {
        let mut format: sys::AMF_SURFACE_FORMAT = 0;
        let mut native: sys::amf_bool = 0;
        // SAFETY: an index below the count and valid out-pointers.
        if unsafe { vcall!(input.ptr(), GetFormatAt, i, &mut format, &mut native) }
            == Ok(sys::AMF_OK)
        {
            nv12 |= format == sys::AMF_SURFACE_NV12;
            p010 |= format == sys::AMF_SURFACE_P010;
        }
    }
    if !nv12 {
        return None;
    }
    let profiles = if codec == CodecId::H264 {
        Profiles::H264_ALL
    } else if p010
        && max_profile.is_some_and(|p| p >= i64::from(sys::AMF_VIDEO_ENCODER_HEVC_PROFILE_MAIN_10))
    {
        Profiles::HEVC_ALL
    } else {
        Profiles::HEVC_MAIN
    };
    // Even sides only: round the minimum up and the maximum down.
    let even_up = |v: i32| u32::try_from(v).unwrap_or(0).next_multiple_of(2);
    let even_down = |v: i32| u32::try_from(v).unwrap_or(0) & !1;
    let c = CodecCaps {
        codec,
        width: (even_up(min_w), even_down(max_w)),
        height: (even_up(min_h), even_down(max_h)),
        mb_per_sec: throughput.and_then(|t| u64::try_from(t).ok()).unwrap_or(0),
        profiles,
        // Every AMF encoder has CBR (with filler data), peak-constrained VBR and
        // constant QP, and takes rate changes while running.
        cbr: true,
        vbr: true,
        quality: true,
        dynamic_bitrate: true,
        cbr_padding: true,
        // H.264 with B pictures: as many as the B-frame slots hold (ADR-0211,
        // ADR-0219); a session reads back what the encoder kept.
        b_frames: if b_pictures {
            max_b_frames_for_slots(FRAMES_IN_FLIGHT_B_FRAMES)
        } else {
            0
        },
    };
    c.usable().then_some(c)
}

/// Reads what the AMF encoders of the default GPU do. `Ok` with no codecs when the
/// runtime is missing or too old or there is no AMD GPU; `Err` only when probing
/// itself failed now and may work later.
pub(crate) fn probe() -> Result<DeviceCaps, String> {
    let Ok(api) = api() else {
        return Ok(DeviceCaps::default());
    };
    let context = match Context::open(api) {
        Ok(c) => c,
        Err(CreateError::Unsupported { .. }) => return Ok(DeviceCaps::default()),
        Err(e) => return Err(e.to_string()),
    };
    let codecs = [CodecId::H264, CodecId::Hevc]
        .into_iter()
        .filter_map(|c| codec_caps(api, &context, c))
        .collect();
    Ok(DeviceCaps {
        name: "AMD AMF".into(),
        codecs,
        native_memory: Vec::new(),
    })
}

/// One AMF encoder.
pub(crate) struct AmfEngine {
    /// The host-memory surface of each slot between `upload` and `encode`; empty
    /// otherwise. Sized for the most slots; only the first `slots` are used.
    staged: [Option<StagedSurface>; FRAMES_IN_FLIGHT_B_FRAMES],
    /// Surfaces submitted to AMF whose backing host buffers are kept alive until
    /// AMF releases its reference, then recycled into `free_host_buffers`.
    in_flight: Vec<StagedSurface>,
    /// Recycled host pixel buffers for `CreateSurfaceFromHostNative`.
    free_host_buffers: Vec<Box<[u8]>>,
    /// Number of host buffers allocated over this engine's life (for tests).
    #[cfg(test)]
    host_allocs: usize,
    /// Row pitch (bytes) and total byte length of each pooled host buffer.
    host_pitch: usize,
    host_bytes: usize,
    /// Set if the driver refuses `CreateSurfaceFromHostNative`; falls back to
    /// `AllocSurface`.
    host_native_refused: bool,
    /// Frames in flight: `FRAMES_IN_FLIGHT`, or `FRAMES_IN_FLIGHT_B_FRAMES` with B
    /// pictures.
    slots: usize,
    /// B pictures the encoder kept (`BPicturesPattern` read back): the reorder depth.
    depth: u32,
    /// Format and size of the input surfaces.
    surface_format: sys::AMF_SURFACE_FORMAT,
    surface_size: (i32, i32),
    /// Declared after `staged` and before `context`: dropped (terminated) after
    /// the staged surfaces are released and before the context goes.
    component: Option<Com<sys::AMFComponent>>,
    context: Context,
    names: &'static Names,
    codec: CodecId,
    /// The plan the encoder was opened with, for the VBV of a rate change.
    plan: Plan,
    /// Frames between engine-forced IDR pictures.
    gop: u32,
    /// Frames since the last IDR picture.
    since_idr: u32,
    /// 100-ns ticks per frame, for surface timestamps.
    duration: i64,
    /// `Drain` was called: the next input needs a `Flush` first.
    drained: bool,
    /// `Drain` returned `INPUT_FULL`: retried while waiting for output.
    drain_pending: bool,
    /// Rows of the luma and chroma planes.
    rows: [usize; 2],
    /// Last `QueryTimeout` set, in milliseconds. `None` until the first attempt.
    query_timeout_ms: Option<i64>,
    /// The component refused `QueryTimeout`. A wait then sleeps 1 ms between polls.
    query_timeout_refused: bool,
}

// SAFETY: the raw pointers are AMF interfaces owned by this engine. AMF objects may
// be used from any thread as long as calls are not concurrent, which `&mut self`
// ensures.
unsafe impl Send for AmfEngine {}

impl AmfEngine {
    /// Opens an encoder for `plan`. Returns the engine and the Annex B parameter
    /// sets (extradata).
    pub(crate) fn open(plan: &Plan) -> Result<(Self, Vec<u8>), CreateError> {
        let api = api().map_err(|e| CreateError::Unsupported { what: e.into() })?;
        let properties =
            params::properties(plan).map_err(|what| CreateError::Unsupported { what })?;
        let n = names(plan.codec);
        let context = Context::open(api)?;
        let component = context.component(api, n)?;
        let format = if plan.ten_bit {
            sys::AMF_SURFACE_P010
        } else {
            sys::AMF_SURFACE_NV12
        };
        let side = |v: u32| i32::try_from(v).unwrap_or(i32::MAX);
        let rows = [plan.height as usize, plan.height.div_ceil(2) as usize];
        let host_pitch = (plan.width as usize) * if plan.ten_bit { 2 } else { 1 };
        let host_bytes = host_pitch.saturating_mul(rows[0] + rows[1]);
        // From here every error path drops the engine, which terminates the
        // component before releasing it.
        let mut engine = AmfEngine {
            staged: Default::default(),
            in_flight: Vec::with_capacity(FRAMES_IN_FLIGHT_B_FRAMES),
            free_host_buffers: Vec::with_capacity(FRAMES_IN_FLIGHT_B_FRAMES),
            #[cfg(test)]
            host_allocs: 0,
            host_pitch,
            host_bytes,
            host_native_refused: false,
            slots: FRAMES_IN_FLIGHT,
            depth: 0,
            surface_format: format,
            surface_size: (side(plan.width), side(plan.height)),
            component: Some(component),
            context,
            names: n,
            codec: plan.codec,
            plan: *plan,
            gop: plan.gop.max(1),
            since_idr: 0,
            duration: params::frame_duration(plan.fps),
            drained: false,
            drain_pending: false,
            rows,
            query_timeout_ms: None,
            query_timeout_refused: false,
        };
        let component = engine.component();
        for (name, value) in &properties {
            // SAFETY: a live, uninitialised component and a NUL-terminated name.
            let r = unsafe { set_property!(component, name, variant(*value)) }.map_err(missing)?;
            if r != sys::AMF_OK && params::is_filler(plan.codec, name) {
                // Declared for every encoder; one that lacks it refuses the mode
                // like any mode it does not have.
                return Err(CreateError::Unsupported {
                    what: format!("cbr_padded (filler data refused: {r})"),
                });
            }
            if r != sys::AMF_OK && !params::optional(name) {
                return Err(create_error(
                    &format!("SetProperty({})", wide_name(name)),
                    r,
                ));
            }
        }
        if plan.codec == CodecId::H264 {
            // The pattern the encoder kept is the reorder depth (no B-pyramid). One
            // that refused the setting must report at most the plan's count (or
            // nothing: no B-frames), else pictures would come out later than the
            // session's slots allow.
            // SAFETY: a live component and a NUL-terminated name.
            let pattern = unsafe { int_property!(component, sys::H264_B_PIC_PATTERN) };
            let depth = match pattern.map(u32::try_from) {
                None => 0,
                Some(Ok(p)) if p <= params::b_pictures(plan) => p,
                Some(_) => {
                    return Err(CreateError::Unsupported {
                        what: format!(
                            "the AMF H.264 encoder keeps {} B-frames, {} asked",
                            pattern.unwrap_or(-1),
                            params::b_pictures(plan)
                        ),
                    });
                }
            };
            // The pattern is clamped to `MaxConsecutiveBPictures` where the encoder
            // has it, so a smaller value there is the real count.
            // SAFETY: as above.
            let consecutive = unsafe { int_property!(component, sys::H264_MAX_CONSECUTIVE_B) };
            let depth = consecutive
                .and_then(|c| u32::try_from(c).ok())
                .map_or(depth, |c| depth.min(c));
            engine.depth = depth;
            if depth > 0 {
                engine.slots = FRAMES_IN_FLIGHT_B_FRAMES;
            }
        }
        // SAFETY: a live component with its properties set.
        let r = unsafe { vcall!(component, Init, format, side(plan.width), side(plan.height)) }
            .map_err(missing)?;
        if r != sys::AMF_OK {
            return Err(create_error("Init", r));
        }
        // AMF's `ExtraData` property leaves out the VUI (colour description, timing)
        // that the in-band parameter sets of every IDR carry (seen on a Radeon iGPU,
        // driver 2026), so a muxer that compares them byte for byte refuses the
        // first IDR. The parameter sets of a priming picture are the ones the
        // stream really uses; the property is the fallback.
        let reported = engine.extradata()?;
        let extradata = engine.prime(plan)?.unwrap_or(reported);
        Ok((engine, extradata))
    }

    /// Encodes one black IDR picture, drains it and returns its parameter sets as
    /// Annex B, or `None` if it carries none. The engine stays drained, so the next
    /// `encode` flushes the encoder and starts the stream afresh (the session asks
    /// for an IDR first).
    fn prime(&mut self, plan: &Plan) -> Result<Option<Vec<u8>>, CreateError> {
        let device = |e: EngineError| CreateError::Device(format!("priming picture: {e:?}"));
        let frame = black_frame(plan)
            .ok_or_else(|| CreateError::Device("priming picture: frame layout".into()))?;
        self.upload(0, &frame).map_err(device)?;
        self.encode(0, 0, true).map_err(device)?;
        self.end_of_stream().map_err(device)?;
        let output = self
            .output(0, true)
            .map_err(device)?
            .ok_or_else(|| CreateError::Device("priming picture: no output".into()))?;
        let mut sets = Vec::new();
        for unit in nal::annexb_units(&output.data) {
            let parameter_set = match self.codec {
                CodecId::Hevc => unit
                    .first()
                    .is_some_and(|h| matches!((h >> 1) & 0x3f, 32..=34)),
                _ => matches!(nal::h264_type(unit), Some(nal::h264::SPS | nal::h264::PPS)),
            };
            if parameter_set {
                sets.extend_from_slice(&[0, 0, 0, 1]);
                sets.extend_from_slice(unit);
            }
        }
        Ok((!sets.is_empty()).then_some(sets))
    }

    /// Sets `QueryTimeout` to `ms` milliseconds, capped at 1000. This driver's
    /// encoder refuses a longer value (`AMF_OUT_OF_RANGE`). `true` when the
    /// component accepted it, so `QueryOutput` blocks in the driver. A refusal is
    /// remembered and later waits sleep instead.
    fn arm_query_timeout(&mut self, ms: i64) -> bool {
        if self.query_timeout_refused {
            return false;
        }
        let ms = ms.clamp(0, 1000);
        if self.query_timeout_ms == Some(ms) {
            return true;
        }
        let name = if self.codec == CodecId::Hevc {
            sys::HEVC_QUERY_TIMEOUT
        } else {
            sys::H264_QUERY_TIMEOUT
        };
        let component = self.component();
        // SAFETY: an initialised component and a NUL-terminated name. The property
        // is dynamic: it only changes how long the next QueryOutput waits.
        let r = unsafe { set_property!(component, name, variant(Value::Int(ms))) }
            .map_err(|m| EngineError::Failed(m, -1));
        match r {
            Ok(sys::AMF_OK) => {
                self.query_timeout_ms = Some(ms);
                true
            }
            _ => {
                self.query_timeout_refused = true;
                false
            }
        }
    }

    /// Sends a pending `Drain`. `INPUT_FULL` keeps it pending (retried while
    /// output is read; the queued pictures come out without it).
    fn try_drain(&mut self) -> Result<(), EngineError> {
        if !self.drain_pending {
            return Ok(());
        }
        // SAFETY: an initialised component.
        let r =
            unsafe { vcall!(self.component(), Drain) }.map_err(|m| EngineError::Failed(m, -1))?;
        match r {
            sys::AMF_OK => {
                self.drain_pending = false;
                Ok(())
            }
            sys::AMF_INPUT_FULL => Ok(()),
            other => Err(engine_error("Drain", other)),
        }
    }

    fn component(&self) -> *mut sys::AMFComponent {
        // `component` is `Some` from `open` until `Drop`.
        self.component.as_ref().map_or(ptr::null_mut(), Com::ptr)
    }

    /// The parameter sets the encoder reports after `Init`, as Annex B.
    fn extradata(&self) -> Result<Vec<u8>, CreateError> {
        let mut v = sys::AMFVariantStruct::default();
        // SAFETY: an initialised component, a NUL-terminated name and a valid
        // out-variant.
        let r = unsafe {
            vcall!(
                self.component(),
                GetProperty,
                self.names.extradata.as_ptr(),
                &mut v
            )
        }
        .map_err(missing)?;
        if r != sys::AMF_OK || v.type_ != sys::AMF_VARIANT_INTERFACE {
            return Err(CreateError::Device("AMF returned no parameter sets".into()));
        }
        // SAFETY: the variant's type (checked above) says this member is set.
        let interface = unsafe { v.__bindgen_anon_1.pInterface };
        if interface.is_null() {
            return Err(CreateError::Device("AMF returned no parameter sets".into()));
        }
        // The variant holds a reference to the interface: released below.
        struct Held(*mut sys::AMFInterface);
        impl Drop for Held {
            fn drop(&mut self) {
                // SAFETY: the reference `GetProperty` added for the variant.
                let _ = unsafe { vcall!(self.0, Release) };
            }
        }
        let held = Held(interface);
        let mut raw: *mut core::ffi::c_void = ptr::null_mut();
        // SAFETY: a live interface, a valid IID and out-pointer.
        let r = unsafe { vcall!(held.0, QueryInterface, &sys::IID_AMF_BUFFER, &mut raw) }
            .map_err(missing)?;
        let buffer = Com::new(raw.cast::<sys::AMFBuffer>())
            .filter(|_| r == sys::AMF_OK)
            .ok_or_else(|| CreateError::Device("AMF parameter sets are not a buffer".into()))?;
        let bytes = buffer_bytes(&buffer).map_err(|e| CreateError::Device(e.into()))?;
        if bytes.is_empty() {
            return Err(CreateError::Device("AMF returned no parameter sets".into()));
        }
        Ok(bytes)
    }

    fn set_surface(
        &self,
        surface: *mut sys::AMFSurface,
        name: Name,
        value: Value,
    ) -> Result<(), EngineError> {
        // SAFETY: a live surface owned by this engine and a NUL-terminated name.
        let r = unsafe { set_property!(surface, name, variant(value)) }
            .map_err(|m| EngineError::Failed(m, -1))?;
        if r != sys::AMF_OK {
            return Err(EngineError::Failed("SetProperty", i64::from(r)));
        }
        Ok(())
    }

    /// Releases any in-flight surfaces that AMF has finished with and returns their
    /// backing host buffers to `free_host_buffers`.
    fn reclaim_host_buffers(&mut self) {
        let mut i = 0;
        while i < self.in_flight.len() {
            if self.in_flight[i].surface.is_unique() {
                let StagedSurface {
                    surface,
                    host_buffer,
                } = self.in_flight.swap_remove(i);
                drop(surface);
                if let Some(buf) = host_buffer {
                    self.recycle_host_buffer(buf);
                }
            } else {
                i += 1;
            }
        }
    }

    fn recycle_host_buffer(&mut self, buf: Box<[u8]>) {
        if self.free_host_buffers.len() <= self.slots {
            self.free_host_buffers.push(buf);
        }
    }

    fn release_staged(&mut self, slot: usize) {
        if let Some(StagedSurface {
            surface,
            host_buffer,
        }) = self.staged[slot].take()
        {
            drop(surface);
            if let Some(buf) = host_buffer {
                self.recycle_host_buffer(buf);
            }
        }
    }

    /// Fallback upload via `AllocSurface` when `CreateSurfaceFromHostNative` is not
    /// accepted by the driver.
    fn upload_alloc(&mut self, slot: usize, frame: &SystemFrame) -> Result<(), EngineError> {
        let mut raw: *mut sys::AMFSurface = ptr::null_mut();
        let (width, height) = self.surface_size;
        // SAFETY: a live context and a valid out-pointer.
        let r = unsafe {
            vcall!(
                self.context.ptr(),
                AllocSurface,
                sys::AMF_MEMORY_HOST,
                self.surface_format,
                width,
                height,
                &mut raw
            )
        }
        .map_err(|m| EngineError::Failed(m, -1))?;
        let owned = Com::new(raw)
            .filter(|_| r == sys::AMF_OK)
            .ok_or_else(|| engine_error("AllocSurface", r))?;
        let surface = owned.ptr();
        // SAFETY: a live surface.
        let memory =
            unsafe { vcall!(surface, GetMemoryType) }.map_err(|m| EngineError::Failed(m, -1))?;
        if memory != sys::AMF_MEMORY_HOST {
            return Err(EngineError::Broken("AMF allocated a non-host surface"));
        }
        let mut planes: [(*mut u8, usize, usize); 2] = [(ptr::null_mut(), 0, 0); 2];
        for (i, p) in planes.iter_mut().enumerate() {
            // SAFETY: a live surface; the plane belongs to it (no reference added)
            // and lives as long as it.
            let plane = unsafe { vcall!(surface, GetPlaneAt, i) }
                .map_err(|m| EngineError::Failed(m, -1))?;
            if plane.is_null() {
                return Err(EngineError::Broken("AMF surface without its planes"));
            }
            // SAFETY: a live plane.
            let (native, pitch, rows) = unsafe {
                (
                    vcall!(plane, GetNative).unwrap_or(ptr::null_mut()),
                    vcall!(plane, GetHPitch).unwrap_or(0),
                    vcall!(plane, GetVPitch).unwrap_or(0),
                )
            };
            *p = (
                native.cast(),
                usize::try_from(pitch).unwrap_or(0),
                usize::try_from(rows).unwrap_or(0),
            );
        }
        if planes
            .iter()
            .zip(self.rows)
            .any(|((p, pitch, rows), needed)| p.is_null() || *pitch == 0 || *rows < needed)
        {
            return Err(EngineError::Broken("AMF surface plane without memory"));
        }
        let [(y, y_pitch, _), (uv, uv_pitch, _)] = planes;
        let [y_rows, uv_rows] = self.rows;
        // SAFETY: host planes (memory type checked above) of at least
        // `pitch * VPitch` bytes each, and `VPitch` covers the rows written (checked
        // above); owned by the new surface, which nothing else refers to yet; the
        // two planes do not overlap.
        let (luma, chroma) = unsafe {
            (
                std::slice::from_raw_parts_mut(y, y_pitch * y_rows),
                std::slice::from_raw_parts_mut(uv, uv_pitch * uv_rows),
            )
        };
        if !copy_420(
            frame,
            [
                DstPlane {
                    data: luma,
                    pitch: y_pitch,
                },
                DstPlane {
                    data: chroma,
                    pitch: uv_pitch,
                },
            ],
        ) {
            return Err(EngineError::Broken("frame planes do not match the session"));
        }
        self.staged[slot] = Some(StagedSurface {
            surface: owned,
            host_buffer: None,
        });
        Ok(())
    }

    /// Marks `surface` as a forced IDR picture with parameter sets, or clears that.
    fn mark_idr(&self, surface: *mut sys::AMFSurface, idr: bool) -> Result<(), EngineError> {
        let picture_type = if idr {
            // 2 is IDR for both encoders.
            i64::from(sys::AMF_VIDEO_ENCODER_PICTURE_TYPE_IDR)
        } else {
            i64::from(sys::AMF_VIDEO_ENCODER_PICTURE_TYPE_NONE)
        };
        self.set_surface(
            surface,
            self.names.force_picture_type,
            Value::Int(picture_type),
        )?;
        if self.codec == CodecId::Hevc {
            self.set_surface(surface, sys::HEVC_INSERT_HEADER, Value::Bool(idr))
        } else {
            self.set_surface(surface, sys::H264_INSERT_SPS, Value::Bool(idr))?;
            self.set_surface(surface, sys::H264_INSERT_PPS, Value::Bool(idr))
        }
    }
}

/// A black picture of the session's size and format, limited range.
fn black_frame(plan: &Plan) -> Option<SystemFrame> {
    let (w, h) = (plan.width as usize, plan.height as usize);
    // Luma 16 and chroma 128 (8-bit), or the same levels in P010's high bits.
    let (bytes_per_sample, luma, chroma): (usize, &[u8], &[u8]) = if plan.ten_bit {
        (2, &[0x00, 0x10], &[0x00, 0x80])
    } else {
        (1, &[16], &[128])
    };
    let stride = w * bytes_per_sample;
    let chroma_rows = h.div_ceil(2);
    let mut data = Vec::with_capacity(stride * (h + chroma_rows));
    for _ in 0..w * h {
        data.extend_from_slice(luma);
    }
    for _ in 0..stride / bytes_per_sample * chroma_rows / 2 {
        data.extend_from_slice(chroma);
        data.extend_from_slice(chroma);
    }
    let format = VideoFormat::new(
        Size::new(plan.width, plan.height),
        if plan.ten_bit {
            PixelFormat::P010
        } else {
            PixelFormat::Nv12
        },
        ColorSpace::BT709_LIMITED,
    );
    let planes = [
        PlaneLayout { offset: 0, stride },
        PlaneLayout {
            offset: stride * h,
            stride,
        },
    ];
    SystemFrame::new(format, Bytes::from(data), &planes).ok()
}

/// The bytes of an AMF buffer.
fn buffer_bytes(buffer: &Com<sys::AMFBuffer>) -> Result<Vec<u8>, &'static str> {
    // SAFETY: a live buffer.
    let (data, size) = unsafe {
        (
            vcall!(buffer.ptr(), GetNative)?,
            vcall!(buffer.ptr(), GetSize)?,
        )
    };
    if data.is_null() || size == 0 {
        return Ok(Vec::new());
    }
    // SAFETY: a host buffer of `size` bytes at `data`, alive while `buffer` holds
    // its reference; copied out before that is released.
    Ok(unsafe { std::slice::from_raw_parts(data.cast::<u8>(), size) }.to_vec())
}

/// A wide name as text, for error messages.
fn wide_name(name: Name) -> String {
    name.iter()
        .take_while(|c| **c != 0)
        .map(|c| char::from(u8::try_from(*c).unwrap_or(b'?')))
        .collect()
}

impl Engine for AmfEngine {
    fn slots(&self) -> usize {
        self.slots
    }

    fn reorder_depth(&self) -> u32 {
        self.depth
    }

    // `keeps_input` stays false. `SubmitInput` converts the host surface in place,
    // and submitting that surface again wrote through stale plane pointers.

    fn upload(&mut self, slot: usize, frame: &SystemFrame) -> Result<(), EngineError> {
        self.reclaim_host_buffers();
        self.release_staged(slot);
        if self.host_native_refused {
            return self.upload_alloc(slot, frame);
        }
        let mut buf = match self.free_host_buffers.pop() {
            Some(buf) => buf,
            None => {
                #[cfg(test)]
                {
                    self.host_allocs += 1;
                }
                vec![0u8; self.host_bytes].into_boxed_slice()
            }
        };
        let luma_len = self.host_pitch * self.rows[0];
        let (luma, chroma) = buf.split_at_mut(luma_len);
        if !copy_420(
            frame,
            [
                DstPlane {
                    data: luma,
                    pitch: self.host_pitch,
                },
                DstPlane {
                    data: chroma,
                    pitch: self.host_pitch,
                },
            ],
        ) {
            self.recycle_host_buffer(buf);
            return Err(EngineError::Broken("frame planes do not match the session"));
        }
        let (width, height) = self.surface_size;
        let h_pitch = i32::try_from(self.host_pitch).unwrap_or(i32::MAX);
        let v_pitch = i32::try_from(self.rows[0]).unwrap_or(i32::MAX);
        let mut raw: *mut sys::AMFSurface = ptr::null_mut();
        // SAFETY: a live context, a valid host buffer of `h_pitch * (v_pitch +
        // chroma_rows)` bytes that `StagedSurface` keeps alive until AMF releases
        // the surface, and a valid out-pointer.
        let r = unsafe {
            vcall!(
                self.context.ptr(),
                CreateSurfaceFromHostNative,
                self.surface_format,
                width,
                height,
                h_pitch,
                v_pitch,
                buf.as_mut_ptr().cast(),
                &mut raw,
                ptr::null_mut(),
            )
        };
        if let Ok(sys::AMF_OK) = r {
            if let Some(surface) = Com::new(raw) {
                self.staged[slot] = Some(StagedSurface {
                    surface,
                    host_buffer: Some(buf),
                });
                return Ok(());
            }
        }
        // Driver refused host-native wrapping: remember and fall back to AllocSurface.
        self.host_native_refused = true;
        self.upload_alloc(slot, frame)
    }

    fn encode(&mut self, slot: usize, token: u64, idr: bool) -> Result<(), EngineError> {
        let component = self.component();
        if self.drained {
            // SAFETY: an initialised component whose drained output was all read.
            let r = unsafe { vcall!(component, Flush) }.map_err(|m| EngineError::Failed(m, -1))?;
            if r != sys::AMF_OK {
                return Err(engine_error("Flush", r));
            }
            self.drained = false;
            self.drain_pending = false;
        }
        let keyframe = idr || self.since_idr + 1 >= self.gop;
        let staged = self.staged[slot]
            .take()
            .ok_or(EngineError::Broken("encode without an uploaded surface"))?;
        let surface = staged.surface.ptr();
        let stamp = i64::try_from(token).unwrap_or(i64::MAX);
        if let Err(e) = self
            .set_surface(surface, sys::TOKEN, Value::Int(stamp))
            .and_then(|()| self.mark_idr(surface, keyframe))
        {
            let StagedSurface {
                surface,
                host_buffer,
            } = staged;
            drop(surface);
            if let Some(buf) = host_buffer {
                self.recycle_host_buffer(buf);
            }
            return Err(e);
        }
        // SAFETY: a live surface owned by this engine.
        unsafe {
            let _ = vcall!(surface, SetPts, stamp.saturating_mul(self.duration));
            let _ = vcall!(surface, SetDuration, self.duration);
        }
        // SAFETY: an initialised component; a surface is an `AMFData` (its vtable
        // starts with the `AMFData` entries) and AMF adds its own reference.
        let r = unsafe { vcall!(component, SubmitInput, surface.cast::<sys::AMFData>()) }
            .map_err(|m| EngineError::Failed(m, -1))?;
        if r != sys::AMF_OK {
            let StagedSurface {
                surface,
                host_buffer,
            } = staged;
            drop(surface);
            if let Some(buf) = host_buffer {
                self.recycle_host_buffer(buf);
            }
            return Err(engine_error("SubmitInput", r));
        }
        if staged.host_buffer.is_some() {
            self.in_flight.push(staged);
        }
        self.since_idr = if keyframe { 0 } else { self.since_idr + 1 };
        Ok(())
    }

    fn output(&mut self, _slot: usize, wait: bool) -> Result<Option<Output>, EngineError> {
        let component = self.component();
        let deadline = Instant::now() + WAIT;
        let data = loop {
            self.try_drain()?;
            let blocks = if wait {
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return Err(EngineError::Broken(
                        "AMF did not finish a picture within 10 s",
                    ));
                }
                let ms = i64::try_from(left.as_millis()).unwrap_or(i64::MAX);
                self.arm_query_timeout(ms.max(1))
            } else {
                self.arm_query_timeout(0)
            };
            let mut raw: *mut sys::AMFData = ptr::null_mut();
            // SAFETY: an initialised component and a valid out-pointer. With a
            // positive QueryTimeout the call blocks in the driver.
            let r = unsafe { vcall!(component, QueryOutput, &mut raw) }
                .map_err(|m| EngineError::Failed(m, -1))?;
            let data = Com::new(raw);
            match (r, data) {
                (sys::AMF_OK, Some(d)) => break d,
                (sys::AMF_OK | sys::AMF_REPEAT, None) if !wait => return Ok(None),
                (sys::AMF_OK | sys::AMF_REPEAT, None) if Instant::now() < deadline => {
                    if !blocks {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                }
                (sys::AMF_OK | sys::AMF_REPEAT, None) => {
                    return Err(EngineError::Broken(
                        "AMF did not finish a picture within 10 s",
                    ));
                }
                (sys::AMF_EOF, _) => {
                    return Err(EngineError::Broken(
                        "AMF drained without the expected picture",
                    ));
                }
                (r, _) => return Err(engine_error("QueryOutput", r)),
            }
        };
        // SAFETY: live output data from `QueryOutput`.
        let token = unsafe { int_property!(data.ptr(), sys::TOKEN) }
            .and_then(|t| u64::try_from(t).ok())
            .ok_or(EngineError::Broken("AMF output without its token"))?;
        // SAFETY: as above.
        let kind = unsafe { int_property!(data.ptr(), self.names.output_data_type) };
        // IDR is 0 for both encoders.
        let keyframe = kind == Some(i64::from(sys::AMF_VIDEO_ENCODER_OUTPUT_DATA_TYPE_IDR));
        let mut raw: *mut core::ffi::c_void = ptr::null_mut();
        // SAFETY: live data, a valid IID and out-pointer.
        let r = unsafe { vcall!(data.ptr(), QueryInterface, &sys::IID_AMF_BUFFER, &mut raw) }
            .map_err(|m| EngineError::Failed(m, -1))?;
        let buffer = Com::new(raw.cast::<sys::AMFBuffer>())
            .filter(|_| r == sys::AMF_OK)
            .ok_or(EngineError::Broken("AMF output is not a buffer"))?;
        let data = buffer_bytes(&buffer).map_err(|m| EngineError::Failed(m, -1))?;
        if data.is_empty() {
            return Err(EngineError::Broken("AMF returned an empty picture"));
        }
        self.reclaim_host_buffers();
        Ok(Some(Output {
            data,
            keyframe,
            token,
        }))
    }

    fn end_of_stream(&mut self) -> Result<(), EngineError> {
        if self.drained {
            return Ok(());
        }
        self.drained = true;
        self.drain_pending = true;
        self.try_drain()
    }

    fn set_rate_control(&mut self, rc: Rc) -> Result<(), EngineError> {
        let component = self.component();
        for (name, value) in params::rate_properties(&self.plan, rc, true) {
            // SAFETY: an initialised component and a NUL-terminated name; rate
            // properties are dynamic (changed while encoding).
            let r = unsafe { set_property!(component, name, variant(value)) }
                .map_err(|m| EngineError::Failed(m, -1))?;
            match r {
                sys::AMF_OK => {}
                sys::AMF_INVALID_ARG
                | sys::AMF_OUT_OF_RANGE
                | sys::AMF_NOT_SUPPORTED
                | sys::AMF_ACCESS_DENIED => {
                    return Err(EngineError::Unsupported);
                }
                other => return Err(engine_error("SetProperty", other)),
            }
        }
        Ok(())
    }
}

impl Drop for AmfEngine {
    fn drop(&mut self) {
        // Staged surfaces first (AMF keeps its own references to queued ones), then
        // terminate the component (releasing AMF's references to in-flight surfaces),
        // then drop our remaining in-flight surfaces and their host buffers before
        // the context goes.
        self.staged = Default::default();
        if let Some(component) = self.component.take() {
            // SAFETY: an initialised component, terminated once; its queued work is
            // discarded and its references to surfaces released.
            let _ = unsafe { vcall!(component.ptr(), Terminate) };
            drop(component);
        }
        self.in_flight.clear();
        self.free_host_buffers.clear();
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

    use super::*;
    use rbs_codec::{KeyframeInterval, RateControl, VideoEncoderConfig};
    use rbs_codec_hw::plan;
    use rbs_core::media::MemoryKind;
    use rbs_core::timing::FrameRate;

    #[test]
    fn host_surface_pool_reuses_buffers_across_frames() {
        let Ok(caps) = probe() else {
            return;
        };
        if caps.codec(CodecId::H264).is_none() {
            return;
        }
        let format = VideoFormat::new(
            Size::new(320, 240),
            PixelFormat::Nv12,
            ColorSpace::BT709_LIMITED,
        );
        let config = VideoEncoderConfig::new(
            CodecId::H264,
            format,
            FrameRate::FPS_60,
            MemoryKind::System,
            RateControl::Cbr {
                bitrate_bps: 1_000_000,
            },
        )
        .with_keyframe_interval(KeyframeInterval::Frames(30));
        let plan = plan::plan(&config, &caps).unwrap();
        let (mut engine, _) = AmfEngine::open(&plan).unwrap();
        let frame = black_frame(&plan).unwrap();

        for i in 0..20u64 {
            let slot = (i as usize) % engine.slots;
            engine.upload(slot, &frame).unwrap();
            engine.encode(slot, i + 1, i == 0).unwrap();
            let _ = engine.output(slot, true).unwrap();
        }
        engine.end_of_stream().unwrap();
        engine.reclaim_host_buffers();

        assert!(
            !engine.host_native_refused,
            "AMF driver should accept CreateSurfaceFromHostNative"
        );
        // Priming picture + steady-state frames must stay bounded by slots + 1.
        assert!(
            engine.host_allocs <= engine.slots + 1,
            "expected pooled reuse (<= {} allocs), got {}",
            engine.slots + 1,
            engine.host_allocs
        );
        assert!(
            !engine.free_host_buffers.is_empty(),
            "reclaimed host buffers should return to the free pool"
        );
    }
}
