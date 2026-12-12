//! Hand-declared subset of the NDI v5 C ABI (MIT-licensed headers; copyright in `NOTICE`).
//!
//! Only the `find`, `recv` and lifecycle entry points used by `rbs-ndi-runner` are
//! declared here. The ABI unit tests verify `size_of` and `offset_of!` of every struct
//! against the 64-bit C header layout (ADR-0229 decision 1).

use std::ffi::{c_char, c_float, c_int, c_void};

/// Helper for constructing little-endian NDI FourCC codes.
pub const fn fourcc(bytes: &[u8; 4]) -> u32 {
    u32::from_le_bytes(*bytes)
}

/// 8-bit 4:2:2 UYVY.
pub const FOURCC_UYVY: u32 = fourcc(b"UYVY");
/// 8-bit 4:2:2 UYVY followed by an 8-bit alpha plane.
pub const FOURCC_UYVA: u32 = fourcc(b"UYVA");
/// 8-bit straight-alpha RGBA.
pub const FOURCC_RGBA: u32 = fourcc(b"RGBA");
/// 8-bit RGBX (opaque).
pub const FOURCC_RGBX: u32 = fourcc(b"RGBX");
/// 8-bit straight-alpha BGRA.
pub const FOURCC_BGRA: u32 = fourcc(b"BGRA");
/// 8-bit BGRX (opaque).
pub const FOURCC_BGRX: u32 = fourcc(b"BGRX");
/// 8-bit 4:2:0 NV12.
pub const FOURCC_NV12: u32 = fourcc(b"NV12");
/// 32-bit float planar audio (`FLTp`).
pub const FOURCC_FLTP: u32 = fourcc(b"FLTp");

/// Undefined NDI timestamp sentinel (`INT64_MAX`).
pub const NDI_RECV_TIMESTAMP_UNDEFINED: i64 = i64::MAX;

/// `NDIlib_recv_color_format_e`: RGBX/RGBA.
pub const COLOR_FORMAT_RGBX_RGBA: c_int = 2;
/// `NDIlib_recv_color_format_e`: fastest (UYVY or UYVA).
pub const COLOR_FORMAT_FASTEST: c_int = 100;

/// `NDIlib_recv_bandwidth_e`: lowest (preview).
pub const BANDWIDTH_LOWEST: c_int = 0;
/// `NDIlib_recv_bandwidth_e`: audio only.
pub const BANDWIDTH_AUDIO_ONLY: c_int = 10;
/// `NDIlib_recv_bandwidth_e`: highest (full quality).
pub const BANDWIDTH_HIGHEST: c_int = 100;

/// `NDIlib_frame_type_e`: no frame before timeout.
pub const FRAME_TYPE_NONE: c_int = 0;
/// `NDIlib_frame_type_e`: video frame received.
pub const FRAME_TYPE_VIDEO: c_int = 1;
/// `NDIlib_frame_type_e`: audio frame received.
pub const FRAME_TYPE_AUDIO: c_int = 2;
/// `NDIlib_frame_type_e`: metadata frame received.
pub const FRAME_TYPE_METADATA: c_int = 3;
/// `NDIlib_frame_type_e`: receiver error / disconnected.
pub const FRAME_TYPE_ERROR: c_int = 4;
/// `NDIlib_frame_type_e`: status change.
pub const FRAME_TYPE_STATUS_CHANGE: c_int = 100;

/// Opaque finder instance handle (`NDIlib_find_instance_t`).
pub type NdiFindInstance = *mut c_void;
/// Opaque receiver instance handle (`NDIlib_recv_instance_t`).
pub type NdiRecvInstance = *mut c_void;

/// `NDIlib_source_t` from `Processing.NDI.structs.h`.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct NdiSource {
    /// UTF-8 NDI source name (`MACHINE (Source)`).
    pub p_ndi_name: *const c_char,
    /// UTF-8 URL/IP address (`ip:port`).
    pub p_url_address: *const c_char,
}

/// `NDIlib_find_create_t` from `Processing.NDI.Find.h`.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct NdiFindCreate {
    /// Include sources on this machine.
    pub show_local_sources: bool,
    /// Optional comma-separated NDI group list (`NULL` = default).
    pub p_groups: *const c_char,
    /// Optional extra IP addresses (`NULL` = none).
    pub p_extra_ips: *const c_char,
}

/// `NDIlib_recv_create_v3_t` from `Processing.NDI.Recv.h`.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct NdiRecvCreateV3 {
    /// Source to connect to (name and/or URL).
    pub source_to_connect_to: NdiSource,
    /// Requested pixel format (`NDIlib_recv_color_format_e`).
    pub color_format: c_int,
    /// Requested bandwidth (`NDIlib_recv_bandwidth_e`).
    pub bandwidth: c_int,
    /// Whether interlaced fields are allowed (`false` = runtime deinterlaces).
    pub allow_video_fields: bool,
    /// Optional receiver display name (`NULL` = default).
    pub p_ndi_recv_name: *const c_char,
}

