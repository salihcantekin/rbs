//! Builds one Slint `SourceData` row from a studio `SourceRow`.

use super::*;

pub(super) mod show_style;

impl StudioUi {
    pub(super) fn build_source_row(
        &mut self,
        i: usize,
        r: &SourceRow,
        pictures: &[usize],
        sounds: &[(u32, String)],
    ) -> SourceData {
        let (status, ok) = source_look::row_status(r);
        // Properties shows the layout of the canvas it edits.
        let shown = self.props_layout(r);
        let (x, y, w, h) = shown.map_or((0.0, 0.0, 0.0, 0.0), |l| {
            (l.position[0], l.position[1], l.size[0], l.size[1])
        });
        let style = shown.map(|l| l.style).unwrap_or_default();
        let crop = shown.map(|l| l.crop).unwrap_or_default();
        // Scroll: the layout's, else the one kept while off, else a new one.
        let scroll_on = shown.is_some_and(|l| l.scroll.is_some());
        let scroll = shown
            .and_then(|l| l.scroll)
            .or_else(|| self.scroll_kept.get(&(r.id.get() as i32)).copied())
            .unwrap_or(Scroll::new(ScrollDirection::Left, NEW_SCROLL_SPEED));
        let scroll_paused = match self.props_canvas(r) {
            OutputCanvas::Vertical => r.scroll_paused[1],
            _ => r.scroll_paused[0],
        };
        let (shape, radius) = match style.shape {
            Shape::Circle => (1, 0.0),
            Shape::Ellipse => (2, 0.0),
            Shape::Triangle => (3, 0.0),
            Shape::Arrow => (4, 0.0),
            Shape::Rectangle { radius } => (0, radius),
            _ => (0, 0.0),
        };
        // Turning a border on starts from these.
        let border = style
            .border
            .unwrap_or(Border::new(DEFAULT_BORDER_WIDTH, [255, 255, 255, 255]));
        let (filters, selected_filter) = self.filter_ui.data(r, sounds, &self.permissions);
        let (media_state, media_pos_ms, media_len_ms) = self.live.media_fields(r.id.get() as i32);
        let (perm_kind, perm_action) = self.permission_fix(r);
        let (media_start_ms, media_end_ms) = media_range(r.media.as_ref());
        let fill_text = if r.fill.is_empty() {
            "#ffffff"
        } else {
            r.fill.as_str()
        };
        let [red, green, blue, alpha] =
            rbs_api::types::parse_color(fill_text).unwrap_or([255, 255, 255, 255]);
        let zoom = scene_zoom(r.picture, r.region, crop);
        let d = SourceData {
            zoom: zoom.factor,
            zoom_cx: zoom.centre[0],
            zoom_cy: zoom.centre[1],
            perm_kind,
            perm_action,
            act_on: r.activity.is_some(),
            act_run: activity_choice::run_index(r.kind, r.activity),
            act_return: activity_choice::return_index(r.kind, r.activity),
            act_linger: activity_choice::linger_index(r.activity),
            act_warm_up: activity_choice::warm_up_text(r.activity).into(),
            media_start_ms,
            media_end_ms,
            media_state,
            media_pos_ms,
            media_len_ms,
            id: r.id.get() as i32,
            name: r.name.as_str().into(),
            kind: r
                .kind
                .map_or_else(
                    || rbs_ui::text::show(&rbs_ui::text::Message::app_w_unknown_type()),
                    |k| k.label().to_owned(),
                )
                .into(),
            browser: r.kind == Some(SourceKind::Browser),
            kind_code: r
                .kind
                .and_then(|k| SourceKind::ALL.iter().position(|a| *a == k))
                .map_or(-1, |i| i as i32),
            icon: source_icon(r.kind).into(),
            status: status.into(),
            ok,
            picture: r.layout.is_some(),
            visible: r.visible,
            x,
            y,
            w,
            h,
            // Rows are top first.
            can_up: r.layout.is_some() && pictures.first().is_some_and(|f| *f < i),
            can_down: r.layout.is_some() && pictures.last().is_some_and(|l| *l > i),
            shape,
            radius,
            scroll_on,
            scroll_dir: SCROLL_DIRECTIONS.index(scroll.direction),
            scroll_speed: scroll.speed,
            scroll_gap: scroll.gap,
            scroll_repeat: SCROLL_REPEATS.index(scroll.repeat),
            scroll_start: SCROLL_STARTS.index(scroll.start),
            scroll_return: SCROLL_RETURNS.index(scroll.on_return),
            scroll_fade: scroll.fade,
            scroll_paused: scroll_on && scroll_paused,
            border: style.border.is_some(),
            border_width: border.width,
            border_look: border_style::look(&border),
            background: style.background.is_some(),
            background_look: border_style::background_look(style.background.as_ref()),
            crop_l: crop.left as i32,
            crop_t: crop.top as i32,
            crop_r: crop.right as i32,
            crop_b: crop.bottom as i32,
            pic_w: r.picture.map_or(0, |p| p.0 as i32),
            pic_h: r.picture.map_or(0, |p| p.1 as i32),
            locked: r.locked,
            flip_h: shown.is_some_and(|l| l.flip_state().horizontal),
            flip_v: shown.is_some_and(|l| l.flip_state().vertical),
            rotation: shown.map_or(0.0, |l| l.rotation),
            opacity: shown.map_or(1.0, |l| l.opacity),
            audio: r.kind.is_some_and(SourceKind::is_audio),
            muted: r.heard.unwrap_or(r.audio).muted,
            volume: fader::position_of(r.heard.unwrap_or(r.audio).volume),
            volume_text: fader::volume_text(r.heard.unwrap_or(r.audio).volume).into(),
            filters,
            selected_filter,
            sync_offset: r.audio.sync_offset_ms,
            record_separately: record_shown(r),
            record_choice: match r.kind {
                Some(SourceKind::Image | SourceKind::Color) => 1,
                Some(SourceKind::Media) => 2,
                _ => 0,
            },
            record_form: record_form(r),
            // Properties › Sound edits what the Mixer does (ADR-0091): the program
            // scene's own level while it keeps its own.
            scene_level: self.levels_edit(r),
            scene_entry: r.heard.is_some(),
            own_volume_text: fader::volume_text(r.audio.volume).into(),
            device_peers: r.device_peers.join(", ").into(),
            peer_count: r.device_peers.len() as i32,
            global: r.global,
            also_in: r.also_in.join(", ").into(),
            in_globals: r.in_globals,
            places: (1 + r.also_in.len() + usize::from(r.in_globals)) as i32,
            custom_glide: r.glide.is_some(),
            glide_duration: r.glide.map(|g| g.duration_ms as i32).unwrap_or(400),
            glide_easing: r.glide.map_or(1, |g| EASING.index(g.easing)),
            solid: r.kind == Some(SourceKind::Color),
            fill: fill_text.into(),
            fill_swatch: slint::Color::from_argb_u8(alpha, red, green, blue),
            filled: r.filled,
            item_id: r.item.get() as i32,
            cap_has: r.cap_has,
            cap_l: r.cap_l as i32,
            cap_t: r.cap_t as i32,
            cap_r: r.cap_r as i32,
            cap_b: r.cap_b as i32,
            chrome_on: r.chrome_on,
            chrome_t: r.chrome_t as i32,
            chrome_r: r.chrome_r as i32,
            chrome_b: r.chrome_b as i32,
            chrome_l: r.chrome_l as i32,
            chrome_fill: r.chrome_fill as i32,
            has_work_rect: r.has_work_rect,
            show_for_ms: r.show_for_ms as i32,
            cue_remaining_ms: self.live.cue_left(r.item).0,
            cue_leaving: self.live.cue_left(r.item).1,
            ..source_look::base_data(r)
        };
        let d = show_style::with_show_style(d, r.show_style.as_ref());
        slides::fill(d, r, &self.live.media, &mut self.filter_ui)
    }
}

