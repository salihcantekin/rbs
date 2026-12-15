//! The filter node: runs any [`FilterType`] on the render executor (spec
//! `video-filters.md`, "Filter node"; ADR-0062 decisions 4 and 5).

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use rbs_core::media::{
    ColorSpace, FramePayload, PixelFormat, Size, TextureId, VideoFormat, VideoFrame,
    next_generation,
};
use rbs_core::time::Timestamp;
use rbs_gpu::node::GpuRuntime;
use rbs_gpu::yuv_decode::YuvToRgb;
use rbs_gpu::{GpuContext, GpuError, TextureDesc, TexturePool, Transfer};
use rbs_graph::node::{LinkKind, NodeDescriptor, NodeKind, Pin};
use rbs_graph::runtime::param::{self, ParamReceiver, ParamSender};
use rbs_graph::runtime::{Node, NodeError, PrepareCtx, ProcessCtx, WarmCtx};

use crate::catalogue::{COLOR_CORRECTION, colour_correction_is_identity};
use crate::pointer::{EFFECT_VECS, Needs, POINTER_PRELUDE, PointerFeed, PointerState};
use crate::types::{FilterType, MAX_PASSES, PassSource, UNIFORM_VECS, Uniforms, Values};

/// Index of the "in" pin.
pub const IN_PIN: usize = 0;
/// Index of the "out" pin.
pub const OUT_PIN: usize = 0;
/// Output textures kept on the pool's free list by `warm`.
const OUTPUT_RING: usize = 2;
/// The prelude every pass is compiled with.
pub const PRELUDE: &str = include_str!("shaders/prelude.wgsl");

/// The descriptor of a filter node of `ty`: kind `VideoFilter`, video `in` and `out`.
pub fn descriptor(ty: &dyn FilterType) -> NodeDescriptor {
    NodeDescriptor::new(
        ty.type_id(),
        NodeKind::VideoFilter,
        vec![Pin::one("in", LinkKind::Video)],
        vec![Pin::one("out", LinkKind::Video)],
    )
}

/// What a filter node shares with the control thread. Atomics only.
#[derive(Debug, Default)]
pub struct FilterStats {
    /// `width << 32 | height` of the size its textures are for; 0 when unknown.
    size: AtomicU64,
    resizes: AtomicU64,
    frames: AtomicU64,
    pointer_faults: AtomicU64,
}

fn pack(size: [u32; 2]) -> u64 {
    (u64::from(size[0]) << 32) | u64::from(size[1])
}

impl FilterStats {
    /// The size its textures are for.
    pub fn warm_size(&self) -> Option<[u32; 2]> {
        let v = self.size.load(Ordering::Acquire);
        let size = [(v >> 32) as u32, v as u32];
        (size[0] > 0 && size[1] > 0).then_some(size)
    }

    /// Size changes handled in `process` (each allocated textures of the new size).
    pub fn resizes(&self) -> u64 {
        self.resizes.load(Ordering::Relaxed)
    }

    /// Frames published.
    pub fn frames(&self) -> u64 {
        self.frames.load(Ordering::Relaxed)
    }

    /// Pointer types: subscriptions that failed in `prepare` (the node then shows no
    /// effects; spec "Host service: pointer" rule 1).
    pub fn pointer_faults(&self) -> u64 {
        self.pointer_faults.load(Ordering::Relaxed)
    }
}

/// GPU objects made in `prepare`.
struct Prepared {
    pipelines: Vec<wgpu::RenderPipeline>,
    buffers: Vec<wgpu::Buffer>,
    groups: Vec<wgpu::BindGroup>,
    /// Pointer types: the effect buffer and its bind group (group 2).
    effects: Option<(wgpu::Buffer, wgpu::BindGroup)>,
}

