//! What the window does when the recording starts, does not start or stops
//! ([`RecordingUpdate`]), and the note of separate video files a start left out
//! because this computer could not take them (ADR-0087 decision 6).

use super::*;
use rbs_ui::text::Message as Msg;

/// `message` in the window's words.
fn t(message: &Msg) -> String {
    rbs_app::host_text::text(message)
}

/// The recording note when `n` separate video files were left out: what happened,
/// and where to measure what this computer can take.
pub(super) fn left_out_note(n: usize) -> String {
    t(&Msg::app_sm_left_out(n))
}

impl StudioUi {
    /// Takes a recording update of the main canvas.
    pub(super) fn recording(&mut self, r: RecordingUpdate, out: &mut Applied) {
        match r {
            RecordingUpdate::Started {
                path,
                video_encoder,
                audio_encoder,
                separate,
                left_out,
            } => {
                rbs_core::info!(
                    Area::Record,
                    "recording to {} (video: {video_encoder}, audio: {})",
                    path.display(),
                    audio_encoder.as_deref().unwrap_or("none")
                );
                self.rec_state = rec_state::RECORDING;
                self.rec_file = Some((path, Instant::now()));
                self.rec_separate = separate;
                self.rec_file_audio = self.profile.format.is_audio_only();
                self.rec_markers = 0;
                self.rec_markers_shown = self.profile.editor_project.is_some();
                self.rec_pause[0] = None;
                if left_out > 0 {
                    self.set_note(left_out_note(left_out), true);
                } else if !self.rec_file_audio {
                    self.set_note(t(&Msg::app_sm_video_encoder(video_encoder.as_str())), false);
                }
                self.silent_start(0, out);
            }
            // A recording started with the stream (or by a control API client) runs
            // while Record was on its way: the recording that runs is shown already.
            RecordingUpdate::NotStarted(why) if self.rec_state != rec_state::STARTING => {
                rbs_core::warn!(Area::Record, "record refused: {why}");
            }
            RecordingUpdate::NotStarted(why) => {
                rbs_core::error!(Area::Record, "the recording did not start: {why}");
                self.silence_checked[0] = false;
                self.rec_state = rec_state::OFF;
                self.rec_file = None;
                self.rec_file_audio = false;
                self.rec_separate.clear();
                self.set_note(t(&Msg::app_sm_recording_not_started(why.clone())), true);
            }
            RecordingUpdate::Stopped {
                path,
                failure,
                frames,
                dropped,
                flush_lost,
            } => {
                self.rec_pause[0] = None;
                self.rec_state = rec_state::OFF;
                self.rec_file = None;
                self.rec_file_audio = false;
                self.rec_separate.clear();
                destinations::log_rec_stopped(frames, dropped, flush_lost, failure.as_ref());
                out.error = self.note_stopped(path, failure, frames, dropped);
            }
        }
    }
}

impl StudioUi {
    /// The recording's duration so far, while one runs.
    /// The main recording's time recorded (pauses left out, ADR-0124) and its file.
    pub fn recording_for(&self) -> Option<(Duration, String)> {
        self.rec_file.as_ref().map(|(p, since)| {
            let recorded = match self.rec_pause[0] {
                Some((s, _)) if s.paused => Duration::from_nanos(s.recorded_ns),
                Some((s, at)) => Duration::from_nanos(s.recorded_ns) + at.elapsed(),
                None => since.elapsed(),
            };
            (recorded, file_name(p))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::left_out_note;

    #[test]
    fn the_left_out_note_counts_the_files_and_says_where_to_test() {
        assert_eq!(
            left_out_note(1),
            "Recording. 1 separate video file was left out: this computer cannot record \
             that many at once. Test this computer in Settings › Recording measures what \
             it can take."
        );
        assert!(left_out_note(2).starts_with("Recording. 2 separate video files were left out"));
    }
}
