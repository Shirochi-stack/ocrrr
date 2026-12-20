//! Pure helpers (no egui): HTML to text, file walking, formatting, progress.json.

use std::cmp::Ordering;
use std::path::{Path, PathBuf};

use regex::Regex;

use ocrrr_core::config::{IMAGE_EXTS, RESULTS_DIR_NAME};

/// Result file extensions the results browser lists.
pub const RESULT_EXTS: &[&str] = &["html", "htm", "txt", "md", "json"];

/// Plain text of an HTML result: block ends become blank lines, tags are dropped, entities decoded.
pub fn html_to_text(html: &str) -> String {
    let head = Regex::new(r"(?is)<(head|script|style)\b.*?</(head|script|style)>").unwrap();
    let s = head.replace_all(html, "");
    let br = Regex::new(r"(?i)<br\s*/?>").unwrap();
    let s = br.replace_all(&s, "\n");
    let block_end = Regex::new(r"(?i)</(p|div|h[1-6]|li|tr|blockquote|section|article)>").unwrap();
    let s = block_end.replace_all(&s, "\n\n");
    let tags = Regex::new(r"(?s)<[^>]*>").unwrap();
    let s = tags.replace_all(&s, "");
    let s = decode_entities(&s);
    let many = Regex::new(r"\n{3,}").unwrap();
    let s = many.replace_all(&s, "\n\n");
    s.trim().to_string()
}

/// Plain text (tags dropped, no layout) used by "scan all" searches.
pub fn strip_tags(html: &str) -> String {
    let tags = Regex::new(r"(?s)<[^>]*>").unwrap();
    decode_entities(&tags.replace_all(html, ""))
}

pub fn decode_entities(s: &str) -> String {
    let re = Regex::new(r"&(#[0-9]+|#[xX][0-9a-fA-F]+|[a-zA-Z]+);").unwrap();
    re.replace_all(s, |c: &regex::Captures| {
        let name = &c[1];
        let ch = if let Some(hex) = name.strip_prefix("#x").or_else(|| name.strip_prefix("#X")) {
            u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)
        } else if let Some(dec) = name.strip_prefix('#') {
            dec.parse::<u32>().ok().and_then(char::from_u32)
        } else {
            match name {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "nbsp" => Some('\u{a0}'),
                "hellip" => Some('\u{2026}'),
                "mdash" => Some('\u{2014}'),
                "ndash" => Some('\u{2013}'),
                _ => None,
            }
        };
        match ch {
            Some(ch) => ch.to_string(),
            None => c[0].to_string(),
        }
    })
    .into_owned()
}

/// Byte ranges of every case-insensitive occurrence of `term` in `text`.
pub fn find_matches(text: &str, term: &str) -> Vec<(usize, usize)> {
    let term = term.trim();
    if term.is_empty() {
        return Vec::new();
    }
    match Regex::new(&format!("(?i){}", regex::escape(term))) {
        Ok(re) => re.find_iter(text).map(|m| (m.start(), m.end())).collect(),
        Err(_) => Vec::new(),
    }
}

/// "12.3 MB" style size.
pub fn format_bytes(n: u64) -> String {
    const KB: f64 = 1024.0;
    let f = n as f64;
    if f >= KB * KB * KB {
        format!("{:.1} GB", f / (KB * KB * KB))
    } else if f >= KB * KB {
        format!("{:.1} MB", f / (KB * KB))
    } else if f >= KB {
        format!("{:.0} KB", f / KB)
    } else {
        format!("{n} B")
    }
}

/// "~8 MB" style hint for a download.
pub fn size_hint_mb(n: u64) -> String {
    let mb = (n as f64 / (1024.0 * 1024.0)).round().max(1.0);
    format!("~{mb:.0} MB")
}

pub fn is_image_path(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .map(|e| IMAGE_EXTS.iter().any(|x| x.eq_ignore_ascii_case(e)))
        .unwrap_or(false)
}

