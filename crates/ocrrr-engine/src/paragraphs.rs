//! Joining wrapped lines into paragraphs (port of `KpageOcr.kt`: `join`, `pageText`, `joinPages`).
//! Generalised beyond Korean: CJK text joins without a space, Latin/Cyrillic/etc. with one,
//! and a hyphen at a line end followed by a lowercase letter is de-hyphenated.

use std::sync::OnceLock;

use regex::Regex;

use crate::page::Line;

/// A page's paragraphs; `opens_paragraph` is false when its first line carries on the last page's.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PageText {
    pub paragraphs: Vec<String>,
    pub opens_paragraph: bool,
}

/// The last syllables of a complete Korean word: particles and verb endings.
const WORD_ENDS: &str =
    "의을를은는이가에와과로도만고며서다요죠네니까야지게면데듯한할된될인운른던간들";
const ENDS: &str = ".?!…~\"”’')]」』>》";
const OPENERS: &str = "\"“‘'[「『(<《";

fn is_hangul(c: char) -> bool {
    ('\u{ac00}'..='\u{d7a3}').contains(&c)
}

/// Han ideographs, kana and CJK / full-width punctuation: scripts written without word spaces.
pub(crate) fn is_cjk(c: char) -> bool {
    matches!(c,
        '\u{3000}'..='\u{303f}'   // CJK symbols and punctuation
        | '\u{3040}'..='\u{30ff}' // hiragana, katakana
        | '\u{31f0}'..='\u{31ff}' // katakana extensions
        | '\u{3400}'..='\u{4dbf}' // Han extension A
        | '\u{4e00}'..='\u{9fff}' // Han
        | '\u{f900}'..='\u{faff}' // Han compatibility
        | '\u{ff00}'..='\u{ffef}' // full-width forms, half-width kana
        | '\u{20000}'..='\u{2fa1f}') // Han extensions B and up
}

fn ends_sentence(text: &str) -> bool {
    text.trim_end()
        .chars()
        .last()
        .is_some_and(|c| ENDS.contains(c))
}

fn whitespace_run() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\s{2,}").expect("valid regex"))
}

/// Two wrapped lines as one: with a space when the line broke between words.
pub fn join(before: &str, after: &str) -> String {
    let before = before.trim_end();
    let after = after.trim_start();
    let (Some(b), Some(a)) = (before.chars().last(), after.chars().next()) else {
        return format!("{before}{after}");
    };
    let last = before.split_whitespace().last().unwrap_or(before);
    if is_hangul(b) && is_hangul(a) {
        // Korean pages wrap anywhere, mid-word too. A lone syllable closing a sentence on the
        // new line is the end of the last word ("테니" / "까.").
        let first = after.split_whitespace().next().unwrap_or(after);
        let mut f = first.chars();
        if let (Some(c0), Some(c1)) = (f.next(), f.next()) {
            if is_hangul(c0) && ".?!…~,\"”’'」』)]".contains(c1) {
                return format!("{before}{after}");
            }
        }
        let syllables = last.chars().filter(|&c| is_hangul(c)).count();
        if syllables >= 2 && WORD_ENDS.contains(b) {
            return format!("{before} {after}");
        }
        return format!("{before}{after}");
    }
    // Han and kana: no spaces between words.
    if is_cjk(b) || is_cjk(a) {
        return format!("{before}{after}");
    }
    // "exam-" / "ple": a hyphen after a letter, the next line starting in lower case.
    if matches!(b, '-' | '\u{ad}' | '\u{2010}') && a.is_lowercase() {
        let stem = &before[..before.len() - b.len_utf8()];
        if stem.chars().last().is_some_and(|c| c.is_alphabetic()) {
            return format!("{stem}{after}");
        }
    }
    // Punctuation that hugs the previous word.
    if matches!(a, '.' | ',' | ';' | ':' | '!' | '?' | ')' | ']' | '}' | '%') {
        return format!("{before}{after}");
    }
    format!("{before} {after}")
}

/// Lines joined into paragraphs: a paragraph starts indented (or after a gap) and its last line
/// stops short of the right margin after a sentence end.
pub fn page_text(lines: &[Line]) -> PageText {
    let lines: Vec<&Line> = lines.iter().filter(|l| !l.text.trim().is_empty()).collect();
    if lines.is_empty() {
        return PageText {
            paragraphs: Vec::new(),
            opens_paragraph: true,
        };
    }
    let mut lefts: Vec<i64> = lines.iter().map(|l| l.left as i64).collect();
    lefts.sort_unstable();
    let margin = lefts[lefts.len() / 4]; // the left edge most lines share (wrapped lines)
    let right = lines.iter().map(|l| l.right as i64).max().unwrap_or(0);
    let mut heights: Vec<i64> = lines
        .iter()
        .map(|l| l.bottom as i64 - l.top as i64)
        .collect();
    heights.sort_unstable();
    let height = heights[heights.len() / 2] as f64;
    let opener = |text: &str| {
        text.trim_start()
            .chars()
            .next()
            .is_some_and(|c| OPENERS.contains(c))
    };
    let mut out: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut previous: Option<&Line> = None;
    for &line in &lines {
        let indented = (line.left as i64 - margin) as f64 > height * 0.35;
        let gap =
            previous.is_some_and(|p| (line.top as i64 - p.bottom as i64) as f64 > height * 1.2);
        // A line well short of the right margin that ends a sentence ends its paragraph.
        let ended = previous.is_some_and(|p| {
            ends_sentence(&p.text)
                && ((right - p.right as i64) as f64 > height * 1.5 || opener(&line.text))
        });
        if !current.is_empty() && (indented || gap || ended) {
            out.push(std::mem::take(&mut current));
        }
        current = if current.is_empty() {
            line.text.trim().to_string()
        } else {
            join(&current, line.text.trim())
        };
        previous = Some(line);
    }
    if !current.is_empty() {
        out.push(current);
    }
    let first = lines[0];
    let opens = (first.left as i64 - margin) as f64 > height * 0.35 || opener(&first.text);
    let paragraphs = out
        .into_iter()
        .map(|p| whitespace_run().replace_all(&p, " ").into_owned())
        .collect();
    PageText {
        paragraphs,
        opens_paragraph: opens,
    }
}

