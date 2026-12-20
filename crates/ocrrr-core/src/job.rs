//! Running a batch job.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use crate::config::PipelineConfig;
use crate::output::CleanupRule;

/// A batch: images (files or folders, expanded by [`collect_images`]) into `output_dir`.
#[derive(Debug, Clone)]
pub struct Job {
    pub inputs: Vec<PathBuf>,
    pub output_dir: PathBuf,
    /// Results go to `<output_dir>/OCR Results/<job_name>/`; empty = derived from the inputs.
    pub job_name: String,
    pub config: PipelineConfig,
}

/// Things a running job reports (the GUI shows them, the CLI prints them).
#[derive(Debug, Clone)]
pub enum Event {
    Log(String),
    /// Streamed model text for the current chunk.
    Stream(String),
    /// Images finished / total.
    Progress { done: usize, total: usize },
    /// A model file download in progress.
    Download { file: String, done: u64, total: Option<u64> },
    ImageDone { image: PathBuf, output: PathBuf },
    ImageFailed { image: PathBuf, error: String },
}

#[derive(Debug, Clone, Default)]
pub struct JobSummary {
    pub processed: usize,
    pub skipped: usize,
    pub failed: usize,
    pub outputs: Vec<PathBuf>,
    pub epub: Option<PathBuf>,
}

#[derive(Debug, Clone, Default)]
pub struct DryRunPlan {
    /// (image, chunk count, chunk ranges y0..y1)
    pub images: Vec<(PathBuf, Vec<(u32, u32)>)>,
    pub total_chunks: usize,
    /// Requests a cloud model would make (0 for local models).
    pub api_calls: usize,
    pub skipped_by_resume: usize,
}

/// Image files in the given files/folders (folders non-recursive, natural sort, known exts).
pub fn collect_images(inputs: &[PathBuf]) -> Vec<PathBuf> {
    let _ = inputs;
    todo!("collect_images")
}

/// Run the job. `cancel` stops it between chunks. `events` may be called from worker threads.
pub fn run_job(job: &Job, cancel: &AtomicBool, events: &(dyn Fn(Event) + Sync)) -> anyhow::Result<JobSummary> {
    let _ = (job, cancel, events);
    todo!("run_job")
}

/// What `run_job` would do, without OCR or API calls.
pub fn dry_run(job: &Job) -> anyhow::Result<DryRunPlan> {
    let _ = job;
    todo!("dry_run")
}

/// Split images into chunk PNGs under `OCR Chunks/<job>/<image>/` without OCR.
pub fn chunk_only(job: &Job, events: &(dyn Fn(Event) + Sync)) -> anyhow::Result<Vec<PathBuf>> {
    let _ = (job, events);
    todo!("chunk_only")
}

/// Apply cleanup rules to existing result files in `results_dir` (backups as `*.bak` when asked).
/// Returns the number of files changed.
pub fn cleanup_only(results_dir: &Path, rules: &[CleanupRule], backup: bool) -> anyhow::Result<usize> {
    let _ = (results_dir, rules, backup);
    todo!("cleanup_only")
}
