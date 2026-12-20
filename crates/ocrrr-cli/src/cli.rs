//! Argument definitions and the pure mapping from arguments to a [`Job`].

use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use clap::{Parser, ValueEnum};

use ocrrr_core::{CleanupRule, Job, Language, ModelChoice, OutputFormat, PipelineConfig};

const ABOUT: &str =
    "ocrrr - batch OCR of images into structured text (local offline OCR by default; \
optional Gemini, OpenAI-compatible, Claude, Google Cloud Vision, LM Studio and Ollama)";

const LONG_ABOUT: &str = "\
ocrrr batch-OCRs images (files or folders of screenshots, scans, webtoon strips ...) into
html / txt / md / json, one result file per image, with resume, smart line-aware chunking of
tall images, fuzzy de-duplication of overlapping chunks, regex clean-up rules and EPUB export.

By default ocrrr reads the images LOCALLY and OFFLINE with PaddleOCR-family ONNX recognizers
that are downloaded once from Hugging Face. The model \"auto\" (the default) picks a recognizer
from the source language (--lang, detected from the image when it is \"auto\"). Cloud and server
models (Gemini, GPT, Claude, Grok, Google Cloud Vision, LM Studio, Ollama) are used when --model
names one.";

const AFTER_LONG_HELP: &str = "\
MODELS
    auto               choose a local model from --lang (default)
    <key>              a built-in local model, see --list-models
    hf:<owner/name>    a custom ONNX CTC recognizer on Hugging Face (also owner/name/folder
                       or a https://huggingface.co/... URL); installed on first use
    <cloud model id>   e.g. gemini-3.1-flash-lite, gpt-4o, claude-sonnet-4-5, lmstudio/default,
                       ollama/llama3.2-vision, google-cloud-vision

OUTPUT LAYOUT
    <output-dir>/OCR Chunks/<job-name>/<image>/chunk_0001.png     (--chunks-only)
    <output-dir>/OCR Results/<job-name>/<image>.<format>          (results, progress.json)
    <output-dir>/OCR Results/<job-name>/<job-name>.epub           (--epub)

ENVIRONMENT
    OCRRR_API_KEY       API key for any cloud provider (used when --api-key is not given)
    GEMINI_API_KEY      API key for Gemini models
    OPENAI_API_KEY      API key for OpenAI and OpenAI-compatible models
    ANTHROPIC_API_KEY   API key for Claude models
    XAI_API_KEY         API key for Grok models
    GOOGLE_VISION_API_KEY / GOOGLE_APPLICATION_CREDENTIALS
                        Google Cloud Vision key / service-account JSON
    OCRRR_MODELS_DIR    where local models are stored (same as --models-dir)

EXIT STATUS
    0    everything processed (or skipped by resume)
    1    one or more images failed, or a fatal error occurred
    2    invalid arguments
    130  interrupted with Ctrl-C (progress is saved; run again to resume)

EXAMPLES
    ocrrr-cli ./screenshots                              local OCR, language detected
    ocrrr-cli ./raws --lang ko --format txt              Korean, plain text
    ocrrr-cli ./scans --model gemini-3.1-flash-lite --api-key KEY --epub
    ocrrr-cli ./screenshots --dry-run                    show the chunk plan only
    ocrrr-cli ./screenshots --chunks-only                split without OCR
    ocrrr-cli ./screenshots --cleanup-only --replace \"\\d+\" \"\" --backup
    ocrrr-cli --list-models                              local + cloud models
    ocrrr-cli --install-model ppocrv5-korean             download a model now
    ocrrr-cli --detect-language page.png                 print the detected language";

/// Source language codes accepted by `--lang`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum LangArg {
    Auto,
    #[value(alias = "korean")]
    Ko,
    #[value(alias = "japanese")]
    Ja,
    #[value(alias = "zh-cn", alias = "chinese")]
    Zh,
    #[value(name = "zh-tw", alias = "zh-hant")]
    ZhTw,
    #[value(alias = "english")]
    En,
    #[value(alias = "fr", alias = "de", alias = "es")]
    Latin,
    #[value(alias = "ru", alias = "uk")]
    Cyrillic,
    #[value(alias = "arabic")]
    Ar,
    #[value(alias = "greek")]
    El,
    #[value(alias = "thai")]
    Th,
    #[value(alias = "devanagari")]
    Hi,
    #[value(alias = "tamil")]
    Ta,
    #[value(alias = "telugu")]
    Te,
}

impl LangArg {
    pub fn language(self) -> Language {
        match self {
            LangArg::Auto => Language::Auto,
            LangArg::Ko => Language::Korean,
            LangArg::Ja => Language::Japanese,
            LangArg::Zh => Language::ChineseSimplified,
            LangArg::ZhTw => Language::ChineseTraditional,
            LangArg::En => Language::English,
            LangArg::Latin => Language::Latin,
            LangArg::Cyrillic => Language::Cyrillic,
            LangArg::Ar => Language::Arabic,
            LangArg::El => Language::Greek,
            LangArg::Th => Language::Thai,
            LangArg::Hi => Language::Devanagari,
            LangArg::Ta => Language::Tamil,
            LangArg::Te => Language::Telugu,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum FormatArg {
    Html,
    Txt,
    Md,
    Json,
}

impl FormatArg {
    pub fn output_format(self) -> OutputFormat {
        match self {
            FormatArg::Html => OutputFormat::Html,
            FormatArg::Txt => OutputFormat::Txt,
            FormatArg::Md => OutputFormat::Md,
            FormatArg::Json => OutputFormat::Json,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum GeminiLevel {
    Minimal,
    Low,
    Medium,
    High,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum OpenAiEffort {
    None,
    Low,
    Medium,
    High,
    Xhigh,
}

fn value_name<T: ValueEnum>(v: T) -> String {
    v.to_possible_value()
        .map(|p| p.get_name().to_string())
        .unwrap_or_default()
}

#[derive(Debug, Parser)]
#[command(
    name = "ocrrr-cli",
    version = ocrrr_core::VERSION,
    about = ABOUT,
    long_about = LONG_ABOUT,
    after_long_help = AFTER_LONG_HELP,
    max_term_width = 100
)]
pub struct Args {
    /// Image files or folders of images (folders are not searched recursively)
    #[arg(value_name = "INPUT")]
    pub inputs: Vec<PathBuf>,

    /// Directory for OCR Chunks / OCR Results (default: current directory)
    #[arg(long = "output-dir", visible_alias = "output_dir", value_name = "DIR")]
    pub output_dir: Option<PathBuf>,

    /// Job name: results go to <output-dir>/OCR Results/<job-name>/ (default: name of the input folder)
    #[arg(long, value_name = "NAME")]
    pub job_name: Option<String>,

    /// OCR model: "auto", a local model key (see --list-models), hf:<owner/name>, or a cloud model id
    #[arg(long, default_value = "auto", value_name = "MODEL")]
    pub model: String,

    /// Source language; "auto" detects it from the image and picks the local model
    #[arg(long, value_enum, default_value_t = LangArg::Auto, value_name = "LANG")]
    pub lang: LangArg,

    /// Local engine: do not use the text detector (read pages as plain text lines only)
    #[arg(long)]
    pub no_detector: bool,

    /// Where local models are stored (default: per-user data dir; env OCRRR_MODELS_DIR)
    #[arg(long, value_name = "DIR")]
    pub models_dir: Option<PathBuf>,

    /// List local models (installed state, size) and cloud models, then exit
    #[arg(long)]
    pub list_models: bool,

    /// Download a local model now (a key from --list-models, or hf:<owner/name>), then exit
    #[arg(long, value_name = "KEY|hf:ID")]
    pub install_model: Option<String>,

    /// Print the detected source language of an image, then exit
    #[arg(long, value_name = "IMAGE")]
    pub detect_language: Option<PathBuf>,

    /// API key for cloud models (default: env OCRRR_API_KEY or the provider's variable)
    #[arg(long, value_name = "KEY")]
    pub api_key: Option<String>,

    /// Google service-account JSON key file for google-cloud-vision (or env GOOGLE_APPLICATION_CREDENTIALS)
    #[arg(long, alias = "credentials-json", value_name = "FILE")]
    pub credentials: Option<PathBuf>,

    /// OpenAI-compatible base URL (blank = automatic route)
    #[arg(long, default_value = "", value_name = "URL")]
    pub base_url: String,

    /// LM Studio base URL
    #[arg(long, default_value = ocrrr_cloud::LMSTUDIO_BASE_URL, value_name = "URL")]
    pub lmstudio_url: String,

    /// Ollama base URL
    #[arg(long, default_value = ocrrr_cloud::OLLAMA_BASE_URL, value_name = "URL")]
    pub ollama_url: String,

    /// System prompt override for cloud models (blank = built-in)
    #[arg(long, default_value = "", value_name = "TEXT")]
    pub prompt: String,

    /// User prompt override for cloud models (blank = built-in)
    #[arg(long, default_value = "", value_name = "TEXT")]
    pub user_prompt: String,

    /// Output format
    #[arg(long, value_enum, default_value_t = FormatArg::Html, value_name = "FMT")]
    pub format: FormatArg,

    /// Parallel OCR request slots (worker threads)
    #[arg(long, default_value_t = 4, value_name = "N")]
    pub batch_size: usize,

    /// Seconds before filling the next request slot
    #[arg(
        long,
        default_value_t = 2.0,
        value_name = "SECS",
        allow_negative_numbers = true
    )]
    pub api_call_delay: f32,

    /// Model temperature (cloud)
    #[arg(
        long,
        default_value_t = 0.0,
        value_name = "T",
        allow_negative_numbers = true
    )]
    pub temperature: f32,

    /// Max generated tokens per chunk/request (cloud)
    #[arg(long, default_value_t = 8192, value_name = "N")]
    pub max_output_tokens: u32,

    /// Disable streaming for cloud OCR calls
    #[arg(long)]
    pub no_streaming: bool,

    /// Send thinking/reasoning parameters when the selected route supports them
    #[arg(long)]
    pub thinking: bool,

    /// Gemini thinking level when --thinking is enabled
    #[arg(long, value_enum, default_value_t = GeminiLevel::Minimal, value_name = "LEVEL")]
    pub gemini_thinking_level: GeminiLevel,

    /// OpenAI-compatible reasoning effort when --thinking is enabled
    #[arg(long, value_enum, default_value_t = OpenAiEffort::None, value_name = "EFFORT")]
    pub openai_thinking_effort: OpenAiEffort,

    /// Accepted for compatibility with the Python version; ignored
    #[arg(long, default_value_t = 0, hide = true, value_name = "US")]
    pub request_lock_microseconds: u64,

    /// Only split images into chunks; do not run OCR
    #[arg(long)]
    pub chunks_only: bool,

    /// Use existing chunk PNGs from a previous --chunks-only run instead of re-splitting
    #[arg(long)]
    pub use_chunks: bool,

    /// Print the chunk plan and estimated API calls without OCR
    #[arg(long)]
    pub dry_run: bool,

    /// Reprocess all images even if output already exists
    #[arg(long)]
    pub no_resume: bool,

    /// Export an EPUB after processing all images
    #[arg(long)]
    pub epub: bool,

    /// Skip romanized pinyin/pronunciation-only lines in the output
    #[arg(long)]
    pub skip_pinyin: bool,

    /// Skip broader Latin-only romanization/pronunciation lines in the output
    #[arg(long)]
    pub skip_romanization: bool,

    /// Fuzzy de-duplication of text repeated by chunk overlap
    #[arg(long)]
    pub cut_dedupe: bool,

    /// Retries before auto re-chunking a truncated chunk
    #[arg(long, default_value_t = 2, value_name = "N")]
    pub truncation_retries: u32,

    /// Regex replace rule applied after OCR (repeatable)
    #[arg(long, num_args = 2, value_names = ["PATTERN", "REPLACEMENT"], action = clap::ArgAction::Append)]
    pub replace: Vec<String>,

    /// Load cleanup rules from a JSON file (list of rules, or {"replacements": [[pattern, repl], ...]})
    #[arg(long, value_name = "FILE")]
    pub cleanup_file: Option<PathBuf>,

    /// Skip OCR: apply the cleanup rules to existing result files
    #[arg(long)]
    pub cleanup_only: bool,

    /// With --cleanup-only, keep the originals as *.bak
    #[arg(long)]
    pub backup: bool,

    /// Machine-readable progress: one JSON object per line on stdout
    #[arg(long)]
    pub json_events: bool,

    /// Print only errors and the final summary
    #[arg(short, long)]
    pub quiet: bool,

    /// More detail (-v settings and logs)
    #[arg(short, long, action = clap::ArgAction::Count)]
    pub verbose: u8,
}

impl Args {
    /// True for the modes that do not process images.
    #[cfg(test)]
    pub fn is_info_mode(&self) -> bool {
        self.list_models || self.install_model.is_some() || self.detect_language.is_some()
    }
}

/// Parse a cleanup-rules JSON document: a list of rules (objects, or `[pattern, replacement]`
/// pairs) or `{"replacements": [[pattern, replacement], ...]}`.
pub fn parse_cleanup_json(text: &str) -> Result<Vec<CleanupRule>> {
    fn rule_from(v: &serde_json::Value) -> Option<CleanupRule> {
        match v {
            serde_json::Value::Array(a) if a.len() >= 2 => Some(CleanupRule {
                pattern: a[0].as_str()?.to_string(),
                replacement: a[1].as_str()?.to_string(),
                enabled: true,
            }),
            serde_json::Value::Object(_) => serde_json::from_value(v.clone()).ok(),
            _ => None,
        }
    }
    let data: serde_json::Value = serde_json::from_str(text).context("invalid JSON")?;
    let items = match &data {
        serde_json::Value::Array(a) => a.clone(),
        serde_json::Value::Object(o) => o
            .get("replacements")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default(),
        _ => bail!("expected a JSON list or an object with \"replacements\""),
    };
    Ok(items.iter().filter_map(rule_from).collect())
}

/// Environment variable names (in order) holding the API key for `model`.
pub fn api_key_env_vars(model: &str, base_url: &str) -> Vec<&'static str> {
    let m = model.to_ascii_lowercase();
    let mut v = vec!["OCRRR_API_KEY"];
    let o_series = m.starts_with('o') && m.chars().nth(1).is_some_and(|c| c.is_ascii_digit());
    if m == ocrrr_cloud::GOOGLE_CLOUD_VISION_MODEL {
        v.push("GOOGLE_VISION_API_KEY");
    } else if m.starts_with("gemini") || m.starts_with("gemma") {
        v.push("GEMINI_API_KEY");
    } else if m.starts_with("claude") {
        v.push("ANTHROPIC_API_KEY");
    } else if m.starts_with("grok") || base_url.contains("x.ai") {
        v.push("XAI_API_KEY");
    } else if m.starts_with("gpt") || o_series || m.contains("openai") || !base_url.is_empty() {
        v.push("OPENAI_API_KEY");
    }
    v
}

/// Cloud models served from this machine need no key.
pub fn key_not_required(model: &str, base_url: &str) -> bool {
    let m = model.to_ascii_lowercase();
    if m.starts_with("lmstudio/") || m.starts_with("ollama/") {
        return true;
    }
    let b = base_url.to_ascii_lowercase();
    ["localhost", "127.0.0.1", "[::1]", "0.0.0.0"]
        .iter()
        .any(|h| b.contains(h))
}

/// Name for results derived from the inputs: the first input folder, or the folder of the first file.
pub fn derive_job_name(inputs: &[PathBuf]) -> String {
    let Some(first) = inputs.first() else {
        return "ocrrr".into();
    };
    let dir: PathBuf = if first.is_dir() || first.extension().is_none() {
        first.clone()
    } else {
        first.parent().map(Path::to_path_buf).unwrap_or_default()
    };
    let dir = if dir.as_os_str().is_empty() {
        PathBuf::from(".")
    } else {
        dir
    };
    let abs = std::fs::canonicalize(&dir).unwrap_or(dir);
    abs.file_name()
        .map(|n| n.to_string_lossy().to_string())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "ocrrr".into())
}

