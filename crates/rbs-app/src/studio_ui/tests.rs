use super::*;
use rbs_app::studio_host::SourceSettingsView;
use {rbs_ui::text::Message, std::cell::RefCell};

/// Counts row reads and writes so a meter lookup cannot hide a scan.
struct Probe {
    rows: RefCell<Vec<MeterRow>>,
    reads: RefCell<Vec<usize>>,
    writes: RefCell<Vec<usize>>,
    notify: slint::ModelNotify,
}

impl Model for Probe {
    type Data = MeterRow;

    fn row_count(&self) -> usize {
        self.rows.borrow().len()
    }

    fn row_data(&self, row: usize) -> Option<MeterRow> {
        self.reads.borrow_mut().push(row);
        self.rows.borrow().get(row).cloned()
    }

    fn set_row_data(&self, row: usize, data: MeterRow) {
        self.writes.borrow_mut().push(row);
        if let Some(slot) = self.rows.borrow_mut().get_mut(row) {
            *slot = data;
        }
        self.notify.row_changed(row);
    }

    fn model_tracker(&self) -> &dyn slint::ModelTracker {
        &self.notify
    }
}

#[test]
fn only_the_edited_picture_marks_the_selection() {
    use OutputCanvas::{Main, Vertical};
    assert_eq!(marks_picture(false, true, Vertical), Vertical);
    assert_eq!(marks_picture(false, true, Main), Main);
    // The vertical picture is not edited in studio mode, nor while it is hidden.
    assert_eq!(marks_picture(true, true, Vertical), Main);
    assert_eq!(marks_picture(false, false, Vertical), Main);
}

#[test]
fn a_meter_row_is_written_only_when_it_changes() {
    use rbs_ui::meter::Meter;
    let mut meter = Meter::new();
    let now = Duration::from_millis(100);
    let mut row = MeterRow::default();
    repaint(&mut row, &meter.view(now), false);
    assert!(
        !repaint(&mut row, &meter.view(now), false),
        "a silent meter painted again is no change"
    );
    meter.update(-12.0, now);
    assert!(repaint(&mut row, &meter.view(now), false), "sound moves it");
    assert!(
        !repaint(&mut row, &meter.view(now), false),
        "the same view again is no change, so the window is not redrawn"
    );
}

#[test]
fn a_meter_drawn_by_the_native_layer_writes_only_its_clip_box() {
    use rbs_ui::meter::MeterView;
    let view = |level: f32, clipped: bool| MeterView {
        level,
        peak: level,
        clipped,
    };
    let mut row = MeterRow::default();
    assert!(
        !repaint(&mut row, &view(0.7, false), true),
        "a moving level costs no frame while the layer draws it (ADR-0035)"
    );
    assert_eq!(row.lo_to, 0.0, "the zones stay as they were");
    assert!(
        repaint(&mut row, &view(0.9, true), true),
        "the clip box is Slint's"
    );
    assert!(
        repaint(&mut row, &view(0.9, true), false),
        "Slint draws again"
    );
}

#[test]
fn a_meter_that_moves_less_than_a_step_is_not_written() {
    use rbs_ui::meter::MeterView;
    let view = |level: f32| MeterView {
        level,
        peak: level,
        clipped: false,
    };
    let mut row = MeterRow::default();
    assert!(repaint(&mut row, &view(0.5), false));
    let tiny = 0.25 / METER_STEPS;
    assert!(
        !repaint(&mut row, &view(0.5 + tiny), false),
        "room noise that moves the bar by less than a pixel costs no frame"
    );
    assert!(repaint(&mut row, &view(0.5 + 2.0 / METER_STEPS), false));
    assert!(snap(f32::NAN).is_nan(), "not a number stays as it is");
}

#[test]
fn a_meter_tick_looks_up_its_row_and_writes_a_changed_snap() {
    use rbs_ui::meter::MeterView;

    let rows = vec![
        MeterRow {
            id: 7,
            ..MeterRow::default()
        },
        MeterRow {
            id: 8,
            ..MeterRow::default()
        },
        MeterRow {
            id: 3,
            ..MeterRow::default()
        },
    ];
    let mut index = std::collections::HashMap::new();
    let mut slots: [MeterSlot; 0] = [];
    assert!(
        reindex_meters(&mut index, &mut slots, &rows),
        "the first row set builds the map"
    );
    assert!(
        !reindex_meters(&mut index, &mut slots, &rows),
        "the same row set does not rebuild the map"
    );
    assert_eq!(index.get(&3), Some(&2));
    let swapped = vec![rows[2].clone(), rows[0].clone(), rows[1].clone()];
    assert!(reindex_meters(&mut index, &mut slots, &swapped));
    assert_eq!(index.get(&3), Some(&0), "lookup follows the new order");
    assert!(reindex_meters(&mut index, &mut slots, &rows));
    let at = *index.get(&3).unwrap();

    let probe = Probe {
        rows: RefCell::new(rows),
        reads: RefCell::new(Vec::new()),
        writes: RefCell::new(Vec::new()),
        notify: slint::ModelNotify::default(),
    };
    let view = |level: f32| MeterView {
        level,
        peak: level,
        clipped: false,
    };
    let mut shown = None;
    write_meter_row(&probe, at, &mut shown, &view(0.5), false);
    assert_eq!(
        probe.reads.borrow().as_slice(),
        &[at],
        "finding the row reads that index, not the rows before it"
    );
    assert_eq!(probe.writes.borrow().as_slice(), &[at]);
    probe.reads.borrow_mut().clear();
    probe.writes.borrow_mut().clear();
    write_meter_row(&probe, at, &mut shown, &view(0.5), false);
    assert!(
        probe.reads.borrow().is_empty(),
        "an unchanged snap does not read the row"
    );
    assert!(
        probe.writes.borrow().is_empty(),
        "an unchanged snap does not replace the row"
    );
    write_meter_row(
        &probe,
        at,
        &mut shown,
        &view(0.5 + 0.25 / METER_STEPS),
        false,
    );
    assert!(
        probe.writes.borrow().is_empty(),
        "less than one step is the same snap"
    );
    write_meter_row(
        &probe,
        at,
        &mut shown,
        &view(0.5 + 2.0 / METER_STEPS),
        false,
    );
    assert_eq!(probe.reads.borrow().as_slice(), &[at]);
    assert_eq!(probe.writes.borrow().as_slice(), &[at]);
    assert!(probe.rows.borrow()[at].lo_to > 0.0);
    assert_eq!(probe.rows.borrow()[0].lo_to, 0.0);
}

#[test]
fn ui_gestures_never_meet_the_picture_panels_numbers() {
    assert_eq!(ui_gesture(0), 0, "no gesture stays none");
    assert_eq!(ui_gesture(-3), 0);
    assert_eq!(ui_gesture(1), UI_GESTURE | 1);
    assert_ne!(ui_gesture(1), 1, "the picture panel's first drag");
    assert_eq!(
        ui_gesture(1) & VERTICAL_SEQ,
        0,
        "nor the vertical picture's mark"
    );
}

#[test]
fn the_stream_card_names_a_hold_scene_fallback_only_while_held() {
    let held = |note| Some(StreamHold { held: true, note });
    assert_eq!(hold_note_text(None), "");
    assert_eq!(hold_note_text(held(None)), "");
    assert!(hold_note_text(held(Some(HoldNote::Picture))).contains("last frame"));
    assert!(hold_note_text(held(Some(HoldNote::Sound))).contains("silence"));
    let released = Some(StreamHold {
        held: false,
        note: Some(HoldNote::Picture),
    });
    assert_eq!(hold_note_text(released), "");
}

#[test]
fn the_outputs_card_names_the_separate_files() {
    assert_eq!(separate_line(&[]), "");
    assert_eq!(
        separate_line(&["Camera (video)".into(), "Mic (sound)".into()]),
        "Camera (video), Mic (sound)"
    );
}

fn window(name: &str, app: Option<&str>) -> Target {
    Target {
        name: name.to_owned(),
        adapter: "test".to_owned(),
        target: name.to_owned(),
        is_default: false,
        size: None,
        app: app.map(str::to_owned),
        recent: None,
        picker: false,
        mic: None,
        presence: None,
        display: None,
        sound: true,
    }
}

#[test]
fn the_source_tab_lists_the_current_target_then_its_application_then_the_rest() {
    let list = [
        window("Other 1", Some("Other")),
        window("Editor A", Some("Editor")),
        window("Editor B", Some("Editor")),
        window("Plain", None),
    ];
    let rows = source_target_rows(&list, "Editor A", "");
    let order: Vec<_> = rows.iter().map(|r| r.index).collect();
    assert_eq!(order, [1, 2, 0, 3]);
    assert!(rows[0].current && rows[0].heading.is_empty());
    assert_eq!(rows[1].heading, "Same application: Editor");
    assert!(rows[2].heading == "Other" && rows[3].heading.is_empty());
}

