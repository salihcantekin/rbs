//! A source's settings, media and browser controls, and its capture choices (ADR-0159 decision 8).

use super::*;
use rbs_ui::text::Message;

impl Host {
    /// What the Source settings window shows for a source.
    pub(super) fn source_settings_view(&self, id: SourceId) -> Result<SourceSettingsView, Refusal> {
        let source = self
            .collection
            .source(id)
            .ok_or_else(|| Refusal::NotFound(Message::attribute_there_source(id.get())))?;
        let kind = SourceKind::of(&source.type_id)
            .ok_or_else(|| Refusal::Invalid(Message::source_source_has_settings_window()))?;
        let int = |key: &str| match source.settings.get(key) {
            Some(SettingValue::Int(n)) => u32::try_from(*n).ok(),
            _ => None,
        };
        let text = |key: &str| match source.settings.get(key) {
            Some(SettingValue::Text(t)) => Some(t.clone()),
            _ => None,
        };
        let camera_target = match (kind, text(keys::TARGET)) {
            (SourceKind::Camera, Some(target)) => self
                .adapters
                .sources
                .targets(&kind.type_id())
                .unwrap_or_default()
                .into_iter()
                .find(|t| t.target == target),
            _ => None,
        };
        let has_color = camera_target
            .as_ref()
            .is_some_and(|t| self.adapters.sources.camera_color_choice(&t.adapter));
        let modes = camera_target.map(|t| t.modes).unwrap_or_default();
        // A colour list is a handful of choices, so its position fits a `u8`.
        let index = |i: usize| u8::try_from(i).unwrap_or(0);
        let color_matrix = index(rbs_sources::schema::choice_index(
            rbs_sources::schema::COLOR_MATRICES,
            text(keys::COLOR_MATRIX).as_deref(),
        ));
        let color_range = index(rbs_sources::schema::choice_index(
            rbs_sources::schema::COLOR_RANGES,
            text(keys::COLOR_RANGE).as_deref(),
        ));
        let (cap_has, cap_l, cap_t, cap_r, cap_b) = match source.region {
            Some(r) => (true, r.left, r.top, r.right, r.bottom),
            None => (false, 0, 0, 0, 0),
        };
        let (chrome_on, chrome_t, chrome_r, chrome_b, chrome_l, chrome_fill) = match source.chrome {
            Some(c) => (
                true,
                c.top,
                c.right,
                c.bottom,
                c.left,
                match c.fill {
                    ChromeFill::Cover => 0,
                    ChromeFill::Fit => 1,
                    _ => 0,
                },
            ),
            None => (false, 0, 0, 0, 0, 0),
        };
        let has_work_rect = kind == SourceKind::Screen && self.display_work(id).is_some();
        let flag = |key: &str, default: bool| match source.settings.get(key) {
            Some(SettingValue::Bool(on)) => *on,
            _ => default,
        };
        // An application offers the options its adapter honours (ADR-0212).
        let option = |key: &rbs_core::capability::CapabilityKey| {
            kind == SourceKind::Application
                && text(keys::ADAPTER).is_some_and(|a| {
                    self.adapters.sources.capture_option(
                        &rbs_core::registry::AdapterId::new(a),
                        key,
                        rbs_capture::TargetKind::Application,
                    )
                })
        };
        // Whether the adapter can show a hidden window or application for its
        // picture (ADR-0212). Where it is now comes with the region grab, off this
        // thread ([`Update::TargetListed`]).
        let capture_kind = match kind {
            SourceKind::Window => Some(rbs_capture::TargetKind::Window),
            SourceKind::Application => Some(rbs_capture::TargetKind::Application),
            _ => None,
        };
        let can_show = capture_kind.is_some_and(|k| {
            text(keys::ADAPTER).is_some_and(|a| {
                self.adapters.sources.capture_option(
                    &rbs_core::registry::AdapterId::new(a),
                    &rbs_capture::caps::REGION_GRAB_SHOW,
                    k,
                )
            })
        });
        Ok(SourceSettingsView {
            id,
            name: source.name.clone(),
            kind,
            modes,
            size: int(keys::WIDTH).zip(int(keys::HEIGHT)),
            fps: int(keys::FPS),
            cursor: !matches!(
                source.settings.get(keys::CURSOR),
                Some(SettingValue::Bool(false))
            ),
            cap_has,
            cap_l,
            cap_t,
            cap_r,
            cap_b,
            chrome_on,
            chrome_t,
            chrome_r,
            chrome_b,
            chrome_l,
            chrome_fill,
            has_work_rect,
            window_areas: kind == SourceKind::Screen
                && text(keys::ADAPTER).is_some_and(|a| {
                    self.adapters
                        .sources
                        .window_areas_supported(&rbs_core::registry::AdapterId::new(a))
                }),
            pic_w: self.sizes.get(&id).map(|(w, _)| *w).unwrap_or(0),
            pic_h: self.sizes.get(&id).map(|(_, h)| *h).unwrap_or(0),
            has_color,
            color_matrix,
            color_range,
            has_menu_bar: option(&rbs_capture::caps::OPTION_MENU_BAR),
            menu_bar: flag(keys::MENU_BAR, false),
            has_window_shadows: option(&rbs_capture::caps::OPTION_WINDOW_SHADOWS),
            window_shadows: flag(keys::WINDOW_SHADOWS, true),
            can_show,
        })
    }

