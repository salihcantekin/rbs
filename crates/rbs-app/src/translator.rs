//! The UI language of every `@tr` in the `.slint` files (ADR-0273 decision 4).
//!
//! Slint 1.18 has no public way to translate `@tr` at run time on every platform, so
//! this module is the one place that uses its internal one: `i-slint-core`'s `tr`
//! feature, `SlintContext::set_external_translator`, and `SlintContext::set_locale`
//! for the decimal separator Slint uses (decision 8). Both are pinned with `slint`
//! (`=1.18.1`); `tests/all/translator.rs` fails if an upgrade changes them, and a Slint
//! upgrade re-checks them. The fallback, if Slint removes them, is bundled translations
//! with a restart (ADR-0273, Alternatives).
//!
//! English needs nothing: with no language set, no translator is installed and no file
//! is read (P13). The `.po` file itself is read by `rbs_ui::text::Translation`, which
//! also gives the host text (`rbs_ui::text::Catalogue::from_translation`).
//!
//! UI thread only: Slint's global context is per thread, so a call from another thread
//! changes nothing on screen.

use std::borrow::Cow;
use std::sync::Arc;

use rbs_ui::text::Translation;

/// The `.po` words handed to Slint. An entry the file does not have, or that its checks
/// left out, shows in English.
struct PoTranslator(Arc<Translation>);

impl tr::Translator for PoTranslator {
    fn translate<'a>(&'a self, string: &'a str, context: Option<&'a str>) -> Cow<'a, str> {
        Cow::Borrowed(self.0.translate(context, string).unwrap_or(string))
    }

    fn ntranslate<'a>(
        &'a self,
        n: u64,
        singular: &'a str,
        plural: &'a str,
        context: Option<&'a str>,
    ) -> Cow<'a, str> {
        // The English rule when the file has no such entry, as Slint does without a
        // translator.
        let english = if n == 1 { singular } else { plural };
        Cow::Borrowed(
            self.0
                .ntranslate(context, singular, plural, n)
                .unwrap_or(english),
        )
    }
}

/// Why the language could not be set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TranslatorError {
    /// Slint has no platform on this thread yet: no window was made here.
    NoPlatform,
}

impl std::fmt::Display for TranslatorError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoPlatform => f.write_str("the UI toolkit is not started on this thread"),
        }
    }
}

impl std::error::Error for TranslatorError {}

/// Shows every `@tr` in `translation`'s language, or in English with `None`, and
/// re-renders the text of every open window. Slint's decimal separator follows the
/// language (decision 8). Never starts a platform: call it after the first window.
///
/// # Errors
/// [`TranslatorError::NoPlatform`] when Slint is not started on this thread.
pub fn set_language(translation: Option<Arc<Translation>>) -> Result<(), TranslatorError> {
    let tag = translation.as_ref().map_or("en", |t| t.tag());
    let translator = translation.map(|t| Box::new(PoTranslator(t)) as Box<dyn tr::Translator>);
    i_slint_core::context::with_global_context(
        || Err(i_slint_core::platform::PlatformError::NoPlatform),
        |ctx| {
            ctx.set_external_translator(translator);
            ctx.set_locale(tag);
        },
    )
    .map_err(|_| TranslatorError::NoPlatform)?;
    slint::update_all_translations();
    // Search folds case by the language too (decision 8). Only after Slint accepted it.
    rbs_ui::text::fold::set_language(Some(tag).filter(|t| *t != "en"));
    Ok(())
}

/// The decimal separator Slint uses for numbers in `.slint` text now.
///
/// # Errors
/// [`TranslatorError::NoPlatform`] when Slint is not started on this thread.
pub fn slint_decimal_separator() -> Result<char, TranslatorError> {
    i_slint_core::context::with_global_context(
        || Err(i_slint_core::platform::PlatformError::NoPlatform),
        |ctx| ctx.locale_decimal_separator(),
    )
    .map_err(|_| TranslatorError::NoPlatform)
}
