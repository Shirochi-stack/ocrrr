//! Output: blocks to html/txt/md/json, dedupe, pinyin/romanization filters, cleanup rules,
//! EPUB export (port of the Python helpers of the same names).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CleanupRule {
    pub pattern: String,
    pub replacement: String,
    #[serde(default = "yes")]
    pub enabled: bool,
}

fn yes() -> bool {
    true
}

/// Combine the job's result files into `<results_dir>/<job_name>.epub`.
pub fn export_epub(results_dir: &Path, job_name: &str) -> anyhow::Result<PathBuf> {
    let _ = (results_dir, job_name);
    todo!("export_epub")
}
