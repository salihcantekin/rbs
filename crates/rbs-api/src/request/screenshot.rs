//! The `screenshot.take` method's answer (protocol 1.120).

use serde::{Deserialize, Serialize};

/// The answer of `screenshot.take` (protocol 1.120): where the picture will be.
///
/// The answer comes once the capture is requested; the file is written a moment
/// later on a worker, so a client that needs the file waits for it to appear. A
/// capture that fails afterwards is shown in the app and logged, and leaves no file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ScreenshotTaken {
    /// The absolute path of the PNG file, in the recording folder.
    pub path: String,
}
