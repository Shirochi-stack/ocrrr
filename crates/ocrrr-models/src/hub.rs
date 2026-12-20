//! The model store: verified Hugging Face downloads with a `ready.json` cache.

use std::path::{Path, PathBuf};

use crate::{DetectorSpec, ModelSpec, Result};

/// Progress of one file download.
#[derive(Debug, Clone)]
pub struct DownloadProgress {
    /// `repo/path` of the file.
    pub file: String,
    pub done: u64,
    pub total: Option<u64>,
}

/// An installed recognizer: the `.onnx` file and its character list (`["blank"] + dict + [" "]`).
#[derive(Debug, Clone)]
pub struct InstalledRecognizer {
    pub spec: ModelSpec,
    pub model_path: PathBuf,
    pub characters: Vec<String>,
}

pub struct ModelStore {
    root: PathBuf,
}

impl ModelStore {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// `<data dir>/ocrrr/models` (honours the `OCRRR_MODELS_DIR` environment variable).
    pub fn default_root() -> PathBuf {
        todo!("ModelStore::default_root")
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// True when the model's `ready.json` exists and its files are present.
    pub fn is_installed(&self, key: &str) -> bool {
        let _ = key;
        todo!("ModelStore::is_installed")
    }

    /// Download (first use only, verified) and load the character list. For a custom spec the
    /// recognizer and character list are found in the repo listing; a GGUF-only repo is refused
    /// with a clear message ("... is a GGUF model; ocrrr runs ONNX CTC line recognizers ...").
    pub fn ensure_recognizer(&self, spec: &ModelSpec, progress: &dyn Fn(DownloadProgress)) -> Result<InstalledRecognizer> {
        let _ = (spec, progress);
        todo!("ModelStore::ensure_recognizer")
    }

    /// Download (first use only, verified) a detector and return the `.onnx` path.
    pub fn ensure_detector(&self, spec: &DetectorSpec, progress: &dyn Fn(DownloadProgress)) -> Result<PathBuf> {
        let _ = (spec, progress);
        todo!("ModelStore::ensure_detector")
    }

    /// Delete an installed model folder.
    pub fn remove(&self, key: &str) -> Result<()> {
        let _ = key;
        todo!("ModelStore::remove")
    }
}
