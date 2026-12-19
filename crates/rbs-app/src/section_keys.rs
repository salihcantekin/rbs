//! Where a foldable section is stored in the workspace (ADR-0078), and the match the
//! Properties search field asks of a section's title.

/// Sections that start closed (ADR-0078): the workspace lists them when the user
/// opens them, under the id with this suffix, so an old file keeps them closed.
pub(crate) const CLOSED_BY_DEFAULT: [&str; 9] = [
    "properties.options",
    "properties.timed-show",
    "properties.show-hide",
    "sources.global",
    "mixer.hidden",
    "mixer.loudness",
    "properties.text-outline",
    "properties.text-shadow",
    "properties.scroll",
];
pub(crate) const OPENED_SUFFIX: &str = "-open";

/// The key a section is stored under, and whether listing it means "closed".
pub(crate) fn section_key(id: &str) -> (String, bool) {
    if CLOSED_BY_DEFAULT.contains(&id) {
        (format!("{id}{OPENED_SUFFIX}"), false)
    } else {
        (id.to_owned(), true)
    }
}

/// The sections Properties can draw, for the search: id, the tab that holds it (the
/// numbers of `Sources.properties-tab`: 0 Transform, 1 Filters, 2 Audio, 3 Source, 4 Text,
/// 5 Page), its English title, the labels of its fields, and whether it only shows for a
/// source without a picture. A test checks every id against the `.slint` files.
pub(crate) struct Entry {
    pub id: &'static str,
    pub tab: i32,
    pub title: &'static str,
    pub words: &'static str,
    pub sound_only: bool,
}

const fn e(id: &'static str, tab: i32, title: &'static str, words: &'static str) -> Entry {
    Entry {
        id,
        tab,
        title,
        words,
        sound_only: false,
    }
}

pub(crate) const ENTRIES: [Entry; 15] = [
    e(
        "properties.position",
        0,
        "Position and size",
        "x y width height place move resize opacity transparency transparent alpha",
    ),
    e(
        "properties.arrange",
        0,
        "Flip, rotate & fit",
        "flip rotate rotation angle mirror fit canvas place",
    ),
    e(
        "properties.crop",
        0,
        "Crop",
        "left right top bottom show centre center half visible area region",
    ),
    e(
        "properties.shape",
        0,
        "Shape and border",
        "rectangle circle ellipse triangle arrow corner radius rounded border width fill colour color gradient angle motion speed background",
    ),
    e(
        "properties.show-hide",
        0,
        "Show and hide",
        "appear disappear eye cut fade slide zoom easing direction effect transition in out",
    ),
    e(
        "properties.scroll",
        0,
        "Scroll",
        "direction speed gap edge fade repeat start restart pause ticker",
    ),
    e("properties.sound", 2, "Sound", "level volume mute"),
    e("properties.sync", 2, "Sync offset", "delay milliseconds ms"),
    Entry {
        sound_only: true,
        ..e(
            "properties.recording",
            2,
            "Recording",
            "record separately track",
        )
    },
    Entry {
        sound_only: true,
        ..e("properties.audio-filters", 2, "Filters", "")
    },
    e(
        "properties.text-outline",
        4,
        "Outline",
        "width colour color",
    ),
    e(
        "properties.text-shadow",
        4,
        "Shadow",
        "colour color offset x y blur",
    ),
    e(
        "properties.browser-css",
        5,
        "Custom CSS",
        "style stylesheet",
    ),
    e(
        "properties.browser-automation",
        5,
        "Automation",
        "script javascript",
    ),
    e(
        "properties.browser-behaviour",
        5,
        "Behaviour",
        "refresh reload transparent",
    ),
];

/// Every word of `query` is in `text` (any case); an empty query matches nothing.
fn all_words_in(text: &str, query: &str) -> bool {
    let text = text.to_lowercase();
    let mut words = query.split_whitespace().peekable();
    words.peek().is_some() && words.all(|w| text.contains(&w.to_lowercase()))
}

/// Does the section `id` called `title` answer the Properties search `query`? Case does
/// not matter and every word of the query must be in the title or in the labels of the
/// section's fields; an empty query matches nothing (it is no search).
pub(crate) fn matches(id: &str, title: &str, query: &str) -> bool {
    let words = ENTRIES.iter().find(|e| e.id == id).map_or("", |e| e.words);
    all_words_in(&format!("{title} {words}"), query)
}

