mod common;

use common::*;
use ocrrr_cloud::providers::*;
use ocrrr_cloud::{ocr_image_with, CloudError, CloudSettings, Endpoints};
use serde_json::json;
use std::cell::RefCell;

const IMG: &[u8] = b"\x89PNGfake";
const IMG_B64: &str = "iVBOR2Zha2U=";

fn settings(base_url: &str, key: &str) -> CloudSettings {
    CloudSettings {
        api_key: key.into(),
        base_url: base_url.into(),
        timeout_seconds: 20,
        ..Default::default()
    }
}

fn endpoints(base: &str) -> Endpoints {
    Endpoints {
        gemini_base: format!("{base}/v1beta"),
        anthropic_url: format!("{base}/v1/messages"),
        vision_url: format!("{base}/v1/images:annotate"),
    }
}

fn ocr(
    ep: &Endpoints,
    model: &str,
    s: &CloudSettings,
) -> (Result<ocrrr_cloud::CloudOutput, CloudError>, String) {
    let streamed = RefCell::new(String::new());
    let r = ocr_image_with(ep, model, IMG, "image/png", s, &|t| {
        streamed.borrow_mut().push_str(t)
    });
    (r, streamed.into_inner())
}

// ---- OpenAI-compatible ----------------------------------------------------------------------

#[test]
fn openai_payload_snapshot() {
    let mut s = CloudSettings {
        temperature: 0.2,
        max_output_tokens: 1000,
        ..Default::default()
    };
    s.system_prompt = "SYS".into();
    s.user_prompt = "USER".into();
    let p = openai_payload("gpt-5", "https://api.openai.com/v1", IMG, "image/png", &s);
    assert_eq!(
        p,
        json!({
            "model": "gpt-5",
            "temperature": 0.2,
            "max_tokens": 1000,
            "stream": true,
            "messages": [
                {"role": "system", "content": "SYS"},
                {"role": "user", "content": [
                    {"type": "text", "text": "USER"},
                    {"type": "image_url", "image_url": {"url": format!("data:image/png;base64,{IMG_B64}")}},
                ]},
            ],
        })
    );
}

#[test]
fn openai_thinking_params() {
    let mut s = CloudSettings {
        send_thinking_parameters: true,
        streaming: false,
        ..Default::default()
    };
    // effort none/xhigh -> `reasoning` object
    let p = openai_payload("gpt-5", "", IMG, "image/png", &s);
    assert_eq!(
        p["reasoning"],
        json!({"enabled": true, "exclude": true, "effort": "none"})
    );
    assert!(p.get("reasoning_effort").is_none());
    assert!(p.get("stream").is_none());
    // low/medium/high -> reasoning_effort
    s.openai_thinking_effort = "High".into();
    let p = openai_payload("gpt-5", "", IMG, "image/png", &s);
    assert_eq!(p["reasoning_effort"], json!("high"));
    assert!(p.get("reasoning").is_none());
    // OpenRouter style keeps the reasoning object
    let p = openai_payload(
        "gpt-5",
        "https://openrouter.ai/api/v1",
        IMG,
        "image/png",
        &s,
    );
    assert_eq!(p["reasoning"]["effort"], json!("high"));
    let p = openai_payload("openrouter/x", "", IMG, "image/png", &s);
    assert!(p.get("reasoning").is_some());
    // invalid effort normalises to none
    s.openai_thinking_effort = "bogus".into();
    assert_eq!(
        openai_payload("m", "", IMG, "image/png", &s)["reasoning"]["effort"],
        json!("none")
    );
}

#[test]
fn openai_extract_variants() {
    let (t, tr) = extract_openai_text(
        &json!({"choices":[{"finish_reason":"length","message":{"content":"abc"}}]}),
    );
    assert_eq!((t.as_str(), tr), ("abc", true));
    let (t, tr) = extract_openai_text(
        &json!({"choices":[{"finish_reason":"stop","message":{"content":[{"type":"text","text":"a"},{"text":"b"},{"x":1}]}}]}),
    );
    assert_eq!((t.as_str(), tr), ("a\nb", false));
    assert_eq!(
        extract_openai_text(&json!({"choices": []})),
        (String::new(), false)
    );
    assert_eq!(extract_openai_text(&json!({})), (String::new(), false));
}

