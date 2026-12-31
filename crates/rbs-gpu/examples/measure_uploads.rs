//! Throwaway measurement, not for main: what a mapped upload ring, skipped record
//! writes and a smaller D3D12 descriptor heap would gain.
//!
//! `measure_uploads time`          paced at 60 Hz, about 40 s, light GPU load
//! `measure_uploads mem CASE`      sets CASE up, prints its pid, then holds each step 6 s
//!                                 CASE: full | heap64k | lean (heap64k + MemoryUsage hints)
//! `RBS_BENCH_POWER=low` takes the integrated GPU.
#![allow(
    missing_docs,
    clippy::expect_used,
    clippy::print_stdout,
    clippy::unwrap_used
)]

use std::sync::mpsc;
use std::time::{Duration, Instant};

use rbs_core::media::{
    Bytes, ColorSpace, FramePayload, PixelFormat, PlaneLayout, Size, SystemFrame, VideoFormat,
    VideoFrame,
};
use rbs_core::time::Timestamp;
use rbs_gpu::context::PowerPreference;
use rbs_gpu::{
    CanvasDesc, Compositor, GpuContext, GpuRequest, Layer, SourceUpload, TextureDesc, TexturePool,
    YuvDownload, YuvFormat,
};

fn power() -> PowerPreference {
    match std::env::var("RBS_BENCH_POWER").as_deref() {
        Ok("low") => PowerPreference::LowPower,
        _ => PowerPreference::HighPerformance,
    }
}

fn frame(w: u32, h: u32, pf: PixelFormat, seed: u8) -> SystemFrame {
    let (wu, hu) = (w as usize, h as usize);
    let (len, planes, cs) = if pf == PixelFormat::Nv12 {
        let p = vec![
            PlaneLayout {
                offset: 0,
                stride: wu,
            },
            PlaneLayout {
                offset: wu * hu,
                stride: wu,
            },
        ];
        (wu * hu * 3 / 2, p, ColorSpace::BT709_LIMITED)
    } else {
        let p = vec![PlaneLayout {
            offset: 0,
            stride: wu * 4,
        }];
        (wu * hu * 4, p, ColorSpace::SRGB)
    };
    SystemFrame::new(
        VideoFormat::new(Size::new(w, h), pf, cs),
        Bytes::from(vec![seed; len]),
        &planes,
    )
    .expect("frame")
}

/// Median and 95th percentile in microseconds.
fn stats(mut v: Vec<Duration>) -> (f64, f64) {
    v.sort_unstable();
    let at = |q: usize| v[v.len() * q / 100].as_secs_f64() * 1e6;
    (at(50), at(95))
}

const FRAMES: usize = 180;
const WARM: usize = 30;

/// Calls `f` once per 60 Hz frame; the time `f` reports.
fn paced(mut f: impl FnMut(usize) -> Duration) -> (f64, f64) {
    let start = Instant::now();
    let mut out = Vec::with_capacity(FRAMES);
    for i in 0..FRAMES + WARM {
        let due = start + Duration::from_micros(16_667 * i as u64);
        std::thread::sleep(due.saturating_duration_since(Instant::now()));
        let t = f(i);
        if i >= WARM {
            out.push(t);
        }
    }
    stats(out)
}

/// Three mapped buffers written in turn and copied into the textures.
struct Ring {
    bufs: Vec<(wgpu::Buffer, mpsc::Receiver<()>, mpsc::Sender<()>)>,
    textures: Vec<Vec<(wgpu::Texture, u64, u32, u32)>>,
}

