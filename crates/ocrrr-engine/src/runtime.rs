//! ONNX Runtime start-up shared by the recognizer and the detector.

use std::path::Path;
use std::sync::Mutex;

use ort::environment::Environment;
use ort::session::builder::GraphOptimizationLevel;
use ort::session::Session;

use crate::{EngineError, Result};

static ENV: Mutex<Option<Environment>> = Mutex::new(None);

/// The platform's default library name for targets that load ONNX Runtime at run time.
#[cfg(any(
    target_os = "android",
    target_os = "ios",
    all(target_os = "macos", target_arch = "x86_64")
))]
fn default_dylib() -> std::path::PathBuf {
    if let Some(p) = std::env::var_os("ORT_DYLIB_PATH") {
        return p.into();
    }
    if cfg!(target_os = "macos") {
        // Intel Macs: Microsoft ships no x86_64 macOS build any more, so look next to the
        // executable (or in the .app's Frameworks), then in Homebrew's prefix
        // (`brew install onnxruntime`), else let dlopen search.
        let mut candidates = Vec::new();
        if let Some(dir) = std::env::current_exe()
            .ok()
            .and_then(|e| e.parent().map(Path::to_path_buf))
        {
            candidates.push(dir.join("libonnxruntime.dylib"));
            candidates.push(dir.join("../Frameworks/libonnxruntime.dylib"));
        }
        candidates.push("/usr/local/lib/libonnxruntime.dylib".into());
        candidates.push("/usr/local/opt/onnxruntime/lib/libonnxruntime.dylib".into());
        candidates.push("/opt/homebrew/lib/libonnxruntime.dylib".into());
        candidates
            .into_iter()
            .find(|p| p.is_file())
            .unwrap_or_else(|| "libonnxruntime.dylib".into())
    } else if cfg!(target_os = "ios") {
        "onnxruntime.framework/onnxruntime".into()
    } else {
        "libonnxruntime.so".into()
    }
}

#[cfg(any(
    target_os = "android",
    target_os = "ios",
    all(target_os = "macos", target_arch = "x86_64")
))]
fn build_env(dylib: Option<&Path>) -> Result<Environment> {
    let path = dylib.map(Path::to_path_buf).unwrap_or_else(default_dylib);
    let builder = ort::init_from(&path).map_err(|e| {
        EngineError::Model(format!(
            "could not load ONNX Runtime from {}: {e}",
            path.display()
        ))
    })?;
    Ok(builder.with_name("ocrrr").build()?)
}

#[cfg(not(any(
    target_os = "android",
    target_os = "ios",
    all(target_os = "macos", target_arch = "x86_64")
)))]
fn build_env(_dylib: Option<&Path>) -> Result<Environment> {
    Ok(ort::init().with_name("ocrrr").build()?)
}

fn lock() -> std::sync::MutexGuard<'static, Option<Environment>> {
    ENV.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn init(dylib: Option<&Path>) -> Result<()> {
    let mut guard = lock();
    if guard.is_none() {
        *guard = Some(build_env(dylib)?);
    }
    Ok(())
}

fn environment() -> Result<Environment> {
    let mut guard = lock();
    if guard.is_none() {
        *guard = Some(build_env(None)?);
    }
    Ok(guard.as_ref().expect("just set").clone())
}

/// Load an ONNX model file into a session.
pub fn load_session(model: &Path) -> Result<Session> {
    if !model.is_file() {
        return Err(EngineError::Model(format!(
            "model file not found: {}",
            model.display()
        )));
    }
    let env = environment()?;
    let threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(2)
        .clamp(1, 8);
    let mut builder = Session::builder(&env)?
        .with_optimization_level(GraphOptimizationLevel::Level3)
        .map_err(|e| EngineError::Model(e.to_string()))?
        .with_intra_threads(threads)
        .map_err(|e| EngineError::Model(e.to_string()))?;
    builder
        .commit_from_file(model)
        .map_err(|e| EngineError::Model(format!("could not load {}: {e}", model.display())))
}