    /// Capture, chrome and timed-show fields for a sources list row.
    pub(super) fn source_row_extra(&self, source: &Source, item: ItemId) -> RowExtra {
        let (cap_has, cap_l, cap_t, cap_r, cap_b) = match source.region {
            Some(r) => (true, r.left, r.top, r.right, r.bottom),
            None => (false, 0, 0, 0, 0),
        };
        let (chrome_on, chrome_t, chrome_r, chrome_b, chrome_l, chrome_fill) = match source.chrome {
            Some(c) => (
                true,
                c.top,
                c.right,
                c.bottom,
                c.left,
                match c.fill {
                    ChromeFill::Cover => 0,
                    ChromeFill::Fit => 1,
                    _ => 0,
                },
            ),
            None => (false, 0, 0, 0, 0, 0),
        };
        let has_work_rect = source.type_id.as_str() == rbs_scene::DISPLAY_SOURCE_TYPE
            && self.display_work(source.id).is_some();
        let show_for_ms = self
            .collection
            .item(item)
            .and_then(|(_, i)| i.show_for_ms)
            .unwrap_or(0);
        (
            cap_has,
            cap_l,
            cap_t,
            cap_r,
            cap_b,
            chrome_on,
            chrome_t,
            chrome_r,
            chrome_b,
            chrome_l,
            chrome_fill,
            has_work_rect,
            show_for_ms,
        )
    }

    /// Whether a live pause holds `item`'s scroll on the main and the vertical canvas.
    pub(super) fn scroll_paused_of(&self, item: &SceneItem) -> [bool; 2] {
        let paused = |canvas: Option<CanvasId>| {
            canvas.is_some_and(|c| {
                self.collection
                    .placed_layout(c, item.layout_on(c))
                    .scroll
                    .is_some()
                    && self.studio.scroll_paused(item.id, c)
            })
        };
        [paused(Some(self.canvas)), paused(self.vertical_edits())]
    }

    /// A source's stored settings as JSON values (`source.get_settings`).
    pub(super) fn source_settings_json(
        &self,
        id: SourceId,
    ) -> Result<BTreeMap<String, serde_json::Value>, Refusal> {
        let source = self
            .collection
            .source(id)
            .ok_or_else(|| Refusal::NotFound(Message::attribute_there_source(id.get())))?;
        Ok(source
            .settings
            .iter()
            .map(|(k, v)| {
                let v = match v {
                    SettingValue::Bool(b) => serde_json::Value::Bool(*b),
                    SettingValue::Int(n) => serde_json::Value::from(*n),
                    SettingValue::Float(f) => serde_json::Value::from(*f),
                    SettingValue::Text(t) => serde_json::Value::String(t.clone()),
                    _ => serde_json::Value::Null,
                };
                (k.clone(), v)
            })
            .chain(
                // The deprecated spelling of a film's `on_return`, computed from the
                // policy until the next major protocol (ADR-0152 decision 10).
                (source.type_id.as_str() == types::MEDIA_SOURCE).then(|| {
                    (
                        keys::RESTART_WHEN_SHOWN.to_owned(),
                        serde_json::Value::Bool(restarts_when_shown(source)),
                    )
                }),
            )
            .chain(
                // The deprecated spelling of a page's `run: placed` (ADR-0152 decision
                // 10, ADR-0149 decision 5).
                (SourceKind::of(&source.type_id) == Some(SourceKind::Browser)).then(|| {
                    (
                        keys::KEEP_RUNNING.to_owned(),
                        serde_json::Value::Bool(keeps_running(source)),
                    )
                }),
            )
            .collect())
    }

    /// Changes a source's stored settings by a patch (`source.set_settings`, ADR-0077): a
    /// `null` removes a key; the result is validated for the source's type, nothing is
    /// written when it is refused, and a change is one undo step. The source opens again
    /// with the new settings (filters, layout and scenes stay). `Ok(false)` when nothing
    /// changes.
    pub(super) fn patch_source_settings(
        &mut self,
        id: SourceId,
        patch: &BTreeMap<String, serde_json::Value>,
    ) -> Result<bool, Refusal> {
        self.patch_source_settings_in(id, patch, 0)
    }

