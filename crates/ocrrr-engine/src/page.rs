//! Page kinds and line cutting (port of `KpageOcr.kt`: `isTextPage`, `bands`, `cutLines`).

use image::RgbImage;

/// One line of text on a page, cropped with a margin. `text`/`score` are filled by a recognizer.
#[derive(Debug, Clone)]
pub struct Line {
    pub left: u32,
    pub top: u32,
    pub right: u32,
    pub bottom: u32,
    pub crop: RgbImage,
    pub text: String,
    pub score: f32,
}

/// (top, bottom) runs of `true` in `rows`; bottom is exclusive.
pub fn bands(rows: &[bool]) -> Vec<(usize, usize)> {
    let _ = rows;
    todo!("bands")
}

/// True for a page of prose: dark or coloured lettering on a white background with no filled
/// areas and no ink block taller than 10% of the page.
pub fn is_text_page(image: &RgbImage) -> bool {
    let _ = image;
    todo!("is_text_page")
}

/// The page's lines of text, top to bottom, cut by rows of ink.
pub fn cut_lines(image: &RgbImage) -> Vec<Line> {
    let _ = image;
    todo!("cut_lines")
}
