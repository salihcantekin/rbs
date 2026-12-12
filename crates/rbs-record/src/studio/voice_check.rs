//! A voice check on a running studio (ADR-0236 decisions 1 to 4).
//!
//! [`Studio::start_voice_check`] adds the source to the binder's listened set (apart
//! from the automation's, so it gets no level tap) and waits for the source node. The
//! next [`Studio::update`] links a [`VoiceCheckProbeNode`] from the source node's audio
//! pin, before its filters. [`Studio::voice_check`], called from the host's service
//! loop, reports progress and, once the recording is full, removes the probe and hands
//! the samples over. While no check runs nothing of it exists (ADR-0013).

use rbs_audio::{VoiceCheckProbeNode, VoiceCheckRecording};

use super::*;

/// How long a check may record nothing before it fails with
/// [`VoiceCheckFailure::NoSound`] (ADR-0236 decision 1).
pub const VOICE_CHECK_SILENCE_LIMIT: Duration = Duration::from_secs(3);

/// Why a check could not start.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VoiceCheckRefused {
    /// A check runs already.
    Busy,
    /// The studio has no audio graph.
    NoAudio,
    /// Nothing to record (zero frames).
    Empty,
}

impl fmt::Display for VoiceCheckRefused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Busy => "a voice check runs already",
            Self::NoAudio => "the studio has no audio",
            Self::Empty => "a voice check needs a length",
        })
    }
}

/// Why a check ended without a recording.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VoiceCheckFailure {
    /// Nothing was recorded for [`VOICE_CHECK_SILENCE_LIMIT`].
    NoSound,
    /// The source node was replaced or removed, or the source has no raw sound pin.
    SourceChanged,
    /// [`Studio::cancel_voice_check`].
    Cancelled,
}

/// Where a check is.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub enum VoiceCheckState {
    /// The source is not producing sound yet: the probe is not linked, or nothing
    /// arrived.
    Waiting,
    /// Recording: frames recorded of the total.
    Recording {
        /// Frames recorded.
        frames: usize,
        /// Frames the check records.
        total: usize,
    },
    /// Done: the samples, planar, one or two channels, at `rate` Hz. The probe is gone.
    Recorded {
        /// The graph's sample rate, Hz.
        rate: u32,
        /// The samples.
        channels: Vec<Vec<f32>>,
    },
    /// Ended without a recording. The probe is gone.
    Failed(VoiceCheckFailure),
}

/// One check's status.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct VoiceCheckStatus {
    /// The id [`Studio::start_voice_check`] returned.
    pub id: u64,
    /// The checked source.
    pub source: SourceId,
    /// Where it is.
    pub state: VoiceCheckState,
}

/// The probe of a running check.
pub(super) struct VoiceProbe {
    added: Added,
    producer: NodeId,
    recording: Arc<VoiceCheckRecording>,
}

/// A running check.
pub(super) struct VoiceCheckRun {
    id: u64,
    source: SourceId,
    total: usize,
    probe: Option<VoiceProbe>,
    /// Frames seen at the last read, and when they last grew (or the check started).
    seen: usize,
    since: Timestamp,
    /// Set by an update that found the source node replaced.
    failed: Option<VoiceCheckFailure>,
}

impl Studio {
    /// Starts a voice check of `source` that records `frames` frames of its raw sound
    /// (ADR-0236). Returns the check's id. The source is kept running from the next
    /// [`Studio::update`], which the caller runs at once; the probe is linked there.
    /// Whether `source` is an audio source that may run is the caller's to check.
    pub fn start_voice_check(
        &mut self,
        source: SourceId,
        frames: usize,
    ) -> Result<u64, VoiceCheckRefused> {
        if self.voice_check.is_some() {
            return Err(VoiceCheckRefused::Busy);
        }
        if self.bound_mixer.is_none() && self.mixer.is_none() {
            return Err(VoiceCheckRefused::NoAudio);
        }
        if frames == 0 {
            return Err(VoiceCheckRefused::Empty);
        }
        self.voice_check_next_id += 1;
        let id = self.voice_check_next_id;
        self.voice_check = Some(VoiceCheckRun {
            id,
            source,
            total: frames,
            probe: None,
            seen: 0,
            since: self.engine.clock().now(),
            failed: None,
        });
        self.binder.set_listened(self.binder_listened());
        Ok(id)
    }

    /// Cancels the running check and removes its probe. Returns its final status
    /// (`Failed(Cancelled)`), or `None` when none runs. The source leaves the listened
    /// set at the next update.
    pub fn cancel_voice_check(&mut self) -> Option<VoiceCheckStatus> {
        let (id, source) = self.voice_check.as_ref().map(|r| (r.id, r.source))?;
        self.end_voice_check();
        Some(VoiceCheckStatus {
            id,
            source,
            state: VoiceCheckState::Failed(VoiceCheckFailure::Cancelled),
        })
    }

