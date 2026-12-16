//! The NVENC engine: one CUDA context and one NVENC session in synchronous mode
//! (Linux has no asynchronous mode; one code path for both platforms), with
//! NVENC-allocated input buffers that system-memory frames are copied into, or, for
//! native input, exported D3D12 buffers read in place (`crate::native`, ADR-0147).
//!
//! Every call that touches the session pushes the session's CUDA context on the
//! calling thread and pops it afterwards, so the session can move between threads
//! (it is used by one thread at a time; the port's `VideoEncoder: Send`).

use core::ffi::{c_char, c_int, c_void};
use std::ptr;

use rbs_codec::CreateError;
use rbs_core::media::{CodecId, PixelFormat, SystemFrame, VideoFrame};

use rbs_codec_hw::copy::{DstPlane, copy_420, plane_sizes};
use rbs_codec_hw::device::{CodecCaps, DeviceCaps, Profiles};
use rbs_codec_hw::plan::{Plan, Preset, Profile, Rc};
use rbs_codec_hw::session::{Engine, EngineError, Output, max_b_frames_for_slots};

use crate::loader::{Api, api};
use crate::native::{Attached, Native};
use crate::sys::{self, cuda};
use crate::{FRAMES_IN_FLIGHT, FRAMES_IN_FLIGHT_B_FRAMES as MAX_SLOTS};

/// Returns the function pointer, or a typed error when the driver did not fill it.
fn f<T: Copy>(entry: Option<T>, name: &'static str) -> Result<T, EngineError> {
    entry.ok_or(EngineError::Failed(name, -1))
}

/// Maps an NVENC status to the engine's error.
fn status(call: &'static str, s: sys::NVENCSTATUS) -> Result<(), EngineError> {
    match s {
        sys::NV_ENC_SUCCESS => Ok(()),
        sys::NV_ENC_ERR_ENCODER_BUSY | sys::NV_ENC_ERR_LOCK_BUSY => Err(EngineError::Busy),
        sys::NV_ENC_ERR_DEVICE_NOT_EXIST => Err(EngineError::DeviceLost),
        other => Err(EngineError::Failed(call, i64::from(other))),
    }
}

fn create_error(call: &'static str, s: sys::NVENCSTATUS) -> CreateError {
    match s {
        // GeForce boards limit concurrent sessions; opening one more fails like this.
        sys::NV_ENC_ERR_OUT_OF_MEMORY | sys::NV_ENC_ERR_INCOMPATIBLE_CLIENT_KEY => {
            CreateError::ResourceExhausted
        }
        sys::NV_ENC_ERR_UNSUPPORTED_PARAM
        | sys::NV_ENC_ERR_INVALID_PARAM
        | sys::NV_ENC_ERR_UNSUPPORTED_DEVICE
        | sys::NV_ENC_ERR_NO_ENCODE_DEVICE => CreateError::Unsupported {
            what: format!("{call} refused the configuration (status {s})"),
        },
        _ => CreateError::Device(format!("{call} failed with status {s}")),
    }
}

/// The CUDA context current on this thread until dropped.
struct Current {
    pop: cuda::CtxPopCurrentFn,
    /// Not `Send`: the pop must run on the thread that pushed.
    _thread: std::marker::PhantomData<*const ()>,
}

impl Drop for Current {
    fn drop(&mut self) {
        let mut popped: cuda::CUcontext = ptr::null_mut();
        // SAFETY: a context was pushed on this thread by `Device::push`, which created
        // this guard; the guard is not `Send`, so this runs on the same thread.
        let _ = unsafe { (self.pop)(&mut popped) };
    }
}

/// A CUDA context and the NVENC session opened on it. Dropping destroys both.
struct Device {
    api: &'static Api,
    ctx: cuda::CUcontext,
    encoder: *mut c_void,
}

impl Device {
    /// Creates a context on CUDA device `ordinal` and opens an NVENC session on it.
    fn open(api: &'static Api, ordinal: c_int) -> Result<Self, CreateError> {
        let c = &api.cuda;
        let mut dev: cuda::CUdevice = 0;
        // SAFETY: valid out-pointer; `cuInit` succeeded when the API was loaded.
        let r = unsafe { (c.device_get)(&mut dev, ordinal) };
        if r != cuda::CUDA_SUCCESS {
            return Err(CreateError::Device(format!(
                "cuDeviceGet({ordinal}) failed ({r})"
            )));
        }
        let mut ctx: cuda::CUcontext = ptr::null_mut();
        // SAFETY: valid out-pointer and device. The new context becomes current on
        // this thread; it is popped right below.
        let r = unsafe { (c.ctx_create)(&mut ctx, cuda::CU_CTX_SCHED_BLOCKING_SYNC, dev) };
        if r != cuda::CUDA_SUCCESS {
            return Err(CreateError::Device(format!("cuCtxCreate failed ({r})")));
        }
        let mut popped: cuda::CUcontext = ptr::null_mut();
        // SAFETY: `cuCtxCreate` pushed `ctx` on this thread.
        let _ = unsafe { (c.ctx_pop)(&mut popped) };
        let mut device = Device {
            api,
            ctx,
            encoder: ptr::null_mut(),
        };
        let open = f(
            api.nvenc.0.nvEncOpenEncodeSessionEx,
            "nvEncOpenEncodeSessionEx",
        )
        .map_err(|_| CreateError::Device("nvEncOpenEncodeSessionEx missing".into()))?;
        let mut params = sys::NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS {
            version: sys::NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS_VER,
            deviceType: sys::NV_ENC_DEVICE_TYPE_CUDA,
            device: ctx,
            apiVersion: sys::API_VERSION,
            ..Default::default()
        };
        let mut encoder: *mut c_void = ptr::null_mut();
        let _current = device
            .push()
            .map_err(|_| CreateError::Device("cuCtxPushCurrent".into()))?;
        // SAFETY: `params` is a valid, versioned parameter block naming a live CUDA
        // context; `encoder` is a valid out-pointer.
        let s = unsafe { open(&mut params, &mut encoder) };
        if s != sys::NV_ENC_SUCCESS || encoder.is_null() {
            return Err(create_error("nvEncOpenEncodeSessionEx", s));
        }
        device.encoder = encoder;
        Ok(device)
    }

    fn push(&self) -> Result<Current, EngineError> {
        // SAFETY: `ctx` is a live context owned by this device.
        let r = unsafe { (self.api.cuda.ctx_push)(self.ctx) };
        if r != cuda::CUDA_SUCCESS {
            return Err(EngineError::DeviceLost);
        }
        Ok(Current {
            pop: self.api.cuda.ctx_pop,
            _thread: std::marker::PhantomData,
        })
    }

