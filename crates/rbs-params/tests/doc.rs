//! Document fields (`rbs_params::doc`): parsing, defaults, limits and round trips.

#![allow(clippy::expect_used)] // Tests fail by panicking.

use rbs_params::doc::{
    ALL_WEEKDAYS, DocField, DocKind, DocValue, Raw, TextHint, check_doc_fields, parse,
    parse_time_of_day, time_text,
};
use rbs_params::{Field, FieldKind};

const MODES: &[(&str, &str)] = &[("a", "A"), ("b", "B")];

fn mode() -> FieldKind {
    Field::choice("mode", "Mode", MODES, "a").kind
}

const FIELDS: &[DocField] = &[
    DocField::new(
        "mode",
        "Mode",
        DocKind::plain(FieldKind::Toggle { default: false }),
    ),
    DocField::new("width", "Width", DocKind::int(1, 8192, 1920, "px")),
    DocField::new(
        "name",
        "Name",
        DocKind::text(8, TextHint::SingleLine, "Guest"),
    ),
    DocField::new(
        "notes",
        "Notes",
        DocKind::text(100, TextHint::MultiLine, ""),
    ),
    DocField::new("font", "Font", DocKind::host_choice("fonts")).optional(),
    DocField::new("scene", "Scene", DocKind::scene()).optional(),
    DocField::new("scenes", "Scenes", DocKind::scenes(3)),
    DocField::new("at", "At", DocKind::time_of_day(0)),
    DocField::new("days", "Days", DocKind::weekdays(ALL_WEEKDAYS)),
];

fn raw(pairs: &[(&str, Raw)]) -> Vec<(String, Raw)> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), v.clone()))
        .collect()
}

#[test]
fn the_schema_is_valid_and_nothing_given_takes_the_defaults() {
    assert_eq!(check_doc_fields(FIELDS), Ok(()));
    let v = parse(FIELDS, &[]).expect("defaults");
    assert_eq!(v.int("width"), Some(1920));
    assert_eq!(v.text("name"), Some("Guest"));
    assert_eq!(v.time_of_day("at"), Some(0));
    assert_eq!(v.weekdays("days"), Some(ALL_WEEKDAYS));
    assert_eq!(v.ids("scenes"), Some(&[][..]));
    // Optional and default-less fields stay absent: Automatic.
    assert_eq!(v.get("font"), None);
    assert_eq!(v.get("scene"), None);
}

#[test]
fn values_are_checked_by_kind() {
    let v = parse(
        FIELDS,
        &raw(&[
            ("width", Raw::Int(1280)),
            ("name", Raw::Text("Ayşe".into())),
            ("notes", Raw::Text("line\nline".into())),
            ("font", Raw::Text("Inter".into())),
            ("scene", Raw::Int(4)),
            ("scenes", Raw::List(vec![Raw::Int(1), Raw::Int(2)])),
            ("at", Raw::Text("20:00".into())),
            (
                "days",
                Raw::List(vec![Raw::Text("sat".into()), Raw::Text("Sun".into())]),
            ),
        ]),
    )
    .expect("valid");
    assert_eq!(v.int("width"), Some(1280));
    assert_eq!(v.text("font"), Some("Inter"));
    assert_eq!(v.id("scene"), Some(4));
    assert_eq!(v.ids("scenes"), Some(&[1, 2][..]));
    assert_eq!(v.time_of_day("at"), Some(72_000));
    assert_eq!(v.weekdays("days"), Some(0b110_0000));

    let refused = [
        ("nope", Raw::Int(1), "no such setting"),
        ("width", Raw::Int(0), "out of range"),
        ("width", Raw::Float(1.5), "wrong kind of value"),
        ("width", Raw::Text("1".into()), "wrong kind of value"),
        ("name", Raw::Text("123456789".into()), "text is too long"),
        (
            "name",
            Raw::Text("a\nb".into()),
            "text holds control characters",
        ),
        ("font", Raw::Text(String::new()), "wrong kind of value"),
        ("scene", Raw::Int(-1), "wrong kind of value"),
        (
            "scenes",
            Raw::List(vec![Raw::Int(1), Raw::Int(1)]),
            "an entry is repeated",
        ),
        (
            "scenes",
            Raw::List((0..4).map(Raw::Int).collect()),
            "too many entries",
        ),
        ("at", Raw::Text("24:00".into()), "not a time of day (HH:MM)"),
        ("days", Raw::List(vec![]), "choose at least one weekday"),
        (
            "days",
            Raw::List(vec![Raw::Text("funday".into())]),
            "not a weekday (mon to sun)",
        ),
    ];
    for (key, value, reason) in refused {
        let e = parse(FIELDS, &raw(&[(key, value)])).expect_err(key);
        assert_eq!((e.key.as_str(), e.reason), (key, reason));
    }
    // A float with no fraction is a whole number (a file written by another tool).
    assert_eq!(
        parse(FIELDS, &raw(&[("width", Raw::Float(720.0))]))
            .expect("w")
            .int("width"),
        Some(720)
    );
}

