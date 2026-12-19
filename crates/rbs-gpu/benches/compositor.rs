#![allow(missing_docs)] // criterion_group! generates undocumented items.
#![allow(clippy::expect_used)] // A benchmark that cannot set up should stop loudly.

//! Compositor, NV12 and P010 benchmarks (spec docs/specs/gpu-compositor.md).
//!
//! Each iteration renders one 1080p frame, converts it to NV12 and waits for the GPU,
//! so the numbers are frame time on the adapter in use. On software adapters (CI)
//! this is CPU-bound and only useful for relative comparisons against `main`.
//! Prints a skip message and measures nothing when no adapter exists. Set
//! `RBS_BENCH_POWER=low` to prefer the integrated adapter.

use criterion::{BenchmarkId, Criterion, criterion_group, criterion_main};
use rbs_gpu::{
    CanvasDesc, Compositor, GpuContext, GpuRequest, Layer, LayerMotion, LayerShape, LayerStyle,
    ScaleKernel, TextureDesc, TextureId, TexturePool, Transfer, YuvConverter, YuvFormat, readback,
    yuv,
};

const W: u32 = 1920;
const H: u32 = 1080;

fn bench(c: &mut Criterion) {
    // `RBS_BENCH_POWER=low` measures on the integrated GPU of a hybrid machine.
    let power = match std::env::var("RBS_BENCH_POWER").as_deref() {
        Ok("low") => rbs_gpu::context::PowerPreference::LowPower,
        _ => rbs_gpu::context::PowerPreference::HighPerformance,
    };
    let ctx = match GpuContext::new(&GpuRequest {
        allow_software: true,
        power,
    }) {
        Ok(ctx) => ctx,
        Err(e) => {
            eprintln!("SKIPPED compositor benchmarks: {e}");
            return;
        }
    };
    eprintln!("adapter: {}", ctx.adapter_name());
    let mut pool = TexturePool::new();
    let canvas = pool
        .acquire(&ctx, &TextureDesc::canvas(W, H))
        .expect("canvas");
    let luma = pool
        .acquire(&ctx, &yuv::luma_desc(YuvFormat::Nv12, W, H))
        .expect("luma");
    let chroma = pool
        .acquire(&ctx, &yuv::chroma_desc(YuvFormat::Nv12, W, H))
        .expect("chroma");
    let src = pool
        .acquire(
            &ctx,
            &TextureDesc::source(1920, 1080, wgpu::TextureFormat::Rgba8UnormSrgb),
        )
        .expect("source");
    let pixels: Vec<u8> = (0..W * H)
        .flat_map(|i| [(i % 251) as u8, 90, 200, 255])
        .collect();
    readback::upload(&ctx, &pool, src, &pixels).expect("upload");
    let mut comp = Compositor::new(
        &ctx,
        CanvasDesc {
            width: W,
            height: H,
        },
        32,
    )
    .expect("compositor");
    let mut conv = YuvConverter::new(&ctx, YuvFormat::Nv12, W, H).expect("nv12");
    assert_eq!(
        conv.kernel(),
        ScaleKernel::OneToOne,
        "1:1 converter must stay on textureLoad"
    );

    let mut group = c.benchmark_group("frame_1080p");
    group.sample_size(20);
    for count in [1usize, 8, 32] {
        // First layer fills the canvas; the rest are 480x270 tiles.
        let layers: Vec<Layer> = (0..count)
            .map(|i| match i {
                0 => Layer::new(src, 0.0, 0.0, W as f32, H as f32),
                _ => Layer::new(
                    src,
                    (i % 4) as f32 * 480.0,
                    (i / 4 % 4) as f32 * 270.0,
                    480.0,
                    270.0,
                ),
            })
            .collect();
        group.bench_with_input(
            BenchmarkId::new("composite", count),
            &layers,
            |b, layers| {
                b.iter(|| {
                    comp.render(&ctx, &pool, layers, canvas).expect("render");
                    ctx.wait_idle().expect("wait");
                });
            },
        );
        group.bench_with_input(
            BenchmarkId::new("composite_nv12", count),
            &layers,
            |b, layers| {
                b.iter(|| {
                    comp.render(&ctx, &pool, layers, canvas).expect("render");
                    conv.convert(&ctx, &pool, canvas, luma, chroma)
                        .expect("convert");
                    ctx.wait_idle().expect("wait");
                });
            },
        );
        // The same scene with every tile styled (ADR-0053): rounded corners and a border
        // on even tiles, a circle with a border on odd ones; the first layer stays plain.
        let styled: Vec<Layer> = layers
            .iter()
            .enumerate()
            .map(|(i, l)| {
                let mut l = *l;
                if i > 0 {
                    let shape = if i % 2 == 0 {
                        LayerShape::Rounded { radius: 24.0 }
                    } else {
                        LayerShape::Circle
                    };
                    l.style = LayerStyle::new(shape, 6.0, [255, 255, 255, 255], [480.0, 270.0]);
                }
                l
            })
            .collect();
        group.bench_with_input(
            BenchmarkId::new("composite_styled", count),
            &styled,
            |b, layers| {
                b.iter(|| {
                    comp.render(&ctx, &pool, layers, canvas).expect("render");
                    ctx.wait_idle().expect("wait");
                });
            },
        );
        gradient_cases(&mut group, &ctx, &pool, &mut comp, canvas, &styled, count);
    }
    single_cases(&mut group, &ctx, &mut pool, &mut comp, [canvas, src]);
    // NV12 conversion alone: two planes vs one NV12 texture (software: staged copy path).
    group.bench_function("nv12_planes", |b| {
        b.iter(|| {
            conv.convert(&ctx, &pool, canvas, luma, chroma)
                .expect("convert");
            ctx.wait_idle().expect("wait");
        });
    });
    // Scaled conversion (ADR-0066): the 1080p canvas to 720p NV12. Not an integer ratio,
    // so it is the area entry (`fs_luma_area` / `fs_chroma_area`, ADR-0257).
    let mut scaled =
        YuvConverter::scaled(&ctx, YuvFormat::Nv12, W, H, 1280, 720).expect("scaled nv12");
    assert_eq!(scaled.kernel(), ScaleKernel::Area);
    let luma720 = pool
        .acquire(&ctx, &yuv::luma_desc(YuvFormat::Nv12, 1280, 720))
        .expect("luma 720");
    let chroma720 = pool
        .acquire(&ctx, &yuv::chroma_desc(YuvFormat::Nv12, 1280, 720))
        .expect("chroma 720");
    group.bench_function("nv12_planes_scaled_to_720p", |b| {
        b.iter(|| {
            scaled
                .convert(&ctx, &pool, canvas, luma720, chroma720)
                .expect("convert");
            ctx.wait_idle().expect("wait");
        });
    });
    area_large_cases(&mut group, &ctx, &mut pool);
    // Integer 2× box downscale (ADR-0102): the same 1080p canvas to 960×540 NV12.
    // `YuvConverter::scaled` selects `fs_luma_box` / `fs_chroma_box` for this ratio.
    let mut box2 = YuvConverter::scaled(&ctx, YuvFormat::Nv12, W, H, 960, 540).expect("box 2x");
    assert_eq!(box2.kernel(), ScaleKernel::Box(2));
    let luma540 = pool
        .acquire(&ctx, &yuv::luma_desc(YuvFormat::Nv12, 960, 540))
        .expect("luma 540");
    let chroma540 = pool
        .acquire(&ctx, &yuv::chroma_desc(YuvFormat::Nv12, 960, 540))
        .expect("chroma 540");
    group.bench_function("nv12_planes_box_2x", |b| {
        b.iter(|| {
            box2.convert(&ctx, &pool, canvas, luma540, chroma540)
                .expect("convert");
            ctx.wait_idle().expect("wait");
        });
    });
    // Source decode (camera / native NV12 import): planes back to a canvas-format texture.
    let mut decoder = rbs_gpu::YuvDecoder::new(&ctx);
    let decoded = pool
        .acquire(
            &ctx,
            &rbs_gpu::yuv_decode::decoded_desc(W, H, rbs_core::media::PixelFormat::Nv12),
        )
        .expect("decoded");
    group.bench_function("nv12_decode", |b| {
        b.iter(|| {
            decoder
                .decode(
                    &ctx,
                    &pool,
                    rbs_gpu::YuvSource::Planes { luma, chroma },
                    rbs_core::media::ColorSpace::BT709_LIMITED,
                    decoded,
                )
                .expect("decode");
            ctx.wait_idle().expect("wait");
        });
    });
    // Four 1080p NV12 cameras decoded and drawn as 2x2 tiles, then converted for the
    // encoder: what a camera scene costs per frame. The decoded textures are what the
    // compositor reads (perf audit R-11).
    let cams: Vec<_> = (0..4)
        .map(|_| {
            pool.acquire(
                &ctx,
                &rbs_gpu::yuv_decode::decoded_desc(W, H, rbs_core::media::PixelFormat::Nv12),
            )
            .expect("decoded camera")
        })
        .collect();
    let tiles: Vec<Layer> = cams
        .iter()
        .enumerate()
        .map(|(i, &id)| {
            let (x, y) = ((i % 2) as f32 * 960.0, (i / 2) as f32 * 540.0);
            Layer::new(id, x, y, 960.0, 540.0)
        })
        .collect();
    group.bench_function("nv12_cameras_4", |b| {
        b.iter(|| {
            for &id in &cams {
                decoder
                    .decode(
                        &ctx,
                        &pool,
                        rbs_gpu::YuvSource::Planes { luma, chroma },
                        rbs_core::media::ColorSpace::BT709_LIMITED,
                        id,
                    )
                    .expect("decode");
            }
            comp.render(&ctx, &pool, &tiles, canvas).expect("render");
            conv.convert(&ctx, &pool, canvas, luma, chroma)
                .expect("convert");
            ctx.wait_idle().expect("wait");
        });
    });
    // The same four cameras sampled directly by the compositor (perf audit R-11 step b):
    // each camera is a 4:2:0 plane pair, no decode pass, no decoded texture.
    let direct: Vec<_> = (0..4)
        .map(|_| {
            let desc = TextureDesc::planar(W, H, wgpu::TextureFormat::NV12);
            let slot = pool.acquire(&ctx, &desc).expect("camera planes");
            let mut encoder = ctx
                .device()
                .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
            for (plane, from) in [(0, luma), (1, chroma)] {
                let from = pool.get(from).expect("plane").texture();
                let to = pool
                    .get(slot)
                    .and_then(|t| t.plane_texture(plane))
                    .expect("camera plane");
                encoder.copy_texture_to_texture(
                    from.as_image_copy(),
                    to.as_image_copy(),
                    from.size(),
                );
            }
            ctx.queue().submit(Some(encoder.finish()));
            slot
        })
        .collect();
    let direct_tiles: Vec<Layer> = direct
        .iter()
        .zip(&tiles)
        .map(|(&id, tile)| Layer {
            texture: id,
            ..*tile
        })
        .collect();
    group.bench_function("nv12_cameras_4_direct", |b| {
        b.iter(|| {
            comp.render(&ctx, &pool, &direct_tiles, canvas)
                .expect("render");
            conv.convert(&ctx, &pool, canvas, luma, chroma)
                .expect("convert");
            ctx.wait_idle().expect("wait");
        });
    });
    let has = |key: &rbs_core::capability::CapabilityKey| {
        ctx.capabilities().get(key) == Some(&rbs_core::capability::CapabilityValue::Flag(true))
    };
    // The one-texture NV12 surface, where the device has it (Metal does not).
    if has(&rbs_gpu::context::CAP_NV12_SURFACE) {
        let surface = pool
            .acquire(&ctx, &yuv::surface_desc(YuvFormat::Nv12, W, H))
            .expect("nv12 surface");
        group.bench_function("nv12_surface", |b| {
            b.iter(|| {
                conv.convert_to_surface(&ctx, &pool, canvas, surface)
                    .expect("convert");
                ctx.wait_idle().expect("wait");
            });
        });
    }
    // P010 conversion alone, where the device has 16-bit normalized targets.
    if has(&rbs_gpu::context::CAP_P010) {
        let mut p010 = YuvConverter::new(&ctx, YuvFormat::P010, W, H).expect("p010");
        let luma = pool
            .acquire(&ctx, &yuv::luma_desc(YuvFormat::P010, W, H))
            .expect("p010 luma");
        let chroma = pool
            .acquire(&ctx, &yuv::chroma_desc(YuvFormat::P010, W, H))
            .expect("p010 chroma");
        group.bench_function("p010_planes", |b| {
            b.iter(|| {
                p010.convert(&ctx, &pool, canvas, luma, chroma)
                    .expect("convert");
                ctx.wait_idle().expect("wait");
            });
        });
        if has(&rbs_gpu::context::CAP_P010_SURFACE) {
            let surface = pool
                .acquire(&ctx, &yuv::surface_desc(YuvFormat::P010, W, H))
                .expect("p010 surface");
            group.bench_function("p010_surface", |b| {
                b.iter(|| {
                    p010.convert_to_surface(&ctx, &pool, canvas, surface)
                        .expect("convert");
                    ctx.wait_idle().expect("wait");
                });
            });
        }
    }
    group.finish();

    // CPU cost of recording and submitting only (no wait): what the render thread pays.
    let layers: Vec<Layer> = (0..32)
        .map(|_| Layer::new(src, 0.0, 0.0, 64.0, 64.0))
        .collect();
    let small = pool
        .acquire(&ctx, &TextureDesc::canvas(64, 64))
        .expect("small canvas");
    let mut tiny = Compositor::new(
        &ctx,
        CanvasDesc {
            width: 64,
            height: 64,
        },
        32,
    )
    .expect("tiny");
    c.bench_function("record_submit_32_layers_64px", |b| {
        b.iter(|| {
            tiny.render(&ctx, &pool, &layers, small).expect("render");
            ctx.poll();
        });
    });
    // The same with every other layer styled: the CPU cost of the style records and
    // pipeline switches (ADR-0053).
    let styled: Vec<Layer> = layers
        .iter()
        .enumerate()
        .map(|(i, l)| {
            let mut l = *l;
            if i % 2 == 1 {
                l.style = LayerStyle::new(LayerShape::Circle, 2.0, [255; 4], [64.0, 64.0]);
            }
            l
        })
        .collect();
    c.bench_function("record_submit_32_layers_64px_half_styled", |b| {
        b.iter(|| {
            tiny.render(&ctx, &pool, &styled, small).expect("render");
            ctx.poll();
        });
    });
    ctx.wait_idle().expect("wait");

    // Pool hot path: reuse a free texture, and share a frame's lease.
    let desc = TextureDesc::canvas(64, 64);
    let warm = pool.acquire(&ctx, &desc).expect("warm");
    pool.release(warm).expect("release");
    c.bench_function("pool_acquire_release_reuse", |b| {
        b.iter(|| {
            let id = pool.acquire(&ctx, &desc).expect("acquire");
            pool.release(id).expect("release");
        });
    });
    // `trim_idle` at the end of a steady tick: eight descriptions in use every tick
    // (ADR-0062 decision 5; nothing turns idle, so nothing is dropped).
    let descs: Vec<TextureDesc> = (1..=8).map(|i| TextureDesc::canvas(32 * i, 32)).collect();
    c.bench_function("pool_steady_tick_8_descriptions_trim_idle", |b| {
        b.iter(|| {
            for d in &descs {
                let id = pool.acquire(&ctx, d).expect("acquire");
                pool.release(id).expect("release");
            }
            pool.trim_idle(120);
        });
    });
    // A tick that creates the textures of a new 1080p size, and one that drops them
    // (a filter's input changed size, ADR-0062 decision 5).
    let big = TextureDesc::canvas(W, H);
    c.bench_function("pool_create_1080p_texture", |b| {
        b.iter_custom(|iters| {
            let mut spent = std::time::Duration::ZERO;
            for _ in 0..iters {
                let t = std::time::Instant::now();
                let id = pool.acquire(&ctx, &big).expect("acquire");
                spent += t.elapsed();
                pool.release(id).expect("release");
                pool.forget(&big, 1);
            }
            spent
        });
    });
    c.bench_function("pool_drop_1080p_texture", |b| {
        b.iter_custom(|iters| {
            let mut spent = std::time::Duration::ZERO;
            for _ in 0..iters {
                let id = pool.acquire(&ctx, &big).expect("acquire");
                pool.release(id).expect("release");
                let t = std::time::Instant::now();
                pool.forget(&big, 1);
                spent += t.elapsed();
            }
            spent
        });
    });
    ctx.wait_idle().expect("wait");
    let lease = pool.lease(canvas).expect("lease");
    c.bench_function("lease_clone_drop", |b| {
        b.iter(|| drop(std::hint::black_box(lease.clone())));
    });
}

