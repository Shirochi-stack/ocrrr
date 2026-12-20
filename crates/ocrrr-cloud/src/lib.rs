//! Cloud and server vision models for OCR: a port of the provider half of the Python
//! `ocr_pipeline.py` (`ocr_image`, `_ocr_image_gemini`, `_ocr_image_openai_compatible`,
//! `_ocr_image_anthropic`, `_ocr_image_google_cloud`, SSE streaming, thinking parameters,
//! truncation detection, clean HTTP error messages) and of `model_options.py`.

use serde::{Deserialize, Serialize};

pub mod auth;
pub mod catalog;
pub mod http;
mod prompts;
pub mod providers;
mod syllables;
pub mod text;

pub use catalog::{cloud_models, is_cloud_model};
pub use prompts::{DEFAULT_VISION_OCR_PROMPT, DEFAULT_VISION_OCR_USER_PROMPT};
pub use providers::Endpoints;
pub use text::{
    annotation_to_html_blocks, html_escape, looks_like_pinyin_line, looks_like_romanization_line,
    plain_text_to_blocks,
};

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

fn lower_prefix(model: &str, prefix: &str) -> bool {
    model.trim().to_lowercase().starts_with(prefix)
}

/// Which provider serves `model` (with `base_url` overriding where the Python did: a custom
/// base URL sends everything except Google Cloud Vision to the OpenAI-compatible client).
pub fn provider_for(model: &str, base_url: &str) -> Provider {
    let has_base = !base_url.trim().is_empty();
    if model.trim() == GOOGLE_CLOUD_VISION_MODEL {
        Provider::GoogleCloudVision
    } else if !has_base && lower_prefix(model, "lmstudio/") {
        Provider::LmStudio
    } else if !has_base && lower_prefix(model, "ollama/") {
        Provider::Ollama
    } else if !has_base && lower_prefix(model, "gemini") {
        Provider::Gemini
    } else if !has_base && lower_prefix(model, "claude") {
        Provider::Anthropic
    } else {
        Provider::OpenAiCompatible
    }
}

/// `lmstudio/qwen2-vl-7b` -> `qwen2-vl-7b` (also `ollama/`); other ids are returned trimmed.
pub fn strip_local_prefix(model: &str) -> &str {
    let m = model.trim();
    for prefix in ["lmstudio/", "ollama/"] {
        if m.len() >= prefix.len()
            && m.is_char_boundary(prefix.len())
            && m[..prefix.len()].eq_ignore_ascii_case(prefix)
        {
            return &m[prefix.len()..];
        }
    }
    m
}

/// The OpenAI-compatible base URL used for `model` (custom `base_url` wins; otherwise the local
/// defaults for LM Studio / Ollama, xAI for `grok-*`, OpenAI for the rest).
pub fn openai_base_url(model: &str, base_url: &str) -> String {
    let b = base_url.trim();
    if !b.is_empty() {
        return b.trim_end_matches('/').to_string();
    }
    if lower_prefix(model, "lmstudio/") {
        LMSTUDIO_BASE_URL.into()
    } else if lower_prefix(model, "ollama/") {
        OLLAMA_BASE_URL.into()
    } else if lower_prefix(model, "grok") {
        providers::XAI_BASE_URL.into()
    } else {
        providers::OPENAI_BASE_URL.into()
    }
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
    /// "none" | "low" | "medium" | "high" | "xhigh".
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
    /// An HTTP error status. `message` is the complete, clean text, e.g.
    /// `Gemini API error 400: API key not valid` (it already names the provider).
    #[error("{message}")]
    Http {
        provider: String,
        status: u16,
        message: String,
    },
    #[error("{0}")]
    Other(String),
}

pub type Result<T> = std::result::Result<T, CloudError>;

/// OCR one PNG/JPEG/WebP/GIF image with `model`. `on_stream` receives streamed text as it arrives.
pub fn ocr_image(
    model: &str,
    image_bytes: &[u8],
    mime: &str,
    settings: &CloudSettings,
    on_stream: &dyn Fn(&str),
) -> Result<CloudOutput> {
    ocr_image_with(
        &Endpoints::default(),
        model,
        image_bytes,
        mime,
        settings,
        on_stream,
    )
}

