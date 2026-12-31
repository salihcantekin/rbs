//! System-memory upload of source frames and the non-blocking NV12 download for encoders
//! (spec docs/specs/gpu-compositor.md, "System-memory upload" and "System-memory
//! download").

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use crate::common;
use crate::common::{assert_close, solid};
use rbs_core::media::{
    Bytes, ColorSpace, FramePayload, PixelFormat, PlaneLayout, Size, SystemFrame, VideoFormat,
    VideoFrame,
};
use rbs_core::time::Timestamp;
use rbs_gpu::download::{DOWNLOAD_BUFFERS, DOWNLOAD_RING};
use rbs_gpu::{DownloadShare, SourceUpload, TexturePool, YuvDownload, YuvFormat, readback};

const W: u32 = 32;
const H: u32 = 16;

fn canvas_frame(pool: &TexturePool, id: rbs_gpu::TextureId, t: u64) -> VideoFrame {
    let format = VideoFormat::new(
        Size::new(W, H),
        PixelFormat::Rgba16Float,
        ColorSpace::LINEAR_BT709,
    );
    pool.frame(id, format, Timestamp::from_nanos(t))
        .unwrap()
        .with_sequence(t)
}

#[test]
fn download_delivers_nv12_codes_and_counts_the_cpu_copy() {
    let Some(ctx) = common::gpu() else { return };
    let mut pool = TexturePool::new();
    // Linear 0.5 grey: Y = 16 + 219 * oetf(0.5), neutral chroma.
    let canvas = solid(ctx, &mut pool, W, H, [0.5, 0.5, 0.5, 1.0]);
    let mut down = YuvDownload::new(ctx, YuvFormat::Nv12, W, H).unwrap();
    let copied = ctx.metrics().frames_cpu_copied();

    assert!(
        down.submit(ctx, &pool, &canvas_frame(&pool, canvas, 7))
            .unwrap()
    );
    ctx.wait_idle().unwrap();
    ctx.poll();
    let frame = down.take_ready(ctx).unwrap().expect("a completed frame");
    assert_eq!(frame.timestamp(), Timestamp::from_nanos(7));
    assert_eq!(frame.sequence(), 7);
    assert_eq!(*frame.format(), *down.format());
    let FramePayload::System(sys) = frame.payload() else {
        panic!("not a system frame");
    };
    let (luma, ls) = sys.plane(0).unwrap();
    let (chroma, cs) = sys.plane(1).unwrap();
    assert_eq!(ls, down.stride());
    let want_y = (16.0 + 219.0 * (1.055 * 0.5f64.powf(1.0 / 2.4) - 0.055)).round() as u8;
    for y in 0..H as usize {
        for x in 0..W as usize {
            assert!(luma[y * ls + x].abs_diff(want_y) <= 1, "luma at {x},{y}");
        }
    }
    for y in 0..H as usize / 2 {
        for x in 0..W as usize {
            assert!(chroma[y * cs + x].abs_diff(128) <= 1, "chroma at {x},{y}");
        }
    }
    assert!(ctx.metrics().frames_cpu_copied() > copied);
    assert_eq!(down.stats().delivered, 1);
    assert_eq!(down.in_flight(), 0);
}

