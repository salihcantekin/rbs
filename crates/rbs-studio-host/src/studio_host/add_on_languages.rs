//! Language packs on the control thread (ADR-0273 decision 10, add-ons spec "Language
//! packs"): `addon.check`, the language entries of `addon.list` and their install,
//! update, clean and remove.
//!
//! Nothing runs until a call asks (P13): the list is fetched only by `addon.check`, on a
//! thread of its own that ends with the fetch, and the disk is read only when
//! `addon.list` or a language call asks.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use rbs_add_ons::language::{self, LANGUAGE_PREFIX, LanguageIndex, LanguagePack};
use rbs_add_ons::{AddOnId, AddOns, FailReason, InstallControl, InstallError, Status, Version};
use rbs_api::event::{EventPayload, StateKey, Topic};
use rbs_api::types as api;
use rbs_api::{ApiError, ErrorKind};

use super::add_ons::{AddOnMsg, AddOnsHost, Run, api_status, busy, refused};
use super::{Host, Msg, Update};
use crate::add_ons::{
    LANGUAGE_BASE, LANGUAGE_HOST, LANGUAGE_LIST_PATH, LanguageFile, shipped_languages,
};

/// Where the language list is in this run.
#[derive(Debug, Clone, Default)]
pub(super) enum ListState {
    /// Not fetched yet.
    #[default]
    NotFetched,
    /// `addon.check` runs.
    Fetching,
    /// Fetched.
    Fetched,
    /// The last fetch failed (a list fetched before it is kept).
    Failed(FailReason),
}

/// What the studio knows about languages in this run.
#[derive(Debug, Default)]
pub(super) struct Languages {
    /// The list fetched in this run.
    list: Option<LanguageIndex>,
    state: ListState,
    /// Language ids in the order they first appeared in this run. Entry `i` has the
    /// place (state key object) `catalog.len() + i`, never reused in the run.
    pub(super) ids: Vec<AddOnId>,
}

/// One language as the disk and the list show it.
struct View<'a> {
    pack: Option<rbs_add_ons::InstalledLanguage>,
    shipped: Option<LanguageFile>,
    listed: Option<&'a LanguagePack>,
}

impl View<'_> {
    /// The installed version: the higher of the pack's and the shipped file's.
    fn installed(&self) -> Option<Version> {
        let pack = self.pack.as_ref().map(|p| p.version.clone());
        let shipped = self.shipped.as_ref().and_then(|s| s.version.clone());
        pack.into_iter().chain(shipped).max()
    }

    fn is_known(&self) -> bool {
        self.pack.is_some() || self.shipped.is_some() || self.listed.is_some()
    }
}

/// True when this build can read the language of `id` (ADR-0273 decision 3: a
/// language missing from the `rbs-ui` plural and separator table is refused). A list
/// newer than this build may name one; it is listed with `available: false`.
fn has_rules(id: &AddOnId) -> bool {
    rbs_ui::text::po::language_rules(id.as_str().trim_start_matches(LANGUAGE_PREFIX)).is_some()
}

fn hosts() -> Vec<String> {
    vec![LANGUAGE_HOST.to_owned()]
}

fn invalid(reason: &str, message: String) -> ApiError {
    let mut data = serde_json::Map::new();
    data.insert("reason".into(), reason.into());
    ApiError::with_data(ErrorKind::InvalidParams, message, data)
}

impl AddOnsHost {
    fn lang_store(&self) -> Option<AddOns> {
        self.setup
            .as_ref()
            .map(|s| AddOns::new(s.root.clone(), Arc::clone(&s.fs)))
    }

    /// The shipped files, read when asked (a cold path: `addon.list` and the language
    /// calls).
    pub(super) fn shipped(&self) -> Vec<LanguageFile> {
        self.setup
            .as_ref()
            .and_then(|s| {
                let dir = s.shipped_languages.as_deref()?;
                Some(shipped_languages(s.fs.as_ref(), dir))
            })
            .unwrap_or_default()
    }