criterion_group!(benches, bench, spans);
criterion_main!(benches);

/// The cases measured once, not per layer count: source alpha handling and an occluded
/// background.
/// The area kernel on larger canvases (ADR-0257).
fn area_large_cases(
    group: &mut criterion::BenchmarkGroup<'_, criterion::measurement::WallTime>,
    ctx: &GpuContext,
    pool: &mut TexturePool,
) {
    // The area kernel on larger canvases (ADR-0257): 1440p to 1080p (4/3), 4K to 1440p
    // (3/2, the most loads per frame) and 4K to 480p (4.5).
    for (sw, sh, dw, dh) in [
        (2560u32, 1440u32, 1920u32, 1080u32),
        (3840, 2160, 2560, 1440),
        (3840, 2160, 854, 480),
    ] {
        let big = pool
            .acquire(ctx, &TextureDesc::canvas(sw, sh))
            .expect("big canvas");
        let mut conv =
            YuvConverter::scaled(ctx, YuvFormat::Nv12, sw, sh, dw, dh).expect("scaled big");
        assert_eq!(conv.kernel(), ScaleKernel::Area);
        let y = pool
            .acquire(ctx, &yuv::luma_desc(YuvFormat::Nv12, dw, dh))
            .expect("luma big");
        let uv = pool
            .acquire(ctx, &yuv::chroma_desc(YuvFormat::Nv12, dw, dh))
            .expect("chroma big");
        group.bench_function(format!("nv12_planes_scaled_{sh}p_to_{dh}p"), |b| {
            b.iter(|| {
                conv.convert(ctx, pool, big, y, uv).expect("convert");
                ctx.wait_idle().expect("wait");
            });
        });
        for id in [big, y, uv] {
            pool.release(id).expect("release");
        }
    }
}