/// The equal-size NV12 dispatch writes 4x2 blocks as whole words. A width that is not
/// a multiple of four ends in a half block: its last two columns must still be right.
#[test]
fn download_writes_every_column_of_a_width_that_ends_in_a_half_block() {
    let Some(ctx) = common::gpu() else { return };
    const W: u32 = 10;
    const H: u32 = 4;
    let mut pool = TexturePool::new();
    let canvas = pool
        .acquire(
            ctx,
            &rbs_gpu::TextureDesc::source(W, H, wgpu::TextureFormat::Rgba16Float),
        )
        .unwrap();
    // Linear grey that rises with the column, the same on every row.
    let level = |x: u32| (x + 1) as f32 / (W + 2) as f32;
    let data: Vec<u8> = (0..H)
        .flat_map(|_| 0..W)
        .flat_map(|x| {
            let v = level(x);
            [v, v, v, 1.0]
                .into_iter()
                .flat_map(|c| common::f32_to_f16(c).to_le_bytes())
                .collect::<Vec<_>>()
        })
        .collect();
    readback::upload(ctx, &pool, canvas, &data).unwrap();
    let mut down = YuvDownload::new(ctx, YuvFormat::Nv12, W, H).unwrap();
    let format = VideoFormat::new(
        Size::new(W, H),
        PixelFormat::Rgba16Float,
        ColorSpace::LINEAR_BT709,
    );
    let frame = pool.frame(canvas, format, Timestamp::ZERO).unwrap();
    assert!(down.submit(ctx, &pool, &frame).unwrap());
    ctx.wait_idle().unwrap();
    ctx.poll();
    let frame = down.take_ready(ctx).unwrap().expect("a completed frame");
    let FramePayload::System(sys) = frame.payload() else {
        panic!("not a system frame");
    };
    let (luma, ls) = sys.plane(0).unwrap();
    let (chroma, cs) = sys.plane(1).unwrap();
    for y in 0..H as usize {
        for x in 0..W {
            let v = f64::from(level(x));
            let want = (16.0 + 219.0 * (1.055 * v.powf(1.0 / 2.4) - 0.055)).round() as u8;
            let got = luma[y * ls + x as usize];
            assert!(
                got.abs_diff(want) <= 1,
                "luma at {x},{y}: {got} want {want}"
            );
        }
    }
    for y in 0..H as usize / 2 {
        for x in 0..W as usize {
            let got = chroma[y * cs + x];
            assert!(got.abs_diff(128) <= 1, "chroma at {x},{y}: {got}");
        }
    }
}

#[test]
fn download_refuses_when_the_ring_is_full_and_keeps_only_the_newest() {
    let Some(ctx) = common::gpu() else { return };
    let mut pool = TexturePool::new();
    let canvas = solid(ctx, &mut pool, W, H, [0.2, 0.4, 0.6, 1.0]);
    let mut down = YuvDownload::new(ctx, YuvFormat::Nv12, W, H).unwrap();
    for t in 0..DOWNLOAD_RING as u64 {
        assert!(
            down.submit(ctx, &pool, &canvas_frame(&pool, canvas, t))
                .unwrap()
        );
    }
    // Nothing taken yet: every staging buffer is in flight.
    assert!(
        !down
            .submit(ctx, &pool, &canvas_frame(&pool, canvas, 99))
            .unwrap()
    );
    assert_eq!(down.stats().busy, 1);
    ctx.wait_idle().unwrap();
    ctx.poll();
    let frame = down.take_ready(ctx).unwrap().unwrap();
    assert_eq!(frame.sequence(), DOWNLOAD_RING as u64 - 1, "the newest one");
    assert_eq!(down.stats().stale, DOWNLOAD_RING as u64 - 1);
    assert_eq!(down.in_flight(), 0);
}

#[test]
fn take_oldest_passes_every_completed_frame_in_order() {
    let Some(ctx) = common::gpu() else { return };
    let mut pool = TexturePool::new();
    let canvas = solid(ctx, &mut pool, W, H, [0.2, 0.4, 0.6, 1.0]);
    let mut down = YuvDownload::new(ctx, YuvFormat::Nv12, W, H).unwrap();
    for t in 0..DOWNLOAD_RING as u64 {
        assert!(
            down.submit(ctx, &pool, &canvas_frame(&pool, canvas, t))
                .unwrap()
        );
    }
    ctx.wait_idle().unwrap();
    ctx.poll();
    // All completed in the same poll; none is dropped as stale.
    for t in 0..DOWNLOAD_RING as u64 {
        assert_eq!(down.in_flight(), DOWNLOAD_RING - t as usize);
        let frame = down.take_oldest(ctx).unwrap().expect("a completed frame");
        assert_eq!(frame.sequence(), t);
    }
    assert!(down.take_oldest(ctx).unwrap().is_none());
    assert_eq!(down.in_flight(), 0);
    let stats = down.stats();
    assert_eq!((stats.stale, stats.delivered), (0, DOWNLOAD_RING as u64));
}

