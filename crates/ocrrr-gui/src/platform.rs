//! Native file dialogs and "open with the system" (desktop). On Android there are no dialogs:
//! the UI offers text fields for paths instead (see [`HAS_DIALOGS`]).

use std::path::{Path, PathBuf};

/// True when native file dialogs exist.
pub const HAS_DIALOGS: bool = cfg!(not(target_os = "android"));

#[cfg(not(target_os = "android"))]
mod imp {
    use super::*;

    pub fn pick_files(dir: Option<&Path>) -> Vec<PathBuf> {
        let mut d = rfd::FileDialog::new().add_filter("Images", &["png", "jpg", "jpeg", "webp", "gif", "bmp"]);
        if let Some(dir) = dir {
            d = d.set_directory(dir);
        }
        d.pick_files().unwrap_or_default()
    }

    pub fn pick_folder(dir: Option<&Path>) -> Option<PathBuf> {
        let mut d = rfd::FileDialog::new();
        if let Some(dir) = dir {
            d = d.set_directory(dir);
        }
        d.pick_folder()
    }

    pub fn pick_json() -> Option<PathBuf> {
        rfd::FileDialog::new().add_filter("JSON files", &["json"]).pick_file()
    }

    pub fn save_json(name: &str) -> Option<PathBuf> {
        rfd::FileDialog::new().add_filter("JSON files", &["json"]).set_file_name(name).save_file()
    }

    pub fn open(path: &Path) -> Result<(), String> {
        opener::open(path).map_err(|e| e.to_string())
    }
}

#[cfg(target_os = "android")]
mod imp {
    use super::*;

    pub fn pick_files(_dir: Option<&Path>) -> Vec<PathBuf> {
        Vec::new()
    }
    pub fn pick_folder(_dir: Option<&Path>) -> Option<PathBuf> {
        None
    }
    pub fn pick_json() -> Option<PathBuf> {
        None
    }
    pub fn save_json(_name: &str) -> Option<PathBuf> {
        None
    }
    pub fn open(_path: &Path) -> Result<(), String> {
        Err("Opening files is not supported on Android: use a file manager.".into())
    }
}

pub use imp::*;

/// Open `path` (file or folder) with the system default program and report problems as text.
pub fn open_path(path: &Path) -> Result<(), String> {
    if !path.exists() {
        return Err(format!("{} does not exist", path.display()));
    }
    open(path)
}

/// A good folder to start text-field path entry in on Android / a sensible default elsewhere.
pub fn default_browse_dir() -> String {
    if cfg!(target_os = "android") {
        if let Ok(p) = std::env::var("OCRRR_EXTERNAL_DIR") {
            if !p.is_empty() {
                return p;
            }
        }
        return "/sdcard/Pictures".to_string();
    }
    String::new()
}
