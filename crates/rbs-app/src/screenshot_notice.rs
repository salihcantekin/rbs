//! The screenshot command's window side (protocol 1.120): it runs `screenshot.take`
//! and shows the short notice when the file is written or why it was not. The
//! cursor layer made after a stop shows its notices here too (ADR-0247). Every
//! trigger shows it (menu, shortcut, control API, Stream Deck, MCP): the host tells
//! the window when the file is done, whoever asked.

use std::path::Path;

use rbs_app::studio_host::ApiReply;
use rbs_ui::text::Message as Msg;

/// `message` in the window's words.
fn t(message: &Msg) -> String {
    rbs_app::host_text::text(message)
}

use crate::{App, UiError};

/// `screenshot.take` for the window; the notice shows a refusal, so the error bar does
/// not (as for `replay.save`).
pub fn take(app: &mut App) {
    app.studio
        .call_as(rbs_api::Command::ScreenshotTake, ApiReply::Quiet);
}

/// The host's answer: a notice that closes by itself.
pub fn saved(app: &mut App, result: &Result<std::path::PathBuf, String>) {
    app.show_error(UiError::Notice(match result {
        Ok(path) => t(&Msg::app_sh_screenshot_saved(file_name(path))),
        Err(why) => why.clone(),
    }));
}

/// The cursor layer after a stop (ADR-0247 decision 9): a notice when it starts and
/// when it is done or why not; its progress goes to the quit question.
pub fn cursor_layer(app: &mut App, u: &rbs_app::studio_host::CursorLayerUpdate) {
    use rbs_app::studio_host::CursorLayerUpdate as L;
    app.studio.cursor_layer_update(u);
    match u {
        L::Started { .. } => crate::quit::layer(app, Some(0)),
        L::Progress(p) => crate::quit::layer(app, Some(*p)),
        L::Done(_) => crate::quit::layer(app, None),
        L::Waiting(_) | L::Owed(_) => {}
    }
    app.show_error(UiError::Notice(match u {
        L::Started { file } => t(&Msg::app_sh_cursor_started(file.as_str())),
        L::Progress(_) | L::Waiting(_) | L::Owed(_) => return,
        L::Done(Ok(path)) => t(&Msg::app_sh_cursor_saved(file_name(path))),
        L::Done(Err(why)) => why.clone(),
    }));
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

#[cfg(test)]
mod tests {
    use super::file_name;
    use std::path::Path;

    #[test]
    fn the_notice_names_the_file_not_the_folder() {
        assert_eq!(
            file_name(Path::new("/v/RBS 2026-11-28 20-21-39.png")),
            "RBS 2026-11-28 20-21-39.png"
        );
    }
}
