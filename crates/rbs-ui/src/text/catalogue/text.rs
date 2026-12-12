//! Text sources.

messages! {
    #[doc = "Only a countdown for a length or a stopwatch has a timer."]
    text_only_countdown_length_stopwatch_has = "text.only-countdown-length-stopwatch-has": "Only a countdown for a length or a stopwatch has a timer.";
    #[doc = "The text could not be measured."]
    text_text_measured = "text.text-measured": "The text could not be measured.";
    #[doc = "No text renderer is installed."]
    text_text_renderer_installed = "text.text-renderer-installed": "No text renderer is installed.";
    /// A text box change during a take that records the text's picture separately (ADR-0129 decision 5).
    text_stop_recording_to_change_box = "text.stop-recording-to-change-box": "Stop recording to change the box: the separate picture track keeps one size.";
    /// The same, for the named text source.
    text_stop_recording_to_change_named_box = "text.stop-recording-to-change-named-box": "{name}: Stop recording to change the box: the separate picture track keeps one size.", name: Name;
}
