//! Blocking HTTP plumbing (ureq + rustls/ring), SSE parsing and clean error messages.

use crate::{CloudError, Result};
use serde_json::Value;
use std::io::{BufRead, BufReader};
use std::sync::Once;
use std::time::Duration;

/// A response whose status has been read but whose body has not been consumed yet.
pub(crate) struct Response {
    pub status: u16,
    pub reason: String,
    body: ureq::Body,
}

impl Response {
    pub fn is_error(&self) -> bool {
        self.status >= 400
    }

    /// Read the whole body as (lossy) text.
    pub fn text(mut self) -> String {
        self.body
            .with_config()
            .limit(64 * 1024 * 1024)
            .lossy_utf8(true)
            .read_to_string()
            .unwrap_or_default()
    }

    pub fn json(self) -> std::result::Result<Value, String> {
        let text = self.text();
        serde_json::from_str(&text).map_err(|e| format!("invalid JSON response: {e}"))
    }

    /// Read an SSE stream, calling `on_event` with each `data:` payload that parses as JSON.
    /// `[DONE]` ends the stream; blank, non-`data:` and unparsable lines are skipped.
    pub fn for_each_sse(mut self, mut on_event: impl FnMut(Value)) -> Result<()> {
        let mut reader = BufReader::new(self.body.as_reader());
        let mut buf = Vec::new();
        loop {
            buf.clear();
            let n = reader
                .read_until(b'\n', &mut buf)
                .map_err(|e| CloudError::Other(format!("stream read failed: {e}")))?;
            if n == 0 {
                break;
            }
            let raw = String::from_utf8_lossy(&buf);
            let line = raw.trim();
            if let Some(payload) = parse_sse_data(line) {
                if payload == "[DONE]" {
                    break;
                }
                if let Ok(v) = serde_json::from_str::<Value>(payload) {
                    on_event(v);
                }
            }
        }
        Ok(())
    }
}

/// The payload of an SSE `data:` line, or None for any other line.
pub(crate) fn parse_sse_data(line: &str) -> Option<&str> {
    line.strip_prefix("data:").map(str::trim)
}

fn install_crypto_provider() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        #[allow(deprecated)]
        // Err means another crate already installed a provider: fine either way.
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}

/// POST `payload` as JSON. Never turns 4xx/5xx into `Err`; only transport failures are errors.
pub(crate) fn post_json(
    provider: &str,
    url: &str,
    headers: &[(&str, String)],
    query: &[(&str, &str)],
    payload: &Value,
    timeout_secs: u64,
) -> Result<Response> {
    install_crypto_provider();
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_connect(Some(Duration::from_secs(30)))
        .timeout_global(Some(Duration::from_secs(timeout_secs.max(1))))
        .build()
        .into();
    let mut req = agent.post(url);
    for (k, v) in headers {
        req = req.header(*k, v.as_str());
    }
    for (k, v) in query {
        req = req.query(*k, *v);
    }
    let resp = req
        .send_json(payload)
        .map_err(|e| CloudError::Other(format!("{provider} request failed: {e}")))?;
    Ok(wrap(resp))
}

/// POST an `application/x-www-form-urlencoded` body (OAuth token exchange).
pub(crate) fn post_form(
    provider: &str,
    url: &str,
    form: &[(&str, &str)],
    timeout_secs: u64,
) -> Result<Response> {
    install_crypto_provider();
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(timeout_secs.max(1))))
        .build()
        .into();
    let resp = agent
        .post(url)
        .send_form(form.iter().copied())
        .map_err(|e| CloudError::Other(format!("{provider} request failed: {e}")))?;
    Ok(wrap(resp))
}

fn wrap(resp: ureq::http::Response<ureq::Body>) -> Response {
    let status = resp.status();
    Response {
        status: status.as_u16(),
        reason: status.canonical_reason().unwrap_or("").to_string(),
        body: resp.into_body(),
    }
}

fn nonempty_str(v: Option<&Value>) -> Option<String> {
    v.and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// Port of `_response_error_message`: "<provider> API error <status>: <detail>" with the detail
/// taken from `error.message` / `error.status` / `error` (string) of the JSON body, or the raw
/// text, newlines flattened and cut at 500 characters; falls back to the reason phrase.
pub fn error_message(provider: &str, status: u16, reason: &str, body: &str) -> String {
    let detail = match serde_json::from_str::<Value>(body) {
        Ok(Value::Object(map)) => {
            let error = map.get("error").cloned().unwrap_or(Value::Object(map));
            match &error {
                Value::Object(e) => nonempty_str(e.get("message"))
                    .or_else(|| nonempty_str(e.get("status")))
                    .unwrap_or_default(),
                Value::String(s) => s.clone(),
                _ => String::new(),
            }
        }
        Ok(_) => String::new(),
        Err(_) => body.trim().to_string(),
    };
    if detail.is_empty() {
        return format!("{provider} API error {status}: {reason}");
    }
    let flat: String = detail.replace('\n', " ").chars().take(500).collect();
    format!("{provider} API error {status}: {flat}")
}

/// Consume an error response into a [`CloudError::Http`].
pub(crate) fn error_from(provider: &str, resp: Response) -> CloudError {
    let (status, reason) = (resp.status, resp.reason.clone());
    let body = resp.text();
    CloudError::Http {
        provider: provider.to_string(),
        status,
        message: error_message(provider, status, &reason, &body),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_message_variants() {
        assert_eq!(
            error_message(
                "Gemini",
                400,
                "Bad Request",
                r#"{"error":{"message":"bad\nkey","status":"INVALID"}}"#
            ),
            "Gemini API error 400: bad key"
        );
        assert_eq!(
            error_message(
                "Gemini",
                403,
                "Forbidden",
                r#"{"error":{"status":"PERMISSION_DENIED"}}"#
            ),
            "Gemini API error 403: PERMISSION_DENIED"
        );
        assert_eq!(
            error_message("X", 401, "Unauthorized", r#"{"error":"nope"}"#),
            "X API error 401: nope"
        );
        assert_eq!(
            error_message("X", 500, "Internal Server Error", "<html>oops</html>"),
            "X API error 500: <html>oops</html>"
        );
        assert_eq!(
            error_message("X", 502, "Bad Gateway", ""),
            "X API error 502: Bad Gateway"
        );
        assert_eq!(
            error_message("X", 429, "Too Many Requests", "{}"),
            "X API error 429: Too Many Requests"
        );
        assert_eq!(
            error_message("X", 400, "Bad Request", r#"{"message":"top level"}"#),
            "X API error 400: top level"
        );
        let long = format!(r#"{{"error":{{"message":"{}"}}}}"#, "a".repeat(800));
        assert_eq!(
            error_message("X", 400, "", &long).len(),
            "X API error 400: ".len() + 500
        );
    }

    #[test]
    fn sse_lines() {
        assert_eq!(parse_sse_data("data: {\"a\":1}"), Some("{\"a\":1}"));
        assert_eq!(parse_sse_data("data:[DONE]"), Some("[DONE]"));
        assert_eq!(parse_sse_data("event: message_start"), None);
        assert_eq!(parse_sse_data(""), None);
    }
}