impl Ring {
    fn new(d: &wgpu::Device, w: u32, h: u32, pf: PixelFormat) -> Self {
        // (format, width, height, bytes per texel)
        let planes = if pf == PixelFormat::Nv12 {
            vec![
                (wgpu::TextureFormat::R8Unorm, w, h, 1),
                (wgpu::TextureFormat::Rg8Unorm, w / 2, h / 2, 2),
            ]
        } else {
            vec![(wgpu::TextureFormat::Bgra8UnormSrgb, w, h, 4)]
        };
        let mut size = 0u64;
        let mut textures = Vec::new();
        for slot in 0..3 {
            let mut at = 0u64;
            let mut set = Vec::new();
            for &(format, pw, ph, bpt) in &planes {
                let t = d.create_texture(&wgpu::TextureDescriptor {
                    label: None,
                    size: wgpu::Extent3d {
                        width: pw,
                        height: ph,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                });
                let pitch = (pw * bpt).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
                set.push((t, at, pitch, ph));
                at = (at + u64::from(pitch) * u64::from(ph)).next_multiple_of(512);
            }
            textures.push(set);
            if slot == 0 {
                size = at;
            }
        }
        let bufs = (0..3)
            .map(|_| {
                let b = d.create_buffer(&wgpu::BufferDescriptor {
                    label: None,
                    size,
                    usage: wgpu::BufferUsages::MAP_WRITE | wgpu::BufferUsages::COPY_SRC,
                    mapped_at_creation: true,
                });
                let (tx, rx) = mpsc::channel();
                tx.send(()).unwrap();
                (b, rx, tx)
            })
            .collect();
        Self { bufs, textures }
    }

    fn upload(&self, ctx: &GpuContext, f: &SystemFrame, i: usize) {
        let (buf, ready, tx) = &self.bufs[i % 3];
        while ready.try_recv().is_err() {
            ctx.poll();
        }
        let set = &self.textures[i % 3];
        {
            let mut map = buf.slice(..).get_mapped_range_mut().expect("mapped");
            for (p, (_, at, pitch, rows)) in set.iter().enumerate() {
                let (data, stride) = f.plane(p).expect("plane");
                let row = stride.min(*pitch as usize);
                for y in 0..*rows as usize {
                    let to = *at as usize + y * *pitch as usize;
                    map.slice(to..to + row)
                        .copy_from_slice(&data[y * stride..y * stride + row]);
                }
            }
        }
        buf.unmap();
        let mut enc = ctx.device().create_command_encoder(&Default::default());
        for (t, at, pitch, rows) in set {
            enc.copy_buffer_to_texture(
                wgpu::TexelCopyBufferInfo {
                    buffer: buf,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: *at,
                        bytes_per_row: Some(*pitch),
                        rows_per_image: Some(*rows),
                    },
                },
                t.as_image_copy(),
                t.size(),
            );
        }
        ctx.queue().submit([enc.finish()]);
        let tx = tx.clone();
        buf.slice(..).map_async(wgpu::MapMode::Write, move |_| {
            let _ = tx.send(());
        });
    }
}

fn time() {
    let ctx = GpuContext::new(&GpuRequest {
        allow_software: true,
        power: power(),
    })
    .expect("gpu");
    println!("adapter: {:?}", ctx.adapter());
    println!("CPU time on the render thread, 60 Hz, median / p95 in us");
    for (name, w, h) in [("1080p", 1920, 1080), ("2160p", 3840, 2160)] {
        for (fmt, pf) in [("nv12", PixelFormat::Nv12), ("bgra", PixelFormat::Bgra8)] {
            let frames: Vec<_> = (0..4).map(|s| frame(w, h, pf, s * 40)).collect();
            let mut pool = TexturePool::new();
            let mut up = SourceUpload::new();
            up.prepare_for(&ctx, &mut pool, &frames[0].format())
                .expect("prepare");
            let mut lease = None;
            let now = paced(|i| {
                let f = VideoFrame::system(Timestamp::ZERO, frames[i % 4].clone(), None);
                let t = Instant::now();
                lease = Some(up.upload(&ctx, &mut pool, f).expect("upload"));
                ctx.queue().submit([]);
                ctx.poll();
                t.elapsed()
            });
            drop(lease);
            let ring = Ring::new(ctx.device(), w, h, pf);
            let ringed = paced(|i| {
                let t = Instant::now();
                ring.upload(&ctx, &frames[i % 4], i);
                ctx.poll();
                t.elapsed()
            });
            println!(
                "upload {name} {fmt}: now {:.0} / {:.0}   ring {:.0} / {:.0}",
                now.0, now.1, ringed.0, ringed.1
            );
        }
    }
    // Compositor records: three queue writes of 1, 8 and 32 layers against none.
    let buf = ctx.device().create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: 32 * 256,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let data = vec![1u8; 32 * 256];
    for n in [0usize, 1, 8, 32] {
        let r = paced(|_| {
            let t = Instant::now();
            if n > 0 {
                for _ in 0..3 {
                    ctx.queue().write_buffer(&buf, 0, &data[..n * 256]);
                }
            }
            ctx.queue().submit([]);
            ctx.poll();
            t.elapsed()
        });
        println!(
            "records, 3 writes of {n} layers + submit: {:.1} / {:.1}",
            r.0, r.1
        );
    }
}

