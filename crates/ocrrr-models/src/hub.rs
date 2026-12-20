//! The model store: verified Hugging Face downloads with a `ready.json` cache.
//!
//! Port of the download half of NovelDB's `OnnxPageOcr.kt`. Layout: `<root>/<key>/` holds the
//! downloaded files (named after their repo path with unsafe characters replaced) and a
//! `ready.json` `{ "repo": ..., "listing": { path: { size, sha256 } } }`. When `ready.json` is
//! present the listing comes from it and no network is touched for files already on disk.

use std::collections::{BTreeMap, HashMap};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use regex::Regex;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::registry::{detector_by_key, model_by_key};
use crate::{DetectorSpec, ModelError, ModelSpec, Result};

/// Base URL of Hugging Face; override with the `OCRRR_HF_ENDPOINT` environment variable (mirrors).
pub const DEFAULT_HF_ENDPOINT: &str = "https://huggingface.co";

/// Progress of one file download.
#[derive(Debug, Clone)]
pub struct DownloadProgress {
    /// `repo/path` of the file.
    pub file: String,
    pub done: u64,
    pub total: Option<u64>,
}

/// An installed recognizer: the `.onnx` file and its character list (`["blank"] + dict + [" "]`).
#[derive(Debug, Clone)]
pub struct InstalledRecognizer {
    pub spec: ModelSpec,
    pub model_path: PathBuf,
    pub characters: Vec<String>,
}

/// Size and sha256 (LFS) of one repo file, as the Hugging Face listing reports them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileInfo {
    pub size: Option<u64>,
    pub sha256: Option<String>,
}

/// path -> info of a repo's files.
pub type Listing = BTreeMap<String, FileInfo>;

// ---------------------------------------------------------------------------------------------
// HTTP abstraction (so tests can fake Hugging Face)
// ---------------------------------------------------------------------------------------------

/// An HTTP response: status and a body stream.
pub struct HttpResponse {
    pub status: u16,
    pub body: Box<dyn Read + Send>,
}

/// The one HTTP operation the store needs: a GET that follows redirects and reports the status
/// without turning 4xx/5xx into errors.
pub trait Http: Send + Sync {
    fn get(&self, url: &str) -> Result<HttpResponse>;
}

/// The real client: ureq with rustls (ring) and the bundled web PKI roots.
pub struct UreqHttp {
    agent: ureq::Agent,
}

impl UreqHttp {
    #[allow(deprecated)] // the ring provider without post-quantum key exchange is all we need (and builds everywhere)
    pub fn new() -> Self {
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let tls = ureq::tls::TlsConfig::builder()
            .provider(ureq::tls::TlsProvider::Rustls)
            .unversioned_rustls_crypto_provider(provider)
            .build();
        let config = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_connect(Some(Duration::from_secs(30)))
            .timeout_recv_response(Some(Duration::from_secs(60)))
            .user_agent("ocrrr")
            .tls_config(tls)
            .build();
        Self {
            agent: config.into(),
        }
    }
}

impl Default for UreqHttp {
    fn default() -> Self {
        Self::new()
    }
}

impl Http for UreqHttp {
    fn get(&self, url: &str) -> Result<HttpResponse> {
        let response = self
            .agent
            .get(url)
            .call()
            .map_err(|e| ModelError::Download(e.to_string()))?;
        let status = response.status().as_u16();
        let reader = response.into_body().into_reader();
        Ok(HttpResponse {
            status,
            body: Box::new(reader),
        })
    }
}

// ---------------------------------------------------------------------------------------------
// Listing parsing
// ---------------------------------------------------------------------------------------------

/// Parse the `siblings` of a `/api/models/{repo}/revision/main?blobs=true` answer. LFS size and
/// sha256 win over the plain `size`.
pub fn parse_hf_listing(body: &str) -> Result<Listing> {
    let json: Value = serde_json::from_str(body)
        .map_err(|e| ModelError::Download(format!("bad Hugging Face listing: {e}")))?;
    let mut out = Listing::new();
    if let Some(siblings) = json.get("siblings").and_then(Value::as_array) {
        for item in siblings {
            let Some(name) = item.get("rfilename").and_then(Value::as_str) else {
                continue;
            };
            let lfs = item.get("lfs").filter(|v| v.is_object());
            let size = lfs
                .and_then(|l| l.get("size"))
                .or_else(|| item.get("size"))
                .and_then(Value::as_u64);
            let sha256 = lfs
                .and_then(|l| l.get("sha256"))
                .and_then(Value::as_str)
                .map(|s| s.to_lowercase());
            out.insert(name.to_string(), FileInfo { size, sha256 });
        }
    }
    Ok(out)
}

fn listing_to_json(listing: &Listing) -> Value {
    let mut map = serde_json::Map::new();
    for (path, info) in listing {
        let mut entry = serde_json::Map::new();
        if let Some(size) = info.size {
            entry.insert("size".into(), json!(size));
        }
        if let Some(sha) = &info.sha256 {
            entry.insert("sha256".into(), json!(sha));
        }
        map.insert(path.clone(), Value::Object(entry));
    }
    Value::Object(map)
}

