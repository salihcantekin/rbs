//! The source row the JSON tests send.

use super::*;

pub fn source() -> SourceInfo {
    SourceInfo {
        type_id: Default::default(),
        type_missing: false,
        id: 3,
        name: "Camera".into(),
        kind: Some(SourceKind::Camera),
        status: SourceStatus::Failed {
            reason: "unplugged".into(),
        },
        item: Some(7),
        layout: Some(ItemLayout {
            position: [1400.0, 780.0],
            size: [480.0, 270.0],
            rotation: 0.0,
            crop: [0, 0, 0, 0],
            opacity: 1.0,
            style: style(),
            scroll: Some(ItemScroll {
                direction: ScrollDirection::Left,
                speed: 90.0,
                gap: 0.0,
                repeat: ScrollRepeat::Loop,
                start: ScrollStart::Inside,
                fade: 0.0,
                ramp_ms: 300,
                on_return: ScrollReturn::Restart,
            }),
        }),
        picture_size: Some([1920, 1080]),
        visible: false,
        locked: true,
        show_style: None,
        companion_of: Some(2),
        group: None,
        sends: Vec::new(),
        volume: 0.5,
        muted: true,
        mixer_hidden: true,
        record_separately: true,
        record_tracks: Some(rbs_api::types::RecordTracks {
            video: true,
            audio: false,
            video_as: rbs_api::types::PictureForm::Image,
        }),
        monitor: MonitorMode::Only,
        filters: vec![FilterInfo {
            id: 2,
            type_id: "org.rbs.filter.chroma-key".into(),
            enabled: true,
            settings: [
                ("key_color".to_owned(), serde_json::json!("#00ff00")),
                ("similarity".to_owned(), serde_json::json!(0.4)),
            ]
            .into_iter()
            .collect(),
        }],
        sync_offset_ms: -40,
        glide: None,
        heard: Some(Heard {
            volume: 1.0,
            muted: false,
        }),
        filter_latency_ms: 10.0,
        effective_offset_ms: -30.0,
        uncompensated_ms: 0.0,
        input_late_frames: Some(96),
        input_resyncs: Some(1),
        warm_up_ms: None,
        ndi: None,
        srt: None,
    }
}
