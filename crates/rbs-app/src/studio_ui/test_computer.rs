//! Settings › Recording › Test this computer (ADR-0087 decision 4): the button sends
//! `calibration.run` for the profile in use on the canvas Settings shows, Cancel sends
//! `calibration.cancel`, and the card shows the host's [`Update::Calibration`]: the
//! step while a test runs, then what it measured. Rust keeps no timer: the host's
//! updates move the card, and nothing runs while no test does (P13). The host's last
//! word is kept on the UI thread here, beside the card it feeds.

use rbs_api::types::{
    CalibrationClass, CalibrationEncoder, CalibrationExport, CalibrationPart, CalibrationState,
    CalibrationStop,
};
use rbs_app::studio_host::CalibrationView;

use super::*;

thread_local! {
    /// The host's last word on the test (UI thread).
    static LAST: std::cell::RefCell<Option<CalibrationView>> =
        const { std::cell::RefCell::new(None) };
}

/// Keeps the host's last word for the card (UI thread).
pub(super) fn keep(view: CalibrationView) {
    LAST.with(|l| *l.borrow_mut() = Some(view));
}

/// What the card shows, worked out from the host's last word.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct TestCard {
    /// A test runs: the button reads Cancel.
    pub running: bool,
    /// Cancel was pressed and the test is ending.
    pub cancelling: bool,
    /// When this computer was last measured, or that it never was.
    pub summary: String,
    /// Where the test is, or how it ended; empty before any test in this run.
    pub status: String,
    /// `SettingsStatus` tone: 0 neutral, 1 healthy, 2 problem.
    pub tone: i32,
    /// What the last test measured: (what, value, a problem).
    pub lines: Vec<(String, String, bool)>,
}

/// The codec's name as the Encoding card writes it.
fn codec_name(codec: &str) -> String {
    match codec {
        "h264" => "H.264".to_owned(),
        "hevc" | "h265" => "HEVC".to_owned(),
        "av1" => "AV1".to_owned(),
        other => other.to_uppercase(),
    }
}

/// A size and frame-rate class in short: "1080p60", "over 2160p60",
/// "1080p over 60 fps".
fn class_text(c: &CalibrationClass) -> String {
    let size = match c.size.strip_prefix("above-") {
        Some(lines) => format!("over {lines}p"),
        None => format!("{}p", c.size),
    };
    match c.fps.strip_prefix("above-") {
        Some(fps) => format!("{size} over {fps} fps"),
        None => format!("{size}{}", c.fps),
    }
}

/// One encoder series: how many recordings of its class ran at once. A count the
/// test did not reach the end of (no cap found, time, cancel, an error) is a lower
/// bound.
fn encoder_line(e: &CalibrationEncoder, name_of: &dyn Fn(&str) -> String) -> (String, String) {
    let what = format!(
        "{}, {} {}",
        name_of(&e.adapter),
        codec_name(&e.class.codec),
        class_text(&e.class)
    );
    let exact = matches!(
        e.stopped_by,
        CalibrationStop::Refused | CalibrationStop::Late
    );
    let value = if exact {
        format!("{} at once", e.sessions)
    } else {
        format!("{} or more at once", e.sessions)
    };
    (what, value)
}

/// One export class: the graphics card's time for one separate video file a frame.
fn export_line(x: &CalibrationExport) -> (String, String, bool) {
    let size = match x.size.strip_prefix("above-") {
        Some(lines) => format!("over {lines}p"),
        None => format!("{}p", x.size),
    };
    let what = format!("Graphics card, one {size} separate file");
    if x.kept_up {
        let ms = x.time_us as f64 / 1000.0;
        (what, format!("{ms:.1} ms a frame"), false)
    } else {
        (what, "Too slow to keep up".to_owned(), true)
    }
}

/// The folder's write speed in megabytes a second.
fn speed_text(bytes_per_second: u64) -> String {
    let mb = bytes_per_second as f64 / 1_000_000.0;
    if mb >= 100.0 {
        format!("{mb:.0} MB/s")
    } else {
        format!("{mb:.1} MB/s")
    }
}

