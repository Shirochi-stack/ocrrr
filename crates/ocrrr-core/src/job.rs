//! Running a batch job.
//!
//! Layout (same as the Python version): `<output_dir>/OCR Chunks/<job>/<image>/chunk_0001.png`
//! (only when chunks are kept or `chunk_only`) and `<output_dir>/OCR Results/<job>/<image>.<ext>`
//! with `progress.json`, optional `debug_chunks/<image>/` and the optional `<job>.epub`.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context};
use image::RgbImage;

use ocrrr_cloud::CloudSettings;
use ocrrr_engine::{join_pages, PageResult, PageText};

use crate::chunking::{self, chunk_name, Chunk};
use crate::config::{ModelChoice, PipelineConfig, CHUNKS_DIR_NAME, IMAGE_EXTS, RESULTS_DIR_NAME};
use crate::local::LocalOcr;
use crate::output::{self, natural_cmp, CleanupRule};
use crate::progress;

pub use crate::output::natural_cmp as natural_compare;

/// Model used when a cloud choice carries an empty id.
pub const DEFAULT_CLOUD_MODEL: &str = "gemini-3.1-flash-lite";
/// A truncated chunk is re-split at most this many times (3 levels of 2-3 pieces).
const MAX_RECHUNK_DEPTH: u32 = 3;
/// Chunks shorter than twice this are not re-split.
const MIN_SUB_HEIGHT: u32 = 48;

/// A batch: images (files or folders, expanded by [`collect_images`]) into `output_dir`.
#[derive(Debug, Clone)]
pub struct Job {
    pub inputs: Vec<PathBuf>,
    pub output_dir: PathBuf,
    /// Results go to `<output_dir>/OCR Results/<job_name>/`; empty = derived from the inputs.
    pub job_name: String,
    pub config: PipelineConfig,
}

/// Things a running job reports (the GUI shows them, the CLI prints them).
#[derive(Debug, Clone)]
pub enum Event {
    Log(String),
    /// Streamed model text for the current chunk.
    Stream(String),
    /// Images finished / total.
    Progress {
        done: usize,
        total: usize,
    },
    /// A model file download in progress.
    Download {
        file: String,
        done: u64,
        total: Option<u64>,
    },
    ImageDone {
        image: PathBuf,
        output: PathBuf,
    },
    ImageFailed {
        image: PathBuf,
        error: String,
    },
}

#[derive(Debug, Clone, Default)]
pub struct JobSummary {
    pub processed: usize,
    pub skipped: usize,
    pub failed: usize,
    pub outputs: Vec<PathBuf>,
    pub epub: Option<PathBuf>,
}

#[derive(Debug, Clone, Default)]
pub struct DryRunPlan {
    /// (image, chunk count, chunk ranges y0..y1)
    pub images: Vec<(PathBuf, Vec<(u32, u32)>)>,
    pub total_chunks: usize,
    /// Requests a cloud model would make (0 for local models).
    pub api_calls: usize,
    pub skipped_by_resume: usize,
}

// ---------------------------------------------------------------------------------------------
// Names and folders

fn has_image_ext(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| IMAGE_EXTS.contains(&e.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
}

/// Image files in the given files/folders (folders non-recursive, natural sort, known exts).
/// Explicit files keep their given position; duplicates are dropped.
pub fn collect_images(inputs: &[PathBuf]) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for input in inputs {
        if input.is_dir() {
            let mut files: Vec<PathBuf> = std::fs::read_dir(input)
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.is_file() && has_image_ext(p))
                .collect();
            files.sort_by(|a, b| {
                natural_cmp(
                    &a.file_name().unwrap_or_default().to_string_lossy(),
                    &b.file_name().unwrap_or_default().to_string_lossy(),
                )
            });
            out.extend(files);
        } else if input.is_file() && has_image_ext(input) {
            out.push(input.clone());
        }
    }
    let mut seen = std::collections::HashSet::new();
    out.retain(|p| seen.insert(p.clone()));
    out
}

