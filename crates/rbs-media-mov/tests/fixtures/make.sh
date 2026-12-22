#!/bin/sh
# Makes the rbs-media-mov fixtures with FFmpeg (run once; the files are kept, never
# edited). The picture of frame N at (X, Y) is
#   r = 4X, g = 7Y, b = 40N, a = 128 inside the 8x8 box at (8N, 8), else 4X
# (tests/conformance.rs `expected`), 64x36, 5 frames at 10 fps, a sync sample every
# 3 frames so frames 1, 2 and 4 are Animation delta frames.
set -eu
PIC="geq=r='X*4':g='Y*7':b='N*40':a='if(between(X,N*8,N*8+7)*between(Y,8,15),128,X*4)'"
SRC="color=c=black:s=64x36:r=10:d=0.5,format=rgba,$PIC"
TONE="aevalsrc='0.5*sin(2*PI*440*t)|0.25*sin(2*PI*440*t)':s=8000:d=0.2"
ff() { ffmpeg -hide_banner -loglevel error -y "$@"; }
ff -f lavfi -i "$SRC" -c:v qtrle -pix_fmt argb -g 3 anim32.mov
ff -f lavfi -i "$SRC" -c:v qtrle -pix_fmt rgb24 -g 3 anim24.mov
ff -f lavfi -i "$SRC" -c:v png -pix_fmt rgba png.mov
ff -f lavfi -i "$SRC" -frames:v 1 -c:v prores_ks -profile:v 4444 -pix_fmt yuva444p10le prores4444.mov
for codec in pcm_s16le pcm_s16be pcm_s24le pcm_s24be pcm_s32le pcm_f32le pcm_f32be pcm_u8; do
  ff -f lavfi -i "$SRC" -f lavfi -i "$TONE" -t 0.2 -c:v png -pix_fmt rgba -c:a $codec "sound_$codec.mov"
done