/// `Sources.properties-tab` bit for "the source has a picture" in the `shown` mask.
pub(crate) const PICTURE_BIT: i32 = 1 << 6;

/// Which tab shows the answer to `query`: `tab` when one of its sections answers, else
/// the first tab in `shown` (a bit per tab, plus `PICTURE_BIT`) that has one, else -1.
pub(crate) fn find_tab(query: &str, tab: i32, shown: i32) -> i32 {
    let picture = shown & PICTURE_BIT != 0;
    let answers = |t: i32| {
        ENTRIES.iter().any(|e| {
            e.tab == t
                && !(e.sound_only && picture)
                && all_words_in(&format!("{} {}", e.title, e.words), query)
        })
    };
    if answers(tab) {
        return tab;
    }
    (0..6)
        .filter(|t| shown & (1 << t) != 0)
        .find(|t| answers(*t))
        .unwrap_or(-1)
}

/// Hands the Properties search its two questions (`Sections.props-matches`, `props-find`).
pub(crate) fn install_search(g: &rbs_app_ui::Sections<'_>) {
    g.on_props_matches(|id, t, q| crate::entry::guard_or(|| false, || matches(&id, &t, &q)));
    g.on_props_find(|q, tab, shown| crate::entry::guard_or(|| -1, || find_tab(&q, tab, shown)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_title_answers_words_in_any_case_and_order() {
        assert!(matches("", "Position and size", "SIZE pos"));
        assert!(matches("", "Crop", "cr"));
        assert!(!matches("", "Crop", "shadow"));
    }

    #[test]
    fn an_empty_query_matches_nothing() {
        assert!(!matches("", "Crop", ""));
        assert!(!matches("", "Crop", "   "));
    }

    #[test]
    fn a_section_that_starts_closed_is_stored_when_opened() {
        assert_eq!(
            section_key("properties.options"),
            ("properties.options-open".to_owned(), false)
        );
        assert_eq!(
            section_key("properties.crop"),
            ("properties.crop".to_owned(), true)
        );
    }

    #[test]
    fn a_field_label_answers_for_its_section() {
        assert!(matches("properties.shape", "Shape and border", "radius"));
        // The item Background (ADR-0274) lives in the Style card, not the Text tab.
        assert!(matches(
            "properties.shape",
            "Shape and border",
            "background"
        ));
        assert!(!matches("properties.crop", "Crop", "radius"));
        assert!(matches(
            "properties.position",
            "Position and size",
            "transparency"
        ));
    }

    #[test]
    fn the_search_goes_to_the_first_tab_that_answers() {
        let shown = 0b001111 | PICTURE_BIT; // Transform, Filters, Audio, Source
        assert_eq!(
            find_tab("shape", 0, shown),
            0,
            "the tab already shown answers"
        );
        assert_eq!(
            find_tab("shape", 3, shown),
            0,
            "the Source tab has no Shape"
        );
        assert_eq!(find_tab("volume", 3, shown), 2);
        assert_eq!(
            find_tab("volume", 3, 0b1001 | PICTURE_BIT),
            -1,
            "no Audio tab"
        );
        assert_eq!(find_tab("nonsense", 0, shown), -1);
        assert_eq!(find_tab("", 0, shown), -1);
        assert_eq!(
            find_tab("record", 2, 0b100),
            2,
            "a sound-only source records"
        );
        assert_eq!(
            find_tab("record", 0, 0b101 | PICTURE_BIT),
            -1,
            "a picture source has no Recording"
        );
    }

    #[test]
    fn every_searchable_section_exists_in_the_ui() {
        let ui = [
            "studio.slint",
            "browser_fields.slint",
            "source_options.slint",
        ]
        .iter()
        .map(|f| {
            std::fs::read_to_string(format!("{}/ui/{f}", env!("CARGO_MANIFEST_DIR")))
                .unwrap_or_default()
        })
        .collect::<String>();
        for e in &ENTRIES {
            assert!(
                ui.contains(&format!("id: \"{}\";", e.id)),
                "{} has no section in the UI",
                e.id
            );
            assert!(
                ui.contains(&format!("@tr(\"{}\")", e.title)),
                "{} is not titled {:?} in the UI",
                e.id,
                e.title
            );
        }
    }
}