fn sanitize_name(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| {
            if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    s.trim().trim_matches('.').to_string()
}

/// The folder name for the job: the given name, else the first input folder (or the folder of
/// the first input file).
pub fn job_name(job: &Job) -> String {
    let explicit = sanitize_name(&job.job_name);
    if !explicit.is_empty() {
        return explicit;
    }
    for input in &job.inputs {
        let candidate = if input.is_dir() {
            input.file_name()
        } else {
            input.parent().and_then(|p| p.file_name())
        };
        if let Some(n) = candidate {
            let n = sanitize_name(&n.to_string_lossy());
            if !n.is_empty() {
                return n;
            }
        }
    }
    "ocrrr".to_string()
}

pub fn results_dir(job: &Job) -> PathBuf {
    job.output_dir.join(RESULTS_DIR_NAME).join(job_name(job))
}

pub fn chunks_dir(job: &Job, image_base: &str) -> PathBuf {
    job.output_dir
        .join(CHUNKS_DIR_NAME)
        .join(job_name(job))
        .join(image_base)
}

fn image_base(path: &Path) -> String {
    path.file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "image".into())
}

fn log(events: &(dyn Fn(Event) + Sync), msg: impl Into<String>) {
    events(Event::Log(msg.into()));
}

fn load_image(path: &Path, config: &PipelineConfig) -> anyhow::Result<(RgbImage, u64)> {
    let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let img = image::open(path).with_context(|| format!("cannot read image {}", path.display()))?;
    let rgb = if config.flatten_to_white_background {
        chunking::flatten_to_white(&img)
    } else {
        img.to_rgb8()
    };
    Ok((rgb, size))
}

/// Chunk PNGs left by an earlier `chunk_only` run, in natural order.
fn load_existing_chunks(dir: &Path) -> Vec<Chunk> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e.eq_ignore_ascii_case("png"))
                    .unwrap_or(false)
        })
        .collect();
    files.sort_by(|a, b| natural_cmp(&a.to_string_lossy(), &b.to_string_lossy()));
    files
        .iter()
        .enumerate()
        .filter_map(|(i, p)| {
            let img = image::open(p).ok()?.to_rgb8();
            let stem = p.file_stem()?.to_string_lossy().into_owned();
            let h = img.height();
            let index = stem
                .rsplit('_')
                .next()
                .and_then(|n| n.parse::<usize>().ok())
                .unwrap_or(i + 1);
            Some(Chunk {
                index,
                name: stem,
                y0: 0,
                y1: h,
                image: img,
            })
        })
        .collect()
}

fn write_chunk_files(dir: &Path, chunks: &[Chunk]) -> anyhow::Result<Vec<PathBuf>> {
    if dir.exists() {
        std::fs::remove_dir_all(dir)?;
    }
    std::fs::create_dir_all(dir)?;
    let mut paths = Vec::new();
    for c in chunks {
        let path = dir.join(c.file_name());
        std::fs::write(&path, chunking::encode_png(&c.image))?;
        paths.push(path);
    }
    Ok(paths)
}

fn write_text_atomic(path: &Path, content: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension(format!(
        "{}.tmp",
        path.extension().and_then(|e| e.to_str()).unwrap_or("out")
    ));
    std::fs::write(&tmp, content)?;
    std::fs::rename(&tmp, path)
}

// ---------------------------------------------------------------------------------------------
// Engines

/// What one chunk read produced.
#[derive(Debug, Clone)]
pub enum ChunkText {
    /// Cloud model output: HTML blocks and whether the response hit the token cap.
    Blocks {
        blocks: Vec<String>,
        truncated: bool,
    },
    /// Local engine output: paragraphs, joined across chunks by the job.
    Page(PageResult),
}

/// Reads one chunk. The job logic (parallel slots, delays, truncation retries, re-chunking,
/// paragraph joining, output) is independent of what is behind it, so tests inject fakes.
pub trait ChunkOcr: Sync {
    /// Remote engines get parallel slots with delays, PNG bytes, and truncation handling.
    fn is_remote(&self) -> bool {
        false
    }
    /// `png` is `Some` for remote engines.
    fn ocr_chunk(
        &self,
        image: &RgbImage,
        png: Option<&[u8]>,
        events: &(dyn Fn(Event) + Sync),
    ) -> anyhow::Result<ChunkText>;
}

/// Cloud / server LLM engine.
pub struct CloudEngine {
    pub model: String,
    pub settings: CloudSettings,
}

