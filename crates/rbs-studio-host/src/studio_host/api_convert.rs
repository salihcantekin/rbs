//! The control API's types from the host's and the scene model's, and back (ADR-0159 decision 8).

use super::*;
use rbs_scene::activity::OnReturn;
use rbs_ui::text::Message;

/// Frames per second, rounded to the nearest whole number.
pub(super) fn rounded_rate(fps: FrameRate) -> u32 {
    let rate = fps.per_second();
    (u64::from(rate.num()) + u64::from(rate.den()) / 2)
        .checked_div(u64::from(rate.den()))
        .map_or(0, |r| u32::try_from(r).unwrap_or(u32::MAX))
}

/// An estimate enum as the API's, through its wire name: a name the API types do
/// not know reads as their `Other`.
pub(super) fn api_enum<T: serde::de::DeserializeOwned>(name: &str) -> Option<T> {
    serde_json::from_value(serde_json::Value::String(name.to_owned())).ok()
}

pub(super) fn api_resource(r: rbs_record::estimate::Resource) -> api::EstimateResource {
    api_enum(r.as_str()).unwrap_or(api::EstimateResource::Other)
}

pub(super) fn api_level(l: rbs_record::estimate::Level) -> api::EstimateLevel {
    api_enum(l.as_str()).unwrap_or(api::EstimateLevel::Other)
}

/// A number the API may send: finite, else `None` (ADR-0087: never NaN or infinity).
pub(super) fn finite(v: f64) -> Option<f64> {
    v.is_finite().then_some(v)
}

/// `record.estimate`'s answer from the estimate (protocol 1.53). `at_most_now` is the
/// most separate video files a start opens now, when the plan has a picture template.
pub(super) fn api_estimate(
    e: &rbs_record::estimate::Estimate,
    at_most_now: Option<usize>,
) -> api::EstimateAnswer {
    use rbs_record::estimate as est;
    let track = |t: &est::TrackRef| api::EstimateTrack {
        source: t.source.get(),
        role: api_track_role(t.role),
    };
    let max = |m: &est::MaxTracks, now: Option<usize>| api::MaxTracks {
        count: m.count,
        limit: m.limit.map(api_resource),
        partial: m.partial,
        unknown: m.unknown.iter().copied().map(api_resource).collect(),
        at_most_now: now.map(|n| u32::try_from(n).unwrap_or(u32::MAX)),
        known_count: m.known_count,
    };
    api::EstimateAnswer {
        level: api_level(e.level),
        gate_level: api_level(e.gate_level),
        unknown: e.unknown.iter().copied().map(api_resource).collect(),
        resources: e
            .resources
            .iter()
            .map(|r| {
                let need = finite(r.need).unwrap_or(0.0);
                let limit = r.limit.and_then(finite);
                // A limit that is not a finite number is reported as unknown.
                let level = match (r.limit, limit) {
                    (Some(_), None) => Some(api::EstimateLevel::Unknown),
                    _ => r.level.map(api_level),
                };
                api::EstimateRow {
                    resource: api_resource(r.resource),
                    scope: r.scope.clone(),
                    need,
                    limit,
                    unit: api_enum(r.unit.as_str()).unwrap_or(api::EstimateUnit::Other),
                    level,
                    measured: r.measured,
                    calibrate: r.calibrate,
                }
            })
            .collect(),
        reasons: e
            .reasons
            .iter()
            .map(|r| api::EstimateReason {
                code: api_enum(r.code.as_str()).unwrap_or(api::EstimateCode::Other),
                resource: r.resource.map(api_resource),
                track: r.track.as_ref().map(track),
            })
            .collect(),
        max_tracks: api::MaxTracksByKind {
            video: max(&e.max_video, at_most_now),
            audio: max(&e.max_audio, None),
        },
        tracks: e
            .tracks
            .iter()
            .map(|t| api::TrackCost {
                source: t.track.source.get(),
                role: api_track_role(t.track.role),
                cost: t
                    .cost
                    .iter()
                    .filter_map(|(r, v)| Some((r.as_str().to_owned(), finite(*v)?)))
                    .collect(),
            })
            .collect(),
    }
}

/// `failed` with `data.reason` (protocol 1.100, ADR-0164 decision 3): the kind
/// stays, so an older client reads it as before.
pub(super) fn failed_because(reason: &str, message: impl Into<String>) -> ApiError {
    let mut data = serde_json::Map::new();
    data.insert("reason".into(), reason.into());
    ApiError::with_data(ErrorKind::Failed, message, data)
}