fn listing_from_json(value: &Value) -> Listing {
    let mut out = Listing::new();
    if let Some(map) = value.as_object() {
        for (path, entry) in map {
            out.insert(
                path.clone(),
                FileInfo {
                    size: entry.get("size").and_then(Value::as_u64),
                    sha256: entry
                        .get("sha256")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                },
            );
        }
    }
    out
}

/// Parse a `ready.json`; returns the repo, the listing and the recorded file list.
fn parse_ready(text: &str) -> Option<(String, Listing, Vec<String>)> {
    let json: Value = serde_json::from_str(text).ok()?;
    let listing = listing_from_json(json.get("listing")?);
    let repo = json
        .get("repo")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let files = json
        .get("files")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    Some((repo, listing, files))
}

// ---------------------------------------------------------------------------------------------
// Custom repo file picking and character lists
// ---------------------------------------------------------------------------------------------

/// Pick a custom repository's ONNX line recognizer and its character list from the listing.
/// `spec.model` is the folder to search (may be empty). GGUF-only repos are refused.
pub fn custom_files(spec: &ModelSpec, listing: &Listing) -> Result<ModelSpec> {
    static PREFERRED: OnceLock<Regex> = OnceLock::new();
    static DICT: OnceLock<Regex> = OnceLock::new();
    let preferred_re =
        PREFERRED.get_or_init(|| Regex::new(r"(^|/)(model|rec|inference)\.onnx$").unwrap());
    let dict_re = DICT.get_or_init(|| Regex::new(r"(?i)(dict|keys)[^/]*\.txt$").unwrap());

    let folder = spec.model.trim_end_matches('/');
    let prefix = format!("{folder}/");
    let inside: Vec<&String> = listing
        .keys()
        .filter(|p| folder.is_empty() || p.starts_with(&prefix))
        .collect();
    let onnx: Vec<&&String> = inside
        .iter()
        .filter(|p| p.to_lowercase().ends_with(".onnx"))
        .collect();
    let preferred: Vec<&&String> = onnx
        .iter()
        .copied()
        .filter(|p| preferred_re.is_match(p))
        .collect();
    let preferred = if preferred.is_empty() {
        onnx
    } else {
        preferred
    };
    let dicts: Vec<&&String> = inside.iter().filter(|p| dict_re.is_match(p)).collect();
    let configs: Vec<&&String> = inside
        .iter()
        .filter(|p| p.ends_with("preprocessor_config.json"))
        .collect();
    if preferred.is_empty() || (dicts.is_empty() && configs.is_empty()) {
        let gguf = inside.iter().any(|p| p.to_lowercase().ends_with(".gguf"));
        return Err(ModelError::Unavailable(if gguf {
            format!(
                "{} is a GGUF model. ocrrr runs ONNX CTC line recognizers (PaddleOCR-style rec.onnx + dict.txt); choose one of those.",
                spec.repo
            )
        } else {
            format!("{} has no ONNX line recognizer with its character list, so it cannot be used for OCR.", spec.repo)
        }));
    }
    let model = preferred[0].to_string();
    let mut out = spec.clone();
    out.size_hint = listing.get(&model).and_then(|i| i.size).unwrap_or(0);
    out.model = model;
    out.dict = dicts.first().map(|p| p.to_string());
    out.characters = if dicts.is_empty() {
        configs.first().map(|p| p.to_string())
    } else {
        None
    };
    Ok(out)
}

/// Characters from a PaddleOCR `dict.txt`: `["blank"] + lines + [" "]`.
pub fn characters_from_dict(text: &str) -> Vec<String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut lines: Vec<&str> = text.split('\n').collect();
    if lines.last() == Some(&"") {
        lines.pop();
    }
    let mut out = Vec::with_capacity(lines.len() + 2);
    out.push("blank".to_string());
    out.extend(
        lines
            .into_iter()
            .map(|l| l.trim_end_matches(['\r', '\n']).to_string()),
    );
    out.push(" ".to_string());
    out
}

/// Characters from a `preprocessor_config.json` `character_list`, as is (+ " " when missing).
pub fn characters_from_config(repo: &str, text: &str) -> Result<Vec<String>> {
    let json: Value =
        serde_json::from_str(text.strip_prefix('\u{feff}').unwrap_or(text)).map_err(|e| {
            ModelError::Unavailable(format!("{repo} has an unreadable character list: {e}"))
        })?;
    let mut list: Vec<String> = json
        .get("character_list")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    if list.len() < 3 {
        return Err(ModelError::Unavailable(format!(
            "{repo} has no character list."
        )));
    }
    if list.last().map(String::as_str) != Some(" ") {
        list.push(" ".to_string());
    }
    Ok(list)
}

