//! `ocrrr-cli` command line: every flag of the Python `ocr_pipeline.py` CLI, plus local model
//! options (`--model auto|<local key>|hf:<repo>|<cloud id>`, `--lang`, `--list-models`,
//! `--install-model`).

mod cli;
mod report;

use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use anyhow::{anyhow, bail, Context, Result};
use clap::error::ErrorKind;
use clap::{CommandFactory, Parser};

use ocrrr_core::{Event, LocalOcr, ModelChoice};
use ocrrr_models::ModelStore;

use cli::{build_job, results_dir, Args};
use report::{human_size, Reporter};

const EXIT_FAILED: u8 = 1;
const EXIT_INTERRUPTED: u8 = 130;

fn main() -> ExitCode {
    let args = Args::parse();
    match run(args) {
        Ok(code) => ExitCode::from(code),
        Err(e) => {
            eprintln!("Error: {e:#}");
            ExitCode::from(EXIT_FAILED)
        }
    }
}

fn model_store(args: &Args) -> ModelStore {
    ModelStore::new(
        args.models_dir
            .clone()
            .unwrap_or_else(ModelStore::default_root),
    )
}

fn run(args: Args) -> Result<u8> {
    if let Some(dir) = &args.models_dir {
        // The core builds its own ModelStore from the default root, which honours this variable.
        // Set before any thread is started.
        std::env::set_var("OCRRR_MODELS_DIR", dir);
    }
    let reporter = Reporter::new(args.quiet, args.json_events, args.verbose, false);

    if args.list_models {
        list_models(&args, &reporter);
        return Ok(0);
    }
    if let Some(id) = args.install_model.clone() {
        install_model(&args, &id, &reporter)?;
        return Ok(0);
    }
    if let Some(image) = args.detect_language.clone() {
        detect_language(&args, &image, &reporter)?;
        return Ok(0);
    }

    if args.inputs.is_empty() {
        Args::command()
            .error(
                ErrorKind::MissingRequiredArgument,
                "no input given: pass image files or folders (see --help)",
            )
            .exit();
    }
    for p in &args.inputs {
        if !p.exists() {
            bail!("input {} does not exist", p.display());
        }
    }

    let job = build_job(&args)?;
    let streaming = matches!(job.config.model, ModelChoice::Cloud(_)) && job.config.cloud.streaming;
    let reporter = Reporter::new(
        args.quiet,
        args.json_events,
        args.verbose,
        streaming && !args.chunks_only && !args.dry_run && !args.cleanup_only,
    );

    let images = ocrrr_core::collect_images(&job.inputs);
    if images.is_empty() {
        bail!(
            "no images found in the given inputs (extensions: {})",
            ocrrr_core::config::IMAGE_EXTS.join(", ")
        );
    }
    reporter.info(&format!("Found {} image(s)", images.len()));
    if args.verbose > 0 {
        reporter.verbose(&format!(
            "model={} lang={} format={} workers={} output={} job={}",
            job.config.model.to_arg(),
            job.config.language.code(),
            job.config.output_format.extension(),
            job.config.max_workers,
            job.output_dir.display(),
            job.job_name
        ));
    }

    let cancel = Arc::new(AtomicBool::new(false));
    {
        let cancel = cancel.clone();
        let _ = ctrlc::set_handler(move || {
            if cancel.swap(true, Ordering::SeqCst) {
                std::process::exit(EXIT_INTERRUPTED as i32);
            }
            eprintln!("\nInterrupt received: finishing the current chunk then stopping (Ctrl-C again to quit now).");
        });
    }

    if args.cleanup_only {
        let dir = results_dir(&job);
        if !dir.is_dir() {
            bail!("no results directory found: {}", dir.display());
        }
        let n = ocrrr_core::cleanup_only(&dir, &job.config.cleanup_rules, args.backup)?;
        if reporter.is_json() {
            reporter.json_line(&serde_json::json!({"event": "cleanup", "changed": n}));
        } else {
            reporter.say(&format!("Cleaned {n} file(s)."));
        }
        return Ok(0);
    }

    if args.dry_run {
        let plan = ocrrr_core::dry_run(&job)?;
        reporter.print_plan(&plan);
        return Ok(0);
    }

    if args.chunks_only {
        let events = |ev: Event| reporter.handle(ev);
        let chunks = ocrrr_core::chunk_only(&job, &events)?;
        reporter.finish();
        if reporter.is_json() {
            reporter.json_line(&serde_json::json!({"event": "chunks", "count": chunks.len()}));
        } else {
            reporter.say(&format!(
                "Wrote {} chunk(s) under {}",
                chunks.len(),
                job.output_dir
                    .join(ocrrr_core::config::CHUNKS_DIR_NAME)
                    .join(&job.job_name)
                    .display()
            ));
        }
        return Ok(if cancel.load(Ordering::SeqCst) {
            EXIT_INTERRUPTED
        } else {
            0
        });
    }

    let events = |ev: Event| reporter.handle(ev);
    let mut summary = ocrrr_core::run_job(&job, &cancel, &events)?;
    reporter.finish();
    let cancelled = cancel.load(Ordering::SeqCst);

    // run_job exports the EPUB itself when the config asks; do it here only if it did not.
    if args.epub && !cancelled && summary.epub.is_none() {
        let dir = results_dir(&job);
        if dir.is_dir() {
            match ocrrr_core::export_epub(&dir, &job.job_name) {
                Ok(p) => summary.epub = Some(p),
                Err(e) => reporter.say(&format!("Warning: EPUB export failed: {e:#}")),
            }
        }
    }

    reporter.print_summary(&summary, cancelled);
    Ok(if cancelled {
        EXIT_INTERRUPTED
    } else if summary.failed > 0 {
        EXIT_FAILED
    } else {
        0
    })
}

