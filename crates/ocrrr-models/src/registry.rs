//! The local models on offer and Auto selection. Every repo and path listed here must exist on
//! Hugging Face (verified against the `?blobs=true` listing when this list was written; the live
//! test `registry_files_exist_on_hugging_face` re-checks them).

use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

use crate::{Language, ModelError, Result};

/// Default recognizer input height (PP-OCRv4/v5 rec shape is 3x48xW, whatever config.json says).
pub const DEFAULT_INPUT_HEIGHT: u32 = 48;

fn default_input_height() -> u32 {
    DEFAULT_INPUT_HEIGHT
}

/// A CTC line recognizer on Hugging Face.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelSpec {
    /// Stable key, also the folder name in the model store ("ppocrv5-korean", "qota", "custom-...").
    pub key: String,
    /// UI label, e.g. "PP-OCRv5 Korean (13 MB)".
    pub label: String,
    pub repo: String,
    /// Path of the `.onnx` recognizer inside the repo. For a custom spec this is the folder
    /// inside the repo to search (empty = whole repo) until `ensure_recognizer` resolves it.
    pub model: String,
    /// Path of a PaddleOCR dict.txt (one character per line), if the characters come from one.
    pub dict: Option<String>,
    /// Path of a `preprocessor_config.json` with `character_list`, if they come from that.
    pub characters: Option<String>,
    /// Languages this model reads.
    pub languages: Vec<Language>,
    /// Approximate download size in bytes (UI hint only).
    pub size_hint: u64,
    /// Height the engine must resize line crops to (48 for all built-in models).
    #[serde(default = "default_input_height")]
    pub input_height: u32,
}

impl ModelSpec {
    /// True for a spec made by [`resolve_custom`].
    pub fn is_custom(&self) -> bool {
        self.key.starts_with("custom-")
    }
}

/// A DB text detector on Hugging Face.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DetectorSpec {
    pub key: String,
    pub label: String,
    pub repo: String,
    pub model: String,
    pub size_hint: u64,
}

/// Key of the detector used by default.
pub const DEFAULT_DETECTOR: &str = "ppocrv5-det";

const MONKT: &str = "monkt/paddleocr-onnx";

fn monkt(key: &str, label: &str, folder: &str, size: u64, languages: &[Language]) -> ModelSpec {
    ModelSpec {
        key: key.into(),
        label: label.into(),
        repo: MONKT.into(),
        model: format!("languages/{folder}/rec.onnx"),
        dict: Some(format!("languages/{folder}/dict.txt")),
        characters: None,
        languages: languages.to_vec(),
        size_hint: size,
        input_height: DEFAULT_INPUT_HEIGHT,
    }
}

fn build_models() -> Vec<ModelSpec> {
    use Language::*;
    vec![
        ModelSpec {
            key: "qota".into(),
            label: "Qota-OCR: Korean + Chinese/Japanese/English (27 MB)".into(),
            repo: "atonlee/Qota-OCR".into(),
            model: "onnx/model.onnx".into(),
            dict: None,
            characters: Some("preprocessor_config.json".into()),
            languages: vec![
                Korean,
                Japanese,
                ChineseSimplified,
                ChineseTraditional,
                English,
            ],
            size_hint: 27_076_530,
            input_height: DEFAULT_INPUT_HEIGHT,
        },
        monkt(
            "ppocrv5-korean",
            "PP-OCRv5 Korean (13 MB)",
            "korean",
            13_448_703,
            &[Korean, English],
        ),
        monkt(
            "ppocrv5-chinese",
            "PP-OCRv5 Chinese + Japanese + English (84 MB)",
            "chinese",
            84_542_848,
            &[ChineseSimplified, ChineseTraditional, Japanese, English],
        ),
        ModelSpec {
            key: "ppocrv5-chinese-mobile".into(),
            label: "PP-OCRv5 mobile Chinese + Japanese + English (17 MB)".into(),
            repo: "opticsWolf/rapidocr-ppocrv5-onnx".into(),
            model: "ppocrv5_rec_infer.onnx".into(),
            dict: Some("ppocrv5_dict.txt".into()),
            characters: None,
            languages: vec![ChineseSimplified, ChineseTraditional, Japanese, English],
            size_hint: 16_627_177,
            input_height: DEFAULT_INPUT_HEIGHT,
        },
        ModelSpec {
            key: "ppocrv4-japan".into(),
            label: "PP-OCRv4 Japanese (10 MB)".into(),
            repo: "cycloneboy/japan_PP-OCRv4_rec_infer".into(),
            model: "model.onnx".into(),
            dict: Some("japan_dict.txt".into()),
            characters: None,
            languages: vec![Japanese, English],
            size_hint: 9_757_714,
            input_height: DEFAULT_INPUT_HEIGHT,
        },
        monkt(
            "ppocrv5-english",
            "PP-OCRv5 English (8 MB)",
            "english",
            7_832_304,
            &[English],
        ),
        monkt(
            "ppocrv5-latin",
            "PP-OCRv5 Latin: French, German, Spanish... (8 MB)",
            "latin",
            7_864_466,
            &[Latin, English],
        ),
        monkt(
            "ppocrv5-cyrillic",
            "PP-OCRv5 Cyrillic: Russian, Ukrainian... (8 MB)",
            "eslav",
            7_871_755,
            &[Cyrillic],
        ),
        monkt(
            "ppocrv5-arabic",
            "PP-OCRv5 Arabic (9 MB)",
            "arabic",
            8_979_069,
            &[Arabic],
        ),
        monkt(
            "ppocrv5-greek",
            "PP-OCRv5 Greek (8 MB)",
            "greek",
            7_792_303,
            &[Greek],
        ),
        monkt(
            "ppocrv5-thai",
            "PP-OCRv5 Thai (8 MB)",
            "thai",
            7_875_247,
            &[Thai],
        ),
        monkt(
            "ppocrv5-devanagari",
            "PP-OCRv5 Devanagari: Hindi, Marathi... (9 MB)",
            "hindi",
            8_980_732,
            &[Devanagari],
        ),
        monkt(
            "ppocrv5-tamil",
            "PP-OCRv5 Tamil (9 MB)",
            "tamil",
            8_970_436,
            &[Tamil],
        ),
        monkt(
            "ppocrv5-telugu",
            "PP-OCRv5 Telugu (9 MB)",
            "telugu",
            8_976_493,
            &[Telugu],
        ),
    ]
}

