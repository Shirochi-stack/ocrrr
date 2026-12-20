//! What the model dropdown, language combo and Models window list, read once from the models and
//! cloud crates (guarded: a failing crate leaves a smaller list instead of a dead window).

use std::collections::HashSet;
use std::path::PathBuf;

use ocrrr_cloud::GOOGLE_CLOUD_VISION_MODEL;
use ocrrr_core::{Language, ModelChoice};
use ocrrr_models::{DetectorSpec, ModelSpec, ModelStore};

use crate::safe::safe;

pub const AUTO_LABEL: &str = "Auto (local, picks by language)";
pub const CUSTOM_LABEL: &str = "Custom model id\u{2026}";

#[derive(Debug, Clone, Default)]
pub struct Catalog {
    pub languages: Vec<(Language, String)>,
    pub locals: Vec<ModelSpec>,
    pub detectors: Vec<DetectorSpec>,
    /// Cloud catalog entries (vision model first).
    pub cloud: Vec<String>,
    pub models_root: Option<PathBuf>,
    installed: HashSet<String>,
    /// Set when some list could not be read (a crate failed).
    pub warnings: Vec<String>,
}

impl Catalog {
    pub fn load() -> Self {
        let mut c = Catalog {
            languages: Language::ALL
                .iter()
                .map(|&l| {
                    (
                        l,
                        safe(|| l.label().to_string())
                            .unwrap_or_else(|| fallback_language_label(l)),
                    )
                })
                .collect(),
            ..Default::default()
        };
        match safe(|| ocrrr_models::local_models().to_vec()) {
            Some(v) => c.locals = v,
            None => c.warnings.push("local model list unavailable".into()),
        }
        c.detectors = safe(|| ocrrr_models::detector_specs().to_vec()).unwrap_or_default();
        let mut cloud = vec![GOOGLE_CLOUD_VISION_MODEL.to_string()];
        match safe(|| {
            ocrrr_cloud::cloud_models()
                .iter()
                .map(|s| s.to_string())
                .collect::<Vec<_>>()
        }) {
            Some(v) => cloud.extend(v),
            None => c.warnings.push("cloud model list unavailable".into()),
        }
        dedup_keep_order(&mut cloud);
        c.cloud = cloud;
        c.models_root = safe(ModelStore::default_root);
        c.refresh_installed();
        c
    }

    /// Re-read which models are installed (cheap: looks at `ready.json` files).
    pub fn refresh_installed(&mut self) {
        self.installed.clear();
        let Some(root) = self.models_root.clone() else {
            return;
        };
        let keys: Vec<String> = self
            .locals
            .iter()
            .map(|m| m.key.clone())
            .chain(self.detectors.iter().map(|d| d.key.clone()))
            .collect();
        let store = ModelStore::new(root);
        for key in keys {
            match safe(|| store.is_installed(&key)) {
                Some(true) => {
                    self.installed.insert(key);
                }
                Some(false) => {}
                None => break,
            }
        }
    }

    pub fn is_installed(&self, key: &str) -> bool {
        self.installed.contains(key)
    }

    pub fn local(&self, key: &str) -> Option<&ModelSpec> {
        self.locals.iter().find(|m| m.key == key)
    }

    pub fn default_detector(&self) -> Option<&DetectorSpec> {
        self.detectors
            .iter()
            .find(|d| d.key == ocrrr_models::DEFAULT_DETECTOR)
            .or_else(|| self.detectors.first())
    }

    pub fn language_label(&self, l: Language) -> String {
        self.languages
            .iter()
            .find(|(x, _)| *x == l)
            .map(|(_, s)| s.clone())
            .unwrap_or_else(|| fallback_language_label(l))
    }

    /// Label of a model choice as the dropdown shows it.
    pub fn choice_label(&self, choice: &ModelChoice) -> String {
        match choice {
            ModelChoice::Auto => AUTO_LABEL.to_string(),
            ModelChoice::Local(k) => self
                .local(k)
                .map(|m| self.local_label(m))
                .unwrap_or_else(|| k.clone()),
            ModelChoice::Custom(id) if id.is_empty() => CUSTOM_LABEL.to_string(),
            ModelChoice::Custom(id) => format!("hf: {id}"),
            ModelChoice::Cloud(id) => id.clone(),
        }
    }