pub(super) fn failed(message: impl Into<String>) -> ApiError {
    ApiError::new(ErrorKind::Failed, message)
}

/// The control API's name of a kind (protocol 1.34 names the picture kinds too).
pub fn api_kind(k: SourceKind) -> Option<api::SourceKind> {
    Some(match k {
        SourceKind::Screen => api::SourceKind::Screen,
        SourceKind::Window => api::SourceKind::Window,
        SourceKind::Application => api::SourceKind::Application,
        SourceKind::Camera => api::SourceKind::Camera,
        SourceKind::AudioInput => api::SourceKind::AudioInput,
        SourceKind::SystemAudio => api::SourceKind::SystemAudio,
        SourceKind::ApplicationAudio => api::SourceKind::ApplicationAudio,
        SourceKind::Image => api::SourceKind::Image,
        SourceKind::Color => api::SourceKind::Color,
        SourceKind::Media => api::SourceKind::Media,
        SourceKind::Browser => api::SourceKind::Browser,
        SourceKind::Text => api::SourceKind::Text,
        SourceKind::Slideshow => api::SourceKind::Slideshow,
        SourceKind::Guest => api::SourceKind::Guest,
        SourceKind::Ndi => api::SourceKind::Ndi,
        // A kind without a short name (SRT, ADR-0275 decision 4) is addressed by its
        // type id only.
        _ => return None,
    })
}

/// The kind a request names with `kind`, `type_id` or both (protocol 1.137, ADR-0221
/// decision 6). Every type this server holds has a short name, so an id without one
/// is a type it does not have.
pub(super) fn named_kind(
    kind: Option<api::SourceKind>,
    type_id: Option<&str>,
) -> Result<api::SourceKind, ApiError> {
    match api::NamedType::of(kind, type_id) {
        Ok(api::NamedType::Kind(k)) => Ok(k),
        Ok(api::NamedType::Id(id)) => Err(ApiError::new(
            ErrorKind::InvalidParams,
            Message::source_there_source_type(id).english(),
        )),
        Err(text) => Err(ApiError::new(ErrorKind::InvalidParams, text)),
    }
}

/// The window's kind for a control API kind.
pub fn app_kind(k: api::SourceKind) -> SourceKind {
    match k {
        api::SourceKind::Screen => SourceKind::Screen,
        api::SourceKind::Window => SourceKind::Window,
        api::SourceKind::Application => SourceKind::Application,
        api::SourceKind::Camera => SourceKind::Camera,
        api::SourceKind::AudioInput => SourceKind::AudioInput,
        api::SourceKind::SystemAudio => SourceKind::SystemAudio,
        api::SourceKind::ApplicationAudio => SourceKind::ApplicationAudio,
        api::SourceKind::Image => SourceKind::Image,
        api::SourceKind::Color => SourceKind::Color,
        api::SourceKind::Media => SourceKind::Media,
        api::SourceKind::Browser => SourceKind::Browser,
        api::SourceKind::Text => SourceKind::Text,
        api::SourceKind::Slideshow => SourceKind::Slideshow,
        api::SourceKind::Guest => SourceKind::Guest,
        api::SourceKind::Ndi => SourceKind::Ndi,
    }
}

/// The control API's name of a look group. A group added after protocol 1.34 is `other`.
pub(super) fn api_look_group(group: rbs_scene::look::LookGroup) -> rbs_api::request::LookGroup {
    match group {
        rbs_scene::look::LookGroup::Color => rbs_api::request::LookGroup::Color,
        rbs_scene::look::LookGroup::Effect => rbs_api::request::LookGroup::Effect,
        rbs_scene::look::LookGroup::Shape => rbs_api::request::LookGroup::Shape,
        _ => rbs_api::request::LookGroup::Other,
    }
}