#[test]
fn openai_non_streaming_roundtrip() {
    let mock = Mock::start(vec![json_reply(
        200,
        r#"{"choices":[{"finish_reason":"length","message":{"content":"Hello <b>\n\nWorld"}}]}"#,
    )]);
    let mut s = settings(&format!("{}/v1/", mock.base), "sk-test");
    s.streaming = false;
    let (r, _) = ocr(&Endpoints::default(), "gpt-5", &s);
    let out = r.unwrap();
    assert_eq!(out.blocks, vec!["<p>Hello &lt;b&gt;</p>", "<p>World</p>"]);
    assert!(out.truncated);
    let reqs = mock.finish();
    assert_eq!(reqs[0].method, "POST");
    assert_eq!(reqs[0].path, "/v1/chat/completions");
    assert_eq!(reqs[0].header("authorization"), Some("Bearer sk-test"));
    let body = reqs[0].json();
    assert_eq!(body["model"], "gpt-5");
    assert_eq!(body["max_tokens"], 8192);
    assert!(body.get("stream").is_none());
}

#[test]
fn openai_streaming_with_truncation() {
    let mock = Mock::start(vec![sse_reply(&[
        r#"{"choices":[{"delta":{"role":"assistant","content":""}}]}"#,
        r#"{"choices":[{"delta":{"content":"Hel"}}]}"#,
        r#"{"choices":[{"delta":{"content":[{"text":"lo"}]}}]}"#,
        "not json",
        r#"{"choices":[{"delta":{"content":" there"},"finish_reason":"length"}]}"#,
        "[DONE]",
        r#"{"choices":[{"delta":{"content":"IGNORED"}}]}"#,
    ])]);
    let s = settings(&mock.base, "k");
    let (r, streamed) = ocr(&Endpoints::default(), "gpt-5", &s);
    let out = r.unwrap();
    assert_eq!(out.blocks, vec!["<p>Hello there</p>"]);
    assert!(out.truncated);
    assert_eq!(streamed, "Hello there");
    let reqs = mock.finish();
    assert_eq!(reqs[0].path, "/chat/completions");
    assert_eq!(reqs[0].json()["stream"], true);
}