    fn caps(&self, codec: sys::GUID, cap: sys::NV_ENC_CAPS) -> i64 {
        let Ok(get) = f(self.api.nvenc.0.nvEncGetEncodeCaps, "nvEncGetEncodeCaps") else {
            return 0;
        };
        let mut param = sys::NV_ENC_CAPS_PARAM {
            version: sys::NV_ENC_CAPS_PARAM_VER,
            capsToQuery: cap,
            ..Default::default()
        };
        let mut value: c_int = 0;
        // SAFETY: open session, valid parameter block and out-pointer.
        let s = unsafe { get(self.encoder, codec, &mut param, &mut value) };
        if s == sys::NV_ENC_SUCCESS {
            i64::from(value)
        } else {
            0
        }
    }

    fn codec_guids(&self) -> Vec<sys::GUID> {
        let funcs = &self.api.nvenc.0;
        let (Ok(count_fn), Ok(list_fn)) = (
            f(funcs.nvEncGetEncodeGUIDCount, "nvEncGetEncodeGUIDCount"),
            f(funcs.nvEncGetEncodeGUIDs, "nvEncGetEncodeGUIDs"),
        ) else {
            return Vec::new();
        };
        let mut count = 0u32;
        // SAFETY: open session, valid out-pointer.
        if unsafe { count_fn(self.encoder, &mut count) } != sys::NV_ENC_SUCCESS {
            return Vec::new();
        }
        let mut guids = vec![sys::GUID::default(); count.min(64) as usize];
        let mut filled = 0u32;
        // SAFETY: `guids` has room for `guids.len()` GUIDs, passed as the array size.
        let s = unsafe {
            list_fn(
                self.encoder,
                guids.as_mut_ptr(),
                guids.len() as u32,
                &mut filled,
            )
        };
        if s != sys::NV_ENC_SUCCESS {
            return Vec::new();
        }
        guids.truncate(filled as usize);
        guids
    }

    fn input_formats(&self, codec: sys::GUID) -> Vec<sys::NV_ENC_BUFFER_FORMAT> {
        let funcs = &self.api.nvenc.0;
        let (Ok(count_fn), Ok(list_fn)) = (
            f(funcs.nvEncGetInputFormatCount, "nvEncGetInputFormatCount"),
            f(funcs.nvEncGetInputFormats, "nvEncGetInputFormats"),
        ) else {
            return Vec::new();
        };
        let mut count = 0u32;
        // SAFETY: open session, valid out-pointer.
        if unsafe { count_fn(self.encoder, codec, &mut count) } != sys::NV_ENC_SUCCESS {
            return Vec::new();
        }
        let mut formats = vec![0; count.min(64) as usize];
        let mut filled = 0u32;
        // SAFETY: `formats` has room for `formats.len()` entries.
        let s = unsafe {
            list_fn(
                self.encoder,
                codec,
                formats.as_mut_ptr(),
                formats.len() as u32,
                &mut filled,
            )
        };
        if s != sys::NV_ENC_SUCCESS {
            return Vec::new();
        }
        formats.truncate(filled as usize);
        formats
    }

    fn name(&self, ordinal: c_int) -> String {
        let c = &self.api.cuda;
        let mut dev: cuda::CUdevice = 0;
        let mut name = [0 as c_char; 128];
        // SAFETY: valid out-pointers; `name` has the length passed.
        let ok = unsafe {
            (c.device_get)(&mut dev, ordinal) == cuda::CUDA_SUCCESS
                && (c.device_get_name)(name.as_mut_ptr(), name.len() as c_int - 1, dev)
                    == cuda::CUDA_SUCCESS
        };
        if !ok {
            return format!("CUDA device {ordinal}");
        }
        let bytes: Vec<u8> = name
            .iter()
            .take_while(|c| **c != 0)
            .map(|c| *c as u8)
            .collect();
        String::from_utf8_lossy(&bytes).into_owned()
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        if !self.encoder.is_null() {
            if let (Ok(_current), Some(destroy)) =
                (self.push(), self.api.nvenc.0.nvEncDestroyEncoder)
            {
                // SAFETY: the session is open and owned by this device; every buffer
                // of it was destroyed by its owner before (field order of `NvencEngine`).
                let _ = unsafe { destroy(self.encoder) };
            }
        }
        // SAFETY: the context was created by `Device::open`, is not current on any
        // thread (every push is popped) and is destroyed exactly once.
        let _ = unsafe { (self.api.cuda.ctx_destroy)(self.ctx) };
    }
}

/// Documented minimum picture size when the driver does not report one, even sides.
fn min_side(codec: CodecId) -> (u32, u32) {
    match codec {
        CodecId::H264 => (146, 50),
        CodecId::Av1 => (160, 64),
        _ => (130, 34),
    }
}

fn codec_guid(codec: CodecId) -> Option<sys::GUID> {
    match codec {
        CodecId::H264 => Some(sys::NV_ENC_CODEC_H264_GUID),
        CodecId::Hevc => Some(sys::NV_ENC_CODEC_HEVC_GUID),
        CodecId::Av1 => Some(sys::NV_ENC_CODEC_AV1_GUID),
        _ => None,
    }
}

