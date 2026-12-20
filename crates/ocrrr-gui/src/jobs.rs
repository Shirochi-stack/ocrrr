//! Turning the window's settings into a [`Job`], and profiles (pure logic, no egui).

use std::path::PathBuf;

use ocrrr_cloud::{
    DEFAULT_VISION_OCR_PROMPT, DEFAULT_VISION_OCR_USER_PROMPT, GOOGLE_CLOUD_VISION_MODEL,
};
use ocrrr_core::{Job, ModelChoice, PipelineConfig, Profile};

use crate::catalog::is_local_endpoint;

/// Why a job cannot start (shown to the user).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobProblem {
    NoImages,
    MissingCredentials,
    EmptyCustomModel,
}

impl JobProblem {
    pub fn title(&self) -> &'static str {
        match self {
            JobProblem::NoImages => "No images",
            JobProblem::MissingCredentials => "Missing credentials",
            JobProblem::EmptyCustomModel => "No model id",
        }
    }

    pub fn text(&self) -> &'static str {
        match self {
            JobProblem::NoImages => "Add or drop at least one image.",
            JobProblem::MissingCredentials => {
                "Enter an API key, select a service-account JSON file for Google Cloud Vision, or enable Chunks only."
            }
            JobProblem::EmptyCustomModel => "Enter a Hugging Face model id (owner/name) for the custom model.",
        }
    }
}

/// Check a run can start. `needs_api` is false for chunk-only and dry runs.
pub fn check_ready(
    config: &PipelineConfig,
    api_key: &str,
    inputs: &[String],
    needs_api: bool,
) -> Result<(), JobProblem> {
    if inputs.is_empty() {
        return Err(JobProblem::NoImages);
    }
    match &config.model {
        ModelChoice::Custom(id) if id.trim().is_empty() => {
            return Err(JobProblem::EmptyCustomModel)
        }
        ModelChoice::Cloud(id) if needs_api => {
            let has_creds = !config.cloud.credentials_path.trim().is_empty();
            if api_key.trim().is_empty() && !has_creds && !is_local_endpoint(id) {
                return Err(JobProblem::MissingCredentials);
            }
        }
        _ => {}
    }
    Ok(())
}

/// The [`Job`] for the current settings.
pub fn build_job(
    config: &PipelineConfig,
    api_key: &str,
    inputs: &[String],
    output_dir: PathBuf,
    job_name: &str,
) -> Job {
    let mut config = config.clone();
    config.cloud.api_key = api_key.trim().to_string();
    if config.cloud.system_prompt.trim().is_empty() {
        config.cloud.system_prompt = DEFAULT_VISION_OCR_PROMPT.to_string();
    }
    if config.cloud.user_prompt.trim().is_empty() {
        config.cloud.user_prompt = DEFAULT_VISION_OCR_USER_PROMPT.to_string();
    }
    let is_vision =
        matches!(&config.model, ModelChoice::Cloud(id) if id == GOOGLE_CLOUD_VISION_MODEL);
    if !is_vision {
        config.cloud.credentials_path.clear();
    }
    config.cloud.system_prompt = config.cloud.system_prompt.trim().to_string();
    config.cloud.user_prompt = config.cloud.user_prompt.trim().to_string();
    Job {
        inputs: inputs.iter().map(PathBuf::from).collect(),
        output_dir,
        job_name: job_name.trim().to_string(),
        config,
    }
}

/// A profile of the current settings: tuning only (no key, paths, rules or run switches).
pub fn profile_from_config(name: &str, config: &PipelineConfig) -> Profile {
    let mut c = config.clone();
    c.cloud.api_key.clear();
    c.cloud.credentials_path.clear();
    c.cleanup_rules.clear();
    Profile {
        name: name.to_string(),
        config: c,
    }
}

/// `current` with the tuning of `profile` applied; the key, credentials, cleanup rules and the
/// run switches (resume, EPUB, dry run) stay as they are.
pub fn apply_profile(current: &PipelineConfig, profile: &Profile) -> PipelineConfig {
    let mut c = profile.config.clone();
    c.cloud.api_key = current.cloud.api_key.clone();
    c.cloud.credentials_path = current.cloud.credentials_path.clone();
    c.cleanup_rules = current.cleanup_rules.clone();
    c.resume_processing = current.resume_processing;
    c.export_epub = current.export_epub;
    c.dry_run = current.dry_run;
    c
}

/// Insert or replace a profile by name; profiles stay sorted by name.
pub fn upsert_profile(profiles: &mut Vec<Profile>, profile: Profile) {
    if let Some(p) = profiles.iter_mut().find(|p| p.name == profile.name) {
        *p = profile;
    } else {
        profiles.push(profile);
    }
    profiles.sort_by_key(|p| p.name.to_lowercase());
}

#[cfg(test)]
mod tests {
    use super::*;
    use ocrrr_core::CleanupRule;