impl ChunkOcr for CloudEngine {
    fn is_remote(&self) -> bool {
        true
    }
    fn ocr_chunk(
        &self,
        _image: &RgbImage,
        png: Option<&[u8]>,
        events: &(dyn Fn(Event) + Sync),
    ) -> anyhow::Result<ChunkText> {
        let png = png.ok_or_else(|| anyhow!("cloud engine needs encoded image bytes"))?;
        let out = ocrrr_cloud::ocr_image(&self.model, png, "image/png", &self.settings, &|t| {
            events(Event::Stream(t.to_string()))
        })
        .map_err(|e| anyhow!("{e}"))?;
        Ok(ChunkText::Blocks {
            blocks: out.blocks,
            truncated: out.truncated,
        })
    }
}

/// Local ONNX engine.
pub struct LocalEngine<'a> {
    pub local: &'a LocalOcr,
    pub choice: ModelChoice,
    pub language: ocrrr_models::Language,
}

impl ChunkOcr for LocalEngine<'_> {
    fn ocr_chunk(
        &self,
        image: &RgbImage,
        _png: Option<&[u8]>,
        events: &(dyn Fn(Event) + Sync),
    ) -> anyhow::Result<ChunkText> {
        let page = self
            .local
            .read(image, &self.choice, self.language, events)?;
        if !page.paragraphs.is_empty() {
            events(Event::Stream(page.paragraphs.join("\n\n")));
        }
        Ok(ChunkText::Page(page))
    }
}

// ---------------------------------------------------------------------------------------------
// Running

/// Run the job. `cancel` stops it between chunks. `events` may be called from worker threads.
pub fn run_job(
    job: &Job,
    cancel: &AtomicBool,
    events: &(dyn Fn(Event) + Sync),
) -> anyhow::Result<JobSummary> {
    match &job.config.model {
        ModelChoice::Cloud(id) => {
            let model = if id.trim().is_empty() {
                DEFAULT_CLOUD_MODEL.to_string()
            } else {
                id.trim().to_string()
            };
            run_job_with(
                job,
                cancel,
                events,
                &CloudEngine {
                    model,
                    settings: job.config.cloud.clone(),
                },
            )
        }
        _ => {
            let local = LocalOcr::with_default_store(job.config.use_detector);
            run_job_with_local(job, cancel, events, &local)
        }
    }
}

/// [`run_job`] with an existing [`LocalOcr`] (keeps loaded models and the detected language
/// between jobs; the GUI uses this).
pub fn run_job_with_local(
    job: &Job,
    cancel: &AtomicBool,
    events: &(dyn Fn(Event) + Sync),
    local: &LocalOcr,
) -> anyhow::Result<JobSummary> {
    if matches!(job.config.model, ModelChoice::Cloud(_)) {
        bail!("run_job_with_local needs a local model choice");
    }
    let engine = LocalEngine {
        local,
        choice: job.config.model.clone(),
        language: job.config.language,
    };
    run_job_with(job, cancel, events, &engine)
}

enum Outcome {
    Done { output: PathBuf, complete: bool },
    Cancelled,
}

struct Ctx<'a> {
    job: &'a Job,
    cancel: &'a AtomicBool,
    events: &'a (dyn Fn(Event) + Sync),
    engine: &'a dyn ChunkOcr,
    results_dir: PathBuf,
    model_label: String,
}

