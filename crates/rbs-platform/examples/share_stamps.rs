//! Checks that each encoded picture of a guest-share-like chain carries its own stamp:
//! a source that writes its tick index into the canvas as black and white bands ->
//! video export (system readback or native) -> the platform's hardware H.264 encoder
//! with the share's settings (low-latency tuning, CBR, no B-frames, a keyframe every
//! 2 s, 30 fps) -> a sink that keeps the packets. Ticked in real time. Afterwards every
//! packet is decoded and the index read from the picture is compared with the index its
//! stamp gives. A constant difference means the chain stamps pictures with another
//! tick's time (guest video from a Mac was about 270 ms, 8 frames, behind its sound on
//! the receiver, whose own stages were measured clean; 2026-11-29).
//!
//! Each mode runs with low-latency tuning (the share) and without it (a recording).
//!
//! A hardware check, not a test. macOS: VideoToolbox encodes and decodes. Windows:
//! NVENC encodes (the render device must be the NVIDIA GPU for native input) and the
//! Media Foundation live decoder decodes.
//!
//! ```text
//! cargo run -p rbs-platform --example share_stamps --release -- [seconds] [width] [height] [fps]
//! ```

#![allow(clippy::unwrap_used, clippy::expect_used)] // A hardware check fails by panicking.

#[cfg(not(any(target_vendor = "apple", windows)))]
fn main() {
    eprintln!("share_stamps: this check uses a hardware encoder; run it on macOS or Windows.");
}

#[cfg(any(target_vendor = "apple", windows))]
fn main() {
    hw::run();
}

#[cfg(any(target_vendor = "apple", windows))]
mod hw {
    use std::collections::BTreeMap;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use rbs_codec::{
        EncoderTuning, KeyframeInterval, RateControl, VideoDecoder, VideoDecoderConfig,
        VideoEncoderConfig,
    };
    use rbs_core::lifecycle::Lifecycle;
    use rbs_core::media::{
        BitstreamFormat, Bytes, CodecId, ColorSpace, EncodedPacket, FramePayload, MemoryKind,
        PixelFormat, Size, VideoFormat, next_generation,
    };
    use rbs_core::time::Timestamp;
    use rbs_core::timing::{Cadence, FrameRate};
    use rbs_gpu::node::{GpuRuntime, RenderLocal};
    use rbs_gpu::{GpuContext, GpuRequest, TextureDesc, YuvFormat};
    use rbs_graph::description::{GraphDescription, NodeId};
    use rbs_graph::node::{LinkKind, NodeDescriptor, NodeKind, NodeTypeId, Pin};
    use rbs_graph::runtime::{Controller, Node, NodeError, PrepareCtx, ProcessCtx, Tick, channel};
    use rbs_nodes::{
        LeaseOwners, NativeExport, VideoEncoderNode, VideoExportNode, export_preference,
    };

    #[cfg(target_vendor = "apple")]
    fn encoders() -> Arc<dyn rbs_codec::VideoEncoderFactory> {
        Arc::new(rbs_codec_videotoolbox::VideoToolboxFactory::new())
    }

    #[cfg(target_vendor = "apple")]
    fn decoder(config: &VideoDecoderConfig) -> Box<dyn VideoDecoder> {
        Box::new(
            rbs_codec_videotoolbox::VideoToolboxDecoderFactory::new()
                .create_session(config)
                .unwrap(),
        )
    }

    #[cfg(windows)]
    fn encoders() -> Arc<dyn rbs_codec::VideoEncoderFactory> {
        Arc::new(rbs_codec_nvenc::NvencFactory::new())
    }

    #[cfg(windows)]
    fn decoder(config: &VideoDecoderConfig) -> Box<dyn VideoDecoder> {
        Box::new(
            rbs_codec_mf::MfH264DecoderFactory::new()
                .create_session(config)
                .unwrap(),
        )
    }

    /// Bits of the tick index drawn as bands, most significant on the left.
    const BITS: u32 = 12;
    /// Half-float 1.0 (white in the linear canvas) and 0.0.
    const ONE: u16 = 0x3c00;

    /// Writes tick index `i` into a canvas texture as `BITS` vertical bands each tick and
    /// publishes it with the tick's time, as the compositor publishes the program.
    struct Bands {
        descriptor: NodeDescriptor,
        width: u32,
        height: u32,
        texels: Vec<u8>,
    }