pub(crate) fn camera_view(size: Option<(u32, u32)>, fps: Option<u32>) -> SourceSettingsView {
    SourceSettingsView {
        id: SourceId::from_raw(4),
        name: "Cam".to_owned(),
        kind: SourceKind::Camera,
        modes: vec![
            rbs_sources::SourceMode {
                width: 1920,
                height: 1080,
                min_fps: 30,
                max_fps: 60,
            },
            rbs_sources::SourceMode {
                width: 640,
                height: 360,
                min_fps: 15,
                max_fps: 30,
            },
        ],
        size,
        fps,
        cursor: true,
        cap_has: false,
        cap_l: 0,
        cap_t: 0,
        cap_r: 0,
        cap_b: 0,
        chrome_on: false,
        chrome_t: 0,
        chrome_r: 0,
        chrome_b: 0,
        chrome_l: 0,
        chrome_fill: 0,
        has_work_rect: false,
        window_areas: false,
        pic_w: 0,
        pic_h: 0,
        has_color: false,
        color_matrix: 0,
        color_range: 0,
        has_menu_bar: false,
        menu_bar: false,
        has_window_shadows: false,
        window_shadows: true,
        can_show: false,
    }
}

#[test]
fn a_camera_offers_its_modes_and_the_rates_of_the_chosen_one() {
    let (data, choices) = source_settings_data(&camera_view(Some((640, 360)), Some(24)), 50);
    assert_eq!(data.mode_index, 1);
    // 640 x 360 runs at 15..=30: Same as canvas, 15, 20, 24, 25, 30.
    assert_eq!(data.rate_index, 3);
    assert_eq!(data.rates.row_count(), 6);
    assert!(!data.has_cursor);
    // Choosing the first mode and its first rate sets size and rate, not the cursor.
    let patch = choices.patch(0, 1, true, (2, 2), (false, true));
    assert_eq!(patch["width"], 1920);
    assert_eq!(patch["height"], 1080);
    assert_eq!(patch["fps"], 30);
    assert!(!patch.contains_key("cursor"));
    // Its adapter does not offer a colour choice, so none is sent.
    assert!(!patch.contains_key("color_matrix") && !data.has_color);
}

#[test]
fn a_camera_with_a_colour_choice_sends_it_and_automatic_removes_it() {
    let mut view = camera_view(None, None);
    view.has_color = true;
    view.color_range = 2;
    let (data, choices) = source_settings_data(&view, 50);
    assert!(data.has_color);
    assert_eq!((data.color_matrix, data.color_range), (0, 2));
    let patch = choices.patch(-1, -1, true, (2, 1), (false, true));
    assert_eq!(patch["color_matrix"], "bt601");
    assert_eq!(patch["color_range"], "limited");
    let auto = choices.patch(-1, -1, true, (0, 0), (false, true));
    assert!(auto["color_matrix"].is_null() && auto["color_range"].is_null());
}

#[test]
fn a_camera_lists_each_size_once_largest_first_with_all_its_rates() {
    let mode = |width, height, min_fps, max_fps| rbs_sources::SourceMode {
        width,
        height,
        min_fps,
        max_fps,
    };
    let mut view = camera_view(Some((1920, 1080)), Some(60));
    // The same sizes in two pixel formats with different rate ranges, smallest first.
    view.modes = vec![
        mode(640, 480, 30, 30),
        mode(1920, 1080, 30, 30),
        mode(640, 480, 30, 30),
        mode(1920, 1080, 60, 60),
        mode(1280, 720, 5, 10),
        mode(1280, 960, 30, 30),
    ];
    let (data, choices) = source_settings_data(&view, 50);
    assert_eq!(
        choices.modes,
        [(1920, 1080), (1280, 960), (1280, 720), (640, 480)]
    );
    assert_eq!(choices.rates[0], [None, Some(30), Some(60)]);
    assert_eq!(choices.rates[2], [None, Some(5), Some(10)]);
    assert_eq!(data.mode_labels.row_count(), 4);
    assert_eq!((data.mode_index, data.rate_index), (0, 2));
}

/// Owner, 2026-12-19: a camera set to 30 fps on a 50 fps canvas flickered under 50 Hz
/// light, and the window offered no way back to the canvas rate.
#[test]
fn a_camera_can_go_back_to_the_canvas_rate() {
    use slint::Model as _;
    let hd = Some((1920, 1080));
    let (data, choices) = source_settings_data(&camera_view(hd, None), 50);
    assert_eq!(data.rate_index, 0);
    assert_eq!(data.rates.row_data(0).unwrap(), "Same as canvas (50 fps)");
    // Picking it removes the stored rate; picking a rate stores it.
    let back = choices.patch(0, 0, true, (0, 0), (false, true));
    assert!(back["fps"].is_null());
    assert_eq!(choices.patch(0, 1, true, (0, 0), (false, true))["fps"], 30);
    // A stored rate the mode does not list shows as itself, not as the canvas's.
    let (data, _) = source_settings_data(&camera_view(hd, Some(144)), 50);
    let shown = data.rates.row_data(data.rate_index as usize).unwrap();
    assert_eq!(shown, "144 fps");
    // The choice is there for a camera whose stored size is not listed, too.
    let (data, choices) = source_settings_data(&camera_view(Some((800, 600)), Some(30)), 50);
    assert_eq!((data.mode_index, data.rate_index), (-1, 1));
    assert!(choices.patch(-1, 0, true, (0, 0), (false, true))["fps"].is_null());
}

/// Owner, 2026-12-21: a BRIO has no 50 fps, so "Same as canvas (50 fps)" ran at 60 and
/// the window did not say so.
#[test]
fn a_camera_without_the_rate_says_what_it_runs_at() {
    use slint::Model as _;
    let mode = |min_fps, max_fps| rbs_sources::SourceMode {
        width: 1920,
        height: 1080,
        min_fps,
        max_fps,
    };
    let notes = |modes: Vec<rbs_sources::SourceMode>, stored| {
        let mut view = camera_view(Some((1920, 1080)), stored);
        view.modes = modes;
        let (data, choices) = source_settings_data(&view, 50);
        let runs = data.modes.row_data(0).unwrap().runs;
        let notes: Vec<String> = runs.iter().map(|r| r.to_string()).collect();
        (choices.rates[0].clone(), notes)
    };
    let missing = "Runs at 60 fps: the camera has no 50 fps at this size.";
    // The BRIO's rates: fixed ones around 50.
    let brio = || vec![mode(24, 24), mode(30, 30), mode(60, 60)];
    let (rates, runs) = notes(brio(), None);
    assert_eq!(rates, [None, Some(24), Some(30), Some(60)]);
    assert_eq!(runs, [missing, "", "", ""]);
    // A stored 50 the camera does not have is listed, with the same note.
    let (rates, runs) = notes(brio(), Some(50));
    assert_eq!(rates, [None, Some(24), Some(30), Some(50), Some(60)]);
    assert_eq!(runs, [missing, "", "", missing, ""]);
    // A camera with 50: only the choice above the canvas's rate runs slower.
    let (rates, runs) = notes(vec![mode(50, 60)], None);
    assert_eq!(rates, [None, Some(50), Some(60)]);
    let capped = "Runs at 50 fps: a camera never runs faster than the canvas.";
    assert_eq!(runs, ["", "", capped]);
}

#[test]
fn nothing_chosen_leaves_the_stored_values() {
    let (data, choices) = source_settings_data(&camera_view(None, None), 50);
    assert_eq!((data.mode_index, data.rate_index), (-1, 0));
    assert!(
        choices
            .patch(-1, -1, true, (0, 0), (false, true))
            .is_empty()
    );
}

#[test]
fn a_screen_has_rates_and_a_cursor_choice_and_shows_a_stored_odd_rate() {
    let view = SourceSettingsView {
        id: SourceId::from_raw(1),
        name: "Screen".to_owned(),
        kind: SourceKind::Screen,
        modes: Vec::new(),
        fps: Some(144),
        cursor: false,
        has_work_rect: true,
        pic_w: 3440,
        pic_h: 1440,
        has_color: true,
        ..camera_view(None, None)
    };
    let (data, choices) = source_settings_data(&view, 50);
    assert!(data.has_cursor && !data.cursor);
    let last = data.rates.row_count() - 1;
    assert_eq!(data.rate_index as usize, last, "144 is kept and shown last");
    let patch = choices.patch(-1, data.rate_index, true, (1, 1), (false, true));
    assert_eq!(patch["fps"], 144);
    assert_eq!(patch["cursor"], true);
    // A screen never takes a colour choice, whatever the view says.
    assert!(!data.has_color && !patch.contains_key("color_matrix"));
}

#[test]
fn recent_targets_come_after_the_current_one_in_the_order_of_use() {
    let mut older = window("Older", None);
    older.recent = Some(1);
    let mut newer = window("Newer", None);
    newer.recent = Some(0);
    let list = [
        window("Cur", Some("Editor")),
        window("Plain", None),
        older,
        newer,
    ];
    let rows = source_target_rows(&list, "Cur", "");
    let order: Vec<_> = rows.iter().map(|r| r.index).collect();
    assert_eq!(order, [0, 3, 2, 1]);
    assert_eq!(rows[1].heading, "Recent");
    assert!(rows[2].heading.is_empty());
    assert_eq!(rows[3].heading, "Other");
}