fn list_models(args: &Args, reporter: &Reporter) {
    let store = model_store(args);
    let local = ocrrr_models::local_models();
    let detectors = ocrrr_models::detector_specs();
    let cloud = ocrrr_cloud::cloud_models();
    if reporter.is_json() {
        let l: Vec<_> = local
            .iter()
            .map(|m| {
                serde_json::json!({
                    "key": m.key, "label": m.label, "repo": m.repo, "size": m.size_hint,
                    "installed": store.is_installed(&m.key),
                    "languages": m.languages.iter().map(|l| l.code()).collect::<Vec<_>>(),
                })
            })
            .collect();
        let d: Vec<_> = detectors
            .iter()
            .map(|m| serde_json::json!({"key": m.key, "label": m.label, "size": m.size_hint, "installed": store.is_installed(&m.key)}))
            .collect();
        reporter.json_line(&serde_json::json!({"event": "models", "local": l, "detectors": d, "cloud": cloud, "models_dir": store.root().to_string_lossy()}));
        return;
    }
    println!(
        "Local models (offline, ONNX) in {}:",
        store.root().display()
    );
    println!(
        "  {:<24} {:<10} {:>9}  {:<34} languages",
        "key", "state", "size", "name"
    );
    for m in local {
        let langs: Vec<&str> = m.languages.iter().map(|l| l.code()).collect();
        println!(
            "  {:<24} {:<10} {:>9}  {:<34} {}",
            m.key,
            if store.is_installed(&m.key) {
                "installed"
            } else {
                "-"
            },
            human_size(m.size_hint),
            m.label,
            langs.join(",")
        );
    }
    println!("\nText detectors (used for non-prose pages; disable with --no-detector):");
    for d in detectors {
        println!(
            "  {:<24} {:<10} {:>9}  {}",
            d.key,
            if store.is_installed(&d.key) {
                "installed"
            } else {
                "-"
            },
            human_size(d.size_hint),
            d.label
        );
    }
    println!("\nUse --model auto (default), a key above, or hf:<owner/name> for a custom ONNX CTC recognizer.");
    println!("\nCloud / server models (--model <id>; need an API key unless local):");
    for m in cloud {
        println!("  {m}");
    }
}

fn install_model(args: &Args, id: &str, reporter: &Reporter) -> Result<()> {
    let store = model_store(args);
    let progress = |p: ocrrr_models::DownloadProgress| {
        reporter.handle(Event::Download {
            file: p.file,
            done: p.done,
            total: p.total,
        })
    };

    if let Some(det) = ocrrr_models::detector_specs().iter().find(|d| d.key == id) {
        let path = store
            .ensure_detector(det, &progress)
            .map_err(|e| anyhow!("{e}"))?;
        reporter.finish();
        reporter.say(&format!("Installed {} -> {}", det.key, path.display()));
        return Ok(());
    }
    let spec = match ModelChoice::parse(id) {
        ModelChoice::Local(key) => ocrrr_models::local_models()
            .iter()
            .find(|m| m.key == key)
            .cloned()
            .ok_or_else(|| anyhow!("unknown local model {key:?}; see --list-models"))?,
        ModelChoice::Custom(repo) => ocrrr_models::resolve_custom(&repo).map_err(|e| anyhow!("{e}"))?,
        ModelChoice::Auto => bail!("--install-model needs a model key or hf:<owner/name>, not \"auto\" (see --list-models)"),
        ModelChoice::Cloud(c) => bail!("{c:?} is not a local model (see --list-models)"),
    };
    let rec = store
        .ensure_recognizer(&spec, &progress)
        .map_err(|e| anyhow!("{e}"))?;
    reporter.finish();
    if reporter.is_json() {
        reporter.json_line(&serde_json::json!({"event": "installed", "key": spec.key, "path": rec.model_path.to_string_lossy()}));
    } else {
        reporter.say(&format!(
            "Installed {} ({} characters) -> {}",
            spec.key,
            rec.characters.len(),
            rec.model_path.display()
        ));
    }
    Ok(())
}

fn detect_language(args: &Args, image: &std::path::Path, reporter: &Reporter) -> Result<()> {
    let img = image::open(image)
        .with_context(|| format!("cannot read image {}", image.display()))?
        .to_rgb8();
    let ocr = LocalOcr::new(model_store(args), !args.no_detector);
    let events = |ev: Event| reporter.handle(ev);
    let lang = ocr.detect_language(&img, &events)?;
    reporter.finish();
    if reporter.is_json() {
        reporter.json_line(
            &serde_json::json!({"event": "language", "code": lang.code(), "label": lang.label()}),
        );
    } else {
        println!("{}", lang.code());
        reporter.verbose(&format!("({})", lang.label()));
    }
    Ok(())
}