    impl Bands {
        fn paint(&mut self, index: u64) {
            let w = self.width as usize;
            let row = w * 8;
            for x in 0..w {
                let band = (x * BITS as usize / w) as u32;
                let bit = (index >> (BITS - 1 - band)) & 1 == 1;
                let v = if bit { ONE } else { 0 };
                let px = &mut self.texels[x * 8..x * 8 + 8];
                for (c, value) in [v, v, v, ONE].iter().enumerate() {
                    px[c * 2..c * 2 + 2].copy_from_slice(&value.to_le_bytes());
                }
            }
            for y in 1..self.height as usize {
                self.texels.copy_within(0..row, y * row);
            }
        }
    }

    impl Node<GpuRuntime> for Bands {
        fn descriptor(&self) -> &NodeDescriptor {
            &self.descriptor
        }
        fn prepare(&mut self, _: &mut PrepareCtx<'_, GpuRuntime>) -> Result<(), NodeError> {
            Ok(())
        }
        fn process(&mut self, ctx: &mut ProcessCtx<'_, GpuRuntime>) -> Result<(), NodeError> {
            let tick = ctx.tick();
            self.paint(tick.index);
            let gpu = ctx.shared();
            let (_, outputs, local) = ctx.parts();
            let mut desc = TextureDesc::canvas(self.width, self.height);
            desc.usage |= wgpu::TextureUsages::COPY_DST;
            let id = local
                .pool
                .acquire(gpu, &desc)
                .map_err(|_| NodeError::Permanent("pool"))?;
            rbs_gpu::readback::upload(gpu, &local.pool, id, &self.texels)
                .map_err(|_| NodeError::Permanent("upload"))?;
            let format = VideoFormat::new(
                Size::new(self.width, self.height),
                PixelFormat::Rgba16Float,
                ColorSpace::LINEAR_BT709,
            );
            let frame = local
                .pool
                .frame(id, format, tick.time)
                .map_err(|_| NodeError::Permanent("frame"))?;
            local
                .pool
                .release(id)
                .map_err(|_| NodeError::Permanent("release"))?;
            drop(outputs.set_video(0, Some(frame.with_sequence(next_generation()))));
            Ok(())
        }
        fn release(&mut self, _: &mut PrepareCtx<'_, GpuRuntime>) {}
    }

    /// Keeps every packet with the wall time it reached the sink.
    struct Sink {
        descriptor: NodeDescriptor,
        packets: Arc<Mutex<Vec<(EncodedPacket, Instant)>>>,
    }

    impl Node<GpuRuntime> for Sink {
        fn descriptor(&self) -> &NodeDescriptor {
            &self.descriptor
        }
        fn prepare(&mut self, _: &mut PrepareCtx<'_, GpuRuntime>) -> Result<(), NodeError> {
            Ok(())
        }
        fn process(&mut self, ctx: &mut ProcessCtx<'_, GpuRuntime>) -> Result<(), NodeError> {
            let now = Instant::now();
            let mut kept = self.packets.lock().unwrap();
            for p in ctx.inputs().packets(0) {
                kept.push((p.clone(), now));
            }
            Ok(())
        }
        fn release(&mut self, _: &mut PrepareCtx<'_, GpuRuntime>) {}
    }

    fn add(
        graph: &mut GraphDescription,
        ctl: &mut Controller<GpuRuntime>,
        node: Box<dyn Node<GpuRuntime>>,
    ) -> NodeId {
        let id = graph.add_node(Arc::new(node.descriptor().clone())).unwrap();
        graph.set_state(id, Lifecycle::Standby).unwrap();
        graph.set_state(id, Lifecycle::Active).unwrap();
        ctl.adopt(id, node).unwrap();
        id
    }

    /// Parameter sets of an `avcC` record (or Annex B extradata, as it is) as Annex B.
    fn parameter_sets(avcc: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        if avcc.starts_with(&[0, 0, 1]) || avcc.starts_with(&[0, 0, 0, 1]) {
            return avcc.to_vec();
        }
        if avcc.len() < 7 || avcc[0] != 1 {
            return out;
        }
        let mut at = 5;
        let read = |at: &mut usize, out: &mut Vec<u8>| {
            let len = usize::from(u16::from_be_bytes([avcc[*at], avcc[*at + 1]]));
            out.extend_from_slice(&[0, 0, 0, 1]);
            out.extend_from_slice(&avcc[*at + 2..*at + 2 + len]);
            *at += 2 + len;
        };
        let sps = avcc[at] & 0x1f;
        at += 1;
        for _ in 0..sps {
            read(&mut at, &mut out);
        }
        let pps = avcc[at];
        at += 1;
        for _ in 0..pps {
            read(&mut at, &mut out);
        }
        out
    }