/// The whole job against any chunk reader.
pub fn run_job_with(
    job: &Job,
    cancel: &AtomicBool,
    events: &(dyn Fn(Event) + Sync),
    engine: &dyn ChunkOcr,
) -> anyhow::Result<JobSummary> {
    let cfg = &job.config;
    let images = collect_images(&job.inputs);
    if images.is_empty() {
        bail!(
            "No images found in the given inputs (extensions: {})",
            IMAGE_EXTS.join(", ")
        );
    }
    let name = job_name(job);
    let results = results_dir(job);
    let mut summary = JobSummary::default();

    if cfg.dry_run {
        let plan = dry_run(job)?;
        log(events, "[DRY RUN] No OCR or API calls will be made.");
        for (path, ranges) in &plan.images {
            log(
                events,
                format!("[DRY RUN] {} -> {} chunk(s)", path.display(), ranges.len()),
            );
            for (i, (a, b)) in ranges.iter().enumerate() {
                log(events, format!("    chunk {:04}  rows {a}..{b}", i + 1));
            }
        }
        log(
            events,
            format!(
                "[DRY RUN] {} chunk(s), ~{} API call(s), {} worker(s), {}s delay, {} image(s) skipped by resume",
                plan.total_chunks, plan.api_calls, cfg.max_workers, cfg.api_call_delay_seconds, plan.skipped_by_resume
            ),
        );
        summary.skipped = plan.skipped_by_resume;
        return Ok(summary);
    }

    std::fs::create_dir_all(&results)
        .with_context(|| format!("cannot create {}", results.display()))?;
    let ctx = Ctx {
        job,
        cancel,
        events,
        engine,
        results_dir: results.clone(),
        model_label: cfg.model.to_arg(),
    };
    let mut completed = progress::load_progress(&results);
    let total = images.len();
    log(
        events,
        format!("Found {total} image(s); results -> {}", results.display()),
    );
    events(Event::Progress { done: 0, total });

    let mut cancelled = false;
    for (i, path) in images.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            cancelled = true;
            break;
        }
        let base = image_base(path);
        if cfg.resume_processing && completed.contains(&base) {
            log(
                events,
                format!("Skipping {base} -- already completed (turn off resume to reprocess)"),
            );
            summary.skipped += 1;
            events(Event::Progress { done: i + 1, total });
            continue;
        }
        log(events, format!("-> {base}"));
        match process_image(&ctx, path, &base) {
            Ok(Outcome::Done { output, complete }) => {
                summary.processed += 1;
                summary.outputs.push(output.clone());
                if cfg.resume_processing && complete {
                    if let Err(e) = progress::save_progress(&results, &base) {
                        log(events, format!("Warning: could not save progress: {e}"));
                    }
                    completed.insert(base.clone());
                }
                events(Event::ImageDone {
                    image: path.clone(),
                    output,
                });
            }
            Ok(Outcome::Cancelled) => {
                cancelled = true;
                break;
            }
            Err(e) => {
                summary.failed += 1;
                events(Event::ImageFailed {
                    image: path.clone(),
                    error: format!("{e:#}"),
                });
            }
        }
        events(Event::Progress { done: i + 1, total });
    }

    if cancelled {
        log(events, "Cancelled; stopped before finishing all images.");
    } else if cfg.export_epub {
        match output::export_epub(&results, &name) {
            Ok(path) => {
                log(events, format!("Exported EPUB -> {}", path.display()));
                summary.epub = Some(path);
            }
            Err(e) => log(events, format!("EPUB export skipped: {e}")),
        }
    }
    Ok(summary)
}

/// Chunks of one image, whether split, reused from disk, or whole. Returns
/// `(chunks, splitting, used_existing)`.
fn prepare_chunks(ctx: &Ctx, path: &Path, base: &str) -> anyhow::Result<(Vec<Chunk>, bool, bool)> {
    let cfg = &ctx.job.config;
    let dir = chunks_dir(ctx.job, base);
    if cfg.use_existing_chunks && dir.is_dir() {
        let existing = load_existing_chunks(&dir);
        if !existing.is_empty() {
            log(
                ctx.events,
                format!(
                    "  Using {} existing chunk(s) from {}",
                    existing.len(),
                    dir.display()
                ),
            );
            return Ok((existing, false, true));
        }
    }
    let (rgb, size) = load_image(path, cfg)?;
    let (w, h) = rgb.dimensions();
    if chunking::should_split(h, size, cfg) {
        log(ctx.events, format!("  Splitting {w}x{h}px image"));
        let (chunks, skipped) = chunking::split_image(&rgb, cfg);
        log(
            ctx.events,
            format!(
                "  {} chunk(s){}",
                chunks.len(),
                if skipped > 0 {
                    format!(", skipped {skipped} blank")
                } else {
                    String::new()
                }
            ),
        );
        if !cfg.cleanup {
            write_chunk_files(&dir, &chunks)?;
        }
        Ok((chunks, true, false))
    } else {
        Ok((
            vec![Chunk {
                index: 1,
                name: chunk_name(1),
                y0: 0,
                y1: h,
                image: rgb,
            }],
            false,
            false,
        ))
    }
}

