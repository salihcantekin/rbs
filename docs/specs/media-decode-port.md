# Spec: Media-file decode port

- Status: Draft
- Owner crate(s): `rbs-media-decode` (port), `rbs-media-decode-test` (fake adapter); adapters `rbs-media-anim` (GIF, APNG, WebP), `rbs-media-mf` (Windows), `rbs-media-avf` (macOS); the last two are `zero-copy` with a `cpu-upload` factory for measurements
- Related ADRs: [ADR-0108](../adr/0108-media-file-source.md), [ADR-0106](../adr/0106-picture-and-sound-on-one-source.md), [ADR-0007](../adr/0007-ffmpeg-as-optional-adapter.md)

## Purpose

Demux and decode of one local media file, behind a trait, so the media source can use the platform decoders, a pure-Rust animation decoder, or a later FFmpeg adapter without a scene change. The port returns pictures and sound with container timestamps. It owns no clock, cursor, loop, sleep, or ring; the media source does (ADR-0108 decision 4).

## Scope

In scope: opening a path the host accepted, seeking, per-stream reads, the stated duration, capability `media.decode.pixel`, the frame-duration rule, the size limits, the local-path check. Out of scope: pacing, rings, master-time mapping, resampling (the media source's worker), network URLs (refused), slideshows.

## Contract

```rust
pub trait MediaDecoderFactory: AdapterFactory {
    fn open(&self, path: &Path) -> Result<Box<dyn MediaDecoder>, DecodeError>; // = open_for(path, &DecodeTarget::none())
    // Default: calls `open`; with `keep_alpha`, refuses a stream with alpha (`AlphaUnsupported`).
    fn open_for(&self, path: &Path, target: &DecodeTarget) -> Result<Box<dyn MediaDecoder>, DecodeError>;
}

#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DecodeTarget { pub adapter_luid: Option<u64>, pub keep_alpha: bool }
// DecodeTarget::none(), DecodeTarget::adapter(luid), .with_keep_alpha()

pub trait MediaDecoder: Send {
    fn seek(&mut self, cursor: Duration) -> Result<(), DecodeError>;
    fn next_picture(&mut self) -> Result<Option<PictureSample>, DecodeError>;
    fn next_sound(&mut self) -> Result<Option<SoundSample>, DecodeError>;
    fn has_audio(&self) -> bool;
    fn duration(&self) -> Option<Duration> { None }
    fn has_alpha(&self) -> bool { false }
}

pub struct PictureSample { pub pts: Option<Duration>, pub frame_duration: Option<Duration>, pub picture: Picture }
pub struct SoundSample { pub pts: Option<Duration>, pub pcm: InterleavedPcm }
pub struct Picture { pub width: u32, pub height: u32, data: PictureData }
impl Picture {
    pub fn system(width: u32, height: u32, layout: PictureLayout, color: SampleColor, bytes: Vec<u8>) -> Self;
    pub fn native(frame: VideoFrame) -> Option<Self>; // None unless the payload is a native surface
    pub fn data(&self) -> &PictureData;
    pub fn into_data(self) -> PictureData; // a native surface moves on with its lease
}
#[non_exhaustive]
pub enum PictureData {
    System { layout: PictureLayout, color: SampleColor, bytes: Vec<u8> },
    Shared { layout: PictureLayout, color: SampleColor, bytes: bytes::Bytes }, // ADR-0218
    Native(rbs_core::media::VideoFrame),
}
impl Picture {
    pub fn shared(width: u32, height: u32, layout: PictureLayout, color: SampleColor, bytes: Bytes) -> Self;
    pub fn system_pixels(&self) -> Option<(PictureLayout, SampleColor, &[u8])>; // System or Shared
}
// MediaDecoderFactory (ADR-0218 decision 3):
fn reusable_after_probe(&self) -> bool { false }
```

Invariants:

1. `open` is called only with a path `accept_local_media_path` accepted (canonical, local, regular file). The port never opens a URL, a UNC path, a device, a pipe, or a directory.
2. Streams are read separately. `next_picture` returns the picture stream in presentation order; `next_sound` returns PCM of the first audio stream as interleaved `f32`. Other audio streams are ignored. An adapter whose demuxer reads in container order keeps a skew buffer of compressed packets, at most 1 s and 8 MiB, and fails with `Failed` beyond it.
3. `seek` moves both streams. The next picture is the first at or after the cursor, or an earlier keyframe; the caller skips pictures stamped before the cursor.
4. Frame duration rule (`frame_duration_rule`): an animated picture's delay of 10 ms or less reads as 100 ms; a video frame of zero duration continues by the stream's nominal duration, or, when the stream states none, is treated as unstated and continues by the previous frame's duration. The adapter applies it before returning.
5. `System` and `Shared` pictures (`Shared`: bytes an adapter keeps and hands out again, ADR-0218 decision 1; readers use `system_pixels` for both, and the worker takes either as the frame's `Bytes` without a copy) are NV12 or P010 (`check_color` accepts the colour) or straight-alpha sRGB `Rgba8`. Every other layout is converted by the adapter, or `open` fails. `Native` pictures follow the capture port's native surface rules (lease returned after the importer retires it, a handle kept open 10 s after its last reference, LUID encoding); a source holds at most 18 native surfaces (filled picture slots plus 2) against the importer's `MAX_SURFACES` of 64.
6. A side over 8192 or a system frame over 128 MiB is refused (`refuse_picture`) before the caller allocates any buffer.
7. `duration` is the container's stated length, read once after open, or `None`.
8. From this version on, new trait methods have defaults and the public enums are `#[non_exhaustive]`, so neither breaks an adapter. `next_sound` and `has_audio` are required, so an adapter cannot claim sound and forget to deliver it.
9. Capability `media.decode.pixel` is a set of `zero-copy` and `cpu-upload`. The host picks the adapter named in the source's `adapter` setting, or else `zero-copy` before `cpu-upload`, then registration order, among adapters that open the file. Capability `media.open.instant` (a flag, `caps::OPEN_INSTANT`) says `open` and the first picture return at once because the adapter never reads the file or opens a device; only the scripted test adapter declares it (`ScriptFactory`, unless built with `opens_slowly` or `opens_in_background`). A real adapter must not declare it: any adapter that reads a file, a network path or a device can block, and the flag exists so that the deterministic studio tests can open inline, as `capture.start.instant` does for capture (ADR-0152). The ADR-0218 decoder kept after a probe applies only to the inline probe; in the background the probe's open is the first run's own open, so nothing needs keeping. When every candidate of a source declares it, the host probes and opens on the control thread; otherwise the probe and every open run on the source's worker thread (ADR-0108 decisions 3 and 7, [scene-sources/media.md](scene-sources/media.md)).
10. Payload. ADR-0108 decision 4 names `rbs_core::media::VideoFrame` as the payload. The port wraps it: a system picture is plain bytes with its layout and colour (the node builds the `VideoFrame` with the master-time stamp it maps, which an adapter cannot know), and a native picture is a `VideoFrame` whose payload must be a native surface (`Picture::native` refuses a texture or system payload). The picture node imports a native picture once, when it is first shown, through the importer the capture node uses; the imported texture repeats while the clock repeats the picture, and stays as the held picture in the end hold. A source keeps at most `NATIVE_WAITING` (15) native pictures decoded and not yet imported, in the worker and on the ring; with the one the worker has just decoded and the two whose leases the importer holds (the shown and the held picture, until its GPU work on them retires) that is the budget of 18. An RGB surface is aliased, so the shown and held textures are the surfaces themselves; a 4:2:0 surface is decoded into a pool texture and its lease goes back once that decode retired. Each adapter keeps 24 slots, so a claim fails only when the importer keeps more than the budget (a GPU stall). An imported picture keeps a share of its texture while it is current, so it still repeats after the node cools (paused, cued). In the end hold, a native picture the clock never showed is dropped, and the hold keeps the picture shown before it with that picture's cursor. A picture over the budget is dropped and counted (`worker_dropped_pictures`). A failed import drops the picture, counts it (`import_failures`), and repeats the last texture. Native pictures the clock passed go back to the worker, which drops them (and their lease) off the render thread. `rbs-media-decode-test` has `ScriptFactory::native` (fake surfaces with counted leases) for the budget and lease tests (`rbs-nodes/tests/media_native.rs`).
11. Import device. The worker opens with `open_for` and the `DecodeTarget` the picture node recorded in its `prepare` from the render device: the adapter LUID on Direct3D 12 (`GpuContext::adapter_luid`, as the capture node's `import_preferences`), `none` elsewhere. A run that starts before the picture node was ever prepared (the sound node started it), and the probe, open with `DecodeTarget::none()`. An adapter whose `reusable_after_probe` is true (no thread affinity, `open` equal to `open_for` with `none`: `rbs-media-anim`, `rbs-media-avf`) lets the probe keep its decoder for the source's first run: that run takes it when its target is `none` and it is at most `SPARE_GRACE` (2 s) old, and seeks it to the cursor; at most `MAX_SPARES` (4) are alive in the process, and `MediaControl::service` drops one past its grace (ADR-0218 decision 3). Media Foundation keeps the default (false). An adapter whose native pictures must be on the import device (Media Foundation's shared D3D11 texture) gives system pictures without a LUID, and never a native picture on another adapter; it does not change its stated capability. A run keeps the pixel path it opened with until its next open. When a later `prepare` finds the render device on another adapter (a device loss) while a run plays, the picture node starts the run again at the cursor, so it opens for the new adapter.
12. Upright pictures. A picture is handed out as it is meant to be seen: an adapter applies the track's rotation (an MP4 or QuickTime track's display matrix, in quarter turns, `Rotation`) and states the upright size. The caller never turns a picture. A mirrored matrix (negative determinant) is not a turn: such a track is shown as stored on every adapter. `rotate_rgba` turns a copied `Rgba8` picture.
13. Alpha (ADR-0140 decision 2). `has_alpha` is true when the picture stream signals alpha, read once after open; an adapter that cannot tell answers false. `DecodeTarget::keep_alpha` (false by default, set with `with_keep_alpha`) asks to keep it: for a stream with alpha the adapter delivers straight-alpha `Rgba8` system pictures with the alpha kept, or fails the open with `AlphaUnsupported`; for a stream without alpha it has no effect and the file opens on the adapter's usual path, native included. The port's default `open_for` refuses a stream with alpha under `keep_alpha`, so an adapter that does not know the option never hands out opaque pictures for it. Without `keep_alpha` nothing changes: a placed source plays as before. Only the stinger (ADR-0140) opens with it.

## Errors and failure behaviour

`DecodeError::Unsupported(what)` names a layout or a codec the adapter or the platform lacks (for example HEVC without the Store extension); the host tries the next adapter and tells the user what is missing. `DecodeError::AlphaUnsupported` is an open under `keep_alpha` of a stream with alpha the adapter cannot keep (invariant 13); the host tries the next adapter, as for `Unsupported`. `DecodeError::NoTimestamp` is a container with neither a timestamp nor a frame duration. `DecodeError::Failed(text)` is any other open or decode failure. When every adapter refuses, the host reports the most specific error: `InvalidSetting` (for example no picture stream, or a size limit), then `Unsupported`, then `Failed` (`rbs-sources` `probe_media` for an instant probe; the worker's `open_first` in `rbs-nodes` for a background one, where the error becomes the source's open failure).

## Performance requirements

`open` and `seek` run on the media source's worker or probe thread, never on a real-time thread. A `cpu-upload` path on a hardware decoder is a measured fallback (P4) with its copies counted.

## Conformance tests

On the fake adapter (`rbs-media-decode-test`), with no platform decoder: per-stream reads and sound chunks in order (`tests/per_stream.rs`), seek moving both streams, a clip without sound, a zero-delay animation frame read as 100 ms; the frame-duration rule and size limits (`rbs-media-decode` unit tests); `keep_alpha` with and without alpha, the default `open_for`'s refusal and an adapter that keeps or refuses (`tests/alpha.rs`, `ScriptFactory::with_alpha`); the local-only path checks (`path.rs`); adapter fallback and the most specific error (`rbs-sources/tests/media_path.rs`, and in the background `rbs-sources/tests/media_background_probe.rs` and `rbs-nodes/tests/media_background_open.rs`, whose `OpenGate` holds an open until the test releases it). Each real adapter adds a per-platform test with small fixture files; a codec the machine lacks is a skip with a reason.

`rbs-media-anim` (`tests/conformance.rs`, fixtures in `tests/fixtures`): a GIF, an APNG and an animated WebP of three 8x8 frames each give the same pictures, timestamps and frame durations (a stated 0 ms delay reads as 100 ms, and the stated length includes it), compose a partial frame over the one before, seek into a frame by composing forward, and end after a seek past the end; a still PNG is one picture with no frame duration and no length; a file that is no image is refused by content, not by extension.

## Adapter: `rbs-media-anim`

Pure Rust (`gif`, `png`, `image-webp`), on every platform, capability `cpu-upload`. Alpha (invariant 13, ADR-0238): `has_alpha` is read from the headers at open, true for a PNG colour type with alpha or a `tRNS` chunk and for a WebP alpha flag, false for a GIF (it names transparency per frame only); every picture keeps its alpha, so `open_for` under `keep_alpha` opens as `open` does. It recognizes the container by its first bytes, so a renamed file still opens and anything else is `Unsupported` for the next adapter. Every picture is the composited canvas as straight-alpha sRGB `Rgba8` (GIF and APNG disposal and blending, WebP through its decoder). GIF and APNG keep the canvas for the next frame's disposal, so the published picture is a spare buffer swapped with a copy of that canvas, not the canvas the next frame writes; a still PNG moves the canvas. An animated WebP frame is the buffer the decoder just filled, and the decoder keeps its own canvas. The media worker takes that buffer as the frame's `Bytes` and does not copy it. There is no keyframe: `seek` reopens the file and composes forward to the frame that covers the cursor. Kept frames (ADR-0218 decision 2): when the headers' frame count times the picture size is at most `KEEP_BUDGET` (64 MiB), every composed frame, from frame 0 on and including those `seek` composes on its way, is kept as `Bytes` and handed out as `Picture::shared`; reads and seeks inside the kept frames read no file and copy nothing, a read past them composes forward from the first frame not kept, and at the end of the file the file decoder is closed. Over the budget, or with more frames than the headers said, nothing more is kept. The kept frames go with the decoder. `cargo bench -p rbs-media-anim --bench loop_pass` measures one loop pass. The length is the sum of the delays after the frame-duration rule, read from the frame headers without decoding pixels. A still image is one picture with no frame duration and no length, so the source holds it. There is no sound stream.

## Adapters: `rbs-media-mf` and `rbs-media-avf`

Platform video files: Media Foundation on Windows (`rbs-media-mf`, synchronous `IMFSourceReader`) and AVFoundation on macOS (`rbs-media-avf`, `AVAssetReader`). Both work the same way:

- Each stream has its own reader on the file, with only that stream selected, so reading one stream never queues samples of the other (invariant 2 without a skew buffer). The sound reader is created on the first `next_sound`; a source that is never heard opens no second reader (P13).
- Native pictures (`zero-copy`, the factories' `new`):
  - AVFoundation asks for IOSurface-backed `420v` (NV12, video range, the colour from the buffer's attachments) and hands out the decoded `CVPixelBuffer`'s `IOSurface`, kept in one of 24 slots while a lease names it. A free slot's buffer is released on the worker and VideoToolbox reuses its surface while the decoder lives; a dropped decoder's pool stays on the adapter's janitor while a lease names a slot and for the 10 s grace after that (ADR-0108 decision 7), then is freed there.
  - Media Foundation, opened with `open_for` and the render adapter's LUID, decodes on a D3D11 device of that adapter (`IMFDXGIDeviceManager`, hardware transforms) and asks the video processor for `ARGB32` (`B8G8R8A8`). Each picture is copied on the GPU, cropped to the display aperture, into one of 24 shared NT-handle textures; the worker waits on a D3D11 fence, so the picture is `Ready`. A replaced texture and a dropped decoder's pool keep their handles open for the 10 s grace on the adapter's janitor. A `B8G8R8A8` picture is 4 bytes a pixel where NV12 is 1.5; importing NV12 shared textures on Direct3D 12 is a later step.
  - A picture the platform gives in memory and a file whose device, type or colour cannot be used natively (on macOS: an HDR or unknown transfer, an unknown matrix or primaries) are copied as below. When every slot is referenced, Media Foundation copies the picture and AVFoundation skips it (the clock repeats the previous picture).
- Copied pictures (`cpu-upload`, the factories' `cpu_upload`, and the fallback): requested as 8-bit BGRA/BGRX (Media Foundation's advanced video processing converts and deinterlaces; VideoToolbox decodes) and copied once into `Rgba8`, cropped to the display aperture and turned upright when the rows are bottom-up. Sound is requested as interleaved 32-bit float at the track's own rate and channel count.
- `seek`: Media Foundation moves both readers (`SetCurrentPosition`). An `AVAssetReader` cannot move once it reads, so the AVFoundation adapter replaces the picture reader with one whose time range starts at the cursor, and recreates the sound reader on the next `next_sound`.
- A missing decoder is `Unsupported` and names it (for example: HEVC needs the HEVC Video Extensions from the Microsoft Store). A file with no picture stream is `Unsupported`, so the next adapter can try it.
- Alpha (invariant 13): AVFoundation reads the track's `ContainsAlphaChannel` (ProRes 4444, HEVC with alpha). Under `keep_alpha` such a track opens on the copy path whichever factory opens it, because `420v` has no alpha and `32BGRA` keeps it; a track without alpha keeps the native path. Media Foundation's outputs drop alpha, so under `keep_alpha` it refuses a stream it knows has alpha with `AlphaUnsupported`; its `has_alpha` is false for now, so a file it plays shows as a full-frame picture. The AVFoundation alpha copy is a `cpu-upload` fallback under ADR-0108 decision 4; its exit criterion is a native BGRA alpha import measured below the copy's cost at 4K60.
- A frame of unstated or zero duration continues by the track's nominal rate, then by the previous frame (invariant 4).
- Rotation (invariant 12): AVFoundation reads the track's `preferredTransform`; a turned track is read through an `AVAssetReaderVideoCompositionOutput` with the asset's own video composition (its tracks' transforms, render size and colour tags) and `sourceTrackIDForFrameTiming` set to the track, so a variable frame rate stays variable; a file with a second picture track may not compose (not handled yet). So the turn happens on the GPU in the decode pass, native and copied alike; an upright track keeps the plain track output. Media Foundation takes the turn from the picture track's `tkhd` matrix (`edits.rs`), or from `MF_MT_VIDEO_ROTATION` (counted counter-clockwise) when the file has none. The source reader's video processor applies a stated `MF_MT_VIDEO_ROTATION` itself (measured on Windows 11 for a quarter turn), so the adapter turns a quarter turn only while the output's display aperture still lies the way the stored picture does, and a half turn only when the native type states no rotation. What is left is turned by a D3D11 video processor blit into the shared texture (only then are the textures render targets; a processor without rotation or `B8G8R8A8` support, or a failed blit, sends the decoder to copied pictures), and a copied picture is turned by `rotate_rgba`. Both adapters state the upright size.
- Not handled yet: colour beyond sRGB conversion by the platform, HDR. Media Foundation returns the AAC encoder priming and end padding untrimmed, so the Media Foundation adapter reads the sound track's MP4 or QuickTime edit list itself (`edits.rs`, plain Rust, only the box headers and `moov`) and trims each chunk to whole frames: a leading empty edit delays the sound, the first media edit's start (1024 samples, about 21 ms at 48 kHz, for a usual AAC encoder) is dropped, and nothing after its length is played; the chunk's stamp becomes its presentation time. AVFoundation applies the edit list itself. Only the sound track's first media edit is applied; a picture track's edit list is not (a B-frame file's composition offset is still to be checked on Windows).

Capability: `zero-copy` for `new`, `cpu-upload` for `cpu_upload` (the measured fallback of ADR-0108 decision 4). Each adapter's PR records its numbers from its decode bench example (`mf_decode_bench`, `avf_decode_bench`; `copy` as the third argument measures the copy): time per picture and real-time factor at 1080p60 and 4K60, and the process CPU and memory measured outside the process.

Conformance (`tests/conformance.rs`, run on its own platform; on other platforms the adapter only checks that it refuses): `fixtures/clip.mp4` (H.264 Main 160x90, coded 160x96, 10 fps, 5 frames, red with a green top-left quarter, and 0.5 s of 48 kHz stereo AAC). The tests check upright, cropped `Rgba8` pictures with 100 ms stamps and durations; a stated length near 0.5 s; a seek that moves both streams; interleaved float sound covering 0.5 s give or take one AAC frame; and the refusal of a file that is not media. The native tests check NV12 IOSurfaces (macOS) or `B8G8R8A8` shared textures on the first adapter, read back (Windows), with the same stamps, and a seek after the pictures were released. A machine without the decoder, or one that decodes the fixture off the GPU, skips with a reason.
