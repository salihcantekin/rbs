//! Filters.

messages! {
    #[doc = "The chain has {count} filters; position {index} is past its end."]
    filter_chain_has_filters_position_past = "filter.chain-has-filters-position-past": "The chain has {count} filters; position {index} is past its end.", count: Int, index: Int;
    #[doc = "This filter is not available in this version."]
    filter_filter_available_version = "filter.filter-available-version": "This filter is not available in this version.";
    #[doc = "This filter stays after the pointer filters."]
    filter_filter_stays_after_pointer_filters = "filter.filter-stays-after-pointer-filters": "This filter stays after the pointer filters.";
    #[doc = "Pointer filters stay before the other filters."]
    filter_pointer_filters_stay_before_other = "filter.pointer-filters-stay-before-other": "Pointer filters stay before the other filters.";
    #[doc = "Pointer zoom stays after the other pointer filters."]
    filter_pointer_zoom_stays_after_other = "filter.pointer-zoom-stays-after-other": "Pointer zoom stays after the other pointer filters.";
    #[doc = "A source can have one {name}."]
    filter_source_have_one = "filter.source-have-one": "A source can have one {name}.", name: Name;
    #[doc = "There is no filter {filter}."]
    filter_there_filter = "filter.there-filter": "There is no filter {filter}.", filter: Int;
    #[doc = "There is no filter type {type_id}."]
    filter_there_filter_type = "filter.there-filter-type": "There is no filter type {type_id}.", type_id: Detail;
    #[doc = "There is no look {look}."]
    filter_there_look = "filter.there-look": "There is no look {look}.", look: Detail;
    #[doc = "There is no source {id} for the {what}."]
    filter_there_source = "filter.there-source": "There is no source {id} for the {what}.", id: Detail, what: Detail;
    #[doc = "This version has no filter type {type_id}; it can only be moved, turned on or off, or removed."]
    filter_version_has_filter_type_only = "filter.version-has-filter-type-only": "This version has no filter type {type_id}; it can only be moved, turned on or off, or removed.", type_id: Detail;
    #[doc = "{name} has no setting {key}."]
    filter_has_setting = "filter.has-setting": "{name} has no setting {key}.", name: Name, key: Detail;
    #[doc = "{label} has the wrong kind of value."]
    filter_has_wrong_kind_value = "filter.has-wrong-kind-value": "{label} has the wrong kind of value.", label: Name;
    #[doc = "{owner} cannot use its own sound as its {to_lowercase}."]
    filter_use_own_sound = "filter.use-own-sound": "{owner} cannot use its own sound as its {to_lowercase}.", owner: Detail, to_lowercase: Detail;
    #[doc = "{name} has a picture; only a sound source can be the {to_lowercase}."]
    filter_has_picture_only_sound_source = "filter.has-picture-only-sound-source": "{name} has a picture; only a sound source can be the {to_lowercase}.", name: Name, to_lowercase: Detail;
    #[doc = "{name} has no picture to change."]
    filter_has_picture_change = "filter.has-picture-change": "{name} has no picture to change.", name: Name;
    #[doc = "{name} has a picture; the voice chain is for sound sources."]
    filter_has_picture_voice_chain_sound = "filter.has-picture-voice-chain-sound": "{name} has a picture; the voice chain is for sound sources.", name: Name;
    #[doc = "{label} is a live setting; use filter.flip_live to change it."]
    filter_live_setting_use_filter_flip = "filter.live-setting-use-filter-flip": "{label} is a live setting; use filter.flip_live to change it.", label: Name;
    #[doc = "{name} has no live setting {key}."]
    filter_has_live_setting = "filter.has-live-setting": "{name} has no live setting {key}.", name: Name, key: Detail;
    #[doc = "{name} has no sound to delay."]
    filter_has_sound_delay = "filter.has-sound-delay": "{name} has no sound to delay.", name: Name;
    #[doc = "{name} needs a Screen capture or Window capture that can follow the pointer."]
    filter_needs_screen_capture_window_capture = "filter.needs-screen-capture-window-capture": "{name} needs a Screen capture or Window capture that can follow the pointer.", name: Name;
    /// A video filter added to a source with only sound.
    filter_sound_only_video_filter = "filter.sound-only-video-filter": "{name} has only sound; {filter} is a video filter.", name: Name, filter: Name;
    /// An audio filter added to a source with a picture.
    filter_picture_audio_filter = "filter.picture-audio-filter": "{name} has a picture; {filter} is an audio filter.", name: Name, filter: Name;
    /// A video filter added to a bus (protocol 1.166).
    filter_bus_video_filter = "filter.bus-video-filter": "A bus carries sound; {filter} is a video filter.", filter: Name;
    /// `filter.add` with both or neither of `source` and `bus`.
    filter_source_or_bus = "filter.source-or-bus": "Name a source or a bus for the filter, not both.";
    /// `filter.add` on a bus the main canvas does not have.
    filter_there_bus = "filter.there-bus": "There is no bus {bus}.", bus: Detail;
}
