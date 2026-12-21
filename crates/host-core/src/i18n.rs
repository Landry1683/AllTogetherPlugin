//! Minimal runtime localization support (English default, French available).
//!
//! The active language is a process-wide atomic updated by the plugin UI when its persisted
//! settings are loaded or changed. It is only read by user-interface and loader-thread code
//! that builds display strings, never by the audio thread.

use std::sync::atomic::{AtomicU8, Ordering};

use serde::{Deserialize, Serialize};

/// Supported user-interface languages. English is the default.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    #[default]
    En,
    Fr,
}

impl Language {
    /// All supported languages in settings display order.
    pub const ALL: [Language; 2] = [Language::En, Language::Fr];

    /// Stable lowercase identifier stored in settings files.
    pub const fn code(self) -> &'static str {
        match self {
            Language::En => "en",
            Language::Fr => "fr",
        }
    }

    /// Name of the language written in that language.
    pub const fn native_name(self) -> &'static str {
        match self {
            Language::En => "English",
            Language::Fr => "Français",
        }
    }
}

const EN_CODE: u8 = 0;
const FR_CODE: u8 = 1;

static ACTIVE_LANGUAGE: AtomicU8 = AtomicU8::new(EN_CODE);

/// Returns the currently active language (English until configured otherwise).
pub fn language() -> Language {
    match ACTIVE_LANGUAGE.load(Ordering::Acquire) {
        FR_CODE => Language::Fr,
        _ => Language::En,
    }
}

/// Sets the process-wide active language. Called from the UI thread only.
pub fn set_language(language: Language) {
    let code = match language {
        Language::En => EN_CODE,
        Language::Fr => FR_CODE,
    };
    ACTIVE_LANGUAGE.store(code, Ordering::Release);
}

/// Picks the string matching `lang` without touching the global language state.
pub fn tr_for(lang: Language, en: &'static str, fr: &'static str) -> &'static str {
    match lang {
        Language::En => en,
        Language::Fr => fr,
    }
}

/// Picks the string matching the active language.
pub fn tr(en: &'static str, fr: &'static str) -> &'static str {
    tr_for(language(), en, fr)
}

/// Formats the template matching the active language. Both templates must use the same
/// placeholders; arguments are forwarded verbatim to `format!`.
#[macro_export]
macro_rules! tr_fmt {
    ($en:literal, $fr:literal $(, $($args:tt)*)?) => {{
        if $crate::i18n::language() == $crate::i18n::Language::Fr {
            format!($fr $(, $($args)*)?)
        } else {
            format!($en $(, $($args)*)?)
        }
    }};
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn english_is_the_default_and_explicit_selection_works() {
        assert_eq!(Language::default(), Language::En);
        assert_eq!(tr_for(Language::En, "Settings", "Réglages"), "Settings");
        assert_eq!(tr_for(Language::Fr, "Settings", "Réglages"), "Réglages");
        assert_eq!(Language::En.code(), "en");
        assert_eq!(Language::Fr.code(), "fr");
        assert_eq!(Language::Fr.native_name(), "Français");
    }
}
