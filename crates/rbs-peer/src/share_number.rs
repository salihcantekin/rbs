//! The 6-digit share number of same-network pairing (ADR-0203 decision 1,
//! docs/specs/peer-port.md "Same-network pairing"). A secret, like a code.

use std::fmt;

/// Six digits, `0` to `999_999`. `Debug` and `Display` never print them.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct ShareNumber(u32);

impl ShareNumber {
    /// The number, or `None` above `999_999`.
    pub fn new(value: u32) -> Option<Self> {
        (value < 1_000_000).then_some(Self(value))
    }

    /// Reads six typed digits; spaces, dashes and dots between them are ignored.
    /// `None` for anything else, including fewer or more digits.
    pub fn parse(text: &str) -> Option<Self> {
        let mut value = 0u32;
        let mut digits = 0;
        for c in text.trim().chars() {
            match c {
                '0'..='9' => {
                    digits += 1;
                    if digits > 6 {
                        return None;
                    }
                    value = value * 10 + (c as u32 - '0' as u32);
                }
                ' ' | '-' | '.' | '\u{a0}' => {}
                _ => return None,
            }
        }
        (digits == 6).then_some(Self(value))
    }

    /// The value. Never log it or put it in an event.
    pub fn expose(&self) -> u32 {
        self.0
    }

    /// The digits as shown: `482 913`.
    pub fn shown(&self) -> String {
        format!("{:03} {:03}", self.0 / 1000, self.0 % 1000)
    }
}

impl fmt::Debug for ShareNumber {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ShareNumber(<redacted>)")
    }
}

impl fmt::Display for ShareNumber {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ShareNumber(<redacted>)")
    }
}

#[cfg(test)]
mod tests {

    use super::*;

    #[test]
    fn typed_digits_are_read_with_spaces_and_dashes() {
        assert_eq!(ShareNumber::parse("482 913").unwrap().expose(), 482_913);
        assert_eq!(ShareNumber::parse(" 48-29-13 ").unwrap().expose(), 482_913);
        assert_eq!(ShareNumber::parse("000007").unwrap().expose(), 7);
        for bad in ["", "12345", "1234567", "48291a", "482\n913", "-"] {
            assert_eq!(ShareNumber::parse(bad), None, "{bad:?}");
        }
        assert_eq!(ShareNumber::new(1_000_000), None);
    }

    #[test]
    fn the_number_never_prints() {
        let n = ShareNumber::new(482_913).unwrap();
        assert_eq!(
            format!("{n} {n:?}"),
            "ShareNumber(<redacted>) ShareNumber(<redacted>)"
        );
        assert_eq!(n.shown(), "482 913");
        assert_eq!(ShareNumber::new(7).unwrap().shown(), "000 007");
    }
}
