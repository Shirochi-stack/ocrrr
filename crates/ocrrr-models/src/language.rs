//! Source languages, and guessing a language from recognized text by Unicode script.

use serde::{Deserialize, Serialize};

/// A source language setting. `Auto` means detect from the image.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum Language {
    #[default]
    Auto,
    Korean,
    Japanese,
    ChineseSimplified,
    ChineseTraditional,
    English,
    /// French, German, Spanish, Italian, Portuguese, Vietnamese, ... (Latin script).
    Latin,
    /// Russian, Ukrainian, Belarusian, Bulgarian, Serbian (Cyrillic) ...
    Cyrillic,
    Arabic,
    Greek,
    Thai,
    /// Hindi, Marathi, Nepali (Devanagari).
    Devanagari,
    Tamil,
    Telugu,
}

impl Language {
    /// Every language, `Auto` first: the order the UI lists them in.
    pub const ALL: &'static [Language] = &[
        Language::Auto,
        Language::Korean,
        Language::Japanese,
        Language::ChineseSimplified,
        Language::ChineseTraditional,
        Language::English,
        Language::Latin,
        Language::Cyrillic,
        Language::Arabic,
        Language::Greek,
        Language::Thai,
        Language::Devanagari,
        Language::Tamil,
        Language::Telugu,
    ];

    /// Human label, e.g. "Auto-detect", "Korean", "Latin (French, German, Spanish…)".
    pub fn label(self) -> &'static str {
        todo!("Language::label")
    }

    /// Stable CLI / config code: "auto", "ko", "ja", "zh", "zh-tw", "en", "latin", "cyrillic",
    /// "ar", "el", "th", "hi", "ta", "te".
    pub fn code(self) -> &'static str {
        todo!("Language::code")
    }

    /// Parse a code or a common name/ISO code ("ko", "korean", "ru" -> Cyrillic, "fr" -> Latin...).
    pub fn parse(s: &str) -> Option<Language> {
        let _ = s;
        todo!("Language::parse")
    }
}

/// The language that best matches the scripts used in `text` (Hangul -> Korean, kana ->
/// Japanese, Han only -> Chinese, Cyrillic, Arabic, Greek, Thai, Devanagari, Tamil, Telugu,
/// otherwise Latin/English). None when there are too few letters to tell.
pub fn detect_script_language(text: &str) -> Option<Language> {
    let _ = text;
    todo!("detect_script_language")
}
