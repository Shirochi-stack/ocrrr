//! Native file dialogs and "open with the system" (desktop). On Android there are no dialogs:
//! the UI offers text fields for paths instead (see [`HAS_DIALOGS`]).

use std::path::{Path, PathBuf};

/// True when native file dialogs exist.
pub const HAS_DIALOGS: bool = cfg!(not(any(target_os = "android", target_os = "ios")));

#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod imp {
    use super::*;

    pub fn pick_files(dir: Option<&Path>) -> Vec<PathBuf> {
        let mut d = rfd::FileDialog::new()
            .add_filter("Images", &["png", "jpg", "jpeg", "webp", "gif", "bmp"]);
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
        rfd::FileDialog::new()
            .add_filter("JSON files", &["json"])
            .pick_file()
    }

    pub fn save_json(name: &str) -> Option<PathBuf> {
        rfd::FileDialog::new()
            .add_filter("JSON files", &["json"])
            .set_file_name(name)
            .save_file()
    }

    pub fn open(path: &Path) -> Result<(), String> {
        opener::open(path).map_err(|e| e.to_string())
    }
}

#[cfg(any(target_os = "android", target_os = "ios"))]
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
        Err("Opening files is not supported on mobile: use a file manager.".into())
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

#[cfg(target_os = "android")]
static ANDROID_APP: std::sync::OnceLock<winit::platform::android::activity::AndroidApp> =
    std::sync::OnceLock::new();

/// Remember the `AndroidApp` so the UI can query the system-bar insets (called from `android_main`).
#[cfg(target_os = "android")]
pub fn set_android_app(app: winit::platform::android::activity::AndroidApp) {
    let _ = ANDROID_APP.set(app);
}

/// System-bar insets (top, bottom) in physical pixels. Targeting SDK 35 draws the NativeActivity
/// surface edge-to-edge (the content rect does not exclude the bars), so ask the decor view's
/// `WindowInsets` over JNI. Cached for a second.
#[cfg(target_os = "android")]
pub fn system_insets_px() -> (f32, f32) {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    static CACHE: Mutex<Option<(Instant, (f32, f32))>> = Mutex::new(None);
    if let Ok(c) = CACHE.lock() {
        if let Some((t, v)) = *c {
            if t.elapsed() < Duration::from_secs(1) {
                return v;
            }
        }
    }
    let v = match ANDROID_APP.get().map(query_insets) {
        Some(Ok(v)) => v,
        Some(Err(e)) => {
            log::warn!("ocrrr: window insets query failed: {e}");
            (0.0, 0.0)
        }
        None => (0.0, 0.0),
    };
    log::info!("ocrrr: system insets px = {v:?}");
    if let Ok(mut c) = CACHE.lock() {
        *c = Some((Instant::now(), v));
    }
    v
}

#[cfg(target_os = "android")]
fn query_insets(
    app: &winit::platform::android::activity::AndroidApp,
) -> jni::errors::Result<(f32, f32)> {
    use jni::objects::JObject;
    use jni::{jni_sig, jni_str, JavaVM};
    // SAFETY: the pointers come from the live AndroidApp; the activity reference is not owned by us.
    let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) };
    vm.attach_current_thread(|env| -> jni::errors::Result<(f32, f32)> {
        let raw = app.activity_as_ptr() as jni::sys::jobject;
        let activity = unsafe { env.as_cast_raw::<JObject>(&raw)? };
        let window = env
            .call_method(
                &*activity,
                jni_str!("getWindow"),
                jni_sig!(() -> android.view.Window),
                &[],
            )?
            .l()?;
        let decor = env
            .call_method(
                &window,
                jni_str!("getDecorView"),
                jni_sig!(() -> android.view.View),
                &[],
            )?
            .l()?;
        let insets = env
            .call_method(
                &decor,
                jni_str!("getRootWindowInsets"),
                jni_sig!(() -> android.view.WindowInsets),
                &[],
            )?
            .l()?;
        if insets.is_null() {
            return Ok((0.0, 0.0));
        }
        let top = env
            .call_method(
                &insets,
                jni_str!("getSystemWindowInsetTop"),
                jni_sig!(() -> int),
                &[],
            )?
            .i()?;
        let bottom = env
            .call_method(
                &insets,
                jni_str!("getSystemWindowInsetBottom"),
                jni_sig!(() -> int),
                &[],
            )?
            .i()?;
        Ok((top as f32, bottom as f32))
    })
}

#[cfg(not(target_os = "android"))]
pub fn system_insets_px() -> (f32, f32) {
    (0.0, 0.0)
}
