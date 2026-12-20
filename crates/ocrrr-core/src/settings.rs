//! App settings (port of `gui.py`'s config: last-used options, profiles, custom models, API key
//! stored encrypted with a local key file), saved as JSON in the config dir.
//!
//! The API key is encrypted with AES-256-GCM. The 32-byte key is random and lives in
//! `<config dir>/ocrrr/settings.key` (created on first use, owner-only on Unix), like the
//! Fernet `config.key` of the Python GUI. The file holds `v1:` + base64(nonce || ciphertext).
//! API keys are never written in plain text: `settings.json` carries only
//! `api_key_encrypted`, and `config.cloud.api_key` (in the settings and in every profile) is
//! blanked on save.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use aes_gcm::aead::{Aead, AeadCore, KeyInit, OsRng};
use aes_gcm::{Aes256Gcm, Key, Nonce};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use serde::{Deserialize, Serialize};

use crate::config::PipelineConfig;

static CONFIG_DIR: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Use `dir` instead of `dirs::config_dir()` (Android, tests, portable installs): settings go
/// to `<dir>/ocrrr/settings.json`.
pub fn set_config_dir(path: impl Into<PathBuf>) {
    *CONFIG_DIR.lock().unwrap() = Some(path.into());
}

/// `<config dir>/ocrrr`.
pub fn config_dir() -> PathBuf {
    let base = CONFIG_DIR
        .lock()
        .unwrap()
        .clone()
        .or_else(dirs::config_dir)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("ocrrr")
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    pub name: String,
    pub config: PipelineConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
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
    /// Dark theme (the default; the user can switch to light).
    pub dark_mode: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            config: PipelineConfig::default(),
            output_dir: String::new(),
            job_name: String::new(),
            inputs: Vec::new(),
            custom_models: Vec::new(),
            profiles: Vec::new(),
            api_key_encrypted: String::new(),
            dark_mode: true,
        }
    }
}

const PREFIX: &str = "v1:";

