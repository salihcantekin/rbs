//! The encoder chains a start chooses: a running chain it shares or a new one
//! (ADR-0047, ADR-0102), for an output or the replay buffer (ADR-0088 decision 2).

use super::*;

/// The encoder halves of a start: its video and audio plans, the streams they make,
/// an own chain's encoder feedback and the recording's pause window.
pub(crate) struct ChainPlans {
    pub(super) video: VideoPlan,
    pub(super) audio: AudioPlan,
    pub(super) streams: Vec<StreamDescriptor>,
    pub(super) feedback: Option<rbs_nodes::EncoderFeedback>,
    pub(super) pause: Option<Arc<PauseWindow>>,
    /// What the start planned for following the network (ADR-0090 decision 5).
    pub(super) adaptive: adaptive::Adaptive,
}

/// Running chains a start must not share, by slot (ADR-0088 decision 2): the replay
/// buffer and a stream that can be held never share one, or a hold would put its
/// picture and silence in the buffer.
#[derive(Debug, Clone, Default)]
pub(crate) struct NoShare {
    pub(crate) video: [bool; MAX_CHAINS],
    pub(crate) audio: [bool; MAX_CHAINS],
}

impl ChainPlans {
    /// Chooses the encoders of `out` on `canvas` (of `canvas_size`) at `fps`: each
    /// shares a running chain of `running` its settings match (ADR-0047, ADR-0102),
    /// unless `no_share` names that slot, or opens a new session.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn choose(
        adapters: &RecordAdapters,
        out: &OutputSettings,
        (canvas, canvas_size): (CanvasId, (u32, u32)),
        fps: FrameRate,
        audio_graph: AudioGraphConfig,
        tracks: &[Option<usize>],
        running: &Chains,
        native: Option<(MemoryKind, GpuDeviceId)>,
        camera: Option<&CameraDownload>,
        no_share: &NoShare,
    ) -> Result<Self, RecordError> {
        if out.video.is_none() && out.audio.is_none() {
            return Err(RecordError::EmptyOutput);
        }
        let mut streams = Vec::new();
        let mut feedback = None;
        let mut adaptive = adaptive::Adaptive::Off;
        let pause = out.pausable.then(|| {
            out.shared_pause.as_ref().map_or_else(
                || Arc::new(PauseWindow::default()),
                |p| Arc::clone(p.window()),
            )
        });
        // A stream that can be held, or a recording a stream may share (ADR-0124).
        let holds = out.holdable || out.pausable;
        let video = match &out.video {
            None => VideoPlan::None,
            Some(video) => {
                let (width, height) = resolve_output_size(out.size, canvas_size)?;
                let (canvas_width, canvas_height) = canvas_size;
                // System memory: the export reads the canvas back (the P4 exception of
                // ADR-0038); native export will take the memory kind from the encoder.
                // Equal size prepares the 1:1 download; a different size scales once from
                // this canvas, never from another output.
                let export = VideoExportNode::with_tone(
                    video.format,
                    canvas_width,
                    canvas_height,
                    width,
                    height,
                    video.color,
                    video.open_shadows,
                );
                let (step, encode_fps) = frame_step(out, fps);
                let export = export.every_nth(step);
                let mut video_config =
                    video_encoder_config(video, export.frame_format(), encode_fps);
                if out.own_chain.is_some() {
                    video_config = own_chain::tuned(video_config);
                }
                let shared_video = shared_video(
                    running,
                    adapters,
                    out,
                    (canvas, width, height),
                    &video_config,
                    &no_share.video,
                );
                match shared_video.and_then(|i| Some((i, running.video[i].as_ref()?))) {
                    Some((i, chain)) => {
                        // A delayed stream's safe cut and rebuild start at keyframes made
                        // on request (ADR-0250 decision 8).
                        if out.delay.is_some() && !chain.keyframe_capable {
                            return Err(RecordError::DelayNeedsKeyframes);
                        }
                        streams.push(chain.stream.clone());
                        // A shared encoder never follows one output (ADR-0047 decision 6).
                        if out.adaptive_bitrate {
                            adaptive =
                                adaptive::Adaptive::Refused(adaptive::AdaptUnavailable::Shared);
                        }
                        VideoPlan::Shared(i)
                    }
                    None => {
                        // Limits before an encoder session opens (ADR-0127 decision 2).
                        if running.no_chain_slot(canvas) {
                            return Err(RecordError::NoEncoderSlot);
                        }
                        // Native input first, when the render device has an exporter and
                        // an encoder takes its memory on that device (ADR-0147 decision
                        // 1): chosen by capability, never by vendor. Else the readback.
                        let native_choice = native.and_then(|(kind, device)| {
                            let mut config = video_config.clone().with_device(device);
                            config.memory = kind;
                            select::video_encoder(&adapters.video_encoders, &config).ok()
                        });
                        let (encoder, chosen, owners) = match native_choice {
                            Some((encoder, chosen)) => {
                                (encoder, chosen, Some(Arc::new(LeaseOwners::default())))
                            }
                            None => {
                                let (encoder, chosen) =
                                    select::video_encoder(&adapters.video_encoders, &video_config)?;
                                (encoder, chosen, None)
                            }
                        };
                        let frames_held = encoder.frames_held();
                        streams.push(encoder.stream().clone());
                        // Every output's encoder takes keyframe requests: a recording
                        // sharing it later resumes at one (ADR-0124 decisions 7 and 8).
                        let keyframe_capable =
                            select::declares_keyframe(&adapters.video_encoders, &chosen.adapter);
                        // Refused before Go live, not at the first Cut to safe (ADR-0250
                        // decision 8): nothing has been adopted yet.
                        if out.delay.is_some() && !keyframe_capable {
                            return Err(RecordError::DelayNeedsKeyframes);
                        }
                        let (mut encoder, keyframes) = encoder.with_keyframe_requests();
                        if let Some(own) = &out.own_chain {
                            let (e, f) = own_chain::feedback(
                                own, encoder, &keyframes, video, adapters, &chosen,
                            );
                            (encoder, feedback) = (e, Some(f));
                        }
                        // A stream that follows the network (ADR-0090 decision 5); an own
                        // chain already follows its transport's hints.
                        let mut bitrate = None;
                        if out.adaptive_bitrate && out.own_chain.is_none() {
                            let (e, b, a) =
                                adaptive::plan_new(encoder, video.rate_control, adapters, &chosen);
                            (encoder, bitrate, adaptive) = (e, b, a);
                        }
                        let (export, chain_pause) = match &pause {
                            Some(_) => {
                                let window = Arc::new(PauseWindow::default());
                                (export.with_pause(Arc::clone(&window)), Some(window))
                            }
                            None => (export, None),
                        };
                        let format = export.frame_format();
                        // One conversion and readback per output shape (R-01): the
                        // camera's share when it sends this shape, else a running
                        // chain of the same shape. Each export keeps its own gates.
                        let share = download_share(
                            running,
                            camera,
                            canvas,
                            canvas_size,
                            (width, height),
                            video,
                        );
                        let export = match &owners {
                            // A native export has its own exporter (ADR-0147 decision 11).
                            Some(owners) => export.native(NativeExport {
                                encoder_frames: frames_held,
                                owners: Arc::clone(owners),
                            }),
                            None => export.with_share(Arc::clone(&share)),
                        };
                        let (export, chain_hold) = if holds {
                            let hold = Arc::new(ExportHold::new(Arc::new(HoldSwitch::default())));
                            (export.with_hold(Arc::clone(&hold)), Some((hold, format)))
                        } else {
                            (export, None)
                        };
                        VideoPlan::New {
                            export: Box::new(export),
                            encoder: Box::new(encoder),
                            keyframes,
                            keyframe_capable,
                            chain_pause,
                            chain_hold,
                            chosen,
                            settings: video.clone(),
                            size: (width, height),
                            share,
                            owners,
                            bitrate,
                        }
                    }
                }
            }
        };
        let audio = AudioPlan::choose(
            adapters,
            out,
            audio_graph,
            tracks,
            running,
            pause.is_some(),
            holds,
            &no_share.audio,
            &mut streams,
        )?;
        Ok(Self {
            video,
            audio,
            streams,
            feedback,
            pause,
            adaptive,
        })
    }
}