/// The first luma byte of a system frame and where its plane starts.
fn first_luma(frame: &VideoFrame) -> (u8, *const u8) {
    let FramePayload::System(sys) = frame.payload() else {
        panic!("not a system frame");
    };
    let (luma, _) = sys.plane(0).unwrap();
    (luma[0], luma.as_ptr())
}

#[test]
fn a_repeat_delivers_the_picture_before_it_without_a_copy() {
    let Some(ctx) = common::gpu() else { return };
    let mut pool = TexturePool::new();
    let canvas = solid(ctx, &mut pool, W, H, [0.5, 0.5, 0.5, 1.0]);
    let mut down = YuvDownload::new(ctx, YuvFormat::Nv12, W, H).unwrap();
    assert!(
        down.submit(ctx, &pool, &canvas_frame(&pool, canvas, 1))
            .unwrap()
    );
    ctx.wait_idle().unwrap();
    ctx.poll();
    let first = down.take_ready(ctx).unwrap().expect("a completed frame");
    // A canvas that did not change: queued again with the next tick's stamp (R-03).
    assert!(down.submit_repeat(Timestamp::from_nanos(2), 1));
    assert_eq!(down.in_flight(), 1);
    let again = down.take_ready(ctx).unwrap().expect("the repeat");
    assert_eq!(
        (again.timestamp(), again.sequence()),
        (Timestamp::from_nanos(2), 1)
    );
    assert_eq!(
        first_luma(&again),
        first_luma(&first),
        "the same buffer, no copy"
    );
    // The same picture id, so an encoder may reuse its input (ADR-0146).
    assert!(!first.picture().is_none());
    assert_eq!(again.picture(), first.picture());
    // A new readback of the same canvas is new bytes: a new id.
    assert!(
        down.submit(ctx, &pool, &canvas_frame(&pool, canvas, 3))
            .unwrap()
    );
    ctx.wait_idle().unwrap();
    ctx.poll();
    let fresh = down.take_ready(ctx).unwrap().expect("a completed frame");
    assert!(!fresh.picture().is_none());
    assert_ne!(fresh.picture(), first.picture());
    // Not a copy: `converted` stays at one (the shared device's `frames_cpu_copied` is
    // also counted by the other tests of this binary).
    let stats = down.stats();
    assert_eq!(
        (stats.delivered, stats.repeated, stats.converted),
        (3, 1, 2)
    );
    assert_eq!(down.in_flight(), 0);
}

#[test]
fn a_repeat_comes_out_after_the_readback_before_it() {
    let Some(ctx) = common::gpu() else { return };
    let mut pool = TexturePool::new();
    let grey = solid(ctx, &mut pool, W, H, [0.5, 0.5, 0.5, 1.0]);
    let white = solid(ctx, &mut pool, W, H, [1.0, 1.0, 1.0, 1.0]);
    let mut down = YuvDownload::new(ctx, YuvFormat::Nv12, W, H).unwrap();
    // In order: grey, white, white again.
    assert!(
        down.submit(ctx, &pool, &canvas_frame(&pool, grey, 1))
            .unwrap()
    );
    assert!(
        down.submit(ctx, &pool, &canvas_frame(&pool, white, 2))
            .unwrap()
    );
    assert!(down.submit_repeat(Timestamp::from_nanos(3), 2));
    ctx.wait_idle().unwrap();
    ctx.poll();
    let a = down.take_oldest(ctx).unwrap().unwrap();
    let b = down.take_oldest(ctx).unwrap().unwrap();
    let c = down.take_oldest(ctx).unwrap().unwrap();
    assert_eq!(
        [a.timestamp(), b.timestamp(), c.timestamp()].map(Timestamp::as_nanos),
        [1, 2, 3]
    );
    assert_ne!(first_luma(&a).0, first_luma(&b).0);
    assert_eq!(
        first_luma(&c),
        first_luma(&b),
        "the repeat shows the picture before it"
    );

    // Newest first: a repeat is never merged into the readback before it. Each is one
    // frame of a constant frame rate output, so the repeat waits for the next take.
    let white_y = first_luma(&c).0;
    drop((a, b, c));
    assert!(
        down.submit(ctx, &pool, &canvas_frame(&pool, grey, 4))
            .unwrap()
    );
    assert!(down.submit_repeat(Timestamp::from_nanos(5), 4));
    ctx.wait_idle().unwrap();
    ctx.poll();
    let d = down.take_ready(ctx).unwrap().unwrap();
    assert_eq!(d.timestamp(), Timestamp::from_nanos(4));
    assert_ne!(first_luma(&d).0, white_y, "grey, not the white before it");
    let e = down.take_ready(ctx).unwrap().unwrap();
    assert_eq!(e.timestamp(), Timestamp::from_nanos(5));
    assert_eq!(first_luma(&e), first_luma(&d), "the repeat shows grey");
    assert!(down.take_ready(ctx).unwrap().is_none());
    assert_eq!(down.stats().stale, 0, "nothing dropped");
}

