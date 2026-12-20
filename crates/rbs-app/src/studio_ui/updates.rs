//! The larger arms of `StudioUi::apply`: one method per kind of update from the
//! control thread.

use rbs_app::host_text::text;
use rbs_app::stream_destinations::Destinations;
use rbs_app::studio_host::{SourceSettingsView, VerticalState, WindowChoice};
use rbs_ui::text::Message;

use super::*;

impl StudioUi {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn apply_started(
        &mut self,
        preview: Option<rbs_gpu::share::PreviewEndpoint>,
        kinds: Vec<SourceKind>,
        notes: Vec<String>,
        encoders: Vec<EncoderInfo>,
        cannot_record: Option<rbs_ui::text::Message>,
        display: Option<MainDisplay>,
        out: &mut Applied,
    ) {
        self.display = display;
        self.encoders = encoders;
        self.cannot_record = cannot_record.map(|m| host_text(&m));
        self.encoders_ready = false;
        for n in notes {
            rbs_core::info!(Area::Studio, "{n}");
        }
        self.state = 1;
        self.send(Command::SetProfile(self.profile.clone()));
        self.send(Command::SetStreamProfile(self.stream.clone()));
        self.send_vertical_profiles();
        self.refresh_library();
        self.kind_list = kinds;
        let rows: Vec<KindData> = self
            .kind_list
            .iter()
            .enumerate()
            .map(|(index, k)| KindData {
                code: index as i32,
                label: k.shown_label().into(),
            })
            .collect();
        self.kinds.set_vec(rows);
        self.preview_offered = preview.is_some();
        out.preview = Some(preview);
    }

    pub(super) fn apply_canvas(
        &mut self,
        preview: Option<rbs_gpu::share::PreviewEndpoint>,
        size: rbs_core::media::Size,
        fps: rbs_core::timing::FrameRate,
        out: &mut Applied,
    ) {
        self.canvas_restarting = false;
        let running = (size.width, size.height, whole_fps(fps));
        if running != (self.canvas.width, self.canvas.height, self.canvas.fps) {
            // Refused: keep what runs (the error says why).
            self.canvas = CanvasProfile {
                width: size.width,
                height: size.height,
                fps: whole_fps(fps),
                ..self.canvas
            };
        }
        out.preview = Some(preview);
    }

    pub(super) fn apply_stream_key(
        &mut self,
        vertical: bool,
        result: Result<bool, rbs_ui::text::Message>,
    ) {
        match result {
            Ok(saved) => {
                if vertical {
                    let v = self.vertical_stream.get_or_insert_with(StreamProfile::new);
                    v.key_saved = saved;
                    self.key_serial += 1;
                    self.save_vertical_stream();
                } else {
                    self.stream.key_saved = saved;
                    self.key_serial += 1;
                    self.save_stream();
                }
            }
            Err(why) => self.stream_note = host_text(&why),
        }
    }

    pub(super) fn studio_failed(&mut self, why: String, out: &mut Applied) {
        out.camera = Some(None);
        self.state = 2;
        self.cannot_record = Some(text(&Message::app_sn_studio_stopped(why.as_str())));
        // The studio's shutdown ended the vertical outputs too.
        self.vertical_rec = VerticalOut::Off;
        self.vertical_st = VerticalOut::Off;
        if self.rec_state != rec_state::OFF {
            // The studio's shutdown closed the file.
            self.rec_state = rec_state::OFF;
            if let Some((p, _)) = self.rec_file.take() {
                self.set_note(
                    text(&Message::app_sn_recording_stopped(
                        Message::error_detail(why.as_str()),
                        &p,
                    )),
                    true,
                );
            }
        }
        if self.st_state != st_state::OFF {
            self.st_state = st_state::OFF;
            self.st_live = None;
            self.st_link = Link::default();
            self.st_note = text(&Message::app_sn_stream_stopped(why.as_str()));
            self.st_bad = true;
        }
        self.failure = why.clone();
        out.error = Some(text(&Message::app_sn_studio_stopped(why.as_str())));
    }