    /// Dropdown label of a local model with its installed marker.
    pub fn local_label(&self, m: &ModelSpec) -> String {
        let mark = if self.is_installed(&m.key) {
            "\u{2714} "
        } else {
            ""
        };
        format!("{mark}{}", m.label)
    }

    /// Everything selectable as a model (used by the compare dialog): Auto, locals, cloud, plus
    /// the user's custom ids.
    pub fn all_choices(&self, custom_models: &[String]) -> Vec<ModelChoice> {
        let mut v = vec![ModelChoice::Auto];
        v.extend(
            self.locals
                .iter()
                .map(|m| ModelChoice::Local(m.key.clone())),
        );
        let mut cloud: Vec<String> = self.cloud.clone();
        cloud.extend(custom_models.iter().filter(|m| !is_hf_id(m)).cloned());
        dedup_keep_order(&mut cloud);
        v.extend(cloud.into_iter().map(ModelChoice::Cloud));
        for m in custom_models.iter().filter(|m| is_hf_id(m)) {
            v.push(ModelChoice::Custom(strip_hf_prefix(m).to_string()));
        }
        v
    }

    /// Size of the downloads `choice` + `language` + `use_detector` still need (bytes), with a
    /// short text for what that is. None when nothing is missing or nothing is known.
    pub fn download_hint(
        &self,
        choice: &ModelChoice,
        language: Language,
        use_detector: bool,
    ) -> Option<String> {
        let mut parts: Vec<(String, u64)> = Vec::new();
        match choice {
            ModelChoice::Local(k) => {
                if let Some(m) = self.local(k) {
                    if !self.is_installed(&m.key) {
                        parts.push((m.label.clone(), m.size_hint));
                    }
                }
            }
            ModelChoice::Auto => {
                if language != Language::Auto {
                    if let Some(m) = safe(|| ocrrr_models::auto_model(language)).flatten() {
                        if !self.is_installed(&m.key) {
                            parts.push((m.label.clone(), m.size_hint));
                        }
                    }
                }
            }
            _ => return None,
        }
        if use_detector {
            if let Some(d) = self.default_detector() {
                if !self.is_installed(&d.key) {
                    parts.push((d.label.clone(), d.size_hint));
                }
            }
        }
        if parts.is_empty() {
            return None;
        }
        let total: u64 = parts.iter().map(|p| p.1).sum();
        let names: Vec<&str> = parts.iter().map(|p| p.0.as_str()).collect();
        Some(format!(
            "will download {} on first use ({})",
            crate::util::size_hint_mb(total),
            names.join(" + ")
        ))
    }
}

fn fallback_language_label(l: Language) -> String {
    if l == Language::Auto {
        "Auto-detect".into()
    } else {
        format!("{l:?}")
    }
}

pub fn dedup_keep_order(v: &mut Vec<String>) {
    let mut seen = HashSet::new();
    v.retain(|s| seen.insert(s.clone()));
}

pub fn is_hf_id(s: &str) -> bool {
    let l = s.trim().to_ascii_lowercase();
    l.starts_with("hf:") || l.starts_with("custom:") || l.contains("huggingface.co/")
}

pub fn strip_hf_prefix(s: &str) -> &str {
    let s = s.trim();
    for p in ["hf:", "custom:"] {
        if s.len() >= p.len() && s[..p.len()].eq_ignore_ascii_case(p) {
            return s[p.len()..].trim();
        }
    }
    s
}

/// A model id the user typed or stored as a choice: "hf:..." -> Custom, "auto" -> Auto, else cloud.
/// Tries `ModelChoice::parse` and falls back to this when it is unavailable.
pub fn parse_choice(s: &str) -> ModelChoice {
    let s = s.trim();
    safe(|| ModelChoice::parse(s)).unwrap_or_else(|| {
        if s.eq_ignore_ascii_case("auto") || s.is_empty() {
            ModelChoice::Auto
        } else if is_hf_id(s) {
            ModelChoice::Custom(strip_hf_prefix(s).to_string())
        } else {
            ModelChoice::Cloud(s.to_string())
        }
    })
}