#[test]
fn a_repeat_with_no_picture_before_it_is_counted_as_failed() {
    let Some(ctx) = common::gpu() else { return };
    let mut down = YuvDownload::new(ctx, YuvFormat::Nv12, W, H).unwrap();
    assert!(down.submit_repeat(Timestamp::from_nanos(1), 1));
    assert!(down.take_ready(ctx).unwrap().is_none());
    let stats = down.stats();
    assert_eq!((stats.failed, stats.delivered, stats.repeated), (1, 0, 0));
    assert_eq!(down.in_flight(), 0);
}

#[test]
fn a_full_ring_refuses_a_repeat() {
    let Some(ctx) = common::gpu() else { return };
    let mut down = YuvDownload::new(ctx, YuvFormat::Nv12, W, H).unwrap();
    for t in 0..DOWNLOAD_RING as u64 {
        assert!(down.submit_repeat(Timestamp::from_nanos(t), t));
    }
    assert!(!down.submit_repeat(Timestamp::from_nanos(9), 9));
    assert_eq!(down.stats().busy, 1);
}

#[test]
fn download_drops_frames_while_consumers_hold_every_buffer_and_reuses_them_after() {
    let Some(ctx) = common::gpu() else { return };
    let mut pool = TexturePool::new();
    let canvas = solid(ctx, &mut pool, W, H, [0.2, 0.4, 0.6, 1.0]);
    let mut down = YuvDownload::new(ctx, YuvFormat::Nv12, W, H).unwrap();
    let mut held = Vec::new();
    let mut ptrs = Vec::new();
    for t in 0..DOWNLOAD_BUFFERS as u64 + 1 {
        down.submit(ctx, &pool, &canvas_frame(&pool, canvas, t))
            .unwrap();
        ctx.wait_idle().unwrap();
        ctx.poll();
        match down.take_ready(ctx).unwrap() {
            Some(f) => {
                let FramePayload::System(sys) = f.payload() else {
                    panic!()
                };
                ptrs.push(sys.data().as_ptr());
                held.push(f);
            }
            None => assert_eq!(t, DOWNLOAD_BUFFERS as u64, "dropped too early"),
        }
    }
    assert_eq!(down.stats().no_buffer, 1);
    held.clear();
    down.submit(ctx, &pool, &canvas_frame(&pool, canvas, 100))
        .unwrap();
    ctx.wait_idle().unwrap();
    ctx.poll();
    let again = down.take_ready(ctx).unwrap().unwrap();
    let FramePayload::System(sys) = again.payload() else {
        panic!()
    };
    assert!(ptrs.contains(&sys.data().as_ptr()), "a recycled buffer");
}

fn shared(ctx: &rbs_gpu::GpuContext, share: &DownloadShare, w: u32, h: u32) -> YuvDownload {
    YuvDownload::scaled_tone_shared(
        ctx,
        share,
        YuvFormat::Nv12,
        W,
        H,
        w,
        h,
        DOWNLOAD_BUFFERS,
        ColorSpace::BT709_LIMITED,
        false,
    )
    .unwrap()
}