/// A scene like a recording's: two 1080p NV12 cameras and a 4K still composed at 1080p,
/// converted to NV12 and read back, 60 Hz for 12 s. `RBS_MEASURE_BLOCK=72` for a 72 MiB first block.
fn scene() {
    let ctx = GpuContext::new(&GpuRequest {
        allow_software: true,
        power: power(),
    })
    .expect("gpu");
    println!(
        "PID {} block {:?}",
        std::process::id(),
        std::env::var("RBS_MEASURE_BLOCK")
    );
    let mut pool = TexturePool::new();
    let cams: Vec<_> = (0..4)
        .map(|s| frame(1920, 1080, PixelFormat::Nv12, s * 40))
        .collect();
    let mut ups = [
        SourceUpload::new(),
        SourceUpload::new(),
        SourceUpload::new(),
    ];
    for u in &mut ups[..2] {
        u.prepare_for(&ctx, &mut pool, &cams[0].format())
            .expect("prepare");
    }
    let still = VideoFrame::system(
        Timestamp::ZERO,
        frame(3840, 2160, PixelFormat::Bgra8, 90),
        None,
    );
    let still = ups[2].upload(&ctx, &mut pool, still).expect("still");
    let mut comp = Compositor::new(
        &ctx,
        CanvasDesc {
            width: 1920,
            height: 1080,
        },
        32,
    )
    .expect("comp");
    let canvases = [0, 1].map(|_| {
        pool.acquire(&ctx, &TextureDesc::canvas(1920, 1080))
            .expect("canvas")
    });
    let mut down = YuvDownload::new(&ctx, YuvFormat::Nv12, 1920, 1080).expect("download");
    let id = |f: &VideoFrame| match f.payload() {
        FramePayload::Texture(t) => *t,
        _ => unreachable!(),
    };
    let start = Instant::now();
    let (mut cpu, mut taken) = (Vec::new(), 0u32);
    let mut last: Vec<VideoFrame> = Vec::new();
    println!("STEP scene");
    for i in 0..720usize {
        let due = start + Duration::from_micros(16_667 * i as u64);
        std::thread::sleep(due.saturating_duration_since(Instant::now()));
        let t = Instant::now();
        let mut now = Vec::with_capacity(2);
        for (k, u) in ups[..2].iter_mut().enumerate() {
            let f = VideoFrame::system(Timestamp::ZERO, cams[(i + k) % 4].clone(), None);
            now.push(u.upload(&ctx, &mut pool, f).expect("upload"));
        }
        let layers = [
            Layer::new(id(&still), 0.0, 0.0, 1920.0, 1080.0),
            Layer::new(id(&now[0]), 0.0, 0.0, 960.0, 540.0),
            Layer::new(id(&now[1]), 960.0, 540.0, 960.0, 540.0),
        ];
        let canvas = canvases[i % 2];
        comp.render(&ctx, &pool, &layers, canvas).expect("render");
        let format = VideoFormat::new(
            Size::new(1920, 1080),
            PixelFormat::Rgba16Float,
            ColorSpace::LINEAR_BT709,
        );
        let f = pool
            .frame(canvas, format, Timestamp::from_nanos(i as u64))
            .expect("frame")
            .with_sequence(i as u64);
        down.submit(&ctx, &pool, &f).expect("submit");
        ctx.poll();
        if down.take_ready(&ctx).expect("take").is_some() {
            taken += 1;
        }
        last = now;
        if i >= 60 {
            cpu.push(t.elapsed());
        }
    }
    drop(last);
    let s = stats(cpu);
    println!(
        "scene CPU per frame median {:.0} p95 {:.0} us, {taken} read back of 720",
        s.0, s.1
    );
}

