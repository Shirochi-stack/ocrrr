//! `OCRRR_DEMO=1`: fill the window with made-up inputs, log text and an example result, for
//! screenshots. Nothing here touches real settings or keys.

use std::path::{Path, PathBuf};

use image::{Rgb, RgbImage};

use ocrrr_core::ModelChoice;

use crate::app::OcrrrApp;

const SAMPLE_PARAGRAPHS: &[&str] = &[
    "The lamp on the desk flickered twice before it went out, and the whole room fell quiet.",
    "\u{c548}\u{b155}\u{d558}\u{c138}\u{c694}. \u{c774}\u{ac83}\u{c740} \u{c624}\u{d504}\u{b77c}\u{c778} OCR \u{b370}\u{baa8} \u{ac12}\u{ac12}\u{c785}\u{b2c8}\u{b2e4}.",
    "\u{3053}\u{308c}\u{306f}\u{30aa}\u{30d5}\u{30e9}\u{30a4}\u{30f3}OCR\u{306e}\u{30c7}\u{30e2}\u{3067}\u{3059}\u{3002}",
    "\u{8fd9}\u{662f}\u{79bb}\u{7ebf} OCR \u{7684}\u{6f14}\u{793a}\u{7ed3}\u{679c}\u{3002}",
];

/// A tall white page with grey bars standing in for lines of text.
fn make_page(path: &Path, height: u32) {
    let mut img = RgbImage::from_pixel(800, height, Rgb([255, 255, 255]));
    let mut y = 60;
    while y + 24 < height {
        let w = 560 + ((y * 37) % 160);
        for yy in y..y + 18 {
            for x in 80..(80 + w).min(780) {
                img.put_pixel(x, yy, Rgb([60, 60, 60]));
            }
        }
        y += 44 + (y % 3) * 6;
    }
    let _ = img.save(path);
}

fn demo_root() -> PathBuf {
    std::env::temp_dir().join("ocrrr-demo")
}

pub fn apply(app: &mut OcrrrApp) {
    let root = demo_root();
    let images = root.join("Demo Novel Vol 1");
    let _ = std::fs::create_dir_all(&images);
    let out = root.join("output");
    let results = out.join("OCR Results").join("Demo Novel Vol 1");
    let _ = std::fs::create_dir_all(&results);

    let mut inputs = Vec::new();
    for i in 1..=6u32 {
        let p = images.join(format!("page_{i:03}.png"));
        if !p.exists() {
            make_page(&p, if i == 1 { 3200 } else { 1800 });
        }
        inputs.push(p.to_string_lossy().into_owned());
    }
    app.settings.inputs = inputs;
    app.settings.output_dir = out.to_string_lossy().into_owned();
    app.settings.job_name = "Demo Novel Vol 1".into();
    app.settings.config.model = ModelChoice::Auto;
    app.settings.config.enable_dedupe = true;
    app.settings.config.max_workers = 4;
    app.settings.custom_models = vec!["my-vision-model".into()];

    for i in 1..=3u32 {
        let body: String = SAMPLE_PARAGRAPHS
            .iter()
            .map(|p| format!("<p>{p}</p>"))
            .collect();
        let html = format!(
            "<!DOCTYPE html>\n<html><head><meta charset=\"UTF-8\"><title>page_{i:03}</title></head>\n<body>{body}</body></html>"
        );
        let _ = std::fs::write(results.join(format!("page_{i:03}.html")), html);
    }
    let _ = std::fs::write(
        results.join("progress.json"),
        r#"{"completed": ["page_001", "page_002", "page_003"]}"#,
    );

    app.push_log("Starting OCR of 6 image(s) with Auto (local)");
    app.push_log("Detected language: Korean (PP-OCRv5 Korean, installed)");
    app.push_log("[1/6] page_001.png  3 chunk(s)");
    app.push_log("OK  page_001.png -> OCR Results/Demo Novel Vol 1/page_001.html");
    app.push_log("[2/6] page_002.png  1 chunk(s)");
    app.push_log("OK  page_002.png -> OCR Results/Demo Novel Vol 1/page_002.html");
    app.push_log("[3/6] page_003.png  1 chunk(s)");
    app.push_log("OK  page_003.png -> OCR Results/Demo Novel Vol 1/page_003.html");
    app.set_progress(3, 6);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn demo_makes_inputs_and_results() {
        let ctx = eframe::egui::Context::default();
        let app = OcrrrApp::new(
            &ctx,
            &crate::app::GuiOptions {
                demo: true,
                ..Default::default()
            },
        );
        assert_eq!(app.inputs().len(), 6);
        assert!(Path::new(&app.inputs()[0]).exists());
        assert!(!app.log.is_empty());
        let jobs = crate::util::list_jobs(Path::new(&app.settings.output_dir));
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].2.len(), 3);
    }
}