fn single_cases(
    group: &mut criterion::BenchmarkGroup<'_, criterion::measurement::WallTime>,
    ctx: &GpuContext,
    pool: &mut TexturePool,
    comp: &mut Compositor,
    [canvas, src]: [TextureId; 2],
) {
    srgb_alpha(group, ctx, pool, comp, canvas);
    occluded(group, ctx, pool, comp, canvas, src);
}

/// Perf audit R-06: a background picture under a full-screen opaque capture, with a
/// camera and an overlay on top. The background is culled; the capture and camera draw
/// without blending.
fn occluded(
    group: &mut criterion::BenchmarkGroup<'_, criterion::measurement::WallTime>,
    ctx: &GpuContext,
    pool: &TexturePool,
    comp: &mut Compositor,
    canvas: TextureId,
    src: TextureId,
) {
    let mut capture = Layer::new(src, 0.0, 0.0, W as f32, H as f32);
    capture.opaque = true;
    let mut camera = Layer::new(src, 1400.0, 700.0, 480.0, 270.0);
    camera.opaque = true;
    let occluded = [
        Layer::new(src, 0.0, 0.0, W as f32, H as f32),
        capture,
        camera,
        Layer::new(src, 40.0, 900.0, 960.0, 120.0),
    ];
    group.bench_function("composite_occluded_background", |b| {
        b.iter(|| {
            comp.render(ctx, pool, &occluded, canvas).expect("render");
            ctx.wait_idle().expect("wait");
        });
    });
}

