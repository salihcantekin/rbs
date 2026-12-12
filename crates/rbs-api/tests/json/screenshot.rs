//! `screenshot.take` (protocol 1.120).

use super::*;

#[test]
fn screenshot_take_decodes_with_or_without_params_and_answers_a_path() {
    use rbs_api::request::ScreenshotTaken;
    let decode = |text: &str| match JsonCodec.decode(text).map(|m| m.request) {
        Ok(Request::Command(c)) => Ok(c),
        Ok(other) => panic!("not a command: {other:?}"),
        Err(e) => Err(e.error.kind),
    };
    assert_eq!(
        decode(r#"{"jsonrpc":"2.0","id":1,"method":"screenshot.take","params":{}}"#),
        Ok(Command::ScreenshotTake)
    );
    assert_eq!(
        decode(r#"{"jsonrpc":"2.0","id":1,"method":"screenshot.take"}"#),
        Ok(Command::ScreenshotTake)
    );
    let answer = serde_json::to_value(ScreenshotTaken {
        path: "/v/RBS 2026-11-28 20-21-39.png".into(),
    })
    .unwrap();
    assert_eq!(
        answer,
        serde_json::json!({"path": "/v/RBS 2026-11-28 20-21-39.png"})
    );
}
