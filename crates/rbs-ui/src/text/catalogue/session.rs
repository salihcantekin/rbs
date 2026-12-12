//! The user session and its files.

messages! {
    /// The user data folder is open in another RBS, so profiles and collections are read-only.
    session_profiles_and_collections_read_only = "session.profiles-and-collections-read-only": "Output profiles and scene collections: {why}.", why: Detail;
    #[doc = "The output profiles could not be listed. {why}"]
    session_profiles_not_listed = "session.profiles-not-listed": "The output profiles could not be listed. {why}", why: Message;
    #[doc = "The scene collections could not be listed. {why}"]
    session_collections_not_listed = "session.collections-not-listed": "The scene collections could not be listed. {why}", why: Message;
    #[doc = "{file} was not loaded: {why}."]
    session_file_not_loaded = "session.file-not-loaded": "{file} was not loaded: {why}.", file: Detail, why: Detail;
    #[doc = "A new output profile could not be made. {why}"]
    session_new_profile_not_made = "session.new-profile-not-made": "A new output profile could not be made. {why}", why: Message;
    #[doc = "A new scene collection could not be made. {why}"]
    session_new_collection_not_made = "session.new-collection-not-made": "A new scene collection could not be made. {why}", why: Message;
    #[doc = "The old recording settings were not moved. {why}"]
    session_old_recording_settings_not_moved = "session.old-recording-settings-not-moved": "The old recording settings were not moved. {why}", why: Message;
    #[doc = "The old stream settings were not moved. {why}"]
    session_old_stream_settings_not_moved = "session.old-stream-settings-not-moved": "The old stream settings were not moved. {why}", why: Message;
    #[doc = "Output profiles and scene collections cannot be saved. {why}"]
    session_library_cannot_save = "session.library-cannot-save": "Output profiles and scene collections cannot be saved. {why}", why: Message;
    #[doc = "The last used profile and collection could not be read: {detail}."]
    session_current_not_used = "session.current-not-used": "The last used profile and collection could not be read: {detail}.", detail: Detail;
    #[doc = "The output profile {name} could not be loaded, so default settings are used. {why}"]
    session_profile_not_loaded = "session.profile-not-loaded": "The output profile {name} could not be loaded, so default settings are used. {why}", name: Name, why: Message;
    #[doc = "The scene collection {name} could not be loaded, so a new one is used; the file is kept beside it. {why}"]
    session_collection_not_loaded = "session.collection-not-loaded": "The scene collection {name} could not be loaded, so a new one is used; the file is kept beside it. {why}", name: Name, why: Message;
    #[doc = "Changes cannot be saved: {detail}."]
    session_changes_cannot_be_saved = "session.changes-cannot-be-saved": "Changes cannot be saved: {detail}.", detail: Detail;
}
