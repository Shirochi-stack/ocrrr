//! Cloud and server vision models for OCR: a port of the provider half of the Python
//! `ocr_pipeline.py` (`ocr_image`, `_ocr_image_gemini`, `_ocr_image_openai_compatible`,
//! `_ocr_image_anthropic`, `_ocr_image_google_cloud`, SSE streaming, thinking parameters,
//! truncation detection, clean HTTP error messages) and of `model_options.py`.

use serde::{Deserialize, Serialize};

pub mod catalog;
pub mod providers;

pub use catalog::{cloud_models, is_cloud_model};

pub const DEFAULT_VISION_OCR_PROMPT: &str = "TODO: copy DEFAULT_VISION_OCR_PROMPT from ocr_pipeline.py";
pub const DEFAULT_VISION_OCR_USER_PROMPT: &str = "TODO: copy DEFAULT_VISION_OCR_USER_PROMPT from ocr_pipeline.py";
pub const GOOGLE_CLOUD_VISION_MODEL: &str = "google-cloud-vision";
pub const LMSTUDIO_BASE_URL: &str = "http://localhost:1234/v1";
pub const OLLAMA_BASE_URL: &str = "http://localhost:11434/v1";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Provider {
    GoogleCloudVision,
    Gemini,
    /// OpenAI and any OpenAI-compatible endpoint (custom base URL, OpenRouter, Grok/xAI ...).
    OpenAiCompatible,
    Anthropic,
    LmStudio,
    Ollama,
}

/// Which provider serves `model` (with `base_url` overriding where the Python did).
pub fn provider_for(model: &str, base_url: &str) -> Provider {
    let _ = (model, base_url);
    todo!("provider_for")
}

/// Request settings shared by every provider (the Python `PipelineConfig` API fields).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct CloudSettings {
    pub api_key: String,
    /// Google Cloud service-account JSON path (Cloud Vision).
    pub credentials_path: String,
    pub base_url: String,
    pub temperature: f32,
    pub max_output_tokens: u32,
    pub streaming: bool,
    pub send_thinking_parameters: bool,
    /// "minimal" | "low" | "medium" | "high".
    pub gemini_thinking_level: String,
    /// "none" | "low" | "medium" | "high".
    pub openai_thinking_effort: String,
    pub system_prompt: String,
    pub user_prompt: String,
    pub timeout_seconds: u64,
}

impl Default for CloudSettings {
    fn default() -> Self {
        Self {
            api_key: String::new(),
            credentials_path: String::new(),
            base_url: String::new(),
            temperature: 0.0,
            max_output_tokens: 8192,
            streaming: true,
            send_thinking_parameters: false,
            gemini_thinking_level: "minimal".into(),
            openai_thinking_effort: "none".into(),
            system_prompt: DEFAULT_VISION_OCR_PROMPT.into(),
            user_prompt: DEFAULT_VISION_OCR_USER_PROMPT.into(),
            timeout_seconds: 300,
        }
    }
}

/// What a model returned for one image.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CloudOutput {
    /// HTML paragraph blocks (`<p>...</p>` etc.), as the Python produced them.
    pub blocks: Vec<String>,
    /// The response hit the output-token cap.
    pub truncated: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum CloudError {
    #[error("{provider}: {message}")]
    Http { provider: String, status: u16, message: String },
    #[error("{0}")]
    Other(String),
}

pub type Result<T> = std::result::Result<T, CloudError>;

/// OCR one PNG/JPEG image with `model`. `on_stream` receives streamed text as it arrives.
pub fn ocr_image(model: &str, image_bytes: &[u8], mime: &str, settings: &CloudSettings, on_stream: &dyn Fn(&str)) -> Result<CloudOutput> {
    let _ = (model, image_bytes, mime, settings, on_stream);
    todo!("ocr_image")
}

/// True when `model` needs no API key (LM Studio, Ollama, custom local base URL).
pub fn needs_api_key(model: &str, base_url: &str) -> bool {
    let _ = (model, base_url);
    todo!("needs_api_key")
}
