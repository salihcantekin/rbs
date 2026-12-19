use std::time::Duration;

use super::*;

/// The placeholders of a template, `{{` and `}}` skipped.
fn placeholders(template: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = template;
    while let Some(at) = rest.find('{') {
        let tail = &rest[at..];
        if let Some(after) = tail.strip_prefix("{{") {
            rest = after;
            continue;
        }
        let end = tail.find('}').expect("an open placeholder is closed");
        out.push(&tail[1..end]);
        rest = &tail[end + 1..];
    }
    out.sort_unstable();
    out.dedup();
    out
}

#[test]
fn every_template_uses_exactly_its_arguments() {
    for e in entries() {
        let mut declared: Vec<&str> = e.args.iter().map(|(n, _)| *n).collect();
        declared.sort_unstable();
        assert_eq!(placeholders(e.template), declared, "{}", e.id);
        if let Some(plural) = e.plural {
            assert_eq!(placeholders(plural), declared, "{} plural", e.id);
        }
    }
}

#[test]
fn a_plural_form_goes_with_exactly_one_count() {
    for e in entries() {
        let counts = e.args.iter().filter(|(_, k)| *k == Kind::Count).count();
        assert!(counts <= 1, "{} has {counts} counts", e.id);
        assert_eq!(e.plural.is_some(), counts == 1, "{}", e.id);
    }
}

#[test]
fn ids_are_unique_and_well_formed() {
    let mut seen = std::collections::HashSet::new();
    for e in entries() {
        assert!(seen.insert(e.id), "{} twice", e.id);
        assert!(e.id.contains('.'), "{} has no area", e.id);
        assert!(
            e.id.split('.').all(|part| !part.is_empty()
                && !part.starts_with('-')
                && !part.ends_with('-')
                && part.bytes().all(|b| {
                    b.is_ascii_lowercase()
                        || b.is_ascii_digit()
                        || b == b'-'
                        // A command id's own parts (`ui.layout.studio_rail`).
                        || (b == b'_' && e.id.starts_with("command."))
                })),
            "{} is not lower case, dots and hyphens",
            e.id
        );
    }
}

#[test]
fn a_name_is_inserted_as_it_is() {
    let m = Message::sample_name("Camera {1}");
    assert_eq!(m.english(), "There is no source named Camera {1}.");
    assert_eq!(m.id(), "sample.name");
}

#[test]
fn a_count_picks_the_english_plural() {
    assert_eq!(Message::sample_count(1u32).english(), "1 item was removed.");
    assert_eq!(
        Message::sample_count(0u32).english(),
        "0 items were removed."
    );
    assert_eq!(
        Message::sample_count(2usize).english(),
        "2 items were removed."
    );
}

fn all() -> Message {
    Message::sample_all(
        -3,
        Decimal::new(12.5, 2),
        Duration::from_millis(1500),
        2_500_000u64,
        "Ctrl+Shift+R",
        std::path::Path::new("/tmp/a b.mkv"),
        "disk full",
        Message::sample_name("Mic"),
    )
}

#[test]
fn each_kind_renders_in_english() {
    assert_eq!(
        all().english(),
        "-3 12.50 1.5 s 2.5 MB Ctrl+Shift+R /tmp/a b.mkv disk full (There is no source named Mic.) {braces}"
    );
}

#[test]
fn durations_and_sizes_have_their_units() {
    let one = |d: u64, b: u64| {
        Message::sample_all(
            0,
            Decimal::new(0.0, 0),
            Duration::from_millis(d),
            b,
            "",
            "",
            "",
            Message::error_detail("x"),
        )
        .english()
    };
    assert!(one(250, 999).starts_with("0 0 250 ms 999 bytes"));
    assert!(one(2000, 1000).starts_with("0 0 2 s 1.0 KB"));
    assert!(one(61_040, 3_000_000_000).starts_with("0 0 61 s 3.0 GB"));
}

