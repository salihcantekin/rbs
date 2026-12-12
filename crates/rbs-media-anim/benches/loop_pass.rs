//! Cost of one loop pass of an animated GIF once the source has played it once
//! (perf audit C-16, ADR-0218): a seek back to the start and every picture of the
//! pass. Without kept frames each pass decodes and composes every frame again and
//! allocates a new buffer per picture; with them a pass hands out shared buffers.

#![allow(clippy::expect_used)] // A bench fails by panicking.

use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::time::Duration;

use criterion::{Criterion, criterion_group, criterion_main};
use rbs_media_anim::AnimDecoder;
use rbs_media_decode::MediaDecoder;

/// Writes a `frames`-frame GIF of `w` x `h` with changing content and a 40 ms delay.
fn write_gif(path: &Path, w: u16, h: u16, frames: u16) {
    let file = std::fs::File::create(path).expect("create gif");
    let palette: Vec<u8> = (0..=255u8).flat_map(|i| [i, 255 - i, i / 2]).collect();
    let mut encoder = gif::Encoder::new(file, w, h, &palette).expect("encoder");
    encoder.set_repeat(gif::Repeat::Infinite).expect("repeat");
    for n in 0..frames {
        let frame = gif::Frame {
            width: w,
            height: h,
            delay: 4,
            buffer: (0..usize::from(w) * usize::from(h))
                .map(|i| ((i / 7 + usize::from(n) * 13) % 256) as u8)
                .collect::<Vec<u8>>()
                .into(),
            ..gif::Frame::default()
        };
        encoder.write_frame(&frame).expect("frame");
    }
}

fn pass(dec: &mut AnimDecoder) -> usize {
    dec.seek(Duration::ZERO).expect("seek");
    let mut n = 0;
    while let Some(sample) = dec.next_picture().expect("picture") {
        black_box(&sample);
        n += 1;
    }
    n
}

fn loop_pass(c: &mut Criterion) {
    let dir = std::env::temp_dir().join(format!("rbs-anim-bench-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    for (name, w, h, frames) in [("480x270x30", 480, 270, 30), ("1280x720x10", 1280, 720, 10)] {
        let path: PathBuf = dir.join(format!("{name}.gif"));
        write_gif(&path, w, h, frames);
        let mut dec = AnimDecoder::open(&path).expect("open");
        // The first pass, as the source plays it once.
        assert_eq!(pass(&mut dec), usize::from(frames));
        c.bench_function(&format!("loop_pass/{name}"), |b| b.iter(|| pass(&mut dec)));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

criterion_group!(benches, loop_pass);
criterion_main!(benches);
