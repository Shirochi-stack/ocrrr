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

    /// Human label, e.g. "Auto-detect", "Korean", "Latin (French, German, Spanish...)".
    pub fn label(self) -> &'static str {
        match self {
            Language::Auto => "Auto-detect",
            Language::Korean => "Korean",
            Language::Japanese => "Japanese",
            Language::ChineseSimplified => "Chinese (Simplified)",
            Language::ChineseTraditional => "Chinese (Traditional)",
            Language::English => "English",
            Language::Latin => "Latin (French, German, Spanish...)",
            Language::Cyrillic => "Cyrillic (Russian, Ukrainian...)",
            Language::Arabic => "Arabic",
            Language::Greek => "Greek",
            Language::Thai => "Thai",
            Language::Devanagari => "Devanagari (Hindi, Marathi...)",
            Language::Tamil => "Tamil",
            Language::Telugu => "Telugu",
        }
    }

    /// Stable CLI / config code: "auto", "ko", "ja", "zh", "zh-tw", "en", "latin", "cyrillic",
    /// "ar", "el", "th", "hi", "ta", "te".
    pub fn code(self) -> &'static str {
        match self {
            Language::Auto => "auto",
            Language::Korean => "ko",
            Language::Japanese => "ja",
            Language::ChineseSimplified => "zh",
            Language::ChineseTraditional => "zh-tw",
            Language::English => "en",
            Language::Latin => "latin",
            Language::Cyrillic => "cyrillic",
            Language::Arabic => "ar",
            Language::Greek => "el",
            Language::Thai => "th",
            Language::Devanagari => "hi",
            Language::Tamil => "ta",
            Language::Telugu => "te",
        }
    }

    /// Parse a code or a common name/ISO code ("ko", "korean", "ru" -> Cyrillic, "fr" -> Latin...).
    pub fn parse(s: &str) -> Option<Language> {
        let key = s.trim().to_lowercase().replace([' ', '_'], "-");
        let key = key.as_str();
        // Strip a "(...)" suffix such as "latin-(french,-german...)" from a UI label.
        let key = key.split("-(").next().unwrap_or(key);
        Some(match key {
            "" | "auto" | "auto-detect" | "autodetect" | "detect" => Language::Auto,
            "ko" | "kor" | "ko-kr" | "korean" | "hangul" => Language::Korean,
            "ja" | "jp" | "jpn" | "ja-jp" | "japanese" => Language::Japanese,
            "zh" | "zh-cn" | "zh-hans" | "zh-sg" | "chi" | "zho" | "cn" | "chinese"
            | "chinese-simplified" | "simplified-chinese" | "simplified" => {
                Language::ChineseSimplified
            }
            "zh-tw"
            | "zh-hant"
            | "zh-hk"
            | "zh-mo"
            | "cht"
            | "chinese-traditional"
            | "traditional-chinese"
            | "traditional" => Language::ChineseTraditional,
            "en" | "eng" | "en-us" | "en-gb" | "english" => Language::English,
            "latin" | "fr" | "fra" | "fre" | "de" | "deu" | "ger" | "es" | "spa" | "it" | "ita"
            | "pt" | "por" | "pt-br" | "nl" | "nld" | "dut" | "pl" | "cs" | "sk" | "sl" | "hr"
            | "hu" | "ro" | "sv" | "da" | "no" | "nb" | "nn" | "fi" | "tr" | "vi" | "id" | "ms"
            | "ca" | "gl" | "eu" | "lt" | "lv" | "et" | "sq" | "is" | "af" | "tl" | "fil"
            | "la" | "french" | "german" | "spanish" | "italian" | "portuguese" | "dutch"
            | "polish" | "czech" | "slovak" | "slovenian" | "croatian" | "hungarian"
            | "romanian" | "swedish" | "danish" | "norwegian" | "finnish" | "turkish"
            | "vietnamese" | "indonesian" | "malay" | "catalan" => Language::Latin,
            "cyrillic" | "ru" | "rus" | "uk" | "ukr" | "be" | "bg" | "bul" | "sr" | "mk" | "kk"
            | "ky" | "mn" | "tg" | "russian" | "ukrainian" | "belarusian" | "bulgarian"
            | "serbian" | "macedonian" | "kazakh" => Language::Cyrillic,
            "ar" | "ara" | "fa" | "per" | "fas" | "ur" | "ug" | "ps" | "arabic" | "persian"
            | "farsi" | "urdu" => Language::Arabic,
            "el" | "gr" | "ell" | "gre" | "greek" => Language::Greek,
            "th" | "tha" | "thai" => Language::Thai,
            "hi" | "hin" | "mr" | "ne" | "sa" | "devanagari" | "hindi" | "marathi" | "nepali"
            | "sanskrit" => Language::Devanagari,
            "ta" | "tam" | "tamil" => Language::Tamil,
            "te" | "tel" | "telugu" => Language::Telugu,
            _ => return None,
        })
    }
}