fn load_or_create_key(key_path: &Path) -> anyhow::Result<Key<Aes256Gcm>> {
    if let Ok(text) = std::fs::read_to_string(key_path) {
        if let Ok(bytes) = B64.decode(text.trim()) {
            if bytes.len() == 32 {
                return Ok(*Key::<Aes256Gcm>::from_slice(&bytes));
            }
        }
    }
    let key = Aes256Gcm::generate_key(OsRng);
    if let Some(parent) = key_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(key_path, B64.encode(key))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(key_path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(key)
}

/// Encrypt `plain` with the key in `key_path` (created if missing). Empty stays empty.
pub fn encrypt_with(plain: &str, key_path: &Path) -> anyhow::Result<String> {
    if plain.is_empty() {
        return Ok(String::new());
    }
    let cipher = Aes256Gcm::new(&load_or_create_key(key_path)?);
    let nonce = Aes256Gcm::generate_nonce(&mut OsRng);
    let ct = cipher
        .encrypt(&nonce, plain.as_bytes())
        .map_err(|e| anyhow::anyhow!("encryption failed: {e}"))?;
    let mut blob = nonce.to_vec();
    blob.extend(ct);
    Ok(format!("{PREFIX}{}", B64.encode(blob)))
}

/// Decrypt a value from [`encrypt_with`]; `None` when it is not decryptable with this key.
pub fn decrypt_with(encrypted: &str, key_path: &Path) -> Option<String> {
    let data = encrypted.strip_prefix(PREFIX)?;
    let blob = B64.decode(data.trim()).ok()?;
    if blob.len() < 12 + 16 {
        return None;
    }
    let key = load_or_create_key(key_path).ok()?;
    let cipher = Aes256Gcm::new(&key);
    let plain = cipher
        .decrypt(Nonce::from_slice(&blob[..12]), &blob[12..])
        .ok()?;
    String::from_utf8(plain).ok()
}

impl AppSettings {
    /// `<config dir>/ocrrr/settings.json`.
    pub fn path() -> PathBuf {
        config_dir().join("settings.json")
    }

    /// `<config dir>/ocrrr/settings.key`.
    pub fn key_path() -> PathBuf {
        config_dir().join("settings.key")
    }

    /// Settings from the default path; defaults when missing or unreadable.
    pub fn load() -> Self {
        Self::load_from(&Self::path(), &Self::key_path())
    }

    pub fn save(&self) -> anyhow::Result<()> {
        self.save_to(&Self::path())
    }

    /// The decrypted API key ("" when none or undecryptable).
    pub fn api_key(&self) -> String {
        self.api_key_at(&Self::key_path())
    }

    /// Encrypt and remember `key` (also placed in `config.cloud.api_key` for the running job).
    /// If the key file cannot be written the key is kept in memory only.
    pub fn set_api_key(&mut self, key: &str) {
        self.set_api_key_at(key, &Self::key_path());
    }

    // -- explicit-path variants (used by the above and by tests) --------------------------------

    pub fn load_from(path: &Path, key_path: &Path) -> Self {
        let mut s: AppSettings = std::fs::read_to_string(path)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        s.config.cloud.api_key = s.api_key_at(key_path);
        for p in &mut s.profiles {
            p.config.cloud.api_key.clear();
        }
        s
    }

    pub fn save_to(&self, path: &Path) -> anyhow::Result<()> {
        let mut clean = self.clone();
        clean.config.cloud.api_key.clear();
        for p in &mut clean.profiles {
            p.config.cloud.api_key.clear();
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let text = serde_json::to_string_pretty(&clean)?;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, text)?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    }

    pub fn api_key_at(&self, key_path: &Path) -> String {
        decrypt_with(&self.api_key_encrypted, key_path).unwrap_or_default()
    }

    pub fn set_api_key_at(&mut self, key: &str, key_path: &Path) {
        self.config.cloud.api_key = key.to_string();
        self.api_key_encrypted = encrypt_with(key, key_path).unwrap_or_default();
    }

    // -- profiles ------------------------------------------------------------------------------

    pub fn profile(&self, name: &str) -> Option<&Profile> {
        self.profiles.iter().find(|p| p.name == name)
    }

    /// Save (or replace) a profile; API keys are never part of a profile.
    pub fn save_profile(&mut self, name: &str, config: &PipelineConfig) {
        let mut config = config.clone();
        config.cloud.api_key.clear();
        match self.profiles.iter_mut().find(|p| p.name == name) {
            Some(p) => p.config = config,
            None => self.profiles.push(Profile {
                name: name.to_string(),
                config,
            }),
        }
        self.profiles.sort_by_key(|p| p.name.to_lowercase());
    }

    pub fn delete_profile(&mut self, name: &str) -> bool {
        let before = self.profiles.len();
        self.profiles.retain(|p| p.name != name);
        self.profiles.len() != before
    }

    /// A profile applied on top of the current config, keeping the API key and credentials path.
    pub fn apply_profile(&mut self, name: &str) -> bool {
        let Some(profile) = self.profile(name).cloned() else {
            return false;
        };
        let key = self.config.cloud.api_key.clone();
        let creds = self.config.cloud.credentials_path.clone();
        self.config = profile.config;
        self.config.cloud.api_key = key;
        self.config.cloud.credentials_path = creds;
        true
    }

    /// Add a custom model id (kept unique, trimmed).
    pub fn add_custom_model(&mut self, id: &str) {
        let id = id.trim();
        if !id.is_empty() && !self.custom_models.iter().any(|m| m == id) {
            self.custom_models.push(id.to_string());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{ModelChoice, OutputFormat};

    #[test]
    fn api_key_round_trip_and_not_plain() {
        let dir = tempfile::tempdir().unwrap();
        let (sp, kp) = (
            dir.path().join("settings.json"),
            dir.path().join("settings.key"),
        );
        let mut s = AppSettings::default();
        s.set_api_key_at("sk-secret-123", &kp);
        assert!(s.api_key_encrypted.starts_with("v1:"));
        assert!(!s.api_key_encrypted.contains("secret"));
        s.save_to(&sp).unwrap();
        let on_disk = std::fs::read_to_string(&sp).unwrap();
        assert!(
            !on_disk.contains("sk-secret-123"),
            "plain key leaked to settings.json"
        );
        assert!(kp.exists());
        let loaded = AppSettings::load_from(&sp, &kp);
        assert_eq!(loaded.api_key_at(&kp), "sk-secret-123");
        assert_eq!(loaded.config.cloud.api_key, "sk-secret-123");
    }

    #[test]
    fn nonces_differ_and_tampering_fails() {
        let dir = tempfile::tempdir().unwrap();
        let kp = dir.path().join("k");
        let a = encrypt_with("same", &kp).unwrap();
        let b = encrypt_with("same", &kp).unwrap();
        assert_ne!(a, b);
        assert_eq!(decrypt_with(&a, &kp).as_deref(), Some("same"));
        let mut bad = a.clone();
        bad.pop();
        bad.push(if a.ends_with('A') { 'B' } else { 'A' });
        assert!(decrypt_with(&bad, &kp).is_none());
        // a different key file cannot decrypt
        let other = dir.path().join("k2");
        assert!(decrypt_with(&a, &other).is_none());
        assert_eq!(encrypt_with("", &kp).unwrap(), "");
        assert!(decrypt_with("not encrypted", &kp).is_none());
    }

    #[test]
    fn settings_round_trip_with_profiles() {
        let dir = tempfile::tempdir().unwrap();
        let (sp, kp) = (
            dir.path().join("a/settings.json"),
            dir.path().join("a/settings.key"),
        );
        let mut s = AppSettings {
            output_dir: "C:/out".into(),
            ..AppSettings::default()
        };
        s.inputs = vec!["a".into(), "b".into()];
        assert!(s.dark_mode, "dark is the default theme");
        s.dark_mode = false;
        s.add_custom_model("hf:owner/name");
        s.add_custom_model("hf:owner/name");
        s.config.model = ModelChoice::Custom("owner/name".into());
        s.config.output_format = OutputFormat::Json;
        s.set_api_key_at("k", &kp);
        let mut cfg = s.config.clone();
        cfg.max_workers = 9;
        s.save_profile("zeta", &cfg);
        s.save_profile("Alpha", &cfg);
        assert!(s.profiles.iter().all(|p| p.config.cloud.api_key.is_empty()));
        s.save_to(&sp).unwrap();
        let l = AppSettings::load_from(&sp, &kp);
        assert_eq!(l.output_dir, "C:/out");
        assert_eq!(l.custom_models, vec!["hf:owner/name"]);
        assert_eq!(
            l.profiles
                .iter()
                .map(|p| p.name.as_str())
                .collect::<Vec<_>>(),
            vec!["Alpha", "zeta"]
        );
        assert_eq!(l.config.model, ModelChoice::Custom("owner/name".into()));
        assert_eq!(l.config.output_format, OutputFormat::Json);
        assert!(!l.dark_mode);
        let mut l = l;
        l.config.max_workers = 1;
        assert!(l.apply_profile("zeta"));
        assert_eq!(l.config.max_workers, 9);
        assert_eq!(
            l.config.cloud.api_key, "k",
            "api key survives applying a profile"
        );
        assert!(l.delete_profile("zeta") && !l.delete_profile("zeta"));
        assert!(!l.apply_profile("zeta"));
    }

    #[test]
    fn missing_or_corrupt_file_gives_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let (sp, kp) = (dir.path().join("s.json"), dir.path().join("k"));
        let d = AppSettings::load_from(&sp, &kp);
        assert!(d.profiles.is_empty());
        std::fs::write(&sp, "{broken").unwrap();
        assert!(AppSettings::load_from(&sp, &kp).output_dir.is_empty());
        // partial files keep defaults for the rest
        std::fs::write(&sp, r#"{"output_dir":"x","config":{"max_workers":7}}"#).unwrap();
        let l = AppSettings::load_from(&sp, &kp);
        assert_eq!(l.output_dir, "x");
        assert_eq!(l.config.max_workers, 7);
        assert_eq!(l.config.target_chunk_height, 1200);
    }

    #[test]
    fn config_dir_override() {
        // the only test touching the global override
        let dir = tempfile::tempdir().unwrap();
        set_config_dir(dir.path());
        assert_eq!(
            AppSettings::path(),
            dir.path().join("ocrrr").join("settings.json")
        );
        let mut s = AppSettings::load();
        s.set_api_key("abc");
        s.job_name = "job".into();
        s.save().unwrap();
        let l = AppSettings::load();
        assert_eq!(l.api_key(), "abc");
        assert_eq!(l.job_name, "job");
    }
}