#[test]
fn downloads_of_one_share_read_a_picture_back_once_with_their_own_stamps() {
    let Some(ctx) = common::gpu() else { return };
    let mut pool = TexturePool::new();
    let canvas = solid(ctx, &mut pool, W, H, [0.5, 0.5, 0.5, 1.0]);
    let share = DownloadShare::new();
    let mut a = shared(ctx, &share, W, H);
    let mut b = shared(ctx, &share, W, H);
    assert_eq!(share.users(), 2);
    let copied = ctx.metrics().frames_cpu_copied();
    let frame = canvas_frame(&pool, canvas, 5);
    // The recording's own stamp, and a stream's shifted one, of one canvas picture.
    assert!(a.submit(ctx, &pool, &frame).unwrap());
    assert!(
        b.submit_at(ctx, &pool, &frame, Timestamp::from_nanos(3), 42)
            .unwrap()
    );
    assert_eq!((a.stats().joined, b.stats().joined), (0, 1));
    assert_eq!((a.stats().converted, b.stats().converted), (1, 1));
    ctx.wait_idle().unwrap();
    ctx.poll();
    let fa = a.take_ready(ctx).unwrap().expect("a's frame");
    let fb = b.take_ready(ctx).unwrap().expect("b's frame");
    assert_eq!(
        (fa.timestamp(), fa.sequence()),
        (Timestamp::from_nanos(5), 5)
    );
    assert_eq!(
        (fb.timestamp(), fb.sequence()),
        (Timestamp::from_nanos(3), 42)
    );
    assert_eq!(first_luma(&fa), first_luma(&fb), "one buffer, one copy");
    assert_eq!(fa.picture(), fb.picture(), "one buffer, one picture id");
    assert_eq!(ctx.metrics().frames_cpu_copied() - copied, 1);
    assert_eq!((a.in_flight(), b.in_flight()), (0, 0));
    // Each repeats its own last frame afterwards.
    assert!(b.submit_repeat(Timestamp::from_nanos(4), 43));
    let again = b.take_ready(ctx).unwrap().expect("b's repeat");
    assert_eq!(first_luma(&again), first_luma(&fb));
    assert_eq!(again.picture(), fb.picture());
}

#[test]
fn a_shared_download_converts_a_picture_the_other_did_not_queue() {
    let Some(ctx) = common::gpu() else { return };
    let mut pool = TexturePool::new();
    let canvas = solid(ctx, &mut pool, W, H, [0.2, 0.4, 0.6, 1.0]);
    let share = DownloadShare::new();
    let mut a = shared(ctx, &share, W, H);
    let mut b = shared(ctx, &share, W, H);
    let copied = ctx.metrics().frames_cpu_copied();
    // `a` is paused (takes nothing); `b` takes two pictures.
    assert!(
        b.submit(ctx, &pool, &canvas_frame(&pool, canvas, 1))
            .unwrap()
    );
    assert!(
        a.submit(ctx, &pool, &canvas_frame(&pool, canvas, 2))
            .unwrap()
    );
    assert!(
        b.submit(ctx, &pool, &canvas_frame(&pool, canvas, 2))
            .unwrap()
    );
    assert_eq!((a.stats().joined, b.stats().joined), (0, 1));
    ctx.wait_idle().unwrap();
    ctx.poll();
    // `b` keeps the newest; picture 1 is stale and never copied.
    let fb = b.take_ready(ctx).unwrap().unwrap();
    assert_eq!(fb.sequence(), 2);
    assert_eq!(b.stats().stale, 1);
    let fa = a.take_ready(ctx).unwrap().unwrap();
    assert_eq!(fa.sequence(), 2);
    assert_eq!(first_luma(&fa), first_luma(&fb));
    assert_eq!(ctx.metrics().frames_cpu_copied() - copied, 1);
}