/// sRGB `Rgba8` uploads (stills, text, browser pages) decoded in the shader: the
/// premultiplied branch against the straight-alpha branch, eight full-canvas layers.
fn srgb_alpha(
    group: &mut criterion::BenchmarkGroup<'_, criterion::measurement::WallTime>,
    ctx: &GpuContext,
    pool: &mut TexturePool,
    comp: &mut Compositor,
    canvas: rbs_gpu::TextureId,
) {
    let unorm = pool
        .acquire(
            ctx,
            &TextureDesc::source(W, H, wgpu::TextureFormat::Rgba8Unorm),
        )
        .expect("unorm source");
    let soft: Vec<u8> = (0..W * H)
        .flat_map(|i| [255, 200, 40, (i % 256) as u8])
        .collect();
    readback::upload(ctx, pool, unorm, &soft).expect("upload");
    for (name, transfer) in [
        ("rgba8_srgb_8_layers_premultiplied", Transfer::Srgb),
        ("rgba8_srgb_8_layers_straight", Transfer::SrgbStraight),
    ] {
        let layers: Vec<Layer> = (0..8)
            .map(|_| {
                let mut l = Layer::new(unorm, 0.0, 0.0, W as f32, H as f32);
                l.source_transfer = transfer;
                l
            })
            .collect();
        group.bench_function(name, |b| {
            b.iter(|| {
                comp.render(ctx, pool, &layers, canvas).expect("render");
                ctx.wait_idle().expect("wait");
            });
        });
    }
}

