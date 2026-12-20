//! Printing of job events: streamed text, progress bars, download bars, JSON event lines.

use std::collections::HashMap;
use std::io::{IsTerminal, Write};
use std::path::Path;
use std::sync::Mutex;

use indicatif::{MultiProgress, ProgressBar, ProgressDrawTarget, ProgressStyle};
use serde_json::{json, Value};

use ocrrr_core::{DryRunPlan, Event, JobSummary};

pub struct Reporter {
    quiet: bool,
    json: bool,
    verbose: u8,
    /// Stream model text to stdout as it arrives.
    stream_text: bool,
    interactive: bool,
    mp: MultiProgress,
    bar: Mutex<Option<ProgressBar>>,
    downloads: Mutex<HashMap<String, ProgressBar>>,
    show_bar: bool,
}

/// "13.4 MB" style sizes.
pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut v = bytes as f64;
    let mut u = 0;
    while v >= 1000.0 && u < UNITS.len() - 1 {
        v /= 1000.0;
        u += 1;
    }
    if u == 0 {
        format!("{bytes} B")
    } else if v >= 100.0 {
        format!("{v:.0} {}", UNITS[u])
    } else {
        format!("{v:.1} {}", UNITS[u])
    }
}

/// The JSON object printed for an event with `--json-events`.
pub fn event_json(ev: &Event) -> Value {
    match ev {
        Event::Log(m) => json!({"event": "log", "message": m}),
        Event::Stream(t) => json!({"event": "stream", "text": t}),
        Event::Progress { done, total } => {
            json!({"event": "progress", "done": done, "total": total})
        }
        Event::Download { file, done, total } => {
            json!({"event": "download", "file": file, "done": done, "total": total})
        }
        Event::ImageDone { image, output } => {
            json!({"event": "image_done", "image": image.to_string_lossy(), "output": output.to_string_lossy()})
        }
        Event::ImageFailed { image, error } => {
            json!({"event": "image_failed", "image": image.to_string_lossy(), "error": error})
        }
    }
}

pub fn summary_json(s: &JobSummary, cancelled: bool) -> Value {
    json!({
        "event": "summary",
        "processed": s.processed,
        "skipped": s.skipped,
        "failed": s.failed,
        "outputs": s.outputs.iter().map(|p| p.to_string_lossy()).collect::<Vec<_>>(),
        "epub": s.epub.as_ref().map(|p| p.to_string_lossy().to_string()),
        "cancelled": cancelled,
    })
}

impl Reporter {
    /// `stream_text`: the run streams cloud text (then no progress bar is drawn).
    pub fn new(quiet: bool, json: bool, verbose: u8, stream_text: bool) -> Self {
        let interactive = std::io::stderr().is_terminal() && !json;
        let mp = if interactive {
            MultiProgress::new()
        } else {
            MultiProgress::with_draw_target(ProgressDrawTarget::hidden())
        };
        Self {
            quiet,
            json,
            verbose,
            stream_text: stream_text && !quiet && !json,
            interactive,
            mp,
            bar: Mutex::new(None),
            downloads: Mutex::new(HashMap::new()),
            show_bar: interactive && !quiet && !stream_text,
        }
    }

    pub fn is_json(&self) -> bool {
        self.json
    }

    /// A line of status text on stderr (above any progress bars).
    pub fn say(&self, line: &str) {
        if self.interactive {
            let _ = self.mp.println(line);
        } else {
            eprintln!("{line}");
        }
    }

    /// Informational output unless `--quiet`.
    pub fn info(&self, line: &str) {
        if !self.quiet && !self.json {
            self.say(line);
        }
    }

    pub fn verbose(&self, line: &str) {
        if self.verbose > 0 && !self.quiet && !self.json {
            self.say(line);
        }
    }

