//! How a source's row names its kind and its faults (moved from `studio_ui.rs`).

pub(crate) mod automation_names;
pub(crate) mod guest_facts;

use rbs_api::types::TargetPresence;
use rbs_app::studio_host::{SourceKind, Target};
use rbs_app::studio_host::{SourceRow, SourceStatus};
use rbs_core::fault::SourceFault;

/// The reason a source is unavailable, in plain words for its kind (ADR-0077).
pub(super) fn unavailable_text(fault: SourceFault, kind: Option<SourceKind>) -> &'static str {
    use SourceKind as K;
    match (fault, kind) {
        (SourceFault::TargetGone, Some(K::Window)) => "Window closed",
        (SourceFault::TargetGone, Some(K::Screen)) => "Display disconnected",
        (SourceFault::TargetGone, Some(K::Camera)) => "Camera unplugged",
        (SourceFault::TargetGone, Some(K::AudioInput)) => "Microphone not found",
        (SourceFault::TargetGone, Some(K::SystemAudio)) => "Audio output not found",
        (SourceFault::TargetGone, Some(K::ApplicationAudio | K::Application)) => {
            "Application not running"
        }
        (SourceFault::TargetGone, _) => "Source not found",
        (SourceFault::PermissionDenied, Some(K::Camera)) => "Camera access denied",
        (SourceFault::PermissionDenied, Some(K::AudioInput)) => "Microphone access denied",
        (SourceFault::PermissionDenied, _) => "Access denied",
        (SourceFault::Busy, Some(K::Camera)) => "Camera in use by another app",
        (SourceFault::Busy, _) => "In use by another app",
        _ => "Not available",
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
        Some(SourceKind::Browser | SourceKind::Ndi) => "globe",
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
pub(super) const TYPE_MISSING: &str = "This source's type is not installed. Its settings are kept.";

/// The status text of a source's row and whether it is healthy. A guest source shows
/// its pairing's state, as the guest poll last read it.
pub(super) fn row_status(r: &SourceRow) -> (String, bool) {
    // A type this computer does not have (a source made on another OS, or one whose
    // runtime is not installed) never runs: the row says so instead of looking idle
    // (ADR-0221 decision 5, the sentence of `control-api.md`).
    if r.type_missing {
        return (TYPE_MISSING.to_owned(), false);
    }
    match &r.status {
        SourceStatus::Running if r.kind == Some(SourceKind::Guest) => {
            crate::guest_page::source_line(r.id.get())
                .unwrap_or_else(|| ("Connecting…".to_owned(), false))
        }
        SourceStatus::Running => ("Running".to_owned(), true),
        SourceStatus::Idle => ("Not shown, closed".to_owned(), true),
        SourceStatus::Failed(why) => (format!("Not running: {why}"), false),
        SourceStatus::Unavailable { fault, .. } => {
            (unavailable_text(*fault, r.kind).to_owned(), false)
        }
    }
}

/// Tells the guest poll how many guest sources the list holds, and which of them are
/// connected (an empty guest can be replaced by one of those).
pub(super) fn note_guest_sources(rows: &[SourceRow]) {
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
/// replaced (it has no pairing and is not pairing now).
pub(super) fn base_data(r: &SourceRow) -> crate::ui::SourceData {
    let guest = r.kind == Some(SourceKind::Guest);
    crate::ui::SourceData {
        guest,
        guest_loose: guest && crate::guest_page::source_loose(r.id.get()),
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
        assert_eq!(row_status(&r), (TYPE_MISSING.to_owned(), false));
        // Whatever the studio reports, the missing type is the reason shown.
        r.status = SourceStatus::Failed("no adapter".into());
        assert_eq!(row_status(&r), (TYPE_MISSING.to_owned(), false));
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