/// `NDIlib_video_frame_v2_t` from `Processing.NDI.structs.h`.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct NdiVideoFrameV2 {
    /// Width in pixels.
    pub xres: c_int,
    /// Height in pixels.
    pub yres: c_int,
    /// FourCC pixel format.
    pub fourcc: u32,
    /// Frame rate numerator.
    pub frame_rate_n: c_int,
    /// Frame rate denominator.
    pub frame_rate_d: c_int,
    /// Display picture aspect ratio (0.0 = square pixels).
    pub picture_aspect_ratio: c_float,
    /// Progressive/interlaced enum (`NDIlib_frame_format_type_e`).
    pub frame_format_type: c_int,
    /// Timecode in 100 ns units.
    pub timecode: i64,
    /// Pointer to frame pixel bytes.
    pub p_data: *mut u8,
    /// Line stride in bytes (union with `data_size_in_bytes`).
    pub line_stride_in_bytes: c_int,
    /// Optional XML metadata string.
    pub p_metadata: *const c_char,
    /// Sender submit timestamp in 100 ns units (`INT64_MAX` = undefined).
    pub timestamp: i64,
}

impl Default for NdiVideoFrameV2 {
    fn default() -> Self {
        Self {
            xres: 0,
            yres: 0,
            fourcc: 0,
            frame_rate_n: 0,
            frame_rate_d: 0,
            picture_aspect_ratio: 0.0,
            frame_format_type: 0,
            timecode: 0,
            p_data: std::ptr::null_mut(),
            line_stride_in_bytes: 0,
            p_metadata: std::ptr::null(),
            timestamp: NDI_RECV_TIMESTAMP_UNDEFINED,
        }
    }
}

/// `NDIlib_audio_frame_v3_t` from `Processing.NDI.structs.h`.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct NdiAudioFrameV3 {
    /// Sample rate in Hz.
    pub sample_rate: c_int,
    /// Number of channels.
    pub no_channels: c_int,
    /// Number of samples per channel.
    pub no_samples: c_int,
    /// Timecode in 100 ns units.
    pub timecode: i64,
    /// FourCC audio format (`FLTp`).
    pub fourcc: u32,
    /// Pointer to planar sample bytes.
    pub p_data: *mut u8,
    /// Channel stride in bytes (union with `data_size_in_bytes`).
    pub channel_stride_in_bytes: c_int,
    /// Optional XML metadata string.
    pub p_metadata: *const c_char,
    /// Sender submit timestamp in 100 ns units (`INT64_MAX` = undefined).
    pub timestamp: i64,
}

impl Default for NdiAudioFrameV3 {
    fn default() -> Self {
        Self {
            sample_rate: 0,
            no_channels: 0,
            no_samples: 0,
            timecode: 0,
            fourcc: 0,
            p_data: std::ptr::null_mut(),
            channel_stride_in_bytes: 0,
            p_metadata: std::ptr::null(),
            timestamp: NDI_RECV_TIMESTAMP_UNDEFINED,
        }
    }
}

/// `NDIlib_metadata_frame_t` from `Processing.NDI.structs.h`.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct NdiMetadataFrame {
    /// Length in bytes including NUL terminator.
    pub length: c_int,
    /// Timecode in 100 ns units.
    pub timecode: i64,
    /// UTF-8 XML payload.
    pub p_data: *mut c_char,
}

impl Default for NdiMetadataFrame {
    fn default() -> Self {
        Self {
            length: 0,
            timecode: 0,
            p_data: std::ptr::null_mut(),
        }
    }
}