/// Reads what CUDA device `ordinal` encodes. `Ok` with no codecs when the driver is
/// missing or the device has no NVENC; `Err` only when probing itself failed.
pub(crate) fn probe(ordinal: c_int) -> Result<DeviceCaps, String> {
    let Ok(api) = api() else {
        return Ok(DeviceCaps::default());
    };
    let mut count: c_int = 0;
    // SAFETY: valid out-pointer; `cuInit` succeeded.
    let r = unsafe { (api.cuda.device_get_count)(&mut count) };
    if r != cuda::CUDA_SUCCESS || count <= ordinal {
        return Ok(DeviceCaps::default());
    }
    let device = match Device::open(api, ordinal) {
        Ok(d) => d,
        // No encoder on this board: nothing to offer, for good.
        Err(CreateError::Unsupported { .. }) => return Ok(DeviceCaps::default()),
        // No free session or context right now: the caller probes again later.
        Err(e) => return Err(e.to_string()),
    };
    let _current = device
        .push()
        .map_err(|_| "cuCtxPushCurrent failed".to_string())?;
    let guids = device.codec_guids();
    let mut codecs = Vec::new();
    for codec in [CodecId::H264, CodecId::Hevc, CodecId::Av1] {
        let Some(guid) = codec_guid(codec) else {
            continue;
        };
        if !guids.iter().any(|g| sys::same_guid(g, &guid)) {
            continue;
        }
        let formats = device.input_formats(guid);
        if !formats.contains(&sys::NV_ENC_BUFFER_FORMAT_NV12) {
            continue;
        }
        let cap = |c| device.caps(guid, c);
        let side =
            |v: i64, fallback: u32| u32::try_from(v).ok().filter(|v| *v > 0).unwrap_or(fallback);
        let modes = cap(sys::NV_ENC_CAPS_SUPPORTED_RATECONTROL_MODES);
        codecs.push(CodecCaps {
            codec,
            // Older drivers do not report minimums. Documented NVENC limits, rounded
            // up to even sides: 146x50 (H.264), 130x34 (HEVC), 160x64 (AV1).
            width: (
                side(cap(sys::NV_ENC_CAPS_WIDTH_MIN), min_side(codec).0),
                side(cap(sys::NV_ENC_CAPS_WIDTH_MAX), 0),
            ),
            height: (
                side(cap(sys::NV_ENC_CAPS_HEIGHT_MIN), min_side(codec).1),
                side(cap(sys::NV_ENC_CAPS_HEIGHT_MAX), 0),
            ),
            mb_per_sec: u64::try_from(cap(sys::NV_ENC_CAPS_MB_PER_SEC_MAX)).unwrap_or(0),
            profiles: match codec {
                CodecId::H264 => Profiles::H264_ALL,
                CodecId::Av1 => Profiles::AV1_MAIN,
                _ if cap(sys::NV_ENC_CAPS_SUPPORT_10BIT_ENCODE) != 0
                    && formats.contains(&sys::NV_ENC_BUFFER_FORMAT_YUV420_10BIT) =>
                {
                    Profiles::HEVC_ALL
                }
                _ => Profiles::HEVC_MAIN,
            },
            // A zero mask means the driver does not report modes; every NVENC
            // generation has CBR and VBR. Constant quality is VBR with a target.
            cbr: modes == 0 || modes & i64::from(sys::NV_ENC_PARAMS_RC_CBR) != 0,
            vbr: modes == 0 || modes & i64::from(sys::NV_ENC_PARAMS_RC_VBR) != 0,
            quality: modes == 0 || modes & i64::from(sys::NV_ENC_PARAMS_RC_VBR) != 0,
            dynamic_bitrate: cap(sys::NV_ENC_CAPS_SUPPORT_DYN_BITRATE_CHANGE) != 0,
            // Filler data has no capability bit: every NVENC generation inserts it
            // with CBR.
            cbr_padding: true,
            // As many as the slots allow (ADR-0211 decision 6: 3 with 8 slots).
            b_frames: u32::try_from(cap(sys::NV_ENC_CAPS_NUM_MAX_BFRAMES))
                .unwrap_or(0)
                .min(max_b_frames_for_slots(FRAMES_IN_FLIGHT)),
        });
    }
    codecs.retain(|c| c.usable());
    Ok(DeviceCaps {
        name: device.name(ordinal),
        codecs,
        // Exported D3D12 buffers through CUDA external memory (ADR-0147). Linux reads
        // Vulkan memory later (opaque file descriptors).
        native_memory: if cfg!(windows) && api.interop.is_some() {
            vec![rbs_core::media::MemoryKind::D3d12Buffer]
        } else {
            Vec::new()
        },
    })
}

/// Fills `rc` from the plan's rate control, with the VBV of `vbv` (`Plan::vbv_bits`: a
/// low-latency plan holds two frame intervals, so no frame waits long to be sent).
fn apply_rc(rc: &mut sys::NV_ENC_RC_PARAMS, plan: Rc, vbv: impl Fn(u32) -> u32) {
    rc.version = sys::NV_ENC_RC_PARAMS_VER;
    match plan {
        Rc::Cbr { bitrate } => {
            rc.rateControlMode = sys::NV_ENC_PARAMS_RC_CBR;
            rc.averageBitRate = bitrate;
            rc.maxBitRate = bitrate;
            rc.vbvBufferSize = vbv(bitrate);
            rc.vbvInitialDelay = vbv(bitrate);
            rc.targetQuality = 0;
        }
        Rc::Vbr { average, max } => {
            rc.rateControlMode = sys::NV_ENC_PARAMS_RC_VBR;
            rc.averageBitRate = average;
            rc.maxBitRate = max;
            rc.vbvBufferSize = vbv(max);
            rc.vbvInitialDelay = vbv(max);
            rc.targetQuality = 0;
        }
        Rc::Quality { level } => {
            rc.rateControlMode = sys::NV_ENC_PARAMS_RC_VBR;
            rc.averageBitRate = 0;
            rc.maxBitRate = 0;
            rc.vbvBufferSize = 0;
            rc.vbvInitialDelay = 0;
            // NVENC reads 0 as "automatic", so level 0 (best) becomes 1.
            rc.targetQuality = level.max(1);
            rc.targetQualityLSB = 0;
        }
    }
    // No look-ahead: it delays output and would make `encode` return
    // NV_ENC_ERR_NEED_MORE_INPUT.
    rc.set_enableLookahead(0);
}

/// Quality-per-bit tools on top of the preset (perf audit E-08, owner 2026-12-16):
/// spatial adaptive quantisation and a quarter-resolution first pass, as OBS uses by
/// default. Both are set once at open and kept by rate-control changes. Low-latency
/// sessions (guest share) keep the preset's own choice: a second pass adds encode
/// time to every frame. Temporal AQ and look-ahead stay off: both make NVENC hold
/// frames back.
fn apply_quality_tools(rc: &mut sys::NV_ENC_RC_PARAMS, low_latency: bool) {
    if low_latency {
        return;
    }
    rc.set_enableAQ(1);
    // 0 lets the driver pick the strength (1 gentlest ..= 15 strongest).
    rc.set_aqStrength(0);
    rc.multiPass = sys::NV_ENC_TWO_PASS_QUARTER_RESOLUTION;
}