/// Group spans (ADR-0193) at 1080p: eight 480x270 tiles over a full-canvas layer drawn
/// straight (`0`), with the top four as one span (`1`), as four spans of two (`4`), and
/// four spans whose intermediates are reused (`4_reused`: the canvas pass only). Each
/// span pass redraws its members, the worst case; every span layer scrolls at zero.
fn spans(c: &mut Criterion) {
    let Ok(ctx) = GpuContext::new(&GpuRequest {
        allow_software: true,
        ..GpuRequest::default()
    }) else {
        eprintln!("SKIPPED span benchmarks: no adapter");
        return;
    };
    let mut pool = TexturePool::new();
    let canvas = pool
        .acquire(&ctx, &TextureDesc::canvas(W, H))
        .expect("canvas");
    let src = pool
        .acquire(
            &ctx,
            &TextureDesc::source(480, 270, wgpu::TextureFormat::Rgba8UnormSrgb),
        )
        .expect("source");
    let pixels: Vec<u8> = (0..480 * 270)
        .flat_map(|i| [(i % 251) as u8, 90, 200, 255])
        .collect();
    readback::upload(&ctx, &pool, src, &pixels).expect("upload");
    let mut comp = Compositor::new(
        &ctx,
        CanvasDesc {
            width: W,
            height: H,
        },
        32,
    )
    .expect("comp");
    let mut binding = rbs_gpu::ScrollBinding::new(&ctx);
    let tile = |i: usize| {
        Layer::new(
            src,
            (i % 4) as f32 * 480.0,
            (i / 4) as f32 * 270.0,
            480.0,
            270.0,
        )
    };
    let back = Layer::new(src, 0.0, 0.0, W as f32, H as f32);
    let held = rbs_gpu::LayerScroll {
        direction: rbs_gpu::ScrollDirection::Left,
        repeat: rbs_gpu::ScrollRepeat::Loop,
        start: rbs_gpu::ScrollStart::Inside,
        gap: 0.0,
        fade: 0.0,
        run: rbs_gpu::ScrollRun::start(rbs_core::time::Timestamp::ZERO, 0.0),
    };
    // A span: its intermediate, its members in window space and its canvas layer.
    let mut span = |members: std::ops::Range<usize>, [x, y, w, h]: [f32; 4]| {
        let id = pool
            .acquire(&ctx, &TextureDesc::canvas(w as u32, h as u32))
            .expect("intermediate");
        let inner: Vec<Layer> = members
            .map(|i| {
                let mut l = tile(i);
                l.transform.tx -= x;
                l.transform.ty -= y;
                l
            })
            .collect();
        let mut layer = Layer::new(id, x, y, w, h);
        let f = held
            .frame(
                &layer.transform,
                &layer.crop,
                w as u32,
                h as u32,
                rbs_core::time::Timestamp::ZERO,
            )
            .expect("frame");
        layer.scroll = Some(f.gpu(held.direction, held.repeat, held.fade));
        (id, inner, layer)
    };
    let one = vec![span(0..4, [0.0, 0.0, W as f32, 270.0])];
    let four: Vec<_> = (0..4)
        .map(|s| {
            span(
                s * 2..s * 2 + 2,
                [(s % 2) as f32 * 960.0, (s / 2) as f32 * 270.0, 960.0, 270.0],
            )
        })
        .collect();
    let canvas_of = |spans: &[(rbs_gpu::TextureId, Vec<Layer>, Layer)],
                     rest: std::ops::Range<usize>| {
        let mut l = vec![back];
        l.extend(spans.iter().map(|s| s.2));
        l.extend(rest.map(tile));
        l
    };
    let cases = [
        ("0", Vec::new(), canvas_of(&[], 0..8), true),
        ("1", one.clone(), canvas_of(&one, 4..8), true),
        ("4", four.clone(), canvas_of(&four, 0..0), true),
        ("4_reused", four.clone(), canvas_of(&four, 0..0), false),
    ];
    let mut group = c.benchmark_group("group_spans_1080p");
    group.sample_size(20);
    for (name, spans, layers, passes) in &cases {
        group.bench_function(BenchmarkId::new("spans", name), |b| {
            b.iter(|| {
                // Members do not scroll: the span passes take no record slot.
                for (id, inner, _) in spans.iter().filter(|_| *passes) {
                    comp.render_intermediate(&ctx, &pool, inner, *id, Some(&mut binding), 0)
                        .expect("span pass");
                }
                comp.render_scrolled(&ctx, &pool, layers, canvas, Some(&mut binding), 0)
                    .expect("canvas pass");
                ctx.wait_idle().expect("wait");
            });
        });
    }
    group.finish();
}