/// Map the arguments onto a [`Job`], parsing `--model` with `parse_model`
/// (`ModelChoice::parse` in production; a stub in tests, as the core stubs panic).
/// `env` looks up environment variables (injectable for tests).
pub fn build_job_with(
    args: &Args,
    parse_model: &dyn Fn(&str) -> ModelChoice,
    env: &dyn Fn(&str) -> Option<String>,
) -> Result<Job> {
    let mut cfg = PipelineConfig {
        model: parse_model(&args.model),
        language: args.lang.language(),
        use_detector: !args.no_detector,
        enable_dedupe: args.cut_dedupe,
        skip_pinyin_lines: args.skip_pinyin,
        skip_romanization_lines: args.skip_romanization,
        use_existing_chunks: args.use_chunks,
        resume_processing: !args.no_resume,
        dry_run: args.dry_run,
        export_epub: args.epub,
        output_format: args.format.output_format(),
        max_workers: args.batch_size.max(1),
        api_call_delay_seconds: args.api_call_delay.max(0.0),
        truncation_retries: args.truncation_retries,
        ..PipelineConfig::default()
    };

    // Cleanup rules: file first, then --replace pairs (as the Python did).
    let mut rules = Vec::new();
    if let Some(path) = &args.cleanup_file {
        match std::fs::read_to_string(path)
            .map_err(anyhow::Error::from)
            .and_then(|t| parse_cleanup_json(&t))
        {
            Ok(r) => rules.extend(r),
            Err(e) => eprintln!(
                "Warning: could not load cleanup file {}: {e:#}",
                path.display()
            ),
        }
    }
    for pair in args.replace.chunks(2) {
        if let [pattern, replacement] = pair {
            rules.push(CleanupRule {
                pattern: pattern.clone(),
                replacement: replacement.clone(),
                enabled: true,
            });
        }
    }
    cfg.cleanup_rules = rules;

    // Cloud settings.
    let cloud_model = match &cfg.model {
        ModelChoice::Cloud(id) => Some(id.clone()),
        _ => None,
    };
    let c = &mut cfg.cloud;
    c.temperature = args.temperature;
    c.max_output_tokens = args.max_output_tokens.max(1);
    c.streaming = !args.no_streaming;
    c.send_thinking_parameters = args.thinking;
    c.gemini_thinking_level = value_name(args.gemini_thinking_level);
    c.openai_thinking_effort = value_name(args.openai_thinking_effort);
    if !args.prompt.is_empty() {
        c.system_prompt = args.prompt.clone();
    }
    if !args.user_prompt.is_empty() {
        c.user_prompt = args.user_prompt.clone();
    }
    c.base_url = args.base_url.clone();
    if let Some(model) = &cloud_model {
        let lower = model.to_ascii_lowercase();
        if c.base_url.is_empty() && lower.starts_with("lmstudio/") {
            c.base_url = args.lmstudio_url.clone();
        }
        if c.base_url.is_empty() && lower.starts_with("ollama/") {
            c.base_url = args.ollama_url.clone();
        }
        let vars = api_key_env_vars(model, &c.base_url);
        let key = args
            .api_key
            .clone()
            .filter(|k| !k.is_empty())
            .or_else(|| vars.iter().filter_map(|v| env(v)).find(|k| !k.is_empty()));
        c.api_key = key.unwrap_or_default();
        let is_vision = lower == ocrrr_cloud::GOOGLE_CLOUD_VISION_MODEL;
        if is_vision {
            let cred = args
                .credentials
                .as_ref()
                .map(|p| p.to_string_lossy().to_string())
                .or_else(|| env("GOOGLE_APPLICATION_CREDENTIALS"));
            c.credentials_path = cred.unwrap_or_default();
        }
        let have_creds = is_vision && !c.credentials_path.is_empty();
        let processing = !args.chunks_only && !args.dry_run && !args.cleanup_only;
        if processing
            && !key_not_required(model, &c.base_url)
            && c.api_key.is_empty()
            && !have_creds
        {
            bail!(
                "no API key for {model}: pass --api-key KEY or set {}{}",
                vars.join(" / "),
                if is_vision {
                    " (or --credentials / GOOGLE_APPLICATION_CREDENTIALS)"
                } else {
                    ""
                }
            );
        }
    } else if let Some(k) = &args.api_key {
        c.api_key = k.clone();
    }

    let job_name = args
        .job_name
        .clone()
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| derive_job_name(&args.inputs));
    Ok(Job {
        inputs: args.inputs.clone(),
        output_dir: args
            .output_dir
            .clone()
            .unwrap_or_else(|| PathBuf::from(".")),
        job_name,
        config: cfg,
    })
}