/// The zoom of the item's crop against the region's rectangle (ADR-0242), 1x at the
/// middle while the picture size is not known.
fn scene_zoom(
    picture: Option<(u32, u32)>,
    region: Option<rbs_scene::SourceRegion>,
    crop: rbs_scene::model::Crop,
) -> rbs_scene::ZoomView {
    let off = rbs_scene::ZoomView {
        factor: 1.0,
        centre: [0.5, 0.5],
    };
    let Some(picture) = picture else {
        return off;
    };
    let base = rbs_scene::VisibleArea::new(region, rbs_scene::model::Crop::default())
        .rect(picture)
        .unwrap_or([0, 0, picture.0, picture.1]);
    let current = rbs_scene::VisibleArea::new(region, crop).rect(picture);
    rbs_scene::zoom_aspect(base, current).map_or(off, |a| {
        rbs_scene::zoom_of(base, a, current.unwrap_or(base))
    })
}

#[cfg(test)]
mod zoom_tests {
    use super::*;

    #[test]
    fn the_row_zoom_is_read_from_the_crop_against_the_region() {
        let pic = Some((1920, 1080));
        assert_eq!(
            scene_zoom(None, None, rbs_scene::model::Crop::default()).factor,
            1.0
        );
        assert_eq!(
            scene_zoom(pic, None, rbs_scene::model::Crop::default()).factor,
            1.0
        );
        let z = scene_zoom(pic, None, rbs_scene::model::Crop::new(480, 270, 480, 270));
        assert!((z.factor - 2.0).abs() < 0.01 && (z.centre[0] - 0.5).abs() < 0.01);
        // Against a region the crop is read inside the region's rectangle.
        let region = Some(rbs_scene::SourceRegion::new(0, 0, 960, 540));
        let z = scene_zoom(pic, region, rbs_scene::model::Crop::new(0, 0, 1440, 810));
        assert!((z.factor - 2.0).abs() < 0.01, "{z:?}");
        assert!(z.centre[0] < 0.5);
    }
}