/// [`ocr_image`] with explicit fixed endpoints (used by the tests to target a local mock server).
pub fn ocr_image_with(
    endpoints: &Endpoints,
    model: &str,
    image_bytes: &[u8],
    mime: &str,
    settings: &CloudSettings,
    on_stream: &dyn Fn(&str),
) -> Result<CloudOutput> {
    let model = model.trim();
    let base_url = settings.base_url.trim();
    let api_key = settings.api_key.trim();
    let provider = provider_for(model, base_url);
    let mime = if mime.is_empty() { "image/png" } else { mime };

    match provider {
        Provider::GoogleCloudVision => {
            let creds = settings.credentials_path.trim();
            if creds.is_empty() && api_key.is_empty() {
                return Err(CloudError::Other(
                    "Google Cloud Vision needs an API key or a service-account JSON file".into(),
                ));
            }
            providers::ocr_google_cloud(endpoints, api_key, creds, image_bytes, settings)
        }
        Provider::LmStudio | Provider::Ollama => {
            let key = if api_key.is_empty() {
                if provider == Provider::LmStudio {
                    "lmstudio"
                } else {
                    "ollama"
                }
            } else {
                api_key
            };
            let url = openai_base_url(model, base_url);
            providers::ocr_openai_compatible(
                &url,
                key,
                strip_local_prefix(model),
                image_bytes,
                mime,
                settings,
                on_stream,
            )
        }
        Provider::Gemini | Provider::Anthropic | Provider::OpenAiCompatible => {
            if api_key.is_empty() && needs_api_key(model, base_url) {
                return Err(CloudError::Other(format!(
                    "API key is required for model '{model}'"
                )));
            }
            match provider {
                Provider::Gemini => providers::ocr_gemini(
                    endpoints,
                    api_key,
                    model,
                    image_bytes,
                    mime,
                    settings,
                    on_stream,
                ),
                Provider::Anthropic => providers::ocr_anthropic(
                    endpoints,
                    api_key,
                    model,
                    image_bytes,
                    mime,
                    settings,
                    on_stream,
                ),
                _ => {
                    let url = openai_base_url(model, base_url);
                    providers::ocr_openai_compatible(
                        &url,
                        api_key,
                        strip_local_prefix(model),
                        image_bytes,
                        mime,
                        settings,
                        on_stream,
                    )
                }
            }
        }
    }
}

fn is_local_url(url: &str) -> bool {
    let u = url.trim().to_lowercase();
    let rest = u.split_once("://").map(|(_, r)| r).unwrap_or(&u);
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = host.rsplit_once('@').map(|(_, h)| h).unwrap_or(host);
    let host = if let Some(stripped) = host.strip_prefix('[') {
        stripped.split(']').next().unwrap_or("")
    } else {
        host.split(':').next().unwrap_or("")
    };
    host == "localhost"
        || host.ends_with(".localhost")
        || host == "::1"
        || host == "0.0.0.0"
        || host.starts_with("127.")
        || host.starts_with("10.")
        || host.starts_with("192.168.")
        || host
            .split('.')
            .collect::<Vec<_>>()
            .as_slice()
            .windows(2)
            .next()
            .is_some_and(|w| {
                w[0] == "172" && w[1].parse::<u8>().is_ok_and(|n| (16..=31).contains(&n))
            })
}

/// True when an API key (or, for Cloud Vision, a key / service-account file) must be supplied for
/// `model`. False for LM Studio and Ollama models and for custom base URLs on a local/private host.
///
/// Note the polarity: the original doc comment said "true when no key is needed"; the function
/// name wins here. See [`no_api_key_needed`] for the inverse.
pub fn needs_api_key(model: &str, base_url: &str) -> bool {
    let has_base = !base_url.trim().is_empty();
    if lower_prefix(model, "lmstudio/") || lower_prefix(model, "ollama/") {
        return false;
    }
    !(has_base && is_local_url(base_url))
}

