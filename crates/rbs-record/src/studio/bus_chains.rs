//! Bus filter chains (ADR-0097 decision 6, ADR-0092 decisions 2 and 6a; recording spec
//! "Bus filter chains"): each mix the mixer gives out (`main`, a bus, a return tap or a
//! device send tap) ends in a stable [`BusOutNode`] that every reader links, and the
//! stored filters of the bus it stands for run between the mixer's pin and that node.
//!
//! Control path only. A chain edit relinks nodes inside the audio partition; a reader's
//! link never changes, so its cross-partition queue is never replaced.

use rbs_audio::{
    BUS_PINS, BusOutNode, BusOutParams, LevelMeter, MAX_BUS_OUTPUTS, MAX_RETURN_TAPS,
    MAX_SEND_TAPS, RETURN_PINS, SEND_PINS,
};
use rbs_audio_filters::AudioFilterStats;
use rbs_graph::description::Link;
use rbs_scene::model::{BusId, SettingValue, Settings};

use super::buses::{MAIN_PIN, ReturnSound};
use super::*;

/// The mixes with a bus out: `main`, the bus slots, the return taps and the device
/// send taps, in that order.
pub(super) const OUTS: usize = 1 + MAX_BUS_OUTPUTS + MAX_RETURN_TAPS + MAX_SEND_TAPS;

/// The outs whose meter is a bus's own: `main` and the bus slots.
const METERED: usize = 1 + MAX_BUS_OUTPUTS;

/// The out of a mixer slot as [`super::buses::pin`] reads it (`None`: `main`; the bus
/// slots, then the return taps).
pub(super) fn out_of(slot: Option<usize>) -> usize {
    slot.map_or(0, |s| 1 + s)
}

/// The out of device send tap `tap`.
pub(super) const fn send_out(tap: usize) -> usize {
    1 + MAX_BUS_OUTPUTS + MAX_RETURN_TAPS + tap
}

/// The mixer pin an out reads.
fn out_pin(out: usize) -> &'static str {
    match out.checked_sub(1) {
        None => MAIN_PIN,
        Some(s) if s < MAX_BUS_OUTPUTS => BUS_PINS[s],
        Some(s) if s < MAX_BUS_OUTPUTS + MAX_RETURN_TAPS => RETURN_PINS[s - MAX_BUS_OUTPUTS],
        Some(s) => SEND_PINS[(s - MAX_BUS_OUTPUTS - MAX_RETURN_TAPS).min(MAX_SEND_TAPS - 1)],
    }
}

/// One filter of a running chain.
struct ChainNode {
    filter: FilterId,
    node: NodeId,
    sender: ParamSender<Values>,
    meter: Option<Arc<FilterMeter>>,
    stats: Arc<AudioFilterStats>,
    /// The settings it was last given (stored with live values over them).
    settings: Settings,
    /// Its key link and the producer it comes from, for a keyed type.
    key: Option<(Link, NodeId)>,
}

/// One mix's bus out and the chain in front of it.
struct Out {
    node: NodeId,
    params: ParamSender<BusOutParams>,
    chain: Vec<ChainNode>,
    /// Pin to the first node, between nodes, and to the bus out.
    links: Vec<Link>,
    /// Whether the bus out was last given a meter.
    metered: bool,
}

/// The bus outs of the main canvas's mixer and their chains.
pub(super) struct Outs {
    outs: Vec<Out>,
}

impl fmt::Debug for Outs {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list()
            .entries(self.outs.iter().map(|o| (o.node, o.chain.len())))
            .finish()
    }
}

impl Outs {
    /// One bus out per mix, linked from its pin, adopted on `partition`. An out that
    /// nothing reads is not scheduled (P13).
    pub(super) fn start(
        engine: &mut Engine,
        graph: &mut GraphDescription,
        mixer: NodeId,
        partition: PartitionId,
        config: &AudioGraphConfig,
    ) -> Result<Self, RecordError> {
        let mut outs = Vec::with_capacity(OUTS);
        for i in 0..OUTS {
            let (node, params, _stats) =
                BusOutNode::new(config.format, config.block_frames as usize);
            let id = add_active(graph, Node::<()>::descriptor(&node), partition)?;
            let link = graph.connect(mixer, out_pin(i), id, "in")?;
            engine.adopt::<()>(partition, id, Box::new(node))?;
            outs.push(Out {
                node: id,
                params,
                chain: Vec::new(),
                links: vec![link],
                metered: false,
            });
        }
        Ok(Self { outs })
    }