/// Characters that exist only in Traditional Chinese (their Simplified forms are different).
const TRADITIONAL_ONLY: &str = "體國學書們這說來時為從對會過後點開問間關無現應還與個長見話頭電車馬門愛幾動業氣師產實樣經後發當點種麼樂區義讓點機萬歲臺灣邊傳點話號議點隨雙難點";
/// Their Simplified counterparts.
const SIMPLIFIED_ONLY: &str = "体国学书们这说来时为从对会过后点开问间关无现应还与个长见话头电车马门爱几动业气师产实样经发当种么乐区义让机万岁湾边传号议随双难";

#[derive(Default)]
struct Counts {
    hangul: usize,
    kana: usize,
    han: usize,
    trad: usize,
    simp: usize,
    cyrillic: usize,
    arabic: usize,
    greek: usize,
    thai: usize,
    devanagari: usize,
    tamil: usize,
    telugu: usize,
    ascii_latin: usize,
    other_latin: usize,
}

impl Counts {
    fn total(&self) -> usize {
        self.hangul
            + self.kana
            + self.han
            + self.cyrillic
            + self.arabic
            + self.greek
            + self.thai
            + self.devanagari
            + self.tamil
            + self.telugu
            + self.ascii_latin
            + self.other_latin
    }
}

fn count_scripts(text: &str) -> Counts {
    let mut c = Counts::default();
    for ch in text.chars() {
        let u = ch as u32;
        match u {
            0x41..=0x5A | 0x61..=0x7A => c.ascii_latin += 1,
            0xC0..=0x24F | 0x1E00..=0x1EFF if u != 0xD7 && u != 0xF7 => c.other_latin += 1,
            0xAC00..=0xD7AF
            | 0x1100..=0x11FF
            | 0x3130..=0x318F
            | 0xA960..=0xA97F
            | 0xD7B0..=0xD7FF => c.hangul += 1,
            0x3041..=0x3096
            | 0x30A1..=0x30FA
            | 0x30FD..=0x30FF
            | 0x31F0..=0x31FF
            | 0xFF66..=0xFF9F => c.kana += 1,
            0x4E00..=0x9FFF | 0x3400..=0x4DBF | 0x20000..=0x2A6DF | 0xF900..=0xFAFF => {
                c.han += 1;
                if TRADITIONAL_ONLY.contains(ch) {
                    c.trad += 1;
                } else if SIMPLIFIED_ONLY.contains(ch) {
                    c.simp += 1;
                }
            }
            0x0400..=0x052F => c.cyrillic += 1,
            0x0600..=0x06FF
            | 0x0750..=0x077F
            | 0x08A0..=0x08FF
            | 0xFB50..=0xFDFF
            | 0xFE70..=0xFEFF => {
                if ch.is_alphabetic() {
                    c.arabic += 1
                }
            }
            0x0370..=0x03FF | 0x1F00..=0x1FFF => {
                if ch.is_alphabetic() {
                    c.greek += 1
                }
            }
            0x0E01..=0x0E3A | 0x0E40..=0x0E4E => c.thai += 1,
            0x0904..=0x0939 | 0x093D | 0x0958..=0x0961 | 0x093E..=0x094D => c.devanagari += 1,
            0x0B85..=0x0BFF => c.tamil += 1,
            0x0C05..=0x0C7F => c.telugu += 1,
            _ => {}
        }
    }
    c
}