/// The control API's form of a style (ADR-0053).
pub fn api_style(s: &ItemStyle) -> api::ItemStyle {
    let (shape, radius) = match s.shape {
        Shape::Rectangle { radius } => (api::ShapeKind::Rectangle, radius),
        Shape::Circle => (api::ShapeKind::Circle, 0.0),
        Shape::Ellipse => (api::ShapeKind::Ellipse, 0.0),
        Shape::Triangle => (api::ShapeKind::Triangle, 0.0),
        Shape::Arrow => (api::ShapeKind::Arrow, 0.0),
        _ => (api::ShapeKind::Rectangle, 0.0),
    };
    api::ItemStyle {
        shape,
        radius,
        border: s.border.map(|b| api::StyleBorder {
            width: b.width,
            color: api::format_color(b.color),
            color2: b.gradient.map(|g| api::format_color(g.color2)),
            angle: b.gradient.map(|g| g.angle),
            anim: b
                .gradient
                .and_then(|g| g.motion)
                .map(|m| motion_name(m.kind)),
            anim_speed: b.gradient.and_then(|g| g.motion).map(|m| m.speed),
        }),
        shadow: s.shadow.map(|sh| api::StyleShadow {
            offset: sh.offset,
            blur: sh.blur,
            color: api::format_color(sh.color),
        }),
        background: s.background.map(|b| api::StyleBackground {
            color: api::format_color(b.color),
            color2: b.gradient.map(|g| api::format_color(g.color2)),
            angle: b.gradient.map(|g| g.angle),
            anim: b
                .gradient
                .and_then(|g| g.motion)
                .map(|m| motion_name(m.kind)),
            anim_speed: b.gradient.and_then(|g| g.motion).map(|m| m.speed),
        }),
    }
}

fn motion_name(kind: MotionKind) -> String {
    match kind {
        MotionKind::Slide => "slide".to_owned(),
        MotionKind::Rotate => "rotate".to_owned(),
    }
}

/// The API form of a scroll (ADR-0150).
pub fn api_scroll(s: &Scroll) -> api::ItemScroll {
    api::ItemScroll {
        direction: match s.direction {
            ScrollDirection::Right => api::ScrollDirection::Right,
            ScrollDirection::Up => api::ScrollDirection::Up,
            ScrollDirection::Down => api::ScrollDirection::Down,
            _ => api::ScrollDirection::Left,
        },
        speed: s.speed,
        gap: s.gap,
        repeat: match s.repeat {
            ScrollRepeat::Once => api::ScrollRepeat::Once,
            _ => api::ScrollRepeat::Loop,
        },
        start: match s.start {
            ScrollStart::Outside => api::ScrollStart::Outside,
            _ => api::ScrollStart::Inside,
        },
        fade: s.fade,
        ramp_ms: s.ramp_ms,
        on_return: match s.on_return {
            OnReturn::Continue => api::ScrollReturn::Continue,
            _ => api::ScrollReturn::Restart,
        },
    }
}

/// The scene's form of an API scroll; the error says what is out of range.
pub(super) fn scene_scroll(s: &api::ItemScroll) -> Result<Scroll, Refusal> {
    let direction = match s.direction {
        api::ScrollDirection::Left => ScrollDirection::Left,
        api::ScrollDirection::Right => ScrollDirection::Right,
        api::ScrollDirection::Up => ScrollDirection::Up,
        api::ScrollDirection::Down => ScrollDirection::Down,
    };
    let scroll = Scroll::new(direction, s.speed)
        .with_gap(s.gap)
        .with_repeat(match s.repeat {
            api::ScrollRepeat::Loop => ScrollRepeat::Loop,
            api::ScrollRepeat::Once => ScrollRepeat::Once,
        })
        .with_start(match s.start {
            api::ScrollStart::Inside => ScrollStart::Inside,
            api::ScrollStart::Outside => ScrollStart::Outside,
        })
        .with_fade(s.fade)
        .with_ramp_ms(s.ramp_ms)
        .with_on_return(match s.on_return {
            api::ScrollReturn::Restart => OnReturn::Restart,
            api::ScrollReturn::Continue => OnReturn::Continue,
        });
    if scroll.is_valid() {
        Ok(scroll)
    } else {
        Err(Refusal::Invalid(Message::item_scroll_numbers()))
    }
}

/// The motion of a border's gradient; `anim_speed` without `anim` is refused.
fn motion(b: &api::StyleBorder) -> Result<Option<GradientMotion>, Refusal> {
    motion_of(b.anim.as_deref(), b.anim_speed)
        .ok_or_else(|| Refusal::Invalid(Message::item_border_anim_values()))
}

/// A gradient motion from `anim` and `anim_speed`; `None` when they are refused.
fn motion_of(anim: Option<&str>, anim_speed: Option<f32>) -> Option<Option<GradientMotion>> {
    let kind = match anim {
        None if anim_speed.is_none() => return Some(None),
        Some("slide") => MotionKind::Slide,
        Some("rotate") => MotionKind::Rotate,
        _ => return None,
    };
    let speed = anim_speed.unwrap_or(GradientMotion::default_speed(kind));
    Some(Some(GradientMotion::new(kind, speed)))
}

