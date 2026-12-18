//! Numbers typed and shown by a person, in the language's decimal separator
//! (ADR-0273 decision 8). Values that cross the control API, files and logs keep the
//! point; this module is for the text of a field only.

/// The number in `text`, written with `separator` as the decimal mark.
///
/// Accepted: an optional leading `-`, digits, and at most one `separator` with digits
/// after it. Anything else is refused, including the other language's mark (`1.5` in
/// Turkish), a thousands mark, an exponent, spaces inside the number, `inf` and `NaN`.
/// Surrounding spaces are ignored.
#[must_use]
pub fn parse_decimal(text: &str, separator: char) -> Option<f64> {
    let text = text.trim();
    let digits = text.strip_prefix('-').unwrap_or(text);
    let (whole, frac) = match digits.split_once(separator) {
        Some((whole, frac)) => (whole, Some(frac)),
        None => (digits, None),
    };
    let all_digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    if whole.is_empty() && frac.is_none_or(str::is_empty)
        || !all_digits(whole)
        || !frac.is_none_or(|f| !f.is_empty() && all_digits(f))
    {
        return None;
    }
    let mut plain = String::with_capacity(text.len() + 1);
    if text.starts_with('-') {
        plain.push('-');
    }
    plain.push_str(if whole.is_empty() { "0" } else { whole });
    if let Some(f) = frac {
        plain.push('.');
        plain.push_str(f);
    }
    plain.parse().ok().filter(|v: &f64| v.is_finite())
}

/// `value` with exactly `decimals` decimals and `separator` as the decimal mark.
#[must_use]
pub fn format_decimal(value: f64, decimals: usize, separator: char) -> String {
    let text = format!("{value:.decimals$}");
    if separator == '.' {
        text
    } else {
        text.replace('.', &separator.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn english_takes_the_point_and_refuses_the_comma() {
        assert_eq!(parse_decimal("1.5", '.'), Some(1.5));
        assert_eq!(parse_decimal(" -0.25 ", '.'), Some(-0.25));
        assert_eq!(parse_decimal("7", '.'), Some(7.0));
        assert_eq!(parse_decimal(".5", '.'), Some(0.5));
        assert_eq!(parse_decimal("1,5", '.'), None);
    }

    #[test]
    fn turkish_takes_the_comma_and_refuses_the_point() {
        assert_eq!(parse_decimal("1,5", ','), Some(1.5));
        assert_eq!(parse_decimal("-0,25", ','), Some(-0.25));
        assert_eq!(parse_decimal("1.5", ','), None);
        assert_eq!(parse_decimal("1.500,5", ','), None);
    }

    #[test]
    fn anything_else_is_refused() {
        for bad in [
            "", "-", ".", ",", "1.", "1e3", "inf", "NaN", "1 5", "--1", "1.2.3", "+1",
        ] {
            assert_eq!(parse_decimal(bad, '.'), None, "{bad:?}");
        }
        assert_eq!(parse_decimal("1,", ','), None);
    }

    #[test]
    fn format_and_parse_agree() {
        for sep in ['.', ','] {
            let text = format_decimal(-12.345, 2, sep);
            assert_eq!(text, if sep == '.' { "-12.35" } else { "-12,35" });
            assert_eq!(parse_decimal(&text, sep), Some(-12.35));
        }
        assert_eq!(format_decimal(3.0, 0, ','), "3");
    }
}
