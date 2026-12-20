//! Resume state: `progress.json` in the job's results folder (port of `_load_progress` /
//! `_save_progress`; same file format, so Python jobs resume).
//!
//! Format: `{"completed": ["image_a", "image_b"]}` (sorted, 2-space indent, UTF-8).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

pub const PROGRESS_FILE: &str = "progress.json";

pub fn progress_path(results_dir: &Path) -> PathBuf {
    results_dir.join(PROGRESS_FILE)
}

/// Completed image names; empty when the file is missing or unreadable.
pub fn load_progress(results_dir: &Path) -> BTreeSet<String> {
    let Ok(text) = std::fs::read_to_string(progress_path(results_dir)) else {
        return BTreeSet::new();
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
        return BTreeSet::new();
    };
    value
        .get("completed")
        .and_then(|c| c.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// Write the completed set.
pub fn write_progress(results_dir: &Path, completed: &BTreeSet<String>) -> std::io::Result<()> {
    std::fs::create_dir_all(results_dir)?;
    let value = serde_json::json!({ "completed": completed });
    let text = serde_json::to_string_pretty(&value).expect("json");
    let path = progress_path(results_dir);
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, &path)
}

/// Add `image_base` to the completed set on disk.
pub fn save_progress(results_dir: &Path, image_base: &str) -> std::io::Result<()> {
    let mut completed = load_progress(results_dir);
    completed.insert(image_base.to_string());
    write_progress(results_dir, &completed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_format() {
        let dir = tempfile::tempdir().unwrap();
        assert!(load_progress(dir.path()).is_empty());
        save_progress(dir.path(), "b").unwrap();
        save_progress(dir.path(), "a").unwrap();
        save_progress(dir.path(), "한국어").unwrap();
        save_progress(dir.path(), "a").unwrap();
        let set = load_progress(dir.path());
        assert_eq!(
            set.iter().cloned().collect::<Vec<_>>(),
            vec!["a", "b", "한국어"]
        );
        let text = std::fs::read_to_string(progress_path(dir.path())).unwrap();
        assert_eq!(
            text,
            "{\n  \"completed\": [\n    \"a\",\n    \"b\",\n    \"한국어\"\n  ]\n}"
        );
    }

    #[test]
    fn reads_python_file_and_survives_garbage() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            progress_path(dir.path()),
            "{\n  \"completed\": [\n    \"x\"\n  ]\n}",
        )
        .unwrap();
        assert!(load_progress(dir.path()).contains("x"));
        std::fs::write(progress_path(dir.path()), "not json").unwrap();
        assert!(load_progress(dir.path()).is_empty());
        std::fs::write(progress_path(dir.path()), "{\"other\": 1}").unwrap();
        assert!(load_progress(dir.path()).is_empty());
    }
}
