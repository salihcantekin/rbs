//! Level taps for sources that a sound-level rule listens to while they are not in the
//! program mix (ADR-0231). One [`LevelTapNode`] per such source, linked from the
//! producer the mixer would hear, recording into the source's own `LevelMeter`.
//! Nothing here exists while no rule listens: the set is empty and so is the map.

use super::*;

/// A tap in the studio's graph and the producer node it listens to.
#[derive(Debug, Clone, Copy)]
pub(super) struct LevelTap {
    node: NodeId,
    producer: NodeId,
}

impl Studio {
    /// Sets the sources sound-level rules listen to (ADR-0231 decision 1). A listened
    /// source is kept Active and warm by the binder and, while it is not heard in the
    /// program mix, measured by a level tap. Takes effect at the next
    /// [`Studio::update`]; a repeat of the current set changes nothing and returns
    /// false.
    pub fn set_listened(&mut self, listened: BTreeSet<SourceId>) -> bool {
        if self.listened == listened {
            return false;
        }
        self.listened = listened;
        self.binder.set_listened(self.binder_listened());
        true
    }

    /// The meters of the listened sources that have a tap, for `audio.levels` and
    /// automation (ADR-0231 decision 3). Empty while nothing is listened to.
    pub fn listened_meters(&self) -> Vec<(SourceId, Arc<LevelMeter>)> {
        self.taps
            .keys()
            .filter_map(|id| self.meters.get(id).map(|m| (*id, Arc::clone(m))))
            .collect()
    }

    /// The listened sources that have a tap now, in id order. Borrowed, so a host can
    /// put the tap set into its change check every round without allocating: a tap
    /// often comes back a few rounds after the scene change that removed it (when the
    /// transition ends), with nothing else changed.
    pub fn tapped_sources(&self) -> impl Iterator<Item = SourceId> + '_ {
        self.taps.keys().copied()
    }

    /// Adds, relinks and removes taps in the studio's graph to match the listened set
    /// (decision 7), before the plan is made so the sound is scheduled and the meter
    /// exists. True when a tap came or went. A source heard by the program mixer has
    /// none: the mixer's strip is the only writer of its meter.
    pub(super) fn sync_taps(&mut self, report: Option<&BindReport>) -> Result<bool, RecordError> {
        if self.listened.is_empty() && self.taps.is_empty() {
            return Ok(false);
        }
        let heard: BTreeSet<SourceId> = report
            .and_then(|r| r.mixers.get(&self.settings.canvas))
            .or(self.bound_mixer.as_ref())
            .map(|m| m.inputs.iter().map(|i| i.source).collect())
            .unwrap_or_default();
        let partition = self.settings.partitions.audio;
        let mut changed = false;
        // Taps that are no longer wanted or whose producer moved.
        let stale: Vec<SourceId> = self
            .taps
            .iter()
            .filter(|(id, tap)| {
                let wanted = self.listened.contains(id)
                    && !heard.contains(id)
                    && self.collection.source(**id).is_some_and(|s| !s.standby());
                let producer = self.binder.listen_pin(**id).map(|(node, _)| node);
                !wanted || producer != Some(tap.producer)
            })
            .map(|(id, _)| *id)
            .collect();
        for id in stale {
            if let Some(tap) = self.taps.remove(&id) {
                rbs_core::debug!(
                    rbs_core::log::Area::Audio,
                    "level tap of source {} removed",
                    id.get()
                );
                let _ = self.graph.set_state(tap.node, Lifecycle::Standby);
                let _ = self.graph.remove_node(tap.node);
                self.pending_takes.push((
                    Added {
                        node: tap.node,
                        partition,
                        gpu: false,
                    },
                    None,
                ));
                changed = true;
            }
        }
        for id in self.listened.clone() {
            if self.taps.contains_key(&id)
                || heard.contains(&id)
                || self.collection.source(id).is_none_or(|s| s.standby())
            {
                continue;
            }
            let Some((producer, pin)) = self.binder.listen_pin(id) else {
                continue;
            };
            let meter = meters::for_source(&mut self.meters, id, &self.settings.audio_graph);
            let tap = LevelTapNode::new(meter);
            let node = add_active(&mut self.graph, Node::<()>::descriptor(&tap), partition)?;
            self.graph.connect(producer, &pin, node, "in")?;
            self.engine.adopt::<()>(partition, node, Box::new(tap))?;
            self.taps.insert(id, LevelTap { node, producer });
            rbs_core::debug!(
                rbs_core::log::Area::Audio,
                "level tap of source {} added",
                id.get()
            );
            changed = true;
        }
        Ok(changed)
    }
}
