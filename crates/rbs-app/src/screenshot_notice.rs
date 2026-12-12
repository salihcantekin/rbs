//! The screenshot command's window side (protocol 1.120): it runs `screenshot.take`
//! and shows the short notice when the file is written or why it was not. Every
//! trigger shows it (menu, shortcut, control API, Stream Deck, MCP): the host tells
//! the window when the file is done, whoever asked.

use std::path::Path;

use rbs_app::studio_host::ApiReply;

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
        Ok(path) => format!("Screenshot saved: {}", file_name(path)),
        Err(why) => why.clone(),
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
