//! B-frames end to end (ADR-0211): real H.264 with 3 B-frames from the `ffmpeg`
//! command-line tool, labelled the way a hardware encoder session labels reordered
//! pictures (pts = the frame's time, dts = the time of the frame submitted 3 frames
//! earlier, the first ones 3 intervals before the first frame), muxed with AAC. FFmpeg
//! must decode every frame without errors, in display order, start video and audio
//! together, and seek to a keyframe in the middle to the same picture a full decode
//! gives. Ignored by default because CI has no `ffmpeg`; run with
//! `cargo test -p rbs-mux-matroska --test b_frames_ffmpeg -- --ignored`.

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

#[path = "../../rbs-mux/tests/support/b_frames.rs"]
mod b_frames;

use rbs_core::media::ContainerId;
use rbs_mux_matroska::MatroskaMuxerFactory;

#[test]
#[ignore = "needs the ffmpeg command-line tool"]
fn ffmpeg_plays_and_seeks_b_frames_in_sync() {
    b_frames::check(&MatroskaMuxerFactory, ContainerId::Matroska, "mkv");
}