#[test]
fn a_decimal_keeps_its_decimals() {
    assert_eq!(
        Decimal::new(-0.05, 2),
        Decimal {
            value: -5,
            decimals: 2
        }
    );
    assert_eq!(render::decimal_text(-5, 2), "-0.05");
    assert_eq!(render::decimal_text(7, 0), "7");
    assert_eq!(Decimal::new(f64::NAN, 1).value, 0);
}

#[test]
fn the_serde_form_round_trips() {
    let m = all();
    let json = serde_json::to_value(&m).expect("serialises");
    assert_eq!(json["id"], "sample.all");
    assert_eq!(json["args"]["x"], "12.50");
    assert_eq!(json["args"]["d"], 1500);
    assert_eq!(json["args"]["m"]["args"]["name"], "Mic");
    let back: Message = serde_json::from_value(json).expect("deserialises");
    assert_eq!(back, m);
}

#[test]
fn the_serde_form_refuses_what_the_table_does_not_declare() {
    let bad = [
        serde_json::json!({"id": "sample.nothing", "args": {}}),
        serde_json::json!({"id": "sample.name", "args": {}}),
        serde_json::json!({"id": "sample.name", "args": {"name": 3}}),
        serde_json::json!({"id": "sample.name", "args": {"name": "a", "more": 1}}),
        serde_json::json!({"id": "sample.count", "args": {"n": -1}}),
    ];
    for json in bad {
        assert!(
            serde_json::from_value::<Message>(json.clone()).is_err(),
            "{json}"
        );
    }
}

fn translated(id: &str, msgid: &str, plural: Option<&str>, forms: &[&str]) -> Translated {
    Translated {
        id: id.to_owned(),
        msgid: msgid.to_owned(),
        msgid_plural: plural.map(str::to_owned),
        forms: forms.iter().map(|f| (*f).to_owned()).collect(),
    }
}

#[test]
fn a_translation_replaces_the_template_and_brings_its_plural_rule() {
    // A language with one form for every count.
    let tr = Catalogue::translated(
        [
            translated(
                "sample.count",
                "{n} item was removed.",
                Some("{n} items were removed."),
                &["{n} öğe kaldırıldı."],
            ),
            translated("no.such-id", "x", None, &["x"]),
        ],
        |_| 0,
    );
    assert_eq!(
        render(&Message::sample_count(2u32), &tr),
        "2 öğe kaldırıldı."
    );
    // Untranslated messages fall back to the English.
    assert_eq!(
        render(&Message::sample_name("A"), &tr),
        "There is no source named A."
    );
}

#[test]
fn a_reworded_template_drops_the_old_translation() {
    // ADR-0273 decision 3: matching by id alone kept a stale translation.
    let tr = Catalogue::translated(
        [
            translated(
                "sample.name",
                "No source is named {name}.",
                None,
                &["{name} adında kaynak yok."],
            ),
            translated(
                "sample.count",
                "{n} item was removed.",
                Some("{n} items went away."),
                &["{n} öğe kaldırıldı.", "{n} öğe kaldırıldı."],
            ),
        ],
        |n| usize::from(n != 1),
    );
    assert_eq!(
        render(&Message::sample_name("A"), &tr),
        "There is no source named A."
    );
    assert_eq!(
        render(&Message::sample_count(2u32), &tr),
        "2 items were removed."
    );
}

#[test]
fn a_po_file_translates_host_messages_by_id_and_template() {
    let po = r#"
msgid ""
msgstr ""
"Content-Type: text/plain; charset=UTF-8\n"
"Plural-Forms: nplurals=2; plural=(n != 1);\n"

msgctxt "sample.name"
msgid "There is no source named {name}."
msgstr "{name} adında kaynak yok."

msgctxt "sample.count"
msgid "{n} item was removed."
msgid_plural "{n} items were removed."
msgstr[0] "{n} öğe kaldırıldı."
msgstr[1] "{n} öğe kaldırıldı (çok)."

# Same id, old English: ignored.
msgctxt "sample.all"
msgid "Old words {i}"
msgstr "Eski {i}"
"#;
    let translation = Translation::parse("tr", po).unwrap();
    let tr = Catalogue::from_translation(&translation);
    assert_eq!(
        render(&Message::sample_name("Kamera"), &tr),
        "Kamera adında kaynak yok."
    );
    assert_eq!(
        render(&Message::sample_count(1u32), &tr),
        "1 öğe kaldırıldı."
    );
    assert_eq!(
        render(&Message::sample_count(3u32), &tr),
        "3 öğe kaldırıldı (çok)."
    );
}

