//! Shared internal helper types and functions for `Studio` submodules.

use super::*;

/// Shown browser sources, program before preview. Hidden pages are omitted, so they
/// take no helper slot (ADR-0109, ADR-0107).
pub(super) fn browser_claims(
    collection: &SceneCollection,
    shown_by: &BTreeSet<SourceId>,
    background: &BTreeSet<SourceId>,
) -> Vec<BrowserClaim> {
    let mut claims = Vec::new();
    for source in collection.sources() {
        if source.type_id.as_str() != rbs_sources::types::BROWSER_SOURCE {
            continue;
        }
        // A page without an address starts nothing, so it takes no slot.
        if !source.settings.contains_key(rbs_sources::types::keys::URL) {
            continue;
        }
        let mut class = None;
        for canvas in collection.canvases() {
            for (scene, show) in [
                (canvas.program, ShowClass::Program),
                (canvas.preview, ShowClass::Preview),
            ] {
                let Some(scene) = scene else {
                    continue;
                };
                let Ok(visible) = collection.visible_sources(canvas.id, scene) else {
                    continue;
                };
                if !visible.contains(&source.id) {
                    continue;
                }
                class = Some(match class {
                    Some(ShowClass::Program) => ShowClass::Program,
                    _ => show,
                });
            }
        }
        // An open Interact window counts as the preview (ADR-0132 decision 6).
        if class.is_none() && shown_by.contains(&source.id) {
            class = Some(ShowClass::Preview);
        }
        // A background page claims a slot after every shown page (ADR-0149 decision 5).
        if class.is_none() && background.contains(&source.id) {
            class = Some(ShowClass::Background);
        }
        if let Some(class) = class {
            claims.push(BrowserClaim {
                source: source.id,
                class,
            });
        }
    }
    claims
}

/// The browser sources that are background pages (ADR-0149 decision 5, ADR-0152
/// decision 4): Active at level `Placed` because their effective `run` is `placed`.
/// A page without an address is not one.
pub(super) fn browser_background(
    collection: &SceneCollection,
    binder: &SceneBinder,
) -> BTreeSet<SourceId> {
    pictures::pages(collection)
        .filter(|s| {
            binder.level_of(s.id).0 == Level::Placed
                && rbs_sources::activity_traits(&s.type_id)
                    .effective(Some(&s.activity))
                    .run
                    == rbs_scene::activity::Run::Placed
        })
        .map(|s| s.id)
        .collect()
}

/// Plain text for a source capture or media node failure (not `Debug` dumps).
/// The words for a browser source's engine or runner reason.
pub(super) fn browser_engine_message(reason: &str) -> &'static str {
    match reason {
        rbs_sources::BROWSER_RUNTIME_MISMATCH => {
            "The browser engine does not match this version of RBS. Install it again in Settings › Add-ons."
        }
        rbs_sources::BROWSER_RUNTIME_MISSING => {
            "The browser engine is not installed. Download it in Settings › Add-ons."
        }
        rbs_sources::HELPER_MISSING => "The browser runner was not found next to the app.",
        _ => "The browser page stopped. Press Reload to try again.",
    }
}

pub(crate) fn source_fault_message(cause: &FaultCause) -> String {
    match cause {
        FaultCause::Bypassed(health) => bypassed_source_message(health),
        FaultCause::Join(JoinError::Prepare(e)) => format!("Could not start: {e}"),
        FaultCause::Join(JoinError::BackingOff { retry_at: Some(_) }) => {
            "Waiting to restart…".to_owned()
        }
        FaultCause::Join(JoinError::BackingOff { retry_at: None }) => {
            "Press Reload to try again.".to_owned()
        }
        FaultCause::Join(other) => other.to_string(),
        _ => "Source failed.".to_owned(),
    }
}

fn bypassed_source_message(health: &NodeHealth) -> String {
    if health.panicked {
        return "Capture stopped after a crash. Press Reload.".to_owned();
    }
    match health.last_error {
        Some("capture target lost") => "Camera or display lost. Retrying…".to_owned(),
        Some("capture device busy") => "Camera in use by another app. Retrying…".to_owned(),
        Some("capture failed") => "Capture interrupted. Press Reload to try again.".to_owned(),
        Some("panicked") => "Capture stopped after a crash. Press Reload.".to_owned(),
        Some(msg) => msg.to_owned(),
        None => "Stopped. Press Reload.".to_owned(),
    }
}

/// The input parameters for a sync offset in ns (positive delays).
pub(super) fn input_params(offset_ns: i64) -> InputParams {
    let d = Duration::from_nanos(offset_ns.unsigned_abs());
    if offset_ns < 0 {
        InputParams::advanced(d)
    } else {
        InputParams::delayed(d)
    }
}

pub(super) fn engine_failures(applied: &Applied) -> Vec<StartFailure> {
    let mut out = Vec::new();
    for error in &applied.errors {
        out.push(StartFailure {
            node: "engine".to_owned(),
            reason: error.to_string(),
        });
    }
    for (link, problem) in &applied.problems {
        out.push(StartFailure {
            node: format!("link {link:?}"),
            reason: format!("{problem:?}"),
        });
    }
    out
}

