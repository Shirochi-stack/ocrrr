//! Pipeline settings (port of the Python `PipelineConfig`) and the model choice.

use serde::{Deserialize, Serialize};

use ocrrr_cloud::CloudSettings;
use ocrrr_models::Language;

/// What reads the images.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(tag = "kind", content = "id", rename_all = "kebab-case")]
pub enum ModelChoice {
    /// Pick a local model from the source language (detected when the language is Auto);
    /// installed on first use.
    #[default]
    Auto,
    /// A built-in local model by key (`ocrrr_models::local_models()`).
    Local(String),
    /// A custom Hugging Face repo id (`owner/name[/folder]`) holding an ONNX CTC recognizer.
    Custom(String),
    /// A cloud / server LLM model id (`ocrrr_cloud::cloud_models()` or any provider id).
    Cloud(String),
}

impl ModelChoice {
    /// Parse a CLI / config string: "auto"; a local model key; "hf:owner/name" or
    /// "custom:owner/name" (also a bare `https://huggingface.co/...` URL); anything else is a
    /// cloud model id.
    pub fn parse(s: &str) -> ModelChoice {
        Self::parse_with(s, |key| {
            ocrrr_models::local_models().iter().any(|m| m.key == key)
        })
    }

    /// [`ModelChoice::parse`] with an explicit "is this a built-in local model key" test
    /// (so the logic can be used and tested without the model registry).
    pub fn parse_with(s: &str, is_local_key: impl Fn(&str) -> bool) -> ModelChoice {
        let s = s.trim();
        let lower = s.to_ascii_lowercase();
        if s.is_empty() || lower == "auto" {
            return ModelChoice::Auto;
        }
        for prefix in ["hf:", "custom:"] {
            if lower.starts_with(prefix) {
                return ModelChoice::Custom(s[prefix.len()..].trim().to_string());
            }
        }
        if let Some(rest) = lower.strip_prefix("local:") {
            let _ = rest;
            return ModelChoice::Local(s["local:".len()..].trim().to_string());
        }
        if lower.starts_with("https://huggingface.co/")
            || lower.starts_with("http://huggingface.co/")
        {
            return ModelChoice::Custom(s.to_string());
        }
        if is_local_key(s) {
            return ModelChoice::Local(s.to_string());
        }
        ModelChoice::Cloud(s.to_string())
    }

    /// The inverse of [`ModelChoice::parse`].
    pub fn to_arg(&self) -> String {
        match self {
            ModelChoice::Auto => "auto".to_string(),
            ModelChoice::Local(key) => key.clone(),
            ModelChoice::Custom(id) => {
                if id.starts_with("http://") || id.starts_with("https://") {
                    id.clone()
                } else {
                    format!("hf:{id}")
                }
            }
            ModelChoice::Cloud(id) => id.clone(),
        }
    }
    pub fn is_local(&self) -> bool {
        !matches!(self, ModelChoice::Cloud(_))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum OutputFormat {
    #[default]
    Html,
    Txt,
    Md,
    Json,
}

impl OutputFormat {
    pub fn extension(self) -> &'static str {
        match self {
            OutputFormat::Html => "html",
            OutputFormat::Txt => "txt",
            OutputFormat::Md => "md",
            OutputFormat::Json => "json",
        }
    }
}

/// All tunable pipeline settings. Defaults match the Python version, except that the model now
/// defaults to [`ModelChoice::Auto`] (local, offline).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PipelineConfig {
    pub model: ModelChoice,
    pub language: Language,
    /// Local engine: use the text detector for non-prose pages (downloads it on first use).
    pub use_detector: bool,

    // Image splitting
    pub smart_line_chunking: bool,
    pub target_chunk_height: u32,
    pub min_chunk_height: u32,
    pub max_foreground_ratio: f32,
    pub min_gap_rows: u32,
    pub cut_padding_rows: u32,
    pub min_ocr_foreground_pixels: u32,
    pub min_ocr_foreground_ratio: f32,
    pub overlap_percent: f32,
    pub min_overlap_pixels: u32,

    // Deduplication
    pub sim_threshold: f32,
    pub min_dedupe_length: usize,
    pub enable_dedupe: bool,

    // Concurrency
    pub max_workers: usize,
    pub api_call_delay_seconds: f32,

    // Cloud request settings (API key, prompts, temperature, streaming, thinking ...)
    pub cloud: CloudSettings,