    /// [`Self::patch_source_settings`] as part of `gesture`: patches that share a
    /// non-zero gesture are one undo step (a dragged field, design system NumberField).
    pub(super) fn patch_source_settings_in(
        &mut self,
        id: SourceId,
        patch: &BTreeMap<String, serde_json::Value>,
        gesture: u64,
    ) -> Result<bool, Refusal> {
        let source = self
            .collection
            .source(id)
            .ok_or_else(|| Refusal::NotFound(Message::attribute_there_source(id.get())))?;
        let (name, type_id) = (source.name.clone(), source.type_id.clone());
        let old_device = device_sync::device_key(source);
        let before = source.settings.clone();
        let mut settings = before.clone();
        let mut activity = source.activity;
        let browser = SourceKind::of(&type_id) == Some(SourceKind::Browser);
        // A kept profile's id is RBS's to set, never a client's (ADR-0132 decision 10).
        if browser && patch.contains_key(keys::PROFILE_ID) {
            return Err(Refusal::Invalid(Message::source_profile_id_set_by_rbs()));
        }
        // Secrets go to the credential store, never into the settings (ADR-0275).
        let split = Self::srt_split(&type_id, patch)?;
        let patch = split.as_ref().map_or(patch, |s| &s.rest);
        for (key, value) in patch {
            match value {
                serde_json::Value::Null => {
                    settings.remove(key);
                }
                serde_json::Value::Bool(b) => {
                    settings.insert(key.clone(), SettingValue::Bool(*b));
                }
                serde_json::Value::Number(n) => {
                    let v = match n.as_i64() {
                        Some(i) => SettingValue::Int(i),
                        None => SettingValue::Float(n.as_f64().unwrap_or(f64::NAN)),
                    };
                    if matches!(v, SettingValue::Float(f) if !f.is_finite()) {
                        return Err(Refusal::Invalid(Message::source_must_finite_number(
                            format!("{:?}", key),
                        )));
                    }
                    settings.insert(key.clone(), v);
                }
                serde_json::Value::String(t) => {
                    settings.insert(key.clone(), SettingValue::Text(t.clone()));
                }
                _ => {
                    return Err(Refusal::Invalid(
                        Message::source_must_flag_number_text_null(format!("{:?}", key)),
                    ));
                }
            }
        }
        // A film's `restart_when_shown` is the deprecated spelling of its activity
        // `on_return` (ADR-0152 decision 10): written to the policy, never stored.
        if type_id.as_str() == types::MEDIA_SOURCE {
            match settings.remove(keys::RESTART_WHEN_SHOWN) {
                Some(SettingValue::Bool(restart)) => {
                    activity.on_return = Some(if restart {
                        rbs_scene::activity::OnReturn::Restart
                    } else {
                        rbs_scene::activity::OnReturn::Resume
                    });
                }
                Some(_) => {
                    return Err(Refusal::Invalid(
                        Message::source_restart_when_shown_must_flag(),
                    ));
                }
                None if patch.get(keys::RESTART_WHEN_SHOWN) == Some(&serde_json::Value::Null) => {
                    activity.on_return = None;
                }
                None => {}
            }
        }
        // A page's `keep_running` is the deprecated spelling of `run: placed`
        // (ADR-0152 decision 10): true sets it; false or null takes it back to the
        // type's default, and leaves any other `run` alone.
        if browser {
            match settings.remove(keys::KEEP_RUNNING) {
                Some(SettingValue::Bool(true)) => {
                    activity.run = Some(rbs_scene::activity::Run::Placed);
                }
                Some(SettingValue::Bool(false)) => {
                    if activity.run == Some(rbs_scene::activity::Run::Placed) {
                        activity.run = None;
                    }
                }
                Some(_) => {
                    return Err(Refusal::Invalid(Message::source_keep_running_must_flag()));
                }
                None if patch.get(keys::KEEP_RUNNING) == Some(&serde_json::Value::Null)
                    && activity.run == Some(rbs_scene::activity::Run::Placed) =>
                {
                    activity.run = None;
                }
                None => {}
            }
        }
        if browser
            && settings.get(keys::KEEP_SIGNED_IN) == Some(&SettingValue::Bool(true))
            && !settings.contains_key(keys::PROFILE_ID)
        {
            settings.insert(
                keys::PROFILE_ID.to_owned(),
                SettingValue::Text(new_profile_id()?),
            );
        }
        if let Some(split) = &split {
            Self::srt_prepare(&mut settings, split);
        }
        // A type with a schema checks only the keys this patch touches, so a saved
        // value read as Automatic does not block an unrelated edit (ADR-0213
        // decision 4).
        rbs_sources::schema::check_edit(&type_id, &before, &settings)
            .unwrap_or_else(|| rbs_sources::validate_settings(&type_id, &settings))
            .map_err(|e| Refusal::Invalid(crate::error_text::source_error(&e)))?;
        let secrets_changed = match &split {
            Some(split) => self.srt_commit(id, &before, &mut settings, split)?,
            None => false,
        };
        let (settings_changed, activity_changed) =
            self.collection.source(id).map_or((false, false), |s| {
                (s.settings != settings, s.activity != activity)
            });
        if !settings_changed && !activity_changed {
            return Ok(secrets_changed);
        }
        // A separate picture track keeps its size for the whole take (ADR-0129
        // decision 4): a text's box does not change while one is written.
        if type_id.as_str() == rbs_sources::types::TEXT_SOURCE
            && self.studio.iso_video_records(id)
            && self.collection.source(id).is_some_and(|s| {
                [
                    rbs_sources::types::keys::WIDTH,
                    rbs_sources::types::keys::HEIGHT,
                ]
                .iter()
                .any(|k| s.settings.get(*k) != settings.get(*k))
            })
        {
            return Err(Refusal::Invalid(
                Message::text_stop_recording_to_change_named_box(&name),
            ));
        }
        let mut undos = Vec::new();
        if activity_changed {
            undos.push(
                self.collection
                    .set_source_activity(id, activity)
                    .map_err(|e| Refusal::of(&e))?,
            );
        }
        if !settings_changed {
            self.edits
                .history
                .record(EditKind::SourceSettings, &name, gesture, undos);
            return Ok(true);
        }
        let pictures = (type_id.as_str() == types::CAMERA_SOURCE)
            .then(|| self.camera_picture_change(id, &settings))
            .flatten();
        undos.push(
            self.collection
                .set_source_settings(id, settings)
                .map_err(|e| Refusal::of(&e))?,
        );
        if let Some((old, new)) = pictures {
            undos.extend(self.refit_items(id, old, new)?);
        }
        // Marks follow stillness (ADR-0129 decision 1): a text that starts to move
        // loses its `video_as: image` in the same undo step.
        if let Some(mark) = self.collection.source(id).and_then(|s| {
            rbs_sources::mark_after_edit(&s.type_id, &s.settings, s.record_separately)
        }) {
            undos.push(
                self.collection
                    .set_source_record_separately(id, mark)
                    .map_err(|e| Refusal::of(&e))?,
            );
        }
        self.edits
            .history
            .record(EditKind::SourceSettings, &name, gesture, undos);
        self.fill_device_offset(id, old_device.as_ref(), &name, EditKind::SourceSettings);
        Ok(true)
    }