    /// Print one JSON line on stdout.
    pub fn json_line(&self, v: &Value) {
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out, "{v}");
        let _ = out.flush();
    }

    pub fn handle(&self, ev: Event) {
        if self.json {
            self.json_line(&event_json(&ev));
            return;
        }
        match ev {
            Event::Log(m) => self.info(&m),
            Event::Stream(t) => {
                if self.stream_text {
                    let mut out = std::io::stdout().lock();
                    let _ = out.write_all(t.as_bytes());
                    let _ = out.flush();
                }
            }
            Event::Progress { done, total } => self.progress(done, total),
            Event::Download { file, done, total } => self.download(&file, done, total),
            Event::ImageDone { image, output } => {
                if self.stream_text {
                    println!();
                }
                if self.verbose > 0 {
                    self.info(&format!(
                        "  ok  {} -> {}",
                        file_name(&image),
                        output.display()
                    ));
                }
            }
            Event::ImageFailed { image, error } => {
                if self.stream_text {
                    println!();
                }
                // Failures are shown even with --quiet.
                self.say(&format!("  FAILED  {}: {error}", file_name(&image)));
            }
        }
    }

    fn progress(&self, done: usize, total: usize) {
        if self.show_bar {
            let mut slot = self.bar.lock().unwrap();
            let bar = slot.get_or_insert_with(|| {
                let pb = self.mp.add(ProgressBar::new(total as u64));
                pb.set_style(
                    ProgressStyle::with_template(
                        "{spinner} [{bar:40.cyan/blue}] {pos}/{len} images ({elapsed})",
                    )
                    .unwrap()
                    .progress_chars("=> "),
                );
                pb
            });
            bar.set_length(total as u64);
            bar.set_position(done as u64);
            if done >= total {
                bar.finish();
            }
        } else if !self.quiet {
            self.say(&format!("[{done}/{total}]"));
        }
    }

    fn download(&self, file: &str, done: u64, total: Option<u64>) {
        if self.quiet {
            return;
        }
        if !self.interactive {
            // Plain output: announce a file once, and when it finishes.
            let mut map = self.downloads.lock().unwrap();
            if !map.contains_key(file) {
                map.insert(file.to_string(), ProgressBar::hidden());
                eprintln!(
                    "downloading {file}{}",
                    total
                        .map(|t| format!(" ({})", human_size(t)))
                        .unwrap_or_default()
                );
            }
            if total.is_some_and(|t| done >= t) {
                eprintln!("downloaded {file}");
                map.remove(file);
            }
            return;
        }
        let mut map = self.downloads.lock().unwrap();
        let pb = map.entry(file.to_string()).or_insert_with(|| {
            let pb = self.mp.add(ProgressBar::new(total.unwrap_or(0)));
            let tmpl = if total.is_some() {
                "{msg:30!} [{bar:30.green/white}] {bytes}/{total_bytes} {bytes_per_sec} eta {eta}"
            } else {
                "{msg:30!} {spinner} {bytes} {bytes_per_sec}"
            };
            pb.set_style(
                ProgressStyle::with_template(tmpl)
                    .unwrap()
                    .progress_chars("=> "),
            );
            let short: String = file
                .chars()
                .rev()
                .take(30)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            pb.set_message(short);
            pb
        });
        if let Some(t) = total {
            pb.set_length(t);
        }
        pb.set_position(done);
        if total.is_some_and(|t| done >= t) {
            pb.finish();
            map.remove(file);
        }
    }

    /// Flush bars before final output.
    pub fn finish(&self) {
        if let Some(b) = self.bar.lock().unwrap().take() {
            b.abandon();
        }
        for (_, b) in self.downloads.lock().unwrap().drain() {
            b.abandon();
        }
    }

    pub fn print_plan(&self, plan: &DryRunPlan) {
        if self.json {
            let images: Vec<Value> = plan
                .images
                .iter()
                .map(|(p, ranges)| json!({"image": p.to_string_lossy(), "chunks": ranges.iter().map(|(a, b)| json!([a, b])).collect::<Vec<_>>()}))
                .collect();
            self.json_line(&json!({
                "event": "dry_run",
                "images": images,
                "total_chunks": plan.total_chunks,
                "api_calls": plan.api_calls,
                "skipped_by_resume": plan.skipped_by_resume,
            }));
            return;
        }
        println!("[DRY RUN MODE] No OCR or API calls will be made.");
        for (path, ranges) in &plan.images {
            println!("  {}: {} chunk(s)", file_name(path), ranges.len());
            if self.verbose > 0 {
                for (i, (a, b)) in ranges.iter().enumerate() {
                    println!("      chunk {:04}: rows {a}..{b}", i + 1);
                }
            }
        }
        println!("Images: {}", plan.images.len());
        println!("Total chunks: {}", plan.total_chunks);
        println!("Estimated API calls: {}", plan.api_calls);
        if plan.skipped_by_resume > 0 {
            println!("Skipped by resume: {}", plan.skipped_by_resume);
        }
    }

    pub fn print_summary(&self, s: &JobSummary, cancelled: bool) {
        if self.json {
            self.json_line(&summary_json(s, cancelled));
            return;
        }
        if self.stream_text {
            println!();
        }
        if let Some(epub) = &s.epub {
            self.info(&format!("Exported EPUB -> {}", epub.display()));
        }
        let head = if cancelled { "Interrupted" } else { "Done" };
        let msg = format!(
            "{head}: {} processed, {} skipped, {} failed.",
            s.processed, s.skipped, s.failed
        );
        if self.quiet && s.failed == 0 && !cancelled {
            return;
        }
        self.say(&msg);
    }
}

pub fn file_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| p.display().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn sizes() {
        assert_eq!(human_size(512), "512 B");
        assert_eq!(human_size(13_000_000), "13.0 MB");
        assert_eq!(human_size(88_000_000), "88.0 MB");
        assert_eq!(human_size(2_400_000), "2.4 MB");
        assert_eq!(human_size(1_500_000_000), "1.5 GB");
    }

    #[test]
    fn event_lines() {
        assert_eq!(
            event_json(&Event::Progress { done: 1, total: 3 })["total"],
            3
        );
        assert_eq!(event_json(&Event::Log("hi".into()))["event"], "log");
        let v = event_json(&Event::ImageFailed {
            image: PathBuf::from("a.png"),
            error: "boom".into(),
        });
        assert_eq!(v["event"], "image_failed");
        assert_eq!(v["error"], "boom");
        let v = event_json(&Event::Download {
            file: "f".into(),
            done: 5,
            total: None,
        });
        assert!(v["total"].is_null());
    }

    #[test]
    fn summary_line() {
        let s = JobSummary {
            processed: 2,
            skipped: 1,
            failed: 0,
            ..Default::default()
        };
        let v = summary_json(&s, true);
        assert_eq!(v["processed"], 2);
        assert_eq!(v["cancelled"], true);
        assert!(v["epub"].is_null());
    }
}
