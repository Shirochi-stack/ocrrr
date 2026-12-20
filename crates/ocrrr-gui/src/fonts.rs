//! egui's built-in fonts lack CJK / Hangul (and most other non-Latin) glyphs. At startup we look
//! for system fonts and add them as fallbacks so OCR output and model labels render.

use std::path::PathBuf;
use std::sync::Arc;

use eframe::egui::{FontData, FontDefinitions, FontFamily};

/// Fonts bigger than this are skipped (some CJK collections are huge).
const MAX_FONT_BYTES: u64 = 64 * 1024 * 1024;
/// At most this many system fonts are added.
const MAX_FALLBACKS: usize = 8;

/// System font files worth trying, in priority order (CJK first, then other scripts).
pub fn candidate_fonts() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = Vec::new();
    let mut add = |dir: &str, names: &[&str]| {
        for n in names {
            v.push(PathBuf::from(dir).join(n));
        }
    };
    if cfg!(target_os = "windows") {
        let win = std::env::var("windir")
            .or_else(|_| std::env::var("SystemRoot"))
            .unwrap_or_else(|_| "C:\\Windows".into());
        let dir = format!("{win}\\Fonts");
        add(
            &dir,
            &[
                "malgun.ttf", // Korean
                "msyh.ttc",   // Chinese (Simplified)
                "msgothic.ttc",
                "YuGothR.ttc",
                "meiryo.ttc", // Japanese
                "msjh.ttc",   // Chinese (Traditional)
                "simsun.ttc",
                "nirmala.ttf", // Devanagari, Tamil, Telugu
                "tahoma.ttf",  // Thai, Arabic
                "segoeui.ttf",
            ],
        );
    } else if cfg!(target_os = "macos") {
        add(
            "/System/Library/Fonts",
            &[
                "AppleSDGothicNeo.ttc",
                "PingFang.ttc",
                "Hiragino Sans GB.ttc",
                "\u{30d2}\u{30e9}\u{30ae}\u{30ce}\u{89d2}\u{30b4}\u{30b7}\u{30c3}\u{30af} W3.ttc",
                "STHeiti Light.ttc",
                "Supplemental/Arial Unicode.ttf",
                "Supplemental/Devanagari Sangam MN.ttc",
                "Supplemental/Thonburi.ttc",
            ],
        );
        add("/Library/Fonts", &["Arial Unicode.ttf"]);
    } else if cfg!(target_os = "android") {
        add(
            "/system/fonts",
            &[
                "NotoSansCJK-Regular.ttc",
                "NotoSansCJKkr-Regular.otf",
                "NotoSansKR-Regular.otf",
                "NotoSansSC-Regular.otf",
                "NotoSansJP-Regular.otf",
                "DroidSansFallback.ttf",
                "NotoSansSymbols-Regular-Subsetted.ttf", // check marks and arrows used by the UI
                "NotoSansSymbols-Regular-Subsetted2.ttf",
                "NotoSansDevanagari-Regular.ttf",
                "NotoSansDevanagari-VF.ttf",
                "NotoSansThai-Regular.ttf",
                "NotoSansArabic-Regular.ttf",
                "NotoNaskhArabic-Regular.ttf",
                "NotoSansHebrew-Regular.ttf",
                "NotoSansTamil-Regular.ttf",
                "NotoSansTelugu-Regular.ttf",
            ],
        );
    } else {
        for dir in [
            "/usr/share/fonts/opentype/noto",
            "/usr/share/fonts/noto-cjk",
            "/usr/share/fonts/truetype/noto",
            "/usr/share/fonts/google-noto-cjk",
            "/usr/share/fonts/google-noto-sans-cjk-fonts",
            "/usr/share/fonts/noto",
            "/usr/share/fonts/OTF",
            "/usr/share/fonts/TTF",
        ] {
            add(
                dir,
                &[
                    "NotoSansCJK-Regular.ttc",
                    "NotoSansCJKkr-Regular.otf",
                    "NotoSansCJKsc-Regular.otf",
                ],
            );
        }
        add(
            "/usr/share/fonts/truetype/droid",
            &["DroidSansFallbackFull.ttf", "DroidSansFallback.ttf"],
        );
        add(
            "/usr/share/fonts/truetype/wqy",
            &["wqy-microhei.ttc", "wqy-zenhei.ttc"],
        );
        for dir in [
            "/usr/share/fonts/truetype/noto",
            "/usr/share/fonts/noto",
            "/usr/share/fonts/TTF",
        ] {
            add(
                dir,
                &[
                    "NotoSansDevanagari-Regular.ttf",
                    "NotoSansThai-Regular.ttf",
                    "NotoSansArabic-Regular.ttf",
                    "NotoSansTamil-Regular.ttf",
                    "NotoSansTelugu-Regular.ttf",
                ],
            );
        }
    }
    v
}

/// Read up to [`MAX_FALLBACKS`] existing candidates: (font name, bytes).
pub fn load_system_fonts() -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    for path in candidate_fonts() {
        if out.len() >= MAX_FALLBACKS {
            break;
        }
        let Ok(meta) = std::fs::metadata(&path) else {
            continue;
        };
        if !meta.is_file() || meta.len() > MAX_FONT_BYTES {
            continue;
        }
        if let Ok(bytes) = std::fs::read(&path) {
            let name = format!(
                "system-{}",
                path.file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default()
            );
            out.push((name, bytes));
        }
    }
    out
}

/// Append `fonts` as the last fallbacks of the proportional and monospace families.
pub fn add_fallbacks(defs: &mut FontDefinitions, fonts: Vec<(String, Vec<u8>)>) {
    for (name, bytes) in fonts {
        defs.font_data
            .insert(name.clone(), Arc::new(FontData::from_owned(bytes)));
        for family in [FontFamily::Proportional, FontFamily::Monospace] {
            defs.families.entry(family).or_default().push(name.clone());
        }
    }
}

/// Install the fallback fonts into `ctx`; returns the names added.
pub fn install(ctx: &eframe::egui::Context) -> Vec<String> {
    let fonts = load_system_fonts();
    if fonts.is_empty() {
        return Vec::new();
    }
    let names: Vec<String> = fonts.iter().map(|(n, _)| n.clone()).collect();
    let mut defs = FontDefinitions::default();
    add_fallbacks(&mut defs, fonts);
    ctx.set_fonts(defs);
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn candidates_exist_for_this_platform() {
        let c = candidate_fonts();
        assert!(!c.is_empty());
        assert!(c.iter().all(|p| p.extension().is_some()));
    }

    #[test]
    fn fallbacks_are_appended_after_defaults() {
        let mut defs = FontDefinitions::default();
        let before = defs.families[&FontFamily::Proportional].len();
        add_fallbacks(&mut defs, vec![("fake".into(), vec![0u8; 4])]);
        let fam = &defs.families[&FontFamily::Proportional];
        assert_eq!(fam.len(), before + 1);
        assert_eq!(fam.last().unwrap(), "fake");
        assert!(defs.font_data.contains_key("fake"));
        assert_eq!(
            defs.families[&FontFamily::Monospace].last().unwrap(),
            "fake"
        );
    }
}
