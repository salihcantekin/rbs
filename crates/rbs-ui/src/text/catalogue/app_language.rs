//! The Language row of Settings › General (ADR-0273 decision 6).

messages! {
    /// The first entry of the Language list while the system's language is not offered.
    app_language_system = "app-language.system": "Use the system language";
    /// The first entry while the system's language is offered: its own name in brackets.
    app_language_system_is = "app-language.system-is": "Use the system language ({name})", name: Name;
    /// The last entry of the Language list: opens Settings › Add-ons.
    app_language_more = "app-language.more": "More languages…";
    /// The choice could not be written to `app.toml`.
    app_language_not_saved = "app-language.not-saved": "The language was not saved: {why}", why: Detail;
    /// A language file that could not be used; English shows instead.
    app_language_not_loaded = "app-language.not-loaded": "{name} could not be loaded, so English is shown: {why}", name: Name, why: Detail;
}