#[test]
fn the_gettext_template_lists_every_message() {
    let pot = export_pot();
    assert!(pot.contains("msgctxt \"sample.count\"\nmsgid \"{n} item was removed.\"\nmsgid_plural \"{n} items were removed.\"\nmsgstr[0] \"\"\nmsgstr[1] \"\""));
    assert!(pot.contains("msgctxt \"general.error-detail\"\nmsgid \"{detail}\"\nmsgstr \"\""));
    assert_eq!(pot.matches("msgctxt").count(), entries().count());
}

#[test]
fn error_detail_shows_unchanged() {
    assert_eq!(
        Message::error_detail("End the stream first.").english(),
        "End the stream first."
    );
}

#[test]
fn joined_sentences_keep_their_order() {
    let parts = ["One.", "Two.", "Three."].map(Message::error_detail);
    assert_eq!(
        Message::joined(parts).unwrap().english(),
        "One. Two. Three."
    );
    assert!(Message::joined(Vec::new()).is_none());
}

#[test]
fn numbers_sizes_and_durations_use_the_language_separator() {
    let po = "msgid \"\"\nmsgstr \"\"\n\"Content-Type: text/plain; charset=UTF-8\\n\"\n\"Plural-Forms: nplurals=2; plural=(n != 1);\\n\"\n";
    let turkish = Catalogue::from_translation(&Translation::parse("tr", po).unwrap());
    assert_eq!(turkish.decimal_separator(), ',');
    assert_eq!(Catalogue::english().decimal_separator(), '.');
    // The words stay English (no entries); only the numbers change.
    let words = render(&all(), &turkish);
    assert!(words.starts_with("-3 12,50 1,5 s 2,5 MB "), "{words}");
    assert!(render_english(&all()).starts_with("-3 12.50 1.5 s 2.5 MB "));
    // A whole number has no separator at all.
    assert_eq!(render::decimal_text_with(7, 0, ','), "7");
    assert_eq!(render::decimal_text_with(-5, 2, ','), "-0,05");
    // The control API form keeps the point in every language.
    assert_eq!(render::decimal_text(1250, 2), "12.50");
}

#[test]
fn shown_text_is_in_the_chosen_language_and_english_without_one() {
    // What every shell string (command titles, menus, keys, panel titles) goes through.
    let tr = Catalogue::translated(
        [translated(
            "command.stream.toggle",
            "Go live",
            None,
            &["Yayına başla"],
        )],
        |_| 0,
    );
    let go_live = Message::command_stream_toggle();
    assert_eq!(show_in(&go_live, Some(&tr)), "Yayına başla");
    assert_eq!(show_in(&go_live, None), "Go live");
}

#[test]
fn a_label_is_found_by_context_and_english_or_stays_english() {
    let po = "msgid \"\"\nmsgstr \"\"\n\"Plural-Forms: nplurals=2; plural=(n != 1);\\n\"\n\n\
              msgctxt \"option.easing.linear\"\nmsgid \"Linear\"\nmsgstr \"Doğrusal\"\n";
    let tr = Translation::parse("tr", po).unwrap();
    assert_eq!(
        label_in(Some(&tr), "option.easing.linear", "Linear"),
        "Doğrusal"
    );
    // Another context, reworded English, or no language: English.
    assert_eq!(
        label_in(Some(&tr), "option.other.linear", "Linear"),
        "Linear"
    );
    assert_eq!(
        label_in(Some(&tr), "option.easing.linear", "Straight"),
        "Straight"
    );
    assert_eq!(label_in(None, "option.easing.linear", "Linear"), "Linear");
}