    fn view(&self, id: &AddOnId, shipped: &[LanguageFile]) -> View<'_> {
        View {
            pack: self.lang_store().and_then(|s| s.installed_language(id)),
            shipped: shipped
                .iter()
                .find(|f| language::language_id(&f.tag).is_ok_and(|i| i == *id))
                .cloned(),
            listed: self.languages.list.as_ref().and_then(|l| l.get(id)),
        }
    }

    /// Gives every language on disk, shipped or listed a place, in id order for those
    /// new in this run. Returns the shipped files it read.
    pub(super) fn refresh_language_places(&mut self) -> Vec<LanguageFile> {
        let shipped = self.shipped();
        let mut found: Vec<AddOnId> = shipped
            .iter()
            .filter_map(|f| language::language_id(&f.tag).ok())
            .collect();
        if let Some(store) = self.lang_store() {
            found.extend(store.ids_on_disk(LANGUAGE_PREFIX));
        }
        if let Some(list) = &self.languages.list {
            found.extend(list.languages.iter().map(|l| l.id.clone()));
        }
        found.sort();
        found.dedup();
        for id in found {
            if !self.languages.ids.contains(&id) {
                self.languages.ids.push(id);
                self.runs.push(None);
                self.failed.push(None);
            }
        }
        shipped
    }

    /// The place of the language `i` of [`Languages::ids`].
    pub(super) fn language_place(&self, i: usize) -> usize {
        self.catalog.len() + i
    }

    pub(super) fn language_index(&self, id: &str) -> Option<usize> {
        self.languages
            .ids
            .iter()
            .position(|l| l.as_str() == id)
            .map(|i| self.language_place(i))
    }

    pub(super) fn language_status(&self, place: usize, shipped: &[LanguageFile]) -> Status {
        if let Some(run) = &self.runs[place] {
            return run.shown.clone();
        }
        if let Some(reason) = self.failed[place] {
            return Status::Failed { reason };
        }
        let id = &self.languages.ids[place - self.catalog.len()];
        let view = self.view(id, shipped);
        match (view.installed(), view.listed) {
            (None, _) => Status::NotInstalled,
            (Some(have), Some(listed)) if listed.version > have => Status::UpdateAvailable {
                installed: have.as_str().to_owned(),
                available: listed.version.as_str().to_owned(),
            },
            (Some(have), _) => Status::Installed {
                version: have.as_str().to_owned(),
            },
        }
    }

    /// The `addon.list` entry of the language at `place`; `None` when it is no longer
    /// installed, shipped or listed (a removed pack that the list does not name).
    pub(super) fn language_info(
        &self,
        place: usize,
        shipped: &[LanguageFile],
    ) -> Option<api::AddOnInfo> {
        let id = &self.languages.ids[place - self.catalog.len()];
        let view = self.view(id, shipped);
        if !view.is_known() && self.runs[place].is_none() {
            return None;
        }
        let name = view
            .listed
            .map(|l| l.name.clone())
            .or_else(|| view.pack.as_ref().map(|p| p.name.clone()))
            .or_else(|| view.shipped.as_ref().and_then(|s| s.name.clone()))
            .unwrap_or_else(|| id.as_str().trim_start_matches(LANGUAGE_PREFIX).to_owned());
        let version = view
            .listed
            .map(|l| l.version.clone())
            .or_else(|| view.installed())
            .map_or_else(String::new, |v| v.as_str().to_owned());
        Some(api::AddOnInfo {
            available: has_rules(id),
            id: id.as_str().to_owned(),
            kind: "language".into(),
            name,
            summary: String::new(),
            version,
            size: view.listed.map(|l| l.size),
            unpacked_size: view.listed.map(|l| l.size),
            status: api_status(&self.language_status(place, shipped)),
        })
    }

    pub(super) fn language_list_state(&self) -> api::LanguageListState {
        match &self.languages.state {
            ListState::NotFetched => api::LanguageListState::NotFetched,
            ListState::Fetching => api::LanguageListState::Fetching,
            ListState::Fetched => api::LanguageListState::Fetched {
                languages: self
                    .languages
                    .list
                    .as_ref()
                    .map_or(0, |l| u32::try_from(l.languages.len()).unwrap_or(u32::MAX)),
            },
            ListState::Failed(reason) => api::LanguageListState::Failed {
                reason: match api_status(&Status::Failed { reason: *reason }) {
                    api::AddOnStatus::Failed { reason } => reason,
                    _ => api::AddOnFailReason::Other,
                },
            },
        }
    }

    /// The cleans of language updates the app quit before: one listing of the root at
    /// start, and a thread only when one has a note.
    pub(super) fn finish_language_updates(&self) {
        let Some(store) = self.lang_store() else {
            return;
        };
        let pending: Vec<AddOnId> = store
            .ids_on_disk(LANGUAGE_PREFIX)
            .into_iter()
            .filter(|id| store.clean_pending_id(id))
            .collect();
        if pending.is_empty() {
            return;
        }
        let spawned = std::thread::Builder::new()
            .name("rbs-add-on-clean".into())
            .spawn(move || {
                for id in pending {
                    if let Err(e) = store.finish_language_update(&id) {
                        rbs_core::warn!(
                            rbs_core::log::Area::AddOns,
                            "cleaning old versions of {id} failed: {e}"
                        );
                    }
                }
            });
        if let Err(e) = spawned {
            rbs_core::warn!(
                rbs_core::log::Area::AddOns,
                "cannot start the clean of a language update: {e}"
            );
        }
    }
}