/// Natural ordering: digit runs compare by value ("2.png" < "10.png"), case-insensitive.
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (mut ai, mut bi) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (ai.peek().copied(), bi.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) => {
                if x.is_ascii_digit() && y.is_ascii_digit() {
                    let mut na = String::new();
                    while let Some(&c) = ai.peek() {
                        if c.is_ascii_digit() {
                            na.push(c);
                            ai.next();
                        } else {
                            break;
                        }
                    }
                    let mut nb = String::new();
                    while let Some(&c) = bi.peek() {
                        if c.is_ascii_digit() {
                            nb.push(c);
                            bi.next();
                        } else {
                            break;
                        }
                    }
                    let (ta, tb) = (na.trim_start_matches('0'), nb.trim_start_matches('0'));
                    let ord = ta.len().cmp(&tb.len()).then_with(|| ta.cmp(tb));
                    if ord != Ordering::Equal {
                        return ord;
                    }
                } else {
                    let (lx, ly) = (
                        x.to_lowercase().next().unwrap_or(x),
                        y.to_lowercase().next().unwrap_or(y),
                    );
                    if lx != ly {
                        return lx.cmp(&ly);
                    }
                    ai.next();
                    bi.next();
                }
            }
        }
    }
}

/// Image files in `paths`: files taken as they are (when they are images), folders walked
/// recursively; each folder's files in natural order.
pub fn walk_images(paths: &[PathBuf]) -> Vec<PathBuf> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>, depth: usize) {
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        let mut files = Vec::new();
        let mut dirs = Vec::new();
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                dirs.push(p);
            } else if is_image_path(&p) {
                files.push(p);
            }
        }
        let key = |p: &PathBuf| {
            p.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
        };
        files.sort_by(|a, b| natural_cmp(&key(a), &key(b)));
        dirs.sort_by(|a, b| natural_cmp(&key(a), &key(b)));
        out.extend(files);
        if depth < 16 {
            for d in dirs {
                walk(&d, out, depth + 1);
            }
        }
    }
    let mut out = Vec::new();
    for p in paths {
        if p.is_dir() {
            walk(p, &mut out, 0);
        } else if is_image_path(p) {
            out.push(p.clone());
        }
    }
    out
}