/// Production entry: real model parsing and environment.
pub fn build_job(args: &Args) -> Result<Job> {
    build_job_with(args, &ModelChoice::parse, &|k| std::env::var(k).ok())
}

/// `<output-dir>/OCR Results/<job-name>`.
pub fn results_dir(job: &Job) -> PathBuf {
    job.output_dir
        .join(ocrrr_core::config::RESULTS_DIR_NAME)
        .join(&job.job_name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stub_model(s: &str) -> ModelChoice {
        match s {
            "auto" => ModelChoice::Auto,
            s if s.starts_with("hf:") => ModelChoice::Custom(s[3..].to_string()),
            s if s.starts_with("ppocrv5") => ModelChoice::Local(s.to_string()),
            s => ModelChoice::Cloud(s.to_string()),
        }
    }

    fn parse(argv: &[&str]) -> Args {
        let mut v = vec!["ocrrr"];
        v.extend_from_slice(argv);
        Args::try_parse_from(v).unwrap()
    }

    fn job(argv: &[&str], env: &[(&str, &str)]) -> Result<Job> {
        let a = parse(argv);
        let env: Vec<(String, String)> = env
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        build_job_with(&a, &stub_model, &|k| {
            env.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone())
        })
    }

    #[test]
    fn defaults_match_python() {
        let j = job(&["pics"], &[]).unwrap();
        let c = &j.config;
        assert_eq!(c.model, ModelChoice::Auto);
        assert_eq!(c.language, Language::Auto);
        assert!(c.use_detector);
        assert_eq!(c.max_workers, 4);
        assert_eq!(c.api_call_delay_seconds, 2.0);
        assert_eq!(c.truncation_retries, 2);
        assert!(c.resume_processing);
        assert!(!c.dry_run && !c.export_epub && !c.enable_dedupe);
        assert_eq!(c.output_format, OutputFormat::Html);
        assert_eq!(c.cloud.max_output_tokens, 8192);
        assert!(c.cloud.streaming);
        assert_eq!(c.cloud.temperature, 0.0);
        assert_eq!(c.cloud.gemini_thinking_level, "minimal");
        assert_eq!(c.cloud.openai_thinking_effort, "none");
        assert_eq!(j.output_dir, PathBuf::from("."));
        assert_eq!(j.inputs, vec![PathBuf::from("pics")]);
        assert_eq!(j.job_name, "pics");
    }

    #[test]
    fn flags_map_onto_config() {
        let j = job(
            &[
                "a",
                "b.png",
                "--output-dir",
                "out",
                "--job-name",
                "J",
                "--lang",
                "zh-tw",
                "--no-detector",
                "--format",
                "md",
                "--batch-size",
                "0",
                "--api-call-delay",
                "-3",
                "--no-resume",
                "--epub",
                "--skip-pinyin",
                "--skip-romanization",
                "--cut-dedupe",
                "--use-chunks",
                "--dry-run",
                "--truncation-retries",
                "5",
                "--temperature",
                "0.4",
                "--max-output-tokens",
                "100",
                "--no-streaming",
                "--thinking",
                "--gemini-thinking-level",
                "high",
                "--openai-thinking-effort",
                "xhigh",
                "--prompt",
                "SYS",
                "--user-prompt",
                "USR",
            ],
            &[],
        )
        .unwrap();
        let c = &j.config;
        assert_eq!(j.inputs.len(), 2);
        assert_eq!(j.output_dir, PathBuf::from("out"));
        assert_eq!(j.job_name, "J");
        assert_eq!(c.language, Language::ChineseTraditional);
        assert!(!c.use_detector);
        assert_eq!(c.output_format, OutputFormat::Md);
        assert_eq!(c.max_workers, 1);
        assert_eq!(c.api_call_delay_seconds, 0.0);
        assert!(
            !c.resume_processing
                && c.export_epub
                && c.skip_pinyin_lines
                && c.skip_romanization_lines
        );
        assert!(c.enable_dedupe && c.use_existing_chunks && c.dry_run);
        assert_eq!(c.truncation_retries, 5);
        assert!((c.cloud.temperature - 0.4).abs() < 1e-6);
        assert_eq!(c.cloud.max_output_tokens, 100);
        assert!(!c.cloud.streaming && c.cloud.send_thinking_parameters);
        assert_eq!(c.cloud.gemini_thinking_level, "high");
        assert_eq!(c.cloud.openai_thinking_effort, "xhigh");
        assert_eq!(c.cloud.system_prompt, "SYS");
        assert_eq!(c.cloud.user_prompt, "USR");
    }

    #[test]
    fn python_flag_spellings_still_work() {
        let a = parse(&["x", "--output_dir", "o", "--credentials-json", "c.json"]);
        assert_eq!(a.output_dir, Some(PathBuf::from("o")));
        assert_eq!(a.credentials, Some(PathBuf::from("c.json")));
        parse(&[
            "x",
            "--request-lock-microseconds",
            "50",
            "--lmstudio-url",
            "http://h/v1",
        ]);
    }

    #[test]
    fn replace_is_repeatable_pairs() {
        let j = job(
            &["x", "--replace", "a+", "b", "--replace", "第\\d+页", ""],
            &[],
        )
        .unwrap();
        let r = &j.config.cleanup_rules;
        assert_eq!(r.len(), 2);
        assert_eq!(
            (r[0].pattern.as_str(), r[0].replacement.as_str()),
            ("a+", "b")
        );
        assert_eq!(r[1].replacement, "");
        assert!(r.iter().all(|r| r.enabled));
        assert!(Args::try_parse_from(["ocrrr", "x", "--replace", "only-one"]).is_err());
    }

    #[test]
    fn cleanup_file_formats() {
        let a = parse_cleanup_json(r#"[{"pattern":"a","replacement":"b"},{"pattern":"c","replacement":"d","enabled":false}]"#).unwrap();
        assert_eq!(a.len(), 2);
        assert!(a[0].enabled && !a[1].enabled);
        let b = parse_cleanup_json(r#"{"replacements":[["x","y"],["z","w"]]}"#).unwrap();
        assert_eq!(b.len(), 2);
        assert_eq!(b[1].pattern, "z");
        assert!(parse_cleanup_json("nope").is_err());

        let dir = std::env::temp_dir().join(format!("ocrrr-cli-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("rules.json");
        std::fs::write(&f, r#"{"replacements":[["p","q"]]}"#).unwrap();
        let j = job(
            &[
                "x",
                "--cleanup-file",
                f.to_str().unwrap(),
                "--replace",
                "m",
                "n",
            ],
            &[],
        )
        .unwrap();
        assert_eq!(j.config.cleanup_rules.len(), 2);
        assert_eq!(j.config.cleanup_rules[0].pattern, "p");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn cloud_key_from_flag_or_env() {
        let j = job(
            &["x", "--model", "gemini-3.1-flash-lite", "--api-key", "K"],
            &[("GEMINI_API_KEY", "E")],
        )
        .unwrap();
        assert_eq!(j.config.cloud.api_key, "K");
        let j = job(
            &["x", "--model", "gemini-3.1-flash-lite"],
            &[("OPENAI_API_KEY", "O"), ("GEMINI_API_KEY", "G")],
        )
        .unwrap();
        assert_eq!(j.config.cloud.api_key, "G");
        let j = job(
            &["x", "--model", "gpt-4o"],
            &[("OPENAI_API_KEY", "O"), ("OCRRR_API_KEY", "R")],
        )
        .unwrap();
        assert_eq!(j.config.cloud.api_key, "R");
        let j = job(
            &["x", "--model", "claude-sonnet-4-5"],
            &[("ANTHROPIC_API_KEY", "A")],
        )
        .unwrap();
        assert_eq!(j.config.cloud.api_key, "A");
        let j = job(&["x", "--model", "grok-4"], &[("XAI_API_KEY", "X")]).unwrap();
        assert_eq!(j.config.cloud.api_key, "X");
        let j = job(
            &["x", "--model", "google-cloud-vision"],
            &[("GOOGLE_APPLICATION_CREDENTIALS", "c.json")],
        )
        .unwrap();
        assert_eq!(j.config.cloud.credentials_path, "c.json");
    }

    #[test]
    fn missing_key_is_an_error_only_when_needed() {
        assert!(job(&["x", "--model", "gpt-4o"], &[]).is_err());
        assert!(job(&["x", "--model", "gpt-4o", "--dry-run"], &[]).is_ok());
        assert!(job(&["x", "--model", "gpt-4o", "--chunks-only"], &[]).is_ok());
        assert!(job(&["x", "--model", "lmstudio/default"], &[]).is_ok());
        assert!(job(&["x", "--model", "ollama/llama3.2-vision"], &[]).is_ok());
        assert!(job(
            &[
                "x",
                "--model",
                "m",
                "--base-url",
                "http://localhost:8080/v1"
            ],
            &[]
        )
        .is_ok());
        assert!(job(&["x", "--model", "ppocrv5-korean"], &[]).is_ok());
        assert!(job(&["x"], &[]).is_ok());
    }

    #[test]
    fn local_server_urls() {
        let j = job(&["x", "--model", "lmstudio/default"], &[]).unwrap();
        assert_eq!(j.config.cloud.base_url, ocrrr_cloud::LMSTUDIO_BASE_URL);
        let j = job(
            &["x", "--model", "ollama/v", "--ollama-url", "http://o:1/v1"],
            &[],
        )
        .unwrap();
        assert_eq!(j.config.cloud.base_url, "http://o:1/v1");
        let j = job(
            &["x", "--model", "ollama/v", "--base-url", "http://b/v1"],
            &[],
        )
        .unwrap();
        assert_eq!(j.config.cloud.base_url, "http://b/v1");
    }

    #[test]
    fn model_choices_and_language_codes() {
        let j = job(&["x", "--model", "hf:owner/name"], &[]).unwrap();
        assert_eq!(j.config.model, ModelChoice::Custom("owner/name".into()));
        let j = job(&["x", "--model", "ppocrv5-korean", "--lang", "ko"], &[]).unwrap();
        assert_eq!(j.config.model, ModelChoice::Local("ppocrv5-korean".into()));
        for (code, lang) in [
            ("auto", Language::Auto),
            ("ko", Language::Korean),
            ("ja", Language::Japanese),
            ("zh", Language::ChineseSimplified),
            ("zh-tw", Language::ChineseTraditional),
            ("en", Language::English),
            ("latin", Language::Latin),
            ("cyrillic", Language::Cyrillic),
            ("ar", Language::Arabic),
            ("el", Language::Greek),
            ("th", Language::Thai),
            ("hi", Language::Devanagari),
            ("ta", Language::Tamil),
            ("te", Language::Telugu),
        ] {
            let a = parse(&["x", "--lang", code]);
            assert_eq!(a.lang.language(), lang, "{code}");
        }
        assert!(Args::try_parse_from(["ocrrr", "x", "--lang", "klingon"]).is_err());
    }

    #[test]
    fn info_modes_need_no_inputs() {
        assert!(parse(&["--list-models"]).is_info_mode());
        assert!(parse(&["--install-model", "hf:a/b"]).is_info_mode());
        assert!(parse(&["--detect-language", "p.png"]).is_info_mode());
        assert!(!parse(&["x"]).is_info_mode());
    }

    #[test]
    fn job_name_derivation() {
        assert_eq!(derive_job_name(&[PathBuf::from("some/dir/pages")]), "pages");
        assert_eq!(
            derive_job_name(&[PathBuf::from("some/dir/page1.png")]),
            "dir"
        );
        assert_eq!(derive_job_name(&[]), "ocrrr");
    }

    #[test]
    fn results_dir_layout() {
        let j = job(&["in", "--output-dir", "o", "--job-name", "J"], &[]).unwrap();
        assert_eq!(
            results_dir(&j),
            PathBuf::from("o").join("OCR Results").join("J")
        );
    }
}