    /// The picture sizes before and after `settings`, when a camera's mode changes.
    /// A mode left to the camera (Automatic) is asked for at the canvas size.
    fn camera_picture_change(
        &self,
        id: SourceId,
        settings: &Settings,
    ) -> Option<((u32, u32), (u32, u32))> {
        let mode = |settings: &Settings| {
            let side = |key: &str| match settings.get(key) {
                Some(SettingValue::Int(n)) => u32::try_from(*n).ok().filter(|n| *n > 0),
                _ => None,
            };
            Some((side(keys::WIDTH)?, side(keys::HEIGHT)?))
        };
        let (before, after) = (mode(&self.collection.source(id)?.settings), mode(settings));
        if before == after {
            return None;
        }
        let old = before.or_else(|| self.sizes.get(&id).copied())?;
        let new = after.or_else(|| {
            let size = self.collection.canvases().next()?.size;
            Some((size.width, size.height))
        })?;
        (old != new).then_some((old, new))
    }

    /// Fits every placement of `id` to its new picture size (the same undo step).
    pub(super) fn refit_items(
        &mut self,
        id: SourceId,
        old: (u32, u32),
        new: (u32, u32),
    ) -> Result<Vec<Undo>, Refusal> {
        let mut changes = Vec::new();
        for (_, item) in self.collection.placements_of(id) {
            let Some((_, row)) = self.collection.item(item) else {
                continue;
            };
            let layouts = std::iter::once((None, row.layout))
                .chain(row.overrides.iter().map(|(c, l)| (Some(*c), *l)));
            for (canvas, layout) in layouts {
                let fitted = layout.refit_to_picture(old, new);
                if fitted != layout {
                    changes.push((item, canvas, fitted));
                }
            }
        }
        changes
            .into_iter()
            .map(|(item, canvas, layout)| {
                self.collection
                    .set_item_layout(item, canvas, layout)
                    .map_err(|e| Refusal::of(&e))
            })
            .collect()
    }