/// One finished piece: name and its blocks (for debug output and the final text).
struct Piece {
    name: String,
    blocks: Vec<String>,
}

fn process_image(ctx: &Ctx, path: &Path, base: &str) -> anyhow::Result<Outcome> {
    let cfg = &ctx.job.config;
    let events = ctx.events;
    let (chunks, splitting, used_existing) = prepare_chunks(ctx, path, base)?;
    let remote = ctx.engine.is_remote();

    // units: (chunk, png bytes for remote engines); the byte guard may halve oversized chunks
    let units: Vec<(Chunk, Option<Vec<u8>>)> = if remote {
        chunks
            .into_iter()
            .flat_map(|c| chunking::fit_to_byte_limit(c, cfg.max_chunk_bytes))
            .map(|(c, p)| (c, Some(p)))
            .collect()
    } else {
        chunks.into_iter().map(|c| (c, None)).collect()
    };

    let mut errors: Vec<String> = Vec::new();
    let mut pieces: Vec<Piece> = Vec::new();
    let mut pages: Vec<(String, PageResult)> = Vec::new();

    if remote {
        let results = run_parallel(
            &units,
            cfg.max_workers.max(1),
            Duration::from_secs_f32(cfg.api_call_delay_seconds.max(0.0)),
            ctx.cancel,
            |(chunk, png)| {
                ocr_remote_unit(
                    ctx,
                    &chunk.name,
                    &chunk.image,
                    png.as_deref().unwrap_or(&[]),
                    0,
                )
            },
        );
        for ((chunk, _), res) in units.iter().zip(results) {
            match res {
                None => {}
                Some(Ok(mut p)) => pieces.append(&mut p),
                Some(Err(e)) if !ctx.cancel.load(Ordering::Relaxed) => {
                    log(events, format!("  FAIL {}: {e:#}", chunk.name));
                    errors.push(format!("{e:#}"));
                }
                Some(Err(_)) => {}
            }
        }
    } else {
        for (chunk, _) in &units {
            if ctx.cancel.load(Ordering::Relaxed) {
                break;
            }
            match ctx.engine.ocr_chunk(&chunk.image, None, events) {
                Ok(ChunkText::Page(page)) => {
                    log(
                        events,
                        format!("  OK {} ({} line(s))", chunk.name, page.lines.len()),
                    );
                    pages.push((chunk.name.clone(), page));
                }
                Ok(ChunkText::Blocks { blocks, .. }) => pieces.push(Piece {
                    name: chunk.name.clone(),
                    blocks,
                }),
                Err(e) => {
                    log(events, format!("  FAIL {}: {e:#}", chunk.name));
                    errors.push(format!("{e:#}"));
                }
            }
        }
    }

    if ctx.cancel.load(Ordering::Relaxed) {
        return Ok(Outcome::Cancelled);
    }
    if !units.is_empty() && errors.len() == units.len() {
        bail!("all {} chunk(s) failed: {}", units.len(), errors[0]);
    }
    if !errors.is_empty() {
        log(events, format!("  [{}/{} chunks failed; the result is incomplete and will be retried on the next run]", errors.len(), units.len()));
    }

    // local pages: per-chunk blocks for debugging, joined paragraphs for the output
    let mut all_blocks: Vec<String> = Vec::new();
    if !pages.is_empty() {
        for (name, page) in &pages {
            pieces.push(Piece {
                name: name.clone(),
                blocks: output::paragraphs_to_blocks(&page.paragraphs),
            });
        }
        let texts: Vec<PageText> = pages
            .iter()
            .map(|(_, p)| PageText {
                paragraphs: p.paragraphs.clone(),
                opens_paragraph: p.opens_paragraph,
            })
            .collect();
        all_blocks = output::paragraphs_to_blocks(&join_pages(&texts));
    } else {
        for p in &pieces {
            all_blocks.extend(p.blocks.iter().cloned());
        }
    }

    if cfg.debug_chunks {
        let debug_dir = ctx.results_dir.join("debug_chunks").join(base);
        if let Err(e) = write_debug_outputs(
            &debug_dir,
            base,
            &pieces,
            &units,
            splitting || used_existing,
        ) {
            log(events, format!("  Warning: debug chunk output failed: {e}"));
        }
    }

    let blocks = output::filter_blocks(
        all_blocks,
        cfg.skip_pinyin_lines,
        cfg.skip_romanization_lines,
    );
    let blocks = if cfg.enable_dedupe {
        output::dedupe_blocks(&blocks, cfg.min_dedupe_length, cfg.sim_threshold)
    } else {
        blocks
    };
    let blocks = output::apply_cleanup(blocks, &cfg.cleanup_rules);

    let content = output::render_blocks(cfg.output_format, &blocks, base, &ctx.model_label);
    let out_path = ctx
        .results_dir
        .join(format!("{base}.{}", cfg.output_format.extension()));
    write_text_atomic(&out_path, &content)
        .with_context(|| format!("cannot write {}", out_path.display()))?;
    log(
        events,
        format!(
            "  Saved -> {} ({} blocks)",
            out_path.display(),
            blocks.len()
        ),
    );
    Ok(Outcome::Done {
        output: out_path,
        complete: errors.is_empty(),
    })
}