/// The styled tiles with a border gradient (ADR-0214): every styled tile
/// ("composite_gradient") and every other one ("composite_gradient_mixed", which switches
/// between the solid and the gradient pipeline), then [`background_cases`].
fn gradient_cases(
    group: &mut criterion::BenchmarkGroup<'_, criterion::measurement::WallTime>,
    ctx: &GpuContext,
    pool: &TexturePool,
    comp: &mut Compositor,
    canvas: TextureId,
    styled: &[Layer],
    count: usize,
) {
    ctx.prepare_gradients(false);
    for (name, every) in [
        ("composite_gradient", 1usize),
        ("composite_gradient_mixed", 2),
    ] {
        let graded: Vec<Layer> = styled
            .iter()
            .enumerate()
            .map(|(i, l)| {
                let mut l = *l;
                if i > 0 && i % every == 0 {
                    l.style =
                        l.style
                            .with_gradient([255, 122, 26, 255], [180, 60, 255, 255], 135.0);
                }
                l
            })
            .collect();
        group.bench_with_input(BenchmarkId::new(name, count), &graded, |b, layers| {
            b.iter(|| {
                comp.render(ctx, pool, layers, canvas).expect("render");
                ctx.wait_idle().expect("wait");
            });
        });
    }
    background_cases(group, ctx, pool, comp, canvas, styled, count);
}

