//! The Outputs global's values: the recording and stream forms of Settings, the
//! toolbar's record state and the canvas settings (split out of `push`, code-health K7).

use super::*;

impl StudioUi {
    /// The recording, stream form and canvas values of Settings and the toolbar.
    pub(super) fn push_outputs(&self, g: &Outputs<'_>) {
        g.set_rec_state(self.rec_state);
        g.set_rec_separate_names(self.separate_names.as_str().into());
        g.set_rec_separate_counts(self.separate_counts.as_str().into());
        g.set_rec_separate_videos(self.separate_videos as i32);
        g.set_rec_separate_limit(SEPARATE_VIDEO_LIMIT as i32);
        g.set_rec_separate_on(self.separate_files.enabled);
        g.set_rec_cursor_on(self.cursor_track.enabled);
        g.set_rec_cursor_render(self.cursor_track.render_at_stop);
        let sizes = rbs_app::option_lists::CURSOR_SIZES;
        g.set_rec_cursor_sizes(strings(sizes.shown_labels()));
        g.set_rec_cursor_size(sizes.index(self.cursor_track.layer_size));
        self.push_test_computer(g);
        g.set_out_separate(separate_line(&self.rec_separate).into());
        g.set_rec_file(
            self.rec_file
                .as_ref()
                .map(|(p, _)| file_name(p))
                .unwrap_or_default()
                .into(),
        );
        g.set_rec_note(self.rec_note.as_str().into());
        g.set_rec_note_bad(self.rec_note_bad);
        g.set_rec_unavailable(self.cannot_record.clone().unwrap_or_default().into());
        let canvases = match &self.vertical {
            Some(v) => vec![
                rbs_ui::text::show(&rbs_ui::text::Message::app_w_main_canvas_size(
                    self.canvas.width.to_string(),
                    self.canvas.height.to_string(),
                )),
                rbs_ui::text::show(&rbs_ui::text::Message::app_w_vertical_canvas_size(
                    v.size.width.to_string(),
                    v.size.height.to_string(),
                )),
            ],
            None => Vec::new(),
        };
        g.set_settings_canvases(strings(canvases));
        g.set_settings_canvas(match self.settings_canvas {
            OutputCanvas::Main => 0,
            OutputCanvas::Vertical => 1,
        });
        g.set_rec_form_idle(self.record_form_idle());
        g.set_st_form_idle(self.stream_form_idle());
        g.set_out_uses_main(
            self.settings_canvas == OutputCanvas::Vertical && self.vertical_profile.is_none(),
        );
        let p = self.record_form();
        g.set_out_media(i32::from(p.format.is_audio_only()));
        g.set_out_containers(strings(
            p.format.category().iter().map(|f| f.label().to_owned()),
        ));
        g.set_out_container(p.format.category_index() as i32);
        g.set_out_audio_only(p.format.is_audio_only());
        g.set_out_flac(p.format == Format::Flac);
        g.set_out_bit_depth(
            p.format
                .widths()
                .iter()
                .position(|b| *b == p.bit_depth)
                .unwrap_or(0) as i32,
        );
        self.push_audio_rows(g, p);
        g.set_rec_audio_only(self.profile.format.is_audio_only());
        g.set_vertical_audio_only(self.records_audio(OutputCanvas::Vertical));
        g.set_rec_button_audio(if self.rec_state == rec_state::OFF {
            self.profile.format.is_audio_only()
        } else {
            self.rec_file_audio
        });
        g.set_out_enc(self.encoder_data(output::RECORDING));
        let p = self.record_form();
        g.set_rec_project(match p.editor_project {
            None => 0,
            Some(EditorProject::Xmeml) => 1,
            Some(EditorProject::Fcpxml) => 2,
        });
        g.set_rec_marker_lead(p.markers.lead_ms as f32 / 1000.0);
        g.set_rec_marker_scenes(p.markers.scene_changes);
        g.set_rec_marker_stream(p.markers.stream_events);
        g.set_st_streaming(self.streaming_shows());
        g.set_st_main_shows(self.stream_shows(OutputCanvas::Main));
        g.set_rec_marker_pauses(p.markers.pause_markers);
        let canvas = self.settings_canvas_size();
        let rec_size = self.recording_output_size();
        let rec_sizes = output_size_options(canvas, rec_size);
        let rec_nest = output_nest(&rec_sizes, rec_size, canvas);
        g.set_out_same(rec_nest.same);
        g.set_out_portrait(canvas.1 > canvas.0);
        g.set_out_bands(choice_model(&rec_nest.bands));
        g.set_out_extras(choice_model(&rec_nest.extras));
        g.set_out_choice(rec_nest.index);
        g.set_out_value(rec_nest.value.into());
        g.set_out_long(output_long_side(rec_size, canvas) as i32);
        g.set_out_note(self.profile_note.as_str().into());
        let (encoder_line, video_line, audio_line, summary) = if p.format.is_audio_only() {
            let audio = audio_fact(p.format, p.bit_depth);
            (
                String::new(),
                String::new(),
                audio.to_owned(),
                format!(
                    "{} · audio only · {} · {}",
                    p.format.label(),
                    audio,
                    p.folder.display()
                ),
            )
        } else {
            let video = p.encoding().video_summary();
            let audio = format!("{} kbit/s", p.audio_kbps);
            (
                self.encoder_name(&p.encoding()),
                video.clone(),
                audio.clone(),
                format!(
                    "{} · {} · {} · audio {} · {}",
                    p.format.label(),
                    self.encoder_name(&p.encoding()),
                    video,
                    audio,
                    p.folder.display()
                ),
            )
        };
        g.set_out_summary(summary.into());
        g.set_out_kind(
            if p.format.is_audio_only() {
                format!("{} · audio only", p.format.label())
            } else {
                p.format.label().to_owned()
            }
            .into(),
        );
        g.set_out_encoder_name(encoder_line.into());
        g.set_out_video_line(video_line.into());
        g.set_out_audio_line(audio_line.into());
        g.set_out_where(p.folder.display().to_string().into());
        if g.get_out_folder_serial() != self.folder_serial as i32 {
            g.set_out_folder(self.record_form().folder.display().to_string().into());
            g.set_out_folder_serial(self.folder_serial as i32);
        }
        let canvas_nest = self.canvas_nest();
        g.set_canvas_bands(choice_model(&canvas_nest.bands));
        g.set_canvas_extras(choice_model(&canvas_nest.extras));
        g.set_canvas_choice(canvas_nest.index);
        g.set_canvas_value(canvas_nest.value.into());
        g.set_canvas_width(self.canvas.width as i32);
        g.set_canvas_height(self.canvas.height as i32);
        g.set_canvas_portrait(self.canvas.height > self.canvas.width);
        g.set_canvas_label(format!("{} × {}", self.canvas.width, self.canvas.height).into());
        g.set_canvas_rates(strings(RATES.iter().map(|r| format!("{r}"))));
        g.set_canvas_rate(
            RATES
                .iter()
                .position(|r| *r == self.canvas.fps)
                .unwrap_or(0) as i32,
        );
        g.set_canvas_rate_default(
            RATES
                .iter()
                .position(|r| *r == CanvasProfile::new().fps)
                .unwrap_or(0) as i32,
        );
        g.set_canvas_restarting(self.canvas_restarting);
        g.set_canvas_note(self.canvas_note.as_str().into());
    }
}
