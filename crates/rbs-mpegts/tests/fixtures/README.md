# MPEG-TS fixtures

Small transport streams for `tests/fixtures.rs` (ADR-0275 decision 7: x264 defaults with and without b-pyramid, and a stream without B-frames). Each is 1 s of 160x90 `testsrc` at 30 fps (H.264, GOP 15, so two IDR pictures) and a 440 Hz sine as 48 kHz stereo AAC LC (48 ADTS frames), muxed by FFmpeg's MPEG-TS muxer.

Made with FFmpeg 6.1.1 (Ubuntu 24.04 `/usr/bin/ffmpeg`, libx264):

```sh
common="-y -f lavfi -i testsrc=size=160x90:rate=30 -f lavfi -i sine=frequency=440:sample_rate=48000 \
  -t 1 -pix_fmt yuv420p -g 15 -c:a aac -b:a 64k -ac 2 \
  -fflags +bitexact -flags:v +bitexact -flags:a +bitexact -f mpegts"
ffmpeg $common -c:v libx264 -x264-params b-adapt=0 x264-default.ts
ffmpeg $common -c:v libx264 -x264-params b-adapt=0:bframes=3:b-pyramid=none x264-bframes-no-pyramid.ts
ffmpeg $common -c:v libx264 -profile:v baseline x264-baseline.ts
```

- `x264-default.ts`: x264's defaults (`bframes=3`, `b-pyramid=normal`). `b-adapt=0` makes x264 use all three B-frames on this simple picture, where its adaptive decision would choose none.
- `x264-bframes-no-pyramid.ts`: `bframes=3`, `b-pyramid=none`.
- `x264-baseline.ts`: the baseline profile, no B-frames.

Check a file with `ffprobe -show_entries packet=pts,dts,flags -select_streams v <file>`.
