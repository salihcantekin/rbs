//! Cursor as a separate track (ADR-0247 decision 2, ADR-0249): the window owns the
//! `recording.cursor` section of the output profile and hands it to the studio as
//! `settings.set {cursor_track}` (protocol 1.150), so the host's checks and the
//! cursor override run on one path for the window and every client.

use rbs_app::record_profile::{CURSOR_TRACK_SECTION, CursorTrack};
use rbs_app::user_session::UserSession;

use super::StudioUi;

/// The saved section, or the defaults when it is absent, does not load or was
/// written by a newer RBS.
pub(super) fn load(user: &UserSession) -> CursorTrack {
    CursorTrack::from_section(user.section::<CursorTrack>(CURSOR_TRACK_SECTION))
}

/// The `settings.set` patch that hands `track` to the studio.
pub(super) fn patch(track: &CursorTrack) -> rbs_api::request::SettingsPatch {
    rbs_api::request::SettingsPatch {
        cursor_track: Some(rbs_api::types::CursorTrackSettings {
            enabled: track.enabled,
            render_at_stop: track.render_at_stop,
            layer_size: Some(track.layer_size),
        }),
        ..rbs_api::request::SettingsPatch::default()
    }
}

impl StudioUi {
    /// Hands the saved settings to the studio, at start and after a profile switch.
    /// A refusal (Input monitoring no longer allowed) shows in the error bar and
    /// leaves the saved section as it is, so the feature comes back with the
    /// permission.
    pub(super) fn send_cursor_track(&self) {
        self.call(rbs_api::Command::SettingsSet(patch(&self.cursor_track)));
    }

    /// Settings › Recording's switch: asks the studio, which checks it (a running
    /// take, Input monitoring, asked first when it can be) and sends back what it
    /// accepted; a refusal shows in the error bar.
    pub fn set_cursor_track(&self, on: bool) {
        let track = CursorTrack {
            enabled: on,
            ..self.cursor_track.clone()
        };
        self.call(rbs_api::Command::SettingsSet(patch(&track)));
    }

    /// Settings › Recording's Make the cursor layer when the recording stops.
    pub fn set_cursor_render(&self, on: bool) {
        let track = CursorTrack {
            render_at_stop: on,
            ..self.cursor_track.clone()
        };
        self.call(rbs_api::Command::SettingsSet(patch(&track)));
    }

    /// Settings › Recording's Cursor size: the entry at `index` of the offered sizes.
    pub fn set_cursor_size(&self, index: i32) {
        let Some(size) = rbs_app::option_lists::CURSOR_SIZES.at(index) else {
            return;
        };
        let track = CursorTrack {
            layer_size: size,
            ..self.cursor_track.clone()
        };
        self.call(rbs_api::Command::SettingsSet(patch(&track)));
    }

    /// Saves what the studio accepted (a Mirror update, ADR-0163).
    pub(super) fn cursor_track_changed(&mut self, track: &CursorTrack) {
        self.cursor_track = track.clone();
        if let Err(why) = self
            .user
            .set_section(CURSOR_TRACK_SECTION, &self.cursor_track)
        {
            self.profile_note = rbs_ui::text::show(
                &rbs_ui::text::Message::app_w_cursor_track_not_saved(why.to_string()),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use rbs_app::record_profile::CursorTrack;

    #[test]
    fn the_patch_carries_only_the_cursor_track() {
        let p = super::patch(&CursorTrack {
            enabled: true,
            ..CursorTrack::default()
        });
        let t = p
            .cursor_track
            .as_ref()
            .map(|t| (t.enabled, t.render_at_stop, t.layer_size));
        assert_eq!(t, Some((true, true, Some(100))));
        assert_eq!(
            rbs_api::request::SettingsPatch {
                cursor_track: None,
                ..p
            },
            rbs_api::request::SettingsPatch::default()
        );
    }

    /// The Source settings window has its own globals: its Show the cursor row locks
    /// only if that window is told too (owner's Mac test, 2026-12-15).
    #[test]
    fn the_source_settings_window_learns_that_the_track_is_on() {
        use crate::ui::{GlobalsOf, Outputs, SourceSettingsWindow};
        use slint::ComponentHandle;

        i_slint_backend_testing::init_no_event_loop();
        let (mut ui, d) = crate::studio_ui::tests::ui("cursor-lock");
        let w = SourceSettingsWindow::new().unwrap();
        ui.cursor_track.enabled = true;
        ui.push_source_settings(&w.globals());
        assert!(w.global::<Outputs>().get_rec_cursor_on());
        ui.cursor_track.enabled = false;
        ui.push_source_settings(&w.globals());
        assert!(!w.global::<Outputs>().get_rec_cursor_on());
        let _ = std::fs::remove_dir_all(&d);
    }
}