#[test]
fn without_an_application_the_list_has_no_headings() {
    let list = [window("A", None), window("B", None)];
    let rows = source_target_rows(&list, "B", "");
    assert_eq!(rows.iter().map(|r| r.index).collect::<Vec<_>>(), [1, 0]);
    assert!(rows.iter().all(|r| r.heading.is_empty()));
}

#[test]
fn the_search_filters_and_pickers_are_left_out() {
    let mut picker = window("Choose a window…", None);
    picker.picker = true;
    let list = [picker, window("Alpha", None), window("Beta", None)];
    let rows = source_target_rows(&list, "", "bet");
    assert_eq!(rows.iter().map(|r| r.index).collect::<Vec<_>>(), [2]);
}
use rbs_app::stream_key::MemoryKeyStore;

#[test]
fn stats_show_each_running_output_and_mark_losses() {
    use rbs_app::studio_host::OutputStats;
    assert!(stat_lines(&Stats::default()).is_empty(), "nothing runs");
    let stats = Stats {
        recording: Some(OutputStats {
            frames: 999,
            dropped: 1,
            packets: 1500,
            ..OutputStats::default()
        }),
        stream: Some(OutputStats {
            frames: 600,
            connected: true,
            ..OutputStats::default()
        }),
        late_render_ticks: 0,
        late_audio_ticks: 2,
    };
    let lines = stat_lines(&stats);
    let find = |section: &str, label: &str| {
        let start = lines
            .iter()
            .position(|l| l.heading && l.label == section)
            .unwrap();
        lines[start + 1..]
            .iter()
            .take_while(|l| !l.heading)
            .find(|l| l.label == label)
            .cloned()
            .unwrap()
    };
    let rec = find("Recording", "Frames dropped");
    assert_eq!((rec.value.as_str(), rec.bad), ("1 (0.1 %)", true));
    let live = find("Stream", "Connection");
    assert_eq!((live.value.as_str(), live.bad), ("Live", false));
    assert!(!find("Stream", "Frames dropped").bad);
    let late = find("Engine", "Late audio ticks");
    assert_eq!((late.value.as_str(), late.bad), ("2", true));
    let only_stream = Stats {
        stream: Some(OutputStats::default()),
        ..Stats::default()
    };
    let lines = stat_lines(&only_stream);
    assert!(!lines.iter().any(|l| l.label == "Recording"));
    let c = lines.iter().find(|l| l.label == "Connection").unwrap();
    assert_eq!((c.value.as_str(), c.bad), ("Not connected", true));
}

