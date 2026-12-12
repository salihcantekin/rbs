//! The system file dialog for import and export (ADR-0051).

use std::path::PathBuf;

/// A file to import; `Ok(None)` when cancelled.
#[cfg(any(target_os = "macos", windows))]
pub async fn open(title: &str) -> Result<Option<PathBuf>, String> {
    Ok(rfd::AsyncFileDialog::new()
        .set_title(title)
        .add_filter("RBS settings", &["toml"])
        .pick_file()
        .await
        .map(|f| f.path().to_owned()))
}

/// An OBS scene collection; `Ok(None)` when cancelled.
#[cfg(any(target_os = "macos", windows))]
pub async fn open_json(title: &str) -> Result<Option<PathBuf>, String> {
    Ok(rfd::AsyncFileDialog::new()
        .set_title(title)
        .add_filter("OBS scene collection", &["json"])
        .pick_file()
        .await
        .map(|f| f.path().to_owned()))
}

/// A PNG or JPEG picture (ADR-0171 decision 3); `Ok(None)` when cancelled.
#[cfg(any(target_os = "macos", windows))]
pub async fn open_png(title: &str) -> Result<Option<PathBuf>, String> {
    Ok(rfd::AsyncFileDialog::new()
        .set_title(title)
        .add_filter("Image", &["png", "jpg", "jpeg"])
        .pick_file()
        .await
        .map(|f| f.path().to_owned()))
}

/// A media file for the Media source; `Ok(None)` when cancelled.
/// Images decode in pure Rust; video uses the platform decoder.
#[cfg(any(target_os = "macos", windows))]
pub async fn open_media(title: &str) -> Result<Option<PathBuf>, String> {
    Ok(rfd::AsyncFileDialog::new()
        .set_title(title)
        .add_filter(
            "Media",
            &[
                "mp4", "mkv", "webm", "mov", "m4v", "mp3", "wav", "flac", "aac", "gif", "png",
                "apng", "webp",
            ],
        )
        .add_filter("All files", &["*"])
        .pick_file()
        .await
        .map(|f| f.path().to_owned()))
}

/// A folder of pictures for a slide show (ADR-0171); `Ok(None)` when cancelled.
#[cfg(any(target_os = "macos", windows))]
pub async fn open_folder(title: &str) -> Result<Option<PathBuf>, String> {
    Ok(rfd::AsyncFileDialog::new()
        .set_title(title)
        .pick_folder()
        .await
        .map(|f| f.path().to_owned()))
}

/// A text file a text source reads (ADR-0129); `Ok(None)` when cancelled.
#[cfg(any(target_os = "macos", windows))]
pub async fn open_text(title: &str) -> Result<Option<PathBuf>, String> {
    Ok(rfd::AsyncFileDialog::new()
        .set_title(title)
        .add_filter("Text", &["txt", "md", "csv", "log"])
        .add_filter("All files", &["*"])
        .pick_file()
        .await
        .map(|f| f.path().to_owned()))
}

/// A page file a browser source shows (ADR-0109 decision 4); `Ok(None)` when
/// cancelled.
#[cfg(any(target_os = "macos", windows))]
pub async fn open_page(title: &str) -> Result<Option<PathBuf>, String> {
    Ok(rfd::AsyncFileDialog::new()
        .set_title(title)
        .add_filter("Web page", &["html", "htm", "svg"])
        .add_filter("All files", &["*"])
        .pick_file()
        .await
        .map(|f| f.path().to_owned()))
}

/// Where to export; `Ok(None)` when cancelled.
#[cfg(any(target_os = "macos", windows))]
pub async fn save(title: &str, file_name: &str) -> Result<Option<PathBuf>, String> {
    Ok(rfd::AsyncFileDialog::new()
        .set_title(title)
        .add_filter("RBS settings", &["toml"])
        .set_file_name(file_name)
        .save_file()
        .await
        .map(|f| f.path().to_owned()))
}

#[cfg(not(any(target_os = "macos", windows)))]
const NONE: &str = "Import and export need a file dialog, which RBS does not have on this system yet. Copy the files in the profiles or scenes folder of the settings folder instead.";

#[cfg(not(any(target_os = "macos", windows)))]
pub async fn open(_title: &str) -> Result<Option<PathBuf>, String> {
    Err(NONE.into())
}

#[cfg(not(any(target_os = "macos", windows)))]
pub async fn open_json(_title: &str) -> Result<Option<PathBuf>, String> {
    Err(NONE.into())
}

#[cfg(not(any(target_os = "macos", windows)))]
pub async fn open_png(_title: &str) -> Result<Option<PathBuf>, String> {
    Err(NONE.into())
}

#[cfg(not(any(target_os = "macos", windows)))]
pub async fn open_media(_title: &str) -> Result<Option<PathBuf>, String> {
    Err(NONE.into())
}

#[cfg(not(any(target_os = "macos", windows)))]
pub async fn open_folder(_title: &str) -> Result<Option<PathBuf>, String> {
    Err(NONE.into())
}

#[cfg(not(any(target_os = "macos", windows)))]
pub async fn open_text(_title: &str) -> Result<Option<PathBuf>, String> {
    Err(NONE.into())
}

#[cfg(not(any(target_os = "macos", windows)))]
pub async fn open_page(_title: &str) -> Result<Option<PathBuf>, String> {
    Err(NONE.into())
}

#[cfg(not(any(target_os = "macos", windows)))]
pub async fn save(_title: &str, _file_name: &str) -> Result<Option<PathBuf>, String> {
    Err(NONE.into())
}