    /// Runs one playback command on a media-file source and reports its state
    /// (protocol 1.74, ADR-0108 decision 10). Live actions: the document does not
    /// change and nothing is an undo step. A source of another type is refused.
    pub(super) fn media_command(
        &mut self,
        raw: u32,
        op: MediaOp,
    ) -> Result<rbs_api::request::MediaStateInfo, Refusal> {
        use rbs_api::request::{MediaPlayState as Wire, MediaStateInfo};
        use rbs_record::MediaPlayState as State;
        let id = SourceId::from_raw(raw);
        let Some(source) = self.collection.source(id) else {
            return Err(Refusal::NotFound(Message::audio_there_source(&raw)));
        };
        if source.type_id.as_str() == types::SLIDESHOW_SOURCE {
            return self.slideshow_command(raw, op);
        }
        // A media file or a sound file (ADR-0277 decision 5), read from the record.
        if !rbs_sources::source_type(&source.type_id).is_some_and(|t| t.media_player) {
            return Err(Refusal::Invalid(Message::source_source_media_file(&raw)));
        }
        if matches!(op, MediaOp::Next | MediaOp::Previous) {
            return Err(Refusal::Invalid(Message::source_source_slide_show(&raw)));
        }
        let millis = |d: Duration| u64::try_from(d.as_millis()).unwrap_or(u64::MAX);
        let Some(control) = self.studio.media_control(id) else {
            // No instance yet: the source is in no scene the studio runs.
            if matches!(op, MediaOp::State) {
                return Ok(MediaStateInfo {
                    source: raw,
                    state: Wire::Standby,
                    cursor_ms: 0,
                    duration_ms: None,
                    index: None,
                    count: None,
                });
            }
            return Err(Refusal::Conflict(Message::source_media_source_scene_shown(
                &raw,
            )));
        };
        if !matches!(op, MediaOp::State) && self.studio.stinger_armed(id) {
            // Played by a transition until it ends (ADR-0140 decision 5).
            return Err(Refusal::Conflict(
                Message::source_media_source_playing_stinger(&raw),
            ));
        }
        let failed = |e: rbs_record::MediaNodeError| {
            Refusal::Failed(crate::error_text::media_node_error(&e))
        };
        match op {
            MediaOp::Play => control.play().map_err(failed)?,
            MediaOp::Pause => control.pause().map_err(failed)?,
            MediaOp::Seek(ms) => control.seek(Duration::from_millis(ms)).map_err(failed)?,
            MediaOp::Restart => control.restart().map_err(failed)?,
            MediaOp::State | MediaOp::Next | MediaOp::Previous => {}
        }
        let state = match control.state() {
            State::Playing => Wire::Playing,
            State::Paused => Wire::Paused,
            State::Cued => Wire::Cued,
            State::Ended => Wire::Ended,
            State::Standby => Wire::Standby,
            State::Unavailable => Wire::Unavailable,
            _ => Wire::Unknown,
        };
        Ok(MediaStateInfo {
            source: raw,
            state,
            cursor_ms: millis(control.cursor()),
            duration_ms: control.duration().map(millis),
            index: None,
            count: None,
        })
    }

    /// Sends the play state of every media source when it changed; while one plays,
    /// asks to be called again in [`MEDIA_TICK`]. Nothing runs without media (P13).
    pub(super) fn report_media(&mut self, notify: &dyn Fn(Update)) -> Option<Duration> {
        use rbs_record::MediaPlayState as State;
        let mut playing = false;
        let mut slides_playing = false;
        let slides = self.slideshow_ticks(&mut slides_playing);
        let ticks: Vec<MediaTick> = self
            .studio
            .media_controls()
            .map(|(id, control)| {
                let state = control.state();
                playing |= state == State::Playing;
                let step = MEDIA_TICK.as_millis() as u64;
                let cursor = u64::try_from(control.cursor().as_millis()).unwrap_or(u64::MAX);
                MediaTick {
                    id,
                    state: match state {
                        State::Playing => 0,
                        State::Paused => 1,
                        State::Cued => 2,
                        State::Ended => 3,
                        State::Unavailable => 5,
                        _ => 4,
                    },
                    cursor_ms: u32::try_from(cursor / step * step).unwrap_or(u32::MAX),
                    duration_ms: control
                        .duration()
                        .map_or(0, |d| u32::try_from(d.as_millis()).unwrap_or(u32::MAX)),
                    index: -1,
                    count: 0,
                }
            })
            .chain(slides)
            .collect();
        playing |= slides_playing;
        self.publish_media_states(&ticks);
        if self.slides_follow > 0 {
            self.slides_follow -= 1;
            playing = true;
        }
        // A film that goes on air starts on a later render tick (ADR-0200 d13).
        playing |= self.media_sent.take_follow();
        if self.media_sent.ticks.as_ref() != Some(&ticks) {
            self.media_sent.ticks = Some(ticks.clone());
            notify(Update::Media(ticks));
        }
        playing.then_some(MEDIA_TICK)
    }

