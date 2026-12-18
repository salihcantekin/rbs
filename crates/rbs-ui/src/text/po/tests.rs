use super::*;

const HEADER: &str = r#"msgid ""
msgstr ""
"Project-Id-Version: RBS\n"
"Content-Type: text/plain; charset=UTF-8\n"
"Plural-Forms: nplurals=2; plural=(n != 1);\n"
"X-RBS-Pack-Version: 7\n"
"#;

fn turkish(body: &str) -> Translation {
    Translation::parse("tr", &format!("{HEADER}\n{body}")).unwrap()
}

#[test]
fn reads_contexts_plurals_continuations_and_escapes() {
    let t = turkish(
        r#"
#: main_window.slint
msgctxt "MainWindow"
msgid "Hello"
msgstr "Merhaba"

msgid "No context"
msgstr "Bağlamsız"

msgctxt "Menu"
msgid ""
"Open "
"file"
msgstr "Dosya "
"aç"

msgctxt "Status"
msgid "Say \"hi\"\tnow\\"
msgstr "\"Selam\"\tde\\"

msgctxt "List"
msgid "{n} item"
msgid_plural "{n} items"
msgstr[0] "{n} öğe"
msgstr[1] "{n} öğeler"
"#,
    );
    assert_eq!(t.tag(), "tr");
    assert_eq!(t.pack_version(), Some(7));
    assert_eq!(t.len(), 5);
    assert_eq!(t.dropped(), 0);
    assert_eq!(t.translate(Some("MainWindow"), "Hello"), Some("Merhaba"));
    assert_eq!(t.translate(None, "No context"), Some("Bağlamsız"));
    assert_eq!(t.translate(Some("Menu"), "Open file"), Some("Dosya aç"));
    assert_eq!(
        t.translate(Some("Status"), "Say \"hi\"\tnow\\"),
        Some("\"Selam\"\tde\\")
    );
    // The context is part of the key.
    assert_eq!(t.translate(Some("Other"), "Hello"), None);
    assert_eq!(t.translate(None, "Hello"), None);
    // Plural: the form by the language's rule, only with the same English plural.
    assert_eq!(
        t.ntranslate(Some("List"), "{n} item", "{n} items", 1),
        Some("{n} öğe")
    );
    assert_eq!(
        t.ntranslate(Some("List"), "{n} item", "{n} items", 3),
        Some("{n} öğeler")
    );
    assert_eq!(
        t.ntranslate(Some("List"), "{n} item", "{n} things", 3),
        None
    );
    // A plural entry is not a singular one, nor the other way round.
    assert_eq!(t.translate(Some("List"), "{n} item"), None);
    assert_eq!(t.ntranslate(Some("MainWindow"), "Hello", "Hellos", 2), None);
}

#[test]
fn entries_that_fail_a_check_show_english() {
    let body = r#"
#, fuzzy
msgid "Fuzzy"
msgstr "Bulanık"

#, c-format, fuzzy
msgid "Fuzzy too"
msgstr "Bulanık da"

msgid "Empty"
msgstr ""

msgid "Hello {name}"
msgstr "Merhaba {ad}"

msgid "Two {a} {a}"
msgstr "İki {a}"

msgid "{n} file"
msgid_plural "{n} files"
msgstr[0] "{n} dosya"

msgid "{n} row"
msgid_plural "{n} rows"
msgstr[0] "{n} satır"
msgstr[1] ""

msgid "One"
msgstr[0] "Bir"

msgid "Go"
msgstr "Bu metin tam otuz iki karakterdir"

msgid "Line"
msgstr "Satır\nsonu"

msgid "Bidi"
msgstr "Bi@RLO@di"

msgid "Isolate"
msgstr "Ayır@RLI@ma"

msgid "Bell"
msgstr "Zil\a"
"#
    .replace("@RLO@", "\u{202e}")
    .replace("@RLI@", "\u{2067}");
    let t = turkish(&body);
    assert!(t.is_empty(), "kept: {t:?}");
    assert_eq!(t.dropped(), 13);
}