#[test]
fn plain_kinds_store_choices_by_key() {
    let fields = [
        DocField::new("mode", "Mode", DocKind::plain(mode())),
        DocField::new(
            "rate",
            "Rate",
            DocKind::plain(Field::number("rate", "Rate", 0.0, 1.0, 0.5, 0.1, "").kind),
        )
        .shown_when("mode", "b"),
        DocField::new(
            "color",
            "Colour",
            DocKind::plain(FieldKind::Color {
                default: [0, 0, 0, 255],
            }),
        ),
        DocField::new("key", "Key source", DocKind::plain(FieldKind::Source)),
    ];
    assert_eq!(check_doc_fields(&fields), Ok(()));
    let v = parse(
        &fields,
        &raw(&[
            ("mode", Raw::Text("b".into())),
            ("rate", Raw::Int(1)),
            ("key", Raw::Int(7)),
        ]),
    )
    .expect("valid");
    assert_eq!(v.text("mode"), Some("b"));
    assert_eq!(v.number("rate"), Some(1.0));
    assert_eq!(v.get("color"), Some(&DocValue::Color([0, 0, 0, 255])));
    assert_eq!(v.id("key"), Some(7));
    assert!(parse(&fields, &raw(&[("mode", Raw::Text("c".into()))])).is_err());
}

#[test]
fn values_write_back_as_they_are_read() {
    let given = raw(&[
        ("width", Raw::Int(640)),
        ("at", Raw::Text("07:05:09".into())),
        (
            "days",
            Raw::List(vec![Raw::Text("mon".into()), Raw::Text("fri".into())]),
        ),
        ("scenes", Raw::List(vec![Raw::Int(3)])),
    ]);
    let v = parse(FIELDS, &given).expect("valid");
    for (key, value) in &given {
        assert_eq!(&v.get(key).expect(key).to_raw(), value, "{key}");
    }
    assert_eq!(time_text(72_000), "20:00");
    assert_eq!(parse_time_of_day("00:00"), Some(0));
    assert_eq!(parse_time_of_day("7:00"), None);
}

#[test]
fn bad_schemas_are_refused() {
    let bad: [&[DocField]; 7] = [
        &[DocField::new("A", "a", DocKind::int(0, 1, 0, ""))],
        &[
            DocField::new("a", "a", DocKind::int(0, 1, 0, "")),
            DocField::new("a", "a", DocKind::int(0, 1, 0, "")),
        ],
        &[DocField::new("a", "a", DocKind::int(5, 1, 0, ""))],
        &[DocField::new(
            "a",
            "a",
            DocKind::text(2, TextHint::SingleLine, "long"),
        )],
        &[DocField::new("a", "a", DocKind::scenes(0))],
        &[DocField::new("a", "a", DocKind::weekdays(0))],
        &[DocField::new("a", "a", DocKind::int(0, 1, 0, "")).shown_when("b", "x")],
    ];
    for fields in bad {
        assert!(check_doc_fields(fields).is_err(), "{fields:?}");
    }
}