/// Runs one filter type between its "in" and "out" pins.
pub struct FilterNode {
    ty: Arc<dyn FilterType>,
    descriptor: NodeDescriptor,
    values: ParamReceiver<Values>,
    stats: Arc<FilterStats>,
    gpu: Option<Prepared>,
    /// The pass targets `warm` or `process` acquired textures for.
    warmed: Option<Plan>,
    /// What the uniform buffers hold: values, input size, source transfer.
    written: Option<(Values, [u32; 2], Transfer)>,
    /// The input frame (texture, time) behind the frame published last.
    published: Option<(TextureId, Timestamp)>,
    /// The output texture published last (still read by the output slot).
    last_output: Option<TextureId>,
    uniforms: [Uniforms; MAX_PASSES],
    /// Colour correction only: an identity grade publishes the input instead of drawing.
    identity_skip: bool,
    /// Decodes a 4:2:0 input (a camera sampled directly by the compositor, perf audit
    /// R-11) once per picture; holds nothing until the first such frame.
    rgb: YuvToRgb,
    /// Pointer types only (`Needs::POINTER`): the host service's state.
    pointer: Option<Box<PointerState>>,
}

/// Each pass's target for one input size and one set of values; `None` past the last
/// pass. The last is always the input's size.
type Plan = [Option<TextureDesc>; MAX_PASSES];

/// The description of each pass's target for an input of `size` under `values` (a
/// type's working size may depend on its settings, `FilterType::target`).
fn targets_of(ty: &dyn FilterType, values: &Values, size: [u32; 2]) -> Plan {
    let passes = ty.passes().len().min(MAX_PASSES);
    let mut out = [None; MAX_PASSES];
    for (i, slot) in out.iter_mut().enumerate().take(passes) {
        let s = if i + 1 == passes {
            size
        } else {
            ty.target(values, i).of(size)
        };
        *slot = Some(TextureDesc::canvas(s[0], s[1]));
    }
    out
}

/// The size of a planned target (`[0, 0]` past the last pass).
fn size_of_target(desc: Option<TextureDesc>) -> [u32; 2] {
    desc.map_or([0, 0], |d| [d.width, d.height])
}

/// Gives back the intermediates of `old` that `new` does not use (a type's working size
/// changed, the input size did not): one free texture per changed pass. The outputs
/// and unchanged intermediates stay. Does not allocate.
fn give_back_changed(pool: &mut TexturePool, old: &Plan, new: &Plan) {
    let last = old.iter().flatten().count().saturating_sub(1);
    for (was, now) in old.iter().zip(new).take(last) {
        if let Some(desc) = was
            && was != now
        {
            pool.forget(desc, 1);
        }
    }
}

/// Gives back the textures this node kept for `plan`: the output it published last
/// (dropped when its readers let go), its free spare outputs and its intermediates
/// (ADR-0062 decisions 5 and 7). Does not allocate.
fn give_back(pool: &mut TexturePool, plan: &Plan, last_output: Option<TextureId>) {
    let passes = plan.iter().flatten().count();
    let last = passes.saturating_sub(1);
    for (i, desc) in plan.iter().enumerate() {
        let Some(desc) = desc else { continue };
        let mut count = kept(i, passes);
        if i == last {
            if let Some(id) = last_output {
                pool.forget_texture(id);
                count -= 1;
            }
        }
        pool.forget(desc, count);
    }
}

/// How many textures of each target this node keeps: the output ring for the last
/// pass, one for each intermediate.
fn kept(i: usize, passes: usize) -> usize {
    if i + 1 == passes { OUTPUT_RING } else { 1 }
}

impl FilterNode {
    /// A node of `ty` starting with `values`, warmed at `size` when it is known. The
    /// sender replaces the values while the node runs (latest wins).
    pub fn new(
        ty: Arc<dyn FilterType>,
        values: Values,
        size: Option<[u32; 2]>,
    ) -> (Self, ParamSender<Values>, Arc<FilterStats>) {
        let (sender, receiver) = param::channel(values);
        let stats = Arc::new(FilterStats::default());
        if let Some(s) = size.filter(|s| s[0] > 0 && s[1] > 0) {
            stats.size.store(pack(s), Ordering::Release);
        }
        let identity_skip = ty.type_id().as_str() == COLOR_CORRECTION;
        let mut node = Self {
            descriptor: descriptor(ty.as_ref()),
            ty,
            values: receiver,
            stats: Arc::clone(&stats),
            gpu: None,
            warmed: None,
            written: None,
            published: None,
            last_output: None,
            uniforms: [Uniforms::default(); MAX_PASSES],
            identity_skip,
            rgb: YuvToRgb::new(),
            pointer: None,
        };
        // Made once here, so a pointer type never allocates its state per tick.
        if node.ty.needs().contains(Needs::POINTER) {
            node.pointer = Some(Box::default());
        }
        (node, sender, stats)
    }

