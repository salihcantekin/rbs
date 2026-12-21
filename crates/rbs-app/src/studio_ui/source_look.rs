//! How a source's row names its kind and its faults (moved from `studio_ui.rs`).

pub(crate) mod automation_names;
pub(crate) mod guest_facts;
pub(crate) mod srt_lines;

use rbs_api::types::TargetPresence;
use rbs_app::studio_host::{SourceKind, Target};
use rbs_app::studio_host::{SourceRow, SourceStatus};
use rbs_core::fault::SourceFault;

/// The reason a source is unavailable, in plain words for its kind (ADR-0077).
pub(super) fn unavailable_text(fault: SourceFault, kind: Option<SourceKind>) -> String {
    use SourceKind as K;
    match (fault, kind) {
        (SourceFault::TargetGone, Some(K::Window)) => {
            rbs_ui::text::show(&rbs_ui::text::Message::app_w_window_closed())
        }
        (SourceFault::TargetGone, Some(K::Screen)) => {
            rbs_ui::text::show(&rbs_ui::text::Message::app_w_display_disconnected())
        }
        (SourceFault::TargetGone, Some(K::Camera)) => {
            rbs_ui::text::show(&rbs_ui::text::Message::app_w_camera_unplugged())
        }
        (SourceFault::TargetGone, Some(K::AudioInput)) => {
            rbs_ui::text::show(&rbs_ui::text::Message::app_w_microphone_not_found())
        }
        (SourceFault::TargetGone, Some(K::SystemAudio)) => {
            rbs_ui::text::show(&rbs_ui::text::Message::app_w_audio_output_not_found())
        }
        (SourceFault::TargetGone, Some(K::ApplicationAudio | K::Application)) => {
            rbs_ui::text::show(&rbs_ui::text::Message::app_w_application_not_running())
        }
        (SourceFault::TargetGone, _) => {
            rbs_ui::text::show(&rbs_ui::text::Message::app_w_source_not_found())
        }
        (SourceFault::PermissionDenied, Some(K::Camera)) => {
            rbs_ui::text::show(&rbs_ui::text::Message::app_w_camera_access_denied())
        }
        (SourceFault::PermissionDenied, Some(K::AudioInput)) => {
            rbs_ui::text::show(&rbs_ui::text::Message::app_w_microphone_access_denied())
        }
        (SourceFault::PermissionDenied, _) => {
            rbs_ui::text::show(&rbs_ui::text::Message::app_w_access_denied())
        }
        (SourceFault::Busy, Some(K::Camera)) => {
            rbs_ui::text::show(&rbs_ui::text::Message::app_w_camera_in_use_by_another_app())
        }
        (SourceFault::Busy, _) => {
            rbs_ui::text::show(&rbs_ui::text::Message::app_w_in_use_by_another_app())
        }
        _ => rbs_ui::text::show(&rbs_ui::text::Message::app_w_not_available()),
    }
}

/// A display, a window or an application: its targets have pictures, a cursor and
/// "Capture audio too".
pub(super) fn pictured(kind: SourceKind) -> bool {
    matches!(
        kind,
        SourceKind::Screen | SourceKind::Window | SourceKind::Application
    )
}

/// The icon a source's row shows for its kind (design system icon set).
pub(super) fn source_icon(kind: Option<SourceKind>) -> &'static str {
    match kind {
        Some(SourceKind::Screen) => "monitor",
        Some(SourceKind::Window) => "window",
        // Two overlapping windows (ADR-0212, owner D2).
        Some(SourceKind::Application) => "windows",
        Some(SourceKind::Camera) => "camera",
        Some(SourceKind::AudioInput) => "mic",
        Some(SourceKind::SystemAudio | SourceKind::ApplicationAudio) => "speaker",
        Some(SourceKind::Image | SourceKind::Slideshow) => "image",
        Some(SourceKind::Color) => "palette",
        Some(SourceKind::Media) => "film",
        Some(SourceKind::AudioFile) => "music",
        // Network sources (NDI, SRT: ADR-0275) share the network globe.
        Some(SourceKind::Browser | SourceKind::Ndi | SourceKind::Srt) => "globe",
        // Until the text UI (ADR-0129 phase (f)) brings its own icon.
        Some(SourceKind::Text) => "text",
        // A guest keeps the default icon until its own is approved with the Guests UI.
        Some(SourceKind::Guest) | None => "window",
    }
}

/// The Source tab's advice under the current target when its picture is not on screen
/// (ADR-0212 decision 4): macOS draws a window on a desktop that is not shown for nobody.
pub(super) fn hidden_note(t: &Target) -> &'static str {
    match t.presence {
        Some(TargetPresence::FullScreen | TargetPresence::NotShown) => {
            "macOS shows this picture only while its desktop is shown. The picture holds until then."
        }
        Some(TargetPresence::Shown) | None => "",
    }
}

/// The status of a source whose type is not installed here (ADR-0221 decision 5).
pub(super) fn type_missing() -> String {
    rbs_ui::text::show(&rbs_ui::text::Message::app_w_this_source_s_type_is_not_installed())
}

