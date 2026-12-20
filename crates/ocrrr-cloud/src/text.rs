//! Text post-processing shared by all providers: HTML escaping, plain text -> HTML paragraph
//! blocks, Cloud Vision annotation conversion and the pinyin / romanization line detectors.

use crate::syllables::PINYIN_SYLLABLES;
use regex::Regex;
use serde_json::Value;
use std::collections::HashSet;
use std::sync::OnceLock;

const PINYIN_TONE_CHARS: &str = "āáǎàēéěèīíǐìōóǒòūúǔùǖǘǚǜüĀÁǍÀĒÉĚÈĪÍǏÌŌÓǑÒŪÚǓÙǕǗǙǛÜ";

fn tone_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(&format!("[{PINYIN_TONE_CHARS}]")).unwrap())
}
fn ascii_letter_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new("[A-Za-z]").unwrap())
}
fn cjk_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new("[\u{3400}-\u{9fff}]").unwrap())
}
fn digit_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"\d").unwrap())
}
fn pinyin_token_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new("[a-zü]+").unwrap())
}
fn punct_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r#"[\s,.;:'"!?()\[\]{}<>/\\|_~`^+\-]+"#).unwrap())
}
fn roman_token_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(&format!("[A-Za-z{PINYIN_TONE_CHARS}]+")).unwrap())
}
fn syllables() -> &'static HashSet<&'static str> {
    static S: OnceLock<HashSet<&'static str>> = OnceLock::new();
    S.get_or_init(|| PINYIN_SYLLABLES.iter().copied().collect())
}

/// Escape `&`, `<`, `>` (exactly what the Python `_html_escape` did).
pub fn html_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// True when `line` looks like a pinyin reading line (no CJK, no digits, tone marks or mostly
/// valid pinyin syllables).
pub fn looks_like_pinyin_line(line: &str) -> bool {
    if cjk_re().is_match(line) || digit_re().is_match(line) {
        return false;
    }
    let normalized = line.to_lowercase().replace("u:", "ü").replace('v', "ü");
    let tokens: Vec<&str> = pinyin_token_re()
        .find_iter(&normalized)
        .map(|m| m.as_str())
        .collect();
    if tokens.is_empty() {
        return false;
    }
    let hits = tokens.iter().filter(|t| syllables().contains(**t)).count();
    tone_re().is_match(line) || hits as f64 / tokens.len().max(1) as f64 >= 0.75
}

/// True when `line` looks like a Latin romanization (romaji, pinyin, Jyutping...) line.
pub fn looks_like_romanization_line(line: &str) -> bool {
    if cjk_re().is_match(line) || digit_re().is_match(line) {
        return false;
    }
    let letters = ascii_letter_re().find_iter(line).count();
    if letters < 3 {
        return false;
    }
    let meaningful = punct_re().replace_all(line, "");
    if meaningful.is_empty() {
        return false;
    }
    let ratio = letters as f64 / meaningful.chars().count().max(1) as f64;
    let tokens = roman_token_re().find_iter(line).count();
    ratio >= 0.75 && tokens >= 2
}

/// Options for [`text_to_blocks`].
#[derive(Debug, Clone, Copy, Default)]
pub struct BlockOptions {
    pub skip_pinyin_lines: bool,
    pub skip_romanization_lines: bool,
}

/// Convert text into `<p>` blocks: lines joined with `<br>\n`, paragraphs split on blank lines,
/// HTML escaped (port of `annotation_to_html_blocks` working on the `text` field).
pub fn text_to_blocks(text: &str, opts: BlockOptions) -> Vec<String> {
    if text.trim().is_empty() {
        return Vec::new();
    }
    let mut paragraphs = Vec::new();
    let mut current: Vec<String> = Vec::new();
    let flush = |current: &mut Vec<String>, paragraphs: &mut Vec<String>| {
        if !current.is_empty() {
            paragraphs.push(format!("<p>{}</p>", current.join("<br>\n")));
            current.clear();
        }
    };
    // Python `str.splitlines()` also breaks on lone \r, \v, \f, NEL and U+2028/2029.
    let normalized = text.replace("\r\n", "\n").replace(
        ['\r', '\u{0b}', '\u{0c}', '\u{85}', '\u{2028}', '\u{2029}'],
        "\n",
    );
    for raw in normalized.lines() {
        let line = raw.trim();
        if opts.skip_pinyin_lines && looks_like_pinyin_line(line) {
            continue;
        }
        if opts.skip_romanization_lines && looks_like_romanization_line(line) {
            continue;
        }
        if !line.is_empty() {
            current.push(html_escape(line));
        } else {
            flush(&mut current, &mut paragraphs);
        }
    }
    flush(&mut current, &mut paragraphs);
    paragraphs
}

/// Cloud Vision `fullTextAnnotation` -> HTML paragraph blocks.
pub fn annotation_to_html_blocks(annotation: &Value) -> Vec<String> {
    let text = annotation.get("text").and_then(Value::as_str).unwrap_or("");
    text_to_blocks(text, BlockOptions::default())
}

/// Model text -> blocks. Empty text and a bare "no" yield no blocks (as the Python did).
pub fn plain_text_to_blocks(text: &str) -> Vec<String> {
    let text = text.trim();
    if text.is_empty() || text.eq_ignore_ascii_case("no") {
        return Vec::new();
    }
    text_to_blocks(text, BlockOptions::default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape() {
        assert_eq!(html_escape("a<b>&c"), "a&lt;b&gt;&amp;c");
    }

    #[test]
    fn blocks_split_on_blank_lines() {
        let b = plain_text_to_blocks("line one\nline <two>\n\n\npara two  \n");
        assert_eq!(
            b,
            vec!["<p>line one<br>\nline &lt;two&gt;</p>", "<p>para two</p>"]
        );
    }

    #[test]
    fn empty_and_no() {
        assert!(plain_text_to_blocks("  \n").is_empty());
        assert!(plain_text_to_blocks(" No ").is_empty());
        assert_eq!(plain_text_to_blocks("Nope").len(), 1);
    }

    #[test]
    fn annotation() {
        let v = serde_json::json!({"text": "A\nB\n\nC"});
        assert_eq!(
            annotation_to_html_blocks(&v),
            vec!["<p>A<br>\nB</p>", "<p>C</p>"]
        );
        assert!(annotation_to_html_blocks(&serde_json::json!({})).is_empty());
    }

    #[test]
    fn pinyin() {
        assert!(looks_like_pinyin_line("nǐ hǎo ma"));
        assert!(looks_like_pinyin_line("ni hao shi jie"));
        assert!(!looks_like_pinyin_line("hello world"));
        assert!(!looks_like_pinyin_line("你好 nǐ hǎo"));
        assert!(!looks_like_pinyin_line("ni hao 3"));
        assert!(!looks_like_pinyin_line(""));
    }

    #[test]
    fn romanization() {
        assert!(looks_like_romanization_line("konnichi wa"));
        assert!(!looks_like_romanization_line("hello"));
        assert!(!looks_like_romanization_line("ab"));
        assert!(!looks_like_romanization_line("hello 123 world"));
        assert!(!looks_like_romanization_line("日本語 desu"));
    }

    #[test]
    fn skip_options() {
        let t = "nǐ hǎo\n你好\n\nkonnichi wa";
        let o = BlockOptions {
            skip_pinyin_lines: true,
            skip_romanization_lines: true,
        };
        assert_eq!(text_to_blocks(t, o), vec!["<p>你好</p>"]);
    }
}