    // Output / post-processing
    pub cleanup: bool,
    pub flatten_to_white_background: bool,
    pub skip_pinyin_lines: bool,
    pub skip_romanization_lines: bool,
    pub max_chunk_bytes: u64,
    pub use_existing_chunks: bool,
    pub output_format: OutputFormat,
    pub resume_processing: bool,
    pub dry_run: bool,
    pub truncation_retries: u32,
    pub export_epub: bool,
    pub cleanup_rules: Vec<crate::output::CleanupRule>,
    /// Write per-chunk debug text and images under `debug_chunks/`.
    pub debug_chunks: bool,
}

impl Default for PipelineConfig {
    fn default() -> Self {
        Self {
            model: ModelChoice::Auto,
            language: Language::Auto,
            use_detector: true,
            smart_line_chunking: true,
            target_chunk_height: 1200,
            min_chunk_height: 600,
            max_foreground_ratio: 0.01,
            min_gap_rows: 12,
            cut_padding_rows: 4,
            min_ocr_foreground_pixels: 24,
            min_ocr_foreground_ratio: 0.0002,
            overlap_percent: 3.0,
            min_overlap_pixels: 80,
            sim_threshold: 0.85,
            min_dedupe_length: 30,
            enable_dedupe: false,
            max_workers: 4,
            api_call_delay_seconds: 2.0,
            cloud: CloudSettings::default(),
            cleanup: true,
            flatten_to_white_background: true,
            skip_pinyin_lines: false,
            skip_romanization_lines: false,
            max_chunk_bytes: 10 * 1024 * 1024,
            use_existing_chunks: false,
            output_format: OutputFormat::Html,
            resume_processing: true,
            dry_run: false,
            truncation_retries: 2,
            export_epub: false,
            cleanup_rules: Vec::new(),
            debug_chunks: false,
        }
    }
}

/// Folder names under the output directory (as in the Python version).
pub const CHUNKS_DIR_NAME: &str = "OCR Chunks";
pub const RESULTS_DIR_NAME: &str = "OCR Results";
pub const IMAGE_EXTS: &[&str] = &["png", "jpg", "jpeg", "webp", "gif", "bmp"];

#[cfg(test)]
mod tests {
    use super::*;

    fn known(k: &str) -> bool {
        matches!(k, "ppocrv5-korean" | "qota" | "ppocrv5-chinese")
    }

    #[test]
    fn parse_choices() {
        let p = |s: &str| ModelChoice::parse_with(s, known);
        assert_eq!(p(""), ModelChoice::Auto);
        assert_eq!(p("  AUTO "), ModelChoice::Auto);
        assert_eq!(p("qota"), ModelChoice::Local("qota".into()));
        assert_eq!(p("local:whatever"), ModelChoice::Local("whatever".into()));
        assert_eq!(p("hf:owner/name"), ModelChoice::Custom("owner/name".into()));
        assert_eq!(
            p("custom:owner/name/folder"),
            ModelChoice::Custom("owner/name/folder".into())
        );
        assert_eq!(
            p("https://huggingface.co/owner/name"),
            ModelChoice::Custom("https://huggingface.co/owner/name".into())
        );
        assert_eq!(
            p("gemini-3.1-flash-lite"),
            ModelChoice::Cloud("gemini-3.1-flash-lite".into())
        );
        assert_eq!(p("ollama/llava"), ModelChoice::Cloud("ollama/llava".into()));
    }

    #[test]
    fn to_arg_round_trips() {
        for c in [
            ModelChoice::Auto,
            ModelChoice::Local("qota".into()),
            ModelChoice::Custom("owner/name".into()),
            ModelChoice::Custom("https://huggingface.co/o/n".into()),
            ModelChoice::Cloud("gpt-5".into()),
        ] {
            assert_eq!(ModelChoice::parse_with(&c.to_arg(), known), c);
        }
        assert!(ModelChoice::Auto.is_local() && !ModelChoice::Cloud("x".into()).is_local());
    }

    #[test]
    fn config_serde_defaults() {
        let c: PipelineConfig = serde_json::from_str("{}").unwrap();
        assert_eq!(c.target_chunk_height, 1200);
        assert_eq!(c.model, ModelChoice::Auto);
        let json = serde_json::to_string(&PipelineConfig::default()).unwrap();
        let back: PipelineConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(back.max_workers, 4);
        assert_eq!(back.output_format, OutputFormat::Html);
    }
}