fn write_debug_outputs(
    dir: &Path,
    base: &str,
    pieces: &[Piece],
    units: &[(Chunk, Option<Vec<u8>>)],
    copy_images: bool,
) -> anyhow::Result<()> {
    if dir.exists() {
        std::fs::remove_dir_all(dir)?;
    }
    let text_dir = dir.join("ocr_text");
    std::fs::create_dir_all(&text_dir)?;
    if copy_images {
        let image_dir = dir.join("chunk_images");
        std::fs::create_dir_all(&image_dir)?;
        for (chunk, png) in units {
            let bytes = png
                .clone()
                .unwrap_or_else(|| chunking::encode_png(&chunk.image));
            std::fs::write(image_dir.join(chunk.file_name()), bytes)?;
        }
    }
    for p in pieces {
        let title = format!("{base} {}", p.name);
        std::fs::write(
            text_dir.join(format!("{}.html", p.name)),
            output::blocks_to_html_document(&p.blocks, &title),
        )?;
        std::fs::write(
            text_dir.join(format!("{}.txt", p.name)),
            output::blocks_to_plain_text(&p.blocks),
        )?;
    }
    Ok(())
}

/// OCR one remote chunk: a truncated response is retried (`truncation_retries` calls in all,
/// at least one); if it is still truncated the chunk is cut into 2-3 sub-chunks that are read
/// the same way (`_rechunk_truncated`).
fn ocr_remote_unit(
    ctx: &Ctx,
    name: &str,
    image: &RgbImage,
    png: &[u8],
    depth: u32,
) -> anyhow::Result<Vec<Piece>> {
    let cfg = &ctx.job.config;
    let events = ctx.events;
    let (w, h) = image.dimensions();
    let estimated = (w as f64 * h as f64 * 0.003) as u64;
    if estimated as f64 > cfg.cloud.max_output_tokens as f64 * 0.8 {
        log(events, format!("  Warning: {name} ({w}x{h}px) may need ~{estimated} tokens (budget: {}). Consider raising max output tokens or lowering the chunk height.", cfg.cloud.max_output_tokens));
    }
    let attempts = cfg.truncation_retries.max(1);
    let mut last: Vec<String> = Vec::new();
    for attempt in 1..=attempts {
        if ctx.cancel.load(Ordering::Relaxed) {
            bail!("cancelled");
        }
        match ctx.engine.ocr_chunk(image, Some(png), events)? {
            ChunkText::Blocks { blocks, truncated } => {
                if !truncated {
                    let chars = output::blocks_to_plain_text(&blocks).chars().count();
                    log(events, format!("  OK {name} ({chars} chars)"));
                    return Ok(vec![Piece {
                        name: name.to_string(),
                        blocks,
                    }]);
                }
                log(
                    events,
                    format!("  Warning: {name} was truncated (attempt {attempt}/{attempts})"),
                );
                last = blocks;
            }
            ChunkText::Page(page) => {
                return Ok(vec![Piece {
                    name: name.to_string(),
                    blocks: output::paragraphs_to_blocks(&page.paragraphs),
                }]);
            }
        }
    }
    if depth < MAX_RECHUNK_DEPTH && h >= 2 * MIN_SUB_HEIGHT {
        let ranges = chunking::rechunk_ranges(h, cfg);
        log(
            events,
            format!(
                "  Re-chunking {name} ({h}px) -> {} sub-chunks after {attempts} truncation(s)",
                ranges.len()
            ),
        );
        let mut out = Vec::new();
        for (i, (a, b)) in ranges.into_iter().enumerate() {
            let sub = image::imageops::crop_imm(image, 0, a, w, b - a).to_image();
            let sub_png = chunking::encode_png(&sub);
            out.extend(ocr_remote_unit(
                ctx,
                &format!("{name}_sub{i:02}"),
                &sub,
                &sub_png,
                depth + 1,
            )?);
        }
        return Ok(out);
    }
    log(
        events,
        format!("  Warning: {name} is still truncated; keeping the partial text"),
    );
    Ok(vec![Piece {
        name: name.to_string(),
        blocks: last,
    }])
}