/// Only today's upload path, for comparing device settings.
fn uploads() {
    let ctx = GpuContext::new(&GpuRequest {
        allow_software: true,
        power: power(),
    })
    .expect("gpu");
    for (name, w, h) in [("1080p", 1920, 1080), ("2160p", 3840, 2160)] {
        for (fmt, pf) in [("nv12", PixelFormat::Nv12), ("bgra", PixelFormat::Bgra8)] {
            let frames: Vec<_> = (0..4).map(|s| frame(w, h, pf, s * 40)).collect();
            let mut pool = TexturePool::new();
            let mut up = SourceUpload::new();
            up.prepare_for(&ctx, &mut pool, &frames[0].format())
                .expect("prepare");
            let mut lease = None;
            let r = paced(|i| {
                let f = VideoFrame::system(Timestamp::ZERO, frames[i % 4].clone(), None);
                let t = Instant::now();
                lease = Some(up.upload(&ctx, &mut pool, f).expect("upload"));
                ctx.queue().submit([]);
                ctx.poll();
                t.elapsed()
            });
            println!("upload {name} {fmt}: {:.0} / {:.0}", r.0, r.1);
        }
    }
}

/// Reserved and used GPU memory of several kinds of scene, each on a fresh device.
fn layouts() {
    // (name, canvas, NV12 sources: count and size, BGRA stills at 4K)
    let cases = [
        ("1080p canvas only", (1920, 1080), 0, (1920, 1080), 0),
        ("1080p, 1 camera", (1920, 1080), 1, (1920, 1080), 0),
        (
            "1080p, 2 cameras, 1 still",
            (1920, 1080),
            2,
            (1920, 1080),
            1,
        ),
        (
            "1080p, 6 cameras, 3 stills",
            (1920, 1080),
            6,
            (1920, 1080),
            3,
        ),
        (
            "1440p, 1 camera, 2 stills",
            (2560, 1440),
            1,
            (1920, 1080),
            2,
        ),
        (
            "2160p, 2 cameras 4K, 1 still",
            (3840, 2160),
            2,
            (3840, 2160),
            1,
        ),
    ];
    for (name, (cw, ch), cams, (w, h), stills) in cases {
        let ctx = GpuContext::new(&GpuRequest {
            allow_software: true,
            power: power(),
        })
        .expect("gpu");
        let mut pool = TexturePool::new();
        let cam = frame(w, h, PixelFormat::Nv12, 60);
        let mut ups: Vec<_> = (0..cams).map(|_| SourceUpload::new()).collect();
        for u in &mut ups {
            u.prepare_for(&ctx, &mut pool, &cam.format())
                .expect("prepare");
        }
        let still = frame(3840, 2160, PixelFormat::Bgra8, 90);
        let still_frames: Vec<_> = (0..stills)
            .map(|_| {
                let f = VideoFrame::system(Timestamp::ZERO, still.clone(), None);
                SourceUpload::new()
                    .upload(&ctx, &mut pool, f)
                    .expect("still")
            })
            .collect();
        let canvases = [0, 1].map(|_| {
            pool.acquire(&ctx, &TextureDesc::canvas(cw, ch))
                .expect("canvas")
        });
        let mut comp = Compositor::new(
            &ctx,
            CanvasDesc {
                width: cw,
                height: ch,
            },
            32,
        )
        .expect("comp");
        let mut down = YuvDownload::new(&ctx, YuvFormat::Nv12, cw, ch).expect("download");
        let id = |f: &VideoFrame| match f.payload() {
            FramePayload::Texture(t) => *t,
            _ => unreachable!(),
        };
        let start = Instant::now();
        let mut peak = 0;
        for i in 0..60usize {
            let due = start + Duration::from_micros(16_667 * i as u64);
            std::thread::sleep(due.saturating_duration_since(Instant::now()));
            let now: Vec<_> = ups
                .iter_mut()
                .map(|u| {
                    let f = VideoFrame::system(Timestamp::ZERO, cam.clone(), None);
                    u.upload(&ctx, &mut pool, f).expect("upload")
                })
                .collect();
            let layers: Vec<_> = still_frames
                .iter()
                .chain(&now)
                .map(|f| Layer::new(id(f), 0.0, 0.0, cw as f32, ch as f32))
                .collect();
            let canvas = canvases[i % 2];
            comp.render(&ctx, &pool, &layers, canvas).expect("render");
            let format = VideoFormat::new(
                Size::new(cw, ch),
                PixelFormat::Rgba16Float,
                ColorSpace::LINEAR_BT709,
            );
            let f = pool
                .frame(canvas, format, Timestamp::from_nanos(i as u64))
                .expect("frame")
                .with_sequence(i as u64);
            down.submit(&ctx, &pool, &f).expect("submit");
            ctx.poll();
            let _ = down.take_ready(&ctx).expect("take");
            if let Some(r) = ctx.device().generate_allocator_report() {
                peak = peak.max(r.total_reserved_bytes);
            }
        }
        if let Some(r) = ctx.device().generate_allocator_report() {
            println!(
                "layout {name}: used {} reserved {} peak {} MiB in {} blocks",
                r.total_allocated_bytes >> 20,
                r.total_reserved_bytes >> 20,
                peak >> 20,
                r.blocks.len()
            );
        }
    }
}