/// True for LM Studio / Ollama ids, which need no API key.
pub fn is_local_endpoint(model: &str) -> bool {
    let m = model.to_ascii_lowercase();
    m.starts_with("lmstudio/") || m.starts_with("ollama/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hf_ids() {
        assert!(is_hf_id("hf:owner/name"));
        assert!(is_hf_id("https://huggingface.co/owner/name"));
        assert!(!is_hf_id("gemini-3.1-flash-lite"));
        assert_eq!(strip_hf_prefix("HF:owner/name"), "owner/name");
        assert_eq!(strip_hf_prefix("owner/name"), "owner/name");
    }

    #[test]
    fn dedup_order() {
        let mut v = vec![
            "a".to_string(),
            "b".into(),
            "a".into(),
            "c".into(),
            "b".into(),
        ];
        dedup_keep_order(&mut v);
        assert_eq!(v, vec!["a", "b", "c"]);
    }

    #[test]
    fn local_endpoint() {
        assert!(is_local_endpoint("LMStudio/llava"));
        assert!(is_local_endpoint("ollama/qwen"));
        assert!(!is_local_endpoint("gpt-5"));
    }

    #[test]
    fn choices_and_labels() {
        let mut c = Catalog {
            cloud: vec!["google-cloud-vision".into(), "gpt-5".into()],
            ..Default::default()
        };
        c.locals = vec![ModelSpec {
            key: "ppocrv5-korean".into(),
            label: "PP-OCRv5 Korean (13 MB)".into(),
            repo: "r".into(),
            model: "m".into(),
            dict: None,
            characters: None,
            languages: vec![Language::Korean],
            size_hint: 13 * 1024 * 1024,
            input_height: 48,
        }];
        c.installed.insert("ppocrv5-korean".into());
        let custom = vec![
            "my-model".to_string(),
            "hf:o/n".to_string(),
            "gpt-5".to_string(),
        ];
        let all = c.all_choices(&custom);
        assert_eq!(all[0], ModelChoice::Auto);
        assert_eq!(all[1], ModelChoice::Local("ppocrv5-korean".into()));
        assert!(all.contains(&ModelChoice::Cloud("my-model".into())));
        assert_eq!(
            all.iter()
                .filter(|m| **m == ModelChoice::Cloud("gpt-5".into()))
                .count(),
            1
        );
        assert_eq!(all.last().unwrap(), &ModelChoice::Custom("o/n".into()));
        assert!(c
            .choice_label(&ModelChoice::Local("ppocrv5-korean".into()))
            .starts_with('\u{2714}'));
        assert_eq!(c.choice_label(&ModelChoice::Auto), AUTO_LABEL);
        assert_eq!(
            c.choice_label(&ModelChoice::Custom(String::new())),
            CUSTOM_LABEL
        );
        // installed local model needs no download
        assert!(c
            .download_hint(
                &ModelChoice::Local("ppocrv5-korean".into()),
                Language::Auto,
                false
            )
            .is_none());
        assert!(c
            .download_hint(&ModelChoice::Cloud("gpt-5".into()), Language::Auto, true)
            .is_none());
    }

    #[test]
    fn hint_for_missing_model() {
        let c = Catalog {
            locals: vec![ModelSpec {
                key: "k".into(),
                label: "Model K".into(),
                repo: "r".into(),
                model: "m".into(),
                dict: None,
                characters: None,
                languages: vec![],
                size_hint: 8 * 1024 * 1024,
                input_height: 48,
            }],
            ..Default::default()
        };
        let h = c
            .download_hint(&ModelChoice::Local("k".into()), Language::Auto, false)
            .unwrap();
        assert!(h.contains("~8 MB"), "{h}");
        assert!(h.contains("first use"));
    }
}