    /// The packet as Annex B, with the parameter sets in front of a keyframe.
    fn annex_b(p: &EncodedPacket, sets: &[u8]) -> EncodedPacket {
        let mut data = Vec::new();
        if p.keyframe() {
            data.extend_from_slice(sets);
        }
        match p.bitstream() {
            BitstreamFormat::LengthPrefixed { length_size } => {
                let n = usize::from(length_size);
                let d = p.data();
                let mut at = 0;
                while at + n <= d.len() {
                    let len = d[at..at + n]
                        .iter()
                        .fold(0usize, |acc, b| (acc << 8) | usize::from(*b));
                    data.extend_from_slice(&[0, 0, 0, 1]);
                    data.extend_from_slice(&d[at + n..at + n + len]);
                    at += n + len;
                }
            }
            _ => data.extend_from_slice(p.data()),
        }
        EncodedPacket::new(
            CodecId::H264,
            BitstreamFormat::AnnexB,
            p.pts(),
            p.dts(),
            p.keyframe(),
            Bytes::from(data),
        )
        .unwrap()
    }

    /// The tick index drawn into a decoded picture.
    fn drawn_index(frame: &rbs_core::media::VideoFrame) -> u64 {
        let FramePayload::System(system) = frame.payload() else {
            panic!("system memory output expected");
        };
        let (luma, stride) = system.plane(0).unwrap();
        let size = frame.format().size;
        let y = size.height as usize / 2;
        (0..BITS).fold(0, |acc, band| {
            let x = (2 * band as usize + 1) * size.width as usize / (2 * BITS as usize);
            (acc << 1) | u64::from(luma[y * stride + x] > 128)
        })
    }

