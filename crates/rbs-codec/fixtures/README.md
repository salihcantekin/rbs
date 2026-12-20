# rbs-codec fixtures

## `b-frames-128x96.h264`

The clip of the live video decoder suite's `decode-order-stamps` case
(`rbs_codec::conformance::b_frame_clip`, ADR-0275 decision 7): 12 pictures of H.264
High at 128 x 96 with B-frames as x264 sends them by default (`bframes=3` with
b-pyramid), in decode order, 1775 bytes.

- Annex B with 4-byte start codes. Every access unit starts with an access unit
  delimiter (NAL type 9), which the clip loader uses to split packets and drops.
- The first access unit carries the SPS, the PPS and the IDR. The SEI with x264's
  settings is removed to keep the file small.
- The SPS states `max_num_reorder_frames` 2 and `max_dec_frame_buffering` 4.
- Presentation index of each access unit, in decode order:
  `0 4 2 1 3 8 6 5 7 11 9 10` (`B_FRAME_ORDER` in `src/conformance.rs`). The loader
  gives packet `i` a DTS two frames before its decode index, as an MPEG-TS or MP4
  muxer does, so DTS never passes PTS.

Made with FFmpeg 6.1.1 (Ubuntu 24.04, libx264):

```sh
ffmpeg -f lavfi -i testsrc=size=128x96:rate=30 -frames:v 12 -c:v libx264 \
  -preset veryfast -x264-params "bframes=3:b-adapt=0:keyint=12:scenecut=0:aud=1" \
  -pix_fmt yuv420p -bsf:v filter_units=remove_types=6 clip.mp4
ffmpeg -i clip.mp4 -c copy -bsf:v h264_mp4toannexb -f h264 b-frames-128x96.h264
```

`b-adapt=0` keeps the B-frames: the test picture changes too little for x264's
adaptive choice to place any. Read the order back with
`ffprobe -v error -show_entries packet=pts,dts,flags -of csv clip.mp4` (PTS in
units of 512, one frame each).