#[test]
fn a_share_joins_only_downloads_of_the_same_shape_and_frees_slots_on_drop() {
    let Some(ctx) = common::gpu() else { return };
    let mut pool = TexturePool::new();
    let canvas = solid(ctx, &mut pool, W, H, [0.2, 0.4, 0.6, 1.0]);
    let share = DownloadShare::new();
    let mut a = shared(ctx, &share, W, H);
    // Another size: a readback of its own, which later downloads of that size join.
    let mut small = shared(ctx, &share, W / 2, H / 2);
    let frame = canvas_frame(&pool, canvas, 7);
    assert!(a.submit(ctx, &pool, &frame).unwrap());
    assert!(small.submit(ctx, &pool, &frame).unwrap());
    assert_eq!(small.stats().joined, 0);
    assert_eq!(small.format().size, Size::new(W / 2, H / 2));
    drop(small);
    // `a`'s readback is not reachable from the share any more; a new one is made.
    let mut c = shared(ctx, &share, W, H);
    assert!(c.submit(ctx, &pool, &frame).unwrap());
    assert_eq!(c.stats().joined, 0);
    // Joined downloads fill the ring together; one dropped hands its slots back.
    let mut d = shared(ctx, &share, W, H);
    for t in 10..10 + DOWNLOAD_RING as u64 - 1 {
        let f = canvas_frame(&pool, canvas, t);
        assert!(c.submit(ctx, &pool, &f).unwrap());
        assert!(d.submit(ctx, &pool, &f).unwrap());
    }
    assert_eq!(d.stats().joined, DOWNLOAD_RING as u64 - 1);
    drop(c);
    ctx.wait_idle().unwrap();
    ctx.poll();
    let last = d.take_ready(ctx).unwrap().unwrap();
    assert_eq!(last.sequence(), 10 + DOWNLOAD_RING as u64 - 2);
    assert_eq!(d.in_flight(), 0);
    drop(a);
}

fn system(format: VideoFormat, data: Vec<u8>, planes: &[PlaneLayout]) -> VideoFrame {
    let frame = SystemFrame::new(format, Bytes::from(data), planes).unwrap();
    VideoFrame::system(Timestamp::from_nanos(5), frame, None).with_sequence(3)
}

#[test]
fn upload_writes_bgra_with_padded_rows() {
    let Some(ctx) = common::gpu() else { return };
    let mut pool = TexturePool::new();
    let stride = W as usize * 4 + 12;
    let mut data = vec![0u8; stride * H as usize];
    for row in data.chunks_mut(stride) {
        for px in row[..W as usize * 4].chunks_mut(4) {
            px.copy_from_slice(&[10, 20, 30, 255]); // B, G, R, A
        }
    }
    let format = VideoFormat::new(Size::new(W, H), PixelFormat::Bgra8, ColorSpace::SRGB);
    let frame = system(format, data, &[PlaneLayout { offset: 0, stride }]);
    let mut up = SourceUpload::new();
    let out = up.upload(ctx, &mut pool, frame).unwrap();
    assert_eq!(out.timestamp(), Timestamp::from_nanos(5));
    assert_eq!(out.sequence(), 3);
    let FramePayload::Texture(id) = *out.payload() else {
        panic!("not a texture");
    };
    let bytes = readback::read_bytes(ctx, &pool, id).unwrap();
    assert_eq!(&bytes[..4], &[10, 20, 30, 255]);
    assert_eq!(up.uploaded(), 1);
}

/// Pictures uploaded one after another without waiting, each kept: more than the staging
/// buffers of a source, in rows that are and are not aligned for the GPU copy.
#[test]
fn every_uploaded_picture_keeps_its_own_pixels() {
    let Some(ctx) = common::gpu() else { return };
    let row = W as usize * 4;
    for stride in [row, row + 12, row.next_multiple_of(256), 512] {
        let mut pool = TexturePool::new();
        let mut up = SourceUpload::new().keep_staging_above(0);
        let format = VideoFormat::new(Size::new(W, H), PixelFormat::Bgra8, ColorSpace::SRGB);
        let pixel = |n: usize, x: usize, y: usize| [n as u8 * 10, x as u8, y as u8, 255];
        let frames: Vec<_> = (0..8)
            .map(|n| {
                // The last row ends at its last pixel.
                let mut data = vec![0u8; stride * (H as usize - 1) + row];
                for (y, line) in data.chunks_mut(stride).enumerate() {
                    for (x, px) in line[..row].chunks_mut(4).enumerate() {
                        px.copy_from_slice(&pixel(n, x, y));
                    }
                }
                let frame = system(format, data, &[PlaneLayout { offset: 0, stride }]);
                up.upload(ctx, &mut pool, frame).unwrap()
            })
            .collect();
        for (n, frame) in frames.iter().enumerate() {
            let FramePayload::Texture(id) = *frame.payload() else {
                panic!("not a texture");
            };
            let bytes = readback::read_bytes(ctx, &pool, id).unwrap();
            for (i, px) in bytes.chunks(4).enumerate() {
                let (x, y) = (i % W as usize, i / W as usize);
                assert_eq!(px, pixel(n, x, y), "stride {stride} picture {n} at {x},{y}");
            }
        }
    }
}