/// The paragraphs of consecutive pages, a paragraph broken across two pages made whole.
pub fn join_pages(pages: &[PageText]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for page in pages {
        let mut items: Vec<String> = page.paragraphs.clone();
        if !items.is_empty()
            && !page.opens_paragraph
            && out.last().is_some_and(|l| !ends_sentence(l))
        {
            let first = items.remove(0);
            let last = out.pop().expect("checked");
            out.push(join(&last, &first));
        }
        out.extend(items);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::RgbImage;

    fn line(text: &str, left: u32, top: u32, right: u32, bottom: u32) -> Line {
        Line {
            left,
            top,
            right,
            bottom,
            crop: RgbImage::new(1, 1),
            text: text.into(),
            score: 1.0,
        }
    }

    #[test]
    fn korean_wrapped_lines_join_like_the_desktop() {
        assert_eq!(join("최", "강의"), "최강의");
        assert_eq!(join("드루이드가", "숲으로"), "드루이드가 숲으로");
        assert_eq!(join("테니", "까."), "테니까.");
        assert_eq!(join("", "abc"), "abc");
        assert_eq!(join("abc  ", ""), "abc");
    }

    #[test]
    fn latin_joins_with_space_and_dehyphenates() {
        assert_eq!(join("hello", "world"), "hello world");
        assert_eq!(join("an exam-", "ple of it"), "an example of it");
        // Capital after a hyphen: a real compound or a name, keep the hyphen and add a space.
        assert_eq!(join("Jean-", "Paul"), "Jean- Paul");
        assert_eq!(join("minus -", "x"), "minus - x");
        assert_eq!(join("word", ". Next"), "word. Next");
        // Cyrillic / Greek behave like Latin.
        assert_eq!(join("привет", "мир"), "привет мир");
    }

    #[test]
    fn cjk_joins_without_space() {
        assert_eq!(join("吾輩は猫", "である。"), "吾輩は猫である。");
        assert_eq!(join("これは", "ペンです"), "これはペンです");
        assert_eq!(join("你好", "世界"), "你好世界");
        assert_eq!(join("text中", "文"), "text中文");
    }

    #[test]
    fn page_text_paragraphs() {
        let lines = vec![
            line("첫 문단의 첫째 줄이다 그리고 이어서", 20, 10, 400, 30),
            line("둘째 줄이 여기서 끝난다.", 20, 32, 250, 52),
            line("들여쓴 새 문단이 시작되고", 50, 54, 400, 74),
            line("계속된다.", 20, 76, 120, 96),
            line("", 20, 98, 120, 118),
            line("\"대사로 시작하는 줄\"", 20, 100, 300, 120),
        ];
        let page = page_text(&lines);
        assert_eq!(page.paragraphs.len(), 3, "{:?}", page.paragraphs);
        assert!(page.paragraphs[0].starts_with("첫 문단"));
        assert!(page.paragraphs[0].ends_with("끝난다."));
        assert_eq!(page.paragraphs[1], "들여쓴 새 문단이 시작되고 계속된다.");
        assert!(page.paragraphs[2].starts_with('"'));
        assert!(!page.opens_paragraph);
    }

    #[test]
    fn page_text_gap_and_opening() {
        let lines = vec![
            line("\"안녕\"", 20, 10, 100, 30),
            line("다음 문단", 20, 80, 150, 100),
        ];
        let page = page_text(&lines);
        assert_eq!(page.paragraphs, vec!["\"안녕\"", "다음 문단"]);
        assert!(page.opens_paragraph);
        assert!(page_text(&[]).paragraphs.is_empty());
        assert!(page_text(&[]).opens_paragraph);
    }

    #[test]
    fn join_pages_mends_a_broken_paragraph() {
        let pages = vec![
            PageText {
                paragraphs: vec!["첫 문단.".into(), "이어지는 문".into()],
                opens_paragraph: true,
            },
            PageText {
                paragraphs: vec!["장이다.".into(), "새 문단.".into()],
                opens_paragraph: false,
            },
        ];
        assert_eq!(
            join_pages(&pages),
            vec!["첫 문단.", "이어지는 문장이다.", "새 문단."]
        );
        // A sentence end keeps the pages apart even if the next page "continues".
        let pages = vec![
            PageText {
                paragraphs: vec!["끝났다.".into()],
                opens_paragraph: true,
            },
            PageText {
                paragraphs: vec!["다음.".into()],
                opens_paragraph: false,
            },
        ];
        assert_eq!(join_pages(&pages), vec!["끝났다.", "다음."]);
        assert!(join_pages(&[]).is_empty());
        let pages = vec![
            PageText {
                paragraphs: vec!["the quick".into()],
                opens_paragraph: true,
            },
            PageText {
                paragraphs: vec!["fox ran.".into()],
                opens_paragraph: false,
            },
        ];
        assert_eq!(join_pages(&pages), vec!["the quick fox ran."]);
    }
}