/// The styled tiles with an item background (ADR-0274): a solid one on every tile
/// ("composite_background"), a moving gradient on every tile
/// ("composite_background_moving") and a solid one on every other tile
/// ("composite_background_mixed", which switches between the pipelines).
/// `composite_styled` against main is the cost when no item has one.
fn background_cases(
    group: &mut criterion::BenchmarkGroup<'_, criterion::measurement::WallTime>,
    ctx: &GpuContext,
    pool: &TexturePool,
    comp: &mut Compositor,
    canvas: TextureId,
    styled: &[Layer],
    count: usize,
) {
    ctx.prepare_backgrounds(false);
    for (name, every, moving) in [
        ("composite_background", 1usize, false),
        ("composite_background_moving", 1, true),
        ("composite_background_mixed", 2, false),
    ] {
        let filled: Vec<Layer> = styled
            .iter()
            .enumerate()
            .map(|(i, l)| {
                let mut l = *l;
                if i > 0 && i % every == 0 {
                    l.style = if moving {
                        l.style
                            .with_background([16, 24, 48, 200], [120, 30, 170, 200], 90.0)
                            .with_background_motion(LayerMotion {
                                rotate: false,
                                speed: 0.5,
                            })
                    } else {
                        l.style
                            .with_background([16, 24, 48, 200], [16, 24, 48, 200], 0.0)
                    };
                }
                l
            })
            .collect();
        group.bench_with_input(BenchmarkId::new(name, count), &filled, |b, layers| {
            b.iter(|| {
                comp.render(ctx, pool, layers, canvas).expect("render");
                ctx.wait_idle().expect("wait");
            });
        });
    }
}