/// The card for the host's last word `view` (`None` before the first). `name_of`
/// gives an encoder's name by adapter id; `date` writes a Unix time as a local date.
pub(super) fn card(
    view: Option<&CalibrationView>,
    name_of: &dyn Fn(&str) -> String,
    date: &dyn Fn(u64) -> String,
) -> TestCard {
    let mut card = TestCard {
        summary: "Not tested yet".to_owned(),
        ..TestCard::default()
    };
    let Some(view) = view else {
        return card;
    };
    if let Some(at) = view.measured_at {
        card.summary = format!("Last tested {}", date(at));
    }
    match &view.state {
        CalibrationState::Running {
            step,
            steps,
            part,
            adapter,
            cancelling,
        } => {
            card.running = true;
            card.cancelling = *cancelling;
            let what = match (part, adapter) {
                _ if *cancelling => "Stopping the test".to_owned(),
                (CalibrationPart::Export, _) => "Testing the graphics card".to_owned(),
                (CalibrationPart::Write, _) => "Testing the recording folder".to_owned(),
                (_, Some(a)) => format!("Testing {}", name_of(a)),
                (_, None) => "Testing the encoders".to_owned(),
            };
            card.status = format!("{what}… step {} of {}", (*step).max(1), (*steps).max(1));
        }
        CalibrationState::Done {
            partial,
            cancelled,
            saved,
            encoders,
            write_speed,
            exports,
            ..
        } => {
            let (status, tone) = if !saved {
                (
                    "The results could not be saved. They count until RBS quits.",
                    2,
                )
            } else if *cancelled {
                ("Cancelled. What was measured before is kept.", 0)
            } else if *partial {
                (
                    "Done. Some parts stopped early, so they show at least what ran.",
                    1,
                )
            } else {
                (
                    "Done. Recordings and separate files now use these numbers.",
                    1,
                )
            };
            card.status = status.to_owned();
            card.tone = tone;
            card.lines = encoders
                .iter()
                .map(|e| {
                    let (what, value) = encoder_line(e, name_of);
                    (what, value, false)
                })
                .chain(exports.iter().map(export_line))
                .chain(write_speed.map(|s| ("Recording folder".to_owned(), speed_text(s), false)))
                .collect();
        }
        CalibrationState::Failed { message, .. } => {
            card.status = format!("The test did not finish: {message}.");
            card.tone = 2;
        }
        _ => {}
    }
    card
}

/// A Unix time as the local date, "18 December 2026".
fn local_date(at: u64) -> String {
    i64::try_from(at)
        .ok()
        .and_then(|s| chrono::DateTime::from_timestamp(s, 0))
        .map(|t| {
            t.with_timezone(&chrono::Local)
                .format("%-d %B %Y")
                .to_string()
        })
        .unwrap_or_default()
}

impl StudioUi {
    /// Test: measures the saved recording settings of the canvas Settings shows. A
    /// refusal (an output runs, a test already runs) shows in the error bar.
    pub fn test_computer(&self) {
        let canvas = match self.settings_canvas {
            OutputCanvas::Main => OutputTarget::Main,
            OutputCanvas::Vertical => OutputTarget::Vertical,
        };
        self.call(rbs_api::Command::CalibrationRun(
            rbs_api::request::CalibrationRun {
                profile: rbs_app::record_profile::API_PROFILE_ID.to_owned(),
                canvas: Some(canvas),
            },
        ));
    }

    /// Cancel: ends the running test; what it measured so far is kept.
    pub fn cancel_test(&self) {
        self.call(rbs_api::Command::CalibrationCancel);
    }