/// Several sources uploaded in each tick, all on one device: CPU time of all of them.
fn many() {
    let cases = [
        ("6x 1080p nv12", 6, 1920, 1080, PixelFormat::Nv12),
        ("3x 1080p bgra", 3, 1920, 1080, PixelFormat::Bgra8),
        ("2x 1440p bgra", 2, 2560, 1440, PixelFormat::Bgra8),
        ("2x 2160p nv12", 2, 3840, 2160, PixelFormat::Nv12),
    ];
    for (name, n, w, h, pf) in cases {
        let ctx = GpuContext::new(&GpuRequest {
            allow_software: true,
            power: power(),
        })
        .expect("gpu");
        let frames: Vec<_> = (0..4).map(|s| frame(w, h, pf, s * 40)).collect();
        let mut pool = TexturePool::new();
        let mut ups: Vec<_> = (0..n).map(|_| SourceUpload::new()).collect();
        for u in &mut ups {
            u.prepare_for(&ctx, &mut pool, &frames[0].format())
                .expect("prepare");
        }
        let mut leases = Vec::new();
        let r = paced(|i| {
            let t = Instant::now();
            let now: Vec<_> = ups
                .iter_mut()
                .map(|u| {
                    let f = VideoFrame::system(Timestamp::ZERO, frames[i % 4].clone(), None);
                    u.upload(&ctx, &mut pool, f).expect("upload")
                })
                .collect();
            ctx.queue().submit([]);
            ctx.poll();
            let t = t.elapsed();
            leases = now;
            t
        });
        drop(leases);
        let reserved = ctx
            .device()
            .generate_allocator_report()
            .map_or(0, |r| r.total_reserved_bytes >> 20);
        println!(
            "many {name}: {:.0} / {:.0}, reserved {reserved} MiB",
            r.0, r.1
        );
    }
}