/// The scene's form of an API style; the error says what is wrong.
pub(super) fn scene_style(s: &api::ItemStyle) -> Result<ItemStyle, Refusal> {
    let shape = match s.shape {
        api::ShapeKind::Rectangle => Shape::Rectangle { radius: s.radius },
        _ if s.radius != 0.0 => {
            return Err(Refusal::Invalid(Message::item_radius_only_shape_rectangle()));
        }
        api::ShapeKind::Circle => Shape::Circle,
        api::ShapeKind::Ellipse => Shape::Ellipse,
        api::ShapeKind::Triangle => Shape::Triangle,
        api::ShapeKind::Arrow => Shape::Arrow,
    };
    let color = |c: &str| {
        api::parse_color(c).ok_or_else(|| {
            Refusal::Invalid(Message::item_colour_rrggbb_rrggbbaa(format!("{:?}", c)))
        })
    };
    let border = match &s.border {
        Some(b) => {
            let gradient = match (&b.color2, b.angle) {
                (Some(c2), angle) => Some(
                    BorderGradient::new(color(c2)?, angle.unwrap_or(0.0)).with_motion(motion(b)?),
                ),
                (None, None) if b.anim.is_none() && b.anim_speed.is_none() => None,
                (None, _) => {
                    return Err(Refusal::Invalid(Message::item_border_needs_color2()));
                }
            };
            Some(Border::new(b.width, color(&b.color)?).with_gradient(gradient))
        }
        None => None,
    };
    let shadow = match &s.shadow {
        Some(sh) => Some(Shadow::new(sh.offset, sh.blur, color(&sh.color)?)),
        None => None,
    };
    let background = match &s.background {
        Some(b) => {
            let motion = motion_of(b.anim.as_deref(), b.anim_speed)
                .ok_or_else(|| Refusal::Invalid(Message::item_background_anim_values()))?;
            let gradient = match (&b.color2, b.angle) {
                (Some(c2), angle) => {
                    Some(BorderGradient::new(color(c2)?, angle.unwrap_or(0.0)).with_motion(motion))
                }
                (None, None) if motion.is_none() => None,
                (None, _) => {
                    return Err(Refusal::Invalid(Message::item_background_needs_color2()));
                }
            };
            Some(Background::new(color(&b.color)?).with_gradient(gradient))
        }
        None => None,
    };
    let style = ItemStyle::new(shape)
        .with_border(border)
        .with_shadow(shadow)
        .with_background(background);
    if style.is_valid() {
        Ok(style)
    } else {
        Err(Refusal::Invalid(Message::item_style_numbers()))
    }
}

pub(super) fn api_track_role(role: rbs_record::IsoRole) -> api::TrackRole {
    match role {
        rbs_record::IsoRole::Audio => api::TrackRole::Audio,
        rbs_record::IsoRole::Image => api::TrackRole::Image,
        _ => api::TrackRole::Video,
    }
}

pub(super) fn api_picture_form(form: VideoAs) -> api::PictureForm {
    match form {
        VideoAs::Video => api::PictureForm::Video,
        VideoAs::Image => api::PictureForm::Image,
        _ => api::PictureForm::Auto,
    }
}

/// Nanoseconds as milliseconds, to the microsecond (control API 1.77).
pub(super) fn ns_to_ms(ns: i64) -> f64 {
    (ns as f64 / 1_000.0).round() / 1_000.0
}

/// `info` with the counters of its source's audio input, when one runs (`source.list`,
/// protocol 1.77, ADR-0130 decision 9), and its last warm-up (protocol 1.98).
pub(super) fn with_input_counters(studio: &Studio, mut info: api::SourceInfo) -> api::SourceInfo {
    let id = SourceId::from_raw(info.id);
    if let Some(c) = studio.input_counters(id) {
        info.input_late_frames = Some(c.late_frames);
        info.input_resyncs = Some(c.resyncs);
    }
    // Live state like the counters (ADR-0152 decision 10): only `source.list` asks.
    info.warm_up_ms = studio
        .warm_up(id)
        .map(|d| u32::try_from(d.as_millis()).unwrap_or(u32::MAX));
    info.ndi = studio.ndi_status(id).map(|s| api::NdiStreamInfo {
        hx: s.link.hx,
        fps: s.link.fps,
        bit_rate: s.link.bit_rate,
        dropped: s.link.dropped + s.counts.jitter_late + s.counts.jitter_overflow,
        reason: s.link.reason,
    });
    info.srt = studio.srt_status(id).map(|s| api_srt(&s));
    info
}