#[test]
fn checks_keep_what_the_english_allows() {
    let t = turkish(
        r#"
msgid "Two\nlines"
msgstr "İki\nsatır"

msgid "One item"
msgid_plural "{n} items"
msgstr[0] "Bir öğe"
msgstr[1] "{n} öğe"

msgid "{} of {}"
msgstr "{} / {}"

msgid "{{literal}} {x}"
msgstr "{x} {{düz}}"

msgid "Stop"
msgstr "Durdur"

msgid "Go"
msgstr "Yayına başla"

msgid "Ok"
msgstr "Bu metin tam otuz iki karakterdi"
"#,
    );
    assert_eq!(t.dropped(), 0);
    assert_eq!(t.translate(None, "Two\nlines"), Some("İki\nsatır"));
    assert_eq!(
        t.ntranslate(None, "One item", "{n} items", 1),
        Some("Bir öğe")
    );
    assert_eq!(t.translate(None, "{} of {}"), Some("{} / {}"));
    assert_eq!(t.translate(None, "{{literal}} {x}"), Some("{x} {{düz}}"));
    // Four times "Stop" is 16 characters: "Durdur" fits.
    assert_eq!(t.translate(None, "Stop"), Some("Durdur"));
    // A short label may always reach 32 characters (decision 10); 33 is too many
    // (`entries_that_fail_a_check_show_english`).
    assert_eq!(t.translate(None, "Go"), Some("Yayına başla"));
    assert_eq!(t.translate(None, "Ok").map(|s| s.chars().count()), Some(32));
}

#[test]
fn a_plural_form_may_not_drop_a_shared_placeholder_or_add_one() {
    let t = turkish(
        r#"
msgid "{name}: {n} clip"
msgid_plural "{name}: {n} clips"
msgstr[0] "{n} klip"
msgstr[1] "{name}: {n} klip"

msgid "{n} take"
msgid_plural "{n} takes"
msgstr[0] "{n} çekim {extra}"
msgstr[1] "{n} çekim"
"#,
    );
    assert!(t.is_empty());
    assert_eq!(t.dropped(), 2);
}

#[test]
fn obsolete_entries_and_comments_are_ignored() {
    let t = turkish(
        r#"
# translator comment
#. extracted comment
#| msgid "Previous"
msgid "Kept"
msgstr "Tutuldu"

#~ msgctxt "Gone"
#~ msgid "Old"
#~ msgstr "Eski"
"#,
    );
    assert_eq!(t.len(), 1);
    assert_eq!(t.translate(Some("Gone"), "Old"), None);
}

#[test]
fn a_flag_line_starts_the_next_entry_without_a_blank_line() {
    let t = turkish(
        r#"
msgid "A"
msgstr "Ah"
#, fuzzy
msgid "B"
msgstr "Be"
msgid "C"
msgstr "Ce"
"#,
    );
    assert_eq!(t.translate(None, "A"), Some("Ah"));
    assert_eq!(t.translate(None, "B"), None);
    assert_eq!(t.translate(None, "C"), Some("Ce"));
}

#[test]
fn whole_file_refusals() {
    let plain = "msgid \"A\"\nmsgstr \"B\"\n";
    assert_eq!(
        Translation::parse("xx", HEADER).unwrap_err(),
        PoError::UnknownLanguage { tag: "xx".into() }
    );
    assert_eq!(
        Translation::parse("tr", plain).unwrap_err(),
        PoError::MissingPluralForms
    );
    let wrong = HEADER.replace("nplurals=2; plural=(n != 1);", "nplurals=1; plural=0;");
    assert!(matches!(
        Translation::parse("tr", &wrong),
        Err(PoError::PluralFormsDisagree { .. })
    ));
    let french_rule = HEADER.replace("n != 1", "n > 1");
    assert!(matches!(
        Translation::parse("tr", &french_rule),
        Err(PoError::PluralFormsDisagree { .. })
    ));
    let latin = HEADER.replace("charset=UTF-8", "charset=ISO-8859-9");
    assert_eq!(
        Translation::parse("tr", &latin).unwrap_err(),
        PoError::NotUtf8
    );
    assert_eq!(
        Translation::from_bytes("tr", b"msgid \"\xff\"").unwrap_err(),
        PoError::NotUtf8
    );
    let big = vec![b'#'; MAX_FILE_BYTES + 1];
    assert_eq!(
        Translation::from_bytes("tr", &big).unwrap_err(),
        PoError::TooLarge {
            bytes: MAX_FILE_BYTES + 1
        }
    );
}

