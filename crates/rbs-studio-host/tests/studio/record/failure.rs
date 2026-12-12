//! A studio that fails while it records (ADR-0099 decisions 2, 3 and 7): the
//! recording ends with the reason, its file is finished, and only then does the
//! window hear that the studio stopped.

use super::*;

#[test]
fn repeated_panics_while_recording_end_the_recording_before_the_studio_fails() {
    let Some(gpu) = gpu() else { return };
    let dir = std::env::temp_dir().join(format!("rbs-app-fault-rounds-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let clock = TestClock::new();
    let (host, rx) = ready(gpu, &clock, Fault::RoundsWhileRecording(3));

    let file = dir.join("take.mkv");
    crate::record_into(&host, file.clone(), None);
    let mut ended = None;
    let why = next(&rx, |u| match u {
        Update::Recording(RecordingUpdate::Started { .. }) => None,
        Update::Recording(r @ RecordingUpdate::Stopped { .. }) => {
            ended = Some(r);
            None
        }
        Update::Failed(why) => Some(why),
        _ => None,
    });
    assert!(why.english().contains("repeated internal errors"), "{why}");
    match ended.expect("the recording ended before the studio failed") {
        RecordingUpdate::Stopped { path, failure, .. } => {
            assert_eq!(path, file);
            assert_eq!(failure.map(|f| f.english()), Some(why.english()));
        }
        other => panic!("{other:?}"),
    }
    assert!(
        std::fs::read(&file).unwrap().ends_with(TRAILER),
        "finished file"
    );

    // The failed studio ignores window commands without panicking, and its control
    // thread still ends when the window drops it.
    crate::record_into(&host, dir.join("refused.mkv"), None);
    drop(host);
    assert!(!dir.join("refused.mkv").exists());
    let _ = std::fs::remove_dir_all(&dir);
}