    /// The filter type.
    pub fn filter_type(&self) -> &Arc<dyn FilterType> {
        &self.ty
    }

    /// Lends a pointer type the input monitor and its source's mapping cell (spec
    /// "Host service: pointer"); ignored for other types. Without a feed a pointer
    /// type shows no effects.
    #[must_use]
    pub fn with_pointer(mut self, feed: PointerFeed) -> Self {
        if self.pointer.is_some() {
            self.pointer = Some(Box::new(PointerState::with_feed(feed)));
        }
        self
    }
}

fn backend(e: GpuError) -> NodeError {
    NodeError::Backend(match e {
        GpuError::PoolFull { .. } => "texture pool full",
        GpuError::StaleTexture(_) | GpuError::UnknownTexture(_) => "stale texture",
        _ => "gpu error",
    })
}

fn pipeline(
    ctx: &GpuContext,
    layout: &wgpu::PipelineLayout,
    source: &str,
    pointer: bool,
) -> Result<wgpu::RenderPipeline, NodeError> {
    let extra = if pointer { POINTER_PRELUDE } else { "" };
    let device = ctx.device();
    // Shader errors are reported through the device's error scope rather than a panic.
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("rbs-filters pass"),
        source: wgpu::ShaderSource::Wgsl(format!("{PRELUDE}\n{extra}\n{source}").into()),
    });
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("rbs-filters pass"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[],
        },
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("fs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: rbs_gpu::CANVAS_FORMAT,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    });
    match pollster::block_on(scope.pop()) {
        None => Ok(pipeline),
        Some(e) => Err(NodeError::Failed(format!("filter shader: {e}"))),
    }
}

impl Node<GpuRuntime> for FilterNode {
    fn descriptor(&self) -> &NodeDescriptor {
        &self.descriptor
    }

