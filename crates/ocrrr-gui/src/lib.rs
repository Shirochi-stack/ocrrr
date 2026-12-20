//! The ocrrr GUI (eframe / egui). Desktop entry is `main.rs` (`run_native`); Android enters
//! through `android_main`.
//!
//! Command line / environment (desktop):
//! * `--screenshot <png>` / `OCRRR_SCREENSHOT=<png>`: render a few frames, save a screenshot, exit.
//! * `--demo` / `OCRRR_DEMO=1`: fill the window with demo inputs, log text and an example result.
//! * `--open <names>` / `OCRRR_OPEN`: open dialogs at start (comma separated: models, results,
//!   compare, cleanup, preview, progress, custom).
//! * `--size WxH` / `OCRRR_SIZE`, `--dark` / `--light` / `OCRRR_THEME=dark|light`.

pub mod app;
pub mod catalog;
pub mod demo;
pub mod dialogs;
pub mod fonts;
pub mod jobs;
pub mod platform;
pub mod safe;
pub mod util;
pub mod worker;

use std::path::PathBuf;

pub use app::{GuiExtra, GuiOptions, OcrrrApp};

/// Parse the process arguments and environment into [`GuiOptions`].
pub fn options_from(args: &[String], env: impl Fn(&str) -> Option<String>) -> GuiOptions {
    let mut o = GuiOptions {
        persist: true,
        ..Default::default()
    };
    let mut it = args.iter().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--screenshot" => o.screenshot = it.next().map(PathBuf::from),
            "--demo" => o.demo = true,
            "--open" => {
                if let Some(v) = it.next() {
                    o.open = v
                        .split(',')
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect();
                }
            }
            "--size" => o.size = it.next().and_then(|v| parse_size(v)),
            "--dark" => o.dark = Some(true),
            "--light" => o.dark = Some(false),
            _ => {
                if let Some(v) = a.strip_prefix("--screenshot=") {
                    o.screenshot = Some(PathBuf::from(v));
                }
            }
        }
    }
    let truthy = |v: String| {
        !matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "" | "0" | "false" | "no"
        )
    };
    if o.screenshot.is_none() {
        o.screenshot = env("OCRRR_SCREENSHOT")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from);
    }
    if !o.demo {
        o.demo = env("OCRRR_DEMO").map(truthy).unwrap_or(false);
    }
    if o.open.is_empty() {
        if let Some(v) = env("OCRRR_OPEN") {
            o.open = v
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
        }
    }
    if o.size.is_none() {
        o.size = env("OCRRR_SIZE").and_then(|v| parse_size(&v));
    }
    if o.dark.is_none() {
        o.dark = match env("OCRRR_THEME")
            .map(|v| v.to_ascii_lowercase())
            .as_deref()
        {
            Some("dark") => Some(true),
            Some("light") => Some(false),
            _ => None,
        };
    }
    // screenshot and demo runs must not read or overwrite the user's settings
    if o.screenshot.is_some() || o.demo {
        o.persist = false;
    }
    o
}

fn parse_size(s: &str) -> Option<(f32, f32)> {
    let (w, h) = s.split_once(['x', 'X'])?;
    let (w, h) = (w.trim().parse::<f32>().ok()?, h.trim().parse::<f32>().ok()?);
    (w >= 200.0 && h >= 200.0).then_some((w, h))
}

/// Run the desktop app with the process arguments (blocks until the window closes).
pub fn run_native() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let opts = options_from(&args, |k| std::env::var(k).ok());
    run_with(opts)
}

pub fn run_with(opts: GuiOptions) -> eframe::Result<()> {
    let (w, h) = opts
        .size
        .or_else(|| {
            if opts.persist {
                app::saved_window_size()
            } else {
                None
            }
        })
        .unwrap_or((980.0, 780.0));
    let viewport = eframe::egui::ViewportBuilder::default()
        .with_title("ocrrr")
        .with_inner_size([w, h])
        .with_min_inner_size([320.0, 400.0])
        .with_drag_and_drop(true);
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        "ocrrr",
        options,
        Box::new(move |cc| Ok(Box::new(OcrrrApp::new(&cc.egui_ctx, &opts)))),
    )
}