/// `NDIlib_v5` dynamic-load function table (`Processing.NDI.DynamicLoad.h`).
///
/// The table is append-only; unused slots keep `Option<unsafe extern "C" fn()>`
/// placeholders so every field offset matches the C header exactly.
#[repr(C)]
pub struct NdiLibV5 {
    /// `NDIlib_initialize`
    pub initialize: Option<unsafe extern "C" fn() -> bool>,
    /// `NDIlib_destroy`
    pub destroy: Option<unsafe extern "C" fn()>,
    /// `NDIlib_version`
    pub version: Option<unsafe extern "C" fn() -> *const c_char>,
    /// `NDIlib_is_supported_CPU`
    pub is_supported_cpu: Option<unsafe extern "C" fn() -> bool>,
    /// `NDIlib_find_create` (v1)
    pub _find_create: *const c_void,
    /// `NDIlib_find_create_v2`
    pub find_create_v2: Option<unsafe extern "C" fn(*const NdiFindCreate) -> NdiFindInstance>,
    /// `NDIlib_find_destroy`
    pub find_destroy: Option<unsafe extern "C" fn(NdiFindInstance)>,
    /// `NDIlib_find_get_sources` .. `NDIlib_recv_create` (16 slots, indices 7..=22)
    pub _find_to_recv_destroy: [*const c_void; 16],
    /// `NDIlib_recv_destroy` (index 23)
    pub recv_destroy: Option<unsafe extern "C" fn(NdiRecvInstance)>,
    /// `NDIlib_recv_capture` .. `NDIlib_recv_free_audio` (3 slots, indices 24..=26)
    pub _recv_capture_v1: [*const c_void; 3],
    /// `NDIlib_recv_free_metadata` (index 27)
    pub recv_free_metadata: Option<unsafe extern "C" fn(NdiRecvInstance, *const NdiMetadataFrame)>,
    /// `NDIlib_recv_send_metadata` .. `NDIlib_recv_add_connection_metadata` (6 slots, indices 28..=33)
    pub _recv_metadata_and_tally: [*const c_void; 6],
    /// `NDIlib_recv_get_no_connections` (index 34)
    pub recv_get_no_connections: Option<unsafe extern "C" fn(NdiRecvInstance) -> c_int>,
    /// `NDIlib_recv_get_web_control` .. `NDIlib_util_audio_from_interleaved_16s_v2` (7 slots, indices 35..=41)
    pub _recv_to_find_wait: [*const c_void; 7],
    /// `NDIlib_find_wait_for_sources` (index 42)
    pub find_wait_for_sources: Option<unsafe extern "C" fn(NdiFindInstance, u32) -> bool>,
    /// `NDIlib_find_get_current_sources` (index 43)
    pub find_get_current_sources:
        Option<unsafe extern "C" fn(NdiFindInstance, *mut u32) -> *const NdiSource>,
    /// `NDIlib_recv_capture_v2` .. `NDIlib_recv_free_audio_v2` (3 slots, indices 44..=46)
    pub _recv_v2_capture: [*const c_void; 3],
    /// `NDIlib_recv_free_video_v2` (index 47)
    pub recv_free_video_v2: Option<unsafe extern "C" fn(NdiRecvInstance, *const NdiVideoFrameV2)>,
    /// `NDIlib_recv_free_audio_v2` .. `NDIlib_routing_get_no_connections` (36 slots, indices 48..=83)
    pub _recv_v2_to_v3: [*const c_void; 36],
    /// `NDIlib_recv_create_v3` (index 84)
    pub recv_create_v3: Option<unsafe extern "C" fn(*const NdiRecvCreateV3) -> NdiRecvInstance>,
    /// `NDIlib_recv_connect` (index 85)
    pub recv_connect: Option<unsafe extern "C" fn(NdiRecvInstance, *const NdiSource)>,
    /// `NDIlib_recv_ptz_is_supported` .. `NDIlib_recv_free_string` (15 slots, indices 86..=100)
    pub _recv_v3_to_capture_v3: [*const c_void; 15],
    /// `NDIlib_recv_capture_v3` (index 101)
    pub recv_capture_v3: Option<
        unsafe extern "C" fn(
            NdiRecvInstance,
            *mut NdiVideoFrameV2,
            *mut NdiAudioFrameV3,
            *mut NdiMetadataFrame,
            u32,
        ) -> c_int,
    >,
    /// `NDIlib_recv_free_audio_v3` (index 102)
    pub recv_free_audio_v3: Option<unsafe extern "C" fn(NdiRecvInstance, *const NdiAudioFrameV3)>,
}

/// Entry point exported by `libndi` (`const NDIlib_v5* NDIlib_v5_load(void)`).
pub type NdiLibV5LoadFn = unsafe extern "C" fn() -> *const NdiLibV5;

#[cfg(test)]
mod abi_tests {
    use std::mem::{offset_of, size_of};

    use super::*;

