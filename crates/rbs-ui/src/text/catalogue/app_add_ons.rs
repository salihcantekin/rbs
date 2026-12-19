//! Sentences of the Add-ons page (rbs-app `add_on_text`).

messages! {
    /// A size in gigabytes, one decimal.
    app_size_gb = "app-add-ons.size-gb": "{size} GB", size: Detail;
    /// A size in megabytes.
    app_size_mb = "app-add-ons.size-mb": "{size} MB", size: Int;
    /// An add-on's download and unpacked sizes.
    app_sizes = "app-add-ons.sizes": "{download} download, {disk} on disk.", download: Message, disk: Message;
    /// An add-on's summary followed by an extra sentence.
    app_summary_extra = "app-add-ons.summary-extra": "{summary} {extra}", summary: Detail, extra: Detail;
    /// Why a download failed: network.
    app_fail_network = "app-add-ons.fail-network": "The download failed. Check your connection.";
    /// Why a download failed: untrusted host.
    app_fail_host = "app-add-ons.fail-host": "The download went to a server RBS does not trust.";
    /// Why a download failed: too large.
    app_fail_too_large = "app-add-ons.fail-too-large": "The download was larger than expected.";
    /// Why a download failed: hash mismatch.
    app_fail_hash = "app-add-ons.fail-hash": "The download was damaged or changed on the way.";
    /// Why a download failed: unsafe archive.
    app_fail_archive = "app-add-ons.fail-archive": "The download has files RBS will not unpack.";
    /// Why a download failed: no space.
    app_fail_no_space = "app-add-ons.fail-no-space": "There is not enough free space.";
    /// Why a download failed: write error.
    app_fail_io = "app-add-ons.fail-io": "The files could not be written.";
    /// Why a download failed: other.
    app_fail_other = "app-add-ons.fail-other": "The download failed.";
    /// An add-on that does not run on this computer.
    app_not_available = "app-add-ons.not-available": "Not available for this computer";
    /// Download progress.
    app_downloading = "app-add-ons.downloading": "Downloading: {done} of {total} MB.", done: Int, total: Int;
    /// The download is being checked.
    app_verifying = "app-add-ons.verifying": "Checking the download…";
    /// The add-on is being installed.
    app_installing = "app-add-ons.installing": "Installing…";
    /// The installed version.
    app_installed = "app-add-ons.installed": "Installed {version}", version: Detail;
    /// A row's button: download the add-on.
    app_action_download = "app-add-ons.action-download": "Download";
    /// A row's button: cancel the running download.
    app_action_cancel = "app-add-ons.action-cancel": "Cancel";
    /// A row's button: remove every version.
    app_action_remove = "app-add-ons.action-remove": "Remove";
    /// A row's button: update to the catalog's version.
    app_action_update = "app-add-ons.action-update": "Update";
    /// A row's button: try again after a failure.
    app_action_retry = "app-add-ons.action-retry": "Retry";
    /// The built-in browser engine's name (`rbs-browser-cef/cef-pin.toml`).
    app_browser_engine_name = "app-add-ons.browser-engine-name": "Browser engine";
    /// The built-in browser engine's summary (`rbs-browser-cef/cef-pin.toml`).
    app_browser_engine_summary = "app-add-ons.browser-engine-summary": "Lets browser sources show web pages.";
}