    fn measure(
        ctx: &Arc<GpuContext>,
        native: bool,
        low_latency: bool,
        run: (u64, u32, u32, FrameRate),
    ) {
        let (seconds, w, h, fps) = run;
        let (mut ctl, mut exec) = channel::<GpuRuntime>(Arc::clone(ctx), RenderLocal::default());
        let mut graph = GraphDescription::new();
        let bands = add(
            &mut graph,
            &mut ctl,
            Box::new(Bands {
                descriptor: NodeDescriptor::new(
                    NodeTypeId::new_static("org.rbs.example.bands"),
                    NodeKind::Source,
                    vec![],
                    vec![Pin::one("canvas", LinkKind::Video)],
                ),
                width: w,
                height: h,
                texels: vec![0; (w * h * 8) as usize],
            }),
        );
        let export = VideoExportNode::new(YuvFormat::Nv12, w, h, w, h);
        let format = export.frame_format();
        // The guest share's chain (rbs-studio-host `share_output`, rbs-record `tuned`).
        let mut tuning = EncoderTuning::default();
        tuning.low_latency = low_latency;
        let mut config = VideoEncoderConfig::new(
            CodecId::H264,
            format,
            fps,
            MemoryKind::System,
            RateControl::Cbr {
                bitrate_bps: 6_000_000,
            },
        )
        .with_keyframe_interval(KeyframeInterval::Frames(
            (2.0 * fps.per_second().as_f64()).round() as u32,
        ))
        .with_max_b_frames(0)
        .with_tuning(tuning);
        let owners = Arc::new(LeaseOwners::default());
        if native {
            let (kind, device) = export_preference(ctx).expect("no native export on this GPU");
            config = config.with_device(device);
            config.memory = kind;
        }
        let encoder = VideoEncoderNode::open(encoders(), config).expect("the encoder refused");
        let sets = parameter_sets(encoder.stream().extradata.as_ref());
        let export = if native {
            export.native(NativeExport {
                encoder_frames: encoder.frames_held(),
                owners: Arc::clone(&owners),
            })
        } else {
            export
        };
        let export_stats = export.stats();
        let export = add(&mut graph, &mut ctl, Box::new(export));
        let encoder = add(&mut graph, &mut ctl, Box::new(encoder));
        let packets = Arc::new(Mutex::new(Vec::new()));
        let sink = add(
            &mut graph,
            &mut ctl,
            Box::new(Sink {
                descriptor: NodeDescriptor::new(
                    NodeTypeId::new_static("org.rbs.example.sink"),
                    NodeKind::Output,
                    vec![Pin::one("packets", LinkKind::Packets)],
                    vec![],
                ),
                packets: Arc::clone(&packets),
            }),
        );
        graph.connect(bands, "canvas", export, "canvas").unwrap();
        graph.connect(export, "video", encoder, "video").unwrap();
        graph.connect(encoder, "packets", sink, "packets").unwrap();
        let report = ctl.apply(&graph).unwrap();
        assert!(report.failed.is_empty(), "{report:?}");
        exec.swap_pending();
        let _ = ctl.collect();

        let cadence = Cadence::frames(Timestamp::ZERO, fps);
        let per_s = fps.per_second().as_f64();
        let ticks = (seconds as f64 * per_s) as u64;
        let start = Instant::now();
        let mut tick_at = Vec::with_capacity(ticks as usize);
        for i in 0..ticks {
            let tick = Tick::of(&cadence, i);
            let due = start + Duration::from_nanos(tick.time.as_nanos());
            if let Some(wait) = due.checked_duration_since(Instant::now()) {
                std::thread::sleep(wait);
            }
            tick_at.push(Instant::now());
            exec.run_tick(tick);
            ctx.poll();
            let _ = ctl.collect();
        }
        drop(exec);
        drop(ctl);
        drop(owners.take_all());

        let packets = std::mem::take(&mut *packets.lock().unwrap());
        let mut decoder = decoder(&VideoDecoderConfig::h264_annex_b(Size::new(w, h)));
        let mut out = Vec::new();
        let mut offsets: BTreeMap<i64, u64> = BTreeMap::new();
        let mut first = Vec::new();
        let mut late_ms = Vec::new();
        for (p, at) in &packets {
            let stamped = (p.pts().as_nanos() as f64 * per_s / 1e9).round() as u64;
            if let Some(ticked) = tick_at.get(stamped as usize) {
                late_ms.push(at.duration_since(*ticked).as_secs_f64() * 1e3);
            }
            decoder.submit(&annex_b(p, &sets)).unwrap();
            decoder.drain(&mut out).unwrap();
            for f in out.drain(..) {
                let stamp = (f.timestamp().as_nanos() as f64 * per_s / 1e9).round() as i64;
                let drawn = drawn_index(&f) as i64;
                // Indices wrap at 2^BITS; the difference is small either way.
                let modulo = 1i64 << BITS;
                let diff = (stamp - drawn).rem_euclid(modulo);
                let diff = if diff > modulo / 2 {
                    diff - modulo
                } else {
                    diff
                };
                *offsets.entry(diff).or_default() += 1;
                if first.len() < 12 {
                    first.push((stamp, drawn));
                }
            }
        }
        late_ms.sort_by(f64::total_cmp);
        let median = late_ms.get(late_ms.len() / 2).copied().unwrap_or(f64::NAN);
        println!(
            "{:7} {w}x{h} {}: {} packets, export frames {} busy {} repeated {}",
            if native { "native" } else { "system" },
            if low_latency {
                "low-latency"
            } else {
                "default"
            },
            packets.len(),
            export_stats
                .frames
                .load(std::sync::atomic::Ordering::Relaxed),
            export_stats.busy.load(std::sync::atomic::Ordering::Relaxed),
            export_stats
                .repeated
                .load(std::sync::atomic::Ordering::Relaxed),
        );
        println!("        stamp index - drawn index (frames): count {offsets:?}");
        println!("        first (stamp, drawn): {first:?}");
        println!("        packet reached the sink after its tick: median {median:.1} ms");
    }

    pub fn run() {
        let mut args = std::env::args().skip(1);
        let seconds = args.next().and_then(|s| s.parse().ok()).unwrap_or(10);
        let w = args.next().and_then(|s| s.parse().ok()).unwrap_or(1920);
        let h = args.next().and_then(|s| s.parse().ok()).unwrap_or(1080);
        let fps = match args.next().as_deref() {
            Some("60") => FrameRate::FPS_60,
            _ => FrameRate::FPS_30,
        };
        let ctx = Arc::new(GpuContext::new(&GpuRequest::default()).expect("no GPU"));
        let info = ctx.adapter().get_info();
        println!("render device: {} ({:?})", info.name, info.backend);
        for native in [false, true] {
            for low_latency in [true, false] {
                measure(&ctx, native, low_latency, (seconds, w, h, fps));
            }
        }
    }
}
