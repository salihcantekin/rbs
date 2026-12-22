//! Sources that could not be made or set (`rbs_sources::SourceError`, ADR-0215 decision 3).

messages! {
    #[doc = "RBS has no source type {type_id}."]
    source_error_unknown_type = "source-error.unknown-type": "RBS has no source type {type_id}.", type_id: Detail;
    #[doc = "Nothing on this computer can capture this kind of source."]
    source_error_no_adapter = "source-error.no-adapter": "Nothing on this computer can capture this kind of source.";
    #[doc = "The capture method {adapter} is not available on this computer."]
    source_error_adapter_unavailable = "source-error.adapter-unavailable": "The capture method {adapter} is not available on this computer.", adapter: Detail;
    #[doc = "Choose what this source shows: there is nothing to show by default."]
    source_error_no_target = "source-error.no-target": "Choose what this source shows: there is nothing to show by default.";
    #[doc = "The setting {key} must be {expected}."]
    source_error_invalid_setting = "source-error.invalid-setting": "The setting {key} must be {expected}.", key: Detail, expected: Detail;
    #[doc = "The capture could not start: {detail}."]
    source_error_capture = "source-error.capture": "The capture could not start: {detail}.", detail: Detail;
    #[doc = "The audio device could not be opened: {detail}."]
    source_error_audio = "source-error.audio": "The audio device could not be opened: {detail}.", detail: Detail;
    #[doc = "The picture could not be read: {detail}."]
    source_error_image = "source-error.image": "The picture could not be read: {detail}.", detail: Detail;
    #[doc = "The media file could not be opened: {detail}."]
    source_error_media = "source-error.media": "The media file could not be opened: {detail}.", detail: Detail;
    #[doc = "The media settings are not valid: {detail}."]
    source_error_media_settings = "source-error.media-settings": "The media settings are not valid: {detail}.", detail: Detail;
    #[doc = "This file has no picture. To play its sound, add it as an Audio file source."]
    source_error_no_picture = "source-error.no-picture": "This file has no picture. To play its sound, add it as an Audio file source.";
    #[doc = "This file has no sound."]
    source_error_no_sound = "source-error.no-sound": "This file has no sound.";
    #[doc = "RBS cannot play this video's codec yet (for example Apple ProRes). To keep its transparency, export it as QuickTime Animation or PNG in a MOV file, or as animated WebP or APNG."]
    source_error_no_decoder = "source-error.no-decoder": "RBS cannot play this video's codec yet (for example Apple ProRes). To keep its transparency, export it as QuickTime Animation or PNG in a MOV file, or as animated WebP or APNG.";
    #[doc = "The source could not be made: {detail}."]
    source_error_other = "source-error.other": "The source could not be made: {detail}.", detail: Detail;
}