    fn cfg(model: ModelChoice) -> PipelineConfig {
        PipelineConfig {
            model,
            ..Default::default()
        }
    }

    #[test]
    fn readiness() {
        let inputs = vec!["a.png".to_string()];
        assert_eq!(
            check_ready(&cfg(ModelChoice::Auto), "", &[], true),
            Err(JobProblem::NoImages)
        );
        assert_eq!(
            check_ready(&cfg(ModelChoice::Auto), "", &inputs, true),
            Ok(())
        );
        assert_eq!(
            check_ready(&cfg(ModelChoice::Custom("  ".into())), "", &inputs, true),
            Err(JobProblem::EmptyCustomModel)
        );
        let cloud = cfg(ModelChoice::Cloud("gpt-5".into()));
        assert_eq!(
            check_ready(&cloud, "", &inputs, true),
            Err(JobProblem::MissingCredentials)
        );
        assert_eq!(check_ready(&cloud, "sk-x", &inputs, true), Ok(()));
        assert_eq!(
            check_ready(&cloud, "", &inputs, false),
            Ok(()),
            "chunk-only / dry run need no key"
        );
        assert_eq!(
            check_ready(
                &cfg(ModelChoice::Cloud("ollama/llava".into())),
                "",
                &inputs,
                true
            ),
            Ok(())
        );
        let mut vision = cfg(ModelChoice::Cloud(GOOGLE_CLOUD_VISION_MODEL.into()));
        vision.cloud.credentials_path = "creds.json".into();
        assert_eq!(check_ready(&vision, "", &inputs, true), Ok(()));
    }

    #[test]
    fn job_building() {
        let mut c = cfg(ModelChoice::Cloud("gpt-5".into()));
        c.cloud.system_prompt = "   ".into();
        c.cloud.user_prompt = " my prompt ".into();
        c.cloud.credentials_path = "creds.json".into();
        let job = build_job(
            &c,
            " key ",
            &["a.png".into(), "b.png".into()],
            PathBuf::from("out"),
            " Job ",
        );
        assert_eq!(job.config.cloud.api_key, "key");
        assert_eq!(
            job.config.cloud.system_prompt,
            DEFAULT_VISION_OCR_PROMPT.trim()
        );
        assert_eq!(job.config.cloud.user_prompt, "my prompt");
        assert!(
            job.config.cloud.credentials_path.is_empty(),
            "credentials only go to Cloud Vision"
        );
        assert_eq!(job.job_name, "Job");
        assert_eq!(job.inputs.len(), 2);
        let mut v = cfg(ModelChoice::Cloud(GOOGLE_CLOUD_VISION_MODEL.into()));
        v.cloud.credentials_path = "creds.json".into();
        assert_eq!(
            build_job(&v, "", &[], PathBuf::new(), "")
                .config
                .cloud
                .credentials_path,
            "creds.json"
        );
    }

    #[test]
    fn profiles_keep_secrets_out() {
        let mut c = cfg(ModelChoice::Cloud("gpt-5".into()));
        c.cloud.api_key = "secret".into();
        c.cloud.credentials_path = "creds.json".into();
        c.cleanup_rules = vec![CleanupRule {
            pattern: "a".into(),
            replacement: "b".into(),
            enabled: true,
        }];
        c.cloud.temperature = 0.7;
        let p = profile_from_config("fast", &c);
        assert!(p.config.cloud.api_key.is_empty());
        assert!(p.config.cloud.credentials_path.is_empty());
        assert!(p.config.cleanup_rules.is_empty());
        assert_eq!(p.config.cloud.temperature, 0.7);

        let mut now = cfg(ModelChoice::Auto);
        now.cloud.api_key = "mine".into();
        now.cloud.credentials_path = "mine.json".into();
        now.resume_processing = false;
        now.export_epub = true;
        let applied = apply_profile(&now, &p);
        assert_eq!(applied.model, ModelChoice::Cloud("gpt-5".into()));
        assert_eq!(applied.cloud.temperature, 0.7);
        assert_eq!(applied.cloud.api_key, "mine");
        assert_eq!(applied.cloud.credentials_path, "mine.json");
        assert!(!applied.resume_processing);
        assert!(applied.export_epub);
    }

    #[test]
    fn upsert_sorts_and_replaces() {
        let mut v = Vec::new();
        upsert_profile(&mut v, profile_from_config("b", &PipelineConfig::default()));
        upsert_profile(&mut v, profile_from_config("A", &PipelineConfig::default()));
        let mut c = PipelineConfig::default();
        c.cloud.temperature = 1.5;
        upsert_profile(&mut v, profile_from_config("b", &c));
        assert_eq!(
            v.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(),
            vec!["A", "b"]
        );
        assert_eq!(v[1].config.cloud.temperature, 1.5);
    }
}