    /// `browser.reload` and `browser.run_script`: a message to the source's running
    /// page. No running page is `conflict` with reason `browser_not_running`; an
    /// agent cannot wake a hidden page (ADR-0132 decision 5, ADR-0149 decision 7).
    pub(super) fn browser_message(
        &mut self,
        source: u32,
        message: &rbs_sources::BrowserMessage,
    ) -> Result<(), ApiError> {
        if self
            .studio
            .browser_control(SourceId::from_raw(source), message)
        {
            return Ok(());
        }
        Err(self.browser_refusal(source))
    }

    /// Why a message to `source`'s page was not sent: `not_found` when it is not a
    /// browser source, else `conflict` with reason `browser_not_running`.
    pub(super) fn browser_refusal(&self, source: u32) -> ApiError {
        let browser = self
            .collection
            .source(SourceId::from_raw(source))
            .is_some_and(|s| s.type_id.as_str() == types::BROWSER_SOURCE);
        if !browser {
            return ApiError::new(
                ErrorKind::NotFound,
                format!("there is no browser source {source}"),
            );
        }
        let mut data = serde_json::Map::new();
        data.insert("reason".into(), "browser_not_running".into());
        ApiError::with_data(
            ErrorKind::Conflict,
            "the page is not running: it runs while a scene on Program or Preview shows it",
            data,
        )
    }