/// Run `f` over `items` with at most `workers` in flight and `delay` between starts (none
/// before the first). Results keep the item order; items never started because of `cancel` are
/// `None`.
fn run_parallel<T: Sync, R: Send>(
    items: &[T],
    workers: usize,
    delay: Duration,
    cancel: &AtomicBool,
    f: impl Fn(&T) -> R + Sync,
) -> Vec<Option<R>> {
    let results: Mutex<Vec<Option<R>>> = Mutex::new((0..items.len()).map(|_| None).collect());
    let next = AtomicUsize::new(0);
    let gate: Mutex<Option<Instant>> = Mutex::new(None);
    let n_threads = workers.max(1).min(items.len().max(1));
    std::thread::scope(|s| {
        for _ in 0..n_threads {
            s.spawn(|| loop {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                let (idx, start) = {
                    let mut g = gate.lock().unwrap();
                    let i = next.fetch_add(1, Ordering::SeqCst);
                    if i >= items.len() {
                        break;
                    }
                    let now = Instant::now();
                    let start = match *g {
                        Some(t) if t > now => t,
                        _ => now,
                    };
                    *g = Some(start + delay);
                    (i, start)
                };
                let mut cancelled = false;
                while Instant::now() < start {
                    if cancel.load(Ordering::Relaxed) {
                        cancelled = true;
                        break;
                    }
                    std::thread::sleep((start - Instant::now()).min(Duration::from_millis(25)));
                }
                if cancelled {
                    break;
                }
                let r = f(&items[idx]);
                results.lock().unwrap()[idx] = Some(r);
            });
        }
    });
    results.into_inner().unwrap()
}

// ---------------------------------------------------------------------------------------------
// Dry run, chunks only, cleanup only

/// What `run_job` would do, without OCR or API calls.
pub fn dry_run(job: &Job) -> anyhow::Result<DryRunPlan> {
    let cfg = &job.config;
    let images = collect_images(&job.inputs);
    if images.is_empty() {
        bail!("No images found in the given inputs");
    }
    let completed = if cfg.resume_processing {
        progress::load_progress(&results_dir(job))
    } else {
        Default::default()
    };
    let mut plan = DryRunPlan::default();
    for path in images {
        let base = image_base(&path);
        if completed.contains(&base) {
            plan.skipped_by_resume += 1;
            continue;
        }
        let dir = chunks_dir(job, &base);
        let mut ranges: Vec<(u32, u32)> = Vec::new();
        if cfg.use_existing_chunks && dir.is_dir() {
            ranges = load_existing_chunks(&dir)
                .iter()
                .map(|c| (c.y0, c.y1))
                .collect();
        }
        if ranges.is_empty() {
            let (rgb, size) = load_image(&path, cfg)?;
            let h = rgb.height();
            if chunking::should_split(h, size, cfg) {
                ranges = chunking::split_image(&rgb, cfg)
                    .0
                    .iter()
                    .map(|c| (c.y0, c.y1))
                    .collect();
            } else {
                ranges = vec![(0, h)];
            }
        }
        plan.total_chunks += ranges.len();
        plan.images.push((path, ranges));
    }
    plan.api_calls = if matches!(cfg.model, ModelChoice::Cloud(_)) {
        plan.total_chunks
    } else {
        0
    };
    Ok(plan)
}

