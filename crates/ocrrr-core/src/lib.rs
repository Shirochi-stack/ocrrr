//! The ocrrr batch pipeline, shared by the CLI and the GUI: a port of the job half of the
//! Python `ocr_pipeline.py` (image collection, smart line-aware chunking with overlap fallback,
//! parallel OCR with delays, truncation retries and re-chunking, resume via `progress.json`,
//! dry run, chunks-only, output formats html/txt/md/json, dedupe, pinyin/romanization filters,
//! text cleanup rules, cleanup-only with backups, EPUB export) plus the local OCR engine and
//! app settings (config, profiles, custom models, encrypted API key) from `gui.py`.

pub mod chunking;
pub mod config;
pub mod job;
pub mod local;
pub mod output;
pub mod progress;
pub mod settings;

pub use config::{ModelChoice, OutputFormat, PipelineConfig};
pub use job::{
    chunk_only, cleanup_only, collect_images, dry_run, run_job, run_job_with, run_job_with_local,
    ChunkOcr, ChunkText, CloudEngine, DryRunPlan, Event, Job, JobSummary, LocalEngine,
};
pub use local::{LocalOcr, ModelStatus};
pub use ocrrr_models::Language;
pub use output::{export_epub, CleanupRule};
pub use settings::{set_config_dir, AppSettings, Profile};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
