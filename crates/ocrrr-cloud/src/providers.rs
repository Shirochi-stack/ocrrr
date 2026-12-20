//! Provider implementations (Gemini, OpenAI-compatible, Anthropic, Google Cloud Vision,
//! LM Studio / Ollama via the OpenAI-compatible API): payload builders, response extractors,
//! streaming and the retry fallbacks of the Python implementation.

use crate::http::{self, error_from, Response};
use crate::text::{annotation_to_html_blocks, plain_text_to_blocks};
use crate::{CloudError, CloudOutput, CloudSettings, Result};
use base64::Engine;
use serde_json::{json, Map, Value};

pub const OPENAI_BASE_URL: &str = "https://api.openai.com/v1";
pub const XAI_BASE_URL: &str = "https://api.x.ai/v1";
pub const GEMINI_BASE_URL: &str = "https://generativelanguage.googleapis.com/v1beta";
pub const ANTHROPIC_URL: &str = "https://api.anthropic.com/v1/messages";
pub const VISION_URL: &str = "https://vision.googleapis.com/v1/images:annotate";
pub const VISION_SCOPE: &str = "https://www.googleapis.com/auth/cloud-platform";
pub const DEFAULT_TOKEN_URI: &str = "https://oauth2.googleapis.com/token";

/// Fixed (non-OpenAI-compatible) endpoints. Overridable so tests can point at a local mock.
#[derive(Debug, Clone)]
pub struct Endpoints {
    /// `.../v1beta` (the model path and method are appended).
    pub gemini_base: String,
    pub anthropic_url: String,
    pub vision_url: String,
}

