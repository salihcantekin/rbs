//! Sentences of the Test this computer card.

messages! {
    /// Tc over lines.
    app_tc_over_lines = "app-test-computer.over-lines": "over {lines}p", lines: Detail;
    /// Tc lines.
    app_tc_lines = "app-test-computer.lines": "{lines}p", lines: Detail;
    /// Tc size over fps.
    app_tc_size_over_fps = "app-test-computer.size-over-fps": "{size} over {fps} fps", size: Detail, fps: Detail;
    /// Tc size fps.
    app_tc_size_fps = "app-test-computer.size-fps": "{size}{fps}", size: Detail, fps: Detail;
    /// Tc encoder what.
    app_tc_encoder_what = "app-test-computer.encoder-what": "{adapter}, {codec} {class}", adapter: Detail, codec: Detail, class: Detail;
    /// Tc at once.
    app_tc_at_once = "app-test-computer.at-once": "{n} at once", n: Int;
    /// Tc or more at once.
    app_tc_or_more_at_once = "app-test-computer.or-more-at-once": "{n} or more at once", n: Int;
    /// Tc export what.
    app_tc_export_what = "app-test-computer.export-what": "Graphics card, one {size} separate file", size: Detail;
    /// Tc ms a frame.
    app_tc_ms_a_frame = "app-test-computer.ms-a-frame": "{ms} ms a frame", ms: Detail;
    /// Tc too slow.
    app_tc_too_slow = "app-test-computer.too-slow": "Too slow to keep up";
    /// Tc mb s.
    app_tc_mb_s = "app-test-computer.mb-s": "{speed} MB/s", speed: Detail;
    /// Tc last tested.
    app_tc_last_tested = "app-test-computer.last-tested": "Last tested {date}", date: Detail;
    /// Tc not tested.
    app_tc_not_tested = "app-test-computer.not-tested": "Not tested yet";
    /// Tc stopping.
    app_tc_stopping = "app-test-computer.stopping": "Stopping the test";
    /// Tc testing gpu.
    app_tc_testing_gpu = "app-test-computer.testing-gpu": "Testing the graphics card";
    /// Tc testing folder.
    app_tc_testing_folder = "app-test-computer.testing-folder": "Testing the recording folder";
    /// Tc testing encoder.
    app_tc_testing_encoder = "app-test-computer.testing-encoder": "Testing {name}", name: Detail;
    /// Tc testing encoders.
    app_tc_testing_encoders = "app-test-computer.testing-encoders": "Testing the encoders";
    /// Tc step.
    app_tc_step = "app-test-computer.step": "{what}… step {step} of {steps}", what: Message, step: Int, steps: Int;
    /// Tc not saved.
    app_tc_not_saved = "app-test-computer.not-saved": "The results could not be saved. They count until RBS quits.";
    /// Tc cancelled.
    app_tc_cancelled = "app-test-computer.cancelled": "Cancelled. What was measured before is kept.";
    /// Tc partial.
    app_tc_partial = "app-test-computer.partial": "Done. Some parts stopped early, so they show at least what ran.";
    /// Tc done.
    app_tc_done = "app-test-computer.done": "Done. Recordings and separate files now use these numbers.";
    /// Tc folder.
    app_tc_folder = "app-test-computer.folder": "Recording folder";
    /// Tc failed.
    app_tc_failed = "app-test-computer.failed": "The test did not finish: {message}.", message: Detail;
}