/// File name used inside a model folder for a repo path.
pub fn safe_file_name(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    let mut in_run = false;
    for ch in path.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-') {
            out.push(ch);
            in_run = false;
        } else if !in_run {
            out.push('_');
            in_run = true;
        }
    }
    out.trim_matches(|c| c == '.' || c == '_').to_string()
}

// ---------------------------------------------------------------------------------------------
// Locks
// ---------------------------------------------------------------------------------------------

fn folder_lock(folder: &Path) -> Arc<Mutex<()>> {
    static LOCKS: OnceLock<Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>> = OnceLock::new();
    let map = LOCKS.get_or_init(|| Mutex::new(HashMap::new()));
    let mut map = map.lock().unwrap_or_else(|e| e.into_inner());
    map.entry(folder.to_path_buf()).or_default().clone()
}

fn root_override() -> &'static Mutex<Option<PathBuf>> {
    static ROOT: OnceLock<Mutex<Option<PathBuf>>> = OnceLock::new();
    ROOT.get_or_init(|| Mutex::new(None))
}

/// Set the model root used by [`ModelStore::default_root`] (for platforms where `dirs` has
/// nothing to offer, e.g. an Android app passing its files dir). `OCRRR_MODELS_DIR` still wins.
pub fn set_default_root(path: impl Into<PathBuf>) {
    *root_override().lock().unwrap_or_else(|e| e.into_inner()) = Some(path.into());
}

// ---------------------------------------------------------------------------------------------
// The store
// ---------------------------------------------------------------------------------------------

pub struct ModelStore {
    root: PathBuf,
    endpoint: String,
    http: Arc<dyn Http>,
}