    /// `browser.input` (ADR-0132 decisions 6 and 9): the events, in order, to the
    /// source's running page. Checked first, so a bad event sends none of them. No
    /// running page is `conflict` with reason `browser_not_running`. Text is never
    /// logged.
    pub(super) fn browser_input(
        &mut self,
        source: u32,
        events: &[rbs_api::request::BrowserInputEvent],
    ) -> Result<(), ApiError> {
        if events.len() > rbs_api::request::BrowserInput::MAX_EVENTS {
            return Err(ApiError::new(
                ErrorKind::InvalidParams,
                format!(
                    "at most {} events per call",
                    rbs_api::request::BrowserInput::MAX_EVENTS
                ),
            ));
        }
        let wire = events
            .iter()
            .map(browser_input_event)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|why| ApiError::new(ErrorKind::InvalidParams, why.to_string()))?;
        let id = SourceId::from_raw(source);
        if !self.studio.browser_running(id) {
            // Not a browser source (`not_found`) or no running page (`conflict`).
            return Err(self.browser_refusal(source));
        }
        for event in wire {
            if !self
                .studio
                .browser_control(id, &rbs_sources::BrowserMessage::Input(event))
            {
                break;
            }
        }
        Ok(())
    }

    /// Forget sign-in (ADR-0132 decision 10): the source gets a new kept-profile id,
    /// so its page starts again signed out at once, and the old profile's directory is
    /// deleted once the page that used it has closed. One undo step, which brings back
    /// only the id: the profile itself is gone. `stop_first` is `restart`
    /// (protocol 1.101, which the desktop app's button sends): a running page restarts
    /// with the new profile; without it a running page is refused with `busy`
    /// (decision 9). The caller applies the collection.
    pub(super) fn forget_sign_in(
        &mut self,
        id: SourceId,
        stop_first: bool,
    ) -> Result<(), ApiError> {
        let Some(source) = self
            .collection
            .source(id)
            .filter(|s| s.type_id.as_str() == types::BROWSER_SOURCE)
        else {
            return Err(ApiError::new(
                ErrorKind::NotFound,
                format!("there is no browser source {}", id.get()),
            ));
        };
        let (name, mut settings) = (source.name.clone(), source.settings.clone());
        let Some(old) = crate::browser_profiles::id_of(source).map(str::to_owned) else {
            return Err(ApiError::new(
                ErrorKind::InvalidParams,
                format!("{name} keeps no sign-in"),
            ));
        };
        if !stop_first && self.studio.browser_running(id) {
            return Err(ApiError::new(
                ErrorKind::Busy,
                format!("{name} is running: its sign-in is forgotten once the page stops"),
            ));
        }
        let new = crate::browser_profiles::new_id()
            .map_err(|e| ApiError::new(ErrorKind::Internal, e.to_string()))?;
        settings.insert(keys::PROFILE_ID.to_owned(), SettingValue::Text(new));
        let undo = self
            .collection
            .set_source_settings(id, settings)
            .map_err(|e| ApiError::new(ErrorKind::Internal, e.to_string()))?;
        self.edits
            .history
            .record(EditKind::SourceSettings, &name, 0, vec![undo]);
        if let Some(dir) = &self.profiles_dir {
            crate::browser_profiles::remove_soon(dir, &old);
        }
        Ok(())
    }

    /// Tries a source again with its stored settings. Only when a closed and reopened
    /// window is found by its hints is something edited: the source is re-pointed (one
    /// "retarget" undo step) and the caller applies the collection, which replaces the
    /// node; otherwise it is no edit and no undo step.
    pub(super) fn reload_source(&mut self, id: SourceId) -> Result<Reload, Refusal> {
        if self.collection.source(id).is_none() {
            return Err(Refusal::NotFound(Message::attribute_there_source(id.get())));
        }
        self.pickers.returns.forget_return(id);
        // A window that was closed and opened again has a new id: when the stored one
        // is gone, exactly one window of the same application with the same title is
        // taken instead (ADR-0077 decision 3b); otherwise nothing is guessed.
        if let Some(target) = self.window_by_hints(id)
            && self.retarget_source(id, &target)?
        {
            return Ok(Reload::Retargeted);
        }
        Ok(Reload::Restarted(self.studio.reload_source(id)))
    }

    /// The window a window source's hints name, when its stored target is no longer
    /// listed and exactly one listed window has the same application and title.
    pub(super) fn window_by_hints(&self, id: SourceId) -> Option<Target> {
        let source = self.collection.source(id)?;
        if SourceKind::of(&source.type_id) != Some(SourceKind::Window) {
            return None;
        }
        let text = |key: &str| match source.settings.get(key) {
            Some(SettingValue::Text(t)) => Some(t.as_str()),
            _ => None,
        };
        let (adapter, stored) = (text(keys::ADAPTER)?, text(keys::TARGET)?);
        let (app, title) = (source.hints.get(HINT_APP)?, source.hints.get(HINT_TITLE)?);
        match_by_hints(
            self.targets(SourceKind::Window),
            adapter,
            stored,
            app,
            title,
        )
    }

    /// Replaces a source's activity policy (ADR-0152). One undo step (recorded as a
    /// settings change). A value the source's type does not allow is refused as
    /// invalid; the same policy again changes nothing.
    pub(super) fn set_source_activity(
        &mut self,
        id: SourceId,
        activity: rbs_scene::activity::SourceActivity,
    ) -> Result<bool, Refusal> {
        let source = self
            .collection
            .source(id)
            .ok_or_else(|| Refusal::NotFound(Message::attribute_there_source(id.get())))?;
        let traits = rbs_sources::activity_traits(&source.type_id);
        // A value equal to the type's default is stored as no value, so the same
        // policy said either way changes nothing (window and API alike, ADR-0163).
        let activity = rbs_scene::activity::SourceActivity::new(
            activity.run.filter(|r| *r != traits.default_run),
            activity
                .on_return
                .filter(|r| Some(*r) != traits.default_on_return),
            activity.linger_s.filter(|l| *l > 0),
        );
        if !traits.allows(&activity) {
            return Err(Refusal::Invalid(
                Message::source_source_does_allow_activity(id.get()),
            ));
        }
        if source.activity == activity {
            return Ok(false);
        }
        let name = source.name.clone();
        let undo = self
            .collection
            .set_source_activity(id, activity)
            .map_err(|e| Refusal::of(&e))?;
        self.edits
            .history
            .record(EditKind::SourceSettings, &name, 0, vec![undo]);
        Ok(true)
    }

    /// Sets or clears a source region (ADR-0103). One undo step, not an item crop.
    /// A sound-only source is refused. When the picture size is known, a region
    /// that leaves no pixel is refused. The edited scene's first item keeps its place
    /// and takes the visible picture's aspect (ADR-0178).
    pub(super) fn set_capture_region(
        &mut self,
        id: SourceId,
        region: Option<SourceRegion>,
    ) -> Result<bool, Refusal> {
        self.set_capture_region_for(id, region, None)
    }

    /// [`Self::set_capture_region`] that re-fits `item` instead of the first item of
    /// the source in the edited scene when one is named (ADR-0204).
    pub(super) fn set_capture_region_for(
        &mut self,
        id: SourceId,
        region: Option<SourceRegion>,
        item: Option<ItemId>,
    ) -> Result<bool, Refusal> {
        match self.region_steps(id, region, item)? {
            Some((name, steps)) => {
                self.edits.history.record(EditKind::Region, &name, 0, steps);
                Ok(true)
            }
            None => Ok(false),
        }
    }

    /// Writes the region and the re-fit of `item` and returns the source's name and
    /// the undo records, without recording a history step. `None` when unchanged.
    pub(super) fn region_steps(
        &mut self,
        id: SourceId,
        region: Option<SourceRegion>,
        item: Option<ItemId>,
    ) -> Result<Option<(String, Vec<Undo>)>, Refusal> {
        let source = self
            .collection
            .source(id)
            .ok_or_else(|| Refusal::NotFound(Message::attribute_there_source(id.get())))?;
        if SourceKind::of(&source.type_id).is_some_and(|kind| kind.is_audio()) {
            return Err(Refusal::Invalid(Message::item_sound_source_has_picture()));
        }
        if let Some(region) = region
            && let Some(picture) = self.sizes.get(&id).copied()
            && region.size(picture).is_none()
        {
            return Err(Refusal::Invalid(Message::item_region_leaves_picture()));
        }
        if source.region == region {
            return Ok(None);
        }
        let name = source.name.clone();
        let undo = self
            .collection
            .set_source_region(id, region)
            .map_err(|e| Refusal::of(&e))?;
        let mut steps = vec![undo];
        // Set or cleared, the box keeps its place and takes the picture's aspect.
        if let Ok(Some(fit)) = self.fit_item_to_visible(id, item) {
            steps.push(fit);
        }
        Ok(Some((name, steps)))
    }

    /// The window commands of this concern, routed by `Host::command`.
    pub(super) fn source_edit_command(&mut self, c: Command, notify: &dyn Fn(Update)) {
        match c {
            Command::AddSample { sample } => {
                self.run_ui_api(
                    rbs_api::Command::SourceAddSample(rbs_api::request::AddSample { sample }),
                    notify,
                );
            }
            // Without its engine Browser leads to Settings › Add-ons and adds nothing
            // (ADR-0145 decision 8).
            Command::ApplyLook { source, item, look } => {
                self.run_ui_api(
                    rbs_api::Command::LookApply(rbs_api::request::ApplyLook {
                        source: source.get(),
                        item: item.map(ItemId::get),
                        look,
                    }),
                    notify,
                );
            }
            Command::PreviewFilter { filter, values } => {
                self.studio.preview_filter(filter, values);
            }
            Command::RestoreFilter(filter) => {
                self.studio.restore_filter(filter);
            }
            Command::OpenSyncMeasure(id) => self.open_sync_measure_window(id, notify),
            Command::CloseSyncMeasure => self.close_sync_measure_window(notify),
            Command::GrabThumbnails { kind, rows, max } => self.grab_thumbnails(kind, rows, max),
            Command::StopThumbnails => {
                self.pickers.thumbs.fetch_add(1, AtomicOrdering::AcqRel);
            }
            Command::OpenSourceSettings(id, true) => self.grab_region_preview(id, true),
            Command::OpenSourceSettings(id, false) => match self.source_settings_view(id) {
                Ok(view) => {
                    notify(Update::SourceSettings(view));
                    self.grab_region_preview(id, false);
                }
                Err(e) => notify(Update::Error(e.message().clone())),
            },
            Command::ListWindowAreas(id) => self.list_window_areas(id, false, notify),
            Command::CloseSourceSettings => {
                self.pickers
                    .region_grabs
                    .fetch_add(1, AtomicOrdering::AcqRel);
            }
            // The page's state picks the call (ADR-0168 decision 1): a reload of a page
            // that does not run opens it again, and a script with no page is quiet.
            Command::BrowserControl { id, message } => {
                use rbs_api::request as rq;
                use rbs_browser_ipc::control::Control;
                let source = id.get();
                let running = self.studio.browser_running(id);
                let call = match message {
                    Control::Reload { bypass_cache } if running => {
                        rbs_api::Command::BrowserReload(rq::BrowserReload {
                            source,
                            bypass_cache,
                        })
                    }
                    Control::Reload { .. } => {
                        rbs_api::Command::SourceReload(rq::ReloadSource { source })
                    }
                    Control::RunScript(script) if running => {
                        rbs_api::Command::BrowserRunScript(rq::BrowserRunScript { source, script })
                    }
                    _ => return,
                };
                self.run_ui_api(call, notify);
            }
            // Routed elsewhere by `Host::command`.
            _ => {}
        }
    }
}
