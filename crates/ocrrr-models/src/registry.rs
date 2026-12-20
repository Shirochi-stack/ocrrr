//! The local models on offer and Auto selection. Every repo and path listed here must exist on
//! Hugging Face (verified against the `?blobs=true` listing when this list was written).

use serde::{Deserialize, Serialize};

use crate::{Language, Result};

/// A CTC line recognizer on Hugging Face.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelSpec {
    /// Stable key, also the folder name in the model store ("ppocrv5-korean", "qota", "custom-...").
    pub key: String,
    /// UI label, e.g. "PP-OCRv5 Korean (13 MB)".
    pub label: String,
    pub repo: String,
    /// Path of the `.onnx` recognizer inside the repo.
    pub model: String,
    /// Path of a PaddleOCR dict.txt (one character per line), if the characters come from one.
    pub dict: Option<String>,
    /// Path of a `preprocessor_config.json` with `character_list`, if they come from that.
    pub characters: Option<String>,
    /// Languages this model reads.
    pub languages: Vec<Language>,
    /// Approximate download size in bytes (UI hint only).
    pub size_hint: u64,
}

/// A DB text detector on Hugging Face.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DetectorSpec {
    pub key: String,
    pub label: String,
    pub repo: String,
    pub model: String,
    pub size_hint: u64,
}

/// Key of the detector used by default.
pub const DEFAULT_DETECTOR: &str = "ppocrv5-det";

/// Every built-in local recognizer, in UI order.
pub fn local_models() -> &'static [ModelSpec] {
    todo!("local_models")
}

/// Built-in detectors (the default first).
pub fn detector_specs() -> &'static [DetectorSpec] {
    todo!("detector_specs")
}

/// The recognizer Auto uses for `language` (`Language::Auto` -> None: the caller detects first).
pub fn auto_model(language: Language) -> Option<&'static ModelSpec> {
    let _ = language;
    todo!("auto_model")
}

/// A custom model from a Hugging Face id: `owner/name` or `owner/name/folder`, optionally a full
/// `https://huggingface.co/...` URL. Only the repo/folder is parsed here; the files are found
/// from the listing at install time (`ModelStore::ensure_recognizer`). Malformed ids are refused.
pub fn resolve_custom(id: &str) -> Result<ModelSpec> {
    let _ = id;
    todo!("resolve_custom")
}