/// The language that best matches the scripts used in `text` (Hangul -> Korean, kana ->
/// Japanese, Han only -> Chinese, Cyrillic, Arabic, Greek, Thai, Devanagari, Tamil, Telugu,
/// otherwise Latin/English). None when there are too few letters to tell.
pub fn detect_script_language(text: &str) -> Option<Language> {
    let c = count_scripts(text);
    if c.total() < 3 {
        return None;
    }
    let chinese = if c.trad > c.simp {
        Language::ChineseTraditional
    } else {
        Language::ChineseSimplified
    };
    let latin = if c.other_latin > 0 {
        Language::Latin
    } else {
        Language::English
    };
    // Han characters belong to Japanese when kana are present, otherwise to Chinese (or to the
    // few Hanja of a Korean text, which the Hangul count outweighs).
    let japanese_score = if c.kana > 0 { c.kana + c.han } else { 0 };
    let chinese_score = if c.kana == 0 { c.han } else { 0 };
    // Order = tie-break priority.
    let scores = [
        (Language::Korean, c.hangul),
        (Language::Japanese, japanese_score),
        (chinese, chinese_score),
        (Language::Cyrillic, c.cyrillic),
        (Language::Arabic, c.arabic),
        (Language::Greek, c.greek),
        (Language::Thai, c.thai),
        (Language::Devanagari, c.devanagari),
        (Language::Tamil, c.tamil),
        (Language::Telugu, c.telugu),
        (latin, c.ascii_latin + c.other_latin),
    ];
    let mut best = scores[0];
    for s in &scores[1..] {
        if s.1 > best.1 {
            best = *s;
        }
    }
    (best.1 > 0).then_some(best.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_round_trip() {
        for &l in Language::ALL {
            assert_eq!(Language::parse(l.code()), Some(l), "{l:?}");
            assert!(!l.label().is_empty());
        }
    }

    #[test]
    fn parse_names() {
        assert_eq!(Language::parse("Korean"), Some(Language::Korean));
        assert_eq!(Language::parse(" RU "), Some(Language::Cyrillic));
        assert_eq!(Language::parse("fr"), Some(Language::Latin));
        assert_eq!(Language::parse("zh_TW"), Some(Language::ChineseTraditional));
        assert_eq!(Language::parse("zh-CN"), Some(Language::ChineseSimplified));
        assert_eq!(Language::parse("Auto-detect"), Some(Language::Auto));
        assert_eq!(
            Language::parse("Latin (French, German, Spanish...)"),
            Some(Language::Latin)
        );
        assert_eq!(Language::parse("klingon"), None);
    }

    #[test]
    fn detects_scripts() {
        let d = detect_script_language;
        assert_eq!(d("안녕하세요 이것은 테스트입니다"), Some(Language::Korean));
        assert_eq!(
            d("これは日本語のテストです。漢字も含みます"),
            Some(Language::Japanese)
        );
        assert_eq!(d("今日は天気がいい。カタカナ"), Some(Language::Japanese));
        assert_eq!(
            d("这是一个简单的测试，我们来看看"),
            Some(Language::ChineseSimplified)
        );
        assert_eq!(
            d("這是一個測試，我們來看看這個學校"),
            Some(Language::ChineseTraditional)
        );
        assert_eq!(d("東京大學"), Some(Language::ChineseTraditional));
        assert_eq!(d("北京大"), Some(Language::ChineseSimplified)); // ambiguous Han stays Simplified
        assert_eq!(d("Привет, мир! Это тест"), Some(Language::Cyrillic));
        assert_eq!(d("مرحبا بالعالم هذا اختبار"), Some(Language::Arabic));
        assert_eq!(d("Γειά σου Κόσμε"), Some(Language::Greek));
        assert_eq!(d("สวัสดีชาวโลก ทดสอบ"), Some(Language::Thai));
        assert_eq!(d("नमस्ते दुनिया यह एक परीक्षण है"), Some(Language::Devanagari));
        assert_eq!(d("வணக்கம் உலகம்"), Some(Language::Tamil));
        assert_eq!(d("హలో ప్రపంచం పరీక్ష"), Some(Language::Telugu));
        assert_eq!(d("Hello world, this is a test."), Some(Language::English));
        assert_eq!(d("Voilà un déjà-vu très élégant"), Some(Language::Latin));
    }

    #[test]
    fn too_little_text() {
        assert_eq!(detect_script_language(""), None);
        assert_eq!(detect_script_language("12 34 ... !?"), None);
        assert_eq!(detect_script_language("ab"), None);
    }

    #[test]
    fn mixed_picks_dominant() {
        assert_eq!(
            detect_script_language("한국어 한국어 한국어 (中文) abc"),
            Some(Language::Korean)
        );
        assert_eq!(
            detect_script_language("Chapter 1 안녕하세요 여러분 반갑습니다"),
            Some(Language::Korean)
        );
    }
}