/// Fills the codec member of `config`'s union for `plan.codec`: GOP, parameter sets in
/// band, filler data, B-frames not used as references (ADR-0211) and the colour
/// description.
fn apply_codec(config: &mut sys::NV_ENC_CONFIG, plan: &Plan) {
    match plan.codec {
        CodecId::Av1 => {
            // SAFETY: the preset filled the AV1 member of the union for the AV1
            // codec GUID; it is the only member used.
            let av1 = unsafe { &mut config.encodeCodecConfig.av1Config };
            av1.level = sys::NV_ENC_LEVEL_AV1_AUTOSELECT;
            av1.tier = 0;
            av1.idrPeriod = plan.gop;
            // Low-overhead OBUs (each with a size), sequence header repeated on
            // every key frame, so a keyframe starts a decodable stream. Annex B
            // length prefixes are a different framing and stay off.
            av1.set_outputAnnexBFormat(0);
            av1.set_enableTimingInfo(0);
            av1.set_disableSeqHdr(0);
            av1.set_repeatSeqHdr(1);
            av1.set_enableBitstreamPadding(u32::from(plan.cbr_padding));
            av1.set_chromaFormatIDC(1);
            av1.useBFramesAsRef = sys::NV_ENC_BFRAME_REF_MODE_DISABLED;
            av1.colorPrimaries = u32::from(plan.color.primaries);
            av1.transferCharacteristics = u32::from(plan.color.transfer);
            av1.matrixCoefficients = u32::from(plan.color.matrix);
            av1.colorRange = u32::from(plan.color.full_range);
        }
        CodecId::H264 => {
            // SAFETY: the preset filled the H.264 member of the union for the
            // H.264 codec GUID; it is the only member used.
            let h264 = unsafe { &mut config.encodeCodecConfig.h264Config };
            h264.idrPeriod = plan.gop;
            // Parameter sets in band with every IDR, so any IDR starts a decodable
            // stream (Annex B consumers such as MPEG-TS need them).
            h264.set_repeatSPSPPS(1);
            h264.set_outputAUD(0);
            h264.set_enableFillerDataInsertion(u32::from(plan.cbr_padding));
            h264.chromaFormatIDC = 1;
            if plan.profile == Profile::H264Baseline {
                h264.entropyCodingMode = sys::NV_ENC_H264_ENTROPY_CODING_MODE_CAVLC;
            }
            // B-frames are not references, so a picture comes out at most
            // `b_frames` places late (ADR-0211 decision 7).
            h264.useBFramesAsRef = sys::NV_ENC_BFRAME_REF_MODE_DISABLED;
            apply_vui(&mut h264.h264VUIParameters, plan);
        }
        _ => {
            // SAFETY: as above, for HEVC.
            let hevc = unsafe { &mut config.encodeCodecConfig.hevcConfig };
            hevc.idrPeriod = plan.gop;
            hevc.set_repeatSPSPPS(1);
            hevc.set_outputAUD(0);
            hevc.set_enableFillerDataInsertion(u32::from(plan.cbr_padding));
            hevc.set_chromaFormatIDC(1);
            hevc.set_pixelBitDepthMinus8(if plan.ten_bit { 2 } else { 0 });
            hevc.useBFramesAsRef = sys::NV_ENC_BFRAME_REF_MODE_DISABLED;
            apply_vui(&mut hevc.hevcVUIParameters, plan);
        }
    }
}

fn apply_vui(vui: &mut sys::NV_ENC_CONFIG_H264_VUI_PARAMETERS, plan: &Plan) {
    vui.videoSignalTypePresentFlag = 1;
    vui.videoFormat = sys::NV_ENC_VUI_VIDEO_FORMAT_UNSPECIFIED;
    vui.videoFullRangeFlag = u32::from(plan.color.full_range);
    vui.colourDescriptionPresentFlag = 1;
    vui.colourPrimaries = u32::from(plan.color.primaries);
    vui.transferCharacteristics = u32::from(plan.color.transfer);
    vui.colourMatrix = u32::from(plan.color.matrix);
}

/// One NVENC session with its buffers.
pub(crate) struct NvencEngine {
    /// Input buffers (system memory, NVENC-allocated), one per slot; null for native
    /// input.
    inputs: [sys::NV_ENC_INPUT_PTR; MAX_SLOTS],
    /// Native input (ADR-0147): imported buffers and fences; `None` for system memory.
    native: Option<Native>,
    /// The mapped native buffer each slot encodes, until its output was read.
    attached: [Option<Attached>; MAX_SLOTS],
    /// Bitstream buffers, one per slot.
    outputs: [sys::NV_ENC_OUTPUT_PTR; MAX_SLOTS],
    /// Pitch the last lock of each input buffer reported.
    pitches: [u32; MAX_SLOTS],
    /// Slots encoded but not yet read back.
    pending: [bool; MAX_SLOTS],
    /// Pending slots whose picture NVENC no longer holds back: an encode call queued
    /// them or came after them and returned success, or end-of-stream was sent
    /// (ADR-0211 decision 5). Only these may be locked.
    ready: [bool; MAX_SLOTS],
    /// Token of each slot's last encode, so `Drop` reads pending slots back in
    /// submission order (NVENC requires bitstreams to be locked in that order).
    tokens: [u64; MAX_SLOTS],
    /// Slots in use: [`FRAMES_IN_FLIGHT`], or [`MAX_SLOTS`] with B-frames.
    slots: usize,
    /// Successful encode calls (and end-of-stream) so far.
    epoch: u64,
    /// The `epoch` that made each slot ready.
    ready_epoch: [u64; MAX_SLOTS],
    buffer_format: sys::NV_ENC_BUFFER_FORMAT,
    pixel_format: PixelFormat,
    width: u32,
    height: u32,
    /// The plan the session was opened with (its VBV for reconfiguration).
    plan: Plan,
    /// Initialisation parameters, kept for reconfiguration; `encodeConfig` points at
    /// `config` (both boxed, so the pointer stays valid when the engine moves).
    init: Box<sys::NV_ENC_INITIALIZE_PARAMS>,
    config: Box<sys::NV_ENC_CONFIG>,
    /// Declared last: dropped after the buffers above are destroyed in `Drop`.
    device: Device,
}

// SAFETY: the raw pointers are NVENC handles owned by this engine. NVENC sessions may
// be used from any thread as long as calls are not concurrent (`&mut self` ensures
// that) and the session's CUDA context is current, which every call arranges by
// pushing it (`Device::push`).
unsafe impl Send for NvencEngine {}