#[test]
fn syntax_errors_name_the_line() {
    let cases = [
        ("\"orphan\"\n", 1),
        ("msgid \"A\"\nmsgstr \"B\nmore\"\n", 2),
        ("msgid \"A\"\nmsgstr \"\\q\"\n", 2),
        ("msgid \"A\"\nmsgfoo \"B\"\n", 2),
        ("msgstr \"B\"\n", 1),
        ("msgid \"A\"\nmsgid \"B\"\n", 2),
        ("msgid \"A\"\nmsgid_plural \"As\"\nmsgstr[1] \"x\"\n", 3),
        ("msgid \"A\"\nmsgstr\n", 2),
    ];
    for (body, line) in cases {
        let text = format!("{body}\n{HEADER}");
        match Translation::parse("tr", &text) {
            Err(PoError::Syntax { line: l, .. }) => assert_eq!(l, line, "{body:?}"),
            other => panic!("{body:?}: {other:?}"),
        }
    }
}

#[test]
fn a_byte_order_mark_is_allowed() {
    let t = Translation::parse(
        "tr",
        &format!("\u{feff}{HEADER}\nmsgid \"A\"\nmsgstr \"B\"\n"),
    )
    .unwrap();
    assert_eq!(t.translate(None, "A"), Some("B"));
}

#[test]
fn language_rules_match_the_full_tag_then_the_language() {
    assert_eq!(language_rules("pt-BR").unwrap().tag, "pt-br");
    assert_eq!(language_rules("pt_br").unwrap().tag, "pt-br");
    assert_eq!(language_rules("pt-PT").unwrap().tag, "pt");
    assert_eq!(language_rules("tr-TR").unwrap().tag, "tr");
    assert_eq!(language_rules("TR").unwrap().decimal_separator, ',');
    assert_eq!(language_rules("en-US").unwrap().decimal_separator, '.');
    assert!(language_rules("xx").is_none());
    assert!(language_rules("").is_none());
}

#[test]
fn every_rule_agrees_with_its_own_header_and_stays_in_range() {
    for r in languages() {
        let header = format!("nplurals={}; plural=({});", r.nplurals, r.plural_expr);
        assert!(plural_forms_agree(&header, r), "{}", r.tag);
        for n in 0..1000 {
            assert!((r.plural)(n) < r.nplurals, "{} {n}", r.tag);
        }
        assert_eq!(language_rules(r.tag).map(|x| x.tag), Some(r.tag));
    }
}

#[test]
fn slavic_plural_rules() {
    let ru = language_rules("ru").unwrap();
    let forms: Vec<usize> = [1, 2, 4, 5, 11, 12, 14, 21, 22, 25, 101, 111, 112]
        .iter()
        .map(|n| (ru.plural)(*n))
        .collect();
    assert_eq!(forms, [0, 1, 1, 2, 2, 2, 2, 0, 1, 2, 0, 2, 2]);
    let pl = language_rules("pl").unwrap();
    let forms: Vec<usize> = [1, 2, 5, 12, 21, 22, 25]
        .iter()
        .map(|n| (pl.plural)(*n))
        .collect();
    assert_eq!(forms, [0, 1, 2, 2, 2, 1, 2]);
}

