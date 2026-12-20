//! Background threads: the OCR job, model installs/removals, and image loading. Everything reaches
//! the UI through one channel; each message asks egui for a repaint.

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::Sender;
use std::sync::Arc;

use eframe::egui::Context;

use ocrrr_core::{DryRunPlan, Event, Job, JobSummary, ModelChoice};
use ocrrr_models::{DetectorSpec, ModelSpec, ModelStore};

use crate::safe::safe_result;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobKind {
    Run,
    ChunksOnly,
    DryRun,
}

impl JobKind {
    pub fn label(self) -> &'static str {
        match self {
            JobKind::Run => "OCR",
            JobKind::ChunksOnly => "chunking",
            JobKind::DryRun => "dry run",
        }
    }
}

#[derive(Debug)]
pub enum JobOutcome {
    Summary(JobSummary),
    Chunks(Vec<PathBuf>),
    Plan(DryRunPlan),
}

#[derive(Debug, Clone)]
pub enum InstallTarget {
    Recognizer(ModelSpec),
    Detector(DetectorSpec),
    Remove(String),
}

impl InstallTarget {
    pub fn key(&self) -> String {
        match self {
            InstallTarget::Recognizer(m) => m.key.clone(),
            InstallTarget::Detector(d) => d.key.clone(),
            InstallTarget::Remove(k) => k.clone(),
        }
    }
}

/// Everything the background threads tell the app.
#[derive(Debug)]
pub enum Msg {
    Event(Event),
    JobDone(JobKind, Result<JobOutcome, String>),
    /// Install/remove finished: key and a message (Ok) or an error text.
    ModelTask {
        key: String,
        removed: bool,
        result: Result<String, String>,
    },
}

/// Run a job on its own thread.
pub fn spawn_job(job: Job, kind: JobKind, cancel: Arc<AtomicBool>, tx: Sender<Msg>, ctx: Context) {
    std::thread::Builder::new()
        .name("ocrrr-job".into())
        .spawn(move || {
            let events_tx = tx.clone();
            let events_ctx = ctx.clone();
            let on_event = move |e: Event| {
                let _ = events_tx.send(Msg::Event(e));
                events_ctx.request_repaint();
            };
            let outcome = safe_result(|| -> Result<JobOutcome, String> {
                match kind {
                    JobKind::Run => ocrrr_core::run_job(&job, &cancel, &on_event)
                        .map(JobOutcome::Summary)
                        .map_err(|e| format!("{e:#}")),
                    JobKind::ChunksOnly => ocrrr_core::chunk_only(&job, &on_event)
                        .map(JobOutcome::Chunks)
                        .map_err(|e| format!("{e:#}")),
                    JobKind::DryRun => ocrrr_core::dry_run(&job)
                        .map(JobOutcome::Plan)
                        .map_err(|e| format!("{e:#}")),
                }
            })
            .and_then(|r| r);
            let _ = tx.send(Msg::JobDone(kind, outcome));
            ctx.request_repaint();
        })
        .expect("spawn job thread");
}

/// Install (download) or remove a local model on its own thread.
pub fn spawn_model_task(target: InstallTarget, root: PathBuf, tx: Sender<Msg>, ctx: Context) {
    std::thread::Builder::new()
        .name("ocrrr-models".into())
        .spawn(move || {
            let key = target.key();
            let removed = matches!(target, InstallTarget::Remove(_));
            let progress_tx = tx.clone();
            let progress_ctx = ctx.clone();
            let progress = move |p: ocrrr_models::DownloadProgress| {
                let _ = progress_tx.send(Msg::Event(Event::Download {
                    file: p.file,
                    done: p.done,
                    total: p.total,
                }));
                progress_ctx.request_repaint();
            };
            let result = safe_result(|| -> Result<String, String> {
                let store = ModelStore::new(root);
                match &target {
                    InstallTarget::Recognizer(spec) => store
                        .ensure_recognizer(spec, &progress)
                        .map(|r| {
                            format!("{} ready ({} characters)", spec.label, r.characters.len())
                        })
                        .map_err(|e| e.to_string()),
                    InstallTarget::Detector(spec) => store
                        .ensure_detector(spec, &progress)
                        .map(|_| format!("{} ready", spec.label))
                        .map_err(|e| e.to_string()),
                    InstallTarget::Remove(key) => store
                        .remove(key)
                        .map(|_| format!("{key} removed"))
                        .map_err(|e| e.to_string()),
                }
            })
            .and_then(|r| r);
            let _ = tx.send(Msg::ModelTask {
                key,
                removed,
                result,
            });
            ctx.request_repaint();
        })
        .expect("spawn model thread");
}