/// An SRT source's live status as `source.list` carries it (protocol 1.172, ADR-0275
/// decision 10): state, reason and counters, never an address, port, stream id or
/// secret.
pub(super) fn api_srt(s: &rbs_sources::srt::SrtStatus) -> api::SrtStreamInfo {
    use rbs_sources::srt::SrtState as S;
    // The link counters describe a connection: shown only while connected, so a
    // listener whose sender just left shows no stale numbers (Mac device test).
    let live = s.state == S::Connected;
    api::SrtStreamInfo {
        state: match s.state {
            S::Connecting => api::SrtState::Connecting,
            S::Listening => api::SrtState::Listening,
            S::Connected => api::SrtState::Connected,
            S::Waiting => api::SrtState::Waiting,
            S::Refused => api::SrtState::Refused,
        },
        reason: s.reason.map(str::to_owned),
        detail: s.detail.map(str::to_owned),
        rtt_ms: s.rtt_ms.filter(|_| live),
        loss_permille: s.loss_permille.filter(|_| live),
        bit_rate: s.bitrate_bps.filter(|_| live),
        latency_ms: s.effective_latency_ms.filter(|_| live),
        open_listener: s.open_listener,
    }
}

pub(super) fn api_source(row: &SourceRow) -> api::SourceInfo {
    api::SourceInfo {
        item: Some(row.item.get()),
        layout: row.layout.map(|l| api::ItemLayout {
            position: l.position,
            size: l.size,
            rotation: l.rotation,
            crop: [l.crop.left, l.crop.top, l.crop.right, l.crop.bottom],
            opacity: l.opacity,
            style: api_style(&l.style),
            scroll: l.scroll.map(|s| api_scroll(&s)),
        }),
        picture_size: row.picture.map(|(w, h)| [w, h]),
        visible: row.visible,
        locked: row.locked,
        show_style: row.show_style.as_ref().map(api_show_style),
        volume: row.audio.volume,
        muted: row.audio.muted,
        mixer_hidden: row.audio.mixer_hidden,
        monitor: monitor::api_mode(row.audio.monitor),
        companion_of: row.companion_of.map(|c| c.get()),
        group: row.group.map(|g| g.get()),
        // 1.46's meaning: the main feed (a picture source's picture, anything
        // else's sound), so an older client's switch shows and clears that feed.
        // From the type's declared tracks (ADR-0221 decision 3): only a picture-only
        // type's main feed is its picture, as `set_record_separately` reads it.
        record_separately: if rbs_sources::source_type(&row.type_id)
            .is_some_and(|t| t.tracks == rbs_sources::Tracks::PICTURE)
        {
            row.record_separately.video
        } else {
            row.record_separately.audio
        },
        record_tracks: (!row.record_separately.is_none()).then(|| api::RecordTracks {
            video: row.record_separately.video,
            audio: row.record_separately.audio,
            video_as: api_picture_form(row.record_separately.video_as),
        }),
        filters: row.filters.iter().map(filters::api_row).collect(),
        sends: row
            .sends
            .iter()
            .map(|(bus, level)| rbs_api::request::SendLevel {
                bus: bus.clone(),
                level: *level,
            })
            .collect(),
        sync_offset_ms: row.audio.sync_offset_ms,
        glide: row.glide.map(api_glide_source),
        heard: row.heard.map(|h| api::Heard {
            volume: h.volume,
            muted: h.muted,
        }),
        filter_latency_ms: row.latency.map_or(0.0, |l| ns_to_ms(l.filter_latency_ns)),
        effective_offset_ms: row.latency.map_or(0.0, |l| ns_to_ms(l.heard_offset_ns)),
        uncompensated_ms: row.latency.map_or(0.0, |l| ns_to_ms(l.uncompensated_ns)),
        // Growing counters: only `source.list` reads them (`with_input_counters`), so
        // a row's change event is not sent on every block.
        input_late_frames: None,
        input_resyncs: None,
        warm_up_ms: None,
        ndi: None,
        srt: None,
        id: row.id.get(),
        name: row.name.clone(),
        kind: row.kind.and_then(api_kind),
        type_id: row.type_id.as_str().to_owned(),
        type_missing: row.type_missing,
        status: match &row.status {
            SourceStatus::Running => api::SourceStatus::Running,
            SourceStatus::Idle => api::SourceStatus::Idle,
            SourceStatus::Failed(why) => api::SourceStatus::Failed {
                reason: why.clone(),
            },
            // The typed state of protocol 1.20 (ADR-0077, decision 7).
            SourceStatus::Unavailable { fault, detail } => api::SourceStatus::Unavailable {
                fault: api_fault(*fault),
                detail: detail.clone(),
            },
        },
    }
}

