//! One running source per camera (a type with `one_source_per_target`): a second
//! source of the same device rests instead of taking the device from the first.
//!
//! A camera takes one client at a time on Windows (its adapter declares
//! `capture.one_session`; macOS cameras do not and are left alone): a second open preempts the first,
//! whose node fails as busy, is restarted (ADR-0024) and preempts the second in turn,
//! so both pictures flicker. ADR-0133 decision 3 already says one of the two shows as
//! unavailable; this keeps that one closed instead of retrying. Which source runs:
//! the one drawn in the program scene, else the one already running, else the lowest
//! id. The others are put in standby in the collection the studio runs (never in the
//! stored one), so the binder never opens them, and their rows say which source has
//! the device (asked again there: the holder is then running, so the answer is the
//! same). A collection with no two sources of one device costs one pass over its
//! sources per apply and per source list on the control thread, and no copy.

use std::collections::{BTreeMap, BTreeSet};

use super::*;

impl Host {
    /// [`rbs_sources::exclusive_device_of`] where the source's capture adapter says a
    /// camera serves one session at a time (`capture.one_session`, Media Foundation);
    /// `None` where several sessions share a camera (AVFoundation), so two sources of
    /// one camera both run there, as before this rule.
    pub(super) fn exclusive_device_of(
        &self,
        type_id: &NodeTypeId,
        settings: &rbs_scene::model::Settings,
    ) -> Option<String> {
        let device = rbs_sources::exclusive_device_of(type_id, settings)?;
        let (option, camera) = (
            &rbs_capture::caps::ONE_SESSION,
            rbs_capture::TargetKind::Camera,
        );
        let sources = &self.adapters.sources;
        let one_session = match settings.get(rbs_sources::types::keys::ADAPTER) {
            Some(rbs_scene::model::SettingValue::Text(a)) if !a.is_empty() => {
                sources.capture_option(&rbs_core::registry::AdapterId::new(a), option, camera)
            }
            // No adapter named: it runs on whichever adapter lists the target.
            _ => sources.any_capture_option(option, camera),
        };
        one_session.then_some(device)
    }

    /// The sources that rest because another source holds their device, each with the
    /// source that holds it. Empty when no device has two active, placed sources.
    pub(super) fn resting_duplicates(&self) -> BTreeMap<SourceId, SourceId> {
        let mut by_device: BTreeMap<String, Vec<SourceId>> = BTreeMap::new();
        for s in self.collection.sources() {
            if s.standby() {
                continue;
            }
            if let Some(device) = self.exclusive_device_of(&s.type_id, &s.settings) {
                by_device.entry(device).or_default().push(s.id);
            }
        }
        by_device.retain(|_, ids| ids.len() > 1);
        if by_device.is_empty() {
            return BTreeMap::new();
        }
        let shown = self
            .collection
            .canvas(self.canvas)
            .and_then(|c| c.program)
            .and_then(|scene| self.collection.visible_sources(self.canvas, scene).ok())
            .unwrap_or_default();
        let running: BTreeSet<SourceId> = self.studio.sources().iter().map(|s| s.source).collect();
        let mut resting = BTreeMap::new();
        for ids in by_device.into_values() {
            // A source placed nowhere never runs, so it holds nothing.
            let placed: Vec<SourceId> = ids
                .into_iter()
                .filter(|id| !self.collection.placements_of(*id).is_empty())
                .collect();
            let Some(&holder) = placed
                .iter()
                .find(|id| shown.contains(id))
                .or_else(|| placed.iter().find(|id| running.contains(id)))
                .or_else(|| placed.iter().min())
            else {
                continue;
            };
            for id in placed {
                if id != holder {
                    resting.insert(id, holder);
                }
            }
        }
        resting
    }

    /// The collection the studio runs with every source of `resting` in standby: a
    /// copy of `run` (or of the stored collection when `run` is `None`). `run` itself
    /// when nothing rests, so the common case copies nothing.
    pub(super) fn with_resting(
        &self,
        run: Option<SceneCollection>,
        resting: &BTreeMap<SourceId, SourceId>,
    ) -> Option<SceneCollection> {
        if resting.is_empty() {
            return run;
        }
        let mut copy = run.unwrap_or_else(|| self.collection.clone());
        for id in resting.keys() {
            let Some(source) = copy.source(*id) else {
                continue;
            };
            let settings = source.settings.clone();
            let mut hints = source.hints.clone();
            hints.insert(rbs_scene::STANDBY_HINT.to_owned(), "1".to_owned());
            // The copy is never stored and its undo record is dropped. The source
            // exists, so the write cannot fail.
            let _ = copy.set_source_settings_and_hints(*id, settings, hints);
        }
        Some(copy)
    }
}
