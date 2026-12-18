//! Case folding for search (ADR-0273 decision 8).
//!
//! `str::to_lowercase` maps `I` to `i`, which is wrong in Turkish (`I` is `ı`, `İ` is
//! `i`). While a Turkic language is on screen, a search compares text both ways: with
//! the default fold, so English titles and a query typed on an English keyboard match,
//! and with the language's own fold, so Turkish words match. No language set (English)
//! costs one atomic load per fold and the default fold only.

use std::sync::atomic::{AtomicBool, Ordering};

static TURKIC: AtomicBool = AtomicBool::new(false);

/// Whether `tag` (`tr`, `az`, `tr-TR`) folds `I`/`İ` the Turkic way.
#[must_use]
pub fn is_turkic(tag: &str) -> bool {
    let lang = tag.trim().split(['-', '_']).next().unwrap_or_default();
    ["tr", "az", "crh", "kk", "tt"]
        .iter()
        .any(|t| lang.eq_ignore_ascii_case(t))
}

/// Sets the language search folds by. `None` is English.
pub fn set_language(tag: Option<&str>) {
    TURKIC.store(tag.is_some_and(is_turkic), Ordering::Relaxed);
}

/// Lower case by the Turkic rule: `I` → `ı`, `İ` → `i`, everything else as usual.
#[must_use]
pub fn turkic_lowercase(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            'I' => "ı".to_owned(),
            'İ' => "i".to_owned(),
            c => c.to_lowercase().collect(),
        })
        .collect()
}

/// A text folded for comparing, by the default rule and, in a Turkic language, also by
/// that language's rule.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Folded {
    plain: String,
    turkic: Option<String>,
}

impl Folded {
    /// Folds `s` by the language set with [`set_language`].
    #[must_use]
    pub fn of(s: &str) -> Self {
        Self::with(s, TURKIC.load(Ordering::Relaxed))
    }

    /// Folds `s`, with the Turkic rule too when `turkic`.
    #[must_use]
    pub fn with(s: &str, turkic: bool) -> Self {
        Self {
            plain: s.to_lowercase(),
            turkic: turkic.then(|| turkic_lowercase(s)),
        }
    }

    /// Whether this text holds `needle`, folded the same way: by either rule.
    #[must_use]
    pub fn contains(&self, needle: &Self) -> bool {
        self.plain.contains(needle.plain.as_str())
            || matches!((&self.turkic, &needle.turkic), (Some(h), Some(n)) if h.contains(n.as_str()))
    }

    /// Whether this text holds `needle` (a plain lower-case word, such as an alias).
    #[must_use]
    pub fn contains_plain(&self, needle: &str) -> bool {
        self.plain.contains(needle)
    }

    /// The default-folded text, for comparing against fixed English words.
    #[must_use]
    pub fn plain(&self) -> &str {
        &self.plain
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turkic_fold_maps_the_dotted_and_dotless_i() {
        assert_eq!(turkic_lowercase("ISIK İSTANBUL"), "ısık istanbul");
        assert_eq!("ISIK İSTANBUL".to_lowercase(), "isik i\u{307}stanbul");
    }

    #[test]
    fn turkish_words_match_by_their_own_rule() {
        let hay = Folded::with("Işık Ayarları", true);
        assert!(hay.contains(&Folded::with("IŞIK", true)));
        assert!(hay.contains(&Folded::with("ışık", true)));
        assert!(Folded::with("İstanbul", true).contains(&Folded::with("istanbul", true)));
    }

    #[test]
    fn english_titles_still_match_an_i_typed_on_an_english_keyboard() {
        let hay = Folded::with("Video Input", true);
        assert!(hay.contains(&Folded::with("input", true)));
        assert!(hay.contains(&Folded::with("INPUT", true)));
    }

    #[test]
    fn english_uses_the_default_fold_only() {
        let f = Folded::with("Input", false);
        assert!(f.turkic.is_none());
        assert!(f.contains(&Folded::with("INPUT", false)));
    }

    #[test]
    fn the_language_switch_picks_the_rule() {
        assert!(is_turkic("tr") && is_turkic("tr-TR") && is_turkic("AZ"));
        assert!(!is_turkic("en") && !is_turkic("de") && !is_turkic(""));
    }
}