impl NvencEngine {
    /// Opens a session for `plan` on CUDA device `ordinal`. Returns the engine and the
    /// Annex B parameter sets (extradata). With `native`, the session reads exported D3D12
    /// buffers in place (ADR-0147) and allocates no input buffers.
    pub(crate) fn open(
        ordinal: c_int,
        plan: &Plan,
        native: bool,
    ) -> Result<(Self, Vec<u8>), CreateError> {
        let api = api().map_err(|e| CreateError::Unsupported { what: e.into() })?;
        let device = Device::open(api, ordinal)?;
        let funcs = &api.nvenc.0;
        let missing = |name: &str| CreateError::Device(format!("{name} missing"));
        let codec = codec_guid(plan.codec).ok_or_else(|| CreateError::Unsupported {
            what: format!("codec {}", plan.codec),
        })?;
        // P1 (fastest) ..= P7 (best).
        let preset = sys::NV_ENC_PRESET_GUIDS[match plan.preset {
            Preset::Speed => 1,
            Preset::Balanced => 3,
            Preset::Quality => 4,
        }];
        let tuning = if plan.low_latency {
            sys::NV_ENC_TUNING_INFO_LOW_LATENCY
        } else {
            sys::NV_ENC_TUNING_INFO_HIGH_QUALITY
        };
        let buffer_format = if plan.ten_bit {
            sys::NV_ENC_BUFFER_FORMAT_YUV420_10BIT
        } else {
            sys::NV_ENC_BUFFER_FORMAT_NV12
        };

        let _current = device
            .push()
            .map_err(|_| CreateError::Device("cuCtxPushCurrent".into()))?;
        let preset_config = f(funcs.nvEncGetEncodePresetConfigEx, "")
            .map_err(|_| missing("nvEncGetEncodePresetConfigEx"))?;
        let mut presets = Box::new(sys::NV_ENC_PRESET_CONFIG {
            version: sys::NV_ENC_PRESET_CONFIG_VER,
            ..Default::default()
        });
        presets.presetCfg.version = sys::NV_ENC_CONFIG_VER;
        // SAFETY: open session; `presets` is a versioned block the call fills.
        let s = unsafe { preset_config(device.encoder, codec, preset, tuning, &mut *presets) };
        if s != sys::NV_ENC_SUCCESS {
            return Err(create_error("nvEncGetEncodePresetConfigEx", s));
        }
        let mut config = Box::new(presets.presetCfg);
        config.version = sys::NV_ENC_CONFIG_VER;
        config.profileGUID = match plan.profile {
            Profile::H264Baseline => sys::NV_ENC_H264_PROFILE_BASELINE_GUID,
            Profile::H264Main => sys::NV_ENC_H264_PROFILE_MAIN_GUID,
            Profile::H264High => sys::NV_ENC_H264_PROFILE_HIGH_GUID,
            Profile::HevcMain => sys::NV_ENC_HEVC_PROFILE_MAIN_GUID,
            Profile::HevcMain10 => sys::NV_ENC_HEVC_PROFILE_MAIN10_GUID,
            Profile::Av1Main => sys::NV_ENC_AV1_PROFILE_MAIN_GUID,
        };
        config.gopLength = plan.gop;
        // `b_frames` B-frames between reference frames (ADR-0211); 1 means P frames
        // only. NVENC then holds frames back (`NV_ENC_ERR_NEED_MORE_INPUT`).
        config.frameIntervalP = i32::try_from(plan.b_frames.saturating_add(1)).unwrap_or(1);
        apply_rc(&mut config.rcParams, plan.rc, |peak| plan.vbv_bits(peak));
        apply_quality_tools(&mut config.rcParams, plan.low_latency);
        apply_codec(&mut config, plan);

        let mut init = Box::new(sys::NV_ENC_INITIALIZE_PARAMS {
            version: sys::NV_ENC_INITIALIZE_PARAMS_VER,
            encodeGUID: codec,
            presetGUID: preset,
            encodeWidth: plan.width,
            encodeHeight: plan.height,
            darWidth: plan.width,
            darHeight: plan.height,
            frameRateNum: plan.fps.0,
            frameRateDen: plan.fps.1,
            enableEncodeAsync: 0,
            enablePTD: 1,
            maxEncodeWidth: plan.width,
            maxEncodeHeight: plan.height,
            tuningInfo: tuning,
            bufferFormat: buffer_format,
            ..Default::default()
        });
        init.encodeConfig = &mut *config;
        let initialize =
            f(funcs.nvEncInitializeEncoder, "").map_err(|_| missing("nvEncInitializeEncoder"))?;
        // SAFETY: open session; `init` is versioned and points at a live `config`.
        let s = unsafe { initialize(device.encoder, &mut *init) };
        if s != sys::NV_ENC_SUCCESS {
            return Err(create_error("nvEncInitializeEncoder", s));
        }

        let mut engine = NvencEngine {
            inputs: [ptr::null_mut(); MAX_SLOTS],
            native: None,
            attached: [None; MAX_SLOTS],
            outputs: [ptr::null_mut(); MAX_SLOTS],
            pitches: [0; MAX_SLOTS],
            pending: [false; MAX_SLOTS],
            ready: [false; MAX_SLOTS],
            tokens: [0; MAX_SLOTS],
            slots: if plan.b_frames > 0 {
                MAX_SLOTS
            } else {
                FRAMES_IN_FLIGHT
            },
            epoch: 0,
            ready_epoch: [0; MAX_SLOTS],
            buffer_format,
            pixel_format: plan.pixel_format(),
            width: plan.width,
            height: plan.height,
            plan: *plan,
            init,
            config,
            device,
        };
        let create_input =
            f(funcs.nvEncCreateInputBuffer, "").map_err(|_| missing("nvEncCreateInputBuffer"))?;
        let create_output = f(funcs.nvEncCreateBitstreamBuffer, "")
            .map_err(|_| missing("nvEncCreateBitstreamBuffer"))?;
        if native {
            engine.native = Some(Native::open(
                api,
                engine.device.encoder,
                ordinal,
                plan.width,
                plan.height,
                buffer_format,
            )?);
        }
        for slot in 0..engine.slots {
            let mut output = sys::NV_ENC_CREATE_BITSTREAM_BUFFER {
                version: sys::NV_ENC_CREATE_BITSTREAM_BUFFER_VER,
                ..Default::default()
            };
            // SAFETY: initialised session; versioned block the call fills. On error the
            // engine's `Drop` destroys the buffers created so far.
            let s = unsafe { create_output(engine.device.encoder, &mut output) };
            if s != sys::NV_ENC_SUCCESS {
                return Err(create_error("nvEncCreateBitstreamBuffer", s));
            }
            engine.outputs[slot] = output.bitstreamBuffer;
            if native {
                continue;
            }
            let mut input = sys::NV_ENC_CREATE_INPUT_BUFFER {
                version: sys::NV_ENC_CREATE_INPUT_BUFFER_VER,
                width: plan.width,
                height: plan.height,
                bufferFmt: buffer_format,
                ..Default::default()
            };
            // SAFETY: initialised session; versioned block the call fills. On error
            // the engine's `Drop` destroys the buffers created so far.
            let s = unsafe { create_input(engine.device.encoder, &mut input) };
            if s != sys::NV_ENC_SUCCESS {
                return Err(create_error("nvEncCreateInputBuffer", s));
            }
            engine.inputs[slot] = input.inputBuffer;
        }

        let get_params =
            f(funcs.nvEncGetSequenceParams, "").map_err(|_| missing("nvEncGetSequenceParams"))?;
        let mut extradata = vec![0u8; 1024];
        let mut size = 0u32;
        let mut payload = sys::NV_ENC_SEQUENCE_PARAM_PAYLOAD {
            version: sys::NV_ENC_SEQUENCE_PARAM_PAYLOAD_VER,
            inBufferSize: extradata.len() as u32,
            spsppsBuffer: extradata.as_mut_ptr().cast(),
            outSPSPPSPayloadSize: &mut size,
            ..Default::default()
        };
        // SAFETY: initialised session; the buffer and size pointers are valid for the
        // sizes given.
        let s = unsafe { get_params(engine.device.encoder, &mut payload) };
        if s != sys::NV_ENC_SUCCESS {
            return Err(create_error("nvEncGetSequenceParams", s));
        }
        extradata.truncate((size as usize).min(1024));
        if extradata.is_empty() {
            return Err(CreateError::Device(
                "NVENC returned no parameter sets".into(),
            ));
        }
        drop(_current);
        Ok((engine, extradata))
    }

