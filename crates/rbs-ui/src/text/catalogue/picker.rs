//! Pickers.

messages! {
    #[doc = "Allow screen recording to list windows."]
    picker_allow_screen_recording_list_windows = "picker.allow-screen-recording-list-windows": "Allow screen recording to list windows.";
    #[doc = "Choose a display first."]
    picker_choose_display_first = "picker.choose-display-first": "Choose a display first.";
    #[doc = "This display capture cannot list windows."]
    picker_display_capture_list_windows = "picker.display-capture-list-windows": "This display capture cannot list windows.";
    #[doc = "The source is gone."]
    picker_source_gone = "picker.source-gone": "The source is gone.";
    #[doc = "The windows could not be listed."]
    picker_windows_listed = "picker.windows-listed": "The windows could not be listed.";
    #[doc = "{name} is not available any more."]
    picker_named_unavailable = "picker.named-unavailable": "{name} is not available any more.", name: Name;
    #[doc = "The {kind} picker is not available any more."]
    picker_kind_unavailable = "picker.kind-unavailable": "The {kind} picker is not available any more.", kind: Detail;
    #[doc = "The {kind} could not be chosen. {why}"]
    picker_not_chosen = "picker.not-chosen": "The {kind} could not be chosen. {why}", kind: Detail, why: Message;
    #[doc = "The picker could not start: {detail}."]
    picker_not_started = "picker.not-started": "The picker could not start: {detail}.", detail: Detail;
}
