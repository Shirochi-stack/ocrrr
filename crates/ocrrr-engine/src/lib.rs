//! Local, offline OCR for ocrrr.
//!
//! Ported from NovelDB's kpage OCR (`KpageOcr.kt` / `OnnxPageOcr.kt`) and generalised for
//! arbitrary images:
//! * [`page`]: text-page vs picture test and cutting a prose page into lines by rows of ink.
//! * [`paragraphs`]: joining wrapped lines back into paragraphs (and across pages).
//! * [`recognizer`]: the PaddleOCR-family CTC line recognizer, run with ONNX Runtime.
//! * [`detector`]: a DB text detector (PP-OCR det ONNX) for pages that are not plain prose.
//! * [`reader`]: puts it together: one image in, ordered lines and paragraphs out.
//!
//! This crate knows nothing about downloads: it takes model file paths and character lists.
//! `ocrrr-models` fetches those.

pub mod detector;
pub mod page;
pub mod paragraphs;
pub mod reader;
pub mod recognizer;

pub use detector::{DbDetector, DetectorOptions, TextBox};
pub use page::{bands, cut_lines, is_text_page, Line};
pub use paragraphs::{join, join_pages, page_text, PageText};
pub use reader::{LocalReader, PageResult, ReadOptions, ReadLine};
pub use recognizer::{CtcRecognizer, LineRecognizer, RecognizedLine};

/// Errors from the local engine.
#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    /// The model could not be loaded or run (bad file, wrong shape, runtime missing).
    #[error("OCR model error: {0}")]
    Model(String),
    /// The image could not be used.
    #[error("image error: {0}")]
    Image(String),
}

pub type Result<T> = std::result::Result<T, EngineError>;

/// The character list for a CTC model from a PaddleOCR `dict.txt` / `keys.txt`:
/// `["blank"] + lines + [" "]` (index 0 is the CTC blank, a space comes last).
pub fn characters_from_dict(text: &str) -> Vec<String> {
    let _ = text;
    todo!("characters_from_dict")
}

/// The character list from a Hugging Face `preprocessor_config.json` with a `character_list`
/// array (Qota-OCR style): used as is, with a trailing `" "` added if missing.
pub fn characters_from_preprocessor_config(json: &str) -> Result<Vec<String>> {
    let _ = json;
    todo!("characters_from_preprocessor_config")
}