fn build_detectors() -> Vec<DetectorSpec> {
    vec![
        DetectorSpec {
            key: DEFAULT_DETECTOR.into(),
            label: "PP-OCRv5 server detector (88 MB)".into(),
            repo: MONKT.into(),
            model: "detection/v5/det.onnx".into(),
            size_hint: 88_030_804,
        },
        DetectorSpec {
            key: "ppocrv3-det-mobile".into(),
            label: "PP-OCRv3 mobile detector (2.4 MB, smaller and faster)".into(),
            repo: MONKT.into(),
            model: "detection/v3/det.onnx".into(),
            size_hint: 2_429_873,
        },
        DetectorSpec {
            key: "ppocrv5-det-mobile".into(),
            label: "PP-OCRv5 mobile detector (4.8 MB)".into(),
            repo: "opticsWolf/rapidocr-ppocrv5-onnx".into(),
            model: "ppocrv5_det_infer.onnx".into(),
            size_hint: 4_826_518,
        },
    ]
}

/// Every built-in local recognizer, in UI order.
pub fn local_models() -> &'static [ModelSpec] {
    static MODELS: OnceLock<Vec<ModelSpec>> = OnceLock::new();
    MODELS.get_or_init(build_models)
}

/// Built-in detectors (the default first).
pub fn detector_specs() -> &'static [DetectorSpec] {
    static DETECTORS: OnceLock<Vec<DetectorSpec>> = OnceLock::new();
    DETECTORS.get_or_init(build_detectors)
}

/// A built-in recognizer by key.
pub fn model_by_key(key: &str) -> Option<&'static ModelSpec> {
    local_models().iter().find(|m| m.key == key)
}

/// A built-in detector by key.
pub fn detector_by_key(key: &str) -> Option<&'static DetectorSpec> {
    detector_specs().iter().find(|d| d.key == key)
}

/// Key of the recognizer Auto uses for `language`.
pub fn auto_model_key(language: Language) -> Option<&'static str> {
    use Language::*;
    Some(match language {
        Auto => return None,
        // Qota is NovelDB's default for Korean novels and also reads Japanese best (see its README).
        Korean | Japanese => "qota",
        ChineseSimplified | ChineseTraditional => "ppocrv5-chinese",
        English => "ppocrv5-english",
        Latin => "ppocrv5-latin",
        Cyrillic => "ppocrv5-cyrillic",
        Arabic => "ppocrv5-arabic",
        Greek => "ppocrv5-greek",
        Thai => "ppocrv5-thai",
        Devanagari => "ppocrv5-devanagari",
        Tamil => "ppocrv5-tamil",
        Telugu => "ppocrv5-telugu",
    })
}

/// The recognizer Auto uses for `language` (`Language::Auto` -> None: the caller detects first).
pub fn auto_model(language: Language) -> Option<&'static ModelSpec> {
    auto_model_key(language).and_then(model_by_key)
}

const BAD_CUSTOM: &str =
    "A custom OCR model id looks like owner/name (optionally owner/name/folder).";