/// The built-in type and the settings a filter runs on (stored settings with its live
/// values over them) of a filter of the collection; `None` when the
/// filter is gone or its type is not built in.
pub(super) fn filter_of(
    collection: &SceneCollection,
    filter: FilterId,
) -> Option<(FilterKind, std::borrow::Cow<'_, rbs_scene::model::Settings>)> {
    // Source filters and bus filters (recording spec, "Bus filter chains").
    let f = collection.any_filter(filter)?;
    let kind = match rbs_filters::registry().find(f.type_id.as_str()) {
        Some(ty) => FilterKind::Video(ty),
        None => FilterKind::Audio(rbs_audio_filters::registry().find(f.type_id.as_str())?),
    };
    // The stored settings with the live toggles over them (ADR-0202 decision 5).
    Some((kind, f.effective_settings()))
}

/// True when the plan schedules the source's node, or, for a picture-and-sound
/// source, either of its nodes: a source that is heard but not seen still plays.
pub(super) fn in_plan(binder: &SceneBinder, entry: &Entry, scheduled: &BTreeSet<NodeId>) -> bool {
    scheduled.contains(&entry.state.node)
        || binder
            .sound_node(entry.source)
            .is_some_and(|node| scheduled.contains(&node))
}

/// Takes a retired source's instance back from its partition (it is dropped here). A
/// take that fails is queued in `pending` with the source; returns whether it was taken.
pub(super) fn take_instance(
    engine: &mut Engine,
    entry: &mut Entry,
    pending: &mut Vec<(Added, Option<SourceId>)>,
) -> bool {
    let Some(i) = entry.instance.take() else {
        return true;
    };
    if let SoundHalf::Adopted(node, partition) = i.sound {
        let sound = Added {
            node,
            partition,
            gpu: false,
        };
        if !take(engine, sound) {
            pending.push((sound, None));
        }
    }
    let a = Added {
        node: entry.state.node,
        partition: i.partition,
        gpu: i.gpu,
    };
    if take(engine, a) {
        true
    } else {
        pending.push((a, Some(entry.source)));
        false
    }
}

/// `results` with each entry that started as one of `ids` replaced by `error(id)`.
pub(super) fn fail_new(
    results: Vec<Result<OutputId, RecordError>>,
    ids: &[OutputId],
    mut error: impl FnMut(OutputId) -> RecordError,
) -> Vec<Result<OutputId, RecordError>> {
    results
        .into_iter()
        .map(|r| match r {
            Ok(id) if ids.contains(&id) => Err(error(id)),
            other => other,
        })
        .collect()
}

/// The first free chain slot whose partition no pending take still uses.
/// `NoEncoderSlot` when every slot holds a chain; `OutputFinishing` when a free one
/// waits for a stopped output's swap or drain.
pub(super) fn free_chain<T>(
    chains: &[Option<T>; MAX_CHAINS],
    pending: impl Fn(usize) -> bool,
) -> Result<usize, RecordError> {
    let mut free = (0..MAX_CHAINS).filter(|i| chains[*i].is_none()).peekable();
    if free.peek().is_none() {
        return Err(RecordError::NoEncoderSlot);
    }
    free.find(|i| !pending(*i))
        .ok_or(RecordError::OutputFinishing)
}

/// The native memory kind and device `gpu` exports to encoders (ADR-0147).
pub(crate) fn native_encode_of(gpu: &GpuContext) -> Option<(MemoryKind, GpuDeviceId)> {
    rbs_nodes::export_preference(gpu)
}

/// Lease owners of a removed native chain (ADR-0147 decision 8).
pub(super) struct RetiringOwners {
    pub(super) owners: Arc<LeaseOwners>,
    /// The chain's export and encoder nodes.
    pub(super) nodes: [NodeId; 2],
    /// Services seen since both nodes were taken back; the owners go after two, when
    /// the queue endpoints between them have been retired too.
    pub(super) settled: u8,
}

/// Takes an idle instance back from its partition and drops it. False when the
/// partition still runs it (its swap is in flight): try again later. An instance that
/// is not there any more counts as taken.
pub(super) fn take(engine: &mut Engine, a: Added) -> bool {
    let r = if a.gpu {
        engine.take::<GpuRuntime>(a.partition, a.node).map(drop)
    } else {
        engine.take::<()>(a.partition, a.node).map(drop)
    };
    r.is_ok()
}

/// The volume and mute the mixer of `canvas` gives each source: its own, with the
/// program scene's entries over them while that scene is in Own levels (ADR-0091
/// decision 3). Start, [`Studio::update`] and [`Studio::set_mix`] all build the levels
/// here, so a scene switch sends the scene's levels and a scene in Shared levels costs
/// one lookup.
pub(super) fn mix_of(
    collection: &SceneCollection,
    canvas: CanvasId,
) -> BTreeMap<SourceId, SourceAudio> {
    let levels = collection.program_levels(canvas);
    collection
        .sources()
        .map(|s| {
            let audio = match levels {
                Some(l) => l.heard(s.id, s.audio),
                None => s.audio,
            };
            (s.id, audio)
        })
        .collect()
}