    /// ADR-0229 decision 1: assert sizes and field offsets of every hand-declared NDI
    /// struct against the 64-bit C header layout.
    #[test]
    fn ndi_struct_sizes_and_offsets_match_64bit_c_headers() {
        assert_eq!(size_of::<NdiSource>(), 16);
        assert_eq!(offset_of!(NdiSource, p_ndi_name), 0);
        assert_eq!(offset_of!(NdiSource, p_url_address), 8);

        assert_eq!(size_of::<NdiFindCreate>(), 24);
        assert_eq!(offset_of!(NdiFindCreate, show_local_sources), 0);
        assert_eq!(offset_of!(NdiFindCreate, p_groups), 8);
        assert_eq!(offset_of!(NdiFindCreate, p_extra_ips), 16);

        assert_eq!(size_of::<NdiRecvCreateV3>(), 40);
        assert_eq!(offset_of!(NdiRecvCreateV3, source_to_connect_to), 0);
        assert_eq!(offset_of!(NdiRecvCreateV3, color_format), 16);
        assert_eq!(offset_of!(NdiRecvCreateV3, bandwidth), 20);
        assert_eq!(offset_of!(NdiRecvCreateV3, allow_video_fields), 24);
        assert_eq!(offset_of!(NdiRecvCreateV3, p_ndi_recv_name), 32);

        assert_eq!(size_of::<NdiVideoFrameV2>(), 72);
        assert_eq!(offset_of!(NdiVideoFrameV2, xres), 0);
        assert_eq!(offset_of!(NdiVideoFrameV2, yres), 4);
        assert_eq!(offset_of!(NdiVideoFrameV2, fourcc), 8);
        assert_eq!(offset_of!(NdiVideoFrameV2, frame_rate_n), 12);
        assert_eq!(offset_of!(NdiVideoFrameV2, frame_rate_d), 16);
        assert_eq!(offset_of!(NdiVideoFrameV2, picture_aspect_ratio), 20);
        assert_eq!(offset_of!(NdiVideoFrameV2, frame_format_type), 24);
        assert_eq!(offset_of!(NdiVideoFrameV2, timecode), 32);
        assert_eq!(offset_of!(NdiVideoFrameV2, p_data), 40);
        assert_eq!(offset_of!(NdiVideoFrameV2, line_stride_in_bytes), 48);
        assert_eq!(offset_of!(NdiVideoFrameV2, p_metadata), 56);
        assert_eq!(offset_of!(NdiVideoFrameV2, timestamp), 64);

        assert_eq!(size_of::<NdiAudioFrameV3>(), 64);
        assert_eq!(offset_of!(NdiAudioFrameV3, sample_rate), 0);
        assert_eq!(offset_of!(NdiAudioFrameV3, no_channels), 4);
        assert_eq!(offset_of!(NdiAudioFrameV3, no_samples), 8);
        assert_eq!(offset_of!(NdiAudioFrameV3, timecode), 16);
        assert_eq!(offset_of!(NdiAudioFrameV3, fourcc), 24);
        assert_eq!(offset_of!(NdiAudioFrameV3, p_data), 32);
        assert_eq!(offset_of!(NdiAudioFrameV3, channel_stride_in_bytes), 40);
        assert_eq!(offset_of!(NdiAudioFrameV3, p_metadata), 48);
        assert_eq!(offset_of!(NdiAudioFrameV3, timestamp), 56);

        assert_eq!(size_of::<NdiMetadataFrame>(), 24);
        assert_eq!(offset_of!(NdiMetadataFrame, length), 0);
        assert_eq!(offset_of!(NdiMetadataFrame, timecode), 8);
        assert_eq!(offset_of!(NdiMetadataFrame, p_data), 16);

        let ptr = size_of::<*const c_void>();
        assert_eq!(offset_of!(NdiLibV5, initialize), 0);
        assert_eq!(offset_of!(NdiLibV5, destroy), ptr);
        assert_eq!(offset_of!(NdiLibV5, version), 2 * ptr);
        assert_eq!(offset_of!(NdiLibV5, is_supported_cpu), 3 * ptr);
        assert_eq!(offset_of!(NdiLibV5, find_create_v2), 5 * ptr);
        assert_eq!(offset_of!(NdiLibV5, find_destroy), 6 * ptr);
        assert_eq!(offset_of!(NdiLibV5, recv_destroy), 23 * ptr);
        assert_eq!(offset_of!(NdiLibV5, recv_free_metadata), 27 * ptr);
        assert_eq!(offset_of!(NdiLibV5, recv_get_no_connections), 34 * ptr);
        assert_eq!(offset_of!(NdiLibV5, find_wait_for_sources), 42 * ptr);
        assert_eq!(offset_of!(NdiLibV5, find_get_current_sources), 43 * ptr);
        assert_eq!(offset_of!(NdiLibV5, recv_free_video_v2), 47 * ptr);
        assert_eq!(offset_of!(NdiLibV5, recv_create_v3), 84 * ptr);
        assert_eq!(offset_of!(NdiLibV5, recv_connect), 85 * ptr);
        assert_eq!(offset_of!(NdiLibV5, recv_capture_v3), 101 * ptr);
        assert_eq!(offset_of!(NdiLibV5, recv_free_audio_v3), 102 * ptr);
    }
}