/// Sends the check's result when the check thread ends, also when it unwinds, so the
/// list never stays `fetching` for the rest of the run.
struct CheckReply {
    inbox: std::sync::Weak<super::control_out::ControlOut>,
    result: Option<Result<LanguageIndex, InstallError>>,
}

impl Drop for CheckReply {
    fn drop(&mut self) {
        let result = self
            .result
            .take()
            .unwrap_or_else(|| Err(InstallError::Network("the check ended early".into())));
        if let Some(tx) = self.inbox.upgrade() {
            let _ = tx.send(Msg::AddOn {
                index: usize::MAX,
                msg: AddOnMsg::Checked(result),
            });
        }
    }
}

impl Host {
    fn publish_checked(&mut self, notify: &dyn Fn(Update)) {
        let checked = api::AddOnChecked {
            language_list: self.add_ons.language_list_state(),
        };
        notify(Update::AddOnChecked(checked.clone()));
        self.events
            .changed(StateKey::topic(Topic::AddonChecked), || {
                EventPayload::AddonChecked(checked)
            });
    }

    /// `addon.check`: fetches the language list on a thread and answers at once; the
    /// end arrives on `addon.checked` and each language's `addon.changed`.
    pub(super) fn addon_check(&mut self, notify: &dyn Fn(Update)) -> Result<(), ApiError> {
        if matches!(self.add_ons.languages.state, ListState::Fetching) {
            return Err(busy("the language list is being fetched"));
        }
        let Some(setup) = self.add_ons.setup.clone() else {
            return Err(ApiError::new(
                ErrorKind::Failed,
                "this computer has no folder for add-ons",
            ));
        };
        let reply = CheckReply {
            inbox: self.inbox.clone(),
            result: None,
        };
        std::thread::Builder::new()
            .name("rbs-add-on-check".into())
            .spawn(move || {
                // The whole guard moves here, so its drop sends from this thread.
                let mut reply = reply;
                let url = format!("{LANGUAGE_BASE}/{LANGUAGE_LIST_PATH}");
                reply.result = Some(language::fetch_index(setup.fetch.as_ref(), &url, &hosts()));
            })
            .map_err(|e| {
                ApiError::new(ErrorKind::Failed, format!("cannot start the check: {e}"))
            })?;
        self.add_ons.languages.state = ListState::Fetching;
        self.publish_checked(notify);
        Ok(())
    }