    fn prepare(&mut self, ctx: &mut PrepareCtx<'_, GpuRuntime>) -> Result<(), NodeError> {
        let gpu = ctx.shared;
        let device = gpu.device();
        let passes = self.ty.passes();
        if passes.is_empty() || passes.len() > MAX_PASSES {
            return Err(NodeError::Permanent("filter type has no usable passes"));
        }
        let uniform_layout = uniform_layout(device, "rbs-filters uniforms", size_of::<Uniforms>());
        let pointer = self.pointer.is_some();
        let effects = pointer.then(|| effect_buffer(device));
        let layouts = [
            Some(&uniform_layout),
            Some(gpu.sampled_layout()),
            effects.as_ref().map(|(layout, _, _)| layout),
        ];
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("rbs-filters"),
            bind_group_layouts: &layouts[..if pointer { 3 } else { 2 }],
            immediate_size: 0,
        });
        let mut prepared = Prepared {
            pipelines: Vec::with_capacity(passes.len()),
            buffers: Vec::with_capacity(passes.len()),
            groups: Vec::with_capacity(passes.len()),
            effects: effects.map(|(_, buffer, group)| (buffer, group)),
        };
        for pass in passes {
            prepared
                .pipelines
                .push(pipeline(gpu, &layout, &pass.shader, pointer)?);
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("rbs-filters uniforms"),
                size: size_of::<Uniforms>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            prepared
                .groups
                .push(device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("rbs-filters uniforms"),
                    layout: &uniform_layout,
                    entries: &[wgpu::BindGroupEntry {
                        binding: 0,
                        resource: buffer.as_entire_binding(),
                    }],
                }));
            prepared.buffers.push(buffer);
        }
        self.gpu = Some(prepared);
        self.written = None;
        self.published = None;
        if let Some(p) = self.pointer.as_deref_mut() {
            p.reset();
        }
        // Control thread: the subscription may start the monitor's thread (P13).
        if let Some(p) = self.pointer.as_deref_mut()
            && p.open().is_err()
        {
            self.stats.pointer_faults.fetch_add(1, Ordering::Relaxed);
        }
        Ok(())
    }

    fn warm(&mut self, ctx: &mut WarmCtx<'_, GpuRuntime>) -> Result<(), NodeError> {
        self.warmed = None;
        let Some(size) = self.stats.warm_size() else {
            return Ok(());
        };
        let plan = targets_of(&*self.ty, self.values.get(), size);
        let pool = &mut ctx.local.pool;
        let mut held: [Option<TextureId>; OUTPUT_RING + MAX_PASSES] =
            [None; OUTPUT_RING + MAX_PASSES];
        let result = (|| {
            for slot in held.iter_mut().take(OUTPUT_RING) {
                *slot = Some(pool.acquire(ctx.shared, &TextureDesc::canvas(size[0], size[1]))?);
            }
            let last = plan.iter().flatten().count().saturating_sub(1);
            for (i, desc) in plan.iter().take(last).enumerate() {
                if let Some(desc) = desc {
                    held[OUTPUT_RING + i] = Some(pool.acquire(ctx.shared, desc)?);
                }
            }
            Ok::<(), GpuError>(())
        })();
        for id in held.into_iter().flatten() {
            pool.release(id).map_err(backend)?;
        }
        result.map_err(backend)?;
        self.warmed = Some(plan);
        Ok(())
    }

    fn cool(&mut self, ctx: &mut WarmCtx<'_, GpuRuntime>) {
        // Leaving the schedule (disabled, removed, or a failed warm): give back what
        // this node kept, so a size the compositor also uses does not keep it alive.
        if let Some(plan) = self.warmed.take() {
            give_back(&mut ctx.local.pool, &plan, self.last_output.take());
        }
        self.last_output = None;
        self.published = None;
        if let Some(p) = self.pointer.as_deref_mut() {
            p.reset();
        }
        self.rgb.release();
    }

    fn process(&mut self, ctx: &mut ProcessCtx<'_, GpuRuntime>) -> Result<(), NodeError> {
        let gpu = ctx.shared();
        let now = ctx.tick().time;
        let changed = self.values.update();
        let prepared = self.gpu.as_ref().ok_or(NodeError::NotReady)?;
        let (inputs, outputs, local) = ctx.parts();

        // What the input offers; nothing usable publishes nothing. A 4:2:0 input is
        // decoded to RGB first, once per picture.
        let mut decoded = false;
        let mut frame = inputs.video(IN_PIN, 0);
        if let Some(f) = frame
            && YuvToRgb::needs_decode(&local.pool, f)
        {
            frame = self.rgb.rgb(gpu, &mut local.pool, f).ok();
            decoded = frame.is_some();
        }
        let input = frame.and_then(|frame| probe_input(&local.pool, frame));
        let Some((input_id, size, decode, time, linear_canvas)) = input else {
            self.published = None;
            drop(outputs.set_video(OUT_PIN, None)?);
            return Ok(());
        };
        let passes = self.ty.passes();
        let values = *self.values.get();
        // The targets: kept while the size and the values stay, worked out again only
        // when either changed (a type's working size may follow its settings).
        let plan = plan_targets(
            &*self.ty,
            &values,
            size,
            changed,
            &mut self.warmed,
            &mut self.last_output,
            &self.stats,
            &mut local.pool,
        );

        let state = (values, size, decode);
        // The same input frame and settings: the output slot still holds the frame
        // published for them (video slots keep their frame), so skip the passes and
        // keep this size's textures from turning idle.
        // Pointer types (spec "Host service: pointer"): a live effect draws even an
        // unchanged input; none passes the input through once and then idles.
        let drawing = match self.pointer.as_deref_mut() {
            None => false,
            Some(p) => {
                if p.step(&*self.ty, &values, now, time, size) {
                    // Unchanged effects keep the output (ADR-0202 decision 4b): the same
                    // values, the same input frame already published and the same
                    // packed bytes as the frame drawn last need no write and no pass.
                    if !changed
                        && self.written == Some(state)
                        && self.published == Some((input_id, time))
                        && p.last_drawn.as_ref() == Some(p.packed())
                    {
                        touch_all(&mut local.pool, &plan);
                        return Ok(());
                    }
                    if let Some((buffer, _)) = &prepared.effects {
                        let packed = bytemuck::bytes_of(p.packed());
                        gpu.queue().write_buffer(buffer, 0, packed);
                    }
                    true
                } else {
                    // `drew` clears only once the input is out, so a failed share
                    // retries next tick instead of leaving the last effect frame up.
                    p.forget_drawn();
                    let again = p.drew || self.published != Some((input_id, time));
                    let src = inputs.video(IN_PIN, 0);
                    let rgb = &mut self.rgb;
                    let shared =
                        again.then(|| share_input(gpu, &mut local.pool, rgb, src, decoded));
                    touch_all(&mut local.pool, &plan);
                    if let Some(frame) = shared.flatten() {
                        p.drew = false;
                        self.stats.frames.fetch_add(1, Ordering::Relaxed);
                        self.published = Some((input_id, time));
                        drop(outputs.set_video(OUT_PIN, Some(frame))?);
                    }
                    return Ok(());
                }
            }
        };
        if !drawing
            && !changed
            && self.written == Some(state)
            && self.published == Some((input_id, time))
        {
            touch_all(&mut local.pool, &plan);
            return Ok(());
        }
        if changed || self.written != Some(state) {
            let count = passes.len();
            fill_uniforms(
                &*self.ty,
                &mut self.uniforms[..count],
                &values,
                &plan,
                decode,
            );
            // Identity colour correction on linear canvas pixels is a no-op, including
            // the sRGB round trip. Publish the input and skip the draw. Any other grade,
            // or an sRGB-encoded input, still runs the pass below.
            if self.identity_skip
                && linear_canvas
                && decode == Transfer::Linear
                && colour_correction_is_identity(&self.uniforms[0])
            {
                let src = inputs.video(IN_PIN, 0);
                if let Some(frame) = share_input(gpu, &mut local.pool, &mut self.rgb, src, decoded)
                {
                    self.written = Some(state);
                    self.stats.frames.fetch_add(1, Ordering::Relaxed);
                    self.published = Some((input_id, time));
                    touch_all(&mut local.pool, &plan);
                    drop(outputs.set_video(OUT_PIN, Some(frame))?);
                    return Ok(());
                }
            }
            for (i, buffer) in prepared.buffers.iter().enumerate().take(count) {
                gpu.queue()
                    .write_buffer(buffer, 0, bytemuck::bytes_of(&self.uniforms[i]));
            }
            self.written = Some(state);
        }

        // Targets: intermediates for every pass but the last, then the output.
        let mut targets: [Option<TextureId>; MAX_PASSES] = [None; MAX_PASSES];
        let result = render(
            gpu,
            &mut local.pool,
            prepared,
            passes,
            &plan,
            input_id,
            &mut targets,
        );
        let output = targets[passes.len() - 1];
        let frame = match (result, output) {
            (Ok(()), Some(out)) => {
                let format = VideoFormat::new(
                    Size::new(size[0], size[1]),
                    PixelFormat::Rgba16Float,
                    ColorSpace::LINEAR_BT709,
                );
                Some(local.pool.frame(out, format, time))
            }
            (Err(e), _) => Some(Err(e)),
            (Ok(()), None) => None,
        };
        // The frame's lease keeps the output alive; the pool reuses the rest at once.
        for id in targets.into_iter().flatten() {
            local.pool.release(id).map_err(backend)?;
        }
        match frame {
            Some(Ok(frame)) => {
                // A new generation per render: a still input keeps its timestamp, so
                // the sequence tells a reader the picture changed (ADR-0117 decision 4).
                let frame = frame.with_sequence(next_generation());
                self.stats.frames.fetch_add(1, Ordering::Relaxed);
                self.published = Some((input_id, time));
                self.last_output = output;
                if let Some(p) = self.pointer.as_deref_mut() {
                    p.last_drawn = Some(*p.packed());
                }
                drop(outputs.set_video(OUT_PIN, Some(frame))?);
                Ok(())
            }
            Some(Err(e)) => {
                self.published = None;
                if let Some(p) = self.pointer.as_deref_mut() {
                    p.forget_drawn();
                }
                drop(outputs.set_video(OUT_PIN, None)?);
                Err(backend(e))
            }
            None => {
                self.published = None;
                drop(outputs.set_video(OUT_PIN, None)?);
                Ok(())
            }
        }
    }

    fn release(&mut self, _ctx: &mut PrepareCtx<'_, GpuRuntime>) {
        if let Some(p) = self.pointer.as_deref_mut() {
            p.close();
        }
        self.gpu = None;
        self.warmed = None;
        self.written = None;
        self.published = None;
    }
}