#[test]
fn required_fields_take_no_default_and_weekdays_do_not_repeat() {
    let fields = [
        DocField::new("url", "Address", DocKind::text(100, TextHint::Url, "")).required(),
        DocField::new("days", "Days", DocKind::weekdays(ALL_WEEKDAYS)),
    ];
    assert_eq!(check_doc_fields(&fields), Ok(()));
    let e = parse(&fields, &[]).expect_err("missing");
    assert_eq!((e.key.as_str(), e.reason), ("url", "must be given"));
    let days = Raw::List(vec![Raw::Text("mon".into()), Raw::Text("mon".into())]);
    let e = parse(
        &fields,
        &raw(&[("url", Raw::Text("x".into())), ("days", days)]),
    )
    .expect_err("repeat");
    assert_eq!(e.reason, "a weekday is repeated");
    let both = [DocField::new("a", "a", DocKind::int(0, 1, 0, ""))
        .optional()
        .required()];
    assert!(check_doc_fields(&both).is_err());
    let bad_default = [DocField::new(
        "a",
        "a",
        DocKind::text(9, TextHint::SingleLine, "a\nb"),
    )];
    assert!(check_doc_fields(&bad_default).is_err());
    // A number writes back as its shortest text.
    assert_eq!(DocValue::Number(-30.1).to_raw(), Raw::Float(-30.1));
}

#[test]
fn a_secret_is_one_line_with_no_default() {
    let fields = [DocField::new(
        "passphrase",
        "Passphrase",
        DocKind::text(79, TextHint::Secret, ""),
    )
    .optional()];
    assert_eq!(check_doc_fields(&fields), Ok(()));
    let ok = parse(
        &fields,
        &raw(&[("passphrase", Raw::Text("s3cret pass".into()))]),
    );
    assert!(ok.is_ok());
    let e =
        parse(&fields, &raw(&[("passphrase", Raw::Text("a\nb".into()))])).expect_err("line break");
    assert_eq!(e.reason, "text holds control characters");
    let with_default = [DocField::new(
        "passphrase",
        "Passphrase",
        DocKind::text(79, TextHint::Secret, "default"),
    )];
    assert!(check_doc_fields(&with_default).is_err());
}

// ADR-0213 decision 3: the additions source settings need.

const SIZED: &[DocField] = &[
    DocField::new("width", "Width", DocKind::int(1, 16_384, 1920, "px"))
        .optional()
        .paired_with("height")
        .option(),
    DocField::new("height", "Height", DocKind::int(1, 16_384, 1080, "px"))
        .optional()
        .paired_with("width")
        .option(),
    DocField::new(
        "zoom",
        "Zoom",
        DocKind::number(25.0, 500.0, 100.0, 1.0, "%"),
    ),
    DocField::new("url", "Address", DocKind::text(16, TextHint::Url, "")).required(),
];

#[test]
fn a_pair_is_set_together_or_not_at_all() {
    check_doc_fields(SIZED).expect("valid");
    let url = ("url", Raw::Text("a".into()));
    let both = parse(
        SIZED,
        &raw(&[
            url.clone(),
            ("width", Raw::Int(640)),
            ("height", Raw::Int(360)),
        ]),
    )
    .expect("both");
    assert_eq!(
        (both.int("width"), both.int("height")),
        (Some(640), Some(360))
    );
    let neither = parse(SIZED, &raw(std::slice::from_ref(&url))).expect("neither");
    assert_eq!(neither.int("width"), None, "optional: absent is Automatic");
    let half = parse(SIZED, &raw(&[url, ("width", Raw::Int(640))])).expect_err("half");
    assert_eq!(half.key, "width");
}

#[test]
fn pairs_and_the_option_flag_are_checked_in_the_schema() {
    assert!(SIZED[0].option && !SIZED[3].option);
    let lone = [DocField::new("w", "W", DocKind::int(1, 9, 1, ""))
        .optional()
        .paired_with("h")];
    assert!(check_doc_fields(&lone).is_err(), "the pair must exist");
    let one_way = [
        DocField::new("w", "W", DocKind::int(1, 9, 1, ""))
            .optional()
            .paired_with("h"),
        DocField::new("h", "H", DocKind::int(1, 9, 1, "")).optional(),
    ];
    assert!(check_doc_fields(&one_way).is_err(), "both name each other");
    let required = [
        DocField::new("w", "W", DocKind::int(1, 9, 1, "")).paired_with("h"),
        DocField::new("h", "H", DocKind::int(1, 9, 1, "")).paired_with("w"),
    ];
    assert!(check_doc_fields(&required).is_err(), "both are optional");
}

