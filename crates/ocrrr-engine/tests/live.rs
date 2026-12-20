//! Live tests with real models and rendered text. Gated by `OCRRR_LIVE=1` (they download about
//! 110 MB of models into `target/live-models` the first time, using `curl`).
//!
//!     $env:OCRRR_LIVE = "1"; cargo test -p ocrrr-engine --test live --release -- --nocapture

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use ab_glyph::{point, Font, FontVec, PxScale, ScaleFont};
use image::{Rgb, RgbImage};
use ocrrr_engine::{
    characters_from_dict, CtcRecognizer, DbDetector, DetectorOptions, LineRecognizer, LocalReader,
    ReadOptions,
};

const HF: &str = "https://huggingface.co/monkt/paddleocr-onnx/resolve/main";

fn live() -> bool {
    let on = std::env::var("OCRRR_LIVE").is_ok_and(|v| v == "1");
    if !on {
        eprintln!("skipped: set OCRRR_LIVE=1 to run");
    }
    on
}

fn cache() -> PathBuf {
    std::env::var_os("OCRRR_MODELS")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/live-models"))
}

fn fetch(url: &str, dest: &Path) {
    if dest.is_file() && dest.metadata().map(|m| m.len() > 1000).unwrap_or(false) {
        return;
    }
    std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
    let status = Command::new("curl")
        .args(["-sSL", "--fail", "-o"])
        .arg(dest)
        .arg(url)
        .status()
        .expect("curl is needed to download models");
    assert!(status.success(), "download of {url} failed");
}

fn model(path: &str, local: &str) -> PathBuf {
    let dest = cache().join(local);
    fetch(&format!("{HF}/{path}"), &dest);
    dest
}

fn recognizer(lang: &str) -> CtcRecognizer {
    let rec = model(
        &format!("languages/{lang}/rec.onnx"),
        &format!("{lang}/rec.onnx"),
    );
    let dict = model(
        &format!("languages/{lang}/dict.txt"),
        &format!("{lang}/dict.txt"),
    );
    let chars = characters_from_dict(&std::fs::read_to_string(dict).unwrap());
    CtcRecognizer::new(&rec, chars).expect("recognizer loads")
}

fn detector() -> DbDetector {
    let det = model("detection/v5/det.onnx", "det/det.onnx");
    DbDetector::new(&det, DetectorOptions::default()).expect("detector loads")
}

fn font(names: &[&str], fallback_url: &str) -> FontVec {
    let dirs = [
        "C:/Windows/Fonts",
        "/usr/share/fonts/truetype/noto",
        "/usr/share/fonts/truetype/dejavu",
        "/System/Library/Fonts/Supplemental",
    ];
    for d in dirs {
        for n in names {
            if let Ok(bytes) = std::fs::read(Path::new(d).join(n)) {
                if let Ok(f) = FontVec::try_from_vec(bytes) {
                    return f;
                }
            }
        }
    }
    let dest = cache()
        .join("fonts")
        .join(Path::new(fallback_url).file_name().unwrap());
    fetch(fallback_url, &dest);
    FontVec::try_from_vec(std::fs::read(dest).unwrap()).expect("font parses")
}

fn korean_font() -> FontVec {
    font(
        &["malgun.ttf", "NotoSansKR-Regular.otf"],
        "https://github.com/google/fonts/raw/main/ofl/notosanskr/NotoSansKR%5Bwght%5D.ttf",
    )
}

fn latin_font() -> FontVec {
    font(
        &["arial.ttf", "DejaVuSans.ttf"],
        "https://github.com/google/fonts/raw/main/ofl/notosans/NotoSans%5Bwdth%2Cwght%5D.ttf",
    )
}

/// Draw `text` with its baseline-top at (`x`, `y`); returns the right edge.
fn draw(
    img: &mut RgbImage,
    font: &FontVec,
    size: f32,
    x: f32,
    y: f32,
    text: &str,
    color: [u8; 3],
) -> f32 {
    let scaled = font.as_scaled(PxScale::from(size));
    let mut caret = x;
    let baseline = y + scaled.ascent();
    let mut prev = None;
    for c in text.chars() {
        let id = font.glyph_id(c);
        if let Some(p) = prev {
            caret += scaled.kern(p, id);
        }
        let glyph = id.with_scale_and_position(PxScale::from(size), point(caret, baseline));
        caret += scaled.h_advance(id);
        prev = Some(id);
        if let Some(outline) = font.outline_glyph(glyph) {
            let b = outline.px_bounds();
            outline.draw(|gx, gy, cov| {
                let (px, py) = (b.min.x as i32 + gx as i32, b.min.y as i32 + gy as i32);
                if px >= 0 && py >= 0 && (px as u32) < img.width() && (py as u32) < img.height() {
                    let dst = img.get_pixel_mut(px as u32, py as u32);
                    for k in 0..3 {
                        dst.0[k] =
                            (dst.0[k] as f32 * (1.0 - cov) + color[k] as f32 * cov).round() as u8;
                    }
                }
            });
        }
    }
    caret
}