pub(super) fn api_glide(g: rbs_scene::CollectionGlide) -> api::Glide {
    api::Glide {
        duration_ms: g.duration_ms,
        easing: api_easing(g.easing),
    }
}

pub(super) fn api_glide_source(g: rbs_scene::SourceGlide) -> api::Glide {
    api::Glide {
        duration_ms: g.duration_ms,
        easing: api_easing(g.easing),
    }
}

/// A one-off transition of `canvas.transition` or `scene.switch` (ADR-0128 decision
/// 13), refused when its duration is out of range.
pub(super) fn transition_once(
    p: rbs_api::request::TransitionOnce,
) -> Result<TransitionOnce, Refusal> {
    if let Some(ms) = p.duration_ms
        && ms > rbs_scene::MAX_GLIDE_MS
    {
        return Err(Refusal::Invalid(Message::item_duration_ms_must_most(
            &(rbs_scene::MAX_GLIDE_MS),
        )));
    }
    Ok(TransitionOnce::new(
        p.kind.map(scene_transition_kind),
        p.duration_ms,
    ))
}

pub(super) fn scene_transition_kind(k: api::TransitionKind) -> rbs_scene::TransitionKind {
    match k {
        api::TransitionKind::Cut => rbs_scene::TransitionKind::Cut,
        api::TransitionKind::Fade => rbs_scene::TransitionKind::Fade,
        api::TransitionKind::Move => rbs_scene::TransitionKind::Move,
        api::TransitionKind::Swipe => rbs_scene::TransitionKind::Swipe,
        api::TransitionKind::Slide => rbs_scene::TransitionKind::Slide,
        api::TransitionKind::Stinger => rbs_scene::TransitionKind::Stinger,
    }
}

pub(super) fn api_transition_kind(k: rbs_scene::TransitionKind) -> api::TransitionKind {
    match k {
        rbs_scene::TransitionKind::Cut => api::TransitionKind::Cut,
        rbs_scene::TransitionKind::Fade => api::TransitionKind::Fade,
        rbs_scene::TransitionKind::Swipe => api::TransitionKind::Swipe,
        rbs_scene::TransitionKind::Slide => api::TransitionKind::Slide,
        rbs_scene::TransitionKind::Stinger => api::TransitionKind::Stinger,
        _ => api::TransitionKind::Move,
    }
}

/// An item's show style as the API shows it (protocol 1.151, ADR-0252).
pub fn api_show_style(s: &rbs_scene::ShowStyle) -> api::ShowStyle {
    let motion = |m: &rbs_scene::ShowMotion| api::ShowMotion {
        kind: m.kind.clone(),
        duration_ms: m.duration_ms,
        easing: api_easing(m.easing),
        direction: api_direction(m.direction),
    };
    api::ShowStyle {
        enter: motion(&s.enter),
        exit: motion(&s.exit),
    }
}

/// The model style from `item.set_show_style` (protocol 1.151). The collection checks
/// the ranges.
pub fn scene_show_style(s: &api::ShowStyle) -> rbs_scene::ShowStyle {
    let motion = |m: &api::ShowMotion| {
        let mut out = rbs_scene::ShowMotion::new(&m.kind, m.duration_ms);
        out.easing = scene_easing(m.easing);
        out.direction = scene_direction(m.direction);
        out
    };
    rbs_scene::ShowStyle {
        enter: motion(&s.enter),
        exit: motion(&s.exit),
    }
}

fn scene_direction(d: api::SwipeDirection) -> rbs_scene::SwipeDirection {
    match d {
        api::SwipeDirection::Left => rbs_scene::SwipeDirection::Left,
        api::SwipeDirection::Right => rbs_scene::SwipeDirection::Right,
        api::SwipeDirection::Up => rbs_scene::SwipeDirection::Up,
        api::SwipeDirection::Down => rbs_scene::SwipeDirection::Down,
    }
}

fn api_direction(d: rbs_scene::SwipeDirection) -> api::SwipeDirection {
    match d {
        rbs_scene::SwipeDirection::Right => api::SwipeDirection::Right,
        rbs_scene::SwipeDirection::Up => api::SwipeDirection::Up,
        rbs_scene::SwipeDirection::Down => api::SwipeDirection::Down,
        _ => api::SwipeDirection::Left,
    }
}

