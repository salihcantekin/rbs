//! Reconciliation phases of [`super::SceneBinder::sync`]: sources, filter chains,
//! compositors, audio mixers, and wanted lifecycle states.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use rbs_core::lifecycle::Lifecycle;
use rbs_graph::description::{GraphDescription, GraphError, NodeId, PartitionId};
use rbs_graph::node::{LinkKind, NodeDescriptor, NodeKind};

use super::{
    BindError, BindProblem, BindReport, BoundComp, BoundCompositor, BoundLayer, BoundMix,
    BoundMixer, BoundNode, BoundSource, HoldScene, NodeTypes, OutgoingScene, PictureSound, Pins,
    Role, State, add_node, all_live, changed_keys, cue_levels, drawn, link_mixer, note_joined,
    pins_of, retire, role_cues, set_state, turned_on, video_pins,
};
use crate::collection::SceneCollection;
use crate::model::{CanvasId, FilterId, ItemId, SceneId, SourceId};

type JoinedFilter = (SourceId, FilterId, NodeId);

struct CompositorActivity<'a> {
    running: &'a BTreeSet<SourceId>,
    lingering: &'a BTreeSet<SourceId>,
    joined: &'a [JoinedFilter],
}

struct CompositorInputs<'a> {
    cued_items: &'a BTreeSet<ItemId>,
    outgoing: &'a BTreeMap<CanvasId, &'a OutgoingScene>,
    fresh: &'a BTreeSet<(CanvasId, Role)>,
    incoming: &'a BTreeMap<CanvasId, BoundNode>,
}

impl State {
    /// Replaces sources whose non-live settings changed, notifies live-setting edits,
    /// and retires sources removed from `collection`.
    pub(super) fn reconcile_changed_and_removed_sources(
        &mut self,
        types: &dyn NodeTypes,
        collection: &SceneCollection,
        graph: &mut GraphDescription,
        report: &mut BindReport,
    ) -> Result<(), BindError> {
        // Sources whose settings changed get a new node (same type and partition), so
        // the application creates an instance for the new settings. Their filters
        // stay; the chain is linked again to the new node.
        for (id, bound) in &mut self.sources {
            let Some(source) = collection.source(*id) else {
                continue;
            };
            let forced = self.rebuild.remove(id);
            if !forced && source.settings == bound.settings {
                continue;
            }
            if !forced && types.live_settings(&source.type_id) {
                bound.settings = source.settings.clone();
                report.changed_sources.push((*id, bound.source.node));
                continue;
            }
            let changed = changed_keys(&bound.settings, &source.settings);
            if !forced && all_live(types, &source.type_id, &changed) {
                bound.settings = source.settings.clone();
                report.live_changed.push((*id, bound.source.node, changed));
                continue;
            }
            let old = bound.source.node;
            let (descriptor, partition) = graph
                .node(old)
                .map(|n| (Arc::clone(&n.descriptor), n.partition))
                .ok_or(GraphError::UnknownNode(old))?;
            for link in bound.chain_links.drain(..) {
                graph.disconnect(link);
            }
            bound.chain.clear();
            retire(graph, old)?;
            let node = add_node(graph, descriptor)?;
            graph.set_partition(node, partition)?;
            bound.source.node = node;
            bound.settings = source.settings.clone();
            report.retired_sources.push(old);
            report.created_sources.push((*id, node));
            report.replaced_sources.push((*id, old, node));
            if let Some(sound) = &mut bound.sound {
                let old = sound.node;
                let (descriptor, partition) = graph
                    .node(old)
                    .map(|n| (Arc::clone(&n.descriptor), n.partition))
                    .ok_or(GraphError::UnknownNode(old))?;
                retire(graph, old)?;
                let node = add_node(graph, descriptor)?;
                graph.set_partition(node, partition)?;
                sound.node = node;
                report.retired_sources.push(old);
                report.replaced_sources.push((*id, old, node));
            }
        }

        self.rebuild.clear();

        // Sources that are gone.
        let gone: Vec<SourceId> = self
            .sources
            .keys()
            .copied()
            .filter(|id| collection.source(*id).is_none())
            .collect();
        for id in gone {
            if let Some(bound) = self.sources.remove(&id) {
                retire(graph, bound.source.node)?;
                report.retired_sources.push(bound.source.node);
                if let Some(s) = &bound.sound {
                    retire(graph, s.node)?;
                    report.retired_sources.push(s.node);
                }
                for f in bound.filters.values() {
                    retire(graph, f.node)?;
                    report.retired_filters.push(f.node);
                }
            }
        }
        Ok(())
    }