impl Default for Endpoints {
    fn default() -> Self {
        Self {
            gemini_base: GEMINI_BASE_URL.into(),
            anthropic_url: ANTHROPIC_URL.into(),
            vision_url: VISION_URL.into(),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Settings normalisation

fn normalize_choice(value: &str, allowed: &[&str], default: &str) -> String {
    let v = value.trim().to_lowercase();
    let v = if v.is_empty() { default.to_string() } else { v };
    if allowed.contains(&v.as_str()) {
        v
    } else {
        default.to_string()
    }
}

/// The snapshot of request settings the Python `_locked_request_settings` produced.
#[derive(Debug, Clone, PartialEq)]
pub struct RequestParams {
    pub temperature: f64,
    pub max_tokens: u32,
    pub streaming: bool,
    pub thinking: bool,
    pub gemini_level: String,
    pub openai_effort: String,
}

impl RequestParams {
    pub fn from_settings(s: &CloudSettings) -> Self {
        Self {
            temperature: (f64::from(s.temperature) * 1e4).round() / 1e4,
            max_tokens: s.max_output_tokens.max(1),
            streaming: s.streaming,
            thinking: s.send_thinking_parameters,
            gemini_level: normalize_choice(
                &s.gemini_thinking_level,
                &["minimal", "low", "medium", "high"],
                "minimal",
            ),
            openai_effort: normalize_choice(
                &s.openai_thinking_effort,
                &["none", "low", "medium", "high", "xhigh"],
                "none",
            ),
        }
    }
}

fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// `data:<mime>;base64,<...>`
pub fn image_data_url(bytes: &[u8], mime: &str) -> String {
    format!("data:{mime};base64,{}", b64(bytes))
}

// ---------------------------------------------------------------------------------------------
// OpenAI-compatible

pub fn is_openrouter_style(model: &str, base_url: &str) -> bool {
    base_url.to_lowercase().contains("openrouter")
        || model.to_lowercase().starts_with("openrouter/")
}

/// Add reasoning parameters (port of `_apply_openai_thinking`).
pub fn apply_openai_thinking(payload: &mut Value, model: &str, base_url: &str, effort: &str) {
    let effort = normalize_choice(effort, &["none", "low", "medium", "high", "xhigh"], "none");
    if is_openrouter_style(model, base_url) || effort == "none" || effort == "xhigh" {
        payload["reasoning"] = json!({"enabled": true, "exclude": true, "effort": effort});
    } else {
        payload["reasoning_effort"] = json!(effort);
    }
}

/// Chat-completions payload. `model` must already have any `lmstudio/` / `ollama/` prefix removed.
pub fn openai_payload(
    model: &str,
    base_url: &str,
    image: &[u8],
    mime: &str,
    s: &CloudSettings,
) -> Value {
    let p = RequestParams::from_settings(s);
    let mut payload = json!({
        "model": model,
        "temperature": p.temperature,
        "max_tokens": p.max_tokens,
        "messages": [
            {"role": "system", "content": s.system_prompt},
            {"role": "user", "content": [
                {"type": "text", "text": s.user_prompt},
                {"type": "image_url", "image_url": {"url": image_data_url(image, mime)}},
            ]},
        ],
    });
    if p.streaming {
        payload["stream"] = json!(true);
    }
    if p.thinking {
        apply_openai_thinking(&mut payload, model, base_url, &p.openai_effort);
    }
    payload
}

/// Text + truncated flag of a non-streaming chat-completions response.
pub fn extract_openai_text(result: &Value) -> (String, bool) {
    let Some(choice) = result
        .get("choices")
        .and_then(Value::as_array)
        .and_then(|c| c.first())
    else {
        return (String::new(), false);
    };
    let truncated = choice.get("finish_reason").and_then(Value::as_str) == Some("length");
    let content = choice.get("message").and_then(|m| m.get("content"));
    let text = match content {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(|i| i.get("text").and_then(Value::as_str))
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    };
    (text, truncated)
}

/// Fold one streamed chat-completions chunk into `parts`; returns true when the chunk reports
/// `finish_reason == "length"`.
fn openai_stream_chunk(chunk: &Value, on_stream: &dyn Fn(&str), parts: &mut Vec<String>) -> bool {
    let mut truncated = false;
    for choice in chunk
        .get("choices")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        match choice.get("delta").and_then(|d| d.get("content")) {
            Some(Value::String(s)) => {
                if !s.is_empty() {
                    on_stream(s);
                }
                parts.push(s.clone());
            }
            Some(Value::Array(items)) => {
                for item in items {
                    if let Some(t) = item
                        .get("text")
                        .and_then(Value::as_str)
                        .filter(|t| !t.is_empty())
                    {
                        on_stream(t);
                        parts.push(t.to_string());
                    }
                }
            }
            _ => {}
        }
        if choice.get("finish_reason").and_then(Value::as_str) == Some("length") {
            truncated = true;
        }
    }
    truncated
}

fn read_openai_stream(resp: Response, on_stream: &dyn Fn(&str)) -> Result<(String, bool)> {
    let mut parts = Vec::new();
    let mut truncated = false;
    resp.for_each_sse(|chunk| truncated |= openai_stream_chunk(&chunk, on_stream, &mut parts))?;
    Ok((parts.concat(), truncated))
}

fn bearer(api_key: &str) -> Vec<(&'static str, String)> {
    let mut h = vec![("Content-Type", "application/json".to_string())];
    if !api_key.is_empty() {
        h.push(("Authorization", format!("Bearer {api_key}")));
    }
    h
}

/// OCR through an OpenAI-compatible `/chat/completions` endpoint.
pub fn ocr_openai_compatible(
    base_url: &str,
    api_key: &str,
    model: &str,
    image: &[u8],
    mime: &str,
    s: &CloudSettings,
    on_stream: &dyn Fn(&str),
) -> Result<CloudOutput> {
    const PROVIDER: &str = "OpenAI-compatible";
    let base = base_url.trim().trim_end_matches('/');
    let base = if base.is_empty() {
        OPENAI_BASE_URL
    } else {
        base
    };
    let url = format!("{base}/chat/completions");
    let p = RequestParams::from_settings(s);
    let mut payload = openai_payload(model, base, image, mime, s);
    let headers = bearer(api_key);

    let mut resp = http::post_json(PROVIDER, &url, &headers, &[], &payload, s.timeout_seconds)?;
    if resp.is_error() {
        // Fallback: drop the thinking parameters (Python), and additionally adapt to the token /
        // temperature parameter names newer OpenAI models insist on.
        let status = resp.status;
        let reason = resp.reason.clone();
        let body = resp.text();
        let lowered = body.to_lowercase();
        let mut changed = false;
        if p.thinking {
            let o = payload.as_object_mut().unwrap();
            changed |= o.remove("reasoning").is_some() | o.remove("reasoning_effort").is_some();
        }
        if lowered.contains("max_completion_tokens") && payload.get("max_tokens").is_some() {
            let o = payload.as_object_mut().unwrap();
            if let Some(v) = o.remove("max_tokens") {
                o.insert("max_completion_tokens".into(), v);
                changed = true;
            }
        }
        if status == 400 && lowered.contains("temperature") && payload.get("temperature").is_some()
        {
            payload.as_object_mut().unwrap().remove("temperature");
            changed = true;
        }
        if !changed {
            return Err(CloudError::Http {
                provider: PROVIDER.into(),
                status,
                message: http::error_message(PROVIDER, status, &reason, &body),
            });
        }
        log::info!("{PROVIDER} request rejected ({status}); retrying with adjusted parameters");
        resp = http::post_json(PROVIDER, &url, &headers, &[], &payload, s.timeout_seconds)?;
    }
    if resp.is_error() {
        return Err(error_from(PROVIDER, resp));
    }
    let streaming = payload
        .get("stream")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let (text, truncated) = if streaming {
        read_openai_stream(resp, on_stream)?
    } else {
        let v = resp.json().map_err(CloudError::Other)?;
        extract_openai_text(&v)
    };
    Ok(finish(&text, truncated, p.max_tokens))
}

fn finish(text: &str, truncated: bool, max_tokens: u32) -> CloudOutput {
    if truncated {
        log::warn!("response was truncated at {max_tokens} tokens; consider raising max output tokens or reducing chunk height");
    }
    CloudOutput {
        blocks: plain_text_to_blocks(text),
        truncated,
    }
}

// ---------------------------------------------------------------------------------------------
// Gemini

/// `generateContent` payload; `thinking` adds `generationConfig.thinkingConfig.thinkingLevel`.
pub fn gemini_payload(image: &[u8], mime: &str, s: &CloudSettings, thinking: bool) -> Value {
    let p = RequestParams::from_settings(s);
    let mut payload = json!({
        "contents": [{
            "parts": [
                {"text": format!("{}\n\n{}", s.system_prompt, s.user_prompt)},
                {"inline_data": {"mime_type": mime, "data": b64(image)}},
            ]
        }],
        "generationConfig": {"temperature": p.temperature, "maxOutputTokens": p.max_tokens},
    });
    if thinking {
        payload["generationConfig"]["thinkingConfig"] = json!({"thinkingLevel": p.gemini_level});
    }
    payload
}

/// Text + truncated (`finishReason == MAX_TOKENS`) of a Gemini response or stream chunk.
pub fn extract_gemini_text(result: &Value) -> (String, bool) {
    let mut parts = Vec::new();
    let mut truncated = false;
    for cand in result
        .get("candidates")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if cand.get("finishReason").and_then(Value::as_str) == Some("MAX_TOKENS") {
            truncated = true;
        }
        for part in cand
            .get("content")
            .and_then(|c| c.get("parts"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if let Some(t) = part
                .get("text")
                .and_then(Value::as_str)
                .filter(|t| !t.is_empty())
            {
                parts.push(t.to_string());
            }
        }
    }
    (parts.join("\n"), truncated)
}

fn read_gemini_stream(resp: Response, on_stream: &dyn Fn(&str)) -> Result<(String, bool)> {
    let mut parts = Vec::new();
    let mut truncated = false;
    resp.for_each_sse(|chunk| {
        let (text, t) = extract_gemini_text(&chunk);
        if !text.is_empty() {
            on_stream(&text);
            parts.push(text);
        }
        truncated |= t;
    })?;
    Ok((parts.concat(), truncated))
}

pub fn ocr_gemini(
    ep: &Endpoints,
    api_key: &str,
    model: &str,
    image: &[u8],
    mime: &str,
    s: &CloudSettings,
    on_stream: &dyn Fn(&str),
) -> Result<CloudOutput> {
    const PROVIDER: &str = "Gemini";
    let p = RequestParams::from_settings(s);
    let base = ep.gemini_base.trim_end_matches('/');
    let headers = [
        ("Content-Type", "application/json".to_string()),
        ("x-goog-api-key", api_key.to_string()),
    ];
    let post = |streaming: bool, thinking: bool| -> Result<Response> {
        let method = if streaming {
            "streamGenerateContent"
        } else {
            "generateContent"
        };
        let url = format!("{base}/models/{model}:{method}");
        let query: &[(&str, &str)] = if streaming { &[("alt", "sse")] } else { &[] };
        http::post_json(
            PROVIDER,
            &url,
            &headers,
            query,
            &gemini_payload(image, mime, s, thinking),
            s.timeout_seconds,
        )
    };

    if p.streaming {
        let resp = post(true, p.thinking)?;
        if !resp.is_error() {
            let (text, truncated) = read_gemini_stream(resp, on_stream)?;
            return Ok(finish(&text, truncated, p.max_tokens));
        }
        let _ = resp.text();
        log::warn!("Gemini streaming rejected; retrying without streaming.");
    }
    let mut resp = post(false, p.thinking)?;
    if resp.is_error() && p.thinking {
        log::warn!("Gemini thinking params rejected; retrying without thinking params.");
        let _ = resp.text();
        resp = post(false, false)?;
    }
    if resp.is_error() {
        return Err(error_from(PROVIDER, resp));
    }
    let v = resp.json().map_err(CloudError::Other)?;
    let (text, truncated) = extract_gemini_text(&v);
    Ok(finish(&text, truncated, p.max_tokens))
}

// ---------------------------------------------------------------------------------------------
// Anthropic

pub fn anthropic_payload(model: &str, image: &[u8], mime: &str, s: &CloudSettings) -> Value {
    let p = RequestParams::from_settings(s);
    let mut payload = json!({
        "model": model,
        "max_tokens": p.max_tokens,
        "temperature": p.temperature,
        "system": s.system_prompt,
        "messages": [{
            "role": "user",
            "content": [
                {"type": "text", "text": s.user_prompt},
                {"type": "image", "source": {"type": "base64", "media_type": mime, "data": b64(image)}},
            ],
        }],
    });
    if p.streaming {
        payload["stream"] = json!(true);
    }
    payload
}

pub fn extract_anthropic_text(result: &Value) -> (String, bool) {
    let truncated = result.get("stop_reason").and_then(Value::as_str) == Some("max_tokens");
    let parts: Vec<&str> = result
        .get("content")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|b| b.get("type").and_then(Value::as_str) == Some("text"))
        .map(|b| b.get("text").and_then(Value::as_str).unwrap_or(""))
        .collect();
    (parts.join("\n"), truncated)
}

fn read_anthropic_stream(resp: Response, on_stream: &dyn Fn(&str)) -> Result<(String, bool)> {
    let mut parts = String::new();
    let mut truncated = false;
    resp.for_each_sse(|chunk| match chunk.get("type").and_then(Value::as_str) {
        Some("content_block_delta") => {
            let delta = chunk.get("delta");
            if delta.and_then(|d| d.get("type")).and_then(Value::as_str) == Some("text_delta") {
                if let Some(t) = delta
                    .and_then(|d| d.get("text"))
                    .and_then(Value::as_str)
                    .filter(|t| !t.is_empty())
                {
                    on_stream(t);
                    parts.push_str(t);
                }
            }
        }
        Some("message_delta")
            if chunk
                .get("delta")
                .and_then(|d| d.get("stop_reason"))
                .and_then(Value::as_str)
                == Some("max_tokens") =>
        {
            truncated = true;
        }
        _ => {}
    })?;
    Ok((parts, truncated))
}

pub fn ocr_anthropic(
    ep: &Endpoints,
    api_key: &str,
    model: &str,
    image: &[u8],
    mime: &str,
    s: &CloudSettings,
    on_stream: &dyn Fn(&str),
) -> Result<CloudOutput> {
    const PROVIDER: &str = "Anthropic";
    let p = RequestParams::from_settings(s);
    let mut payload = anthropic_payload(model, image, mime, s);
    let headers = [
        ("x-api-key", api_key.to_string()),
        ("anthropic-version", "2023-06-01".to_string()),
        ("Content-Type", "application/json".to_string()),
    ];
    let mut resp = http::post_json(
        PROVIDER,
        &ep.anthropic_url,
        &headers,
        &[],
        &payload,
        s.timeout_seconds,
    )?;
    if resp.status == 400 {
        // Some newer Claude models reject `temperature`; retry once without it.
        let (status, reason) = (resp.status, resp.reason.clone());
        let body = resp.text();
        if body.to_lowercase().contains("temperature") {
            payload.as_object_mut().unwrap().remove("temperature");
            resp = http::post_json(
                PROVIDER,
                &ep.anthropic_url,
                &headers,
                &[],
                &payload,
                s.timeout_seconds,
            )?;
        } else {
            return Err(CloudError::Http {
                provider: PROVIDER.into(),
                status,
                message: http::error_message(PROVIDER, status, &reason, &body),
            });
        }
    }
    if resp.is_error() {
        return Err(error_from(PROVIDER, resp));
    }
    let (text, truncated) = if p.streaming {
        read_anthropic_stream(resp, on_stream)?
    } else {
        extract_anthropic_text(&resp.json().map_err(CloudError::Other)?)
    };
    Ok(finish(&text, truncated, p.max_tokens))
}

// ---------------------------------------------------------------------------------------------
// Google Cloud Vision

pub fn vision_payload(image: &[u8]) -> Value {
    json!({"requests": [{"image": {"content": b64(image)}, "features": [{"type": "DOCUMENT_TEXT_DETECTION"}]}]})
}

/// Blocks of a Cloud Vision `images:annotate` response (or the API error inside it).
pub fn parse_vision_response(result: &Value) -> Result<Vec<String>> {
    let first = result
        .get("responses")
        .and_then(Value::as_array)
        .and_then(|r| r.first());
    if let Some(err) = first
        .and_then(|r| r.get("error"))
        .and_then(Value::as_object)
        .filter(|e| !e.is_empty())
    {
        let code = err
            .get("code")
            .map(|c| c.to_string())
            .unwrap_or_else(|| "None".into());
        let msg = err.get("message").and_then(Value::as_str).unwrap_or("None");
        return Err(CloudError::Other(format!(
            "Vision API error: [{code}] {msg}"
        )));
    }
    let annotation = first
        .and_then(|r| r.get("fullTextAnnotation"))
        .cloned()
        .unwrap_or(Value::Object(Map::new()));
    Ok(annotation_to_html_blocks(&annotation))
}

pub fn ocr_google_cloud(
    ep: &Endpoints,
    api_key: &str,
    credentials_path: &str,
    image: &[u8],
    s: &CloudSettings,
) -> Result<CloudOutput> {
    const PROVIDER: &str = "Google Cloud Vision";
    let mut headers = vec![("Content-Type", "application/json".to_string())];
    let mut query: Vec<(&str, &str)> = Vec::new();
    if !credentials_path.is_empty() {
        let token = crate::auth::service_account_token(
            credentials_path,
            VISION_SCOPE,
            s.timeout_seconds.min(60),
        )?;
        headers.push(("Authorization", format!("Bearer {token}")));
    } else {
        query.push(("key", api_key));
    }
    let timeout = s.timeout_seconds.clamp(1, 60);
    let resp = http::post_json(
        PROVIDER,
        &ep.vision_url,
        &headers,
        &query,
        &vision_payload(image),
        timeout,
    )?;
    if resp.is_error() {
        return Err(error_from(PROVIDER, resp));
    }
    let v = resp.json().map_err(CloudError::Other)?;
    Ok(CloudOutput {
        blocks: parse_vision_response(&v)?,
        truncated: false,
    })
}