pub(super) fn scene_easing(e: api::GlideEasing) -> rbs_scene::GlideEasing {
    match e {
        api::GlideEasing::Linear => rbs_scene::GlideEasing::Linear,
        api::GlideEasing::EaseInOut => rbs_scene::GlideEasing::EaseInOut,
    }
}

pub(super) fn scene_swipe(s: api::SwipeTransition) -> rbs_scene::SwipeSettings {
    rbs_scene::SwipeSettings {
        duration_ms: s.duration_ms,
        easing: scene_easing(s.easing),
        direction: scene_direction(s.direction),
    }
}

pub(super) fn api_swipe(s: rbs_scene::SwipeSettings) -> api::SwipeTransition {
    api::SwipeTransition {
        duration_ms: s.duration_ms,
        easing: api_easing(s.easing),
        direction: api_direction(s.direction),
    }
}

/// The collection's transition as `scene.list` shows it (protocol 1.81; the stinger
/// since 1.89).
/// A kind that is not installed shows its stored id and the missing flag (protocol
/// 1.137, ADR-0221 decision 11).
pub(super) fn api_transition(
    t: rbs_scene::CollectionTransition,
    missing: &rbs_scene::MissingTransitions,
    cut_found_ms: Option<u32>,
) -> api::Transition {
    let id = |kind: rbs_scene::TransitionKind, missing: &Option<String>| {
        missing
            .clone()
            .unwrap_or_else(|| api_transition_kind(kind).type_id().to_owned())
    };
    api::Transition {
        kind: api_transition_kind(t.kind),
        direct_kind: api_transition_kind(t.direct),
        kind_id: id(t.kind, &missing.kind),
        kind_missing: missing.kind.is_some(),
        direct_kind_id: id(t.direct, &missing.direct),
        direct_kind_missing: missing.direct.is_some(),
        fade: api::FadeTransition {
            duration_ms: t.fade.duration_ms,
            easing: api_easing(t.fade.easing),
            via: t
                .fade
                .via
                .map(|[r, g, b]| format!("#{r:02x}{g:02x}{b:02x}")),
        },
        swipe: api_swipe(t.swipe),
        slide: api_swipe(t.slide),
        stinger: api::StingerTransition {
            source: t.stinger.source.map(SourceId::get),
            cut_ms: t.stinger.cut_ms,
            cut_found_ms: t.stinger.source.and(cut_found_ms),
        },
    }
}

/// `#rrggbb` as bytes.
pub(super) fn parse_rgb(s: &str) -> Option<[u8; 3]> {
    let hex = s.strip_prefix('#')?;
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let byte = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
    Some([byte(0)?, byte(2)?, byte(4)?])
}

pub(super) fn api_easing(e: rbs_scene::GlideEasing) -> api::GlideEasing {
    match e {
        rbs_scene::GlideEasing::Linear => api::GlideEasing::Linear,
        // New variants map to today's default so an older app still talks.
        _ => api::GlideEasing::EaseInOut,
    }
}

/// The control API's name for a source fault.
pub(super) fn api_fault(fault: rbs_core::fault::SourceFault) -> api::SourceFault {
    use rbs_core::fault::SourceFault as F;
    match fault {
        F::TargetGone => api::SourceFault::TargetGone,
        F::PermissionDenied => api::SourceFault::PermissionDenied,
        F::Busy => api::SourceFault::Busy,
        _ => api::SourceFault::Other,
    }
}

/// `scene.list` and `scene.changed` (protocol 1.6).
pub(super) fn api_scenes(list: &SceneList) -> api::SceneList {
    api::SceneList {
        scenes: list
            .scenes
            .iter()
            .map(|s| api::SceneInfo {
                id: s.id.get(),
                name: s.name.clone(),
                own_audio: s.own_audio,
                active: s.active,
                transition_in: s.transition_in.map(|t| api::SceneTransition {
                    kind: t.kind.map(api_transition_kind),
                    duration_ms: t.duration_ms,
                }),
                transition_in_kind_id: s.transition_in_missing.clone().or_else(|| {
                    s.transition_in
                        .and_then(|t| t.kind)
                        .map(|k| api_transition_kind(k).type_id().to_owned())
                }),
                transition_in_missing: s.transition_in_missing.is_some(),
            })
            .collect(),
        program: list.program.get(),
        preview: list.preview.map(SceneId::get),
        master: api::Master {
            volume: list.master.volume,
            muted: list.master.muted,
        },
        glide: api_glide(list.glide),
        transition: api_transition(
            list.transition,
            &list.missing_transitions,
            list.stinger_cut_found_ms,
        ),
        sources: list
            .sources
            .iter()
            .map(|s| api::SourceEntry {
                id: s.id.get(),
                name: s.name.clone(),
                kind: s.kind.and_then(api_kind),
                type_id: s.type_id.as_str().to_owned(),
                type_missing: s.type_missing,
                global: s.global,
                glide: s.glide.map(api_glide_source),
            })
            .collect(),
    }
}