    /// Creates new sources and reconciles each source's filter nodes and chain links.
    pub(super) fn reconcile_sources_and_filters(
        &mut self,
        types: &dyn NodeTypes,
        audio: Option<PartitionId>,
        collection: &SceneCollection,
        graph: &mut GraphDescription,
        report: &mut BindReport,
    ) -> Result<Vec<(SourceId, FilterId, NodeId)>, BindError> {
        let mut joined = Vec::new();
        for source in collection.sources() {
            if let std::collections::btree_map::Entry::Vacant(slot) = self.sources.entry(source.id)
            {
                let Some(descriptor) = types.descriptor(&source.type_id) else {
                    report.problems.push(BindProblem::UnknownSourceType(
                        source.id,
                        source.type_id.clone(),
                    ));
                    continue;
                };
                let pins = video_pins(&descriptor, false);
                let audio_only = pins.output.is_none() && pins.audio.is_some();
                let usable = pins.output.is_some() || (audio.is_some() && audio_only);
                if descriptor.kind != NodeKind::Source || !usable {
                    report.problems.push(BindProblem::NoVideoOutput(source.id));
                    continue;
                }
                // The sound node of a picture-and-sound type (ADR-0106 decision 2):
                // only with audio bound, and only for a type that names one. A named
                // sound type that is not installed refuses the whole source, so it is
                // never shown without its sound.
                let sound_desc = match (audio, pins.output.is_some()) {
                    (Some(_), true) => match types.sound_type(&source.type_id) {
                        Some(t) => {
                            let found = types
                                .descriptor(&t)
                                .map(|d| (video_pins(&d, false), d))
                                .filter(|(p, d)| {
                                    d.kind == NodeKind::Source
                                        && p.output.is_none()
                                        && p.audio.is_some()
                                });
                            if found.is_none() {
                                report
                                    .problems
                                    .push(BindProblem::UnknownSourceType(source.id, t));
                                continue;
                            }
                            found
                        }
                        None => None,
                    },
                    _ => None,
                };
                let node = add_node(graph, descriptor)?;
                if let (true, Some(partition)) = (audio_only, audio) {
                    graph.set_partition(node, partition)?;
                }
                report.created_sources.push((source.id, node));
                let sound = match (sound_desc, audio) {
                    (Some((pins, desc)), Some(partition)) => {
                        let node = add_node(graph, desc)?;
                        graph.set_partition(node, partition)?;
                        Some(BoundNode { node, pins })
                    }
                    _ => None,
                };
                slot.insert(BoundSource {
                    sound,
                    source: BoundNode { node, pins },
                    settings: source.settings.clone(),
                    filter_settings: BTreeMap::new(),
                    filters: BTreeMap::new(),
                    chain: Vec::new(),
                    chain_links: Vec::new(),
                    key_links: BTreeMap::new(),
                });
            }
            let Some(bound) = self.sources.get_mut(&source.id) else {
                continue;
            };
            // A resting filter is bound like a removed one (ADR-0207 decision 2).
            let resting = &self.resting_types;
            let present: BTreeSet<FilterId> = source
                .filters
                .iter()
                .filter(|f| !resting.contains(&f.type_id))
                .map(|f| f.id)
                .collect();
            let removed: Vec<FilterId> = bound
                .filters
                .keys()
                .copied()
                .filter(|f| !present.contains(f))
                .collect();
            for f in removed {
                bound.filter_settings.remove(&f);
                if let Some(b) = bound.filters.remove(&f) {
                    retire(graph, b.node)?;
                    report.retired_filters.push(b.node);
                }
            }
            // A source without a video output is an audio source (bound only with audio
            // enabled): its chain is an audio chain in the source's partition.
            let is_audio = bound.source.pins.output.is_none();
            for filter in &source.filters {
                if !present.contains(&filter.id) {
                    continue;
                }
                if let Some(b) = bound.filters.get(&filter.id) {
                    let now = filter.effective_settings();
                    if bound.filter_settings.get(&filter.id) != Some(&*now) {
                        bound.filter_settings.insert(filter.id, now.into_owned());
                        report.changed_filters.push((filter.id, b.node));
                    }
                    continue;
                }
                let Some(descriptor) = types.descriptor(&filter.type_id) else {
                    report.problems.push(BindProblem::UnknownFilterType(
                        filter.id,
                        filter.type_id.clone(),
                    ));
                    continue;
                };
                let (kind, pins) = if is_audio {
                    (
                        NodeKind::AudioFilter,
                        pins_of(&descriptor, LinkKind::Audio, false),
                    )
                } else {
                    (NodeKind::VideoFilter, video_pins(&descriptor, false))
                };
                let usable = pins.input.is_some()
                    && if is_audio {
                        pins.audio.is_some()
                    } else {
                        pins.output.is_some()
                    };
                if descriptor.kind != kind || !usable {
                    report.problems.push(if is_audio {
                        BindProblem::NoAudioPins(filter.id)
                    } else {
                        BindProblem::NoVideoPins(filter.id)
                    });
                    continue;
                }
                let node = add_node(graph, descriptor)?;
                if let (true, Some(partition)) = (is_audio, audio) {
                    // The filter runs in the source's partition: no queue between them.
                    graph.set_partition(node, partition)?;
                }
                report.created_filters.push((filter.id, node));
                bound
                    .filter_settings
                    .insert(filter.id, filter.effective_settings().into_owned());
                bound.filters.insert(filter.id, BoundNode { node, pins });
            }
            let chain: Vec<FilterId> = source
                .filters
                .iter()
                .filter(|f| f.enabled && bound.filters.contains_key(&f.id))
                .map(|f| f.id)
                .collect();
            note_joined(&mut joined, is_audio, source.id, &chain, bound);
            if chain != bound.chain {
                // Only the links this binder made; links into removed filters went
                // with their node.
                for link in bound.chain_links.drain(..) {
                    graph.disconnect(link);
                }
                let mut prev = bound.source.clone();
                for f in &chain {
                    if let Some(next) = bound.filters.get(f) {
                        let out = if is_audio {
                            &prev.pins.audio
                        } else {
                            &prev.pins.output
                        };
                        if let (Some(out), Some((_, input))) = (out, &next.pins.input) {
                            let link = graph.connect(prev.node, out, next.node, input)?;
                            bound.chain_links.push(link);
                        }
                        prev = next.clone();
                    }
                }
                bound.chain = chain;
            }
        }
        Ok(joined)
    }