fn line_image(font: &FontVec, size: f32, text: &str, bg: [u8; 3], fg: [u8; 3]) -> RgbImage {
    let width = {
        let mut probe = RgbImage::new(4000, (size * 2.0) as u32);
        draw(&mut probe, font, size, 0.0, 0.0, text, [0; 3]) as u32
    };
    let mut img = RgbImage::from_pixel(width + 40, (size * 1.6) as u32, Rgb(bg));
    draw(&mut img, font, size, 20.0, size * 0.2, text, fg);
    img
}

fn edit_distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut cur = vec![i];
        for j in 1..=b.len() {
            cur.push(
                (prev[j] + 1)
                    .min(cur[j - 1] + 1)
                    .min(prev[j - 1] + usize::from(a[i - 1] != b[j - 1])),
            );
        }
        prev = cur;
    }
    prev[b.len()]
}

fn squash(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).collect()
}

#[test]
fn recognizes_korean_and_english_lines() {
    if !live() {
        return;
    }
    let ko = recognizer("korean");
    let kfont = korean_font();
    let sentences = [
        "대한민국의 수도는 서울입니다.",
        "드루이드가 숲으로 들어갔다.",
        "\"정말 그렇게 생각하세요?\" 그가 물었다.",
    ];
    let imgs: Vec<RgbImage> = sentences
        .iter()
        .map(|s| line_image(&kfont, 40.0, s, [255; 3], [0; 3]))
        .collect();
    let t = Instant::now();
    let out = ko.read(&imgs).unwrap();
    eprintln!("korean: {} lines in {:?}", out.len(), t.elapsed());
    for (s, r) in sentences.iter().zip(&out) {
        eprintln!("  want {s:?}\n  got  {:?} ({:.3})", r.text, r.score);
        assert!(
            edit_distance(&squash(s), &squash(&r.text)) <= 1,
            "{s} vs {}",
            r.text
        );
        assert!(r.score > 0.6);
    }

    let en = recognizer("english");
    let afont = latin_font();
    let lines = [
        "The quick brown fox jumps over the lazy dog",
        "Hello, world! 12345",
    ];
    let imgs: Vec<RgbImage> = lines
        .iter()
        .map(|s| line_image(&afont, 36.0, s, [255; 3], [0; 3]))
        .collect();
    let out = en.read(&imgs).unwrap();
    for (s, r) in lines.iter().zip(&out) {
        eprintln!("  want {s:?}\n  got  {:?} ({:.3})", r.text, r.score);
        assert!(
            edit_distance(&squash(s), &squash(&r.text)) <= 1,
            "{s} vs {}",
            r.text
        );
    }
    // Order is kept whatever the batching (6 per batch, sorted by width): 9 lines of mixed width.
    let mixed: Vec<RgbImage> = (0..9)
        .map(|i| {
            line_image(
                &afont,
                30.0,
                &"word ".repeat(1 + (i * 5) % 7),
                [255; 3],
                [0; 3],
            )
        })
        .collect();
    let out = en.read(&mixed).unwrap();
    for (i, r) in out.iter().enumerate() {
        let words = r.text.split_whitespace().count();
        assert_eq!(words, 1 + (i * 5) % 7, "line {i}: {:?}", r.text);
    }
}

#[test]
fn reads_a_prose_page_by_cutting_lines() {
    if !live() {
        return;
    }
    let kfont = korean_font();
    let rows = [
        "그날 밤 드루이드는 오래된 숲의 깊은 곳으로",
        "걸어 들어갔다. 달빛이 나뭇잎 사이로 스며들어",
        "길을 비추고 있었다.",
        "  다음 날 아침이 되자 숲은 고요해졌다.",
    ];
    let mut page = RgbImage::from_pixel(800, 400, Rgb([255; 3]));
    for (i, r) in rows.iter().enumerate() {
        draw(
            &mut page,
            &kfont,
            30.0,
            40.0,
            40.0 + i as f32 * 60.0,
            r,
            [10, 10, 10],
        );
    }
    let reader = LocalReader::new(Box::new(recognizer("korean")), None, ReadOptions::default());
    let t = Instant::now();
    let r = reader.read_image(&page).unwrap();
    eprintln!(
        "prose page: {:?}, lines {:?}, paragraphs {:?}",
        t.elapsed(),
        r.lines.iter().map(|l| &l.text).collect::<Vec<_>>(),
        r.paragraphs
    );
    assert!(!r.used_detector);
    assert_eq!(r.lines.len(), 4);
    for (row, line) in rows.iter().zip(&r.lines) {
        assert!(
            edit_distance(&squash(row), &squash(&line.text)) <= 2,
            "{row} vs {}",
            line.text
        );
    }
    assert_eq!(r.paragraphs.len(), 2, "{:?}", r.paragraphs);
}

