//! Filters on audio buses and the master chain in the host (protocol 1.166; recording
//! spec, "Bus filter chains"; ADR-0097 decision 6, ADR-0092 decision 2): who owns a
//! filter, `filter.add` on a bus, and the collection edits the shared filter methods
//! make on either kind of chain.

use std::collections::BTreeMap;

use rbs_api::request::{BusChain, BusList};
use rbs_scene::model::{BusId, Filter, FilterId, Settings, SourceId};
use rbs_scene::{FilterOwner, SceneError, Undo};
use rbs_sources::filter_settings;
use rbs_ui::text::Message;

use super::filters::{self, AnyFilter};
use super::{Host, Refusal};
use crate::edit_history::EditKind;

/// The chain a filter is in: a source's, or a bus's of the main canvas.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Owner {
    /// A source's chain.
    Source(SourceId),
    /// A bus's chain; [`BusId::MAIN`] is the master chain.
    Bus(BusId),
}

impl Owner {
    /// The source, for a source's filter.
    pub(super) fn source(self) -> Option<SourceId> {
        match self {
            Self::Source(s) => Some(s),
            Self::Bus(_) => None,
        }
    }
}

impl Host {
    /// The chain that holds `filter`, and the filter. A bus of another canvas is not
    /// the host's to edit: `NotFound`, as an unknown id.
    pub(super) fn filter_owner(&self, filter: FilterId) -> Result<(Owner, &Filter), Refusal> {
        let missing = || Refusal::NotFound(Message::filter_there_filter(filter.get()));
        let owner = match self.collection.filter_owner(filter) {
            Some(FilterOwner::Source(s)) => Owner::Source(s),
            Some(FilterOwner::Bus(canvas, bus)) if canvas == self.canvas => Owner::Bus(bus),
            _ => return Err(missing()),
        };
        let f = self.collection.any_filter(filter).ok_or_else(missing)?;
        Ok((owner, f))
    }

    /// The name an undo step shows for a chain: the source's or the bus's.
    pub(super) fn owner_name(&self, owner: Owner) -> Result<String, Refusal> {
        match owner {
            Owner::Source(s) => self
                .collection
                .source(s)
                .map(|s| s.name.clone())
                .ok_or_else(|| Refusal::NotFound(Message::attribute_there_source(s.get()))),
            Owner::Bus(b) => self
                .collection
                .bus_name(self.canvas, b)
                .map(str::to_owned)
                .ok_or_else(|| Refusal::NotFound(Message::filter_there_bus(b.get().to_string()))),
        }
    }

    /// The filters of `owner`'s chain, in order (empty for one that is gone).
    pub(super) fn owner_chain(&self, owner: Owner) -> Vec<Filter> {
        match owner {
            Owner::Source(s) => self
                .collection
                .source(s)
                .map(|s| s.filters.clone())
                .unwrap_or_default(),
            Owner::Bus(b) => self
                .collection
                .bus_filters(self.canvas, b)
                .map(<[Filter]>::to_vec)
                .unwrap_or_default(),
        }
    }

    /// Runs the source or bus form of one collection edit and records its undo step
    /// under the chain's name.
    pub(super) fn edit_chain(
        &mut self,
        owner: Owner,
        source: impl FnOnce(&mut rbs_scene::SceneCollection, SourceId) -> Result<Undo, SceneError>,
        bus: impl FnOnce(&mut rbs_scene::SceneCollection, BusId) -> Result<Undo, SceneError>,
    ) -> Result<(), Refusal> {
        let name = self.owner_name(owner)?;
        let undo = match owner {
            Owner::Source(s) => source(&mut self.collection, s),
            Owner::Bus(b) => bus(&mut self.collection, b),
        }
        .map_err(|e| Refusal::of(&e))?;
        self.edits
            .history
            .record(EditKind::Filter, &name, 0, vec![undo]);
        Ok(())
    }