#[test]
fn outer_brackets_only_when_they_wrap_everything() {
    assert_eq!(strip_outer_brackets("((n!=1))"), "n!=1");
    assert_eq!(strip_outer_brackets("(a)?(b):(c)"), "(a)?(b):(c)");
    assert_eq!(strip_outer_brackets("0"), "0");
}

const POT: &str = r#"msgid ""
msgstr ""
"Content-Type: text/plain; charset=UTF-8\n"

msgctxt "Menu"
msgid "Open"
msgstr ""

msgctxt "Menu"
msgid "Save {name}"
msgstr ""

msgctxt "command.file.quit"
msgid "Quit"
msgstr ""

msgctxt "Other"
msgid "Other text"
msgstr ""

msgctxt "Other"
msgid "{n} item"
msgid_plural "{n} items"
msgstr[0] ""
msgstr[1] ""
"#;

fn pot() -> Vec<EntryKey> {
    entry_keys(POT).unwrap()
}

#[test]
fn a_template_lists_its_entries_without_the_header() {
    let keys = pot();
    assert_eq!(keys.len(), 5);
    assert_eq!(keys[0].context.as_deref(), Some("Menu"));
    assert_eq!(keys[4].msgid_plural.as_deref(), Some("{n} items"));
}

#[test]
fn an_audit_counts_translated_untranslated_refused_and_unknown() {
    let po = turkish_text(
        r#"
msgctxt "Menu"
msgid "Open"
msgstr "Aç"

# Placeholder lost: refused.
msgctxt "Menu"
msgid "Save {name}"
msgstr "Kaydet"

msgctxt "command.file.quit"
msgid "Quit"
msgstr ""

# Not in the template any more.
msgctxt "Menu"
msgid "Removed"
msgstr "Kaldırıldı"
"#,
    );
    let audit = audit("tr", &po, &pot()).unwrap();
    assert_eq!(audit.translated, 1);
    assert_eq!(audit.untranslated, 3);
    assert_eq!(audit.refused.len(), 1);
    assert_eq!(audit.refused[0].msgid, "Save {name}");
    assert_eq!(audit.unknown.len(), 1);
    assert_eq!(audit.unknown[0].msgid, "Removed");
}

#[test]
fn an_audit_refuses_a_file_the_reader_refuses() {
    assert!(audit("tr", "msgid \"\"\nmsgstr \"\"\n", &pot()).is_err());
}

fn turkish_text(body: &str) -> String {
    format!("{HEADER}\n{body}")
}

const REQUIRED: &str = r#"
format = 1
components = ["Menu"]
prefixes = ["command."]
"#;

#[test]
fn required_lists_the_entries_of_its_components_and_prefixes() {
    let required = Required::parse(REQUIRED).unwrap();
    let keys = pot();
    let names: Vec<_> = required
        .entries(&keys)
        .iter()
        .map(|k| k.msgid.as_str())
        .collect();
    assert_eq!(names, ["Open", "Save {name}", "Quit"]);
}

#[test]
fn required_reports_what_a_language_still_misses() {
    let required = Required::parse(REQUIRED).unwrap();
    let keys = pot();
    let t = Translation::parse(
        "tr",
        &turkish_text(
            "msgctxt \"Menu\"\nmsgid \"Open\"\nmsgstr \"Aç\"\n\nmsgctxt \"Other\"\nmsgid \"Other text\"\nmsgstr \"Başka\"\n",
        ),
    )
    .unwrap();
    let missing: Vec<_> = required
        .missing(&keys, &t)
        .iter()
        .map(|k| k.msgid.clone())
        .collect();
    assert_eq!(missing, ["Save {name}", "Quit"]);
}

#[test]
fn a_bad_required_file_is_refused() {
    for bad in [
        "",
        "format = 2\ncomponents = [\"A\"]\nprefixes = []",
        "format = 1\ncomponents = []\nprefixes = []",
        "format = 1\ncomponents = [1]\nprefixes = []",
        "format = 1\ncomponents = [\"A\"]",
        "not toml [",
    ] {
        assert!(Required::parse(bad).is_err(), "{bad:?}");
    }
}