pub(crate) fn ui(name: &str) -> (StudioUi, std::path::PathBuf) {
    let d = std::env::temp_dir().join(format!("rbs-app-ui-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let (user, col) = rbs_app::user_session::open(&d, std::sync::Arc::new(|_| {})).unwrap();
    let canvas = rbs_app::user_session::first_canvas(&col);
    let mut ui = StudioUi::new(&d, &MemoryKeyStore::new(), user, canvas);
    // As after `Update::Started`: Go live is possible.
    ui.cannot_record = None;
    (ui, d)
}

#[test]
fn saved_destinations_are_read_again_at_start() {
    let (mut ui, d) = ui("dest-restart");
    let id = ui
        .destinations
        .add(
            rbs_app::stream_destinations::Canvas::Main,
            "Local B",
            "custom",
        )
        .unwrap();
    ui.save_destinations();
    let saved = ui.destinations.clone();
    drop(ui);
    // As after a restart: a new session of the same folder.
    let (user, col) = rbs_app::user_session::open(&d, std::sync::Arc::new(|_| {})).unwrap();
    let canvas = rbs_app::user_session::first_canvas(&col);
    let mut ui = StudioUi::new(&d, &MemoryKeyStore::new(), user, canvas);
    assert_eq!(ui.destinations, saved);
    // A destination added now never takes the saved one's id.
    let next = ui
        .destinations
        .add(rbs_app::stream_destinations::Canvas::Main, "", "custom")
        .unwrap();
    assert!(next > id);
}

/// ADR-0148 decision 8: the stream items show while a destination is on or the
/// stream runs; only Go live is refused, never End stream.
#[test]
fn stream_items_follow_streaming_availability() {
    use crate::menu_bar::{Shown, toolbar};
    use rbs_app::stream_destinations::Canvas;
    use rbs_ui::command::{CommandId, CommandState, Disabled};
    let (mut ui, d) = ui("stream-items");
    let ws = rbs_ui::builtin::edit();
    let fixed = |ui: &StudioUi| -> (Vec<String>, bool, Result<(), Disabled>) {
        let shown = Shown {
            workspace: &ws,
            workspaces: &[],
            studio: ui,
            panels: Vec::new(),
            themes: Vec::new(),
            experience: crate::background::Experience::Pro,
            density: Default::default(),
            maximized: None,
            camera: Default::default(),
            replay: Default::default(),
            can_undo: true,
            can_redo: false,
            projectors: Vec::new(),
            displays: Vec::new(),
        };
        let go_live = CommandId::parse("stream.toggle").unwrap();
        let ids = toolbar(&shown).0.fixed.into_iter().map(|t| t.id).collect();
        (ids, shown.applies(&go_live), shown.enabled(&go_live))
    };
    // A new profile has no destination: Record only, and Go live says why.
    assert!(!ui.streaming_shows());
    let (ids, applies, enabled) = fixed(&ui);
    assert_eq!(ids, ["record.toggle"]);
    assert!(!applies);
    assert_eq!(enabled, Err(rbs_app::host_text::streaming_off().into()));
    // A first destination: Go live is back.
    ui.stream.server = "rtmp://live.example.com/app".into();
    assert!(ui.stream_available(OutputCanvas::Main));
    let (ids, applies, _) = fixed(&ui);
    assert_eq!(ids, ["stream.toggle", "record.toggle"]);
    assert!(applies);
    // Turned off: hidden again.
    assert!(ui.destinations.set_enabled(Canvas::Main.first(), false));
    assert!(!ui.streaming_shows());
    assert_eq!(fixed(&ui).0, ["record.toggle"]);
    // A running stream keeps End stream however the list changed.
    ui.st_state = st_state::LIVE;
    let (ids, applies, enabled) = fixed(&ui);
    assert_eq!(ids, ["stream.toggle", "record.toggle"]);
    assert!(applies);
    assert_eq!(enabled, Ok(()));
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn removing_the_first_destination_waits_for_its_key_then_clears_the_slot() {
    use rbs_app::stream_destinations::Canvas;
    let (mut ui, _d) = ui("dest-remove-first");
    ui.stream.server = "rtmp://live.example.com/app".into();
    ui.stream.key_saved = true;
    ui.stream.reconnect = false;
    let other = ui
        .destinations
        .add(Canvas::Main, "Twitch", "twitch")
        .unwrap();
    ui.dest_remove_id(0);
    // Nothing changes until the key store answers.
    assert_eq!(ui.stream.server, "rtmp://live.example.com/app");
    assert!(ui.dest_pending.is_some());
    // A refused delete changes nothing and says why.
    ui.dest_key_saved(0, Err("locked".into()));
    assert!(ui.dest_pending.is_none());
    assert_eq!(ui.stream.server, "rtmp://live.example.com/app");
    assert_eq!(ui.stream_note, "locked");
    // Deleted: the slot is emptied and no longer listed; streaming stays available
    // through the other destination.
    ui.dest_remove_id(0);
    ui.dest_key_saved(0, Ok(false));
    assert!(ui.stream.server.is_empty());
    assert!(!ui.stream.key_saved);
    assert!(ui.stream.reconnect);
    let list = ui.destinations.of(Canvas::Main, &ui.stream, "");
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].destination.id, other);
    assert!(ui.destinations.available(Canvas::Main, &ui.stream));
    // Go live builds its request from the shared settings alone.
    let r = ui.stream_request(OutputCanvas::Main).unwrap();
    assert!(r.url.is_empty());
    // Removing the last one turns streaming off, and Go live says so.
    ui.dest_remove_id(i32::try_from(other).unwrap());
    ui.dest_key_saved(other, Ok(false));
    assert!(!ui.destinations.available(Canvas::Main, &ui.stream));
    assert_eq!(
        ui.stream_request(OutputCanvas::Main).unwrap_err().0,
        rbs_app::host_text::streaming_off()
    );
}

#[test]
fn adding_into_the_empty_first_slot_deletes_the_old_key_first() {
    use rbs_app::stream_destinations::Canvas;
    let (mut ui, _d) = ui("dest-fill-first");
    ui.stream.server.clear();
    ui.dest_add();
    ui.dest_set_server("rtmp://live.example.com/app");
    ui.dest_save_key(Some("secret"));
    // The key waits for Add.
    assert!(ui.dest_editor.as_ref().is_some_and(|e| e.key.is_some()));
    ui.dest_save();
    assert!(matches!(
        ui.dest_pending,
        Some(destinations::Pending::FillFirst(_))
    ));
    assert!(
        ui.stream.server.is_empty(),
        "written only after the old key is gone"
    );
    ui.dest_key_saved(0, Ok(false));
    assert!(ui.dest_pending.is_none());
    assert_eq!(ui.stream.server, "rtmp://live.example.com/app");
    assert_eq!(ui.destinations.of(Canvas::Main, &ui.stream, "").len(), 1);
    // The new key's own answer marks it saved.
    ui.dest_key_saved(0, Ok(true));
    assert!(ui.stream.key_saved);
}

#[test]
fn cancel_while_adding_saves_no_key() {
    let (mut ui, _d) = ui("dest-cancel-add");
    ui.stream.server = "rtmp://live.example.com/app".into();
    let before = ui.destinations.clone();
    ui.dest_add();
    ui.dest_set_server("rtmp://other.example.com/app");
    ui.dest_save_key(Some("secret"));
    ui.dest_cancel();
    assert_eq!(ui.destinations, before);
    assert!(ui.dest_pending.is_none());
}

#[test]
fn a_bitrate_below_the_output_recommendation_is_warned() {
    let (mut ui, _d) = ui("bitrate-warn");
    ui.canvas.width = 2560;
    ui.canvas.height = 1440;
    ui.canvas.fps = 30;
    let stream = ui.encoder_data(output::STREAM);
    assert_eq!(
        (
            stream.video_kbps,
            stream.recommended_kbps,
            stream.out_width,
            stream.out_height,
            stream.out_fps
        ),
        (6_000, 9_000, 2560, 1440, 30)
    );
    // The warning follows the encoded picture, not the canvas.
    ui.stream.output_size = Some(OutputSize {
        width: 1920,
        height: 1080,
    });
    let down = ui.encoder_data(output::STREAM);
    assert_eq!(down.recommended_kbps, 0);
    assert_eq!((down.out_width, down.out_height), (1920, 1080));

    ui.stream.output_size = None;
    ui.canvas.width = 3840;
    ui.canvas.height = 2160;
    assert_eq!(ui.encoder_data(output::STREAM).recommended_kbps, 20_000);

    let mut encoding = ui.profile.encoding();
    encoding.rate_control = RateMode::ConstantQuality;
    ui.profile.set_encoding(encoding);
    assert_eq!(ui.encoder_data(output::RECORDING).recommended_kbps, 0);
}

#[test]
fn the_main_display_row_stays_in_pixels_and_shows_the_scale() {
    let (mut ui, d) = ui("display-scale");
    ui.display = Some(MainDisplay {
        size: (3840, 2160),
        scale: rbs_capture::DisplayScale::from_pixels_per_point(2, 1),
    });
    let tiles = ui.canvas_tiles();
    let four_k = tiles.iter().find(|t| t.title == "4K").unwrap();
    assert_eq!((four_k.width, four_k.height), (3840, 2160));
    assert_eq!(four_k.detail, "3840 × 2160 · this display, 200%");
    assert!(tiles.iter().all(|t| t.title != "This display"));
    assert_eq!(
        tiles.iter().find(|t| t.title == "1080p").unwrap().detail,
        "1920 × 1080"
    );
    assert!(tiles.iter().all(|t| (t.width, t.height) != (7680, 4320)));

    ui.display = Some(MainDisplay {
        size: (3440, 1440),
        scale: rbs_capture::DisplayScale::from_dpi(144),
    });
    let tiles = ui.canvas_tiles();
    let row = tiles.iter().find(|t| t.title == "This display").unwrap();
    assert_eq!((row.width, row.height), (3440, 1440));
    assert_eq!(row.detail, "3440 × 1440 · 150%");

    ui.display = Some(MainDisplay {
        size: (2560, 1440),
        scale: None,
    });
    let tiles = ui.canvas_tiles();
    assert!(tiles.iter().all(|t| t.title != "This display"));
    assert_eq!(
        tiles.iter().find(|t| t.title == "1440p").unwrap().detail,
        "2560 × 1440 · this display"
    );

    ui.canvas.width = 1080;
    ui.canvas.height = 1920;
    ui.display = Some(MainDisplay {
        size: (3840, 2160),
        scale: rbs_capture::DisplayScale::from_pixels_per_point(2, 1),
    });
    let tiles = ui.canvas_tiles();
    let portrait = tiles.iter().find(|t| t.title == "1080p").unwrap();
    assert_eq!((portrait.width, portrait.height), (1080, 1920));
    let display = tiles.iter().find(|t| t.title == "This display").unwrap();
    assert_eq!((display.width, display.height), (3840, 2160));
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_typed_long_side_fits_the_canvas_and_an_odd_one_is_refused() {
    let (mut ui, d) = ui("long-side");
    ui.canvas.width = 1920;
    ui.canvas.height = 1080;
    ui.set_output_long_side(output::RECORDING, 1600.0);
    assert_eq!(
        ui.profile.output_size.map(|s| (s.width, s.height)),
        Some((1600, 900))
    );
    assert!(ui.profile_note.is_empty(), "{}", ui.profile_note);
    ui.set_output_long_side(output::RECORDING, 1920.0);
    assert_eq!(ui.profile.output_size, None);
    ui.set_output_long_side(output::RECORDING, 1921.0);
    assert!(ui.profile_note.contains("even"), "{}", ui.profile_note);
    assert_eq!(ui.profile.output_size, None);
    ui.canvas.width = 2560;
    ui.canvas.height = 1440;
    ui.profile.output_size = None;
    ui.set_output_same(output::RECORDING, false);
    assert_eq!(
        ui.profile.output_size.map(|s| (s.width, s.height)),
        Some((1920, 1080))
    );
    ui.set_output_same(output::RECORDING, true);
    assert_eq!(ui.profile.output_size, None);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_refused_record_keeps_showing_the_recording_that_started_with_the_stream() {
    let (mut ui, d) = ui("auto-record");
    let path = d.join("auto.mkv");
    // Record was pressed while the stream's own recording was on its way.
    ui.rec_state = rec_state::STARTING;
    ui.apply(Update::Recording(RecordingUpdate::Started {
        path: path.clone(),
        video_encoder: "x".into(),
        audio_encoder: None,
        separate: Vec::new(),
        left_out: 0,
    }));
    ui.apply(Update::Recording(RecordingUpdate::NotStarted(
        Message::error_detail("A recording is already running."),
    )));
    assert_eq!(ui.rec_state, rec_state::RECORDING);
    assert_eq!(ui.rec_file.as_ref().map(|(p, _)| p), Some(&path));
    assert!(!ui.rec_note_bad);
    // A refusal while Record waits for its own answer is shown.
    ui.rec_state = rec_state::OFF;
    ui.rec_file = None;
    ui.rec_state = rec_state::STARTING;
    let no = RecordingUpdate::NotStarted(Message::error_detail("no"));
    ui.apply(Update::Recording(no));
    assert_eq!(ui.rec_state, rec_state::OFF);
    assert!(ui.rec_note_bad);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_start_that_left_separate_video_files_out_says_so_and_where_to_test() {
    let (mut ui, d) = ui("left-out");
    ui.rec_state = rec_state::STARTING;
    ui.apply(Update::Recording(RecordingUpdate::Started {
        path: d.join("take.mkv"),
        video_encoder: "x".into(),
        audio_encoder: None,
        separate: vec!["Camera (video)".into()],
        left_out: 2,
    }));
    assert_eq!(ui.rec_state, rec_state::RECORDING);
    assert!(
        ui.rec_note_bad,
        "a left-out file is a problem, not a passing note"
    );
    assert!(ui.rec_note.contains("2 separate video files were left out"));
    assert!(ui.rec_note.contains("Test this computer"));
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_held_stream_reads_resume_and_forgets_its_hold_when_it_ends() {
    let (mut ui, d) = ui("hold");
    let hold = |held: bool| Some(StreamHold { held, note: None });
    assert!(!ui.stream_held());
    ui.apply(Update::Stream(StreamUpdate::Started {
        url: "rtmp://example.com/app".into(),
        video_encoder: "x".into(),
        audio_encoder: None,
    }));
    assert_eq!(ui.st_state, st_state::LIVE);
    assert!(!ui.stream_held());
    ui.apply(Update::StreamHold([hold(true), None]));
    assert!(ui.stream_held());
    assert!(ui.held_for().is_some());
    // A state sent again while the hold goes on keeps when it began.
    let began = ui.st_hold[0].map(|(_, at)| at);
    ui.apply(Update::StreamHold([hold(true), None]));
    assert_eq!(ui.st_hold[0].map(|(_, at)| at), began);
    // A vertical stream that is not held keeps Hold.
    ui.vertical_st = VerticalOut::On;
    assert!(!ui.stream_held());
    ui.apply(Update::StreamHold([hold(true), hold(true)]));
    assert!(ui.stream_held());
    ui.apply(Update::StreamHold([hold(false), hold(false)]));
    assert!(!ui.stream_held());
    assert_eq!(ui.held_for(), None);
    // Ending forgets the hold.
    ui.apply(Update::StreamHold([hold(true), None]));
    ui.vertical_st = VerticalOut::Off;
    ui.apply(Update::Stream(StreamUpdate::Ended {
        failure: None,
        frames: 1,
        dropped: 0,
        connects: 1,
    }));
    assert!(!ui.stream_held());
    assert_eq!(ui.st_hold[0], None);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_paused_recording_reads_resume_and_its_recorded_time_stands_still() {
    let (mut ui, d) = ui("pause");
    let pause = |paused: bool, secs: u64| {
        Some(RecordPause {
            paused,
            recorded_ns: secs * 1_000_000_000,
        })
    };
    ui.apply(Update::Recording(RecordingUpdate::Started {
        path: d.join("take.mkv"),
        video_encoder: "x".into(),
        audio_encoder: None,
        separate: Vec::new(),
        left_out: 0,
    }));
    assert!(!ui.record_paused());
    assert_eq!(ui.paused_for(), None);
    ui.apply(Update::RecordPause([pause(true, 5), None]));
    assert!(ui.record_paused());
    assert!(ui.paused_for().is_some());
    assert_eq!(
        ui.recording_for().map(|(t, _)| t),
        Some(Duration::from_secs(5))
    );
    // A state sent again while the pause goes on keeps when it began.
    let began = ui.rec_pause[0].map(|(_, at)| at);
    ui.apply(Update::RecordPause([pause(true, 5), None]));
    assert_eq!(ui.rec_pause[0].map(|(_, at)| at), began);
    // A vertical recording that runs unpaused keeps Pause.
    ui.vertical_rec = VerticalOut::On;
    assert!(!ui.record_paused());
    ui.apply(Update::RecordPause([pause(true, 5), pause(true, 4)]));
    assert!(ui.record_paused());
    ui.apply(Update::RecordPause([pause(false, 5), pause(false, 4)]));
    assert!(!ui.record_paused());
    assert_eq!(ui.paused_for(), None);
    assert!(
        ui.recording_for()
            .is_some_and(|(t, _)| t >= Duration::from_secs(5))
    );
    // Stopping forgets the pause.
    ui.apply(Update::RecordPause([pause(true, 6), None]));
    ui.vertical_rec = VerticalOut::Off;
    ui.apply(Update::Recording(RecordingUpdate::Stopped {
        path: d.join("take.mkv"),
        failure: None,
        frames: 1,
        dropped: 0,
        flush_lost: 0,
    }));
    assert!(!ui.record_paused());
    assert_eq!(ui.rec_pause[0], None);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn stream_settings_from_the_control_api_keep_the_server_and_the_key() {
    let (mut ui, d) = ui("api-stream");
    ui.set_server("rtmp://127.0.0.1/live");
    ui.stream.key_saved = true;
    ui.server_edited("rtmp://127.0.0.1/typing");
    let mut p = StreamProfile::new();
    p.server = "rtmp://elsewhere.example/app".into();
    p.reconnect = false;
    p.encoding.video_kbps = 9_000;
    p.hold_picture = HoldPicture::Black;
    ui.apply(Update::StreamProfile(p));
    assert_eq!(ui.stream.server, "rtmp://127.0.0.1/live");
    assert!(ui.stream.key_saved);
    assert!(!ui.stream.reconnect);
    assert_eq!(ui.stream.hold_picture, HoldPicture::Black);
    assert_eq!(ui.stream.encoding.video_kbps, 9_000);
    let saved: StreamProfile = ui.user.section(STREAM).unwrap().unwrap();
    assert_eq!(saved, ui.stream);
    // The server being typed is still there to confirm.
    ui.settings_closed();
    assert_eq!(ui.stream.server, "rtmp://127.0.0.1/typing");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_control_api_profile_switch_is_answered_once_the_profile_is_loaded() {
    let (mut ui, d) = ui("api-switch");
    let id = ui.user.new_profile("Live", false).unwrap();
    let out = ui.apply(Update::SwitchRequested {
        seq: 7,
        collection: false,
        id: id.as_str().to_owned(),
    });
    assert_eq!(out.switch, Some((false, id.as_str().to_owned())));
    assert_eq!(ui.wait.api, Some(7));
    // Refused while live: still answered, and the one in use stays.
    ui.st_state = st_state::LIVE;
    assert!(ui.switch_profile(id.as_str()).is_err());
    assert!(!ui.wait.loading);
    ui.refresh_library();
    assert_eq!(ui.wait.api, None);
    assert_ne!(ui.user.profile_id, id);
    ui.st_state = st_state::OFF;
    ui.apply(Update::SwitchRequested {
        seq: 8,
        collection: false,
        id: id.as_str().to_owned(),
    });
    let write = ui.switch_profile(id.as_str()).unwrap();
    // Answered once the writer thread read it, not before.
    ui.refresh_library();
    assert_eq!(ui.wait.api, Some(8));
    assert!(
        ui.switch_profile(id.as_str()).is_err(),
        "one switch at a time"
    );
    library_ops::finish(&mut ui, write).unwrap();
    assert!(!ui.wait.loading);
    assert_eq!(ui.wait.api, None);
    assert_eq!(ui.user.profile_id, id);
    assert!(
        ui.library_choices(false)
            .iter()
            .any(|(name, _, current)| name == "Live" && *current)
    );
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_server_typed_but_not_confirmed_is_kept() {
    let (mut ui, d) = ui("server-draft");
    ui.server_edited("rtmp://127.0.0.1/li");
    ui.server_edited("rtmp://127.0.0.1/live");
    ui.settings_closed();
    assert_eq!(ui.stream.server, "rtmp://127.0.0.1/live");
    assert_eq!(
        ui.user
            .section::<StreamProfile>(STREAM)
            .unwrap()
            .unwrap()
            .server,
        "rtmp://127.0.0.1/live"
    );

    // Go live confirms it too; a bad one is refused and the one in use stays.
    ui.server_edited("http://example.com");
    ui.go_live();
    assert_eq!(ui.stream.server, "rtmp://127.0.0.1/live");
    // Confirmed with Return: closing Settings later changes nothing.
    ui.server_edited("srt://127.0.0.1:9000");
    ui.set_server("srt://127.0.0.1:9000");
    ui.settings_closed();
    assert_eq!(ui.stream.server, "srt://127.0.0.1:9000");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_note_asking_for_a_setting_goes_once_it_is_set() {
    let (mut ui, d) = ui("setup-note");
    ui.go_live();
    assert_eq!(ui.st_state, st_state::OFF);
    assert!(ui.stream_text().contains("Enter the server"));
    ui.set_server("rtmp://127.0.0.1/live");
    assert!(
        ui.stream_text().contains("Enter the stream key"),
        "still missing: the key"
    );
    ui.stream.key_saved = true;
    assert!(ui.setup_note_stale());
    assert_eq!(ui.stream_text(), "");
    let _ = std::fs::remove_dir_all(&d);
}

/// ADR-0112 decision 12: the main window's frame row fits the 1280 x 720 minimum
/// (U11) in every density and built-in theme: with the default toolbar and the fixed
/// Go live and Record buttons, the row's minimum width is at most 1280 px. The
/// docked areas' minimums are fixed sizes (`rbs_ui::frame`),
/// which density does not change.
#[test]
fn the_frame_row_fits_1280_by_720_in_every_density() {
    use crate::look::{apply_tokens, slot};
    use crate::menu_bar::{Shown, toolbar};
    use crate::ui::{MainWindow, Shell, Theme, Tokens, ToolbarData};
    use rbs_ui::tokens::{Base, Density, Effects, ThemeBody, Tokens as TokenFile, apply_density};
    use slint::ComponentHandle;

    let (mut ui, d) = ui("frame-fits");
    // A destination, so the fixed group has Go live too (ADR-0148).
    ui.stream.server = "rtmp://live.example.com/app".into();
    let ws = rbs_ui::builtin::edit();
    let shown = Shown {
        workspace: &ws,
        workspaces: &[],
        studio: &ui,
        panels: Vec::new(),
        themes: Vec::new(),
        experience: crate::background::Experience::Pro,
        density: Default::default(),
        maximized: None,
        camera: Default::default(),
        replay: Default::default(),
        can_undo: true,
        can_redo: false,
        projectors: Vec::new(),
        displays: Vec::new(),
    };
    let (row, _) = toolbar(&shown);
    let data = |items: &[crate::menu_bar::ToolItem]| -> Vec<ToolbarData> {
        items
            .iter()
            .map(|t| ToolbarData {
                id: t.id.as_str().into(),
                title: t.title.as_str().into(),
                kind: t.kind as i32,
                enabled: t.enabled,
                checked: t.checked,
                live: t.live,
                icon: t.icon.as_str().into(),
                icon_only: t.icon_only,
            })
            .collect()
    };
    let model = |v: Vec<ToolbarData>| slint::ModelRc::new(slint::VecModel::from(v));
    i_slint_backend_testing::init_no_event_loop();
    let file = TokenFile::built_in().unwrap();
    // Calm, and Glow, which no longer pads Go live's cell (ADR-0136).
    for effects in [Effects::Calm, Effects::Glow] {
        for density in [Density::Regular, Density::Compact, Density::Roomy] {
            for base in [Base::Dark, Base::Light] {
                let mut body = ThemeBody::new(base);
                body.set_effects(effects);
                let mut theme = file.resolve(&body).unwrap();
                assert_eq!(theme.effects, effects);
                apply_density(&mut theme.length, density, 3);
                let w = MainWindow::new().unwrap();
                let s = slot(&theme, "").unwrap();
                assert_eq!(s.halo_clear > 0.0, effects == Effects::Glow);
                apply_tokens(
                    &w.global::<Theme>(),
                    &w.global::<Tokens>(),
                    &file,
                    [s.clone(), s],
                )
                .unwrap();
                let shell = w.global::<Shell>();
                shell.set_toolbar(model(data(&row.lead)));
                shell.set_toolbar_end(model(data(&row.end)));
                shell.set_toolbar_fixed(model(data(&row.fixed)));
                shell.set_toolbar_visible(true);
                w.window().set_size(slint::LogicalSize::new(1280.0, 720.0));
                w.show().unwrap();
                let narrowest = w.get_frame_row_width();
                assert!(
                    narrowest <= w.global::<Tokens>().get_size_window_min_w(),
                    "{effects:?} {density:?} {base:?}: the frame row needs {narrowest} px, more than the window minimum"
                );
                w.hide().unwrap();
            }
        }
    }
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn the_panel_commands_follow_the_stack_rules_and_run_layout_commands() {
    use crate::menu_bar::{Run, Shown, run};
    use rbs_ui::LayoutCommand as L;
    use rbs_ui::command::{CommandId, CommandState};
    use rbs_ui::panel::PanelId;
    let (ui, d) = ui("panel-commands");
    let ws = rbs_ui::builtin::edit();
    let shown = Shown {
        workspace: &ws,
        workspaces: &[],
        studio: &ui,
        panels: Vec::new(),
        themes: Vec::new(),
        experience: crate::background::Experience::Pro,
        density: Default::default(),
        maximized: None,
        camera: Default::default(),
        replay: Default::default(),
        can_undo: true,
        can_redo: false,
        projectors: Vec::new(),
        displays: Vec::new(),
    };
    let mixer = PanelId::parse("rbs.mixer").unwrap();
    let cmd = |t: &str| CommandId::parse(t).unwrap();
    // The Mixer collapses, floats and closes; a closed panel gives the reason.
    assert!(
        shown
            .enabled(&cmd("ui.panel.collapse?id=rbs.mixer"))
            .is_ok()
    );
    assert!(
        shown
            .enabled(&cmd("ui.panel.collapse?id=rbs.nothing"))
            .is_err()
    );
    assert_eq!(
        run("ui.panel.collapse?id=rbs.mixer", &shown),
        Some(Run::Layout(L::SetCollapsed {
            panel: mixer.clone(),
            collapsed: true,
        }))
    );
    assert_eq!(
        run("ui.panel.float?id=rbs.mixer", &shown),
        Some(Run::Layout(L::Float(mixer.clone())))
    );
    assert_eq!(
        run("ui.panel.close?id=rbs.mixer", &shown),
        Some(Run::Layout(L::ClosePanel(mixer.clone())))
    );
    assert_eq!(
        run("ui.panel.move?id=rbs.mixer&to=left", &shown),
        Some(Run::MovePanel(mixer.clone(), "left".to_owned()))
    );
    assert_eq!(
        run("ui.panel.auto_hide?id=rbs.mixer", &shown),
        Some(Run::AutoHide(mixer))
    );
    assert_eq!(
        shown.title(&cmd("ui.panel.close?id=rbs.mixer")).as_deref(),
        Some("Close Mixer")
    );
    // The move choices name the edges; next tab stack only with a second stack.
    let choices = shown.choices(&cmd("ui.panel.move?id=rbs.mixer"));
    assert!(choices.iter().any(|(_, v, _)| v == "bottom"));
    // A choice of the panel's menu carries the panel, so it runs on it.
    let menu = crate::context_menu::items(
        rbs_ui::command::Context::Panel,
        &[("id".to_owned(), "rbs.mixer".to_owned())],
        &shown,
    );
    let left = menu
        .iter()
        .flat_map(|i| i.choices.iter())
        .find(|c| c.0 == "Left edge")
        .unwrap();
    assert!(
        matches!(run(&left.1, &shown), Some(Run::MovePanel(..))),
        "{}",
        left.1
    );
    // A locked layout refuses what rearranges; collapse and auto-hide stay.
    let mut locked = rbs_ui::builtin::edit();
    locked.locked = true;
    let shown = Shown {
        workspace: &locked,
        ..shown
    };
    for id in [
        "move?id=rbs.mixer&to=left",
        "float?id=rbs.mixer",
        "close?id=rbs.mixer",
    ] {
        assert!(
            shown.enabled(&cmd(&format!("ui.panel.{id}"))).is_err(),
            "{id}"
        );
    }
    assert!(
        shown
            .enabled(&cmd("ui.panel.collapse?id=rbs.mixer"))
            .is_ok()
    );
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn a_vertical_canvas_running_at_start_opens_no_panel_but_a_later_add_does() {
    let (mut ui, d) = ui("vertical-at-start");
    let vertical = rbs_app::studio_host::VerticalState {
        canvas: rbs_scene::model::CanvasId::from_raw(2),
        size: rbs_core::media::video::Size::new(1080, 1920),
        follow: true,
    };
    // The saved canvas runs again: the panel keeps the place the workspace saved.
    let out = ui.apply(Update::Vertical(Some(vertical)));
    assert!(!out.vertical_added);
    assert_eq!(ui.vertical, Some(vertical));
    // Removed, then added again by the user: its panel opens.
    assert!(!ui.apply(Update::Vertical(None)).vertical_added);
    assert!(ui.apply(Update::Vertical(Some(vertical))).vertical_added);
    let _ = std::fs::remove_dir_all(d);
}

#[test]
#[allow(clippy::unwrap_used)] // Tests fail by panicking.
fn the_vertical_preview_toggle_opens_and_closes_its_panel_while_the_canvas_exists() {
    use crate::menu_bar::{Run, Shown, run};
    use rbs_ui::LayoutCommand as L;
    use rbs_ui::command::{CommandId, CommandState};
    use rbs_ui::panel::PanelId;
    let (mut ui, d) = ui("vertical-preview-toggle");
    ui.state = 1;
    let panel = PanelId::parse(VERTICAL_PANEL).unwrap();
    let toggle = CommandId::parse("canvas.vertical_preview.toggle").unwrap();
    let shown =
        |ui: &StudioUi, ws: &rbs_ui::workspace::Workspace| -> (bool, bool, bool, Option<Run>) {
            let s = Shown {
                workspace: ws,
                workspaces: &[],
                studio: ui,
                panels: Vec::new(),
                themes: Vec::new(),
                experience: crate::background::Experience::Pro,
                density: Default::default(),
                maximized: None,
                camera: Default::default(),
                replay: Default::default(),
                can_undo: false,
                can_redo: false,
                projectors: Vec::new(),
                displays: Vec::new(),
            };
            (
                s.applies(&toggle),
                s.enabled(&toggle).is_ok(),
                s.checked(&toggle),
                run("canvas.vertical_preview.toggle", &s),
            )
        };
    let mut ws = rbs_ui::builtin::edit();
    // No vertical canvas: the toggle is not offered.
    assert_eq!(shown(&ui, &ws), (false, false, false, None));
    // The host's first word is the state at start.
    assert!(!ui.apply(Update::Vertical(None)).vertical_added);
    // Adding one asks for its panel to open.
    let out = ui.apply(Update::Vertical(Some(
        rbs_app::studio_host::VerticalState {
            canvas: rbs_scene::model::CanvasId::from_raw(2),
            size: rbs_core::media::video::Size::new(1080, 1920),
            follow: true,
        },
    )));
    assert!(out.vertical_added);
    assert_eq!(
        shown(&ui, &ws),
        (
            true,
            true,
            false,
            Some(Run::Layout(L::OpenPanel(panel.clone())))
        )
    );
    ws.open(panel.clone()).unwrap();
    assert_eq!(
        shown(&ui, &ws),
        (
            true,
            true,
            true,
            Some(Run::Layout(L::ClosePanel(panel.clone())))
        )
    );
    // Removed while its panel is open: the panel can still be closed.
    let out = ui.apply(Update::Vertical(None));
    assert!(!out.vertical_added);
    assert_eq!(
        shown(&ui, &ws),
        (true, true, true, Some(Run::Layout(L::ClosePanel(panel))))
    );
    let _ = std::fs::remove_dir_all(d);
}

#[test]
#[allow(clippy::unwrap_used)] // Tests fail by panicking.
fn add_source_opens_the_picker_for_a_kind_and_offers_existing_only_when_there_are_some() {
    use crate::menu_bar::{AddWhat, Run, Shown, run};
    use rbs_ui::command::{Context, MenuItem, context_menu};
    let (mut ui, d) = ui("add-source-picker");
    ui.state = 1;
    // The kinds the host reported at start; a kind's code is its place here.
    ui.kind_list = vec![SourceKind::Screen, SourceKind::Camera];
    let ws = rbs_ui::builtin::edit();
    let run_of = |ui: &StudioUi, text: &str| {
        let s = Shown {
            workspace: &ws,
            workspaces: &[],
            studio: ui,
            panels: Vec::new(),
            themes: Vec::new(),
            experience: crate::background::Experience::Pro,
            density: Default::default(),
            maximized: None,
            camera: Default::default(),
            replay: Default::default(),
            can_undo: false,
            can_redo: false,
            projectors: Vec::new(),
            displays: Vec::new(),
        };
        run(text, &s)
    };
    assert_eq!(
        run_of(&ui, "source.add?kind=screen"),
        Some(Run::AddSource(AddWhat::Kind(0)))
    );
    assert_eq!(run_of(&ui, "source.add?kind=bogus"), None);
    // Nothing runs without a kind: the buttons open the menu.
    assert_eq!(run_of(&ui, "source.add"), None);
    // Nothing to offer: "existing" is not offered and does not run.
    assert_eq!(run_of(&ui, "source.add?kind=existing"), None);
    ui.existing = vec![(SourceId::from_raw(7), "Mic".to_owned(), None)];
    assert_eq!(
        run_of(&ui, "source.add?kind=existing"),
        Some(Run::AddSource(AddWhat::Existing))
    );
    // The type menu lists "Existing source" with the types, and only then.
    let ids = |ui: &StudioUi| -> Vec<String> {
        let s = Shown {
            workspace: &ws,
            workspaces: &[],
            studio: ui,
            panels: Vec::new(),
            themes: Vec::new(),
            experience: crate::background::Experience::Pro,
            density: Default::default(),
            maximized: None,
            camera: Default::default(),
            replay: Default::default(),
            can_undo: false,
            can_redo: false,
            projectors: Vec::new(),
            displays: Vec::new(),
        };
        context_menu(Context::AddSource, &[], &s)
            .into_iter()
            .filter_map(|i| match i {
                MenuItem::Command { id, .. } => Some(id.to_string()),
                _ => None,
            })
            .collect()
    };
    assert!(ids(&ui).contains(&"source.add?kind=existing".to_owned()));
    ui.existing.clear();
    assert!(!ids(&ui).iter().any(|i| i.ends_with("existing")));
    std::fs::remove_dir_all(d).ok();
}

#[test]
fn free_collection_name_numbers_when_default_is_taken() {
    let (ui, d) = ui("free-col-name");
    assert_eq!(
        free_collection_name(&ui.user, DEFAULT_NAME),
        "Default 2",
        "a fresh library already has Default"
    );
    ui.user
        .new_collection("Default 2", &ui.canvas, false)
        .unwrap();
    assert_eq!(free_collection_name(&ui.user, DEFAULT_NAME), "Default 3");
    std::fs::remove_dir_all(d).ok();
}

#[test]
fn clearing_the_collection_view_drops_scenes_and_sources() {
    let (mut ui, d) = ui("clear-col-view");
    ui.sources.set_vec(vec![SourceData {
        id: 1,
        name: "Cam".into(),
        ..SourceData::default()
    }]);
    ui.scenes.set_vec(vec![SceneData {
        id: 1,
        name: "Scene".into(),
        live: true,
        preview: false,
        number: 1,
        own_levels: false,
        active: true,
        transition_kind: -1,
        transition_missing: false,
        transition_ms: -1,
        ..SceneData::default()
    }]);
    ui.selected = 1;
    ui.clear_collection_view();
    assert_eq!(ui.sources.row_count(), 0);
    assert_eq!(ui.scenes.row_count(), 0);
    assert_eq!(ui.selected, -1);
    std::fs::remove_dir_all(d).ok();
}

#[test]
fn the_profile_and_collection_commands_run_and_say_why_they_cannot() {
    use crate::menu_bar::{EntryKind, EntryOp, Run, Shown, run};
    use rbs_ui::command::{CommandId, CommandState, Context};
    let (ui, d) = ui("entry-commands");
    let ws = rbs_ui::builtin::edit();
    let s = Shown {
        workspace: &ws,
        workspaces: &[],
        studio: &ui,
        panels: Vec::new(),
        themes: Vec::new(),
        experience: crate::background::Experience::Pro,
        density: Default::default(),
        maximized: None,
        camera: Default::default(),
        replay: Default::default(),
        can_undo: false,
        can_redo: false,
        projectors: Vec::new(),
        displays: Vec::new(),
    };
    let cmd = |t: &str| CommandId::parse(t).unwrap();
    assert_eq!(
        run("ui.profile.new?name=Live", &s),
        Some(Run::Entry(
            EntryKind::Profile,
            EntryOp::New,
            Some("Live".to_owned())
        ))
    );
    // Without a name the window asks.
    assert_eq!(
        run("ui.collection.rename", &s),
        Some(Run::Entry(EntryKind::Collection, EntryOp::Rename, None))
    );
    assert_eq!(
        run("ui.collection.export", &s),
        Some(Run::Entry(EntryKind::Collection, EntryOp::Export, None))
    );
    // Import from OBS opens its wizard; it is not an entry operation (ADR-0131).
    assert_eq!(
        run("ui.collection.import_obs", &s),
        Some(Run::OpenObsImport)
    );
    // The guest window opens from the Output menu (ADR-0139).
    assert_eq!(run("ui.guest.share", &s), Some(Run::OpenGuest(true)));
    assert_eq!(run("ui.guest.add", &s), Some(Run::OpenGuest(false)));
    // A fresh library holds one output profile: the only one cannot be deleted.
    // The only scene collection can be deleted once the studio runs (a Default
    // replacement takes its place); without a studio the switch is refused.
    let why = s.enabled(&cmd("ui.profile.delete")).unwrap_err();
    assert!(why.starts_with("The only"), "ui.profile.delete: {why}");
    assert_eq!(run("ui.profile.delete", &s), None);
    let why = s.enabled(&cmd("ui.collection.delete")).unwrap_err();
    assert!(
        why.contains("studio"),
        "ui.collection.delete without a studio: {why}"
    );
    assert!(s.enabled(&cmd("ui.profile.rename")).is_ok());
    // The two status-bar menus offer the picker's submenu and the commands.
    for c in [Context::Profiles, Context::Collections] {
        let items = crate::context_menu::items(c, &[], &s);
        assert!(items.iter().any(|i| i.title.starts_with("New ")), "{c:?}");
        assert!(
            items.iter().any(|i| i.title.starts_with("Delete ")),
            "{c:?}"
        );
    }
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn the_vertical_output_commands_follow_the_vertical_canvas_and_its_outputs() {
    use crate::menu_bar::{Run, Shown, run};
    use rbs_ui::command::{CommandId, CommandState, Context};
    let (mut ui, d) = ui("vertical-outputs");
    ui.state = 1;
    let ws = rbs_ui::builtin::edit();
    let cmd = |t: &str| CommandId::parse(t).unwrap();
    fn make_shown<'a>(ws: &'a rbs_ui::workspace::Workspace, studio: &'a StudioUi) -> Shown<'a> {
        Shown {
            workspace: ws,
            workspaces: &[],
            studio,
            panels: Vec::new(),
            themes: Vec::new(),
            experience: crate::background::Experience::Pro,
            density: Default::default(),
            maximized: None,
            camera: Default::default(),
            replay: Default::default(),
            can_undo: false,
            can_redo: false,
            projectors: Vec::new(),
            displays: Vec::new(),
        }
    }
    let titles = |ui: &StudioUi| {
        let s = make_shown(&ws, ui);
        crate::context_menu::items(Context::VerticalOutputs, &[], &s)
            .into_iter()
            .map(|i| (i.title, i.enabled, i.checked))
            .collect::<Vec<_>>()
    };
    // No vertical canvas: the ▾ menu has nothing.
    assert!(titles(&ui).is_empty());
    ui.vertical = Some(rbs_app::studio_host::VerticalState {
        canvas: rbs_scene::model::CanvasId::from_raw(2),
        size: rbs_core::media::video::Size::new(1080, 1920),
        follow: true,
    });
    // The with-main choice comes first (ADR-0111 decision 6), then each output.
    // Only the main canvas has a destination: no vertical stream items and no
    // with-main choice for streams (ADR-0148 decision 8).
    ui.stream.server = "rtmp://live.example.com/app".into();
    assert_eq!(
        titles(&ui),
        [
            ("When recording".to_owned(), true, false),
            (String::new(), true, false),
            ("Record main only".to_owned(), true, false),
            ("Record vertical".to_owned(), true, false),
            ("Go live main only".to_owned(), true, false),
            (String::new(), true, false),
            ("Set up vertical stream...".to_owned(), true, false),
        ]
    );
    // "Main + vertical" by default: Record acts on both canvases, and
    // their main-only twins on the main one.
    {
        let s = make_shown(&ws, &ui);
        assert_eq!(run("record.toggle", &s), Some(Run::Record(true)));
        // Go live acts on the main canvas alone: the vertical one has no destination.
        assert_eq!(run("stream.toggle", &s), Some(Run::GoLive(false)));
        assert_eq!(run("record.main.toggle", &s), Some(Run::Record(false)));
        assert_eq!(run("stream.main.toggle", &s), Some(Run::GoLive(false)));
        assert_eq!(
            run("output.with_vertical?kind=record&on=off", &s),
            Some(Run::WithVertical(OutputKind::Record, false))
        );
        assert_eq!(run("output.with_vertical?kind=record", &s), None);
        assert_eq!(
            s.title(&cmd("canvas.add_vertical")).as_deref(),
            Some("Vertical output settings...")
        );
        assert_eq!(run("canvas.remove_vertical", &s), Some(Run::RemoveVertical));
        let choices = s.choices(&cmd("output.with_vertical?kind=stream"));
        assert_eq!(
            choices,
            [
                (
                    "Main + vertical (vertical stream not set up)".to_owned(),
                    "on".to_owned(),
                    true
                ),
                ("Main only".to_owned(), "off".to_owned(), false),
            ]
        );
    }
    ui.vertical_flags = ui.vertical_flags.set(OutputKind::Record, false);
    assert!(!ui.with_vertical(OutputKind::Record));
    // Streams need a destination on both canvases for "Main + vertical".
    assert!(!ui.with_vertical(OutputKind::Stream));
    // Go live with "Main + vertical" and no vertical server: the vertical stream is
    // skipped without an error (ADR-0111 decision 2).
    assert!(!ui.vertical_stream_set_up());
    // Without a vertical server Go live vertical says where to set it up.
    let why = ui.go_live_vertical().unwrap_err();
    assert_eq!(why, format!("Vertical canvas: {}", vertical_setup()));
    assert_eq!(ui.vertical_st, VerticalOut::Off);
    // Running outputs read as what the item does now, and stop or ask first.
    ui.vertical_st = VerticalOut::On;
    ui.apply(Update::VerticalRecording(RecordingUpdate::Started {
        path: d.join("v.mkv"),
        video_encoder: "x".into(),
        audio_encoder: None,
        separate: Vec::new(),
        left_out: 0,
    }));
    assert_eq!(ui.vertical_rec, VerticalOut::On);
    // Each running vertical output has its chip (ADR-0111 decision 6): the stream
    // connects until its server took it.
    let rec = ui.vertical_rec_chip().unwrap();
    assert_eq!(rec.state, ChipState::Running);
    assert_eq!(rec.time_text().len(), "0:00:00".len());
    assert_eq!(ui.vertical_st_chip().unwrap().state, ChipState::Connecting);
    let mut link = Link::default();
    link.connected = true;
    ui.apply(Update::VerticalStream(StreamUpdate::Link(link)));
    assert_eq!(ui.vertical_st_chip().unwrap().state, ChipState::Running);
    assert_eq!(
        titles(&ui)[4..7],
        [
            ("Stop vertical recording".to_owned(), true, true),
            ("Go live main only".to_owned(), true, false),
            ("End vertical stream".to_owned(), true, true),
        ]
    );
    // The vertical outputs run: the canvas cannot be removed yet.
    {
        let s = make_shown(&ws, &ui);
        assert!(s.enabled(&cmd("canvas.remove_vertical")).is_err());
    }
    {
        let s = make_shown(&ws, &ui);
        assert_eq!(
            run("stream.vertical.toggle", &s),
            Some(Run::AskEndVerticalStream)
        );
        assert_eq!(
            run("record.vertical.toggle", &s),
            Some(Run::StopVerticalRecording)
        );
        // The main outputs are not held back by the vertical ones.
        assert!(s.enabled(&cmd("stream.toggle")).is_ok());
        assert!(s.enabled(&cmd("record.toggle")).is_ok());
    }
    // A refused start of another recording leaves the running one running.
    ui.apply(Update::VerticalRecording(RecordingUpdate::NotStarted(
        Message::error_detail("busy"),
    )));
    assert_eq!(ui.vertical_rec, VerticalOut::On);
    // Stopping: the item waits for the host.
    ui.stop_vertical_recording();
    assert_eq!(ui.vertical_rec, VerticalOut::Ending);
    assert!(!titles(&ui)[4].1);
    ui.apply(Update::VerticalRecording(RecordingUpdate::Stopped {
        path: d.join("v.mkv"),
        failure: None,
        frames: 1,
        dropped: 0,
        flush_lost: 0,
    }));
    ui.apply(Update::VerticalStream(StreamUpdate::Ended {
        failure: None,
        frames: 1,
        dropped: 0,
        connects: 1,
    }));
    assert!(!ui.vertical_rec.busy() && !ui.vertical_st.busy());
    assert_eq!(ui.vertical_rec_chip(), None);
    assert_eq!(ui.vertical_st_chip(), None);
    // A start the host refuses ends the wait.
    ui.vertical_st = VerticalOut::Starting;
    let out = ui.apply(Update::VerticalStream(StreamUpdate::NoKey));
    assert_eq!(ui.vertical_st, VerticalOut::Off);
    assert!(out.error.unwrap().starts_with("Vertical canvas: "));
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn the_workspace_commands_run_and_say_why_they_cannot() {
    use crate::menu_bar::{Run, Shown, run};
    use rbs_ui::LayoutCommand as L;
    use rbs_ui::command::{CommandId, CommandState};
    let (ui, d) = ui("workspace-commands");
    let mut ws = rbs_ui::builtin::edit();
    fn shown<'a>(
        ws: &'a rbs_ui::workspace::Workspace,
        studio: &'a StudioUi,
        can_undo: bool,
        can_redo: bool,
    ) -> Shown<'a> {
        Shown {
            workspace: ws,
            workspaces: &[],
            studio,
            panels: Vec::new(),
            themes: Vec::new(),
            experience: crate::background::Experience::Pro,
            density: Default::default(),
            maximized: None,
            camera: Default::default(),
            replay: Default::default(),
            can_undo,
            can_redo,
            projectors: Vec::new(),
            displays: Vec::new(),
        }
    }
    let cmd = |t: &str| CommandId::parse(t).unwrap();
    let s = shown(&ws, &ui, true, false);
    assert_eq!(run("ui.workspace.save", &s), Some(Run::SaveWorkspace));
    assert_eq!(
        run("ui.workspace.save_as?name=Show", &s),
        Some(Run::SaveWorkspaceAs(Some("Show".to_owned())))
    );
    assert_eq!(
        run("ui.workspace.save_as", &s),
        Some(Run::SaveWorkspaceAs(None))
    );
    assert_eq!(run("ui.layout.undo", &s), Some(Run::LayoutHistory(true)));
    assert!(s.enabled(&cmd("ui.layout.redo")).is_err());
    assert_eq!(run("ui.layout.redo", &s), None);
    // Lock toggles with the workspace's state and the title follows it.
    assert_eq!(
        run("ui.layout.lock", &s),
        Some(Run::Layout(L::SetLocked(true)))
    );
    assert_eq!(
        s.title(&cmd("ui.layout.lock")).as_deref(),
        Some("Lock layout")
    );
    ws.locked = true;
    let s = shown(&ws, &ui, false, true);
    assert!(s.checked(&cmd("ui.layout.lock")));
    assert_eq!(
        run("ui.layout.lock", &s),
        Some(Run::Layout(L::SetLocked(false)))
    );
    assert_eq!(
        s.title(&cmd("ui.layout.lock")).as_deref(),
        Some("Unlock layout")
    );
    assert!(s.enabled(&cmd("ui.layout.undo")).is_err());
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn add_source_groups_similar_types_by_their_category_and_keeps_lone_ones_plain() {
    use crate::menu_bar::Shown;
    use rbs_ui::command::{Context, MenuItem, context_menu};
    let (mut ui, d) = ui("add-source-groups");
    ui.state = 1;
    let ws = rbs_ui::builtin::edit();
    let menu = |ui: &StudioUi| -> Vec<(String, Vec<String>)> {
        let s = Shown {
            workspace: &ws,
            workspaces: &[],
            studio: ui,
            panels: Vec::new(),
            themes: Vec::new(),
            experience: crate::background::Experience::Pro,
            density: Default::default(),
            maximized: None,
            camera: Default::default(),
            replay: Default::default(),
            can_undo: false,
            can_redo: false,
            projectors: Vec::new(),
            displays: Vec::new(),
        };
        context_menu(Context::AddSource, &[], &s)
            .into_iter()
            .filter_map(|i| match i {
                MenuItem::Command { id, .. } => Some((id.to_string(), Vec::new())),
                MenuItem::Choices { title, choices, .. } => Some((
                    title,
                    choices.iter().map(|(_, run, _)| run.to_string()).collect(),
                )),
                _ => None,
            })
            .collect()
    };
    use SourceKind as K;
    ui.kind_list = vec![
        K::Screen,
        K::Window,
        K::Camera,
        K::AudioInput,
        K::SystemAudio,
        K::Image,
        K::Color,
        K::Media,
        K::Browser,
        K::Text,
        K::Srt,
    ];
    let rows = menu(&ui);
    let titles: Vec<&str> = rows.iter().map(|(t, _)| t.as_str()).collect();
    assert_eq!(
        titles,
        [
            "Capture",
            "source.add?kind=camera",
            "Audio",
            "Media",
            "source.add?kind=browser",
            "source.add?kind=text",
            // One network type here (no NDI runtime): a plain row, not a group.
            "source.add?kind=org.rbs.source.srt",
        ]
    );
    let media = &rows[3].1;
    assert_eq!(
        media,
        &[
            "source.add?kind=image",
            "source.add?kind=color",
            "source.add?kind=media"
        ]
    );
    assert_eq!(K::Color.label(), "Shape");
    let _ = std::fs::remove_dir_all(d);
}
