//! The local engine for a job: resolves [`ModelChoice`] + [`Language`] to a loaded
//! `ocrrr_engine::LocalReader`, installing models on first use, and detects the language when it
//! is Auto (sample lines read by probe recognizers; the best mean score wins, refined by
//! `ocrrr_models::detect_script_language`, e.g. kana -> Japanese).

use image::RgbImage;

use ocrrr_engine::PageResult;
use ocrrr_models::{Language, ModelStore};

use crate::config::ModelChoice;
use crate::job::Event;

/// Loaded local readers, cached by model key; cheap to share between threads (`Send + Sync`).
pub struct LocalOcr {
    _private: (),
}

impl LocalOcr {
    pub fn new(store: ModelStore, use_detector: bool) -> Self {
        let _ = (store, use_detector);
        todo!("LocalOcr::new")
    }

    /// The language of `image` (for `Language::Auto`), installing probe models if needed.
    pub fn detect_language(&self, image: &RgbImage, events: &(dyn Fn(Event) + Sync)) -> anyhow::Result<Language> {
        let _ = (image, events);
        todo!("LocalOcr::detect_language")
    }

    /// Read one image with `choice` (must not be `Cloud`) for `language`.
    pub fn read(&self, image: &RgbImage, choice: &ModelChoice, language: Language, events: &(dyn Fn(Event) + Sync)) -> anyhow::Result<PageResult> {
        let _ = (image, choice, language, events);
        todo!("LocalOcr::read")
    }
}