    fn encoder(&self) -> *mut c_void {
        self.device.encoder
    }

    /// Bytes per row and rows of each plane.
    fn planes(&self) -> [(usize, usize); 2] {
        plane_sizes(self.pixel_format, self.width, self.height).unwrap_or_default()
    }

    /// Reads back and unlocks the bitstream of `slot`, waiting until it is finished.
    ///
    /// Never uses `doNotWait`: in synchronous mode NVENC can return success for an
    /// unfinished picture with a size far beyond the buffer (seen on an RTX 4090,
    /// driver 610.88: 3,102,088 bytes for a 320x240 HEVC picture), so the size of a
    /// non-blocking lock cannot be trusted.
    fn lock_output(&mut self, slot: usize) -> Result<Output, EngineError> {
        let funcs = &self.device.api.nvenc.0;
        let lock = f(funcs.nvEncLockBitstream, "nvEncLockBitstream")?;
        let unlock = f(funcs.nvEncUnlockBitstream, "nvEncUnlockBitstream")?;
        let mut params = sys::NV_ENC_LOCK_BITSTREAM {
            version: sys::NV_ENC_LOCK_BITSTREAM_VER,
            outputBitstream: self.outputs[slot],
            ..Default::default()
        };
        params.set_doNotWait(0);
        // SAFETY: the bitstream buffer belongs to this session and has a picture
        // queued (`pending`).
        let s = unsafe { lock(self.encoder(), &mut params) };
        status("nvEncLockBitstream", s)?;
        let len = params.bitstreamSizeInBytes as usize;
        // A picture never needs more than twice the raw frame; a larger size is a
        // driver fault, refused instead of reading past the bitstream buffer.
        let [(row0, rows0), (row1, rows1)] = self.planes();
        let limit = 2 * (row0 * rows0 + row1 * rows1) + 64 * 1024;
        let data = if len > limit {
            // SAFETY: the buffer was locked above.
            let _ = unsafe { unlock(self.encoder(), self.outputs[slot]) };
            self.pending[slot] = false;
            self.ready[slot] = false;
            return Err(EngineError::Broken(
                "NVENC reported a picture larger than its buffer",
            ));
        } else if len == 0 || params.bitstreamBufferPtr.is_null() {
            Vec::new()
        } else {
            // SAFETY: while locked, `bitstreamBufferPtr` points at
            // `bitstreamSizeInBytes` bytes of encoded data owned by NVENC.
            unsafe { std::slice::from_raw_parts(params.bitstreamBufferPtr.cast::<u8>(), len) }
                .to_vec()
        };
        let keyframe = params.pictureType == sys::NV_ENC_PIC_TYPE_IDR;
        let token = params.outputTimeStamp;
        // SAFETY: the buffer was locked above.
        let s = unsafe { unlock(self.encoder(), self.outputs[slot]) };
        self.pending[slot] = false;
        self.ready[slot] = false;
        status("nvEncUnlockBitstream", s)?;
        if data.is_empty() {
            return Err(EngineError::Broken("NVENC returned an empty picture"));
        }
        Ok(Output {
            data,
            keyframe,
            token,
        })
    }

    /// Every queued picture is ready to lock: NVENC holds none back any more.
    fn all_ready(&mut self) {
        self.epoch += 1;
        for slot in 0..MAX_SLOTS {
            if self.pending[slot] && !self.ready[slot] {
                self.ready[slot] = true;
                self.ready_epoch[slot] = self.epoch;
            }
        }
    }

    /// The input slot of the frame submitted with `token`, while its encode is pending
    /// or its picture is being read.
    fn input_slot(&self, token: u64) -> Option<usize> {
        self.tokens.iter().position(|t| *t == token)
    }

    /// The slot's native buffer is no longer read: one use fewer (unmapped after the
    /// last). The context must be current.
    fn detach(&mut self, slot: usize) {
        if let (Some(native), Some(a)) = (self.native.as_mut(), self.attached[slot].take()) {
            native.release(self.device.encoder, a.handle);
        }
    }

    fn send_eos(&mut self) -> Result<(), EngineError> {
        let encode = f(
            self.device.api.nvenc.0.nvEncEncodePicture,
            "nvEncEncodePicture",
        )?;
        let mut pic = sys::NV_ENC_PIC_PARAMS {
            version: sys::NV_ENC_PIC_PARAMS_VER,
            encodePicFlags: sys::NV_ENC_PIC_FLAG_EOS,
            ..Default::default()
        };
        // SAFETY: an end-of-stream picture carries no buffers.
        status("nvEncEncodePicture", unsafe {
            encode(self.encoder(), &mut pic)
        })
    }
}

impl Engine for NvencEngine {
    fn slots(&self) -> usize {
        self.slots
    }

