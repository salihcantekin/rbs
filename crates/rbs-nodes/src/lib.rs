//! Built-in graph nodes that wrap the ports (spec `docs/specs/io-nodes.md`, ADR-0038).
//!
//! | Node | Type id | Kind | Partition | Runtime |
//! | --- | --- | --- | --- | --- |
//! | [`capture::CaptureSourceNode`] | `org.rbs.capture` | Source | render | `GpuRuntime` |
//! | [`still::StillSourceNode`] | `org.rbs.still` | Source | render | `GpuRuntime` |
//! | [`slideshow::SlideshowNode`] | `org.rbs.slideshow` | Source | render | `GpuRuntime` |
//! | [`media::MediaPictureNode`] | `org.rbs.media` | Source | render | `GpuRuntime` |
//! | [`media::MediaSoundNode`] | `org.rbs.media.sound` | Source | audio | any |
//! | [`export::VideoExportNode`] | `org.rbs.video-export` | VideoFilter | render | `GpuRuntime` |
//! | [`encode::VideoEncoderNode`] | `org.rbs.video-encoder` | Encoder | one per encoder | any |
//! | [`output::OutputNode`] | `org.rbs.output` | Output | one per output | any |
//! | [`preview::PreviewNode`] | `org.rbs.preview` | Output | render | `GpuRuntime` |
//! | [`vcam::VirtualCameraNode`] | `org.rbs.virtual-camera` | Output | render | `GpuRuntime` |
//!
//! A recording is `capture -> compositor -> video export ==queue==> video encoder
//! ==queue==> output`, where `==queue==>` is a partition crossing (ADR-0026). The nodes
//! know only port traits: the composition root (`rbs-app`, `rbs-cli`) picks adapters and
//! hands their factories in, so the same nodes run with WGC, ScreenCaptureKit, PipeWire,
//! NVENC, AMF, VideoToolbox and any later adapter.
//!
//! Every node follows the Installed / Standby / Active lifecycle (ADR-0013): a node that
//! is constructed but not prepared holds only its configuration. The exception is
//! [`encode::VideoEncoderNode::open`], which creates the encoder session so its stream
//! descriptor is known before the output is built; construct it when the output starts.

pub mod capture;
pub mod delay;
pub mod encode;
pub mod export;
pub mod feedback;
pub mod image_track;
pub mod media;
pub mod output;
pub mod output_cut;
pub mod output_delay;
pub mod preview;
pub mod replay;
pub mod replay_node;
pub mod slideshow;
pub mod source_grab;
pub mod still;
pub mod sync_probe;
pub mod text;
pub mod vcam;

pub use capture::{CAPTURE_NODE_TYPE, CaptureSourceNode, capture_descriptor, capture_fault};
pub use encode::{KeyframeAt, VIDEO_ENCODER_NODE_TYPE, VideoEncoderNode, video_encoder_descriptor};
pub use export::{
    ExportEnd, ExportHold, LeaseOwners, NativeExport, VIDEO_EXPORT_NODE_TYPE, VideoExportNode,
    black_frame, export_preference, video_export_descriptor, video_export_hold_descriptor,
};
pub use feedback::{BitrateLimiter, BitrateTarget, EncoderFeedback};
pub use image_track::{
    IMAGE_TRACK_NODE_TYPE, ImageTrackNode, ImageTrackStats, MAX_IMAGES_PER_TRACK,
    MIN_IMAGE_INTERVAL, image_track_descriptor,
};
pub use media::{
    MAX_SPARES as MEDIA_MAX_SPARES, MEDIA_CONTROL_RECORDS, MEDIA_NODE_TYPE, MEDIA_SOUND_NODE_TYPE,
    MediaControl, MediaNodeError, MediaPair, MediaPhase, MediaPictureNode, MediaSoundNode,
    MediaSoundOnly, MediaStats, NATIVE_WAITING as MEDIA_NATIVE_WAITING,
    NEEDS_DECODER as MEDIA_NEEDS_DECODER, NEEDS_PICTURE as MEDIA_NEEDS_PICTURE,
    NEEDS_SOUND as MEDIA_NEEDS_SOUND, PAUSE_RELEASE as MEDIA_PAUSE_RELEASE,
    PlayState as MediaPlayState, ReturnEdge as MediaReturnEdge, SPARE_GRACE as MEDIA_SPARE_GRACE,
    VIDEO_PIN as MEDIA_VIDEO_PIN, live_spares as media_live_spares, media_descriptor, media_pair,
    media_pair_probing, media_sound_descriptor, media_sound_only,
};
pub use output::{OUTPUT_NODE_TYPE, OutputNode, output_descriptor};
pub use preview::{PREVIEW_NODE_TYPE, PreviewNode, PreviewNodeStats, preview_descriptor};
pub use slideshow::{
    SLIDESHOW_NODE_TYPE, SlideFrame, SlideshowNode, SlideshowShared, SlideshowStats,
    slideshow_descriptor,
};
pub use source_grab::{GrabSlot, SOURCE_GRAB_NODE_TYPE, SourceGrabNode, source_grab_descriptor};
pub use still::{STILL_NODE_TYPE, StillError, StillSourceNode, still_descriptor};
pub use sync_probe::{
    SYNC_PICTURE_MAX_FPS, SYNC_PICTURE_PROBE_NODE_TYPE, SyncPictureLog, SyncPictureProbeNode,
    sync_picture_probe_descriptor,
};
pub use text::{TEXT_NODE_TYPE, TextFrame, TextNodeStats, TextSourceNode, text_descriptor};
pub use vcam::{
    VIRTUAL_CAMERA_NODE_TYPE, VirtualCameraNode, VirtualCameraNodeStats, virtual_camera_descriptor,
};