    /// Reconciles video compositors, their layers, and their producer links.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn reconcile_compositors(
        &mut self,
        types: &dyn NodeTypes,
        collection: &SceneCollection,
        graph: &mut GraphDescription,
        (compositor_desc, compositor_pins, layers_pin): (&Arc<NodeDescriptor>, &Pins, usize),
        (cued_items, hold, outgoing): (
            &BTreeSet<ItemId>,
            &BTreeMap<CanvasId, HoldScene>,
            &BTreeMap<CanvasId, &OutgoingScene>,
        ),
        (running, lingering, joined): (&BTreeSet<SourceId>, &BTreeSet<SourceId>, &[JoinedFilter]),
        report: &mut BindReport,
    ) -> Result<BTreeSet<SourceId>, BindError> {
        let activity = CompositorActivity {
            running,
            lingering,
            joined,
        };
        let mut needed: BTreeMap<(CanvasId, Role), SceneId> = BTreeMap::new();
        for canvas in collection.canvases() {
            if let Some(scene) = canvas.program {
                needed.insert((canvas.id, Role::Program), scene);
            }
            if let Some(scene) = canvas.preview {
                needed.insert((canvas.id, Role::Preview), scene);
            }
            if let Some(h) = hold.get(&canvas.id) {
                needed.insert((canvas.id, Role::Hold), h.scene);
            }
            if let (Some(program), Some(o)) = (
                canvas.program,
                outgoing.get(&canvas.id).filter(|o| o.incoming),
            ) {
                needed.insert(
                    (canvas.id, Role::Incoming),
                    o.incoming_scene.unwrap_or(program),
                );
            }
        }
        let unneeded: Vec<(CanvasId, Role)> = self
            .compositors
            .keys()
            .copied()
            .filter(|k| !needed.contains_key(k))
            .collect();
        for key in unneeded {
            if let Some(b) = self.compositors.remove(&key) {
                retire(graph, b.node.node)?;
                report.retired_compositors.push(b.node.node);
            }
        }
        // Drawn sources (flatten omits opacity 0); outgoing and stinger ones keep filters.
        let drawn_sources = drawn(collection, &needed, cued_items, outgoing, activity.running)?;
        report.turned_on_filters = turned_on(activity.joined, &mut self.drawn, &drawn_sources);
        // An incoming compositor exists before the program compositor of its canvas
        // is linked, so the program compositor can draw it as a layer.
        let mut fresh: BTreeSet<(CanvasId, Role)> = BTreeSet::new();
        for &(canvas, role) in needed.keys().filter(|(_, r)| *r == Role::Incoming) {
            if let std::collections::btree_map::Entry::Vacant(e) =
                self.compositors.entry((canvas, role))
            {
                let node = add_node(graph, Arc::clone(compositor_desc))?;
                e.insert(BoundComp {
                    node: BoundNode {
                        node,
                        pins: compositor_pins.clone(),
                    },
                    links: Vec::new(),
                });
                fresh.insert((canvas, role));
            }
        }
        let incoming: BTreeMap<CanvasId, BoundNode> = self
            .compositors
            .iter()
            .filter(|((_, r), _)| *r == Role::Incoming)
            .map(|((c, _), b)| (*c, b.node.clone()))
            .collect();
        let inputs = CompositorInputs {
            cued_items,
            outgoing,
            fresh: &fresh,
            incoming: &incoming,
        };
        for (&(canvas, role), &scene) in &needed {
            self.reconcile_one_compositor(
                types,
                collection,
                graph,
                (canvas, role, scene),
                (compositor_desc, compositor_pins, layers_pin),
                &inputs,
                (activity.running, activity.lingering, &drawn_sources),
                report,
            )?;
        }
        Ok(drawn_sources)
    }

    #[allow(clippy::too_many_arguments)]
    fn reconcile_one_compositor(
        &mut self,
        types: &dyn NodeTypes,
        collection: &SceneCollection,
        graph: &mut GraphDescription,
        (canvas, role, scene): (CanvasId, Role, SceneId),
        (compositor_desc, compositor_pins, layers_pin): (&Arc<NodeDescriptor>, &Pins, usize),
        inputs: &CompositorInputs<'_>,
        (running, lingering, drawn_sources): (
            &BTreeSet<SourceId>,
            &BTreeSet<SourceId>,
            &BTreeSet<SourceId>,
        ),
        report: &mut BindReport,
    ) -> Result<(), BindError> {
        let cued_items = role_cues(canvas, role, inputs.cued_items, inputs.outgoing);
        let mut created = inputs.fresh.contains(&(canvas, role));
        let comp = match self.compositors.entry((canvas, role)) {
            std::collections::btree_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::btree_map::Entry::Vacant(e) => {
                created = true;
                let node = add_node(graph, Arc::clone(compositor_desc))?;
                e.insert(BoundComp {
                    node: BoundNode {
                        node,
                        pins: compositor_pins.clone(),
                    },
                    links: Vec::new(),
                })
            }
        };
        let flat = collection
            .flatten_cued(canvas, scene, cued_items)
            .map_err(BindError::Scene)?;
        let mut layers = Vec::with_capacity(flat.len());
        for layer in flat {
            // A source that is Standby at the preview's level (`run: on_air`) is
            // neither drawn nor linked there (ADR-0152 decision 9).
            if role == Role::Preview && !running.contains(&layer.source) {
                continue;
            }
            if let Some(bound) = self
                .sources
                .get(&layer.source)
                .filter(|b| b.source.pins.output.is_some())
            {
                layers.push(BoundLayer {
                    producer: bound.producer(true).node,
                    source: layer.source,
                    path: layer.path,
                    transform: layer.transform,
                    crop: layer.crop,
                    opacity: layer.opacity,
                    style: layer.style,
                    box_size: layer.box_size,
                    scroll: layer.scroll,
                    scroll_key: layer.scroll_key,
                    group: None,
                });
            }
        }
        // Producers keep warm sources on this canvas scheduled (linked), including
        // hidden and off-scene ones, so devices stay open. Drawn layers still come
        // only from flatten. A source the scene draws at opacity 0 stays linked.
        let mut producers: Vec<BoundNode> = Vec::new();
        // Program keeps every warm source linked, including hidden and off the
        // current scene. Temporal sources are omitted from `warm_sources`
        // (ADR-0107). The program scene still links one it draws, including at
        // opacity 0, so a fade keeps it scheduled. A hidden temporal source is
        // in neither set unless a timed-show cue draws it (ADR-0105).
        let warm = match role {
            Role::Program => {
                let mut warm = collection.warm_sources_with(canvas, types, lingering);
                warm.extend(
                    collection
                        .visible_sources_cued(canvas, scene, cued_items)
                        .map_err(BindError::Scene)?,
                );
                // The outgoing picture's sources stay linked for the transition.
                if let Some(o) = inputs.outgoing.get(&canvas) {
                    warm.extend(o.drawn.iter().copied());
                    warm.extend(o.stinger);
                }
                warm
            }
            Role::Preview => collection
                .visible_sources_cued(canvas, scene, cued_items)
                .map_err(BindError::Scene)?
                .into_iter()
                .filter(|id| running.contains(id))
                .collect(),
            Role::Hold | Role::Incoming => collection
                .visible_sources_cued(canvas, scene, cued_items)
                .map_err(BindError::Scene)?,
        };
        let ordered = layers.iter().map(|l| l.source).chain(warm.iter().copied());
        for source in ordered {
            if let Some(bound) = self
                .sources
                .get(&source)
                .filter(|b| b.source.pins.output.is_some())
            {
                let tail = bound.producer(drawn_sources.contains(&source));
                if !producers.iter().any(|p| p.node == tail.node) {
                    producers.push(tail.clone());
                }
            }
        }
        // The incoming scene's picture is one more producer of the program
        // compositor while a transition runs.
        if role == Role::Program
            && let Some(node) = inputs.incoming.get(&canvas)
        {
            producers.push(node.clone());
        }
        let wanted: BTreeSet<NodeId> = producers.iter().map(|p| p.node).collect();
        comp.links.retain(|link| {
            let keep = wanted.contains(&link.from.node);
            if !keep {
                graph.disconnect(*link);
            }
            keep
        });
        let linked: BTreeSet<NodeId> = comp.links.iter().map(|l| l.from.node).collect();
        if let Some((_, input)) = &comp.node.pins.input {
            for p in producers.iter().filter(|p| !linked.contains(&p.node)) {
                if let Some(out) = &p.pins.output {
                    let link = graph.connect(p.node, out, comp.node.node, input)?;
                    comp.links.push(link);
                }
            }
        }
        report.compositors.insert(
            (canvas, role),
            BoundCompositor {
                node: comp.node.node,
                layers_pin,
                layers,
                created,
            },
        );
        Ok(())
    }

    /// Reconciles program and hold audio mixers and their input links.
    pub(super) fn reconcile_mixers(
        &mut self,
        collection: &SceneCollection,
        graph: &mut GraphDescription,
        (desc, pins, partition): (&Arc<NodeDescriptor>, &Pins, PartitionId),
        (cued_items, hold, outgoing): (
            &BTreeSet<ItemId>,
            &BTreeMap<CanvasId, HoldScene>,
            &BTreeMap<CanvasId, &OutgoingScene>,
        ),
        report: &mut BindReport,
    ) -> Result<(), BindError> {
        for (id, bound) in &self.sources {
            if let Some(s) = &bound.sound {
                report.picture_sound.push(PictureSound {
                    source: *id,
                    picture: bound.source.node,
                    sound: s.node,
                });
            } else if bound.source.pins.output.is_some() && bound.source.pins.audio.is_some() {
                report.problems.push(BindProblem::AudioOnVideoSource(*id));
            }
        }
        let canvases: BTreeSet<CanvasId> = collection.canvases().map(|c| c.id).collect();
        let unneeded: Vec<CanvasId> = self
            .mixers
            .keys()
            .copied()
            .filter(|c| !canvases.contains(c))
            .collect();
        for c in unneeded {
            if let Some(m) = self.mixers.remove(&c) {
                retire(graph, m.node.node)?;
                report.retired_mixers.push(m.node.node);
            }
        }
        for canvas in collection.canvases() {
            let mut created = false;
            let mix = match self.mixers.entry(canvas.id) {
                std::collections::btree_map::Entry::Occupied(e) => e.into_mut(),
                std::collections::btree_map::Entry::Vacant(e) => {
                    created = true;
                    let node = add_node(graph, Arc::clone(desc))?;
                    graph.set_partition(node, partition)?;
                    e.insert(BoundMix {
                        node: BoundNode {
                            node,
                            pins: pins.clone(),
                        },
                        links: Vec::new(),
                    })
                }
            };
            let mut heard: BTreeSet<SourceId> = match canvas.program {
                Some(scene) => {
                    cue_levels::program_sources(collection, canvas.id, scene, cued_items, outgoing)?
                }
                None => BTreeSet::new(),
            };
            // The outgoing scene is heard until its transition ends; a manual
            // transition's incoming scene is heard from its start (ADR-0135).
            if let Some(o) = outgoing.get(&canvas.id) {
                heard.extend(o.heard.iter().copied());
                heard.extend(o.stinger);
                if let Some(scene) = o.incoming_scene {
                    heard.extend(
                        collection
                            .visible_sources_cued(canvas.id, scene, cued_items)
                            .map_err(BindError::Scene)?,
                    );
                }
            }
            let inputs = link_mixer(&self.sources, graph, mix, &heard)?;
            report.mixers.insert(
                canvas.id,
                BoundMixer {
                    node: mix.node.node,
                    inputs,
                    created,
                },
            );
        }
        // Hold mixers (ADR-0124 phase 2b): one per canvas whose hold scene asked
        // for its sound, hearing that scene's visible sources as a program mixer
        // hears its scene's.
        let unneeded: Vec<CanvasId> = self
            .hold_mixers
            .keys()
            .copied()
            .filter(|c| !hold.get(c).is_some_and(|h| h.sound))
            .collect();
        for c in unneeded {
            if let Some(m) = self.hold_mixers.remove(&c) {
                retire(graph, m.node.node)?;
                report.retired_mixers.push(m.node.node);
            }
        }
        for (&canvas, h) in hold.iter().filter(|(_, h)| h.sound) {
            let mut created = false;
            let mix = match self.hold_mixers.entry(canvas) {
                std::collections::btree_map::Entry::Occupied(e) => e.into_mut(),
                std::collections::btree_map::Entry::Vacant(e) => {
                    created = true;
                    let node = add_node(graph, Arc::clone(desc))?;
                    graph.set_partition(node, partition)?;
                    e.insert(BoundMix {
                        node: BoundNode {
                            node,
                            pins: pins.clone(),
                        },
                        links: Vec::new(),
                    })
                }
            };
            let heard: BTreeSet<SourceId> = collection
                .visible_sources_cued(canvas, h.scene, cued_items)
                .map_err(BindError::Scene)?
                .into_iter()
                .collect();
            let inputs = link_mixer(&self.sources, graph, mix, &heard)?;
            report.hold_mixers.insert(
                canvas,
                BoundMixer {
                    node: mix.node.node,
                    inputs,
                    created,
                },
            );
        }
        Ok(())
    }

    /// Sets each bound source, filter, compositor, and mixer to its wanted lifecycle
    /// state (ADR-0152).
    pub(super) fn apply_wanted_states(
        &self,
        graph: &mut GraphDescription,
        running: &BTreeSet<SourceId>,
        drawn_sources: &BTreeSet<SourceId>,
    ) -> Result<(), BindError> {
        for (id, bound) in &self.sources {
            let state = if running.contains(id) {
                Lifecycle::Active
            } else {
                Lifecycle::Standby
            };
            set_state(graph, bound.source.node, state)?;
            // The sound node is Active exactly when the picture node is (ADR-0106
            // decision 9).
            if let Some(s) = &bound.sound {
                set_state(graph, s.node, state)?;
            }
            // Video filters run only while a shown layer draws the source. An audio
            // chain follows the source: it is the heard path (scene model spec).
            let filters_on = bound.source.pins.output.is_none() || drawn_sources.contains(id);
            for (f, b) in &bound.filters {
                let s = if bound.chain.contains(f) && filters_on {
                    state
                } else {
                    Lifecycle::Standby
                };
                set_state(graph, b.node, s)?;
            }
        }
        for b in self.compositors.values() {
            set_state(graph, b.node.node, Lifecycle::Active)?;
        }
        for m in self.mixers.values().chain(self.hold_mixers.values()) {
            set_state(graph, m.node.node, Lifecycle::Active)?;
        }
        Ok(())
    }
}