#[test]
fn a_lenient_read_never_refuses_and_names_what_it_adjusted() {
    let (v, adjusted) = rbs_params::doc::parse_lenient(
        SIZED,
        &raw(&[
            ("width", Raw::Int(99_999)),
            ("zoom", Raw::Int(900)),
            ("newer_key", Raw::Bool(true)),
        ]),
    );
    // Half a pair drops both halves; a number out of range is clamped; an unknown
    // key is ignored; a missing required field stays absent.
    assert_eq!(v.int("width"), None);
    assert_eq!(v.number("zoom"), Some(500.0));
    assert_eq!(v.text("url"), None);
    for key in ["width", "zoom", "newer_key", "url"] {
        assert!(adjusted.iter().any(|k| k == key), "{key}");
    }
    let (v, adjusted) = rbs_params::doc::parse_lenient(
        SIZED,
        &raw(&[
            ("width", Raw::Int(99_999)),
            ("height", Raw::Float(720.0)),
            ("zoom", Raw::Text("big".into())),
            ("url", Raw::Text("x".into())),
        ]),
    );
    assert_eq!((v.int("width"), v.int("height")), (Some(16_384), Some(720)));
    assert_eq!(v.number("zoom"), Some(100.0), "wrong kind: the default");
    assert_eq!(adjusted, ["width", "zoom"]);
}

#[test]
fn an_edit_checks_only_the_keys_it_touches() {
    use rbs_params::doc::check_patch;
    // The stored settings hold an unknown key and an old out-of-range zoom; an edit of
    // the address alone is still accepted, and adds no defaults.
    let stored = raw(&[
        ("url", Raw::Text("a".into())),
        ("zoom", Raw::Int(900)),
        ("newer_key", Raw::Bool(true)),
    ]);
    let set = raw(&[("url", Raw::Text("b".into()))]);
    let v = check_patch(SIZED, &set, &[], &stored).expect("edit");
    assert_eq!(v.iter().count(), 1);
    assert_eq!(v.text("url"), Some("b"));
    // A touched key is checked strictly.
    let bad = raw(&[("zoom", Raw::Int(900))]);
    assert!(check_patch(SIZED, &bad, &[], &stored).is_err());
    let unknown = raw(&[("other", Raw::Int(1))]);
    assert!(check_patch(SIZED, &unknown, &[], &stored).is_err());
    // A required key cannot be removed; half a pair cannot be left.
    assert!(check_patch(SIZED, &[], &["url".to_owned()], &stored).is_err());
    let mut merged = stored.clone();
    merged.push(("width".to_owned(), Raw::Int(640)));
    let half = raw(&[("width", Raw::Int(640))]);
    assert_eq!(
        check_patch(SIZED, &half, &[], &merged)
            .expect_err("half")
            .key,
        "width"
    );
    merged.push(("height".to_owned(), Raw::Int(360)));
    let whole = raw(&[("width", Raw::Int(640)), ("height", Raw::Int(360))]);
    assert!(check_patch(SIZED, &whole, &[], &merged).is_ok());
}

#[test]
fn a_schema_may_hold_48_fields() {
    const KEYS: [&str; 49] = [
        "k00", "k01", "k02", "k03", "k04", "k05", "k06", "k07", "k08", "k09", "k10", "k11", "k12",
        "k13", "k14", "k15", "k16", "k17", "k18", "k19", "k20", "k21", "k22", "k23", "k24", "k25",
        "k26", "k27", "k28", "k29", "k30", "k31", "k32", "k33", "k34", "k35", "k36", "k37", "k38",
        "k39", "k40", "k41", "k42", "k43", "k44", "k45", "k46", "k47", "k48",
    ];
    let fields: Vec<DocField> = KEYS
        .iter()
        .map(|k| DocField::new(k, "K", DocKind::toggle(false)))
        .collect();
    assert!(check_doc_fields(&fields[..48]).is_ok());
    assert!(check_doc_fields(&fields).is_err());
}

#[test]
fn a_lenient_read_drops_a_pair_with_one_bad_half() {
    let (v, adjusted) = rbs_params::doc::parse_lenient(
        SIZED,
        &raw(&[
            ("width", Raw::Int(1920)),
            ("height", Raw::Text("abc".into())),
            ("url", Raw::Text("x".into())),
            ("newer", Raw::Bool(true)),
            ("newer", Raw::Bool(false)),
        ]),
    );
    assert_eq!((v.int("width"), v.int("height")), (None, None));
    assert_eq!(adjusted, ["newer", "height", "width"], "each key once");
}

