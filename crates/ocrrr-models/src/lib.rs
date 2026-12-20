//! Local OCR models: which ones exist, which one "Auto" picks for a language, and verified
//! first-use downloads from Hugging Face (port of `OnnxPageOcr.kt`'s download half).
//!
//! Downloads: the file list comes from
//! `https://huggingface.co/api/models/{repo}/revision/main?blobs=true`; each file's size and
//! sha256 (LFS) are checked; a `ready.json` in the model folder records the listing of a finished
//! install so later runs work offline.

pub mod hub;
pub mod language;
pub mod registry;

pub use hub::{
    custom_files, parse_hf_listing, set_default_root, DownloadProgress, FileInfo, Http,
    HttpResponse, InstalledRecognizer, Listing, ModelStore, UreqHttp, DEFAULT_HF_ENDPOINT,
};
pub use language::{detect_script_language, Language};
pub use registry::{
    auto_model, auto_model_key, detector_by_key, detector_specs, local_models, model_by_key,
    resolve_custom, DetectorSpec, ModelSpec, DEFAULT_DETECTOR, DEFAULT_INPUT_HEIGHT,
};

#[derive(Debug, thiserror::Error)]
pub enum ModelError {
    /// The model cannot be used here (bad custom id, GGUF, missing files, not found).
    #[error("{0}")]
    Unavailable(String),
    /// Network / HTTP problem.
    #[error("download failed: {0}")]
    Download(String),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, ModelError>;