/// Inverse of [`needs_api_key`].
pub fn no_api_key_needed(model: &str, base_url: &str) -> bool {
    !needs_api_key(model, base_url)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompts_match_python() {
        assert!(DEFAULT_VISION_OCR_PROMPT
            .starts_with("Extract only the readable text that is physically present"));
        assert!(DEFAULT_VISION_OCR_PROMPT
            .ends_with("unrelated content that is not visible in the image."));
        assert!(DEFAULT_VISION_OCR_USER_PROMPT.starts_with("OCR this image/chunk."));
        assert!(
            DEFAULT_VISION_OCR_USER_PROMPT.ends_with("Do not translate or add any unrelated text.")
        );
        assert!(!DEFAULT_VISION_OCR_PROMPT.contains("TODO"));
    }

    #[test]
    fn routing() {
        use Provider::*;
        assert_eq!(provider_for("google-cloud-vision", ""), GoogleCloudVision);
        assert_eq!(
            provider_for("google-cloud-vision", "http://x"),
            GoogleCloudVision
        );
        assert_eq!(provider_for("lmstudio/qwen2-vl-7b", ""), LmStudio);
        assert_eq!(provider_for("LMStudio/x", ""), LmStudio);
        assert_eq!(provider_for("ollama/llava", ""), Ollama);
        assert_eq!(provider_for("gemini-2.5-flash", ""), Gemini);
        assert_eq!(provider_for("claude-sonnet-4-6", ""), Anthropic);
        assert_eq!(provider_for("gpt-5", ""), OpenAiCompatible);
        assert_eq!(provider_for("grok-4.3", ""), OpenAiCompatible);
        assert_eq!(
            provider_for("gemini-2.5-flash", "https://openrouter.ai/api/v1"),
            OpenAiCompatible
        );
        assert_eq!(
            provider_for("claude-opus-4-7", "http://proxy/v1"),
            OpenAiCompatible
        );
        assert_eq!(
            provider_for("ollama/llava", "http://box:11434/v1"),
            OpenAiCompatible
        );
    }

    #[test]
    fn base_urls_and_prefixes() {
        assert_eq!(openai_base_url("lmstudio/default", ""), LMSTUDIO_BASE_URL);
        assert_eq!(openai_base_url("ollama/llava", ""), OLLAMA_BASE_URL);
        assert_eq!(openai_base_url("grok-4.3", ""), "https://api.x.ai/v1");
        assert_eq!(openai_base_url("gpt-5", ""), "https://api.openai.com/v1");
        assert_eq!(
            openai_base_url("gpt-5", " http://h:1/v1/ "),
            "http://h:1/v1"
        );
        assert_eq!(strip_local_prefix("lmstudio/qwen2-vl-7b"), "qwen2-vl-7b");
        assert_eq!(
            strip_local_prefix("ollama/llama3.2-vision"),
            "llama3.2-vision"
        );
        assert_eq!(strip_local_prefix("gpt-5"), "gpt-5");
        assert_eq!(strip_local_prefix("é"), "é");
    }

    #[test]
    fn api_key_rules() {
        assert!(needs_api_key("gpt-5", ""));
        assert!(needs_api_key("gemini-2.5-pro", ""));
        assert!(needs_api_key("google-cloud-vision", ""));
        assert!(!needs_api_key("lmstudio/default", ""));
        assert!(!needs_api_key("ollama/llava", ""));
        assert!(!needs_api_key("my-model", "http://localhost:8080/v1"));
        assert!(!needs_api_key("my-model", "http://192.168.1.5:8000/v1"));
        assert!(!needs_api_key("my-model", "http://172.20.0.2/v1"));
        assert!(needs_api_key("my-model", "http://172.40.0.2/v1"));
        assert!(needs_api_key("my-model", "https://api.example.com/v1"));
        assert!(no_api_key_needed("ollama/llava", ""));
    }

    #[test]
    fn missing_key_errors_before_any_request() {
        let e = ocr_image(
            "gpt-5",
            b"x",
            "image/png",
            &CloudSettings::default(),
            &|_| {},
        )
        .unwrap_err();
        assert_eq!(e.to_string(), "API key is required for model 'gpt-5'");
        let e = ocr_image(
            "google-cloud-vision",
            b"x",
            "image/png",
            &CloudSettings::default(),
            &|_| {},
        )
        .unwrap_err();
        assert!(e.to_string().contains("API key"));
    }
}