/// The pass targets for `size` and `values`: the kept plan while neither changed (no
/// virtual call, no comparison), else worked out again. A new size gives the old size's
/// textures back now (ADR-0062 decision 5), so a window being resized costs one size's
/// worth of memory, not one per size it passed through; `render` acquires the new ones,
/// which the pool creates on this frame only. A new working size alone (the same input
/// size, ADR-0256 decision 4) gives back only the intermediates that changed; the
/// outputs stay.
#[allow(clippy::too_many_arguments)] // The node's fields, borrowed apart from `prepared`.
#[inline(always)]
fn plan_targets(
    ty: &dyn FilterType,
    values: &Values,
    size: [u32; 2],
    changed: bool,
    warmed: &mut Option<Plan>,
    last_output: &mut Option<TextureId>,
    stats: &FilterStats,
    pool: &mut TexturePool,
) -> Plan {
    let last = ty.passes().len().saturating_sub(1);
    let old = *warmed;
    if let Some(p) = old
        && !changed
        && size_of_target(p[last]) == size
    {
        return p;
    }
    let plan = targets_of(ty, values, size);
    if old == Some(plan) {
        return plan;
    }
    let resized = old.map(|p| size_of_target(p[last])) != Some(size);
    match old {
        Some(old) if !resized => give_back_changed(pool, &old, &plan),
        Some(old) => give_back(pool, &old, last_output.take()),
        None => {}
    }
    *warmed = Some(plan);
    if resized {
        stats.size.store(pack(size), Ordering::Release);
        stats.resizes.fetch_add(1, Ordering::Relaxed);
    }
    plan
}