impl ModelStore {
    /// A store under `root`, talking to Hugging Face (or `OCRRR_HF_ENDPOINT`) over HTTPS.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        let endpoint = std::env::var("OCRRR_HF_ENDPOINT")
            .ok()
            .map(|e| e.trim().trim_end_matches('/').to_string())
            .filter(|e| !e.is_empty())
            .unwrap_or_else(|| DEFAULT_HF_ENDPOINT.to_string());
        Self {
            root: root.into(),
            endpoint,
            http: Arc::new(UreqHttp::new()),
        }
    }

    /// Use another Hugging Face endpoint (a mirror).
    pub fn with_endpoint(mut self, endpoint: impl Into<String>) -> Self {
        self.endpoint = endpoint.into().trim_end_matches('/').to_string();
        self
    }

    /// Use another HTTP client (tests, custom proxies, ...).
    pub fn with_http(mut self, http: Arc<dyn Http>) -> Self {
        self.http = http;
        self
    }

    /// `OCRRR_MODELS_DIR`, else the directory given to [`set_default_root`], else
    /// `<data dir>/ocrrr/models`, else `<temp dir>/ocrrr/models`.
    pub fn default_root() -> PathBuf {
        if let Ok(dir) = std::env::var("OCRRR_MODELS_DIR") {
            if !dir.trim().is_empty() {
                return PathBuf::from(dir.trim());
            }
        }
        if let Some(dir) = root_override()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
        {
            return dir;
        }
        dirs::data_local_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join("ocrrr")
            .join("models")
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn endpoint(&self) -> &str {
        &self.endpoint
    }

    fn folder(&self, key: &str) -> Result<PathBuf> {
        if key.is_empty()
            || key.contains(['/', '\\'])
            || key == "."
            || key == ".."
            || key.contains("..")
        {
            return Err(ModelError::Unavailable(format!(
                "'{key}' is not a valid model key."
            )));
        }
        Ok(self.root.join(key))
    }

    /// True when the model's `ready.json` exists and its files are present.
    pub fn is_installed(&self, key: &str) -> bool {
        let Ok(folder) = self.folder(key) else {
            return false;
        };
        let Ok(text) = std::fs::read_to_string(folder.join("ready.json")) else {
            return false;
        };
        let Some((_, listing, recorded)) = parse_ready(&text) else {
            return false;
        };
        let files: Vec<String> = if !recorded.is_empty() {
            recorded
        } else if let Some(spec) = model_by_key(key) {
            let mut f = vec![spec.model.clone()];
            f.extend(spec.dict.clone());
            f.extend(spec.characters.clone());
            f
        } else if let Some(det) = detector_by_key(key) {
            vec![det.model.clone()]
        } else {
            return false;
        };
        files.iter().all(|path| {
            let target = folder.join(safe_file_name(path));
            match (
                std::fs::metadata(&target),
                listing.get(path).and_then(|i| i.size),
            ) {
                (Ok(meta), Some(size)) => meta.is_file() && meta.len() == size,
                (Ok(meta), None) => meta.is_file(),
                _ => false,
            }
        })
    }

    /// Download (first use only, verified) and load the character list. For a custom spec the
    /// recognizer and character list are found in the repo listing; a GGUF-only repo is refused
    /// with a clear message ("... is a GGUF model; ocrrr runs ONNX CTC line recognizers ...").
    pub fn ensure_recognizer(
        &self,
        spec: &ModelSpec,
        progress: &dyn Fn(DownloadProgress),
    ) -> Result<InstalledRecognizer> {
        let folder = self.folder(&spec.key)?;
        std::fs::create_dir_all(&folder)?;
        let lock = folder_lock(&folder);
        let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());

        let ready = folder.join("ready.json");
        let cached = std::fs::read_to_string(&ready)
            .ok()
            .and_then(|t| parse_ready(&t))
            .map(|(_, l, _)| l);
        let custom = spec.is_custom();
        // Use the cached listing unless it lacks a file a built-in spec needs.
        let cached = cached.filter(|l| {
            custom
                || [
                    Some(&spec.model),
                    spec.dict.as_ref(),
                    spec.characters.as_ref(),
                ]
                .into_iter()
                .flatten()
                .all(|p| l.contains_key(p))
        });
        let listing = match cached {
            Some(l) => l,
            None => self.hf_files(&spec.repo)?,
        };
        let files = if custom {
            custom_files(spec, &listing)?
        } else {
            spec.clone()
        };
        let model_path = self.download(&files.repo, &files.model, &folder, &listing, progress)?;
        let characters = if let Some(dict) = &files.dict {
            let path = self.download(&files.repo, dict, &folder, &listing, progress)?;
            characters_from_dict(&String::from_utf8_lossy(&std::fs::read(path)?))
        } else if let Some(config) = &files.characters {
            let path = self.download(&files.repo, config, &folder, &listing, progress)?;
            characters_from_config(&files.repo, &String::from_utf8_lossy(&std::fs::read(path)?))?
        } else {
            return Err(ModelError::Unavailable(format!(
                "{} has no character list.",
                files.repo
            )));
        };
        let mut used = vec![files.model.clone()];
        used.extend(files.dict.clone());
        used.extend(files.characters.clone());
        write_ready(&ready, &files.repo, &listing, &used)?;
        Ok(InstalledRecognizer {
            spec: files,
            model_path,
            characters,
        })
    }

    /// Download (first use only, verified) a detector and return the `.onnx` path.
    pub fn ensure_detector(
        &self,
        spec: &DetectorSpec,
        progress: &dyn Fn(DownloadProgress),
    ) -> Result<PathBuf> {
        let folder = self.folder(&spec.key)?;
        std::fs::create_dir_all(&folder)?;
        let lock = folder_lock(&folder);
        let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());

        let ready = folder.join("ready.json");
        let cached = std::fs::read_to_string(&ready)
            .ok()
            .and_then(|t| parse_ready(&t))
            .map(|(_, l, _)| l)
            .filter(|l| l.contains_key(&spec.model));
        let listing = match cached {
            Some(l) => l,
            None => self.hf_files(&spec.repo)?,
        };
        let path = self.download(&spec.repo, &spec.model, &folder, &listing, progress)?;
        write_ready(
            &ready,
            &spec.repo,
            &listing,
            std::slice::from_ref(&spec.model),
        )?;
        Ok(path)
    }

    /// Delete an installed model folder.
    pub fn remove(&self, key: &str) -> Result<()> {
        let folder = self.folder(key)?;
        let lock = folder_lock(&folder);
        let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        match std::fs::remove_dir_all(&folder) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.into()),
        }
    }

    /// path -> (size, sha256) for a Hugging Face model repository.
    pub fn hf_files(&self, repo: &str) -> Result<Listing> {
        let url = format!(
            "{}/api/models/{repo}/revision/main?blobs=true",
            self.endpoint
        );
        let mut response = self.http.get(&url)?;
        if matches!(response.status, 401 | 403 | 404) {
            return Err(ModelError::Unavailable(format!(
                "Hugging Face model '{repo}' was not found (or is private)."
            )));
        }
        if !(200..300).contains(&response.status) {
            return Err(ModelError::Unavailable(format!(
                "Hugging Face answered HTTP {} for '{repo}'.",
                response.status
            )));
        }
        let mut body = String::new();
        response
            .body
            .read_to_string(&mut body)
            .map_err(|e| ModelError::Download(format!("reading the listing of '{repo}': {e}")))?;
        parse_hf_listing(&body)
    }

    /// Download one file into `folder` unless it is already there with the right size.
    fn download(
        &self,
        repo: &str,
        path: &str,
        folder: &Path,
        listing: &Listing,
        progress: &dyn Fn(DownloadProgress),
    ) -> Result<PathBuf> {
        let info = listing.get(path).cloned().unwrap_or_default();
        let name = safe_file_name(path);
        if name.is_empty() {
            return Err(ModelError::Unavailable(format!(
                "{repo}/{path} is not a usable file name."
            )));
        }
        let target = folder.join(&name);
        if let Ok(meta) = std::fs::metadata(&target) {
            if meta.is_file() && info.size.is_none_or(|s| s == meta.len()) {
                return Ok(target);
            }
        }
        let label = format!("{repo}/{path}");
        log::info!("downloading OCR model file {label} (first use only)");
        let temp = folder.join(format!("{name}.part"));
        let result = self.fetch_to(repo, path, &label, &temp, &info, progress);
        let result = result.and_then(|()| {
            if std::fs::rename(&temp, &target).is_err() {
                std::fs::copy(&temp, &target)?;
            }
            Ok(())
        });
        let _ = std::fs::remove_file(&temp);
        result?;
        Ok(target)
    }

    fn fetch_to(
        &self,
        repo: &str,
        path: &str,
        label: &str,
        temp: &Path,
        info: &FileInfo,
        progress: &dyn Fn(DownloadProgress),
    ) -> Result<()> {
        let url = format!("{}/{repo}/resolve/main/{path}", self.endpoint);
        let mut response = self.http.get(&url).map_err(|e| match e {
            ModelError::Download(m) => {
                ModelError::Download(format!("{label} could not be downloaded: {m}"))
            }
            other => other,
        })?;
        if !(200..300).contains(&response.status) {
            return Err(ModelError::Unavailable(format!(
                "{label} could not be downloaded (HTTP {}).",
                response.status
            )));
        }
        let emit = |done: u64| {
            progress(DownloadProgress {
                file: label.to_string(),
                done,
                total: info.size,
            })
        };
        let mut out = std::fs::File::create(temp)?;
        let mut digest = Sha256::new();
        let mut buffer = vec![0u8; 1 << 16];
        let mut done = 0u64;
        let mut last = Instant::now();
        emit(0);
        loop {
            let count = response.body.read(&mut buffer).map_err(|e| {
                ModelError::Download(format!("{label} could not be downloaded: {e}"))
            })?;
            if count == 0 {
                break;
            }
            out.write_all(&buffer[..count])?;
            digest.update(&buffer[..count]);
            done += count as u64;
            if last.elapsed() >= Duration::from_millis(250) {
                last = Instant::now();
                emit(done);
            }
        }
        out.flush()?;
        drop(out);
        emit(done);
        if let Some(size) = info.size {
            if done != size {
                return Err(ModelError::Unavailable(format!(
                    "{label} did not download completely."
                )));
            }
        }
        if let Some(sha) = &info.sha256 {
            if !hex::encode(digest.finalize()).eq_ignore_ascii_case(sha) {
                return Err(ModelError::Unavailable(format!(
                    "{label} did not match the expected file."
                )));
            }
        }
        Ok(())
    }
}