/// Split images into chunk PNGs under `OCR Chunks/<job>/<image>/` without OCR.
pub fn chunk_only(job: &Job, events: &(dyn Fn(Event) + Sync)) -> anyhow::Result<Vec<PathBuf>> {
    let images = collect_images(&job.inputs);
    if images.is_empty() {
        bail!("No images found in the given inputs");
    }
    let mut all = Vec::new();
    let total = images.len();
    for (i, path) in images.iter().enumerate() {
        let base = image_base(path);
        let (rgb, _) = match load_image(path, &job.config) {
            Ok(v) => v,
            Err(e) => {
                events(Event::ImageFailed {
                    image: path.clone(),
                    error: format!("{e:#}"),
                });
                continue;
            }
        };
        let (chunks, skipped) = chunking::split_image(&rgb, &job.config);
        let dir = chunks_dir(job, &base);
        let paths = write_chunk_files(&dir, &chunks)?;
        log(
            events,
            format!(
                "{base}: {}x{}px -> {} chunk(s){} in {}",
                rgb.width(),
                rgb.height(),
                paths.len(),
                if skipped > 0 {
                    format!(" ({skipped} blank skipped)")
                } else {
                    String::new()
                },
                dir.display()
            ),
        );
        if let Some(first) = paths.first() {
            events(Event::ImageDone {
                image: path.clone(),
                output: first.clone(),
            });
        }
        all.extend(paths);
        events(Event::Progress { done: i + 1, total });
    }
    Ok(all)
}

fn is_result_file(path: &Path) -> bool {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    path.is_file()
        && ["html", "txt", "md", "json"].contains(&ext.as_str())
        && path
            .file_name()
            .map(|n| n != progress::PROGRESS_FILE)
            .unwrap_or(false)
}

/// Apply cleanup rules to existing result files in `results_dir` (backups as `*.bak` when asked).
/// Returns the number of files changed.
pub fn cleanup_only(
    results_dir: &Path,
    rules: &[CleanupRule],
    backup: bool,
) -> anyhow::Result<usize> {
    if !results_dir.is_dir() {
        bail!("No results directory found: {}", results_dir.display());
    }
    let mut files: Vec<PathBuf> = std::fs::read_dir(results_dir)?
        .flatten()
        .map(|e| e.path())
        .filter(|p| is_result_file(p))
        .collect();
    files.sort_by(|a, b| natural_cmp(&a.to_string_lossy(), &b.to_string_lossy()));
    let compiled = output::compile_rules(rules);
    let mut changed = 0;
    for file in files {
        let old = std::fs::read_to_string(&file)?;
        let stem = file
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let ext = file
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let new = match ext.as_str() {
            "html" => output::blocks_to_html_document(
                &output::apply_cleanup(output::parse_blocks_from_html(&old), rules),
                &stem,
            ),
            "json" => match serde_json::from_str::<serde_json::Value>(&old) {
                Ok(mut v) => {
                    if let Some(text) = v
                        .get("blocks")
                        .and_then(|b| b.as_str())
                        .map(|t| clean_plain(t, &compiled))
                    {
                        v["blocks"] = serde_json::Value::String(text);
                    }
                    serde_json::to_string_pretty(&v)?
                }
                Err(_) => continue,
            },
            _ => clean_plain(&old, &compiled),
        };
        if new == old {
            continue;
        }
        if backup {
            let mut bak = file.clone().into_os_string();
            bak.push(".bak");
            std::fs::copy(&file, PathBuf::from(bak))?;
        }
        write_text_atomic(&file, &new)?;
        changed += 1;
    }
    Ok(changed)
}

/// Rules on plain text, paragraph by paragraph (blank-line separated); emptied paragraphs go.
fn clean_plain(text: &str, rules: &[output::CompiledRule]) -> String {
    if rules.is_empty() {
        return text.to_string();
    }
    text.split("\n\n")
        .map(|p| output::apply_rules_to_text(p, rules))
        .filter(|p| !p.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

#[cfg(test)]
mod tests;