#[test]
fn a_lenient_read_of_a_colour() {
    const COLOURS: &[DocField] = &[DocField::new(
        "color",
        "Colour",
        DocKind::plain(FieldKind::Color {
            default: [0, 0, 0, 255],
        }),
    )];
    let (v, adjusted) =
        rbs_params::doc::parse_lenient(COLOURS, &raw(&[("color", Raw::Text(" ff0000".into()))]));
    assert_eq!(v.get("color"), Some(&DocValue::Color([255, 0, 0, 255])));
    assert!(adjusted.is_empty());
    let (v, adjusted) =
        rbs_params::doc::parse_lenient(COLOURS, &raw(&[("color", Raw::Text("red".into()))]));
    assert_eq!(
        v.get("color"),
        Some(&DocValue::Color([0, 0, 0, 255])),
        "default"
    );
    assert_eq!(adjusted, ["color"]);
    // The strict read takes the same forms.
    let v = parse(COLOURS, &raw(&[("color", Raw::Text("00ff00".into()))])).expect("no #");
    assert_eq!(v.get("color"), Some(&DocValue::Color([0, 255, 0, 255])));
}

#[test]
fn an_edit_is_refused_when_it_contradicts_itself_or_breaks_a_pair() {
    use rbs_params::doc::check_patch;
    let stored = raw(&[
        ("url", Raw::Text("a".into())),
        ("width", Raw::Int(640)),
        ("height", Raw::Int(360)),
    ]);
    // Removing one half of a pair leaves half a pair.
    let merged = raw(&[("url", Raw::Text("a".into())), ("width", Raw::Int(640))]);
    assert_eq!(
        check_patch(SIZED, &[], &["height".to_owned()], &merged)
            .expect_err("half")
            .key,
        "width"
    );
    // A key both set and removed.
    let set = raw(&[("url", Raw::Text("b".into()))]);
    assert!(check_patch(SIZED, &set, &["url".to_owned()], &stored).is_err());
    // A key set twice: the first value counts.
    let twice = raw(&[
        ("url", Raw::Text("b".into())),
        ("url", Raw::Text("c".into())),
    ]);
    let v = check_patch(SIZED, &twice, &[], &stored).expect("twice");
    assert_eq!((v.iter().count(), v.text("url")), (1, Some("b")));
}

#[test]
fn a_lenient_read_cuts_a_text_too_long() {
    let fields =
        [DocField::new("name", "Name", DocKind::text(4, TextHint::SingleLine, "")).optional()];
    let (v, adjusted) =
        rbs_params::doc::parse_lenient(&fields, &raw(&[("name", Raw::Text("abcdefg".into()))]));
    assert_eq!(v.text("name"), Some("abcd"));
    assert_eq!(adjusted, ["name"]);
    // A text that is still wrong once cut falls back as before.
    let (v, _) =
        rbs_params::doc::parse_lenient(&fields, &raw(&[("name", Raw::Text("a\u{7}cdefg".into()))]));
    assert_eq!(v.text("name"), None);
}

#[test]
fn a_field_shown_for_several_options_names_options_of_its_choice() {
    // Protocol 1.173: the state trigger's Scene shows for two events.
    let mode = || DocField::new("mode", "Mode", DocKind::plain(mode()));
    let scene = DocField::new("scene", "Scene", DocKind::scene())
        .optional()
        .shown_when_any("mode", &["a", "b"]);
    assert_eq!(scene.shown_when, Some(("mode", "a")));
    assert_eq!(scene.shown_also, &["b"]);
    assert!(check_doc_fields(&[mode(), scene]).is_ok());
    let wrong =
        DocField::new("scene", "Scene", DocKind::scene()).shown_when_any("mode", &["a", "x"]);
    assert!(check_doc_fields(&[mode(), wrong]).is_err());
}

#[test]
fn shown_when_after_shown_when_any_drops_the_other_options() {
    let f = DocField::new("scene", "Scene", DocKind::scene())
        .shown_when_any("mode", &["a", "b"])
        .shown_when("mode", "a");
    assert!(f.shown_also.is_empty());
}

#[test]
#[should_panic(expected = "at least one option")]
fn shown_when_any_with_no_option_is_refused() {
    let _ = DocField::new("scene", "Scene", DocKind::scene()).shown_when_any("mode", &[]);
}
