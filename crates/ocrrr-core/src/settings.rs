//! App settings (port of `gui.py`'s config: last-used options, profiles, custom models, API key
//! stored encrypted with a local key file), saved as JSON in the config dir.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::config::PipelineConfig;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    pub name: String,
    pub config: PipelineConfig,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub config: PipelineConfig,
    pub output_dir: String,
    pub job_name: String,
    pub inputs: Vec<String>,
    /// Extra model ids the user added (cloud ids or `hf:` ids).
    pub custom_models: Vec<String>,
    pub profiles: Vec<Profile>,
    /// API key, encrypted (never stored in plain text).
    pub api_key_encrypted: String,
    pub dark_mode: bool,
}

impl AppSettings {
    /// `<config dir>/ocrrr/settings.json`.
    pub fn path() -> PathBuf {
        todo!("AppSettings::path")
    }
    pub fn load() -> Self {
        todo!("AppSettings::load")
    }
    pub fn save(&self) -> anyhow::Result<()> {
        todo!("AppSettings::save")
    }
    pub fn api_key(&self) -> String {
        todo!("AppSettings::api_key")
    }
    pub fn set_api_key(&mut self, key: &str) {
        let _ = key;
        todo!("AppSettings::set_api_key")
    }
}
