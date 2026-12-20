//! End-to-end test with real models and rendered text, gated by `OCRRR_LIVE=1`.
//!
//!     $env:OCRRR_LIVE = "1"; cargo test -p ocrrr-core --test e2e_live --release -- --nocapture
//!
//! It renders text images itself (system fonts, else Noto fonts downloaded with `curl` into the
//! cache), runs `run_job` with `ModelChoice::Auto` + `Language::Auto` and real models downloaded
//! from Hugging Face (about 100 MB the first time: set `OCRRR_MODELS_DIR` to keep them, the default
//! is `target/e2e-models`), and checks the character error rate of the result files.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::sync::Mutex;
use std::time::Instant;

use ab_glyph::{point, Font, FontVec, PxScale, ScaleFont};
use image::{Rgb, RgbImage};
use ocrrr_core::{run_job, Event, Job, LocalOcr, ModelChoice, OutputFormat, PipelineConfig};
use ocrrr_models::Language;

const MAX_CER: f64 = 0.10;

fn cache() -> PathBuf {
    let dir = match std::env::var_os("OCRRR_MODELS_DIR") {
        Some(d) if !d.is_empty() => PathBuf::from(d),
        _ => Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/e2e-models"),
    };
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

// -- fonts -------------------------------------------------------------------------------------

const FONT_DIRS: &[&str] = &[
    "C:/Windows/Fonts",
    "/System/Library/Fonts",
    "/System/Library/Fonts/Supplemental",
    "/Library/Fonts",
    "/usr/share/fonts/truetype/noto",
    "/usr/share/fonts/opentype/noto",
    "/usr/share/fonts/noto-cjk",
    "/usr/share/fonts/truetype/dejavu",
    "/usr/share/fonts/truetype/liberation",
];

const GF: &str = "https://github.com/google/fonts/raw/main/ofl";

fn load_font(names: &[&str], url: &str) -> FontVec {
    for dir in FONT_DIRS {
        for name in names {
            if let Ok(bytes) = std::fs::read(Path::new(dir).join(name)) {
                if let Ok(f) = FontVec::try_from_vec_and_index(bytes, 0) {
                    return f;
                }
            }
        }
    }
    let dest = cache().join("fonts").join(
        url.rsplit('/')
            .next()
            .unwrap()
            .replace("%5B", "[")
            .replace("%5D", "]"),
    );
    if !dest.is_file() || dest.metadata().map(|m| m.len() < 10_000).unwrap_or(true) {
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        eprintln!("downloading font {url}");
        let ok = Command::new("curl")
            .args(["-sSL", "--fail", "-o"])
            .arg(&dest)
            .arg(url)
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        assert!(
            ok,
            "no system font among {names:?} and the download of {url} failed"
        );
    }
    FontVec::try_from_vec(std::fs::read(&dest).unwrap()).expect("font parses")
}

fn latin_font() -> FontVec {
    load_font(
        &[
            "arial.ttf",
            "Arial.ttf",
            "Arial Unicode.ttf",
            "NotoSans-Regular.ttf",
            "DejaVuSans.ttf",
            "LiberationSans-Regular.ttf",
        ],
        &format!("{GF}/notosans/NotoSans%5Bwdth,wght%5D.ttf"),
    )
}
fn greek_font() -> FontVec {
    latin_font()
}
fn korean_font() -> FontVec {
    load_font(
        &[
            "malgun.ttf",
            "AppleSDGothicNeo.ttc",
            "NotoSansKR-Regular.otf",
            "NotoSansCJK-Regular.ttc",
        ],
        &format!("{GF}/notosanskr/NotoSansKR%5Bwght%5D.ttf"),
    )
}
fn japanese_font() -> FontVec {
    load_font(
        &[
            "msgothic.ttc",
            "YuGothR.ttc",
            "meiryo.ttc",
            "NotoSansJP-Regular.otf",
            "NotoSansCJK-Regular.ttc",
        ],
        &format!("{GF}/notosansjp/NotoSansJP%5Bwght%5D.ttf"),
    )
}
fn chinese_font() -> FontVec {
    load_font(
        &[
            "msyh.ttc",
            "simsun.ttc",
            "NotoSansSC-Regular.otf",
            "NotoSansCJK-Regular.ttc",
        ],
        &format!("{GF}/notosanssc/NotoSansSC%5Bwght%5D.ttf"),
    )
}

// -- rendering ---------------------------------------------------------------------------------

fn draw(img: &mut RgbImage, font: &FontVec, size: f32, x: f32, y: f32, text: &str, color: [u8; 3]) {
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
}

fn page(font: &FontVec, size: f32, lines: &[&str], bg: [u8; 3], fg: [u8; 3]) -> RgbImage {
    let step = size * 1.7;
    let mut img = RgbImage::from_pixel(1100, (step * lines.len() as f32 + 60.0) as u32, Rgb(bg));
    for (i, l) in lines.iter().enumerate() {
        draw(&mut img, font, size, 30.0, 30.0 + i as f32 * step, l, fg);
    }
    img
}

// -- scoring -----------------------------------------------------------------------------------

fn squash(s: &str) -> Vec<char> {
    s.chars().filter(|c| !c.is_whitespace()).collect()
}

fn edit_distance(a: &[char], b: &[char]) -> usize {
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

/// Character error rate of `got` against `want`, ignoring whitespace.
fn cer(want: &str, got: &str) -> f64 {
    let (w, g) = (squash(want), squash(got));
    edit_distance(&w, &g) as f64 / w.len().max(1) as f64
}

// -- the job runner ----------------------------------------------------------------------------

struct Run {
    text: String,
    log: Vec<String>,
    secs: f64,
}

fn job(dir: &Path, name: &str, img: &RgbImage, model: ModelChoice, language: Language) -> Run {
    let inputs = dir.join("in").join(name);
    std::fs::create_dir_all(&inputs).unwrap();
    img.save(inputs.join(format!("{name}.png"))).unwrap();
    // Kept next to the models so a failure can be reproduced with the CLI.
    let keep = cache().join("images");
    std::fs::create_dir_all(&keep).unwrap();
    img.save(keep.join(format!("{name}.png"))).unwrap();
    let out = dir.join("out");
    let config = PipelineConfig {
        model,
        language,
        output_format: OutputFormat::Txt,
        ..PipelineConfig::default()
    };
    let job = Job {
        inputs: vec![inputs],
        output_dir: out,
        job_name: name.to_string(),
        config,
    };
    let log = Mutex::new(Vec::new());
    let events = |e: Event| match e {
        Event::Log(l) => {
            eprintln!("    [{name}] {l}");
            log.lock().unwrap().push(l);
        }
        Event::Download { .. } | Event::Stream(_) | Event::Progress { .. } => {}
        Event::ImageDone { .. } => {}
        Event::ImageFailed { error, .. } => panic!("{name}: image failed: {error}"),
    };
    let t = Instant::now();
    let summary = run_job(&job, &AtomicBool::new(false), &events)
        .unwrap_or_else(|e| panic!("{name}: job failed: {e:#}"));
    let secs = t.elapsed().as_secs_f64();
    assert_eq!(summary.failed, 0, "{name}");
    assert_eq!(summary.processed, 1, "{name}");
    let text = std::fs::read_to_string(&summary.outputs[0]).unwrap();
    Run {
        text,
        log: log.into_inner().unwrap(),
        secs,
    }
}

struct Case {
    name: &'static str,
    lang: Language,
    lines: &'static [&'static str],
    bg: [u8; 3],
    fg: [u8; 3],
}

const WHITE: [u8; 3] = [255; 3];
const BLACK: [u8; 3] = [0; 3];

#[test]
fn local_ocr_end_to_end() {
    if !std::env::var("OCRRR_LIVE").is_ok_and(|v| v == "1") {
        eprintln!("skipped: set OCRRR_LIVE=1 to run the live end-to-end test (downloads models)");
        return;
    }
    if std::env::var_os("OCRRR_MODELS_DIR").is_none_or(|v| v.is_empty()) {
        ocrrr_models::set_default_root(cache().join("models"));
    }
    let tmp = tempfile::tempdir().unwrap();

    let latin = latin_font();
    let korean = korean_font();
    let japanese = japanese_font();
    let chinese = chinese_font();
    let greek = greek_font();

    // (case, font, size)
    let cases: Vec<(Case, &FontVec, f32)> = vec![
        (
            Case {
                name: "english",
                lang: Language::English,
                lines: &[
                    "The quick brown fox jumps over the lazy dog.",
                    "Reading text from images is a useful skill.",
                    "Nothing is impossible to a willing heart.",
                ],
                bg: WHITE,
                fg: BLACK,
            },
            &latin,
            34.0,
        ),
        (
            Case {
                name: "korean",
                lang: Language::Korean,
                lines: &[
                    "빠른 갈색 여우가 게으른 개를 뛰어넘었다.",
                    "이미지에서 글자를 읽는 것은 유용하다.",
                    "마음먹으면 불가능한 일은 없다.",
                ],
                bg: WHITE,
                fg: BLACK,
            },
            &korean,
            34.0,
        ),
        (
            Case {
                name: "japanese",
                lang: Language::Japanese,
                lines: &[
                    "これは日本語のテストです。",
                    "吾輩は猫である。名前はまだ無い。",
                    "どこで生れたかとんと見当がつかぬ。",
                ],
                bg: WHITE,
                fg: BLACK,
            },
            &japanese,
            34.0,
        ),
        (
            Case {
                name: "chinese",
                lang: Language::ChineseSimplified,
                lines: &[
                    "这是一个中文测试句子。",
                    "天下大势，分久必合，合久必分。",
                    "学而时习之，不亦说乎。",
                ],
                bg: WHITE,
                fg: BLACK,
            },
            &chinese,
            34.0,
        ),
        (
            Case {
                name: "russian",
                lang: Language::Cyrillic,
                lines: &[
                    "Быстрая коричневая лиса прыгает через собаку.",
                    "Чтение текста с изображений полезно.",
                    "Нет ничего невозможного для желающего сердца.",
                ],
                bg: WHITE,
                fg: BLACK,
            },
            &latin,
            34.0,
        ),
        (
            Case {
                name: "greek",
                lang: Language::Greek,
                lines: &[
                    "Η γρήγορη καφέ αλεπού πηδά πάνω από το σκυλί.",
                    "Η ανάγνωση κειμένου από εικόνες είναι χρήσιμη.",
                    "Τίποτα δεν είναι αδύνατο για μια θελημένη καρδιά.",
                ],
                bg: WHITE,
                fg: BLACK,
            },
            &greek,
            34.0,
        ),
        // Coloured backgrounds: not a plain text page, so the DB detector path is used.
        (
            Case {
                name: "russian_colour",
                lang: Language::Cyrillic,
                lines: &[
                    "Быстрая коричневая лиса прыгает через собаку.",
                    "Чтение текста с изображений полезно.",
                    "Нет ничего невозможного для желающего сердца.",
                ],
                bg: [43, 76, 126],
                fg: [245, 230, 200],
            },
            &latin,
            34.0,
        ),
        (
            Case {
                name: "english_colour",
                lang: Language::English,
                lines: &[
                    "The quick brown fox jumps over the lazy dog.",
                    "Reading text from images is a useful skill.",
                    "Nothing is impossible to a willing heart.",
                ],
                bg: [244, 213, 141],
                fg: [27, 27, 58],
            },
            &latin,
            34.0,
        ),
        (
            Case {
                name: "korean_colour",
                lang: Language::Korean,
                lines: &[
                    "빠른 갈색 여우가 게으른 개를 뛰어넘었다.",
                    "이미지에서 글자를 읽는 것은 유용하다.",
                    "마음먹으면 불가능한 일은 없다.",
                ],
                bg: [30, 61, 47],
                fg: [234, 234, 234],
            },
            &korean,
            34.0,
        ),
    ];

    let mut report = Vec::new();
    for (case, font, size) in &cases {
        let img = page(font, *size, case.lines, case.bg, case.fg);
        let want = case.lines.join(" ");
        // Model Auto + language Auto: detection picks the language and the model.
        let run = job(
            tmp.path(),
            case.name,
            &img,
            ModelChoice::Auto,
            Language::Auto,
        );
        let rate = cer(&want, &run.text);
        let detected = run
            .log
            .iter()
            .find(|l| l.starts_with("Detected language:"))
            .cloned()
            .unwrap_or_default();
        eprintln!(
            "{:<16} CER {:.3} in {:.1}s  {detected}\n    got: {:?}",
            case.name,
            rate,
            run.secs,
            run.text.trim()
        );
        report.push(format!(
            "{:<16} CER {:.3} {:>6.1}s",
            case.name, rate, run.secs
        ));
        assert!(
            rate <= MAX_CER,
            "{}: CER {rate:.3} > {MAX_CER}: want {want:?} got {:?}",
            case.name,
            run.text
        );
        let want_lang = case.lang.label();
        assert!(
            detected.contains(want_lang),
            "{}: expected detection of {want_lang}, log {detected:?}",
            case.name
        );
    }

    // An explicit language skips detection entirely.
    {
        let (case, font, size) = &cases[1];
        let img = page(font, *size, case.lines, WHITE, BLACK);
        let run = job(
            tmp.path(),
            "korean_explicit",
            &img,
            ModelChoice::Auto,
            Language::Korean,
        );
        let rate = cer(&case.lines.join(" "), &run.text);
        eprintln!("korean_explicit  CER {rate:.3} in {:.1}s", run.secs);
        assert!(rate <= MAX_CER, "got {:?}", run.text);
        assert!(
            !run.log.iter().any(|l| l.starts_with("Detected language")),
            "explicit language must not detect: {:?}",
            run.log
        );
        report.push(format!("korean_explicit  CER {rate:.3} {:>6.1}s", run.secs));
    }

    // A custom Hugging Face recognizer (owner/name/folder).
    {
        let (case, font, size) = &cases[0];
        let img = page(font, *size, case.lines, WHITE, BLACK);
        let run = job(
            tmp.path(),
            "custom_english",
            &img,
            ModelChoice::Custom("monkt/paddleocr-onnx/languages/english".into()),
            Language::Auto,
        );
        let rate = cer(&case.lines.join(" "), &run.text);
        eprintln!("custom_english   CER {rate:.3} in {:.1}s", run.secs);
        assert!(rate <= MAX_CER, "got {:?}", run.text);
        report.push(format!("custom_english   CER {rate:.3} {:>6.1}s", run.secs));
    }

    // GGUF repos are refused with a clear message (a small public GGUF-only repo).
    {
        let ocr = LocalOcr::with_default_store(true);
        let err = ocr
            .prepare(
                &ModelChoice::Custom("ggml-org/tiny-llamas".into()),
                Language::Auto,
                &|_| {},
            )
            .expect_err("a GGUF repo must be refused");
        let msg = format!("{err:#}");
        eprintln!("gguf refusal: {msg}");
        assert!(msg.contains("GGUF"), "{msg}");
    }

    eprintln!("\n== summary ==\n{}", report.join("\n"));
}
