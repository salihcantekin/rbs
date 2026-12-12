//! Refused setting values (`rbs_params::ParamError`, ADR-0215 decision 3).

messages! {
    #[doc = "There is no setting {key}."]
    setting_error_unknown_key = "setting-error.unknown-key": "There is no setting {key}.", key: Detail;
    #[doc = "The setting {key} has the wrong kind of value."]
    setting_error_wrong_kind = "setting-error.wrong-kind": "The setting {key} has the wrong kind of value.", key: Detail;
    #[doc = "The setting {key} is out of range."]
    setting_error_out_of_range = "setting-error.out-of-range": "The setting {key} is out of range.", key: Detail;
    #[doc = "The setting {key} has no such option."]
    setting_error_unknown_choice = "setting-error.unknown-choice": "The setting {key} has no such option.", key: Detail;
    #[doc = "This cannot run with the current setup: {why}."]
    setting_error_unsupported = "setting-error.unsupported": "This cannot run with the current setup: {why}.", why: Detail;
    #[doc = "The setting was refused: {detail}."]
    setting_error_other = "setting-error.other": "The setting was refused: {detail}.", detail: Detail;
    #[doc = "These settings were written in version {version}, which this RBS cannot read."]
    setting_error_newer_version = "setting-error.newer-version": "These settings were written in version {version}, which this RBS cannot read.", version: Int;
    #[doc = "The settings file is not valid: {detail}."]
    setting_error_file_syntax = "setting-error.file-syntax": "The settings file is not valid: {detail}.", detail: Detail;
    #[doc = "The settings file has no format number."]
    setting_error_file_no_version = "setting-error.file-no-version": "The settings file has no format number.";
    #[doc = "The file holds {found}, not {expected}."]
    setting_error_file_wrong_kind = "setting-error.file-wrong-kind": "The file holds {found}, not {expected}.", found: Detail, expected: Detail;
    #[doc = "The file was written by a newer RBS (format {found}; this RBS reads up to {supported})."]
    setting_error_file_newer = "setting-error.file-newer": "The file was written by a newer RBS (format {found}; this RBS reads up to {supported}).", found: Int, supported: Int;
    #[doc = "The file's contents are not valid: {detail}."]
    setting_error_file_invalid = "setting-error.file-invalid": "The file's contents are not valid: {detail}.", detail: Detail;
    #[doc = "The name {name} is empty, too long or has control characters."]
    setting_error_bad_name = "setting-error.bad-name": "The name {name} is empty, too long or has control characters.", name: Name;
    #[doc = "The name {name} is already used."]
    setting_error_name_taken = "setting-error.name-taken": "The name {name} is already used.", name: Name;
    #[doc = "{id} is not there any more."]
    setting_error_not_found = "setting-error.not-found": "{id} is not there any more.", id: Detail;
    #[doc = "The settings could not be saved: {detail}."]
    setting_error_file_other = "setting-error.file-other": "The settings could not be saved: {detail}.", detail: Detail;
    #[doc = "{file} could not be used, so its defaults are used. {why}"]
    setting_error_file_defaults = "setting-error.file-defaults": "{file} could not be used, so its defaults are used. {why}", file: Detail, why: Message;
}