/// The folder name shared by every path's parent, if there is exactly one.
pub fn common_parent_name(paths: &[String]) -> Option<String> {
    let mut names = paths.iter().map(|p| {
        Path::new(p)
            .parent()
            .and_then(|d| d.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    });
    let first = names.next()?;
    if first.is_empty() || names.any(|n| n != first) {
        return None;
    }
    Some(first)
}

/// `<output>/OCR Results/<job>`.
pub fn results_dir(output_dir: &Path, job_name: &str) -> PathBuf {
    output_dir.join(RESULTS_DIR_NAME).join(job_name)
}

/// Where output goes when the field is blank.
pub fn default_output_dir() -> PathBuf {
    if let Ok(p) = std::env::var("OCRRR_DEFAULT_OUTPUT") {
        if !p.is_empty() {
            return PathBuf::from(p);
        }
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

/// Finished images listed in a job's `progress.json` (`{"completed": [...]}`), sorted.
pub fn parse_progress(json: &str) -> Result<Vec<String>, String> {
    let v: serde_json::Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let mut done: Vec<String> = v
        .get("completed")
        .and_then(|c| c.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    done.sort();
    Ok(done)
}

/// Result files of one job folder (no backups, no progress.json), natural order.
pub fn result_files(job_dir: &Path) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(job_dir) else {
        return Vec::new();
    };
    let mut v: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            let ext = p
                .extension()
                .map(|e| e.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            p.is_file()
                && RESULT_EXTS.contains(&ext.as_str())
                && name != "progress.json"
                && !name.ends_with("_backup.html")
                && !name.ends_with(".bak")
        })
        .collect();
    v.sort_by(|a, b| {
        natural_cmp(
            &a.file_name().unwrap_or_default().to_string_lossy(),
            &b.file_name().unwrap_or_default().to_string_lossy(),
        )
    });
    v
}

/// (job name, job dir, files) for each job under `<output>/OCR Results`.
pub fn list_jobs(output_dir: &Path) -> Vec<(String, PathBuf, Vec<PathBuf>)> {
    let root = output_dir.join(RESULTS_DIR_NAME);
    let Ok(rd) = std::fs::read_dir(&root) else {
        return Vec::new();
    };
    let mut jobs: Vec<(String, PathBuf, Vec<PathBuf>)> = rd
        .flatten()
        .filter(|e| e.path().is_dir())
        .map(|e| {
            let dir = e.path();
            let files = result_files(&dir);
            (e.file_name().to_string_lossy().into_owned(), dir, files)
        })
        .filter(|(_, _, files)| !files.is_empty())
        .collect();
    jobs.sort_by(|a, b| natural_cmp(&a.0, &b.0));
    jobs
}

/// MIME type from an image path (png / jpeg / webp / gif / bmp).
pub fn mime_for(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .as_deref()
    {
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("gif") => "image/gif",
        Some("bmp") => "image/bmp",
        _ => "image/png",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_text() {
        let html = "<html><head><title>x</title></head><body><p>Hello &amp; <b>world</b></p><p>Line&nbsp;two<br>three</p></body></html>";
        let t = html_to_text(html);
        assert_eq!(t, "Hello & world\n\nLine\u{a0}two\nthree");
        assert_eq!(decode_entities("&#65;&#x42;&bogus;"), "AB&bogus;");
    }

    #[test]
    fn matches_case_insensitive() {
        let m = find_matches("Foo bar FOO", "foo");
        assert_eq!(m, vec![(0, 3), (8, 11)]);
        assert!(find_matches("abc", "  ").is_empty());
        // regex metacharacters are literal
        assert_eq!(find_matches("a.b axb", "a.b").len(), 1);
    }

    #[test]
    fn bytes() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(2048), "2 KB");
        assert_eq!(format_bytes(8 * 1024 * 1024), "8.0 MB");
        assert_eq!(size_hint_mb(84 * 1024 * 1024), "~84 MB");
        assert_eq!(size_hint_mb(10), "~1 MB");
    }

    #[test]
    fn natural_order() {
        let mut v = vec!["10.png", "2.png", "1.png", "B.png", "a.png"];
        v.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(v, vec!["1.png", "2.png", "10.png", "a.png", "B.png"]);
        assert_eq!(natural_cmp("001", "1"), Ordering::Equal);
    }

    #[test]
    fn image_detection_and_walk() {
        assert!(is_image_path(Path::new("a/B.JPG")));
        assert!(!is_image_path(Path::new("a/b.txt")));
        let dir = std::env::temp_dir().join(format!("ocrrr-gui-walk-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        for f in ["10.png", "2.png", "notes.txt", "sub/z.webp"] {
            std::fs::write(dir.join(f), b"x").unwrap();
        }
        let found = walk_images(std::slice::from_ref(&dir));
        let names: Vec<String> = found
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["2.png", "10.png", "z.webp"]);
        // a plain non-image file given directly is ignored, an image file is kept
        assert!(walk_images(&[dir.join("notes.txt")]).is_empty());
        assert_eq!(walk_images(&[dir.join("2.png")]).len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parent_name() {
        let a = vec!["/x/ch1/1.png".to_string(), "/x/ch1/2.png".to_string()];
        assert_eq!(common_parent_name(&a).as_deref(), Some("ch1"));
        let b = vec!["/x/ch1/1.png".to_string(), "/x/ch2/2.png".to_string()];
        assert_eq!(common_parent_name(&b), None);
        assert_eq!(common_parent_name(&[]), None);
    }

    #[test]
    fn progress_json() {
        let d = parse_progress(r#"{"completed": ["b", "a"], "other": 1}"#).unwrap();
        assert_eq!(d, vec!["a", "b"]);
        assert!(parse_progress("nope").is_err());
        assert!(parse_progress("{}").unwrap().is_empty());
    }

    #[test]
    fn results_listing() {
        let dir = std::env::temp_dir().join(format!("ocrrr-gui-res-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let job = dir.join("OCR Results").join("job1");
        std::fs::create_dir_all(&job).unwrap();
        for f in [
            "2.html",
            "10.html",
            "progress.json",
            "2_backup.html",
            "x.bak",
            "job1.epub",
        ] {
            std::fs::write(job.join(f), b"x").unwrap();
        }
        std::fs::create_dir_all(dir.join("OCR Results").join("empty")).unwrap();
        let jobs = list_jobs(&dir);
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].0, "job1");
        let names: Vec<_> = jobs[0]
            .2
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["2.html", "10.html"]);
        assert_eq!(results_dir(&dir, "job1"), job);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn mimes() {
        assert_eq!(mime_for(Path::new("a.JPG")), "image/jpeg");
        assert_eq!(mime_for(Path::new("a.png")), "image/png");
    }
}