    /// The check's thread ended.
    pub(super) fn addon_checked(
        &mut self,
        result: Result<LanguageIndex, InstallError>,
        notify: &dyn Fn(Update),
    ) {
        match result {
            Ok(list) => {
                for line in &list.skipped {
                    rbs_core::warn!(
                        rbs_core::log::Area::AddOns,
                        "a language list entry was skipped: {line}"
                    );
                }
                self.add_ons.languages.list = Some(list);
                self.add_ons.languages.state = ListState::Fetched;
            }
            Err(e) => {
                rbs_core::warn!(
                    rbs_core::log::Area::AddOns,
                    "fetching the language list failed: {e}"
                );
                self.add_ons.languages.state =
                    ListState::Failed(e.fail_reason().unwrap_or(FailReason::Network));
            }
        }
        let shipped = self.add_ons.refresh_language_places();
        for i in 0..self.add_ons.languages.ids.len() {
            let place = self.add_ons.language_place(i);
            self.publish_language(place, &shipped, notify);
        }
        self.publish_checked(notify);
    }

    /// Publishes `addon.changed` for the language at `place`.
    pub(super) fn publish_language(
        &mut self,
        place: usize,
        shipped: &[LanguageFile],
        notify: &dyn Fn(Update),
    ) {
        // A place that is no longer installed, shipped or listed reports `not_installed`
        // once, so a client never keeps a stale state (it then leaves `addon.list`).
        let changed = match self.add_ons.language_info(place, shipped) {
            Some(info) => api::AddOnChanged {
                id: info.id,
                status: info.status,
            },
            None => api::AddOnChanged {
                id: self.add_ons.languages.ids[place - self.add_ons.catalog.len()]
                    .as_str()
                    .to_owned(),
                status: api::AddOnStatus::NotInstalled,
            },
        };
        let key = StateKey {
            topic: Topic::AddonChanged,
            object: u32::try_from(place).ok(),
        };
        notify(Update::AddOnChanged(changed.clone()));
        self.events
            .changed(key, || EventPayload::AddonChanged(changed));
    }

    /// The language entries of `addon.list`, after the catalog's, sorted by id.
    pub(super) fn language_infos(&mut self) -> Vec<api::AddOnInfo> {
        let shipped = self.add_ons.refresh_language_places();
        let mut infos: Vec<api::AddOnInfo> = (0..self.add_ons.languages.ids.len())
            .filter_map(|i| {
                let place = self.add_ons.language_place(i);
                self.add_ons.language_info(place, &shipped)
            })
            .collect();
        infos.sort_by(|a, b| a.id.cmp(&b.id));
        infos
    }