    /// `filter.add` with `bus`: an enabled audio filter at the end of the chain of a bus
    /// of the main canvas, by name (`main`: the master chain). One undo step.
    pub(super) fn add_bus_filter(
        &mut self,
        bus: &str,
        type_id: &str,
        settings: &BTreeMap<String, serde_json::Value>,
    ) -> Result<FilterId, Refusal> {
        let name = bus.trim();
        let id = self
            .collection
            .bus_by_name(self.canvas, name)
            .ok_or_else(|| Refusal::NotFound(Message::filter_there_bus(format!("{name:?}"))))?;
        let ty = AnyFilter::find(type_id).ok_or_else(|| {
            Refusal::Invalid(Message::filter_there_filter_type(format!("{type_id:?}")))
        })?;
        if !ty.is_audio() {
            return Err(Refusal::Invalid(Message::filter_bus_video_filter(
                ty.name(),
            )));
        }
        let values = filters::values_of(ty, settings)?;
        self.check_key_sources(None, &ty, &values)?;
        let (filter, undo) = self
            .collection
            .add_bus_filter(self.canvas, id, ty.type_id(), filter_settings(&ty, &values))
            .map_err(|e| Refusal::of(&e))?;
        self.edits
            .history
            .record(EditKind::Filter, name, 0, vec![undo]);
        Ok(filter)
    }

    /// Sets a live toggle of a filter in either kind of chain; the record is dropped
    /// (a live value is no undo step, ADR-0202 decision 5).
    pub(super) fn set_live_in(
        &mut self,
        owner: Owner,
        filter: FilterId,
        key: &str,
        value: bool,
    ) -> Result<(), Refusal> {
        let canvas = self.canvas;
        match owner {
            Owner::Source(s) => self.collection.set_filter_live(s, filter, key, value),
            Owner::Bus(b) => self
                .collection
                .set_bus_filter_live(canvas, b, filter, key, value),
        }
        .map(|_| ())
        .map_err(|e| Refusal::of(&e))
    }

    /// Writes `settings` to a filter in either kind of chain (one undo step).
    pub(super) fn set_settings_in(
        &mut self,
        owner: Owner,
        filter: FilterId,
        settings: Settings,
    ) -> Result<(), Refusal> {
        let canvas = self.canvas;
        self.edit_chain(
            owner,
            |c, s| c.set_filter_settings(s, filter, settings.clone()),
            |c, b| c.set_bus_filter_settings(canvas, b, filter, settings.clone()),
        )
    }

    /// The chain of `bus` as `bus.list` shows it: its filters, and its latency while
    /// the studio runs it.
    fn bus_chain(&self, bus: BusId) -> BusChain {
        let chain = self.collection.bus_filters(self.canvas, bus).unwrap_or(&[]);
        let rows = filters::rows_of(
            chain,
            |f| self.studio.audio_filter_meter(f).cloned(),
            |f| self.studio.audio_filter_latency_ns(f),
        );
        let latency_ns: i64 = rows.iter().map(|r| r.latency_ns).sum();
        BusChain {
            filters: rows.iter().map(filters::api_row).collect(),
            latency_ms: (latency_ns > 0).then(|| latency_ns as f64 / 1_000_000.0),
        }
    }

    /// Every chain as the window shows it: `main` first, then each track (renames show
    /// at once: a rename changes no chain but is sent with the tracks).
    pub(super) fn bus_chain_views(&self) -> Vec<super::buses::BusChainView> {
        let latency = |f| self.studio.audio_filter_latency_ns(f);
        let main = rbs_scene::model::MAIN_BUS_NAME;
        std::iter::once((BusId::MAIN, main))
            .chain(
                self.collection
                    .buses(self.canvas)
                    .unwrap_or(&[])
                    .iter()
                    .map(|b| (b.id, b.name.as_str())),
            )
            .map(|(id, name)| super::buses::BusChainView {
                name: name.to_owned(),
                filters: filters::rows_of(
                    self.collection.bus_filters(self.canvas, id).unwrap_or(&[]),
                    |_| None,
                    latency,
                ),
            })
            .collect()
    }

    /// Adds every bus's chain, and `main`'s, to `list` (protocol 1.166).
    pub(super) fn add_bus_chains(&self, list: &mut BusList) {
        let buses = self.collection.buses(self.canvas).unwrap_or(&[]);
        for (row, bus) in list.buses.iter_mut().zip(buses) {
            row.chain = self.bus_chain(bus.id);
        }
        let main = self.bus_chain(BusId::MAIN);
        list.main = (!main.filters.is_empty()).then_some(main);
    }
}
