//! Joining wrapped lines into paragraphs (port of `KpageOcr.kt`: `join`, `pageText`, `joinPages`).
//! Generalised beyond Korean: CJK text joins without a space, Latin/Cyrillic/etc. with one,
//! and a hyphen at a line end followed by a lowercase letter is de-hyphenated.

use crate::page::Line;

/// A page's paragraphs; `opens_paragraph` is false when its first line carries on the last page's.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PageText {
    pub paragraphs: Vec<String>,
    pub opens_paragraph: bool,
}

/// Two wrapped lines as one: with a space when the line broke between words.
pub fn join(before: &str, after: &str) -> String {
    let _ = (before, after);
    todo!("join")
}

/// Lines joined into paragraphs: a paragraph starts indented (or after a gap) and its last line
/// stops short of the right margin after a sentence end.
pub fn page_text(lines: &[Line]) -> PageText {
    let _ = lines;
    todo!("page_text")
}

/// The paragraphs of consecutive pages, a paragraph broken across two pages made whole.
pub fn join_pages(pages: &[PageText]) -> Vec<String> {
    let _ = pages;
    todo!("join_pages")
}
