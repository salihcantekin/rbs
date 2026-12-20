//! Source pickers: capture targets, thumbnails, region previews and permissions.

use super::*;
use rbs_ui::text::Message;

impl Host {
    /// What a kind can capture, in OS order, then one entry per OS picker.
    pub(super) fn targets(&self, kind: SourceKind) -> Vec<Target> {
        let raw = self
            .adapters
            .sources
            .targets(&kind.type_id())
            .unwrap_or_default();
        // Pairing a camera with its microphone lists audio inputs; it runs only for
        // cameras, while a list is asked for (P13).
        let mics = if kind == SourceKind::Camera {
            self.unused_microphones()
        } else {
            Vec::new()
        };
        let can_exclude = self.adapters.sources.can_exclude_own_sound();
        // An application names the display its picture is from (ADR-0212): read the
        // display names only for that kind.
        let displays = if kind == SourceKind::Application {
            self.adapters
                .sources
                .targets(&SourceKind::Screen.type_id())
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let mut list: Vec<Target> = raw
            .into_iter()
            .map(|t| {
                let mic = t
                    .related_audio
                    .as_ref()
                    .and_then(|id| mics.iter().find(|m| &m.target == id))
                    .map(|m| m.name.clone());
                // A camera's sound is its own microphone: offered only when that can
                // be added (ADR-0096 decision 7), so a client never asks for a sound the
                // add then refuses.
                let sound = if kind == SourceKind::Camera {
                    mic.is_some()
                } else {
                    kind != SourceKind::Screen || can_exclude
                };
                let mut target = target_of(t);
                target.display = target.display.and_then(|id| {
                    displays
                        .iter()
                        .find(|d| d.target == id)
                        .map(|d| d.name.clone())
                });
                Target {
                    mic,
                    sound,
                    ..target
                }
            })
            .collect();
        let pickers = self
            .adapters
            .sources
            .pickers(&kind.type_id())
            .unwrap_or_default();
        list.extend(pickers.iter().map(|p| Target {
            name: picker_name(kind).to_owned(),
            adapter: p.adapter().as_str().to_owned(),
            target: String::new(),
            is_default: false,
            size: None,
            app: None,
            recent: None,
            picker: true,
            mic: None,
            sound: false,
            presence: None,
            display: None,
        }));
        for t in &mut list {
            t.recent = recent_rank(self.recent.list(kind.type_id().as_str()), t);
        }
        list
    }

    /// The audio inputs that are not a source yet.
    pub(super) fn unused_microphones(&self) -> Vec<rbs_sources::SourceTarget> {
        let used: Vec<&str> = self
            .collection
            .sources()
            .filter(|s| s.type_id == SourceKind::AudioInput.type_id())
            .filter_map(|s| match s.settings.get(keys::TARGET) {
                Some(SettingValue::Text(t)) => Some(t.as_str()),
                _ => None,
            })
            .collect();
        self.adapters
            .sources
            .targets(&SourceKind::AudioInput.type_id())
            .unwrap_or_default()
            .into_iter()
            .filter(|m| !used.contains(&m.target.as_str()))
            .collect()
    }

    /// The microphone that belongs with the camera `picture` shows, when the audio
    /// system has it and it is not a source yet.
    pub(super) fn camera_microphone(&self, picture: &rbs_scene::model::Source) -> Option<Target> {
        let (adapter, id) = match (
            picture.settings.get(keys::ADAPTER),
            picture.settings.get(keys::TARGET),
        ) {
            (Some(SettingValue::Text(a)), Some(SettingValue::Text(t))) => (a.as_str(), t.as_str()),
            _ => return None,
        };
        let related = self
            .adapters
            .sources
            .targets(&SourceKind::Camera.type_id())
            .unwrap_or_default()
            .into_iter()
            .find(|t| t.adapter.as_str() == adapter && t.target == id)?
            .related_audio?;
        let mic = self
            .unused_microphones()
            .into_iter()
            .find(|m| m.target == related)?;
        Some(target_of(mic))
    }

    /// The windows on the display of source `id`, for ADR-0210. Off the control
    /// thread; the answer is [`Update::WindowAreas`]. `fit`: instead, start a newly
    /// added application source's Visible area at its windows (ADR-0212, owner
    /// decision 2026-12-03), silently ([`Self::fit_app_area`]).
    pub(super) fn list_window_areas(&self, id: SourceId, fit: bool, notify: &dyn Fn(Update)) {
        let fail = |notify: &dyn Fn(Update), why: &str| {
            if !fit {
                notify(Update::WindowAreas {
                    id,
                    result: Err(why.to_owned()),
                });
            }
        };
        let Some(source) = self.collection.source(id) else {
            return fail(notify, &Message::picker_source_gone().english());
        };
        let kind = SourceKind::of(&source.type_id).unwrap_or(SourceKind::Screen);
        let text = |key: &str| match source.settings.get(key) {
            Some(SettingValue::Text(text)) if !text.is_empty() => Some(text.clone()),
            _ => None,
        };
        let Some((adapter, target)) = text(keys::ADAPTER).zip(text(keys::TARGET)) else {
            return fail(notify, &Message::picker_choose_display_first().english());
        };
        let adapter = rbs_core::registry::AdapterId::new(adapter);
        if !self.adapters.sources.window_areas_supported(&adapter) {
            return fail(
                notify,
                &Message::picker_display_capture_list_windows().english(),
            );
        }
        let Some(factory) = self
            .adapters
            .sources
            .capture_factory(&kind.type_id(), &adapter)
        else {
            return fail(
                notify,
                &Message::picker_display_capture_list_windows().english(),
            );
        };
        let fit = fit.then(|| target.clone());
        let inbox = Weak::clone(&self.inbox);
        let _ = std::thread::Builder::new()
            .name("rbs-window-areas".into())
            .spawn(move || {
                let result = factory
                    .window_areas(&rbs_capture::TargetId::new(target))
                    .map_err(|e| match e {
                        CaptureError::PermissionDenied | CaptureError::PermissionNotDetermined => {
                            Message::picker_allow_screen_recording_list_windows().english()
                        }
                        _ => Message::picker_windows_listed().english(),
                    });
                if let Some(tx) = inbox.upgrade() {
                    let _ = tx.send(Msg::WindowAreas { id, result, fit });
                }
            });
    }

    /// Starts the Visible area of application source `id` at the box around its
    /// windows `list` of `target`, unless a region was set or the source retargeted
    /// meanwhile, the app shows no window on its display (full screen on another
    /// desktop) or the box is the whole picture. Before the first frame the insets are
    /// in the adapter's framebuffer pixels, which an application capture delivers.
    pub(super) fn fit_app_area(
        &mut self,
        id: SourceId,
        target: &str,
        list: rbs_capture::WindowAreas,
        notify: &dyn Fn(Update),
    ) {
        let unchanged = self.collection.source(id).is_some_and(|s| {
            s.region.is_none()
                && matches!(s.settings.get(keys::TARGET), Some(SettingValue::Text(t)) if t == target)
        });
        if !unchanged {
            return;
        }
        let (pw, ph) = self.sizes.get(&id).copied().unwrap_or(list.picture);
        let fit = self.scale_window_areas(id, list).into_iter().fold(
            None,
            |b: Option<(u32, u32, u32, u32)>, w| {
                let (x1, y1) = (w.x + w.width, w.y + w.height);
                Some(b.map_or((w.x, w.y, x1, y1), |(a, b, c, d)| {
                    (a.min(w.x), b.min(w.y), c.max(x1), d.max(y1))
                }))
            },
        );
        let Some((x0, y0, x1, y1)) = fit else { return };
        let region = SourceRegion::new(
            x0,
            y0,
            pw.saturating_sub(x1.min(pw)),
            ph.saturating_sub(y1.min(ph)),
        );
        if region == SourceRegion::new(0, 0, 0, 0) {
            return;
        }
        if self.set_capture_region(id, Some(region)).unwrap_or(false) {
            self.apply(notify);
        }
    }

    /// The listed windows in the pixels of the running picture of source `id`: the
    /// adapter maps into its framebuffer, which can differ from the delivered size.
    pub(super) fn scale_window_areas(
        &self,
        id: SourceId,
        list: rbs_capture::WindowAreas,
    ) -> Vec<WindowChoice> {
        let (fw, fh) = list.picture;
        let (pw, ph) = self.sizes.get(&id).copied().unwrap_or((fw, fh));
        let map = |v: u32, from: u32, to: u32| {
            if from == 0 || from == to {
                v
            } else {
                u32::try_from(u64::from(v) * u64::from(to) / u64::from(from)).unwrap_or(to)
            }
        };
        list.areas
            .into_iter()
            .map(|a| {
                let (x0, y0) = (map(a.rect.x, fw, pw), map(a.rect.y, fh, ph));
                let x1 = map(a.rect.x + a.rect.width, fw, pw).min(pw);
                let y1 = map(a.rect.y + a.rect.height, fh, ph).min(ph);
                WindowChoice {
                    app: a.app,
                    title: a.title,
                    x: x0,
                    y: y0,
                    width: x1.saturating_sub(x0),
                    height: y1.saturating_sub(y0),
                }
            })
            .filter(|w| w.width > 0 && w.height > 0)
            .collect()
    }

    /// Grabs the pictures of `rows` on up to two threads, each target once, and posts
    /// them as they come. Nothing runs when the list is closed: a newer generation
    /// ends the workers at their next row (P13).
    /// One Region-section grab for Source settings (ADR-0103). Off the control thread.
    /// `show`: the user asked to bring a window or application the OS does not draw
    /// now forward for the picture (`region_grab_shown`, ADR-0212).
    pub(super) fn grab_region_preview(&self, id: SourceId, show: bool) {
        let Some(source) = self.collection.source(id) else {
            return;
        };
        let Some(kind) = SourceKind::of(&source.type_id) else {
            return;
        };
        if !matches!(
            kind,
            SourceKind::Screen | SourceKind::Window | SourceKind::Application | SourceKind::Camera
        ) {
            return;
        }
        // A source may name no adapter or target (the default display, an API add
        // without a target, an imported file), or name an adapter this build does not
        // offer: the adapter has nothing to grab then, and the running source's own
        // frame stands in (ADR-0176).
        let text = |key: &str| match source.settings.get(key) {
            Some(SettingValue::Text(text)) if !text.is_empty() => Some(text.clone()),
            _ => None,
        };
        let type_id = kind.type_id();
        let grab = text(keys::ADAPTER)
            .zip(text(keys::TARGET))
            .and_then(|(a, t)| {
                let factory = self
                    .adapters
                    .sources
                    .capture_factory(&type_id, &rbs_core::registry::AdapterId::new(a))?;
                Some((factory, t))
            });
        let showing = Arc::clone(&self.pickers.showing);
        if show && showing.swap(true, AtomicOrdering::AcqRel) {
            return;
        }
        let generation = self
            .pickers
            .region_grabs
            .fetch_add(1, AtomicOrdering::AcqRel)
            + 1;
        let current = Arc::clone(&self.pickers.region_grabs);
        // Where a window or application is now (ADR-0212), and the size of a target
        // that delivered no frame yet, listed on the worker: a listing can wait on
        // the OS for a second or two. The grab is scaled, so its size is not the
        // capture's: edges drawn on it would land at the wrong place.
        let no_size = !self.sizes.contains_key(&id);
        let listed = match kind {
            _ if show => None,
            SourceKind::Window => Some(rbs_capture::TargetKind::Window),
            SourceKind::Application => Some(rbs_capture::TargetKind::Application),
            SourceKind::Screen if no_size => Some(rbs_capture::TargetKind::Display),
            _ => None,
        };
        let inbox = Weak::clone(&self.inbox);
        let _ = std::thread::Builder::new()
            .name("rbs-region-grab".into())
            .spawn(move || {
                if current.load(AtomicOrdering::Acquire) != generation {
                    if show {
                        showing.store(false, AtomicOrdering::Release);
                    }
                    return;
                }
                let found = match (&grab, listed) {
                    (Some((factory, target)), Some(k)) => factory
                        .enumerate(k)
                        .unwrap_or_default()
                        .into_iter()
                        .find(|t| t.id.as_str() == target),
                    _ => None,
                };
                let hidden = found.as_ref().is_some_and(|t| {
                    matches!(
                        t.presence,
                        Some(
                            rbs_capture::Presence::FullScreenElsewhere
                                | rbs_capture::Presence::NotShown
                        )
                    )
                });
                let size = found.and_then(|t| t.size).filter(|_| no_size);
                let grabbed = match grab {
                    Some((factory, target)) if show => factory.region_grab_shown(
                        &rbs_capture::TargetId::new(target),
                        rbs_capture::REGION_GRAB_LONG,
                    ),
                    Some((factory, target)) => factory.region_grab(
                        &rbs_capture::TargetId::new(target),
                        rbs_capture::REGION_GRAB_LONG,
                    ),
                    None => Err(CaptureError::Unsupported("region_grab")),
                };
                if show {
                    showing.store(false, AtomicOrdering::Release);
                }
                // An adapter without a grab, or whose one-shot grab session failed or
                // timed out: the studio's own frame of the running source stands in
                // (ADR-0176), so the section is not left blank.
                let unsupported = grabbed.is_err();
                if let Err(e) = &grabbed
                    && !matches!(e, CaptureError::Unsupported(_))
                {
                    rbs_core::warn!(
                        rbs_core::log::Area::Capture,
                        "region preview: the adapter's grab failed ({e}), using the running source"
                    );
                }
                let Some(tx) = inbox.upgrade() else {
                    return;
                };
                let _ = tx.send(Msg::RegionPreview {
                    generation,
                    id,
                    picture: grabbed.ok(),
                    unsupported,
                    hidden,
                    shown: show,
                    size,
                });
            });
    }

    /// The current region grab of source `id` answered. A hidden target shows the
    /// picture the user last asked to be shown for, while the source names the same
    /// target; a new shown picture replaces it (ADR-0212, owner 2026-12-03).
    pub(super) fn region_previewed(
        &mut self,
        generation: u64,
        id: SourceId,
        picture: Option<rbs_capture::RegionGrab>,
        (unsupported, hidden, shown): (bool, bool, bool),
        size: Option<(u32, u32)>,
        notify: &dyn Fn(Update),
    ) {
        // The capture's size goes before the picture, which is scaled: the settings
        // view may have been sent before a frame told it (the window keeps a size
        // it already knows). The listing counts only while no frame did.
        let size = self.sizes.get(&id).copied().or(size);
        let size = size.or_else(|| self.studio.picture_size(id));
        if hidden || size.is_some() {
            notify(Update::TargetListed { id, hidden, size });
        }
        let target = self
            .collection
            .source(id)
            .and_then(|s| match s.settings.get(keys::TARGET) {
                Some(SettingValue::Text(t)) => Some(t.clone()),
                _ => None,
            });
        let collection = &self.collection;
        self.pickers
            .shown
            .retain(|k, _| collection.source(*k).is_some());
        if let (true, Some(grab), Some(target)) = (shown, &picture, &target) {
            self.pickers
                .shown
                .insert(id, (target.clone(), grab.clone()));
        }
        // A failed Show keeps the picture of an earlier one.
        let kept = ((hidden && !shown) || (shown && picture.is_none()))
            .then(|| self.pickers.shown.get(&id))
            .flatten()
            .filter(|(t, _)| Some(t) == target.as_ref())
            .map(|(_, grab)| grab.clone());
        if let Some(grab) = kept {
            notify(Update::RegionPreview {
                id,
                generation,
                picture: Some(grab),
            });
        } else if unsupported {
            self.start_studio_grab(generation, id);
        } else {
            notify(Update::RegionPreview {
                id,
                generation,
                picture,
            });
        }
    }

    pub(super) fn grab_thumbnails(
        &self,
        kind: SourceKind,
        rows: Vec<(String, String)>,
        max: (u32, u32),
    ) {
        let generation = self.pickers.thumbs.fetch_add(1, AtomicOrdering::AcqRel) + 1;
        let type_id = kind.type_id();
        let size = rbs_core::media::Size {
            width: max.0,
            height: max.1,
        };
        let queue = Arc::new(Mutex::new(
            rows.into_iter()
                .filter_map(|(adapter, target)| {
                    let id = rbs_core::registry::AdapterId::new(adapter.clone());
                    let factory = self.adapters.sources.capture_factory(&type_id, &id)?;
                    Some((adapter, target, factory))
                })
                .collect::<std::collections::VecDeque<_>>(),
        ));
        for n in 0..2 {
            let (queue, current, inbox) = (
                Arc::clone(&queue),
                Arc::clone(&self.pickers.thumbs),
                Weak::clone(&self.inbox),
            );
            let spawned = std::thread::Builder::new()
                .name(format!("rbs-thumbnail-{n}"))
                .spawn(move || {
                    while current.load(AtomicOrdering::Acquire) == generation {
                        let next = queue.lock().ok().and_then(|mut q| q.pop_front());
                        let Some((adapter, target, factory)) = next else {
                            break;
                        };
                        let picture = factory
                            .thumbnail(&rbs_capture::TargetId::new(target.clone()), size)
                            .ok();
                        let Some(tx) = inbox.upgrade() else { break };
                        let _ = tx.send(Msg::Thumbnail {
                            generation,
                            adapter,
                            target,
                            picture,
                        });
                    }
                });
            if spawned.is_err() {
                break;
            }
        }
    }

    /// The permission kind to ask for before adding a source of `kind`: one that was
    /// not asked yet and can show a prompt, at most once per run (ADR-0141 decision 4).
    /// The permission a window's `source.add` of a listed target asks first, as the
    /// window's own add did (ADR-0168 decision 2). A global add never prompted.
    pub(super) fn source_prompt_first(&self, call: &rbs_api::Command) -> Option<PermissionKind> {
        match call {
            rbs_api::Command::SourceAdd(p) if !p.global && !p.target.is_empty() => {
                let named = api_convert::named_kind(p.kind, p.type_id.as_deref()).ok()?;
                self.prompt_first(api_convert::app_kind(named))
            }
            _ => None,
        }
    }

    /// A target the user chose in an OS picker: added as the window's own add did,
    /// with the error bar for a refusal.
    pub(super) fn add_picked(
        &mut self,
        kind: SourceKind,
        target: &Target,
        notify: &dyn Fn(Update),
    ) {
        match self.add(kind, target) {
            Ok(_) => self.apply(notify),
            Err(e) => notify(Update::Error(e.into_message())),
        }
    }

    pub(super) fn prompt_first(&self, kind: SourceKind) -> Option<PermissionKind> {
        // The record's question, with the settings a new source of the kind starts
        // with (ADR-0275 decision 4: for every type but SRT, `of_type`'s answer).
        let p = rbs_sources::source_type(&kind.type_id())?.permission_for(&Settings::new())?;
        if self.pickers.permission_asked.contains(&p) {
            return None;
        }
        let info = self.adapters.sources.permission(p);
        (info.status == PermissionStatus::NotAsked && info.can_prompt).then_some(p)
    }

    /// Every kind with an installed adapter and its status.
    pub(super) fn permission_rows(&self) -> Vec<(PermissionKind, PermissionInfo)> {
        PermissionKind::ALL
            .into_iter()
            .map(|k| (k, self.adapters.sources.permission(k)))
            .filter(|(_, info)| info.status != PermissionStatus::Unavailable)
            .collect()
    }

    pub(super) fn send_permissions(&self, notify: &dyn Fn(Update)) {
        notify(Update::Permissions {
            rows: self.permission_rows(),
            waiting: self.pickers.permission_asking.keys().next().copied(),
        });
    }

    /// Shows the OS prompt for `kind` on a one-shot worker; `then` runs when it is
    /// answered. A second request while one shows waits for the same answer.
    pub(super) fn ask_permission(
        &mut self,
        kind: PermissionKind,
        then: Option<Command>,
        notify: &dyn Fn(Update),
    ) {
        if let Some(waiting) = self.pickers.permission_asking.get_mut(&kind) {
            waiting.extend(then);
            return;
        }
        if !self.pickers.permission_asked.contains(&kind) {
            self.pickers.permission_asked.push(kind);
        }
        let request = self.adapters.sources.permission_request(kind);
        if request.is_empty() {
            if let Some(c) = then {
                self.post(Msg::Ui(c));
            }
            self.send_permissions(notify);
            return;
        }
        self.pickers
            .permission_asking
            .insert(kind, then.into_iter().collect());
        self.send_permissions(notify);
        let inbox = Weak::clone(&self.inbox);
        // Blocks until the user answers; detached, so quitting never waits for it.
        let spawned = std::thread::Builder::new()
            .name("rbs-permission".into())
            .spawn(move || {
                request.run();
                if let Some(tx) = inbox.upgrade() {
                    let _ = tx.send(Msg::PermissionAnswered(kind));
                }
            });
        if spawned.is_err() {
            self.post(Msg::PermissionAnswered(kind));
        }
    }

    /// A prompt was answered: run what waited for it, reopen sources of the kind that
    /// were refused when it is allowed now (not for kinds that apply after a restart),
    /// and tell the UI.
    pub(super) fn permission_answered(&mut self, kind: PermissionKind, notify: &dyn Fn(Update)) {
        let waiting = self
            .pickers
            .permission_asking
            .remove(&kind)
            .unwrap_or_default();
        let info = self.adapters.sources.permission(kind);
        if info.status == PermissionStatus::Allowed && !info.restart {
            let refused: Vec<SourceId> = self
                .studio
                .sources()
                .iter()
                .filter(|st| waits_for_permission(st.failed.is_some(), st.fault))
                .map(|st| st.source)
                .filter(|id| {
                    self.collection.source(*id).and_then(|s| {
                        rbs_sources::source_type(&s.type_id)?.permission_for(&s.settings)
                    }) == Some(kind)
                })
                .collect();
            let reopen = !refused.is_empty();
            for id in refused {
                let _ = self.reload_source(id);
            }
            if reopen {
                self.apply(notify);
            }
        }
        for c in waiting {
            self.post(Msg::Ui(c));
        }
        self.send_permissions(notify);
    }

    /// Shows the OS picker of `entry.adapter` on a thread of its own (it blocks while
    /// the dialog is up, and this thread keeps the studio and any recording running),
    /// then adds the chosen target like a listed one. Closing the dialog adds nothing.
    pub(super) fn pick(&self, kind: SourceKind, adapter: &str) {
        let Some(picker) = self
            .adapters
            .sources
            .pickers(&kind.type_id())
            .unwrap_or_default()
            .into_iter()
            .find(|p| p.adapter().as_str() == adapter)
        else {
            // The entry's name, as the list showed it.
            let name = self
                .targets(kind)
                .into_iter()
                .find(|t| t.picker && t.adapter == adapter)
                .map_or_else(
                    || Message::picker_kind_unavailable(kind_noun(kind)),
                    |t| Message::picker_named_unavailable(&t.name),
                );
            self.post(Msg::PickFailed(name));
            return;
        };
        let inbox = Weak::clone(&self.inbox);
        let spawned = std::thread::Builder::new()
            .name("rbs-picker".into())
            .spawn(move || {
                let msg = match picker.pick() {
                    Ok(t) => Msg::Picked {
                        kind,
                        target: target_of(t),
                    },
                    Err(SourceError::Capture(CaptureError::Cancelled)) => return,
                    Err(e) => Msg::PickFailed(Message::picker_not_chosen(
                        kind_noun(kind),
                        crate::error_text::source_error(&e),
                    )),
                };
                if let Some(tx) = inbox.upgrade() {
                    let _ = tx.send(msg);
                }
            });
        if let Err(e) = spawned {
            self.post(Msg::PickFailed(Message::picker_not_started(&e)));
        }
    }
}

/// The source pickers' state: thumbnail and region grabs, and the permission prompts.
#[derive(Default)]
pub(super) struct Pickers {
    /// Return watches of capture sources whose target is gone (ADR-0212, ADR-0264).
    pub(super) returns: super::return_watch::ReturnWatches,
    /// The generation of the thumbnail request that may still deliver (ADR-0077).
    pub(super) thumbs: Arc<AtomicU64>,
    /// OS permission prompts showing now, each with the commands waiting for its
    /// answer (ADR-0141 decision 4). One prompt per kind at a time.
    pub(super) permission_asking: HashMap<PermissionKind, Vec<Command>>,
    /// Kinds asked for in this run: adding a source prompts at most once per kind.
    pub(super) permission_asked: Vec<PermissionKind>,
    /// The kinds the window needs a status for, when it last got the statuses: kinds
    /// some shown source was refused, and Input monitoring while a chain has a pointer
    /// filter (ADR-0165 decision 7). A new kind sends the statuses, so Properties
    /// offers Allow or Fix permission.
    pub(super) permission_refused: Vec<PermissionKind>,
    /// The generation of the region-preview grab that may still deliver (ADR-0103).
    pub(super) region_grabs: Arc<AtomicU64>,
    /// The studio grab of a source whose adapter has no `region_grab` (ADR-0176).
    pub(super) studio_grab: Option<super::region_grab::StudioGrab>,
    /// A `region_grab_shown` runs: one at a time, each switches the desktop (ADR-0212).
    pub(super) showing: Arc<std::sync::atomic::AtomicBool>,
    /// The last picture a source's hidden target was shown for, with the target it
    /// shows, until the next Show (ADR-0212). Only sources whose user asked.
    pub(super) shown: HashMap<SourceId, (String, rbs_capture::RegionGrab)>,
}

/// Whether a source that does not run may be waiting for an OS permission, so a
/// grant should reopen it. A source refused for lack of permission reports
/// `PermissionDenied`, but the engine rebuilds a failed node without preparing it and
/// the rebuilt node no longer knows why it failed (`fault` is `None`); such a source
/// still showed "Not running: capture permission not granted yet" after the user
/// allowed the camera. Any failure of a source of that kind with no other known cause
/// is reopened: a reload of a source that fails again for another reason costs one
/// failed open.
fn waits_for_permission(failed: bool, fault: Option<SourceFault>) -> bool {
    failed && matches!(fault, None | Some(SourceFault::PermissionDenied))
}

#[cfg(test)]
mod permission_tests {
    use super::*;

    #[test]
    fn a_grant_reopens_failed_sources_whose_cause_was_lost() {
        assert!(waits_for_permission(
            true,
            Some(SourceFault::PermissionDenied)
        ));
        // The rebuilt node of a refused camera: failed, cause unknown.
        assert!(waits_for_permission(true, None));
    }

    #[test]
    fn a_grant_leaves_running_and_otherwise_failed_sources_alone() {
        assert!(!waits_for_permission(false, None));
        assert!(!waits_for_permission(true, Some(SourceFault::Busy)));
        assert!(!waits_for_permission(true, Some(SourceFault::TargetGone)));
    }
}
