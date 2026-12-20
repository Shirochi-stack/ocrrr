//! One image in, ordered lines and paragraphs out.
//!
//! Strategy: a plain prose page (`page::is_text_page`) is cut by rows of ink (fast and exact for
//! typeset prose, no detector needed). Anything else (photos, screenshots, coloured or textured
//! backgrounds, multi-column, comics) goes through the DB detector when one is loaded; the boxes
//! are grouped into lines in reading order and joined into paragraphs. Without a detector a
//! non-text page falls back to ink-row cutting after flattening the background.

use image::RgbImage;

use crate::{DbDetector, LineRecognizer, Result};

#[derive(Debug, Clone)]
pub struct ReadOptions {
    /// Never use the detector, always cut by rows of ink.
    pub force_line_cut: bool,
    /// Always use the detector (when loaded), even on plain prose pages.
    pub force_detector: bool,
    /// Lines read less sure than this are dropped (0 keeps everything).
    pub min_line_score: f32,
}

impl Default for ReadOptions {
    fn default() -> Self {
        Self { force_line_cut: false, force_detector: false, min_line_score: 0.3 }
    }
}

/// One read line with its place on the page.
#[derive(Debug, Clone, PartialEq)]
pub struct ReadLine {
    pub text: String,
    pub score: f32,
    /// left, top, right, bottom in image pixels.
    pub bbox: (u32, u32, u32, u32),
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct PageResult {
    pub lines: Vec<ReadLine>,
    pub paragraphs: Vec<String>,
    /// First line carries on the previous page's paragraph.
    pub opens_paragraph: bool,
    pub mean_score: f32,
    /// True when the page went through the detector, false when cut by rows of ink.
    pub used_detector: bool,
}

pub struct LocalReader {
    pub recognizer: Box<dyn LineRecognizer>,
    pub detector: Option<DbDetector>,
    pub options: ReadOptions,
}

impl LocalReader {
    pub fn new(recognizer: Box<dyn LineRecognizer>, detector: Option<DbDetector>, options: ReadOptions) -> Self {
        Self { recognizer, detector, options }
    }

    pub fn read_image(&self, image: &RgbImage) -> Result<PageResult> {
        let _ = image;
        todo!("LocalReader::read_image")
    }
}