#[test]
fn detects_text_on_coloured_background_and_blocks() {
    if !live() {
        return;
    }
    let afont = latin_font();
    // A coloured poster: blue background, two blocks of white text far apart, plus a dark block.
    let mut img = RgbImage::from_pixel(900, 600, Rgb([30, 80, 170]));
    draw(
        &mut img,
        &afont,
        44.0,
        60.0,
        60.0,
        "Summer Festival 2025",
        [255, 255, 255],
    );
    draw(
        &mut img,
        &afont,
        44.0,
        60.0,
        130.0,
        "Free entry for everyone",
        [255, 255, 255],
    );
    for y in 380..560 {
        for x in 450..860 {
            img.put_pixel(x, y, Rgb([240, 220, 40]));
        }
    }
    draw(
        &mut img,
        &afont,
        36.0,
        480.0,
        420.0,
        "Open daily",
        [20, 20, 20],
    );
    draw(
        &mut img,
        &afont,
        36.0,
        480.0,
        480.0,
        "from nine to five",
        [20, 20, 20],
    );

    let det = detector();
    let t = Instant::now();
    let boxes = det.detect(&img).unwrap();
    eprintln!("detector: {} boxes in {:?}", boxes.len(), t.elapsed());
    for b in &boxes {
        eprintln!("  {:?} {:.2}", b.points, b.score);
    }
    assert!(boxes.len() >= 4, "{boxes:?}");
    // Reading order: top to bottom.
    let tops: Vec<f32> = boxes.iter().map(|b| b.bounds().1).collect();
    assert!(tops.windows(2).all(|w| w[0] <= w[1] + 30.0), "{tops:?}");

    let reader = LocalReader::new(
        Box::new(recognizer("english")),
        Some(det),
        ReadOptions::default(),
    );
    let t = Instant::now();
    let r = reader.read_image(&img).unwrap();
    eprintln!(
        "poster: {:?}, lines {:?}",
        t.elapsed(),
        r.lines
            .iter()
            .map(|l| (&l.text, l.bbox))
            .collect::<Vec<_>>()
    );
    assert!(r.used_detector);
    let all = squash(
        &r.lines
            .iter()
            .map(|l| l.text.as_str())
            .collect::<Vec<_>>()
            .join(" "),
    )
    .to_lowercase();
    for want in [
        "summerfestival2025",
        "freeentryforeveryone",
        "opendaily",
        "fromninetofive",
    ] {
        assert!(
            all.contains(want)
                || edit_distance(want, &all).saturating_sub(all.len().saturating_sub(want.len()))
                    <= 2
                || all.contains(&want[..want.len() - 1]),
            "{want} not in {all}"
        );
    }
}

#[test]
fn detector_page_benchmark() {
    if !live() {
        return;
    }
    // A full prose page forced through the detector: the cost of the whole pipeline per page.
    let kfont = korean_font();
    let mut page = RgbImage::from_pixel(900, 1300, Rgb([255; 3]));
    for i in 0..22 {
        draw(
            &mut page,
            &kfont,
            32.0,
            60.0,
            50.0 + i as f32 * 55.0,
            "그날 밤 드루이드는 오래된 숲의 깊은 곳으로 걸어 들어갔다.",
            [0; 3],
        );
    }
    let opts = ReadOptions {
        force_detector: true,
        ..Default::default()
    };
    let det_reader = LocalReader::new(Box::new(recognizer("korean")), Some(detector()), opts);
    let cut_reader = LocalReader::new(Box::new(recognizer("korean")), None, ReadOptions::default());
    for round in 0..2 {
        let t = Instant::now();
        let a = det_reader.read_image(&page).unwrap();
        let da = t.elapsed();
        let t = Instant::now();
        let b = cut_reader.read_image(&page).unwrap();
        eprintln!(
            "round {round}: detector path {da:?} ({} lines), line-cut path {:?} ({} lines)",
            a.lines.len(),
            t.elapsed(),
            b.lines.len()
        );
        assert!(a.used_detector && !b.used_detector);
        assert_eq!(b.lines.len(), 22);
        assert!(a.lines.len() >= 20);
    }
}