/// A BGRA source at 30 fps under a 60 Hz tick, each size on a fresh device: the staging
/// memory of one picture is back before the next one comes.
fn half() {
    for (name, w, h) in [("1080p", 1920, 1080), ("2160p", 3840, 2160)] {
        let ctx = GpuContext::new(&GpuRequest {
            allow_software: true,
            power: power(),
        })
        .expect("gpu");
        let frames: Vec<_> = (0..4)
            .map(|s| frame(w, h, PixelFormat::Bgra8, s * 40))
            .collect();
        let mut pool = TexturePool::new();
        let mut up = SourceUpload::new();
        up.prepare_for(&ctx, &mut pool, &frames[0].format())
            .expect("prepare");
        let mut lease = None;
        let mut cost = Vec::new();
        let _ = paced(|i| {
            if i % 2 == 1 {
                ctx.poll();
                return Duration::ZERO;
            }
            let f = VideoFrame::system(Timestamp::ZERO, frames[i / 2 % 4].clone(), None);
            let t = Instant::now();
            lease = Some(up.upload(&ctx, &mut pool, f).expect("upload"));
            ctx.queue().submit([]);
            ctx.poll();
            if i > WARM {
                cost.push(t.elapsed());
            }
            Duration::ZERO
        });
        let r = stats(cost);
        println!("half rate {name} bgra: {:.0} / {:.0}", r.0, r.1);
    }
}

fn hold(step: &str, d: &wgpu::Device) {
    println!("STEP {step}");
    let until = Instant::now() + Duration::from_secs(6);
    while Instant::now() < until {
        let _ = d.poll(wgpu::PollType::Poll);
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn mem(case: &str) {
    let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
    desc.backends = if cfg!(windows) {
        wgpu::Backends::DX12
    } else {
        wgpu::Backends::all()
    };
    let instance = wgpu::Instance::new(desc);
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: match power() {
            PowerPreference::LowPower => wgpu::PowerPreference::LowPower,
            _ => wgpu::PowerPreference::HighPerformance,
        },
        ..Default::default()
    }))
    .expect("adapter");
    let mut limits = adapter.limits();
    println!("PID {} {:?}", std::process::id(), adapter.get_info().name);
    println!(
        "max_non_sampler_bindings {}",
        limits.max_non_sampler_bindings
    );
    if case != "full" {
        limits.max_non_sampler_bindings = 65_536;
    }
    println!("STEP before-device");
    std::thread::sleep(Duration::from_secs(6));
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        required_limits: limits,
        memory_hints: if case == "lean" {
            wgpu::MemoryHints::MemoryUsage
        } else {
            wgpu::MemoryHints::Performance
        },
        ..Default::default()
    }))
    .expect("device");
    hold("device", &device);
    // Five 4K stills, each uploaded once: does the transfer memory go back?
    let pixels = vec![90u8; 3840 * 2160 * 4];
    let stills: Vec<_> = (0..5)
        .map(|_| {
            let t = device.create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d {
                    width: 3840,
                    height: 2160,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8UnormSrgb,
                usage: wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            queue.write_texture(
                t.as_image_copy(),
                &pixels,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(3840 * 4),
                    rows_per_image: Some(2160),
                },
                t.size(),
            );
            t
        })
        .collect();
    queue.submit([]);
    hold(
        "after-5-stills (159 MB textures, 33 MB test pixels)",
        &device,
    );
    drop(stills);
    drop(pixels);
    hold("stills-dropped", &device);
    // Intel QSV today: four zeroed bitstreams of twice a raw 4K NV12 frame.
    let qsv: Vec<_> = (0..4).map(|_| vec![0u8; 3840 * 2160 * 3]).collect();
    hold("qsv-like 4 x 24.9 MB zeroed, untouched", &device);
    println!("END {}", qsv.len());
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    match a.first().map(String::as_str) {
        Some("mem") => mem(a.get(1).map_or("full", String::as_str)),
        Some("scene") => scene(),
        Some("uploads") => uploads(),
        Some("layouts") => layouts(),
        Some("half") => half(),
        Some("many") => many(),
        _ => time(),
    }
}
