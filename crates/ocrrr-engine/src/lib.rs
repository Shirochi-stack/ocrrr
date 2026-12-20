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
mod runtime;

pub use detector::{DbDetector, DetectorOptions, TextBox};
pub use page::{bands, cut_lines, is_text_page, Line};
pub use paragraphs::{join, join_pages, page_text, PageText};
pub use reader::{LocalReader, PageResult, ReadLine, ReadOptions};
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

impl From<ort::Error> for EngineError {
    fn from(e: ort::Error) -> Self {
        EngineError::Model(e.to_string())
    }
}

/// Point the engine at an ONNX Runtime shared library (`libonnxruntime.so` /
/// `onnxruntime.dll` / `libonnxruntime.dylib`) and start the runtime.
///
/// * Desktop targets with prebuilt binaries (Windows, Linux, macOS arm64) link ONNX Runtime in:
///   this is a no-op there and `dylib` is ignored.
/// * Android, iOS and Intel macOS load the library at run time. `dylib = None` uses the
///   `ORT_DYLIB_PATH` environment variable, else the platform default (`libonnxruntime.so` on
///   Android, found in the app's native library directory when the onnxruntime-android AAR is
///   packaged).
///
/// Call once before the first model is loaded. Calling again after success is a no-op. If it is
/// never called, the first model load starts the runtime with the defaults.
pub fn init_runtime(dylib: Option<&std::path::Path>) -> Result<()> {
    runtime::init(dylib)
}

/// The character list for a CTC model from a PaddleOCR `dict.txt` / `keys.txt`:
/// `["blank"] + lines + [" "]` (index 0 is the CTC blank, a space comes last).
pub fn characters_from_dict(text: &str) -> Vec<String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut out = vec!["blank".to_string()];
    out.extend(
        text.lines()
            .map(|l| l.trim_end_matches(['\r', '\n']).to_string()),
    );
    out.push(" ".to_string());
    out
}

/// The character list from a Hugging Face `preprocessor_config.json` with a `character_list`
/// array (Qota-OCR style): used as is, with a trailing `" "` added if missing.
pub fn characters_from_preprocessor_config(json: &str) -> Result<Vec<String>> {
    let value: serde_json::Value = serde_json::from_str(json).map_err(|e| {
        EngineError::Model(format!("preprocessor_config.json is not valid JSON: {e}"))
    })?;
    let mut list: Vec<String> = value
        .get("character_list")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    if list.len() < 3 {
        return Err(EngineError::Model("the model has no character list".into()));
    }
    if list.last().map(String::as_str) != Some(" ") {
        list.push(" ".to_string());
    }
    Ok(list)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dict_gets_blank_and_space() {
        let c = characters_from_dict("a\r\nb\n \nc\n");
        assert_eq!(c, vec!["blank", "a", "b", " ", "c", " "]);
    }

    #[test]
    fn preprocessor_config_list() {
        let c =
            characters_from_preprocessor_config(r#"{"character_list":["blank","a","b"]}"#).unwrap();
        assert_eq!(c, vec!["blank", "a", "b", " "]);
        let c =
            characters_from_preprocessor_config(r#"{"character_list":["blank","a"," "]}"#).unwrap();
        assert_eq!(c.len(), 3);
        assert!(characters_from_preprocessor_config(r#"{"x":1}"#).is_err());
        assert!(characters_from_preprocessor_config("nope").is_err());
    }
}