/// The status text of a source's row and whether it is healthy. A guest source shows
/// its pairing's state, as the guest poll last read it.
pub(super) fn row_status(r: &SourceRow) -> (String, bool) {
    // A type this computer does not have (a source made on another OS, or one whose
    // runtime is not installed) never runs: the row says so instead of looking idle
    // (ADR-0221 decision 5, the sentence of `control-api.md`).
    if r.type_missing {
        return (type_missing(), false);
    }
    match &r.status {
        SourceStatus::Running if r.kind == Some(SourceKind::Guest) => {
            crate::guest_page::source_line(r.id.get()).unwrap_or_else(|| {
                (
                    rbs_ui::text::show(&rbs_ui::text::Message::app_w_connecting()).to_owned(),
                    false,
                )
            })
        }
        // An SRT source says how its connection is (ADR-0275), read about once a second.
        SourceStatus::Running if r.srt.is_some() => {
            srt_lines::row_line(r.id.get()).unwrap_or_else(|| {
                let idle = rbs_app::srt_card::idle_line();
                (idle.state, false)
            })
        }
        SourceStatus::Running => (
            rbs_ui::text::show(&rbs_ui::text::Message::app_w_running()).to_owned(),
            true,
        ),
        SourceStatus::Idle => (
            rbs_ui::text::show(&rbs_ui::text::Message::app_w_not_shown_closed()).to_owned(),
            true,
        ),
        SourceStatus::Failed(why) => (
            rbs_ui::text::show(&rbs_ui::text::Message::app_w_not_running_why(why)),
            false,
        ),
        SourceStatus::Unavailable { fault, .. } => {
            (unavailable_text(*fault, r.kind).to_owned(), false)
        }
    }
}

/// Tells the guest poll how many guest sources the list holds, and which of them are
/// connected (an empty guest can be replaced by one of those); and the SRT status poll
/// which SRT sources it holds (ADR-0275).
pub(super) fn note_guest_sources(rows: &[SourceRow]) {
    srt_lines::note(rows);
    let guests = || rows.iter().filter(|r| r.kind == Some(SourceKind::Guest));
    crate::guest_page::guest_source_count(guests().count());
    crate::guest_page::set_choices(
        guests()
            .filter(|r| crate::guest_page::source_line(r.id.get()).is_some_and(|(_, ok)| ok))
            .map(|r| (r.id.get(), r.name.clone()))
            .collect(),
    );
}

/// The row's data with what only a guest source has: whether it can be connected or
/// replaced (it has no pairing and is not pairing now), and whether it is an SRT
/// source (its settings card is on the Source tab, ADR-0275).
pub(super) fn base_data(r: &SourceRow) -> crate::ui::SourceData {
    let guest = r.kind == Some(SourceKind::Guest);
    crate::ui::SourceData {
        guest,
        guest_loose: guest && crate::guest_page::source_loose(r.id.get()),
        srt: r.srt.is_some(),
        ..crate::ui::SourceData::default()
    }
}

impl super::StudioUi {
    /// A web page with no address (ADR-0149) or a guest not connected yet draws
    /// nothing: the preview outlines where it sits.
    pub(super) fn draws_nothing(&self, id: i32) -> bool {
        self.browser_rows
            .get(&id)
            .is_some_and(|(s, _)| !super::browser_props::has_address(s))
            || crate::guest_page::source_loose(id as u32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_source_whose_type_is_not_installed_says_so_instead_of_looking_idle() {
        // A Mac Application source opened on Windows, or NDI with no runtime: no
        // state comes from the studio, so it would read "Not shown, closed" (ADR-0221).
        let mut r = crate::studio_ui::multi_select::member_tests::row(1, None, 0.0);
        r.status = SourceStatus::Idle;
        assert!(
            row_status(&r).1,
            "an idle source of an installed type is fine"
        );
        r.type_missing = true;
        assert_eq!(row_status(&r), (type_missing(), false));
        // Whatever the studio reports, the missing type is the reason shown.
        r.status = SourceStatus::Failed("no adapter".into());
        assert_eq!(row_status(&r), (type_missing(), false));
    }

    #[test]
    fn a_running_srt_source_shows_its_connection_not_running() {
        let mut r = crate::studio_ui::multi_select::member_tests::row(41, None, 0.0);
        r.kind = Some(SourceKind::Srt);
        r.type_id = SourceKind::Srt.type_id();
        r.status = SourceStatus::Running;
        r.srt = Some(rbs_app::studio_host::SrtRow {
            settings: Default::default(),
            control: None,
        });
        assert_eq!(source_icon(r.kind), "globe");
        // It has no kind code, yet its settings card is on the Source tab.
        assert!(base_data(&r).srt);
        assert!(
            !base_data(&crate::studio_ui::multi_select::member_tests::row(
                42, None, 0.0
            ))
            .srt
        );
        // Before the list is noted, and in Standby (no control yet): connecting.
        assert_eq!(row_status(&r), ("Connecting…".to_owned(), false));
        srt_lines::note(std::slice::from_ref(&r));
        assert_eq!(
            srt_lines::row_line(41),
            Some(("Connecting…".to_owned(), false))
        );
        assert_eq!(row_status(&r), ("Connecting…".to_owned(), false));
        // Another kind is untouched.
        let other = crate::studio_ui::multi_select::member_tests::row(42, None, 0.0);
        assert_eq!(srt_lines::row_line(42), None);
        assert!(row_status(&other).1);
        srt_lines::note(&[]);
        assert_eq!(srt_lines::row_line(41), None);
    }

    #[test]
    fn the_source_tab_advises_on_a_window_whose_desktop_is_not_shown() {
        let mut t = Target {
            name: "Docs".into(),
            adapter: "test".into(),
            target: "Docs".into(),
            is_default: false,
            size: None,
            app: Some("Chrome".into()),
            recent: None,
            picker: false,
            mic: None,
            sound: true,
            presence: None,
            display: None,
        };
        assert_eq!(hidden_note(&t), "");
        t.presence = Some(TargetPresence::Shown);
        assert_eq!(hidden_note(&t), "");
        for p in [TargetPresence::FullScreen, TargetPresence::NotShown] {
            t.presence = Some(p);
            assert!(hidden_note(&t).starts_with("macOS shows this picture only"));
        }
    }
}
