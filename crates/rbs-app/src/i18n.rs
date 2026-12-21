//! The translation template of the whole program (ADR-0273 decision 9).
//!
//! `translations/rbs.pot` has two parts. The first is what `slint-tr-extractor` writes
//! for every `@tr` in `crates/rbs-app/ui`; `cargo xtask i18n-export` runs that tool.
//! The second, after [`RUST_MARKER`], is text built in Rust: the `rbs_ui::text`
//! catalogue and the labelled entries of decision 7 (source and filter schemas, option
//! lists). Only `rbs-app` can see every crate that owns such text, so it builds this
//! part; a test of `rbs-app` fails when the committed file is out of date.
//!
//! Nothing here runs in the program: it is for the export command and its tests.

/// The line that starts the Rust-built part of `rbs.pot`.
pub const RUST_MARKER: &str =
    "# ---- Text built in Rust: edit nothing below, run `cargo xtask i18n-export` ----";

/// The Rust-built part of the template, entries only (no header, no marker).
#[must_use]
pub fn rust_part() -> String {
    let mut out = rbs_ui::text::export_pot();
    let mut labels = rbs_sources::label_entries();
    labels.extend(crate::option_lists::label_entries());
    labels.extend(crate::shown_words::label_entries());
    labels.extend(crate::automation_draft::label_entries());
    // Background removal registers at start-up (ADR-0179), outside the built-in list.
    rbs_params::labels::push_name(
        &mut labels,
        rbs_filters_segment::TYPE_ID,
        rbs_filters_segment::NAME,
    );
    rbs_params::labels::push_fields(
        &mut labels,
        rbs_filters_segment::TYPE_ID,
        rbs_filters_segment::fields(),
    );
    rbs_params::labels::push_doc_fields(
        &mut labels,
        rbs_sources::device_send::DEVICE_SEND_TYPE,
        &rbs_sources::device_send::FIELDS,
    );
    rbs_params::labels::push_doc_fields(
        &mut labels,
        rbs_sources::browser_panel::BROWSER_PANEL_TYPE,
        &rbs_sources::browser_panel::FIELDS,
    );
    for a in rbs_remote_settings::Access::ALL {
        let ctx = format!("access.{}", a.word());
        labels.push(rbs_params::labels::LabelEntry::new(
            format!("{ctx}.hint"),
            a.hint(),
        ));
        labels.push(rbs_params::labels::LabelEntry::new(ctx, a.label()));
    }
    for g in rbs_ui::command::group_titles() {
        labels.push(rbs_params::labels::LabelEntry::new(
            rbs_ui::command::group_context(g),
            g,
        ));
    }
    for t in rbs_ui::tokens::THEMEABLE {
        labels.push(rbs_params::labels::LabelEntry::new(
            t.label_context(),
            t.label,
        ));
    }
    rbs_params::labels::tidy(&mut labels);
    for l in &labels {
        out.push_str(&rbs_ui::text::pot_entry(&l.context, &l.msgid, None));
    }
    out
}

/// A committed template split at [`RUST_MARKER`]: the Slint part (with the header) and
/// the Rust part. `None` for the Rust part when the marker is missing.
#[must_use]
pub fn split(pot: &str) -> (&str, Option<&str>) {
    match pot.split_once(RUST_MARKER) {
        Some((slint, rust)) => (slint, Some(rust.strip_prefix('\n').unwrap_or(rust))),
        None => (pot, None),
    }
}

/// The whole template: the Slint part as the extractor wrote it, the marker, and the
/// Rust part.
#[must_use]
pub fn join(slint_part: &str, rust_part: &str) -> String {
    let slint = slint_part.trim_end();
    format!("{slint}\n\n{RUST_MARKER}\n{rust_part}")
}

/// The English texts of the `@tr(...)` calls in `slint` source that have no argument
/// other than the text: `@tr("text")` and `@tr("ctx" => "text")`, and the plural form's
/// singular. It is a plain scan, enough for a staleness test, not a Slint parser.
#[must_use]
pub fn slint_msgids(slint: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = slint;
    while let Some(at) = rest.find("@tr(") {
        rest = &rest[at + 4..];
        let mut strings = Vec::new();
        let mut cursor = rest.trim_start();
        // At most a context string, `=>`, and the text.
        for _ in 0..2 {
            let Some((s, tail)) = read_string(cursor) else {
                break;
            };
            strings.push(s);
            let tail = tail.trim_start();
            match tail.strip_prefix("=>") {
                Some(after) => cursor = after.trim_start(),
                None => break,
            }
        }
        if let Some(text) = strings.last() {
            out.push(text.clone());
        }
    }
    out
}

/// A string literal at the start of `s`, unescaped, and what follows it.
fn read_string(s: &str) -> Option<(String, &str)> {
    let body = s.strip_prefix('"')?;
    let mut out = String::new();
    let mut chars = body.char_indices();
    while let Some((i, c)) = chars.next() {
        match c {
            '"' => return Some((out, &body[i + 1..])),
            '\\' => match chars.next()?.1 {
                'n' => out.push('\n'),
                't' => out.push('\t'),
                'r' => out.push('\r'),
                other => out.push(other),
            },
            c => out.push(c),
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scan_reads_plain_context_and_plural_calls() {
        let src = r#"
            a: @tr("Hello \"you\"\n"),
            b: @tr("Menu" => "Open"),
            c: @tr("{n} item" | "{n} items" % n),
            d: @tr("no close"
        "#;
        assert_eq!(
            slint_msgids(src),
            ["Hello \"you\"\n", "Open", "{n} item", "no close"]
        );
    }

    #[test]
    fn split_and_join_round_trip() {
        let whole = join("header\n\nmsgid \"a\"\nmsgstr \"\"\n", "msgid \"b\"\n");
        let (slint, rust) = split(&whole);
        assert!(slint.starts_with("header"));
        assert_eq!(rust, Some("msgid \"b\"\n"));
        assert_eq!(split("no marker").1, None);
    }
}