    /// `addon.install` and `addon.update` of a language pack.
    pub(super) fn language_install(
        &mut self,
        place: usize,
        update: bool,
        notify: &dyn Fn(Update),
    ) -> Result<(), ApiError> {
        let id = self.add_ons.languages.ids[place - self.add_ons.catalog.len()].clone();
        let Some(list) = &self.add_ons.languages.list else {
            return Err(invalid(
                "list_not_fetched",
                "check for languages first: the language list was not fetched".into(),
            ));
        };
        let Some(pack) = list.get(&id).cloned() else {
            return Err(ApiError::new(
                ErrorKind::NotFound,
                format!("the language list has no `{id}`"),
            ));
        };
        if !has_rules(&id) {
            return Err(invalid(
                "not_available",
                format!("this version of RBS cannot show `{id}`"),
            ));
        }
        if update {
            let shipped = self.add_ons.shipped();
            if self
                .add_ons
                .view(&id, &shipped)
                .installed()
                .is_some_and(|have| have >= pack.version)
            {
                return Err(ApiError::new(
                    ErrorKind::Conflict,
                    format!("`{id}` is already at the listed version or newer"),
                ));
            }
        }
        if self.add_ons.runs[place].is_some() {
            return Err(busy("this add-on is already being installed"));
        }
        let (Some(setup), Some(store)) = (self.add_ons.setup.clone(), self.add_ons.lang_store())
        else {
            return Err(ApiError::new(
                ErrorKind::Failed,
                "this computer has no folder for add-ons",
            ));
        };
        if update && let Err(e) = store.mark_clean_pending_id(&id) {
            rbs_core::warn!(
                rbs_core::log::Area::AddOns,
                "the update of {id} cannot note its clean: {e}"
            );
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let thread_cancel = Arc::clone(&cancel);
        let inbox = self.inbox.clone();
        let total = pack.size;
        std::thread::Builder::new()
            .name("rbs-add-on-install".into())
            .spawn(move || {
                let post = |msg| {
                    if let Some(tx) = inbox.upgrade() {
                        let _ = tx.send(Msg::AddOn { index: place, msg });
                    }
                };
                let mut progress = |s: Status| post(AddOnMsg::Progress(s));
                let tag = pack.tag.clone();
                let check = move |bytes: &[u8]| {
                    rbs_ui::text::Translation::from_bytes(&tag, bytes)
                        .map(drop)
                        .map_err(|e| e.to_string())
                };
                let result = store
                    .install_language(
                        &pack,
                        &pack.url(LANGUAGE_BASE),
                        &hosts(),
                        setup.fetch.as_ref(),
                        &check,
                        InstallControl {
                            cancel: &thread_cancel,
                            clock: setup.clock.as_ref(),
                            progress: &mut progress,
                        },
                    )
                    .map(|_| ());
                post(AddOnMsg::LanguageDone(result));
            })
            .map_err(|e| {
                ApiError::new(ErrorKind::Failed, format!("cannot start the install: {e}"))
            })?;
        self.add_ons.failed[place] = None;
        self.add_ons.runs[place] = Some(Run {
            cancel,
            shown: Status::Downloading { bytes: 0, total },
            clean_after: update,
        });
        let shipped = self.add_ons.shipped();
        self.publish_language(place, &shipped, notify);
        Ok(())
    }

    /// The install thread of the language at `place` ended.
    pub(super) fn language_done(
        &mut self,
        place: usize,
        result: Result<(), InstallError>,
        notify: &dyn Fn(Update),
    ) {
        let Some(run) = self.add_ons.runs.get_mut(place).and_then(Option::take) else {
            return;
        };
        let id = self.add_ons.languages.ids[place - self.add_ons.catalog.len()].clone();
        if run.clean_after
            && let Some(store) = self.add_ons.lang_store()
            && let Err(e) = store.finish_language_update(&id)
        {
            rbs_core::warn!(
                rbs_core::log::Area::AddOns,
                "cleaning old versions of {id} failed: {e}"
            );
        }
        match result {
            Ok(()) => self.add_ons.failed[place] = None,
            Err(e) => {
                if let Some(reason) = e.fail_reason() {
                    rbs_core::error!(rbs_core::log::Area::AddOns, "installing {id} failed: {e}");
                    self.add_ons.failed[place] = Some(reason);
                }
            }
        }
        let shipped = self.add_ons.shipped();
        self.publish_language(place, &shipped, notify);
    }

    /// `addon.clean` of a language pack: keeps the highest version and the one before.
    pub(super) fn language_clean(
        &mut self,
        place: usize,
        notify: &dyn Fn(Update),
    ) -> Result<(), ApiError> {
        if self.add_ons.runs[place].is_some() {
            return Err(busy("this add-on is being installed"));
        }
        let id = self.add_ons.languages.ids[place - self.add_ons.catalog.len()].clone();
        if let Some(store) = self.add_ons.lang_store() {
            store.clean_language(&id).map_err(|e| refused(&e))?;
        }
        let shipped = self.add_ons.shipped();
        self.publish_language(place, &shipped, notify);
        Ok(())
    }

    /// `addon.remove` of a language pack. The shipped file is never touched: with no
    /// pack, a shipped language is `invalid_params` with reason `shipped`.
    pub(super) fn language_remove(
        &mut self,
        place: usize,
        notify: &dyn Fn(Update),
    ) -> Result<(), ApiError> {
        if self.add_ons.runs[place].is_some() {
            return Err(busy("this add-on is being installed"));
        }
        let id = self.add_ons.languages.ids[place - self.add_ons.catalog.len()].clone();
        let shipped = self.add_ons.shipped();
        let view = self.add_ons.view(&id, &shipped);
        if view.pack.is_none() && view.shipped.is_some() {
            return Err(invalid(
                "shipped",
                format!("`{id}` ships with RBS; only a downloaded pack can be removed"),
            ));
        }
        if let Some(store) = self.add_ons.lang_store() {
            store.remove_id(&id).map_err(|e| refused(&e))?;
        }
        self.add_ons.failed[place] = None;
        self.publish_language(place, &shipped, notify);
        Ok(())
    }
}