/// The preview scene's compositor and its picture for a UI (studio mode, ADR-0061).
pub(super) struct ScenePreview {
    pub(super) compositor: NodeId,
    pub(super) layers: CompositorPort,
    pub(super) bound: BoundCompositor,
    /// The preview node and its counters.
    pub(super) picture: (NodeId, Arc<PreviewNodeStats>),
}

/// A further canvas that runs (ADR-0093).
pub(super) struct ExtraRun {
    pub(super) canvas: CanvasId,
    pub(super) size: (u32, u32),
    pub(super) view: ExtraView,
}

/// A further canvas's compositor and, for a UI, its picture.
pub(super) struct ExtraView {
    pub(super) compositor: NodeId,
    pub(super) layers: CompositorPort,
    pub(super) bound: BoundCompositor,
    pub(super) picture: Option<(NodeId, Arc<PreviewNodeStats>)>,
}

/// Adds a picture of `compositor`'s canvas for a UI: a preview node on [`RENDER`] fed
/// by the compositor. Nothing is left behind when it fails.
pub(super) fn add_picture(
    engine: &mut Engine,
    graph: &mut GraphDescription,
    compositor: NodeId,
    desc: PreviewDesc,
) -> Result<(NodeId, Arc<PreviewNodeStats>), RecordError> {
    let node = PreviewNode::new(desc);
    let stats = node.stats();
    let id = add_active(graph, Node::<GpuRuntime>::descriptor(&node), RENDER)?;
    if let Err(e) = graph.connect(compositor, "canvas", id, "canvas") {
        let _ = graph.set_state(id, Lifecycle::Standby);
        let _ = graph.remove_node(id);
        return Err(e.into());
    }
    if let Err(e) = engine.adopt::<GpuRuntime>(RENDER, id, Box::new(node)) {
        let _ = graph.set_state(id, Lifecycle::Standby);
        let _ = graph.remove_node(id);
        return Err(e.into());
    }
    Ok((id, stats))
}

/// Adopts `bound`'s compositor on [`RENDER`] at `size`, with a picture of its own when
/// `desc` is given.
pub(super) fn attach_compositor(
    engine: &mut Engine,
    graph: &mut GraphDescription,
    bound: BoundCompositor,
    size: (u32, u32),
    desc: Option<PreviewDesc>,
) -> Result<ExtraView, RecordError> {
    let (compositor, layers) = CompositorPort::of_new(CompositorNode::new(
        CanvasDesc {
            width: size.0,
            height: size.1,
        },
        MAX_LAYERS as u32,
        Vec::new(),
    ));
    engine.adopt::<GpuRuntime>(RENDER, bound.node, compositor.into_node())?;
    let mut picture = None;
    if let Some(desc) = desc {
        match add_picture(engine, graph, bound.node, desc) {
            Ok(p) => picture = Some(p),
            Err(e) => {
                // The compositor was adopted a moment ago: give it back.
                take(
                    engine,
                    Added {
                        node: bound.node,
                        partition: RENDER,
                        gpu: true,
                    },
                );
                return Err(e);
            }
        }
    }
    Ok(ExtraView {
        compositor: bound.node,
        layers,
        bound,
        picture,
    })
}

/// One mixer input as the studio last sent it: its producer, the source it plays, its
/// meter and the source's volume and mute (ADR-0059).
#[derive(Clone)]
pub(super) struct MixStrip {
    pub(super) producer: NodeId,
    pub(super) source: SourceId,
    pub(super) meter: Option<Arc<LevelMeter>>,
    pub(super) audio: SourceAudio,
    /// The fader's own ramp while a transition runs (ADR-0128 decision 10).
    pub(super) ramp: Option<(Timestamp, Duration)>,
}

/// The adjustments of every text source's stored settings (ADR-0129): what
/// `read_text_lenient` changed, and a `video_as: image` mark on a text that is not
/// still. Text sources only; walks the sources once per start or update.
pub(super) fn text_adjusted(collection: &SceneCollection) -> Vec<SourceSettingsAdjusted> {
    let mut out = Vec::new();
    for source in collection.sources() {
        if source.type_id.as_str() != rbs_sources::types::TEXT_SOURCE {
            continue;
        }
        let (_, keys) = rbs_sources::text::read_text_lenient(&source.settings);
        out.extend(keys.into_iter().map(|key| SourceSettingsAdjusted {
            source: source.id,
            key: key.to_owned(),
        }));
        if source.record_separately.video_as == rbs_scene::model::VideoAs::Image
            && !rbs_sources::is_still(&source.type_id, &source.settings)
        {
            out.push(SourceSettingsAdjusted {
                source: source.id,
                key: "video_as".to_owned(),
            });
        }
    }
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_runner_is_not_called_a_missing_engine() {
        assert!(
            browser_engine_message(rbs_sources::BROWSER_RUNTIME_MISSING).contains("not installed")
        );
        assert!(
            browser_engine_message(rbs_sources::HELPER_MISSING).contains("runner was not found")
        );
        assert!(
            browser_engine_message(rbs_sources::BROWSER_RUNTIME_MISMATCH)
                .contains("does not match")
        );
    }
}
