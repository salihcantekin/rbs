//! Every user-data document kind on any text: a typed error, or a document that is
//! saved and read back the same.

#![no_main]

use std::fmt::Debug;

use libfuzzer_sys::fuzz_target;
use rbs_scene::SceneCollection;
use rbs_ui::shortcut::ShortcutsDoc;
use rbs_ui::tokens::ThemeBody;
use rbs_user_data::document::{self, Document};
use rbs_user_data::{Appearance, AutomationRules, Current, OutputProfile, PanelFilters};

fn check<T: Document + PartialEq + Debug>(text: &str) {
    let Ok(read) = document::parse::<T>(text) else {
        return;
    };
    let Ok(written) = document::render(&read.document, read.name.as_deref()) else {
        return;
    };
    let back = document::parse::<T>(&written).expect("a written document reads");
    // Debug text too: a NaN never equals itself.
    assert!(
        back.document == read.document
            || format!("{:?}", back.document) == format!("{:?}", read.document)
    );
}

fuzz_target!(|text: &str| {
    check::<SceneCollection>(text);
    check::<OutputProfile>(text);
    check::<AutomationRules>(text);
    check::<Current>(text);
    check::<ShortcutsDoc>(text);
    check::<ThemeBody>(text);
    check::<Appearance>(text);
    check::<PanelFilters>(text);
});