/// Acquires the pass targets into `targets` and records and submits every pass.
fn render(
    gpu: &GpuContext,
    pool: &mut TexturePool,
    prepared: &Prepared,
    passes: &[crate::types::Pass],
    plan: &Plan,
    input: TextureId,
    targets: &mut [Option<TextureId>; MAX_PASSES],
) -> Result<(), GpuError> {
    for (slot, desc) in targets.iter_mut().zip(plan).take(passes.len()) {
        let desc = desc.as_ref().ok_or(GpuError::Unsupported(
            "filter pass without a planned target",
        ))?;
        *slot = Some(pool.acquire(gpu, desc)?);
    }
    let mut encoder = gpu
        .device()
        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("rbs-filters"),
        });
    for (i, pass) in passes.iter().enumerate() {
        let source = match pass.source {
            PassSource::Input => input,
            PassSource::Previous => {
                targets[i.saturating_sub(1)].ok_or(GpuError::StaleTexture(input))?
            }
        };
        let source = pool
            .get(source)
            .and_then(|t| t.sampled_bind_group())
            .ok_or(GpuError::StaleTexture(source))?;
        let target_id = targets[i].ok_or(GpuError::StaleTexture(input))?;
        let target = pool
            .get(target_id)
            .ok_or(GpuError::StaleTexture(target_id))?;
        let mut rp = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("rbs-filters pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target.view(),
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        rp.set_pipeline(&prepared.pipelines[i]);
        rp.set_bind_group(0, &prepared.groups[i], &[]);
        rp.set_bind_group(1, source, &[]);
        if let Some((_, group)) = &prepared.effects {
            rp.set_bind_group(2, group, &[]);
        }
        rp.draw(0..3, 0..1);
    }
    gpu.queue().submit(Some(encoder.finish()));
    Ok(())
}