fn serif_font() -> FontVec {
    font(
        &["georgia.ttf", "times.ttf", "DejaVuSerif.ttf"],
        "https://github.com/google/fonts/raw/main/ofl/notosans/NotoSans%5Bwdth%2Cwght%5D.ttf",
    )
}

/// Character error rate of `got` against `want`, ignoring white space.
fn cer(want: &str, got: &str) -> f64 {
    let want = squash(want);
    edit_distance(&want, &squash(got)) as f64 / want.chars().count().max(1) as f64
}

/// `rows` drawn `size * leading` pixels apart: at 1.0 the descenders of a line meet the ascenders
/// of the next.
fn tight_page(font: &FontVec, size: f32, leading: f32, rows: &[&str]) -> RgbImage {
    let pitch = size * leading;
    let mut page = RgbImage::from_pixel(
        1200,
        (pitch * rows.len() as f32 + 2.0 * size) as u32,
        Rgb([255; 3]),
    );
    for (i, r) in rows.iter().enumerate() {
        draw(
            &mut page,
            font,
            size,
            50.0,
            size + i as f32 * pitch,
            r,
            [0; 3],
        );
    }
    page
}

#[test]
fn reads_tight_leading_prose_with_and_without_the_detector() {
    if !live() {
        return;
    }
    let english = [
        "Chapter One",
        "The books were stacked high on every shelf,",
        "and dust drifted through the morning light.",
        "She opened the oldest volume with care",
        "and began to read aloud.",
    ];
    let korean = [
        "그날 밤 드루이드는 오래된 숲의 깊은 곳으로",
        "걸어 들어갔다. 달빛이 나뭇잎 사이로 스며들어",
        "길을 비추고 있었다. 다음 날 아침이 되자",
        "숲은 고요해졌다. 바람 소리만 들렸다.",
    ];
    // (name, font, size, leading, rows, recognizer): leadings from roomy to overlapping.
    let serif = serif_font();
    let kfont = korean_font();
    #[allow(clippy::type_complexity)]
    let mut cases: Vec<(String, &FontVec, f32, f32, &[&str], &str)> = Vec::new();
    for leading in [1.5f32, 1.15, 1.05, 0.95, 0.9] {
        cases.push((
            format!("serif en x{leading}"),
            &serif,
            34.0,
            leading,
            &english,
            "english",
        ));
    }
    for leading in [1.6f32, 1.3, 1.15, 1.05, 1.0] {
        cases.push((
            format!("malgun ko x{leading}"),
            &kfont,
            34.0,
            leading,
            &korean,
            "korean",
        ));
    }
    let mut failures = Vec::new();
    for (name, font, size, leading, rows, lang) in &cases {
        let img = tight_page(font, *size, *leading, rows);
        let want = rows.join(" ");
        for force_detector in [false, true] {
            let opts = ReadOptions {
                force_detector,
                force_line_cut: !force_detector,
                ..Default::default()
            };
            let reader = LocalReader::new(Box::new(recognizer(lang)), Some(detector()), opts);
            let r = reader.read_image(&img).unwrap();
            let got = r
                .lines
                .iter()
                .map(|l| l.text.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            let rate = cer(&want, &got);
            eprintln!("{name:<20} detector {force_detector:<5} lines {} text page {} CER {rate:.3}\n    {got:?}", r.lines.len(), ocrrr_engine::is_text_page(&img));
            if rate > 0.10 || r.lines.len() != rows.len() {
                failures.push(format!(
                    "{name} detector={force_detector}: {} lines, CER {rate:.3}: {got:?}",
                    r.lines.len()
                ));
            }
        }
        // Auto mode (what the pipeline runs): whichever path the page takes must read it.
        let reader = LocalReader::new(
            Box::new(recognizer(lang)),
            Some(detector()),
            ReadOptions::default(),
        );
        let got = reader
            .read_image(&img)
            .unwrap()
            .lines
            .iter()
            .map(|l| l.text.clone())
            .collect::<Vec<_>>()
            .join(" ");
        let rate = cer(&want, &got);
        eprintln!("{name:<20} auto CER {rate:.3}");
        if rate > 0.10 {
            failures.push(format!("{name} auto: CER {rate:.3}: {got:?}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
