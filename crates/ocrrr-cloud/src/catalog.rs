//! The cloud model catalog (port of `model_options.py`, plus `google-cloud-vision`).

use crate::GOOGLE_CLOUD_VISION_MODEL;

static CLOUD_MODELS: &[&str] = &[
    GOOGLE_CLOUD_VISION_MODEL,
    "gpt-5.5",
    "gpt-5.4",
    "gpt-5.4-pro",
    "gpt-5.3-chat-latest",
    "gpt-5.3-codex",
    "gpt-5.3-codex-spark",
    "gpt-5.2",
    "gpt-5.2-pro",
    "gpt-5.2-chat-latest",
    "gpt-5-mini",
    "gpt-5",
    "gpt-5-nano",
    "gpt-5-chat-latest",
    "gpt-5-codex",
    "gpt-5-pro",
    "gpt-5-pro-2025-10-06",
    "gpt-4.1-nano",
    "gpt-4o-mini",
    "o3",
    "gemini-3.1-pro-preview",
    "gemini-3.1-flash-lite",
    "gemini-3-flash-preview",
    "gemini-2.5-flash",
    "gemini-2.5-flash-lite",
    "gemini-2.5-pro",
    "gemini-2.0-flash",
    "gemini-2.0-flash-lite",
    "claude-opus-4-7",
    "claude-opus-4-6",
    "claude-opus-4-5-20251101",
    "claude-opus-4-1-20250805",
    "claude-opus-4-20250514",
    "claude-sonnet-4-6",
    "claude-sonnet-4-5",
    "claude-sonnet-4-20250514",
    "claude-haiku-4-5-20251001",
    "claude-3-haiku-20240307",
    "grok-4.3",
    "grok-4.20-beta-0309-reasoning",
    "grok-4.20-beta-0309-non-reasoning",
    "grok-4.20-multi-agent-beta-0309",
    "grok-4.20-multi-agent-experimental-beta-0304",
    "grok-4-1-fast-reasoning",
    "grok-4-1-fast-non-reasoning",
    "grok-4-0709",
    "grok-4-fast",
    "grok-4-fast-reasoning",
    "grok-4-fast-non-reasoning",
    "grok-4-fast-reasoning-latest",
    "grok-3",
    "grok-3-mini",
    "lmstudio/default",
    "lmstudio/qwen2-vl-7b",
    "lmstudio/llama-3.2-vision-11b",
    "lmstudio/phi-3-vision",
    "lmstudio/minicpm-v-2.6",
    "lmstudio/internvl2-8b",
    "ollama/llama3.2-vision",
    "ollama/llava",
    "ollama/minicpm-v",
    "ollama/qwen2-vl",
    "ollama/internvl2",
    "ollama/granite3.2-vision",
];

/// Every cloud/server model id offered in the model dropdown, in order.
pub fn cloud_models() -> &'static [&'static str] {
    CLOUD_MODELS
}

/// True for ids served by a cloud/server provider (catalog entries and recognisable prefixes such
/// as `gpt-`, `gemini`, `claude`, `grok-`, `o3`, `lmstudio/`, `ollama/`, `google-cloud-vision`).
pub fn is_cloud_model(model: &str) -> bool {
    let m = model.trim();
    if CLOUD_MODELS.contains(&m) {
        return true;
    }
    let l = m.to_lowercase();
    const PREFIXES: &[&str] = &[
        "gpt-",
        "gemini",
        "claude",
        "grok-",
        "lmstudio/",
        "ollama/",
        "openrouter/",
        "chatgpt-",
    ];
    if PREFIXES.iter().any(|p| l.starts_with(p)) {
        return true;
    }
    // OpenAI reasoning families: o1, o3, o4-mini, ...
    let mut chars = l.chars();
    matches!(chars.next(), Some('o'))
        && matches!(chars.next(), Some('1'..='9'))
        && matches!(chars.next(), None | Some('-'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_order_and_contents() {
        let m = cloud_models();
        assert_eq!(m[0], "google-cloud-vision");
        assert_eq!(m[1], "gpt-5.5");
        assert_eq!(*m.last().unwrap(), "ollama/granite3.2-vision");
        assert!(m.contains(&"gemini-3.1-flash-lite"));
        assert_eq!(m.len(), 64);
        let mut sorted: Vec<_> = m.to_vec();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), m.len(), "duplicate ids");
    }

    #[test]
    fn recognises_cloud_models() {
        for m in cloud_models() {
            assert!(is_cloud_model(m), "{m}");
        }
        for m in [
            "gpt-6",
            "gemini-9-pro",
            "claude-opus-9",
            "grok-5",
            "o3",
            "o4-mini",
            "lmstudio/x",
            "ollama/y",
            "openrouter/foo",
        ] {
            assert!(is_cloud_model(m), "{m}");
        }
        for m in ["Auto", "paddleocr-latin", "", "ocean", "o"] {
            assert!(!is_cloud_model(m), "{m}");
        }
    }
}