#[test]
fn openai_retries_without_thinking() {
    let mock = Mock::start(vec![
        json_reply(
            400,
            r#"{"error":{"message":"Unknown parameter: reasoning_effort"}}"#,
        ),
        json_reply(200, r#"{"choices":[{"message":{"content":"ok"}}]}"#),
    ]);
    let mut s = settings(&mock.base, "k");
    s.streaming = false;
    s.send_thinking_parameters = true;
    s.openai_thinking_effort = "medium".into();
    let (r, _) = ocr(&Endpoints::default(), "gpt-5", &s);
    assert_eq!(r.unwrap().blocks, vec!["<p>ok</p>"]);
    let reqs = mock.finish();
    assert_eq!(reqs.len(), 2);
    assert_eq!(reqs[0].json()["reasoning_effort"], "medium");
    assert!(reqs[1].json().get("reasoning_effort").is_none());
    assert!(reqs[1].json().get("reasoning").is_none());
}

#[test]
fn openai_retries_with_max_completion_tokens() {
    let mock = Mock::start(vec![
        json_reply(
            400,
            r#"{"error":{"message":"Unsupported parameter: 'max_tokens'. Use 'max_completion_tokens' instead."}}"#,
        ),
        json_reply(
            400,
            r#"{"error":{"message":"Unsupported value: 'temperature' does not support 0"}}"#,
        ),
    ]);
    let mut s = settings(&mock.base, "k");
    s.streaming = false;
    let (r, _) = ocr(&Endpoints::default(), "gpt-5", &s);
    let reqs = mock.finish();
    assert_eq!(reqs.len(), 2);
    let second = reqs[1].json();
    assert_eq!(second["max_completion_tokens"], 8192);
    assert!(second.get("max_tokens").is_none());
    // the second 400 is reported cleanly (no third attempt)
    assert_eq!(
        r.unwrap_err().to_string(),
        "OpenAI-compatible API error 400: Unsupported value: 'temperature' does not support 0"
    );
}

#[test]
fn openai_error_message_is_clean() {
    let mock = Mock::start(vec![json_reply(
        401,
        r#"{"error":{"message":"Incorrect API key\nprovided","type":"invalid_request_error"}}"#,
    )]);
    let mut s = settings(&mock.base, "bad");
    s.streaming = false;
    let (r, _) = ocr(&Endpoints::default(), "gpt-5", &s);
    match r.unwrap_err() {
        CloudError::Http {
            status, message, ..
        } => {
            assert_eq!(status, 401);
            assert_eq!(
                message,
                "OpenAI-compatible API error 401: Incorrect API key provided"
            );
        }
        e => panic!("unexpected {e:?}"),
    }
    mock.finish();
}

#[test]
fn local_prefix_stripped_and_no_key_needed() {
    let mock = Mock::start(vec![json_reply(
        200,
        r#"{"choices":[{"message":{"content":"local"}}]}"#,
    )]);
    let mut s = settings(&mock.base, "");
    s.streaming = false;
    let (r, _) = ocr(&Endpoints::default(), "lmstudio/qwen2-vl-7b", &s);
    assert_eq!(r.unwrap().blocks, vec!["<p>local</p>"]);
    let reqs = mock.finish();
    assert_eq!(reqs[0].json()["model"], "qwen2-vl-7b");
    assert_eq!(reqs[0].header("authorization"), None);
}

// ---- Gemini ---------------------------------------------------------------------------------

#[test]
fn gemini_payload_snapshot() {
    let mut s = CloudSettings {
        temperature: 0.0,
        max_output_tokens: 500,
        ..Default::default()
    };
    s.system_prompt = "SYS".into();
    s.user_prompt = "USER".into();
    assert_eq!(
        gemini_payload(IMG, "image/jpeg", &s, false),
        json!({
            "contents": [{"parts": [
                {"text": "SYS\n\nUSER"},
                {"inline_data": {"mime_type": "image/jpeg", "data": IMG_B64}},
            ]}],
            "generationConfig": {"temperature": 0.0, "maxOutputTokens": 500},
        })
    );
    s.gemini_thinking_level = "HIGH".into();
    let p = gemini_payload(IMG, "image/png", &s, true);
    assert_eq!(
        p["generationConfig"]["thinkingConfig"],
        json!({"thinkingLevel": "high"})
    );
}

#[test]
fn gemini_extract_and_truncation() {
    let v = json!({"candidates":[{"finishReason":"MAX_TOKENS","content":{"parts":[{"text":"a"},{"text":"b"},{"thought":true}]}}]});
    assert_eq!(extract_gemini_text(&v), ("a\nb".to_string(), true));
    assert_eq!(
        extract_gemini_text(&json!({"candidates":[{"finishReason":"STOP"}]})),
        (String::new(), false)
    );
}

#[test]
fn gemini_streaming_roundtrip() {
    let mock = Mock::start(vec![sse_reply(&[
        r#"{"candidates":[{"content":{"parts":[{"text":"Line one\n"}]}}]}"#,
        r#"{"candidates":[{"content":{"parts":[{"text":"Line two"}]},"finishReason":"MAX_TOKENS"}]}"#,
    ])]);
    let s = settings("", "gkey");
    let (r, streamed) = ocr(&endpoints(&mock.base), "gemini-2.5-flash", &s);
    let out = r.unwrap();
    assert_eq!(out.blocks, vec!["<p>Line one<br>\nLine two</p>"]);
    assert!(out.truncated);
    assert_eq!(streamed, "Line one\nLine two");
    let reqs = mock.finish();
    assert_eq!(
        reqs[0].path,
        "/v1beta/models/gemini-2.5-flash:streamGenerateContent?alt=sse"
    );
    assert_eq!(reqs[0].header("x-goog-api-key"), Some("gkey"));
    assert!(reqs[0].json()["generationConfig"]
        .get("thinkingConfig")
        .is_none());
}

#[test]
fn gemini_stream_rejected_then_thinking_rejected() {
    let ok = r#"{"candidates":[{"content":{"parts":[{"text":"fine"}]},"finishReason":"STOP"}]}"#;
    let mock = Mock::start(vec![
        json_reply(400, r#"{"error":{"message":"stream no"}}"#),
        json_reply(
            400,
            r#"{"error":{"message":"thinkingLevel not supported"}}"#,
        ),
        json_reply(200, ok),
    ]);
    let mut s = settings("", "gkey");
    s.send_thinking_parameters = true;
    s.gemini_thinking_level = "low".into();
    let (r, _) = ocr(&endpoints(&mock.base), "gemini-3.1-flash-lite", &s);
    let out = r.unwrap();
    assert_eq!(out.blocks, vec!["<p>fine</p>"]);
    assert!(!out.truncated);
    let reqs = mock.finish();
    assert_eq!(reqs.len(), 3);
    assert!(reqs[0].path.ends_with(":streamGenerateContent?alt=sse"));
    assert_eq!(
        reqs[0].json()["generationConfig"]["thinkingConfig"]["thinkingLevel"],
        "low"
    );
    assert!(reqs[1].path.ends_with(":generateContent"));
    assert!(reqs[1].json()["generationConfig"]
        .get("thinkingConfig")
        .is_some());
    assert!(reqs[2].path.ends_with(":generateContent"));
    assert!(reqs[2].json()["generationConfig"]
        .get("thinkingConfig")
        .is_none());
}

#[test]
fn gemini_error_after_fallbacks() {
    let mock = Mock::start(vec![
        json_reply(
            403,
            r#"{"error":{"code":403,"message":"API key not valid.","status":"PERMISSION_DENIED"}}"#,
        ),
        json_reply(
            403,
            r#"{"error":{"code":403,"message":"API key not valid.","status":"PERMISSION_DENIED"}}"#,
        ),
    ]);
    let s = settings("", "bad");
    let (r, _) = ocr(&endpoints(&mock.base), "gemini-2.5-pro", &s);
    assert_eq!(
        r.unwrap_err().to_string(),
        "Gemini API error 403: API key not valid."
    );
    mock.finish();
}

#[test]
fn gemini_non_streaming() {
    let mock = Mock::start(vec![json_reply(
        200,
        r#"{"candidates":[{"content":{"parts":[{"text":"No"}]}}]}"#,
    )]);
    let mut s = settings("", "k");
    s.streaming = false;
    let (r, _) = ocr(&endpoints(&mock.base), "gemini-2.0-flash", &s);
    // a bare "No" means "no text" in the Python.
    assert!(r.unwrap().blocks.is_empty());
    let reqs = mock.finish();
    assert_eq!(
        reqs[0].path,
        "/v1beta/models/gemini-2.0-flash:generateContent"
    );
}

// ---- Anthropic ------------------------------------------------------------------------------

#[test]
fn anthropic_payload_snapshot() {
    let mut s = CloudSettings {
        temperature: 0.0,
        max_output_tokens: 4096,
        streaming: false,
        ..Default::default()
    };
    s.system_prompt = "SYS".into();
    s.user_prompt = "USER".into();
    assert_eq!(
        anthropic_payload("claude-sonnet-4-6", IMG, "image/png", &s),
        json!({
            "model": "claude-sonnet-4-6",
            "max_tokens": 4096,
            "temperature": 0.0,
            "system": "SYS",
            "messages": [{"role": "user", "content": [
                {"type": "text", "text": "USER"},
                {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": IMG_B64}},
            ]}],
        })
    );
    s.streaming = true;
    assert_eq!(anthropic_payload("m", IMG, "image/png", &s)["stream"], true);
}

#[test]
fn anthropic_streaming_roundtrip() {
    let mock = Mock::start(vec![sse_reply(&[
        r#"{"type":"message_start","message":{"id":"x"}}"#,
        r#"{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}"#,
        r#"{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Alpha "}}"#,
        r#"{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"hmm"}}"#,
        r#"{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"beta"}}"#,
        r#"{"type":"message_delta","delta":{"stop_reason":"max_tokens"}}"#,
        r#"{"type":"message_stop"}"#,
    ])]);
    let s = settings("", "ak");
    let (r, streamed) = ocr(&endpoints(&mock.base), "claude-haiku-4-5-20251001", &s);
    let out = r.unwrap();
    assert_eq!(out.blocks, vec!["<p>Alpha beta</p>"]);
    assert!(out.truncated);
    assert_eq!(streamed, "Alpha beta");
    let reqs = mock.finish();
    assert_eq!(reqs[0].path, "/v1/messages");
    assert_eq!(reqs[0].header("x-api-key"), Some("ak"));
    assert_eq!(reqs[0].header("anthropic-version"), Some("2023-06-01"));
    assert_eq!(reqs[0].json()["stream"], true);
}

#[test]
fn anthropic_non_streaming_and_errors() {
    let mock = Mock::start(vec![json_reply(
        200,
        r#"{"content":[{"type":"text","text":"one"},{"type":"tool_use"},{"type":"text","text":"two"}],"stop_reason":"max_tokens"}"#,
    )]);
    let mut s = settings("", "ak");
    s.streaming = false;
    let out = ocr(&endpoints(&mock.base), "claude-opus-4-7", &s)
        .0
        .unwrap();
    assert_eq!(out.blocks, vec!["<p>one<br>\ntwo</p>"]);
    assert!(out.truncated);
    mock.finish();

    let mock = Mock::start(vec![json_reply(
        429,
        r#"{"type":"error","error":{"type":"rate_limit_error","message":"slow down"}}"#,
    )]);
    let e = ocr(&endpoints(&mock.base), "claude-opus-4-7", &s)
        .0
        .unwrap_err();
    assert_eq!(e.to_string(), "Anthropic API error 429: slow down");
    mock.finish();
}

#[test]
fn anthropic_retries_without_temperature() {
    let mock = Mock::start(vec![
        json_reply(
            400,
            r#"{"error":{"message":"`temperature` is deprecated for this model"}}"#,
        ),
        json_reply(200, r#"{"content":[{"type":"text","text":"ok"}]}"#),
    ]);
    let mut s = settings("", "ak");
    s.streaming = false;
    let out = ocr(&endpoints(&mock.base), "claude-opus-4-7", &s)
        .0
        .unwrap();
    assert_eq!(out.blocks, vec!["<p>ok</p>"]);
    let reqs = mock.finish();
    assert!(reqs[0].json().get("temperature").is_some());
    assert!(reqs[1].json().get("temperature").is_none());
}

// ---- Google Cloud Vision --------------------------------------------------------------------

#[test]
fn vision_payload_snapshot() {
    assert_eq!(
        vision_payload(IMG),
        json!({"requests": [{"image": {"content": IMG_B64}, "features": [{"type": "DOCUMENT_TEXT_DETECTION"}]}]})
    );
}

#[test]
fn vision_api_key_roundtrip() {
    let mock = Mock::start(vec![json_reply(
        200,
        r#"{"responses":[{"fullTextAnnotation":{"text":"First <line>\nsecond\n\nThird & co"}}]}"#,
    )]);
    let s = settings("", "vkey&x");
    let out = ocr(&endpoints(&mock.base), "google-cloud-vision", &s)
        .0
        .unwrap();
    assert_eq!(
        out.blocks,
        vec![
            "<p>First &lt;line&gt;<br>\nsecond</p>",
            "<p>Third &amp; co</p>"
        ]
    );
    assert!(!out.truncated);
    let reqs = mock.finish();
    assert_eq!(reqs[0].path, "/v1/images:annotate?key=vkey%26x");
    assert_eq!(reqs[0].json(), vision_payload(IMG));
}

#[test]
fn vision_errors() {
    let mock = Mock::start(vec![json_reply(
        200,
        r#"{"responses":[{"error":{"code":3,"message":"Bad image data."}}]}"#,
    )]);
    let e = ocr(
        &endpoints(&mock.base),
        "google-cloud-vision",
        &settings("", "k"),
    )
    .0
    .unwrap_err();
    assert_eq!(e.to_string(), "Vision API error: [3] Bad image data.");
    mock.finish();

    let mock = Mock::start(vec![json_reply(
        403,
        r#"{"error":{"code":403,"message":"The caller does not have permission","status":"PERMISSION_DENIED"}}"#,
    )]);
    let e = ocr(
        &endpoints(&mock.base),
        "google-cloud-vision",
        &settings("", "k"),
    )
    .0
    .unwrap_err();
    assert_eq!(
        e.to_string(),
        "Google Cloud Vision API error 403: The caller does not have permission"
    );
    mock.finish();

    // empty annotation -> no blocks
    assert!(parse_vision_response(&json!({"responses": [{}]}))
        .unwrap()
        .is_empty());
}

#[test]
fn vision_service_account_flow() {
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use base64::Engine;
    use rsa::pkcs1v15::{Signature, VerifyingKey};
    use rsa::pkcs8::{EncodePrivateKey, LineEnding};
    use rsa::signature::Verifier;
    use rsa::RsaPrivateKey;

    let key = RsaPrivateKey::new(&mut rand::thread_rng(), 2048).unwrap();
    let pem = key.to_pkcs8_pem(LineEnding::LF).unwrap().to_string();

    let mock = Mock::start(vec![
        json_reply(
            200,
            r#"{"access_token":"ya29.token","expires_in":3599,"token_type":"Bearer"}"#,
        ),
        json_reply(
            200,
            r#"{"responses":[{"fullTextAnnotation":{"text":"hi"}}]}"#,
        ),
    ]);
    let sa = json!({
        "type": "service_account",
        "client_email": "ocr@proj.iam.gserviceaccount.com",
        "private_key": pem,
        "token_uri": format!("{}/token", mock.base),
    });
    let dir = std::env::temp_dir().join(format!("ocrrr-cloud-sa-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("sa.json");
    std::fs::write(&path, sa.to_string()).unwrap();

    let mut s = settings("", "");
    s.credentials_path = path.to_string_lossy().to_string();
    let out = ocr(&endpoints(&mock.base), "google-cloud-vision", &s)
        .0
        .unwrap();
    assert_eq!(out.blocks, vec!["<p>hi</p>"]);
    let reqs = mock.finish();
    let _ = std::fs::remove_dir_all(&dir);

    // token exchange request
    assert_eq!(reqs[0].path, "/token");
    assert!(reqs[0]
        .body
        .contains("grant_type=urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Ajwt-bearer"));
    let assertion = reqs[0].body.split("assertion=").nth(1).unwrap();
    let parts: Vec<&str> = assertion.split('.').collect();
    assert_eq!(parts.len(), 3);
    let header: serde_json::Value =
        serde_json::from_slice(&URL_SAFE_NO_PAD.decode(parts[0]).unwrap()).unwrap();
    assert_eq!(header, json!({"alg": "RS256", "typ": "JWT"}));
    let claims: serde_json::Value =
        serde_json::from_slice(&URL_SAFE_NO_PAD.decode(parts[1]).unwrap()).unwrap();
    assert_eq!(claims["iss"], "ocr@proj.iam.gserviceaccount.com");
    assert_eq!(claims["scope"], VISION_SCOPE);
    assert_eq!(
        claims["exp"].as_u64().unwrap() - claims["iat"].as_u64().unwrap(),
        3600
    );
    let sig = Signature::try_from(URL_SAFE_NO_PAD.decode(parts[2]).unwrap().as_slice()).unwrap();
    let verifier = VerifyingKey::<sha2::Sha256>::new(key.to_public_key());
    verifier
        .verify(format!("{}.{}", parts[0], parts[1]).as_bytes(), &sig)
        .expect("JWT signature verifies");

    // annotate request uses the bearer token and no api key
    assert_eq!(reqs[1].path, "/v1/images:annotate");
    assert_eq!(reqs[1].header("authorization"), Some("Bearer ya29.token"));
}