    /// The node a reader of mix `out` links, at pin `"out"`.
    pub(super) fn node(&self, out: usize) -> Option<NodeId> {
        self.outs.get(out).map(|o| o.node)
    }

    /// The bus out of `main`, which the main meter sink and the loudness tap read.
    pub(super) fn main(&self) -> NodeId {
        self.outs[0].node
    }

    /// Whether `main` (0) or bus slot `slot + 1` runs filters now: its meter is then
    /// filled by its bus out, not by the mixer.
    pub(super) fn chained(&self) -> [bool; METERED] {
        let mut on = [false; METERED];
        for (i, o) in self.outs.iter().take(METERED).enumerate() {
            on[i] = !o.chain.is_empty();
        }
        on
    }

    /// The running node of `filter` in the bus's own chain (`main` or a bus slot, not
    /// a tap's instance).
    fn own(&self, filter: FilterId) -> Option<&ChainNode> {
        self.outs
            .iter()
            .take(METERED)
            .flat_map(|o| o.chain.iter())
            .find(|n| n.filter == filter)
    }

    /// Gives each bus out of `main` and the bus slots its meter while its mix runs
    /// filters and meters are on; sends only what changed.
    pub(super) fn send_meters(&mut self, meters: [Option<&Arc<LevelMeter>>; METERED]) {
        for (o, meter) in self.outs.iter_mut().zip(meters) {
            let want = meter.filter(|_| !o.chain.is_empty());
            if want.is_some() != o.metered {
                o.metered = want.is_some();
                o.params
                    .send(BusOutParams::with_meter(want.map(Arc::clone)));
            }
        }
    }
}

/// What one mix should run: its enabled filters of a registered, waking audio type.
type Want = Vec<(
    FilterId,
    &'static dyn rbs_audio_filters::AudioFilterType,
    Settings,
)>;

impl Studio {
    /// The bus whose chain mix `out` runs: `main`, the bus on a slot, `main` for a
    /// whole-mix return, the bus a device send plays; `None` for a free slot or a
    /// return of chosen sources.
    fn bus_of_out(&self, out: usize) -> Option<BusId> {
        match out.checked_sub(1) {
            None => Some(BusId::MAIN),
            Some(s) if s < MAX_BUS_OUTPUTS => self.buses.bus_on(s),
            Some(s) if s < MAX_BUS_OUTPUTS + MAX_RETURN_TAPS => self
                .buses
                .return_tap(s - MAX_BUS_OUTPUTS)
                .filter(|t| t.sound == ReturnSound::WholeMix)
                .map(|_| BusId::MAIN),
            Some(s) => {
                let name = &self
                    .buses
                    .device_send(s - MAX_BUS_OUTPUTS - MAX_RETURN_TAPS)?
                    .bus;
                self.buses.bus_named(name)
            }
        }
    }

    fn want_of(&self, out: usize) -> Want {
        let Some(bus) = self.bus_of_out(out) else {
            return Vec::new();
        };
        let filters = self.buses.filters_of(bus);
        let resting = self.binder.resting_filter_types();
        filters
            .iter()
            .filter(|f| f.enabled && !resting.contains(&f.type_id))
            .filter_map(|f| {
                let ty = rbs_audio_filters::registry().find(f.type_id.as_str())?;
                Some((f.id, ty, f.effective_settings().into_owned()))
            })
            .collect()
    }

