//! The `cursor_track` field of `settings.set` (protocol 1.150, ADR-0247 decision 2,
//! ADR-0249): Cursor as a separate track. Turning it on or off hides or restores the
//! cursor in every output through the studio's cursor override (ADR-0249 decision 1);
//! the sources' saved *Show the cursor* is never written.

use rbs_sources::permissions::{PermissionKind, PermissionStatus};

use super::*;
use crate::record_profile::CursorTrack;

impl Host {
    /// Checks the `cursor_track` field of a patch; nothing changes. Changing the
    /// switch is refused while a main-canvas recording runs (ADR-0249 decision 4), and
    /// turning it on while the input monitor cannot start (decision 6).
    pub(super) fn check_cursor_track(
        &self,
        asked: Option<&api::CursorTrackSettings>,
    ) -> Result<Option<CursorTrack>, ApiError> {
        let Some(a) = asked else {
            return Ok(None);
        };
        let turning = a.enabled != self.recording.cursor_track;
        if turning && self.outs[slot(OutputCanvas::Main)].recording.is_some() {
            return Err(ApiError::new(
                ErrorKind::Conflict,
                "Stop the recording to change this",
            ));
        }
        if turning && a.enabled {
            let status = self
                .adapters
                .sources
                .permission(PermissionKind::InputMonitoring)
                .status;
            if let Some(why) = input_refusal(status) {
                return Err(ApiError::new(ErrorKind::Conflict, why));
            }
        }
        let layer_size = match a.layer_size {
            None => self.recording.cursor_layer_size,
            Some(s) if crate::record_profile::CURSOR_LAYER_SIZE_RANGE.contains(&s) => s,
            Some(_) => {
                return Err(ApiError::new(
                    ErrorKind::InvalidParams,
                    "layer_size is a percent from 25 to 400",
                ));
            }
        };
        Ok(Some(CursorTrack {
            enabled: a.enabled,
            render_at_stop: a.render_at_stop,
            layer_size,
            ..CursorTrack::default()
        }))
    }

    /// Applies a checked `cursor_track`: the override changes with the switch and the
    /// sources showing the cursor are opened again once; the window saves the section.
    /// True when something changed.
    pub(super) fn apply_cursor_track(
        &mut self,
        track: Option<CursorTrack>,
        notify: &dyn Fn(Update),
    ) -> bool {
        let Some(track) = track else {
            return false;
        };
        let r = &self.recording;
        if track.enabled == r.cursor_track
            && track.render_at_stop == r.cursor_render_at_stop
            && track.layer_size == r.cursor_layer_size
        {
            return false;
        }
        self.recording.cursor_track = track.enabled;
        self.recording.cursor_render_at_stop = track.render_at_stop;
        self.recording.cursor_layer_size = track.layer_size;
        // Owed layers are looked for once the feature is on (ADR-0247 decision 9).
        if track.enabled {
            self.search_owed_cursor_layers();
        } else {
            self.forget_owed_cursor_layers(notify);
        }
        if self
            .studio
            .set_cursor_override(track.enabled.then_some(false))
        {
            self.apply(notify);
        }
        notify(Update::CursorTrack(track));
        true
    }

    /// Refuses a `source.set_settings` that changes a cursor source's *Show the
    /// cursor* while the feature is on (ADR-0249 decision 5). A patch carrying the
    /// saved value passes, and so do the bulk paths, which never come here.
    pub(super) fn check_cursor_setting(
        &self,
        source: SourceId,
        patch: &std::collections::BTreeMap<String, serde_json::Value>,
    ) -> Result<(), ApiError> {
        if !self.recording.cursor_track {
            return Ok(());
        }
        let Some(asked) = patch.get(rbs_sources::types::keys::CURSOR) else {
            return Ok(());
        };
        let Some(s) = self.collection.source(source) else {
            return Ok(());
        };
        if !rbs_sources::schema::has_cursor(&s.type_id) {
            return Ok(());
        }
        let saved = match s.settings.get(rbs_sources::types::keys::CURSOR) {
            Some(rbs_scene::model::SettingValue::Bool(b)) => *b,
            _ => true,
        };
        // `null` removes the key, which is the default: shown.
        let wanted = asked.as_bool().unwrap_or(true);
        if wanted == saved {
            return Ok(());
        }
        Err(ApiError::new(
            ErrorKind::Conflict,
            "the pointer is recorded as a separate track (Settings › Recording); turn that off to change Show the cursor",
        ))
    }

    /// The `cursor_track` field of `settings.get` (protocol 1.150).
    pub(super) fn api_cursor_track(&self) -> api::CursorTrackSettings {
        api::CursorTrackSettings {
            enabled: self.recording.cursor_track,
            render_at_stop: self.recording.cursor_render_at_stop,
            layer_size: Some(self.recording.cursor_layer_size),
        }
    }
}

/// Why turning the feature on is refused for an Input Monitoring status: the window
/// asks first where the OS can still ask (ADR-0141 decision 4); a client never
/// prompts.
fn input_refusal(status: PermissionStatus) -> Option<&'static str> {
    match status {
        PermissionStatus::Managed | PermissionStatus::Blocked => {
            Some("Input monitoring is not allowed; allow it in the system settings first")
        }
        PermissionStatus::NotAsked => Some(
            "Input monitoring has not been allowed yet; turn this on in the window to be asked",
        ),
        PermissionStatus::Unavailable => {
            Some("this computer cannot follow the pointer, so it cannot record a cursor track")
        }
        PermissionStatus::Unknown
        | PermissionStatus::AskedEachTime
        | PermissionStatus::Allowed
        | PermissionStatus::NotNeeded => None,
    }
}