/// A fragment-stage uniform layout of one buffer of `size` bytes at binding 0.
fn uniform_layout(device: &wgpu::Device, label: &str, size: usize) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some(label),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: wgpu::BufferSize::new(size as u64),
            },
            count: None,
        }],
    })
}

/// The pointer service's effect buffer (group 2), made in `prepare`.
fn effect_buffer(device: &wgpu::Device) -> (wgpu::BindGroupLayout, wgpu::Buffer, wgpu::BindGroup) {
    let size = size_of::<[[f32; 4]; EFFECT_VECS]>();
    let layout = uniform_layout(device, "rbs-filters effects", size);
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("rbs-filters effects"),
        size: size as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("rbs-filters effects"),
        layout: &layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: buffer.as_entire_binding(),
        }],
    });
    (layout, buffer, group)
}

/// What a published input frame offers: its texture, size, transfer, time and whether
/// it is already linear canvas pixels (publishing it leaves the pixels and the tags
/// the pass would claim). `None` when it is not a sampled texture.
#[inline(always)]
fn probe_input(
    pool: &TexturePool,
    frame: &VideoFrame,
) -> Option<(TextureId, [u32; 2], Transfer, Timestamp, bool)> {
    let FramePayload::Texture(id) = *frame.payload() else {
        return None;
    };
    let tex = pool.get(id)?;
    tex.sampled_bind_group()?;
    let d = tex.desc();
    let decode = Transfer::of(frame.format(), d.format);
    let format = frame.format();
    let linear_canvas = d.format == wgpu::TextureFormat::Rgba16Float
        && format.pixel_format == PixelFormat::Rgba16Float
        && format.color == ColorSpace::LINEAR_BT709;
    Some((
        id,
        [d.width, d.height],
        decode,
        frame.timestamp(),
        linear_canvas,
    ))
}

/// Fills each pass's uniforms: the type's own values, then the source size and the
/// decode code of the first pass. Called only when the values or the input changed.
#[inline(always)]
fn fill_uniforms(
    ty: &dyn FilterType,
    out: &mut [Uniforms],
    values: &Values,
    plan: &Plan,
    decode: Transfer,
) {
    let passes = ty.passes();
    for u in out.iter_mut() {
        *u = Uniforms::default();
    }
    let size = size_of_target(plan[passes.len().saturating_sub(1)]);
    ty.uniforms(values, size, out);
    let mut source = size;
    for (i, pass) in passes.iter().enumerate() {
        if pass.source == PassSource::Previous && i > 0 {
            source = size_of_target(plan[i - 1]);
        }
        let first = pass.source == PassSource::Input;
        out[i].0[UNIFORM_VECS - 1] = [
            1.0 / source[0] as f32,
            1.0 / source[1] as f32,
            0.0,
            if first { decode.code() } else { 0.0 },
        ];
    }
}

/// Keeps each pass target's description from turning idle (`TexturePool::trim_idle`).
fn touch_all(pool: &mut TexturePool, plan: &Plan) {
    for desc in plan.iter().flatten() {
        pool.touch(desc);
    }
}

/// The input itself to publish, decoded to RGB first when it is 4:2:0, with a new
/// generation as its sequence (ADR-0117 decision 4); `None` when it cannot be shared.
fn share_input(
    gpu: &GpuContext,
    pool: &mut TexturePool,
    rgb: &mut YuvToRgb,
    src: Option<&VideoFrame>,
    decoded: bool,
) -> Option<VideoFrame> {
    let src = src?;
    let shared = if decoded {
        rgb.rgb(gpu, pool, src).ok().and_then(VideoFrame::share)
    } else {
        src.share()
    };
    shared.map(|f| f.with_sequence(next_generation()))
}