fn write_ready(ready: &Path, repo: &str, listing: &Listing, files: &[String]) -> Result<()> {
    let text =
        json!({ "repo": repo, "listing": listing_to_json(listing), "files": files }).to_string();
    let temp = ready.with_extension("json.part");
    std::fs::write(&temp, text)?;
    if std::fs::rename(&temp, ready).is_err() {
        std::fs::copy(&temp, ready)?;
        let _ = std::fs::remove_file(&temp);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::resolve_custom;
    use std::io::Cursor;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// url -> (status, body); counts requests.
    #[derive(Default)]
    struct Fake {
        routes: Mutex<HashMap<String, (u16, Vec<u8>)>>,
        hits: AtomicUsize,
    }

    impl Fake {
        fn put(&self, url: &str, status: u16, body: impl Into<Vec<u8>>) {
            self.routes
                .lock()
                .unwrap()
                .insert(url.to_string(), (status, body.into()));
        }
    }

    impl Http for Fake {
        fn get(&self, url: &str) -> Result<HttpResponse> {
            self.hits.fetch_add(1, Ordering::SeqCst);
            match self.routes.lock().unwrap().get(url) {
                Some((status, body)) => Ok(HttpResponse {
                    status: *status,
                    body: Box::new(Cursor::new(body.clone())),
                }),
                None => Ok(HttpResponse {
                    status: 404,
                    body: Box::new(Cursor::new(Vec::new())),
                }),
            }
        }
    }

    const EP: &str = "http://hf.test";

    fn sha(bytes: &[u8]) -> String {
        hex::encode(Sha256::digest(bytes))
    }

    fn listing_json(files: &[(&str, &[u8], bool)]) -> String {
        let siblings: Vec<Value> = files
            .iter()
            .map(|(name, bytes, lfs)| {
                if *lfs {
                    json!({"rfilename": name, "size": bytes.len(), "lfs": {"size": bytes.len(), "sha256": sha(bytes)}})
                } else {
                    json!({"rfilename": name, "size": bytes.len()})
                }
            })
            .collect();
        json!({ "id": "x", "siblings": siblings }).to_string()
    }

    fn store(dir: &Path, fake: &Arc<Fake>) -> ModelStore {
        ModelStore::new(dir)
            .with_endpoint(EP)
            .with_http(fake.clone())
    }

    fn spec(dict: bool) -> ModelSpec {
        ModelSpec {
            key: "test-model".into(),
            label: "t".into(),
            repo: "o/m".into(),
            model: "dir/rec.onnx".into(),
            dict: dict.then(|| "dir/dict.txt".to_string()),
            characters: (!dict).then(|| "preprocessor_config.json".to_string()),
            languages: vec![],
            size_hint: 0,
            input_height: 48,
        }
    }

    const MODEL: &[u8] = b"fake onnx bytes";
    const DICT: &[u8] = b"a\r\nb\n \nc\n";
    const CONFIG: &[u8] = br#"{"character_list":["blank","x","y","z"]}"#;

    fn fake_repo() -> Arc<Fake> {
        let fake = Arc::new(Fake::default());
        fake.put(
            &format!("{EP}/api/models/o/m/revision/main?blobs=true"),
            200,
            listing_json(&[
                ("dir/rec.onnx", MODEL, true),
                ("dir/dict.txt", DICT, false),
                ("preprocessor_config.json", CONFIG, false),
            ]),
        );
        fake.put(&format!("{EP}/o/m/resolve/main/dir/rec.onnx"), 200, MODEL);
        fake.put(&format!("{EP}/o/m/resolve/main/dir/dict.txt"), 200, DICT);
        fake.put(
            &format!("{EP}/o/m/resolve/main/preprocessor_config.json"),
            200,
            CONFIG,
        );
        fake
    }

    #[test]
    fn listing_parsing() {
        let body = r#"{"siblings":[
            {"rfilename":"a.onnx","size":5,"lfs":{"size":9,"sha256":"ABC"}},
            {"rfilename":"b.txt","size":3},
            {"rfilename":"c.json"},
            {"size":1}]}"#;
        let l = parse_hf_listing(body).unwrap();
        assert_eq!(l.len(), 3);
        assert_eq!(
            l["a.onnx"],
            FileInfo {
                size: Some(9),
                sha256: Some("abc".into())
            }
        );
        assert_eq!(
            l["b.txt"],
            FileInfo {
                size: Some(3),
                sha256: None
            }
        );
        assert_eq!(l["c.json"], FileInfo::default());
        assert!(parse_hf_listing("nope").is_err());
        assert!(parse_hf_listing("{}").unwrap().is_empty());
    }

    #[test]
    fn character_parsing() {
        assert_eq!(
            characters_from_dict("a\r\nb\n \nc\n"),
            vec!["blank", "a", "b", " ", "c", " "]
        );
        assert_eq!(characters_from_dict("a\nb"), vec!["blank", "a", "b", " "]);
        let ok = characters_from_config("o/m", r#"{"character_list":["blank","a","b"]}"#).unwrap();
        assert_eq!(ok, vec!["blank", "a", "b", " "]);
        let ok = characters_from_config("o/m", r#"{"character_list":["blank","a"," "]}"#).unwrap();
        assert_eq!(ok, vec!["blank", "a", " "]);
        assert!(characters_from_config("o/m", r#"{"character_list":["a"]}"#).is_err());
        assert!(characters_from_config("o/m", "{}").is_err());
    }

    #[test]
    fn file_names() {
        assert_eq!(
            safe_file_name("languages/korean/rec.onnx"),
            "languages_korean_rec.onnx"
        );
        assert_eq!(safe_file_name("../x y/.hidden"), "x_y_.hidden");
        assert_eq!(safe_file_name("../.."), "");
    }

    #[test]
    fn custom_file_picking() {
        let l = parse_hf_listing(&listing_json(&[
            ("README.md", b"r", false),
            ("onnx/model_fp16.onnx", b"1", true),
            ("onnx/model.onnx", b"22", true),
            ("onnx/ppocr_keys_v1.txt", b"k", false),
            ("other/rec.onnx", b"3", true),
        ]))
        .unwrap();
        let s = custom_files(&resolve_custom("o/m/onnx").unwrap(), &l).unwrap();
        assert_eq!(s.model, "onnx/model.onnx");
        assert_eq!(s.dict.as_deref(), Some("onnx/ppocr_keys_v1.txt"));
        assert_eq!(s.characters, None);
        assert_eq!(s.size_hint, 2);
        // whole repo: no dict anywhere outside onnx/ is fine, onnx/ has one
        let s = custom_files(&resolve_custom("o/m").unwrap(), &l).unwrap();
        assert_eq!(s.model, "onnx/model.onnx");
        // folder without a character list
        assert!(custom_files(&resolve_custom("o/m/other").unwrap(), &l).is_err());
        // falls back to any .onnx and the preprocessor config
        let l = parse_hf_listing(&listing_json(&[
            ("weights.onnx", b"1", true),
            ("preprocessor_config.json", b"{}", false),
        ]))
        .unwrap();
        let s = custom_files(&resolve_custom("o/m").unwrap(), &l).unwrap();
        assert_eq!(
            (s.model.as_str(), s.characters.as_deref(), s.dict),
            ("weights.onnx", Some("preprocessor_config.json"), None)
        );
    }

    #[test]
    fn gguf_is_refused() {
        let fake = Arc::new(Fake::default());
        fake.put(
            &format!("{EP}/api/models/o/g/revision/main?blobs=true"),
            200,
            listing_json(&[("model-q4.gguf", b"gg", true), ("README.md", b"r", false)]),
        );
        let dir = tempfile::tempdir().unwrap();
        let err = store(dir.path(), &fake)
            .ensure_recognizer(&resolve_custom("o/g").unwrap(), &|_| {})
            .unwrap_err();
        assert_eq!(
            err.to_string(),
            "o/g is a GGUF model. ocrrr runs ONNX CTC line recognizers (PaddleOCR-style rec.onnx + dict.txt); choose one of those."
        );
    }

    #[test]
    fn not_found_message() {
        let fake = Arc::new(Fake::default());
        let dir = tempfile::tempdir().unwrap();
        let err = store(dir.path(), &fake)
            .ensure_recognizer(&resolve_custom("no/pe").unwrap(), &|_| {})
            .unwrap_err();
        assert_eq!(
            err.to_string(),
            "Hugging Face model 'no/pe' was not found (or is private)."
        );
        fake.put(
            &format!("{EP}/api/models/no/pe/revision/main?blobs=true"),
            500,
            "",
        );
        let err = store(dir.path(), &fake)
            .ensure_recognizer(&resolve_custom("no/pe").unwrap(), &|_| {})
            .unwrap_err();
        assert!(err.to_string().contains("HTTP 500"));
    }

    #[test]
    fn install_dict_model_and_ready_round_trip() {
        let fake = fake_repo();
        let dir = tempfile::tempdir().unwrap();
        let s = store(dir.path(), &fake);
        let sp = spec(true);
        assert!(!s.is_installed(&sp.key));
        let events = Mutex::new(Vec::new());
        let rec = s
            .ensure_recognizer(&sp, &|p| events.lock().unwrap().push(p))
            .unwrap();
        assert_eq!(rec.characters, vec!["blank", "a", "b", " ", "c", " "]);
        assert_eq!(std::fs::read(&rec.model_path).unwrap(), MODEL);
        assert!(rec.model_path.ends_with("dir_rec.onnx"));
        assert!(s.is_installed(&sp.key));
        let events = events.into_inner().unwrap();
        assert!(events.iter().any(|e| e.file == "o/m/dir/rec.onnx"
            && e.done == MODEL.len() as u64
            && e.total == Some(MODEL.len() as u64)));
        // no leftovers
        assert!(std::fs::read_dir(dir.path().join(&sp.key))
            .unwrap()
            .all(|e| !e.unwrap().file_name().to_string_lossy().ends_with(".part")));
        // ready.json round trip
        let text = std::fs::read_to_string(dir.path().join(&sp.key).join("ready.json")).unwrap();
        let (repo, listing, files) = parse_ready(&text).unwrap();
        assert_eq!(repo, "o/m");
        assert_eq!(listing["dir/rec.onnx"].size, Some(MODEL.len() as u64));
        assert_eq!(
            listing["dir/rec.onnx"].sha256.as_deref(),
            Some(sha(MODEL).as_str())
        );
        assert_eq!(files, vec!["dir/rec.onnx", "dir/dict.txt"]);
        // second run: no network at all
        let hits = fake.hits.load(Ordering::SeqCst);
        let offline = Arc::new(Fake::default());
        let again = store(dir.path(), &offline)
            .ensure_recognizer(&sp, &|_| {})
            .unwrap();
        assert_eq!(again.characters, rec.characters);
        assert_eq!(offline.hits.load(Ordering::SeqCst), 0);
        assert!(fake.hits.load(Ordering::SeqCst) >= hits);
        // remove
        s.remove(&sp.key).unwrap();
        assert!(!s.is_installed(&sp.key));
        assert!(!dir.path().join(&sp.key).exists());
        s.remove(&sp.key).unwrap();
    }

    #[test]
    fn install_custom_with_preprocessor_config() {
        let fake = Arc::new(Fake::default());
        fake.put(
            &format!("{EP}/api/models/o/c/revision/main?blobs=true"),
            200,
            listing_json(&[
                ("onnx/model.onnx", MODEL, true),
                ("preprocessor_config.json", CONFIG, false),
            ]),
        );
        fake.put(
            &format!("{EP}/o/c/resolve/main/onnx/model.onnx"),
            200,
            MODEL,
        );
        fake.put(
            &format!("{EP}/o/c/resolve/main/preprocessor_config.json"),
            200,
            CONFIG,
        );
        let dir = tempfile::tempdir().unwrap();
        let sp = resolve_custom("o/c").unwrap();
        let s = store(dir.path(), &fake);
        let rec = s.ensure_recognizer(&sp, &|_| {}).unwrap();
        assert_eq!(rec.characters, vec!["blank", "x", "y", "z", " "]);
        assert_eq!(rec.spec.model, "onnx/model.onnx");
        assert!(s.is_installed(&sp.key));
        let offline = Arc::new(Fake::default());
        let again = store(dir.path(), &offline)
            .ensure_recognizer(&sp, &|_| {})
            .unwrap();
        assert_eq!(again.spec.model, "onnx/model.onnx");
        assert_eq!(offline.hits.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn sha_mismatch_is_an_error() {
        let fake = fake_repo();
        fake.put(
            &format!("{EP}/o/m/resolve/main/dir/rec.onnx"),
            200,
            b"fake onnx byteX".to_vec(),
        ); // same length
        let dir = tempfile::tempdir().unwrap();
        let err = store(dir.path(), &fake)
            .ensure_recognizer(&spec(true), &|_| {})
            .unwrap_err();
        assert!(
            err.to_string().contains("did not match the expected file"),
            "{err}"
        );
        let folder = dir.path().join("test-model");
        assert!(!folder.join("dir_rec.onnx").exists());
        assert!(!folder.join("dir_rec.onnx.part").exists());
        assert!(!folder.join("ready.json").exists());
    }

    #[test]
    fn short_download_is_an_error() {
        let fake = fake_repo();
        fake.put(
            &format!("{EP}/o/m/resolve/main/dir/rec.onnx"),
            200,
            b"short".to_vec(),
        );
        let dir = tempfile::tempdir().unwrap();
        let err = store(dir.path(), &fake)
            .ensure_recognizer(&spec(true), &|_| {})
            .unwrap_err();
        assert!(
            err.to_string().contains("did not download completely"),
            "{err}"
        );
    }

    #[test]
    fn http_error_on_file() {
        let fake = fake_repo();
        fake.put(&format!("{EP}/o/m/resolve/main/dir/dict.txt"), 503, "");
        let dir = tempfile::tempdir().unwrap();
        let err = store(dir.path(), &fake)
            .ensure_recognizer(&spec(true), &|_| {})
            .unwrap_err();
        assert!(err.to_string().contains("HTTP 503"), "{err}");
    }

    #[test]
    fn existing_file_with_wrong_size_is_redownloaded() {
        let fake = fake_repo();
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("test-model");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("dir_rec.onnx"), b"truncated").unwrap();
        let rec = store(dir.path(), &fake)
            .ensure_recognizer(&spec(true), &|_| {})
            .unwrap();
        assert_eq!(std::fs::read(rec.model_path).unwrap(), MODEL);
    }

    #[test]
    fn corrupt_ready_json_falls_back_to_network() {
        let fake = fake_repo();
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("test-model");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("ready.json"), "{ not json").unwrap();
        assert!(!store(dir.path(), &fake).is_installed("test-model"));
        store(dir.path(), &fake)
            .ensure_recognizer(&spec(false), &|_| {})
            .unwrap();
        assert!(store(dir.path(), &fake).is_installed("test-model"));
    }

    #[test]
    fn detector_install() {
        let fake = Arc::new(Fake::default());
        let det = DetectorSpec {
            key: "det-test".into(),
            label: "d".into(),
            repo: "o/d".into(),
            model: "detection/det.onnx".into(),
            size_hint: 0,
        };
        fake.put(
            &format!("{EP}/api/models/o/d/revision/main?blobs=true"),
            200,
            listing_json(&[("detection/det.onnx", MODEL, true)]),
        );
        fake.put(
            &format!("{EP}/o/d/resolve/main/detection/det.onnx"),
            200,
            MODEL,
        );
        let dir = tempfile::tempdir().unwrap();
        let s = store(dir.path(), &fake);
        let path = s.ensure_detector(&det, &|_| {}).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), MODEL);
        assert!(s.is_installed("det-test"));
        let offline = Arc::new(Fake::default());
        assert_eq!(
            store(dir.path(), &offline)
                .ensure_detector(&det, &|_| {})
                .unwrap(),
            path
        );
        assert_eq!(offline.hits.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn bad_keys_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let s = ModelStore::new(dir.path());
        assert!(!s.is_installed("../x"));
        assert!(s.remove("a/b").is_err());
        assert!(s.remove("").is_err());
    }

    #[test]
    fn concurrent_installs_download_once() {
        let fake = fake_repo();
        let dir = tempfile::tempdir().unwrap();
        let s = Arc::new(store(dir.path(), &fake));
        let handles: Vec<_> = (0..4)
            .map(|_| {
                let s = s.clone();
                std::thread::spawn(move || {
                    s.ensure_recognizer(&spec(true), &|_| {})
                        .map(|r| r.characters.len())
                })
            })
            .collect();
        for h in handles {
            assert_eq!(h.join().unwrap().unwrap(), 6);
        }
        // 1 listing + 2 files; later threads use ready.json.
        assert_eq!(fake.hits.load(Ordering::SeqCst), 3);
    }

    #[test]
    fn default_root_override() {
        // OCRRR_MODELS_DIR is not set by tests; just check the shape.
        let root = ModelStore::default_root();
        assert!(
            root.ends_with("models")
                || std::env::var("OCRRR_MODELS_DIR").is_ok()
                || root_override().lock().unwrap().is_some()
        );
    }
}
