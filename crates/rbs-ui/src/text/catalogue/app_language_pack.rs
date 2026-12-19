//! The language rows of Settings › Add-ons (ADR-0273 decision 10).

messages! {
    /// The help line of a language pack that can be downloaded: its size.
    app_language_pack_download = "app-language-pack.download": "{size} download.", size: Bytes;
    /// The help line of a language whose file comes in the package.
    app_language_pack_shipped = "app-language-pack.shipped": "Ships with RBS.";
    /// The status beside Check for languages before the first check of this run.
    app_language_pack_not_checked = "app-language-pack.not-checked": "Not checked yet";
    /// The status while the language list is fetched.
    app_language_pack_checking = "app-language-pack.checking": "Checking…";
    /// The status after a check: how many languages the list offers.
    app_language_pack_available = "app-language-pack.available": "{n} language available" / "{n} languages available", n: Count;
    /// The status after a check that could not fetch the list.
    app_language_pack_failed = "app-language-pack.failed": "Could not reach GitHub";
}
