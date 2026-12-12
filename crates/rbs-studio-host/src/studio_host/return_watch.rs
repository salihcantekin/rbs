//! An application source comes back by itself when its application starts again
//! (ADR-0212 decision 9, owner D5).
//!
//! The host holds a [`rbs_capture::ReturnWatch`] only while an application source the
//! studio runs (placed, P13) is not running because its target is gone: the
//! `TargetGone` fault, or no typed cause while the capture node retries after
//! `TargetLost` ("Retrying…"). A refused permission or a busy device holds none. The
//! watch fires once while the app keeps running, so a source that still fails (its
//! display is gone) is reloaded once, not in a loop. The
//! adapter's wake only posts [`Msg::AppReturned`]; this thread then runs the same
//! Reload as the Sources list for the source and its audio companion (ADR-0096).

use super::*;

/// The return watches held now, by source.
#[derive(Default)]
pub(super) struct ReturnWatches {
    held: HashMap<SourceId, Held>,
}

struct Held {
    adapter: String,
    target: String,
    _watch: rbs_capture::ReturnWatch,
}

impl Host {
    /// The application sources the studio runs that wait for their app: source,
    /// adapter and target.
    fn gone_applications(&self) -> Vec<(SourceId, String, String)> {
        let kind = SourceKind::Application.type_id();
        self.studio
            .sources()
            .into_iter()
            .filter(|st| {
                st.failed.is_some() && matches!(st.fault, None | Some(SourceFault::TargetGone))
            })
            .filter(|st| {
                self.collection
                    .source(st.source)
                    .is_some_and(|s| s.type_id == kind)
            })
            .map(|st| (st.source, st.adapter.as_str().to_owned(), st.target))
            .collect()
    }

    /// Holds a watch for each application source whose app is gone and drops the
    /// others. Runs when the Sources list's rows change, which a status change does.
    pub(super) fn sync_return_watches(&mut self) {
        let gone = self.gone_applications();
        let watches = &mut self.pickers.returns;
        watches.held.retain(|id, held| {
            gone.iter()
                .any(|(g, a, t)| g == id && *a == held.adapter && *t == held.target)
        });
        for (id, adapter, target) in gone {
            if watches.held.contains_key(&id) {
                continue;
            }
            let Some(factory) = self.adapters.sources.capture_factory(
                &SourceKind::Application.type_id(),
                &rbs_core::registry::AdapterId::new(adapter.clone()),
            ) else {
                continue;
            };
            let inbox = Weak::clone(&self.inbox);
            let wake: rbs_capture::ReturnWake = Arc::new(move || {
                if let Some(tx) = inbox.upgrade() {
                    let _ = tx.send(Msg::AppReturned(id));
                }
            });
            // An adapter without the event leaves the source to manual Reload.
            if let Ok(watch) =
                factory.watch_return(&rbs_capture::TargetId::new(target.clone()), wake)
            {
                watches.held.insert(
                    id,
                    Held {
                        adapter,
                        target,
                        _watch: watch,
                    },
                );
            }
        }
    }

    /// The application of source `id` started again: reloads the source and its audio
    /// companion while the source still waits for it.
    pub(super) fn app_returned(&mut self, id: SourceId, notify: &dyn Fn(Update)) {
        if !self.gone_applications().iter().any(|(g, ..)| *g == id) {
            return;
        }
        let companions: Vec<SourceId> = self
            .collection
            .sources()
            .filter(|s| s.companion_of() == Some(id))
            .map(|s| s.id)
            .collect();
        let _ = self.reload_source(id);
        for companion in companions {
            let _ = self.reload_source(companion);
        }
        self.apply(notify);
    }
}