/// Android entry point (the packaging project loads `libocrrr_gui.so` as a NativeActivity).
#[cfg(target_os = "android")]
#[no_mangle]
fn android_main(app: winit::platform::android::activity::AndroidApp) {
    android_logger::init_once(
        android_logger::Config::default().with_max_level(log::LevelFilter::Info),
    );

    // The app's private storage holds models and settings.
    if let Some(dir) = app.internal_data_path() {
        std::env::set_var("OCRRR_MODELS_DIR", dir.join("models"));
        std::env::set_var("OCRRR_CONFIG_DIR", dir.join("config"));
        let _ = std::fs::create_dir_all(dir.join("config"));
        ocrrr_models::set_default_root(dir.join("models"));
        ocrrr_core::settings::set_config_dir(dir.join("config"));
    }
    // ONNX Runtime ships in the APK (onnxruntime-android AAR); load it by name from the app's lib dir.
    if let Err(e) = ocrrr_engine::init_runtime(Some(std::path::Path::new("libonnxruntime.so"))) {
        log::error!("ONNX Runtime could not be loaded: {e}");
    }
    platform::set_android_app(app.clone());
    let mut autorun = None;
    if let Some(dir) = app.external_data_path() {
        let _ = std::fs::create_dir_all(dir.join("Pictures"));
        std::env::set_var("OCRRR_EXTERNAL_DIR", dir.join("Pictures"));
        std::env::set_var("OCRRR_DEFAULT_OUTPUT", dir.join("ocrrr"));
        // Debug hook: <external files dir>/ocrrr_autorun.json = {"inputs":["/sdcard/..."],"output_dir":"","job_name":""}
        // starts a job at launch (once: the file is removed). Harmless when the file does not exist.
        let flag = dir.join("ocrrr_autorun.json");
        if let Ok(text) = std::fs::read_to_string(&flag) {
            let _ = std::fs::remove_file(&flag);
            match serde_json::from_str::<app::Autorun>(&text) {
                Ok(a) => autorun = Some(a),
                Err(e) => log::error!("ocrrr_autorun.json: {e}"),
            }
        }
    }

    let opts = GuiOptions {
        persist: true,
        autorun,
        ..Default::default()
    };
    let viewport = eframe::egui::ViewportBuilder::default().with_title("ocrrr");
    let options = eframe::NativeOptions {
        viewport,
        android_app: Some(app),
        ..Default::default()
    };
    if let Err(e) = eframe::run_native(
        "ocrrr",
        options,
        Box::new(move |cc| Ok(Box::new(OcrrrApp::new(&cc.egui_ctx, &opts)))),
    ) {
        log::error!("ocrrr gui failed: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn no_env(_: &str) -> Option<String> {
        None
    }

    #[test]
    fn args() {
        let a: Vec<String> = [
            "ocrrr-gui",
            "--screenshot",
            "out/shot.png",
            "--demo",
            "--open",
            "models, results",
            "--size",
            "1100x800",
            "--dark",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let o = options_from(&a, no_env);
        assert_eq!(o.screenshot, Some(PathBuf::from("out/shot.png")));
        assert!(o.demo);
        assert_eq!(o.open, vec!["models", "results"]);
        assert_eq!(o.size, Some((1100.0, 800.0)));
        assert_eq!(o.dark, Some(true));
        assert!(!o.persist, "screenshot/demo runs never write settings");
    }

    #[test]
    fn env_and_defaults() {
        let o = options_from(&["ocrrr-gui".to_string()], no_env);
        assert!(o.persist);
        assert!(!o.demo && o.screenshot.is_none() && o.open.is_empty());
        let env = |k: &str| match k {
            "OCRRR_SCREENSHOT" => Some("s.png".to_string()),
            "OCRRR_DEMO" => Some("1".to_string()),
            "OCRRR_THEME" => Some("Light".to_string()),
            "OCRRR_SIZE" => Some("700X900".to_string()),
            _ => None,
        };
        let o = options_from(&["x".to_string()], env);
        assert_eq!(o.screenshot, Some(PathBuf::from("s.png")));
        assert!(o.demo);
        assert_eq!(o.dark, Some(false));
        assert_eq!(o.size, Some((700.0, 900.0)));
        let off = |k: &str| (k == "OCRRR_DEMO").then(|| "0".to_string());
        assert!(!options_from(&["x".to_string()], off).demo);
        assert_eq!(parse_size("10x10"), None);
        assert_eq!(parse_size("abc"), None);
    }
}

/// Helpers for tests that drive egui without a window.
#[cfg(test)]
pub(crate) mod testutil {
    use eframe::egui::{Context, RawInput, Ui};

    /// Run one headless frame (screen 900x700), discarding the output.
    pub fn frame(ctx: &Context, run_ui: impl FnMut(&mut Ui)) {
        run_sized(ctx, 900.0, 700.0, run_ui)
    }

    pub fn run_sized(ctx: &Context, w: f32, h: f32, run_ui: impl FnMut(&mut Ui)) {
        let input = RawInput {
            screen_rect: Some(eframe::egui::Rect::from_min_size(
                eframe::egui::Pos2::ZERO,
                eframe::egui::vec2(w, h),
            )),
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, run_ui);
        out.textures_delta.clear();
    }
}