fn sanitize(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_run = false;
    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-') {
            out.push(ch);
            in_run = false;
        } else if !in_run {
            out.push('_');
            in_run = true;
        }
    }
    out.trim_matches(|c| c == '.' || c == '_').to_string()
}

/// A custom model from a Hugging Face id: `owner/name` or `owner/name/folder`, optionally a full
/// `https://huggingface.co/...` URL. Only the repo/folder is parsed here; the files are found
/// from the listing at install time (`ModelStore::ensure_recognizer`). Malformed ids are refused.
pub fn resolve_custom(id: &str) -> Result<ModelSpec> {
    let bad = || ModelError::Unavailable(BAD_CUSTOM.into());
    let mut custom = id.trim().trim_matches('/');
    for prefix in [
        "https://huggingface.co/",
        "http://huggingface.co/",
        "huggingface.co/",
        "https://hf.co/",
    ] {
        if let Some(rest) = custom.strip_prefix(prefix) {
            custom = rest;
            break;
        }
    }
    let custom = custom.trim_matches('/');
    let mut parts: Vec<&str> = custom.split('/').collect();
    if parts.len() < 2
        || parts
            .iter()
            .any(|p| p.is_empty() || *p == "." || *p == "..")
    {
        return Err(bad());
    }
    // A browser URL: owner/name/tree/main/folder (or blob / resolve).
    if parts.len() >= 4 && matches!(parts[2], "tree" | "blob" | "resolve") {
        parts.drain(2..4);
    }
    // Owner and name must look like Hugging Face ids; the folder may be anything but is kept as is.
    let valid = |s: &str| {
        s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
    };
    if !valid(parts[0]) || !valid(parts[1]) {
        return Err(bad());
    }
    let key = format!("custom-{}", sanitize(&parts.join("/")));
    let repo = parts[..2].join("/");
    let folder = parts[2..].join("/");
    Ok(ModelSpec {
        key,
        label: format!("Custom: {}", parts.join("/")),
        repo,
        model: folder,
        dict: None,
        characters: None,
        languages: Vec::new(),
        size_hint: 0,
        input_height: DEFAULT_INPUT_HEIGHT,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_unique_and_auto_covers_languages() {
        let models = local_models();
        for (i, m) in models.iter().enumerate() {
            assert!(
                models[i + 1..].iter().all(|o| o.key != m.key),
                "dup {}",
                m.key
            );
            assert!(m.dict.is_some() ^ m.characters.is_some(), "{}", m.key);
            assert!(m.model.ends_with(".onnx"));
            assert_eq!(m.input_height, 48);
            assert!(!m.is_custom());
        }
        for &lang in Language::ALL {
            match lang {
                Language::Auto => assert!(auto_model(lang).is_none()),
                _ => {
                    let m = auto_model(lang).unwrap_or_else(|| panic!("no model for {lang:?}"));
                    assert!(
                        m.languages.contains(&lang),
                        "{} should read {lang:?}",
                        m.key
                    );
                }
            }
        }
        assert_eq!(auto_model(Language::Korean).unwrap().key, "qota");
        assert_eq!(
            auto_model(Language::English).unwrap().key,
            "ppocrv5-english"
        );
    }

    #[test]
    fn detectors() {
        let d = detector_specs();
        assert_eq!(d[0].key, DEFAULT_DETECTOR);
        assert!(d.iter().any(|d| d.key == "ppocrv3-det-mobile"));
        assert!(detector_by_key("ppocrv5-det").is_some());
    }

    #[test]
    fn custom_ids() {
        let s = resolve_custom("owner/name").unwrap();
        assert_eq!(
            (s.repo.as_str(), s.model.as_str(), s.key.as_str()),
            ("owner/name", "", "custom-owner_name")
        );
        assert!(s.is_custom());
        let s = resolve_custom(" https://huggingface.co/owner/na.me/sub/dir/ ").unwrap();
        assert_eq!(
            (s.repo.as_str(), s.model.as_str(), s.key.as_str()),
            ("owner/na.me", "sub/dir", "custom-owner_na.me_sub_dir")
        );
        let s = resolve_custom("https://huggingface.co/owner/name/tree/main/onnx").unwrap();
        assert_eq!((s.repo.as_str(), s.model.as_str()), ("owner/name", "onnx"));
        for bad in [
            "",
            "owner",
            "/",
            "owner//x",
            "../x",
            "a b/c",
            "owner/name/../x",
            "https://huggingface.co/",
        ] {
            assert!(resolve_custom(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn spec_serde_default_height() {
        let json = r#"{"key":"k","label":"l","repo":"a/b","model":"m.onnx","dict":null,"characters":null,"languages":[],"size_hint":1}"#;
        let spec: ModelSpec = serde_json::from_str(json).unwrap();
        assert_eq!(spec.input_height, 48);
    }
}