    /// The card's values in a window's `Outputs` global.
    pub(super) fn push_test_computer(&self, g: &Outputs<'_>) {
        let name_of = |id: &str| {
            self.encoders
                .iter()
                .find(|e| e.id == id)
                .map_or_else(|| id.to_owned(), |e| e.name.clone())
        };
        let c = LAST.with(|l| card(l.borrow().as_ref(), &name_of, &local_date));
        g.set_test_running(c.running);
        g.set_test_cancelling(c.cancelling);
        g.set_test_summary(c.summary.into());
        g.set_test_status(c.status.into());
        g.set_test_tone(c.tone);
        let lines: Vec<StatRow> = c
            .lines
            .into_iter()
            .map(|(label, value, bad)| StatRow {
                heading: false,
                label: label.into(),
                value: value.into(),
                bad,
            })
            .collect();
        g.set_test_lines(ModelRc::new(VecModel::from(lines)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rbs_api::types::CalibrationCode;

    fn class(size: &str, fps: &str) -> CalibrationClass {
        CalibrationClass {
            codec: "h264".into(),
            size: size.into(),
            fps: fps.into(),
            rate: "cbr".into(),
        }
    }

    fn names(id: &str) -> String {
        if id == "nvenc" {
            "NVIDIA NVENC".into()
        } else {
            id.into()
        }
    }

    fn day(at: u64) -> String {
        format!("day {at}")
    }

    fn view(state: CalibrationState, measured_at: Option<u64>) -> CalibrationView {
        CalibrationView { state, measured_at }
    }

    #[test]
    fn before_any_test_the_card_says_it_was_never_tested() {
        let c = card(None, &names, &day);
        assert_eq!(c.summary, "Not tested yet");
        assert!(!c.running);
        assert!(c.status.is_empty() && c.lines.is_empty());
        let c = card(Some(&view(CalibrationState::Idle, Some(7))), &names, &day);
        assert_eq!(c.summary, "Last tested day 7");
    }

    #[test]
    fn a_running_test_names_its_part_and_step() {
        let running = |part, adapter: Option<&str>, cancelling| CalibrationState::Running {
            step: 3,
            steps: 9,
            part,
            adapter: adapter.map(str::to_owned),
            cancelling,
        };
        let c = card(
            Some(&view(
                running(CalibrationPart::Encoder, Some("nvenc"), false),
                None,
            )),
            &names,
            &day,
        );
        assert!(c.running && !c.cancelling);
        assert_eq!(c.status, "Testing NVIDIA NVENC… step 3 of 9");
        let c = card(
            Some(&view(running(CalibrationPart::Export, None, false), None)),
            &names,
            &day,
        );
        assert_eq!(c.status, "Testing the graphics card… step 3 of 9");
        let c = card(
            Some(&view(running(CalibrationPart::Write, None, true), None)),
            &names,
            &day,
        );
        assert!(c.cancelling);
        assert_eq!(c.status, "Stopping the test… step 3 of 9");
    }

    #[test]
    fn a_finished_test_lists_each_encoder_the_export_and_the_folder() {
        let done = CalibrationState::Done {
            partial: false,
            cancelled: false,
            saved: true,
            encoders: vec![
                CalibrationEncoder {
                    adapter: "nvenc".into(),
                    class: class("1080", "60"),
                    sessions: 3,
                    pixels_per_second: 0,
                    stopped_by: CalibrationStop::Late,
                },
                CalibrationEncoder {
                    adapter: "x264".into(),
                    class: class("above-2160", "above-60"),
                    sessions: 1,
                    pixels_per_second: 0,
                    stopped_by: CalibrationStop::Limit,
                },
            ],
            write_speed: Some(1_234_000_000),
            write_partial: false,
            skipped: Vec::new(),
            exports: vec![CalibrationExport {
                size: "1080".into(),
                format: rbs_api::types::CalibrationExportFormat::Nv12,
                time_us: 1204,
                gpu_us: Some(4210),
                kept_up: true,
            }],
            exports_skipped: Vec::new(),
        };
        let c = card(Some(&view(done, Some(9))), &names, &day);
        assert!(!c.running);
        assert_eq!(c.tone, 1);
        assert_eq!(c.summary, "Last tested day 9");
        let line = |a: &str, b: &str| (a.to_owned(), b.to_owned(), false);
        assert_eq!(
            c.lines,
            vec![
                line("NVIDIA NVENC, H.264 1080p60", "3 at once"),
                line("x264, H.264 over 2160p over 60 fps", "1 or more at once"),
                line("Graphics card, one 1080p separate file", "1.2 ms a frame"),
                line("Recording folder", "1234 MB/s"),
            ]
        );
    }

    #[test]
    fn an_export_that_did_not_keep_up_is_a_problem_line() {
        let x = CalibrationExport {
            size: "2160".into(),
            format: rbs_api::types::CalibrationExportFormat::P010,
            time_us: 40_000,
            gpu_us: None,
            kept_up: false,
        };
        assert_eq!(
            export_line(&x),
            (
                "Graphics card, one 2160p separate file".to_owned(),
                "Too slow to keep up".to_owned(),
                true
            )
        );
    }

    #[test]
    fn a_failed_or_unsaved_test_is_a_problem() {
        let failed = CalibrationState::Failed {
            code: CalibrationCode::DeviceLost,
            message: "the graphics card was lost".into(),
        };
        let c = card(Some(&view(failed, None)), &names, &day);
        assert_eq!(c.tone, 2);
        assert_eq!(
            c.status,
            "The test did not finish: the graphics card was lost."
        );
        let unsaved = CalibrationState::Done {
            partial: false,
            cancelled: false,
            saved: false,
            encoders: Vec::new(),
            write_speed: None,
            write_partial: false,
            skipped: Vec::new(),
            exports: Vec::new(),
            exports_skipped: Vec::new(),
        };
        assert_eq!(card(Some(&view(unsaved, None)), &names, &day).tone, 2);
    }
}