    /// The running check's status, read from its probe now; call it from the service
    /// loop. When the check ends (recorded, failed) its probe is removed and the final
    /// status is returned once; after that `None` until the next start.
    pub fn voice_check(&mut self) -> Option<VoiceCheckStatus> {
        let now = self.engine.clock().now();
        let rate = self.settings.audio_graph.format.sample_rate.hz();
        let run = self.voice_check.as_mut()?;
        let frames = run.probe.as_ref().map_or(0, |p| p.recording.frames());
        if frames > run.seen {
            run.seen = frames;
            run.since = now;
        }
        let silent = now.as_nanos().saturating_sub(run.since.as_nanos())
            >= VOICE_CHECK_SILENCE_LIMIT.as_nanos() as u64;
        let state = if let Some(f) = run.failed {
            VoiceCheckState::Failed(f)
        } else if frames >= run.total {
            let channels = run
                .probe
                .as_ref()
                .map(|p| p.recording.read(run.total))
                .unwrap_or_default();
            VoiceCheckState::Recorded { rate, channels }
        } else if silent {
            VoiceCheckState::Failed(VoiceCheckFailure::NoSound)
        } else if frames == 0 {
            VoiceCheckState::Waiting
        } else {
            VoiceCheckState::Recording {
                frames,
                total: run.total,
            }
        };
        let status = VoiceCheckStatus {
            id: run.id,
            source: run.source,
            state,
        };
        if matches!(
            status.state,
            VoiceCheckState::Recorded { .. } | VoiceCheckState::Failed(_)
        ) {
            self.end_voice_check();
        }
        Some(status)
    }

    /// The listened set the binder gets: the automation's and the checked source.
    pub(super) fn binder_listened(&self) -> BTreeSet<SourceId> {
        let mut set = self.listened.clone();
        if let Some(run) = &self.voice_check {
            set.insert(run.source);
        }
        set
    }

    /// Links the probe once the source node exists, and fails the check when the node
    /// it reads was replaced (ADR-0236 decision 2). Runs in the update before the
    /// plan; true when the graph changed.
    pub(super) fn sync_voice_check(&mut self) -> Result<bool, RecordError> {
        let Some(run) = self.voice_check.as_ref() else {
            return Ok(false);
        };
        if run.failed.is_some() {
            return Ok(false);
        }
        let pin = self.binder.raw_sound_pin(run.source);
        let partition = self.settings.partitions.audio;
        match (&run.probe, pin) {
            (Some(p), Some((node, _))) if p.producer == node => Ok(false),
            (Some(_), _) => {
                // The node it read is gone: the recording no longer continues.
                self.drop_voice_probe(false);
                if let Some(run) = self.voice_check.as_mut() {
                    run.failed = Some(VoiceCheckFailure::SourceChanged);
                }
                Ok(true)
            }
            (None, None) => Ok(false),
            (None, Some((producer, pin))) => {
                let total = run.total;
                let (node, recording) = VoiceCheckProbeNode::new(self.settings.audio_graph, total);
                let id = add_active(&mut self.graph, Node::<()>::descriptor(&node), partition)?;
                self.graph.connect(producer, &pin, id, "in")?;
                self.engine.adopt::<()>(partition, id, Box::new(node))?;
                if let Some(run) = self.voice_check.as_mut() {
                    run.probe = Some(VoiceProbe {
                        added: Added {
                            node: id,
                            partition,
                            gpu: false,
                        },
                        producer,
                        recording,
                    });
                }
                Ok(true)
            }
        }
    }

    /// Removes the probe and the check, if one runs; the source leaves the binder's
    /// listened set at the next update.
    pub(super) fn end_voice_check(&mut self) {
        if self.voice_check.is_none() {
            return;
        }
        self.drop_voice_probe(true);
        self.voice_check = None;
        self.binder.set_listened(self.binder_listened());
    }

    /// Removes the probe from the graph; `send` applies the graph at once (outside an
    /// update).
    fn drop_voice_probe(&mut self, send: bool) {
        let Some(probe) = self.voice_check.as_mut().and_then(|r| r.probe.take()) else {
            return;
        };
        let added = probe.added;
        let _ = self.graph.set_state(added.node, Lifecycle::Standby);
        let _ = self.graph.remove_node(added.node);
        if send {
            let _ = self.send_graph(None, false);
            if !take(&mut self.engine, added) {
                self.pending_takes.push((added, None));
            }
        } else {
            self.pending_takes.push((added, None));
        }
    }
}