    /// Brings every mix's chain in line with the collection in the studio's graph:
    /// nodes for new filters, none for removed or disabled ones, the links in chain
    /// order, keys, and the values of edited filters (sent at once, no apply). True when
    /// the graph changed; the next apply sends it.
    pub(super) fn sync_bus_chains(&mut self) -> Result<bool, RecordError> {
        let Some(mixer) = self.mixer.as_ref().map(|m| m.node) else {
            return Ok(false);
        };
        let wants: Vec<Want> = (0..OUTS).map(|i| self.want_of(i)).collect();
        let keys: Vec<Vec<Option<(NodeId, String)>>> = wants
            .iter()
            .map(|want| {
                want.iter()
                    .map(|(_, ty, settings)| self.key_producer(*ty, settings))
                    .collect()
            })
            .collect();
        let partition = self.settings.partitions.audio;
        let graph_config = self.settings.audio_graph;
        let setup = DspSetup::new(graph_config.format, graph_config.block_frames);
        let mut changed = false;
        let Some(m) = self.mixer.as_mut() else {
            return Ok(false);
        };
        for (i, (want, keys)) in wants.into_iter().zip(keys).enumerate() {
            let out = &mut m.outs.outs[i];
            let before: Vec<FilterId> = out.chain.iter().map(|n| n.filter).collect();
            // Nodes of filters that left.
            let (kept, gone): (Vec<ChainNode>, Vec<ChainNode>) = std::mem::take(&mut out.chain)
                .into_iter()
                .partition(|n| want.iter().any(|(id, ..)| *id == n.filter));
            for n in gone {
                let _ = self.graph.set_state(n.node, Lifecycle::Standby);
                let _ = self.graph.remove_node(n.node);
                self.pending_takes.push((
                    Added {
                        node: n.node,
                        partition,
                        gpu: false,
                    },
                    None,
                ));
            }
            let mut kept: Vec<Option<ChainNode>> = kept.into_iter().map(Some).collect();
            let mut chain = Vec::with_capacity(want.len());
            for ((id, ty, settings), key) in want.into_iter().zip(keys) {
                let found = kept
                    .iter_mut()
                    .find(|n| n.as_ref().is_some_and(|n| n.filter == id))
                    .and_then(Option::take);
                let mut node = match found {
                    Some(mut n) => {
                        if n.settings != settings {
                            let values = FilterKind::Audio(ty).values_lenient(&settings).0;
                            n.sender.send(values);
                            n.settings = settings;
                        }
                        n
                    }
                    None => {
                        let values = FilterKind::Audio(ty).values_lenient(&settings).0;
                        // A filter that cannot be made passes audio through, so the bus
                        // stays audible (ADR-0082 decision 8).
                        let (node, (sender, meter, stats)) =
                            match AudioFilterNode::new(ty, setup, values) {
                                Ok(made) => made,
                                Err(_) => AudioFilterNode::pass_through(ty, setup, values),
                            };
                        let node_id =
                            add_active(&mut self.graph, Node::<()>::descriptor(&node), partition)?;
                        self.engine
                            .adopt::<()>(partition, node_id, Box::new(node))?;
                        changed = true;
                        ChainNode {
                            filter: id,
                            node: node_id,
                            sender,
                            meter,
                            stats,
                            settings,
                            key: None,
                        }
                    }
                };
                // The key follows its source's chain tail (ADR-0095).
                let current = node.key.map(|(_, from)| from);
                let wanted = key.as_ref().map(|(from, _)| *from);
                if current != wanted {
                    if let Some((link, _)) = node.key.take() {
                        self.graph.disconnect(link);
                    }
                    if let Some((from, pin)) = key {
                        if let Ok(link) = self.graph.connect(from, &pin, node.node, "key") {
                            node.key = Some((link, from));
                        }
                    }
                    changed = true;
                }
                chain.push(node);
            }
            let after: Vec<FilterId> = chain.iter().map(|n| n.filter).collect();
            let out = &mut m.outs.outs[i];
            out.chain = chain;
            if before != after || out.links.is_empty() {
                for link in out.links.drain(..) {
                    self.graph.disconnect(link);
                }
                let mut from = (mixer, out_pin(i));
                for n in &out.chain {
                    out.links
                        .push(self.graph.connect(from.0, from.1, n.node, "in")?);
                    from = (n.node, "out");
                }
                out.links
                    .push(self.graph.connect(from.0, from.1, out.node, "in")?);
                changed = true;
            }
        }
        let chained = m.outs.chained();
        self.buses.set_chained(chained);
        Ok(changed)
    }

    /// The producer a keyed filter's `key` input links: the chain tail of the source in
    /// its `key_source` setting (ADR-0095); `None` for an unkeyed type or no source.
    fn key_producer(
        &self,
        ty: &dyn rbs_audio_filters::AudioFilterType,
        settings: &Settings,
    ) -> Option<(NodeId, String)> {
        if !ty.key_input() {
            return None;
        }
        let id = match settings.get("key_source")? {
            SettingValue::Int(id) => u32::try_from(*id).ok()?,
            _ => return None,
        };
        self.binder.listen_pin(SourceId::from_raw(id))
    }