#[cfg(test)]
mod named_type_tests {
    use super::*;

    /// `kind`, `type_id` or both naming one type (protocol 1.137, ADR-0221
    /// decision 6); an id this server does not hold, or a pair that disagrees, is
    /// `invalid_params`.
    #[test]
    fn a_request_names_a_kind_by_short_name_or_type_id() {
        assert_eq!(
            named_kind(None, Some("org.rbs.source.camera")),
            Ok(api::SourceKind::Camera)
        );
        assert_eq!(
            named_kind(Some(api::SourceKind::Camera), Some("org.rbs.source.camera")),
            Ok(api::SourceKind::Camera)
        );
        for (kind, id) in [
            (None, Some("com.example.plugin.source")),
            (Some(api::SourceKind::Text), Some("org.rbs.source.camera")),
            (None, None),
        ] {
            let Err(e) = named_kind(kind, id) else {
                panic!("{kind:?} {id:?} is refused");
            };
            assert_eq!(e.kind, ErrorKind::InvalidParams);
        }
        // The API's ids are the stored ids of the window's kinds.
        for k in SourceKind::ALL {
            let Some(a) = api_kind(k) else { continue };
            assert_eq!(a.type_id(), k.type_id().as_str());
        }
    }
}

#[cfg(test)]
mod srt_tests {
    use super::*;
    use rbs_sources::srt::{SrtState, SrtStatus, reasons};

    /// A waiting listener and a refused passphrase carry their reason ids on
    /// `source.list` rows (protocol 1.172; the Mac device test saw only `running`);
    /// a connected source carries its counters and no reason.
    #[test]
    fn an_srt_status_becomes_its_row_with_the_reason_id() {
        let waiting = api_srt(&SrtStatus {
            state: SrtState::Listening,
            reason: Some(reasons::WAITING),
            open_listener: true,
            ..SrtStatus::default()
        });
        assert_eq!(waiting.state, api::SrtState::Listening);
        assert_eq!(waiting.reason.as_deref(), Some("srt_waiting"));
        assert!(waiting.open_listener);
        assert_eq!(waiting.rtt_ms, None);

        // The sender just left: the worker still holds its last counters.
        let left = api_srt(&SrtStatus {
            state: SrtState::Listening,
            rtt_ms: Some(0),
            bitrate_bps: Some(0),
            effective_latency_ms: Some(200),
            ..SrtStatus::default()
        });
        assert_eq!(
            (left.rtt_ms, left.bit_rate, left.latency_ms),
            (None, None, None),
            "no stale counters once the sender left"
        );

        let refused = api_srt(&SrtStatus {
            state: SrtState::Refused,
            reason: Some(reasons::REJECTED_PASSPHRASE),
            ..SrtStatus::default()
        });
        assert_eq!(refused.state, api::SrtState::Refused);
        assert_eq!(refused.reason.as_deref(), Some("srt_rejected_passphrase"));

        let unsupported = api_srt(&SrtStatus {
            state: SrtState::Connected,
            reason: Some(reasons::UNSUPPORTED_CONTENT),
            detail: Some("HEVC"),
            ..SrtStatus::default()
        });
        assert_eq!(unsupported.detail.as_deref(), Some("HEVC"));

        let connected = api_srt(&SrtStatus {
            state: SrtState::Connected,
            rtt_ms: Some(4),
            loss_permille: Some(2),
            bitrate_bps: Some(8_000_000),
            effective_latency_ms: Some(120),
            ..SrtStatus::default()
        });
        assert_eq!(
            serde_json::to_value(&connected).unwrap(),
            serde_json::json!({"state": "connected", "rtt_ms": 4, "loss_permille": 2,
                "bit_rate": 8_000_000, "latency_ms": 120})
        );
        for (s, a) in [
            (SrtState::Connecting, api::SrtState::Connecting),
            (SrtState::Waiting, api::SrtState::Waiting),
        ] {
            let row = api_srt(&SrtStatus {
                state: s,
                ..SrtStatus::default()
            });
            assert_eq!(row.state, a);
        }
    }
}