    pub(super) fn vertical_changed(&mut self, v: Option<VerticalState>, out: &mut Applied) {
        if v.is_none() {
            self.settings_canvas = OutputCanvas::Main;
            self.folder_serial += 1;
            self.server_serial += 1;
            self.vertical_preview_ready = false;
            self.vertical_preview_failed = false;
        } else if self.vertical.is_none() && self.vertical_known {
            out.vertical_added = true;
        }
        // A drag on the old canvas gets no answer it can use.
        if self.vertical.map(|o| (o.canvas, o.size)) != v.map(|n| (n.canvas, n.size)) {
            self.vedit.reset();
        }
        self.vertical = v;
        self.vertical_known = true;
        self.refresh_marks();
    }

    pub(super) fn scenes_changed(&mut self, list: SceneList, out: &mut Applied) {
        if self.strips.master_audio != list.master {
            self.strips.master_audio = list.master;
            self.show_master();
        }
        self.glide = list.glide;
        self.transition = list.transition;
        let ms = |v: Option<u32>| v.map_or(-1, |v| i32::try_from(v).unwrap_or(i32::MAX));
        self.stinger = StingerView {
            name: list
                .transition
                .stinger
                .source
                .and_then(|id| list.sources.iter().find(|s| s.id == id))
                .map(|s| s.name.clone())
                .unwrap_or_default(),
            found_ms: ms(list.stinger_cut_found_ms),
            length_ms: ms(list.stinger_length_ms),
            looking: list.stinger_looking,
            alpha_unsupported: list.stinger_alpha_unsupported,
        };
        self.load_filters_once();
        // A removed scene's remembered picture goes with it (ADR-0251 decision 7).
        self.scene_pictures
            .retain(|id| list.scenes.iter().any(|s| s.id.get() == id));
        let data = self.scene_rows(&list);
        set_rows(&self.scenes, data);
        self.hold_scenes = list
            .hold_scenes
            .clone()
            .map(|rows| rows.into_iter().map(|r| (r.id, r.name)).collect());
        let studio = list.preview.is_some();
        if studio != self.studio_mode {
            self.studio_mode = studio;
            out.studio_mode_started = studio;
            // The picture handles move between the panels; the vertical
            // picture is not edited in studio mode.
            self.selected = -1;
            self.vedit.reset();
            self.refresh_marks();
        }
        let marked: Vec<_> = list
            .sources
            .iter()
            .filter(|s| !s.record_separately.is_none())
            .collect();
        self.separate_names = marked
            .iter()
            .map(|s| s.name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        let (mut videos, mut images, mut sounds) = (0usize, 0usize, 0usize);
        for s in &marked {
            let mark = s.record_separately;
            if mark.video {
                let still = matches!(s.kind, Some(SourceKind::Image | SourceKind::Color));
                if still && mark.video_as != VideoAs::Video {
                    images += 1;
                } else {
                    videos += 1;
                }
            }
            sounds += usize::from(mark.audio);
        }
        self.separate_videos = videos;
        self.separate_counts = [
            (videos > 0).then(|| text(&Message::app_w_n_videos(videos))),
            (images > 0).then(|| text(&Message::app_w_n_images(images))),
            (sounds > 0).then(|| text(&Message::app_w_n_sounds(sounds))),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
        let was_own = self.scene_levels().is_some();
        self.scene_list = Some(list);
        if self.scene_levels().is_some() != was_own {
            self.mark_scene_levels();
        }
        self.refresh_existing();
        self.refresh_global_existing();
    }

    pub(super) fn source_settings_changed(&mut self, view: SourceSettingsView) {
        let (mut data, choices) = source_settings_data(&view, self.canvas.fps);
        // The item this window edits is the placement selected when it opened, on
        // the canvas Properties edited then (ADR-0204 decision 4, ADR-0189).
        if let Some((item, canvas)) = self.source_settings_view.1
            && let Some(row) = self
                .rows
                .iter()
                .find(|r| r.id == view.id && r.item.get() == item)
            && let Some(layout) = match canvas {
                OutputCanvas::Main => row.layout,
                OutputCanvas::Vertical => row.vertical_layout,
            }
        {
            data.has_item = true;
            data.crop_l = layout.crop.left as i32;
            data.crop_t = layout.crop.top as i32;
            data.crop_r = layout.crop.right as i32;
            data.crop_b = layout.crop.bottom as i32;
        }
        self.source_settings.set_vec(vec![data]);
        self.source_settings_view.0 = Some(choices);
    }

    pub(super) fn window_areas(&mut self, id: SourceId, result: Result<Vec<WindowChoice>, String>) {
        if let Some(mut row) = self.source_settings.row_data(0)
            && row.id == id.get() as i32
        {
            match result {
                Ok(list) => {
                    row.windows_note = if list.is_empty() {
                        rbs_ui::text::show(
                            &rbs_ui::text::Message::app_w_no_window_is_on_this_display(),
                        )
                        .into()
                    } else {
                        SharedString::default()
                    };
                    let label = |w: &WindowChoice| -> SharedString {
                        if w.app.is_empty() {
                            w.title.as_str().into()
                        } else {
                            format!("{} \u{2013} {}", w.app, w.title).into()
                        }
                    };
                    row.window_labels =
                        ModelRc::new(VecModel::from(list.iter().map(label).collect::<Vec<_>>()));
                    row.windows = ModelRc::new(VecModel::from(
                        list.iter()
                            .map(|w| WindowAreaData {
                                label: label(w),
                                x: w.x as i32,
                                y: w.y as i32,
                                w: w.width as i32,
                                h: w.height as i32,
                            })
                            .collect::<Vec<_>>(),
                    ));
                }
                Err(why) => {
                    row.windows = ModelRc::default();
                    row.window_labels = ModelRc::default();
                    row.windows_note = why.into();
                }
            }
            self.source_settings.set_row_data(0, row);
        }
    }

    pub(super) fn region_preview(
        &mut self,
        id: SourceId,
        picture: Option<rbs_capture::RegionGrab>,
    ) {
        if let Some(mut row) = self.source_settings.row_data(0)
            && row.id == id.get() as i32
        {
            if let Some(grab) = picture {
                if row.pic_w <= 0 || row.pic_h <= 0 {
                    row.pic_w = grab.width() as i32;
                    row.pic_h = grab.height() as i32;
                }
                let buffer = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
                    grab.rgba(),
                    grab.width(),
                    grab.height(),
                );
                row.region_preview = slint::Image::from_rgba8(buffer);
                row.has_region_preview = true;
            } else {
                row.has_region_preview = false;
            }
            self.source_settings.set_row_data(0, row);
        }
    }

    pub(super) fn vertical_recording(&mut self, r: RecordingUpdate, out: &mut Applied) {
        match &r {
            RecordingUpdate::Started { .. } => {
                self.rec_pause[1] = None;
                self.vertical_rec = VerticalOut::On;
                self.vertical_rec_since = Some(Instant::now());
            }
            RecordingUpdate::Stopped { .. } => {
                self.rec_pause[1] = None;
                self.vertical_rec = VerticalOut::Off;
                self.vertical_rec_since = None;
            }
            // A refused start leaves a running one running.
            RecordingUpdate::NotStarted(_) => {
                if self.vertical_rec == VerticalOut::Starting {
                    self.vertical_rec = VerticalOut::Off;
                }
            }
        }
        let why = match r {
            RecordingUpdate::NotStarted(why) => Some(text(&why)),
            RecordingUpdate::Stopped { failure, .. } => failure.map(|f| text(&f)),
            _ => None,
        };
        if let Some(why) = why {
            out.error = Some(vertical_why(&why));
        }
    }

    pub(super) fn vertical_stream(&mut self, u: StreamUpdate, out: &mut Applied) {
        match &u {
            StreamUpdate::Started { .. } => {
                self.vertical_st = VerticalOut::On;
                self.vertical_st_since = Some(Instant::now());
                self.vertical_st_connected = false;
            }
            StreamUpdate::Ended { .. } => {
                self.st_hold[1] = None;
                self.vertical_st = VerticalOut::Off;
                self.vertical_st_since = None;
                self.vertical_st_connected = false;
            }
            StreamUpdate::NotStarted(_) | StreamUpdate::NoKey => {
                if self.vertical_st == VerticalOut::Starting {
                    self.vertical_st = VerticalOut::Off;
                }
            }
            StreamUpdate::Link(link) => self.vertical_st_connected = link.connected,
        }
        let why = match u {
            StreamUpdate::NotStarted(why) => Some(text(&why)),
            StreamUpdate::NoKey => {
                Some("no stream key is saved for the vertical stream".to_owned())
            }
            StreamUpdate::Ended { failure, .. } => failure.map(|f| text(&f)),
            _ => None,
        };
        if let Some(why) = why {
            out.error = Some(vertical_why(&why));
        }
    }

    pub(super) fn stream_destinations(&mut self, d: Destinations) {
        // `stream.destination.set_enabled`. A section this version must not
        // overwrite (written by a newer RBS) stays; the control thread gets
        // the copy in use back.
        if self.destinations_note.is_empty() {
            self.destinations = d;
            self.save_destinations();
        } else {
            self.send(Command::SetStreamDestinations(
                self.destinations.clone(),
                !self.destinations_note.is_empty(),
            ));
        }
    }

    pub(super) fn show_stats(&mut self, stats: Stats) {
        let rows: Vec<StatRow> = stat_lines(&stats)
            .into_iter()
            .map(|l| StatRow {
                heading: l.heading,
                label: l.label.into(),
                value: l.value.into(),
                bad: l.bad,
            })
            .collect();
        set_rows(&self.stats, rows);
    }
}

thread_local! {
    /// The main canvas then the vertical canvas as width, height, width, height (0 where there is
    /// none): what the picture panels frame with a faint line. One per UI thread.
    static CANVAS_SIZES: Rc<VecModel<i32>> = Rc::new(VecModel::from(vec![0; 4]));
    /// The main preview's zoom in percent, 0 at Fit (ADR-0228); one entry.
    /// Where the zoomed picture is inside the panel content: x, y, width, height (all 0
    /// at Fit); the faint frame round the canvas follows it.
    pub(super) static ZOOM_VIEW: Rc<VecModel<f32>> = Rc::new(VecModel::from(vec![0.0; 4]));
    pub(super) static ZOOM_PERCENT: Rc<VecModel<i32>> = Rc::new(VecModel::from(vec![0]));
}

impl StudioUi {
    /// Gives a window's `Studio` global the selection marks and the canvas sizes.
    pub(super) fn attach_marks(&self, g: &Globals<'_>) {
        g.set_marks(ModelRc::from(self.marks.clone()));
        g.set_vertical_marks(ModelRc::from(self.vertical_marks.clone()));
        g.set_canvas_sizes(ModelRc::from(CANVAS_SIZES.with(Rc::clone)));
        g.set_zoom_view(ModelRc::from(ZOOM_VIEW.with(Rc::clone)));
        g.set_zoom_percent(ModelRc::from(ZOOM_PERCENT.with(Rc::clone)));
    }

    /// Tells the picture panels the canvases' sizes (run with the marks, which every layout change
    /// refreshes).
    pub(super) fn refresh_canvas_sizes(&self) {
        let [mw, mh] = self.canvas_px();
        let [vw, vh] = self.vertical_px().unwrap_or([0.0, 0.0]);
        CANVAS_SIZES.with(|m| {
            for (i, v) in [mw, mh, vw, vh].into_iter().enumerate() {
                if m.row_data(i) != Some(v as i32) {
                    m.set_row_data(i, v as i32);
                }
            }
        });
    }
}