/// A background computation whose result the UI polls (`try_recv`) and which wakes the UI.
pub struct Bg<T> {
    rx: std::sync::mpsc::Receiver<Result<T, String>>,
}

impl<T: Send + 'static> Bg<T> {
    pub fn spawn(ctx: &Context, f: impl FnOnce() -> Result<T, String> + Send + 'static) -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let r = safe_result(f).and_then(|r| r);
            let _ = tx.send(r);
            ctx.request_repaint();
        });
        Bg { rx }
    }

    pub fn poll(&self) -> Option<Result<T, String>> {
        self.rx.try_recv().ok()
    }
}

/// Short human text for a [`ModelChoice`] in the log.
pub fn describe_choice(c: &ModelChoice) -> String {
    match c {
        ModelChoice::Auto => "Auto (local)".into(),
        ModelChoice::Local(k) => format!("local model {k}"),
        ModelChoice::Custom(id) => format!("custom model hf:{id}"),
        ModelChoice::Cloud(id) => id.clone(),
    }
}

/// The multi-line text a dry run produces.
pub fn format_plan(plan: &DryRunPlan) -> Vec<String> {
    let mut out = vec![format!(
        "Dry run: {} image(s), {} chunk(s), {} API call(s), {} skipped by resume",
        plan.images.len(),
        plan.total_chunks,
        plan.api_calls,
        plan.skipped_by_resume
    )];
    for (img, ranges) in &plan.images {
        let name = img
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| img.display().to_string());
        out.push(format!("  {name}: {} chunk(s)", ranges.len()));
    }
    out
}

/// The lines logged for a finished job.
pub fn format_outcome(kind: JobKind, outcome: &JobOutcome) -> Vec<String> {
    match outcome {
        JobOutcome::Summary(s) => {
            let mut v = vec![format!(
                "Finished {}: {} processed, {} skipped, {} failed.",
                kind.label(),
                s.processed,
                s.skipped,
                s.failed
            )];
            if let Some(epub) = &s.epub {
                v.push(format!("Exported EPUB -> {}", epub.display()));
            }
            v
        }
        JobOutcome::Chunks(c) => vec![format!("Wrote {} chunk file(s).", c.len())],
        JobOutcome::Plan(p) => format_plan(p),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_text() {
        let plan = DryRunPlan {
            images: vec![(PathBuf::from("a/1.png"), vec![(0, 10), (10, 20)])],
            total_chunks: 2,
            api_calls: 2,
            skipped_by_resume: 1,
        };
        let t = format_plan(&plan);
        assert!(t[0].contains("1 image(s), 2 chunk(s), 2 API call(s), 1 skipped"));
        assert_eq!(t[1], "  1.png: 2 chunk(s)");
    }

    #[test]
    fn outcome_text() {
        let s = JobSummary {
            processed: 3,
            skipped: 1,
            failed: 0,
            outputs: vec![],
            epub: Some(PathBuf::from("x.epub")),
        };
        let t = format_outcome(JobKind::Run, &JobOutcome::Summary(s));
        assert!(t[0].contains("3 processed, 1 skipped, 0 failed"));
        assert!(t[1].contains("x.epub"));
    }

    #[test]
    fn job_panic_is_reported() {
        // The core crate may still be a stub (todo!): the worker must turn that into an error.
        let (tx, rx) = std::sync::mpsc::channel();
        let ctx = Context::default();
        let job = Job {
            inputs: vec![],
            output_dir: PathBuf::from("."),
            job_name: String::new(),
            config: ocrrr_core::PipelineConfig::default(),
        };
        spawn_job(
            job,
            JobKind::DryRun,
            Arc::new(AtomicBool::new(false)),
            tx,
            ctx,
        );
        loop {
            match rx
                .recv_timeout(std::time::Duration::from_secs(20))
                .expect("job result")
            {
                Msg::JobDone(kind, _result) => {
                    assert_eq!(kind, JobKind::DryRun);
                    break;
                }
                _ => continue,
            }
        }
    }

    #[test]
    fn bg_returns_result_and_panics_as_error() {
        let ctx = Context::default();
        let ok = Bg::spawn(&ctx, || Ok(5));
        let bad = Bg::<i32>::spawn(&ctx, || panic!("nope"));
        let wait = |b: &Bg<i32>| loop {
            if let Some(r) = b.poll() {
                return r;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        };
        assert_eq!(wait(&ok), Ok(5));
        assert!(wait(&bad).unwrap_err().contains("nope"));
    }
}