/// The second NV12 picture goes through the source's own staging buffer: both planes
/// land in their textures.
#[test]
fn a_later_nv12_picture_has_its_own_luma_and_chroma() {
    let Some(ctx) = common::gpu() else { return };
    let mut pool = TexturePool::new();
    let mut up = SourceUpload::new().keep_staging_above(0);
    let mut rgb = rbs_gpu::yuv_decode::YuvToRgb::new();
    let (w, h) = (W as usize, H as usize);
    let format = VideoFormat::new(
        Size::new(W, H),
        PixelFormat::Nv12,
        ColorSpace::BT709_LIMITED,
    );
    let mut shown = |cb: u8, cr: u8| {
        let mut data = vec![126u8; w * h];
        data.extend([cb, cr].repeat(w * h / 4));
        let planes = [0, w * h].map(|offset| PlaneLayout { offset, stride: w });
        let out = up
            .upload(ctx, &mut pool, system(format, data, &planes))
            .unwrap();
        let decoded = rgb.rgb(ctx, &mut pool, &out).unwrap();
        let FramePayload::Texture(id) = *decoded.payload() else {
            panic!("not a texture");
        };
        readback::read_linear(ctx, &pool, id).unwrap()
    };
    let grey = shown(128, 128);
    let red = shown(110, 200);
    let blue = shown(200, 110);
    for px in &red {
        assert!(px[0] > grey[0][0] + 0.1 && px[2] < grey[0][2], "red {px:?}");
    }
    for px in &blue {
        assert!(
            px[2] > grey[0][2] + 0.1 && px[0] < grey[0][0],
            "blue {px:?}"
        );
    }
}

#[test]
fn upload_keeps_nv12_and_decodes_on_demand() {
    let Some(ctx) = common::gpu() else { return };
    let mut pool = TexturePool::new();
    // Limited-range grey: Y = 126 (code 128 on screen, ADR-0174; checked loosely),
    // Cb = Cr = 128.
    let (w, h) = (W as usize, H as usize);
    let mut data = vec![126u8; w * h];
    data.extend(std::iter::repeat_n(128u8, w * h / 2));
    let format = VideoFormat::new(
        Size::new(W, H),
        PixelFormat::Nv12,
        ColorSpace::BT709_LIMITED,
    );
    let frame = system(
        format,
        data,
        &[
            PlaneLayout {
                offset: 0,
                stride: w,
            },
            PlaneLayout {
                offset: w * h,
                stride: w,
            },
        ],
    );
    let mut up = SourceUpload::new();
    let out = up.upload(ctx, &mut pool, frame).unwrap();
    // The frame stays 4:2:0 with its colour (perf audit R-11 step b); RGB consumers
    // decode it, the compositor samples it as it is.
    assert_eq!(out.format().pixel_format, PixelFormat::Nv12);
    assert_eq!(out.format().color, ColorSpace::BT709_LIMITED);
    let mut rgb = rbs_gpu::yuv_decode::YuvToRgb::new();
    let decoded = rgb.rgb(ctx, &mut pool, &out).unwrap();
    let FramePayload::Texture(id) = *decoded.payload() else {
        panic!("not a texture");
    };
    let px = readback::read_linear(ctx, &pool, id).unwrap();
    let g = px[0][0];
    assert_close(px[0], [g, g, g, 1.0], 0.01);
    // Display-referred (ADR-0174): Y' = 110 / 219 through the sRGB EOTF, about 0.216; the
    // old scene-referred decode gave about 0.262.
    let prime = 110.0f32 / 219.0;
    let want = ((prime + 0.055) / 1.055).powf(2.4);
    assert!((g - want).abs() < 0.01, "grey {g}, want {want}");
    rgb.release();
    // The second frame reuses the freed 4:2:0 slot.
    let allocated = pool.allocated();
    let mut data = vec![126u8; w * h];
    data.extend(std::iter::repeat_n(128u8, w * h / 2));
    let frame = system(
        format,
        data,
        &[
            PlaneLayout {
                offset: 0,
                stride: w,
            },
            PlaneLayout {
                offset: w * h,
                stride: w,
            },
        ],
    );
    drop(out);
    up.upload(ctx, &mut pool, frame).unwrap();
    assert_eq!(pool.allocated(), allocated);
    up.release(&mut pool);
}