    /// The live meter of a running bus filter (in the bus's own chain).
    pub(super) fn bus_filter_meter(&self, filter: FilterId) -> Option<&Arc<FilterMeter>> {
        self.mixer.as_ref()?.outs.own(filter)?.meter.as_ref()
    }

    /// The latency of bus filter `filter`'s node in its own bus's chain, in frames.
    pub(super) fn bus_filter_latency_frames(&self, filter: FilterId) -> Option<u64> {
        Some(u64::from(
            self.mixer
                .as_ref()?
                .outs
                .own(filter)?
                .stats
                .latency_frames(),
        ))
    }

    /// Blocks a running bus filter dropped for a wrong format.
    pub(super) fn bus_filter_invalid_inputs(&self, filter: FilterId) -> Option<u64> {
        Some(
            self.mixer
                .as_ref()?
                .outs
                .own(filter)?
                .stats
                .invalid_inputs(),
        )
    }

    /// Sends `values` to every running instance of bus filter `filter` (its bus's and
    /// the taps'); false when none runs.
    pub(super) fn preview_bus_filter(&mut self, filter: FilterId, values: Values) -> bool {
        let Some(m) = self.mixer.as_mut() else {
            return false;
        };
        let mut sent = false;
        for n in m
            .outs
            .outs
            .iter_mut()
            .flat_map(|o| o.chain.iter_mut())
            .filter(|n| n.filter == filter)
        {
            n.sender.send(values);
            sent = true;
        }
        sent
    }

    /// The uncompensated latency of bus `name`'s chain, in ns at the graph rate: the sum
    /// of its running filters' latencies (recording spec, "Bus filter chains"). `None`
    /// for a bus the canvas does not have.
    pub fn bus_latency(&self, name: &str) -> Option<i64> {
        let out = self.own_out(name)?;
        let frames: u64 = self
            .mixer
            .as_ref()
            .map(|m| {
                m.outs.outs[out]
                    .chain
                    .iter()
                    .map(|n| u64::from(n.stats.latency_frames()))
                    .sum()
            })
            .unwrap_or(0);
        let rate = u64::from(self.settings.audio_graph.format.sample_rate.hz()).max(1);
        i64::try_from(frames.saturating_mul(1_000_000_000) / rate).ok()
    }

    /// The out of bus `name`'s own chain (`main` or a bus slot).
    fn own_out(&self, name: &str) -> Option<usize> {
        let bus = self.buses.bus_named(name)?;
        (0..METERED).find(|&i| self.bus_of_out(i) == Some(bus))
    }

    /// How many filter nodes run in bus `name`'s own chain (`main` included), for
    /// tests and the inventory.
    pub fn bus_chain_len(&self, name: &str) -> usize {
        let Some(out) = self.own_out(name) else {
            return 0;
        };
        self.chain_len(out)
    }

    /// How many filter nodes run in device send tap `tap`'s own instance of its bus's
    /// chain, for tests.
    pub fn device_send_chain_len(&self, tap: usize) -> usize {
        self.chain_len(send_out(tap))
    }

    fn chain_len(&self, out: usize) -> usize {
        self.mixer
            .as_ref()
            .and_then(|m| m.outs.outs.get(out))
            .map_or(0, |o| o.chain.len())
    }

    /// The node of `filter` in bus `name`'s own chain, for tests: a filter keeps its
    /// node across reorders.
    pub fn bus_chain_node(&self, name: &str, filter: FilterId) -> Option<NodeId> {
        let out = self.own_out(name)?;
        self.mixer
            .as_ref()?
            .outs
            .outs
            .get(out)?
            .chain
            .iter()
            .find(|n| n.filter == filter)
            .map(|n| n.node)
    }

    /// Whether bus `name`'s own bus out is scheduled now, for tests: a bus nobody reads
    /// has none of its nodes in the plan (`SkipReason::NoSink`, P13). Plans the graph,
    /// so never call it on a hot path.
    pub fn bus_out_scheduled(&self, name: &str) -> bool {
        let Some(out) = self.own_out(name) else {
            return false;
        };
        let Some(node) = self.mixer.as_ref().map(|m| m.outs.outs[out].node) else {
            return false;
        };
        self.graph.plan().order.contains(&node)
    }
}