    /// Each slot owns its input buffer, written only by `upload` while unlocked and
    /// only read by the encoder (ADR-0146). Confirmed by the bit-exact hardware test
    /// `slow_reused_input_encodes_bit_exact` (tests/hardware.rs).
    fn keeps_input(&self) -> bool {
        true
    }

    fn upload(&mut self, slot: usize, frame: &SystemFrame) -> Result<(), EngineError> {
        let funcs = &self.device.api.nvenc.0;
        let lock = f(funcs.nvEncLockInputBuffer, "nvEncLockInputBuffer")?;
        let unlock = f(funcs.nvEncUnlockInputBuffer, "nvEncUnlockInputBuffer")?;
        let planes = self.planes();
        let _current = self.device.push()?;
        let mut params = sys::NV_ENC_LOCK_INPUT_BUFFER {
            version: sys::NV_ENC_LOCK_INPUT_BUFFER_VER,
            inputBuffer: self.inputs[slot],
            ..Default::default()
        };
        // SAFETY: the input buffer belongs to this session and is not queued (the
        // session never uploads into a slot in flight).
        status("nvEncLockInputBuffer", unsafe {
            lock(self.encoder(), &mut params)
        })?;
        let base = params.bufferDataPtr.cast::<u8>();
        let pitch = params.pitch as usize;
        let [(_, luma_rows), (_, chroma_rows)] = planes;
        let copied = !base.is_null() && {
            // The chroma plane follows `height` rows of luma at the same pitch.
            let luma_len = pitch * self.height as usize;
            // SAFETY: while locked, the buffer holds `height` luma rows and then the
            // chroma rows, `pitch` bytes each, and nothing else refers to it; the
            // two slices do not overlap. `luma_rows == height` for 4:2:0.
            let (luma, chroma) = unsafe {
                (
                    std::slice::from_raw_parts_mut(base, pitch * luma_rows),
                    std::slice::from_raw_parts_mut(base.add(luma_len), pitch * chroma_rows),
                )
            };
            copy_420(
                frame,
                [
                    DstPlane { data: luma, pitch },
                    DstPlane {
                        data: chroma,
                        pitch,
                    },
                ],
            )
        };
        // SAFETY: locked above.
        let s = unsafe { unlock(self.encoder(), self.inputs[slot]) };
        status("nvEncUnlockInputBuffer", s)?;
        if !copied {
            return Err(EngineError::Broken("frame planes do not match the session"));
        }
        self.pitches[slot] = params.pitch;
        Ok(())
    }

    /// Maps the exported buffer of `frame` for `slot` and makes NVENC's input stream wait
    /// for the frame's fence (ADR-0147 decision 7). Each buffer is imported once.
    fn attach_native(&mut self, slot: usize, frame: &VideoFrame) -> Result<(), EngineError> {
        let encoder = self.device.encoder;
        let Some(native) = self.native.as_mut() else {
            return Err(EngineError::Unsupported);
        };
        let _current = self.device.push()?;
        // A slot is attached once per encode; one left over from a failed encode goes.
        if let Some(old) = self.attached[slot].take() {
            native.release(encoder, old.handle);
        }
        let attached = native.attach(encoder, frame)?;
        self.pitches[slot] = attached.pitch;
        self.attached[slot] = Some(attached);
        Ok(())
    }

    fn encode(&mut self, slot: usize, token: u64, idr: bool) -> Result<(), EngineError> {
        let encode = f(
            self.device.api.nvenc.0.nvEncEncodePicture,
            "nvEncEncodePicture",
        )?;
        let _current = self.device.push()?;
        let input = match self.attached[slot] {
            Some(a) => a.input,
            None => self.inputs[slot],
        };
        if input.is_null() {
            return Err(EngineError::Broken("encode without an input"));
        }
        let mut pic = sys::NV_ENC_PIC_PARAMS {
            version: sys::NV_ENC_PIC_PARAMS_VER,
            inputWidth: self.width,
            inputHeight: self.height,
            inputPitch: self.pitches[slot],
            encodePicFlags: if idr {
                sys::NV_ENC_PIC_FLAG_FORCEIDR | sys::NV_ENC_PIC_FLAG_OUTPUT_SPSPPS
            } else {
                0
            },
            frameIdx: token as u32,
            inputTimeStamp: token,
            inputBuffer: input,
            outputBitstream: self.outputs[slot],
            bufferFmt: self.buffer_format,
            pictureStruct: sys::NV_ENC_PIC_STRUCT_FRAME,
            ..Default::default()
        };
        // SAFETY: both buffers belong to this session; the input holds the uploaded
        // frame and neither is queued.
        let s = unsafe { encode(self.encoder(), &mut pic) };
        if s == sys::NV_ENC_ERR_NEED_MORE_INPUT {
            // NVENC holds the frame back as a B-frame (ADR-0211): the bitstream is
            // queued and gets a picture once a later encode returns success.
            if self.plan.b_frames == 0 {
                // Without B-frames this means look-ahead, which is off.
                self.pending[slot] = true;
                self.tokens[slot] = token;
                return Err(EngineError::Broken("NVENC buffered a frame (look-ahead)"));
            }
            self.pending[slot] = true;
            self.ready[slot] = false;
            self.tokens[slot] = token;
            return Ok(());
        }
        if let Err(e) = status("nvEncEncodePicture", s) {
            // NVENC did not take the picture: its native buffer is not read.
            self.detach(slot);
            return Err(e);
        }
        self.pending[slot] = true;
        self.tokens[slot] = token;
        // Success codes this frame and every frame held back before it.
        self.all_ready();
        Ok(())
    }

    fn reorder_depth(&self) -> u32 {
        // AV1 temporal units come out in display order: a future frame is coded hidden
        // and shown later by reference, so pts never runs ahead of dts.
        if self.plan.codec == CodecId::Av1 {
            0
        } else {
            self.plan.b_frames
        }
    }