/// ADR-0066 decision 4: a wide canvas fitted into a 4:3 output keeps its aspect ratio,
/// with black bars above and below and the picture's colour in the middle.
#[test]
fn a_scaled_download_fits_the_canvas_with_black_bars() {
    let Some(ctx) = common::gpu() else { return };
    let mut pool = TexturePool::new();
    // 32 x 16 (2:1) into 16 x 16: the picture is 16 x 8, centred, rows 4..12.
    let canvas = solid(ctx, &mut pool, W, H, [0.5, 0.5, 0.5, 1.0]);
    let (ow, oh) = (16u32, 16u32);
    let mut down =
        YuvDownload::scaled(ctx, YuvFormat::Nv12, W, H, ow, oh, DOWNLOAD_BUFFERS + 4).unwrap();
    assert_eq!(down.format().size, Size::new(ow, oh));
    assert!(
        down.submit(ctx, &pool, &canvas_frame(&pool, canvas, 1))
            .unwrap()
    );
    ctx.wait_idle().unwrap();
    ctx.poll();
    let frame = down.take_ready(ctx).unwrap().expect("a completed frame");
    let FramePayload::System(sys) = frame.payload() else {
        panic!("not a system frame");
    };
    let (luma, ls) = sys.plane(0).unwrap();
    let (chroma, cs) = sys.plane(1).unwrap();
    let grey = (16.0 + 219.0 * (1.055 * 0.5f64.powf(1.0 / 2.4) - 0.055)).round() as u8;
    for y in 0..oh as usize {
        let inside = (4..12).contains(&y);
        for x in 0..ow as usize {
            let want = if inside { grey } else { 16 };
            // The picture's edge rows mix with black through the filter.
            if y == 4 || y == 11 {
                continue;
            }
            assert!(
                luma[y * ls + x].abs_diff(want) <= 1,
                "luma at {x},{y}: {}",
                luma[y * ls + x]
            );
        }
    }
    for y in 0..oh as usize / 2 {
        for x in 0..ow as usize {
            assert!(chroma[y * cs + x].abs_diff(128) <= 1, "chroma at {x},{y}");
        }
    }
}

#[test]
fn the_same_size_through_scaled_is_the_one_to_one_path() {
    let Some(ctx) = common::gpu() else { return };
    let mut pool = TexturePool::new();
    let canvas = solid(ctx, &mut pool, W, H, [0.2, 0.4, 0.6, 1.0]);
    let read = |down: &mut YuvDownload| {
        assert!(
            down.submit(ctx, &pool, &canvas_frame(&pool, canvas, 1))
                .unwrap()
        );
        ctx.wait_idle().unwrap();
        ctx.poll();
        let f = down.take_ready(ctx).unwrap().unwrap();
        let FramePayload::System(sys) = f.payload() else {
            panic!()
        };
        sys.data().to_vec()
    };
    let mut a = YuvDownload::new(ctx, YuvFormat::Nv12, W, H).unwrap();
    let mut b = YuvDownload::scaled(ctx, YuvFormat::Nv12, W, H, W, H, 3).unwrap();
    assert_eq!(read(&mut a), read(&mut b));
    assert!(YuvDownload::scaled(ctx, YuvFormat::Nv12, W, H, W, H, 1).is_err());
}