    fn output(&mut self, slot: usize, wait: bool) -> Result<Option<Output>, EngineError> {
        if !self.ready.get(slot).copied().unwrap_or(false) {
            // Locking a bitstream NVENC still holds back would block until more input
            // arrives, which never comes from this thread (ADR-0211 decision 5).
            if wait {
                return Err(EngineError::Broken("waited on a picture NVENC holds back"));
            }
            return Ok(None);
        }
        // A blocking lock is the only reliable one (`lock_output`). Without waiting,
        // the newest ready pictures stay in flight so NVENC encodes them while the
        // caller prepares the next frames; an older one was made ready before them and
        // NVENC finishes pictures in order, so locking it blocks for less than one
        // encode. With B-frames a success makes a whole group ready at once (a
        // reference and the frames held back for it).
        let finished = if self.plan.b_frames == 0 {
            newer_pending(&self.ready, &self.tokens, slot)
        } else {
            // Measured on the RTX 4090 at 1080p60 (ADR-0211): locking a group at once,
            // or once the next group was queued, waited 8 to 14 ms in every 4th
            // drain; NVENC has finished it once two later groups were queued.
            self.epoch >= self.ready_epoch[slot] + 2
        };
        if !wait && !finished {
            return Ok(None);
        }
        let _current = self.device.push()?;
        let output = self.lock_output(slot)?;
        // The picture is encoded: NVENC no longer reads its frame's native buffer. With
        // B-frames that is the frame named by the token, not this bitstream's slot.
        if let Some(input) = self.input_slot(output.token) {
            self.detach(input);
        }
        Ok(Some(output))
    }

    fn end_of_stream(&mut self) -> Result<(), EngineError> {
        let _current = self.device.push()?;
        self.send_eos()?;
        self.all_ready();
        Ok(())
    }

    fn set_rate_control(&mut self, rc: Rc) -> Result<(), EngineError> {
        let reconfigure = f(
            self.device.api.nvenc.0.nvEncReconfigureEncoder,
            "nvEncReconfigureEncoder",
        )?;
        let _current = self.device.push()?;
        let mut config = Box::new(*self.config);
        let plan = self.plan;
        apply_rc(&mut config.rcParams, rc, |peak| plan.vbv_bits(peak));
        let mut params = Box::new(sys::NV_ENC_RECONFIGURE_PARAMS {
            version: sys::NV_ENC_RECONFIGURE_PARAMS_VER,
            reInitEncodeParams: *self.init,
            ..Default::default()
        });
        params.reInitEncodeParams.encodeConfig = &mut *config;
        // SAFETY: initialised session; `params` is versioned and points at a live
        // configuration that differs from the current one only in rate control.
        let s = unsafe { reconfigure(self.encoder(), &mut *params) };
        if matches!(
            s,
            sys::NV_ENC_ERR_UNSUPPORTED_PARAM | sys::NV_ENC_ERR_INVALID_PARAM
        ) {
            // The device refused the new rate; the session keeps the old one.
            return Err(EngineError::Unsupported);
        }
        status("nvEncReconfigureEncoder", s)?;
        *self.config = *config;
        self.init.encodeConfig = &mut *self.config;
        Ok(())
    }
}

/// True when a slot other than `slot` is marked in `pending` (the engine passes its
/// ready bitstreams) and was submitted after `slot`.
fn newer_pending(pending: &[bool], tokens: &[u64], slot: usize) -> bool {
    let Some(&own) = tokens.get(slot) else {
        return false;
    };
    pending
        .iter()
        .zip(tokens)
        .enumerate()
        .any(|(s, (p, t))| s != slot && *p && *t > own)
}

impl Drop for NvencEngine {
    fn drop(&mut self) {
        let Ok(_current) = self.device.push() else {
            return;
        };
        // Let queued pictures finish before their buffers go away.
        if self.pending.iter().any(|p| *p) && self.send_eos().is_ok() {
            // Oldest first: at most `MAX_SLOTS` selection passes, no allocation.
            while let Some(slot) = (0..MAX_SLOTS)
                .filter(|s| self.pending[*s])
                .min_by_key(|s| self.tokens[*s])
            {
                if self.lock_output(slot).is_err() {
                    // `lock_output` clears `pending` only once the lock succeeded.
                    self.pending[slot] = false;
                }
            }
        }
        // Native input: every picture was read, so no buffer is read any more.
        for slot in 0..MAX_SLOTS {
            self.detach(slot);
        }
        let encoder = self.device.encoder;
        if let Some(native) = self.native.as_mut() {
            native.close(encoder);
        }
        let funcs = &self.device.api.nvenc.0;
        for input in self.inputs.iter().filter(|p| !p.is_null()) {
            if let Some(destroy) = funcs.nvEncDestroyInputBuffer {
                // SAFETY: created by this session, no longer queued, destroyed once.
                let _ = unsafe { destroy(self.device.encoder, *input) };
            }
        }
        for output in self.outputs.iter().filter(|p| !p.is_null()) {
            if let Some(destroy) = funcs.nvEncDestroyBitstreamBuffer {
                // SAFETY: as above.
                let _ = unsafe { destroy(self.device.encoder, *output) };
            }
        }
        // `device` drops after this, destroying the session and the context.
    }
}

#[cfg(test)]
mod tests {
    use super::{apply_quality_tools, newer_pending, sys};

    #[test]
    fn recordings_and_streams_get_aq_and_a_quarter_resolution_first_pass() {
        let mut rc = sys::NV_ENC_RC_PARAMS::default();
        apply_quality_tools(&mut rc, false);
        assert_eq!(rc.enableAQ(), 1);
        assert_eq!(rc.aqStrength(), 0, "the driver picks the strength");
        assert_eq!(rc.multiPass, sys::NV_ENC_TWO_PASS_QUARTER_RESOLUTION);
        assert_eq!(rc.enableTemporalAQ(), 0, "temporal AQ holds frames back");
        assert_eq!(rc.enableLookahead(), 0);
    }

    #[test]
    fn low_latency_sessions_keep_the_preset_choice() {
        let mut rc = sys::NV_ENC_RC_PARAMS::default();
        apply_quality_tools(&mut rc, true);
        assert_eq!(rc.enableAQ(), 0);
        assert_eq!(rc.multiPass, sys::NV_ENC_MULTI_PASS_DISABLED);
    }

    #[test]
    fn only_pictures_followed_by_a_newer_one_are_read_without_waiting() {
        // Slots 0..3 hold tokens 4, 5, 2, 3 (a wrapped ring); slot 3 is not pending.
        let tokens = [4, 5, 2, 3];
        let pending = [true, true, true, false];
        assert!(newer_pending(&pending, &tokens, 2));
        assert!(newer_pending(&pending, &tokens, 0));
        // The newest picture stays in flight.
        assert!(!newer_pending(&pending, &tokens, 1));
        // A single picture in flight is the newest.
        assert!(!newer_pending(&[true, false], &[7, 3], 0));
        // An index outside the ring is never ready.
        assert!(!newer_pending(&pending, &tokens, 9));
    }
}
