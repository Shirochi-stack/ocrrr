//! The main window: state and layout.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{self, Align, Color32, Context, RichText, Ui};
use serde::{Deserialize, Serialize};

use ocrrr_cloud::{
    DEFAULT_VISION_OCR_PROMPT, DEFAULT_VISION_OCR_USER_PROMPT, GOOGLE_CLOUD_VISION_MODEL,
};
use ocrrr_core::{AppSettings, Event, Language, ModelChoice, OutputFormat};

use crate::catalog::{
    is_hf_id, is_local_endpoint, strip_hf_prefix, Catalog, AUTO_LABEL, CUSTOM_LABEL,
};
use crate::dialogs::chunk_preview::ChunkPreview;
use crate::dialogs::cleanup::CleanupDialog;
use crate::dialogs::compare::{CompareDialog, CompareEnv};
use crate::dialogs::custom_models::CustomModelsDialog;
use crate::dialogs::models::{custom_key, ModelsAction, ModelsDialog, ModelsView};
use crate::dialogs::progress::ProgressDialog;
use crate::dialogs::results::ResultsDialog;
use crate::dialogs::{show_modal, ConfirmAction, InputAction, Modal, ModalResult};
use crate::jobs::{apply_profile, build_job, check_ready, profile_from_config, upsert_profile};
use crate::platform;
use crate::safe::safe;
use crate::util;
use crate::worker::{self, InstallTarget, JobKind, JobOutcome, Msg};

/// Below this width the layout is a single column (phones, narrow desktop windows).
pub const WIDE_LAYOUT_MIN: f32 = 900.0;
const MAX_LOG_LINES: usize = 5000;
const SAVE_DEBOUNCE: Duration = Duration::from_millis(500);

/// Options of the GUI process (command line / environment).
#[derive(Debug, Clone, Default)]
pub struct GuiOptions {
    /// Save a screenshot of the window to this PNG and exit.
    pub screenshot: Option<PathBuf>,
    /// Fill the window with demo inputs, log text and an example result.
    pub demo: bool,
    /// Dialogs to open at start: models, results, compare, cleanup, preview, progress, custom.
    pub open: Vec<String>,
    /// Window size (width, height).
    pub size: Option<(f32, f32)>,
    /// Force dark (true) or light (false).
    pub dark: Option<bool>,
    /// Read and write the settings files. Off in tests, demo and screenshot runs.
    pub persist: bool,
    /// Debug hook (Android ocrrr_autorun.json): add these inputs and start a job at the first frame.
    pub autorun: Option<Autorun>,
}

/// What the autorun hook does (see ndroid_main): inputs, optional output folder / job name.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Autorun {
    pub inputs: Vec<String>,
    pub output_dir: String,
    pub job_name: String,
}

/// Window state that is not part of `AppSettings` (kept in `gui.json` beside it).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct GuiExtra {
    pub chunks_only: bool,
    pub window_w: f32,
    pub window_h: f32,
}

impl Default for GuiExtra {
    fn default() -> Self {
        Self {
            chunks_only: false,
            window_w: 980.0,
            window_h: 780.0,
        }
    }
}

struct RunningJob {
    cancel: Arc<AtomicBool>,
    kind: JobKind,
}

#[derive(Default)]
struct Dialogs {
    custom_models: Option<CustomModelsDialog>,
    results: Option<ResultsDialog>,
    preview: Option<ChunkPreview>,
    cleanup: Option<CleanupDialog>,
    compare: Option<CompareDialog>,
    models: Option<ModelsDialog>,
    progress: Option<ProgressDialog>,
}

struct ScreenshotState {
    path: PathBuf,
    frames: u32,
    requested: bool,
}

/// Cached answer for the model hint line (the calls behind it are not free).
#[derive(PartialEq)]
struct HintKey {
    choice: ModelChoice,
    language: Language,
    detector: bool,
    version: u64,
}

pub struct OcrrrApp {
    pub settings: AppSettings,
    pub extra: GuiExtra,
    persist: bool,
    api_key: String,
    saved_key: String,
    show_key: bool,
    catalog: Catalog,
    catalog_version: u64,
    selected: BTreeSet<usize>,
    anchor: Option<usize>,
    path_input: String,
    cloud_filter: String,
    profile_sel: String,
    pub log: VecDeque<String>,
    stream: String,
    progress: Option<(usize, usize)>,
    downloads: BTreeMap<String, (u64, Option<u64>)>,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    job: Option<RunningJob>,
    busy_models: BTreeSet<String>,
    model_msgs: BTreeMap<String, Result<String, String>>,
    custom_check: Option<(String, Option<Result<(), String>>)>,
    /// spec key -> status key of a custom id being installed.
    aliases: BTreeMap<String, String>,
    hint: Option<(HintKey, Option<String>)>,
    modals: Vec<Modal>,
    dialogs: Dialogs,
    last_snapshot: String,
    dirty_since: Option<Instant>,
    applied_dark: Option<bool>,
    screenshot: Option<ScreenshotState>,
    fonts_installed: bool,
    touch: bool,
    autorun: Option<Autorun>,
}

impl OcrrrApp {
    pub fn new(ctx: &Context, opts: &GuiOptions) -> Self {
        let mut settings = if opts.persist {
            safe(AppSettings::load).unwrap_or_default()
        } else {
            AppSettings::default()
        };
        if settings.config.cloud.credentials_path.is_empty() {
            if let Ok(p) = std::env::var("GOOGLE_APPLICATION_CREDENTIALS") {
                settings.config.cloud.credentials_path = p;
            }
        }
        if settings.config.cloud.system_prompt.trim().is_empty() {
            settings.config.cloud.system_prompt = DEFAULT_VISION_OCR_PROMPT.to_string();
        }
        if settings.config.cloud.user_prompt.trim().is_empty() {
            settings.config.cloud.user_prompt = DEFAULT_VISION_OCR_USER_PROMPT.to_string();
        }
        let api_key = if opts.persist {
            safe(|| settings.api_key()).unwrap_or_default()
        } else {
            String::new()
        };
        let extra = if opts.persist {
            load_extra()
        } else {
            GuiExtra::default()
        };
        let (tx, rx) = channel();
        let mut app = Self {
            settings,
            extra,
            persist: opts.persist,
            saved_key: api_key.clone(),
            api_key,
            show_key: false,
            catalog: Catalog::load(),
            catalog_version: 0,
            selected: BTreeSet::new(),
            anchor: None,
            path_input: String::new(),
            cloud_filter: String::new(),
            profile_sel: String::new(),
            log: VecDeque::new(),
            stream: String::new(),
            progress: None,
            downloads: BTreeMap::new(),
            tx,
            rx,
            job: None,
            busy_models: BTreeSet::new(),
            model_msgs: BTreeMap::new(),
            custom_check: None,
            aliases: BTreeMap::new(),
            hint: None,
            modals: Vec::new(),
            dialogs: Dialogs::default(),
            last_snapshot: String::new(),
            dirty_since: None,
            applied_dark: None,
            screenshot: opts.screenshot.clone().map(|path| ScreenshotState {
                path,
                frames: 0,
                requested: false,
            }),
            fonts_installed: false,
            touch: cfg!(target_os = "android"),
            autorun: opts.autorun.clone(),
        };
        if let Some(d) = opts.dark {
            app.settings.dark_mode = d;
        }
        if opts.demo {
            crate::demo::apply(&mut app);
        }
        app.last_snapshot = app.snapshot();
        for name in &opts.open {
            app.open_dialog(ctx, name);
        }
        app
    }

    // ---- small accessors used by the demo and tests ----

    pub fn push_log(&mut self, text: &str) {
        for line in text.split('\n') {
            self.log.push_back(line.trim_end_matches('\r').to_string());
        }
        while self.log.len() > MAX_LOG_LINES {
            self.log.pop_front();
        }
    }

    pub fn set_progress(&mut self, done: usize, total: usize) {
        self.progress = Some((done, total));
    }

    pub fn set_stream_text(&mut self, text: &str) {
        self.stream = text.to_string();
    }

    pub fn inputs(&self) -> &[String] {
        &self.settings.inputs
    }

    pub fn is_running(&self) -> bool {
        self.job.is_some()
    }

    pub fn has_dialog_open(&self) -> bool {
        let d = &self.dialogs;
        d.custom_models.is_some()
            || d.results.is_some()
            || d.preview.is_some()
            || d.cleanup.is_some()
            || d.compare.is_some()
            || d.models.is_some()
            || d.progress.is_some()
    }

    pub fn open_dialog(&mut self, ctx: &Context, name: &str) {
        match name.trim().to_ascii_lowercase().as_str() {
            "models" => self.dialogs.models = Some(ModelsDialog::default()),
            "results" => {
                self.open_results();
                if let Some(r) = &mut self.dialogs.results {
                    r.select_first();
                }
            }
            "compare" => self.open_compare(ctx),
            "cleanup" => self.dialogs.cleanup = Some(CleanupDialog::default()),
            "preview" | "chunks" => self.open_preview(ctx),
            "progress" => self.open_progress(),
            "custom" => self.dialogs.custom_models = Some(CustomModelsDialog::default()),
            _ => {}
        }
    }

    fn output_dir(&self) -> PathBuf {
        let t = self.settings.output_dir.trim();
        if t.is_empty() {
            util::default_output_dir()
        } else {
            PathBuf::from(t)
        }
    }

    fn results_dir(&self) -> PathBuf {
        util::results_dir(&self.output_dir(), self.settings.job_name.trim())
    }

    fn snapshot(&self) -> String {
        serde_json::to_string(&(&self.settings, &self.extra, &self.api_key)).unwrap_or_default()
    }

    // ---- per-frame plumbing ----

    fn frame_start(&mut self, ctx: &Context) {
        if !self.fonts_installed {
            self.fonts_installed = true;
            crate::fonts::install(ctx);
            if self.touch {
                ctx.all_styles_mut(|s| {
                    s.spacing.interact_size.y = 34.0;
                    s.spacing.item_spacing = egui::vec2(8.0, 8.0);
                    s.spacing.button_padding = egui::vec2(10.0, 6.0);
                });
            }
        }
        if self.applied_dark != Some(self.settings.dark_mode) {
            self.applied_dark = Some(self.settings.dark_mode);
            ctx.set_visuals(if self.settings.dark_mode {
                egui::Visuals::dark()
            } else {
                egui::Visuals::light()
            });
        }
        if let Some(a) = self.autorun.take() {
            self.add_paths(a.inputs.iter().map(PathBuf::from).collect());
            if !a.output_dir.is_empty() {
                self.settings.output_dir = a.output_dir;
            }
            if !a.job_name.is_empty() {
                self.settings.job_name = a.job_name;
            }
            self.push_log("autorun: starting");
            self.start_job(ctx);
        }
        self.poll_messages(ctx);
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .collect()
        });
        if !dropped.is_empty() {
            self.add_paths(dropped);
        }
        let size = ctx.content_rect().size();
        if size.x > 100.0 && size.y > 100.0 && !self.touch {
            self.extra.window_w = size.x.round();
            self.extra.window_h = size.y.round();
        }
    }

    fn frame_end(&mut self, ctx: &Context) {
        // settings autosave, debounced
        let snap = self.snapshot();
        if snap != self.last_snapshot {
            self.last_snapshot = snap;
            self.dirty_since = Some(Instant::now());
        }
        if let Some(t) = self.dirty_since {
            if t.elapsed() >= SAVE_DEBOUNCE {
                self.save_now();
            } else {
                ctx.request_repaint_after(SAVE_DEBOUNCE);
            }
        }
        self.drive_screenshot(ctx);
    }

    /// Write settings now (also called on exit).
    pub fn save_now(&mut self) {
        self.dirty_since = None;
        if !self.persist {
            return;
        }
        if self.api_key != self.saved_key {
            let key = self.api_key.clone();
            let _ = safe(|| self.settings.set_api_key(&key));
            self.saved_key = key;
        }
        self.settings.config.cloud.api_key.clear();
        match safe(|| self.settings.save()) {
            Some(Ok(())) => {}
            Some(Err(e)) => self.push_log(&format!("Could not save settings: {e:#}")),
            None => {}
        }
        save_extra(&self.extra);
        self.last_snapshot = self.snapshot();
    }

    fn drive_screenshot(&mut self, ctx: &Context) {
        let Some(s) = &mut self.screenshot else {
            return;
        };
        s.frames += 1;
        ctx.request_repaint();
        if s.frames == 12 && !s.requested {
            s.requested = true;
            let path = s.path.clone();
            let done_ctx = ctx.clone();
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(
                egui::ScreenshotCallback::new(move |img| {
                    match save_color_image(&img, &path) {
                        Ok(()) => eprintln!("screenshot saved to {}", path.display()),
                        Err(e) => {
                            eprintln!("could not save screenshot: {e}");
                            std::process::exit(1);
                        }
                    }
                    done_ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    done_ctx.request_repaint();
                }),
            ));
        } else if s.frames > 600 {
            eprintln!("screenshot was not delivered");
            std::process::exit(1);
        }
    }

    fn poll_messages(&mut self, _ctx: &Context) {
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                Msg::Event(e) => self.on_event(e),
                Msg::JobDone(kind, result) => {
                    self.job = None;
                    self.stream.clear();
                    self.downloads.clear();
                    match result {
                        Ok(outcome) => {
                            for l in worker::format_outcome(kind, &outcome) {
                                self.push_log(&l);
                            }
                            if let JobOutcome::Summary(s) = &outcome {
                                if let Some((_, t)) = self.progress {
                                    self.progress = Some((
                                        s.processed + s.skipped + s.failed,
                                        t.max(s.processed + s.skipped + s.failed),
                                    ));
                                }
                            }
                            self.push_log("Done.");
                        }
                        Err(e) => {
                            self.push_log(&e);
                            self.modals.push(Modal::Error {
                                title: "OCR failed".into(),
                                text: e,
                            });
                        }
                    }
                }
                Msg::ModelTask {
                    key,
                    removed,
                    result,
                } => {
                    self.busy_models.remove(&key);
                    if let Some(alias) = self.aliases.remove(&key) {
                        self.busy_models.remove(&alias);
                        if !removed {
                            self.model_msgs.insert(alias, result.clone());
                        }
                    }
                    self.catalog.refresh_installed();
                    self.catalog_version += 1;
                    if self.busy_models.is_empty() && self.job.is_none() {
                        self.downloads.clear();
                    }
                    match &result {
                        Ok(m) => self.push_log(m),
                        Err(e) => self.push_log(&format!("Model {key}: {e}")),
                    }
                    if removed {
                        self.model_msgs.remove(&key);
                    }
                    if !(removed && result.is_ok()) {
                        self.model_msgs.insert(key, result);
                    }
                }
            }
        }
    }

    fn on_event(&mut self, e: Event) {
        match e {
            Event::Log(s) => self.push_log(&s),
            Event::Stream(s) => {
                self.stream.push_str(&s);
                if self.stream.len() > 20_000 {
                    let cut = self.stream.len() - 20_000;
                    let cut = (cut..self.stream.len())
                        .find(|i| self.stream.is_char_boundary(*i))
                        .unwrap_or(0);
                    self.stream.drain(..cut);
                }
            }
            Event::Progress { done, total } => {
                self.progress = Some((done, total));
                self.stream.clear();
            }
            Event::Download { file, done, total } => {
                if total.map(|t| done >= t).unwrap_or(false) {
                    self.downloads.remove(&file);
                } else {
                    self.downloads.insert(file, (done, total));
                }
            }
            Event::ImageDone { image, output } => {
                let name = image
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                self.push_log(&format!("OK  {name} -> {}", output.display()));
            }
            Event::ImageFailed { image, error } => {
                let name = image
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                self.push_log(&format!("FAILED  {name}: {error}"));
            }
        }
    }

    // ---- inputs ----

    pub fn add_paths(&mut self, paths: Vec<PathBuf>) {
        let images = util::walk_images(&paths);
        let mut known: BTreeSet<String> = self.settings.inputs.iter().cloned().collect();
        let mut added = Vec::new();
        for p in images {
            let s = p.to_string_lossy().into_owned();
            if known.insert(s.clone()) {
                added.push(s);
            }
        }
        let was_empty = self.settings.inputs.is_empty();
        self.settings.inputs.extend(added);
        let _ = was_empty;
        if self.settings.job_name.trim().is_empty() {
            if let Some(name) = util::common_parent_name(&self.settings.inputs) {
                self.settings.job_name = name;
            }
        }
        if util::walk_images(&paths).is_empty() {
            self.push_log("No supported image files found.");
        }
    }

    fn remove_selected(&mut self) {
        let sel: Vec<usize> = self.selected.iter().rev().copied().collect();
        for i in sel {
            if i < self.settings.inputs.len() {
                self.settings.inputs.remove(i);
            }
        }
        self.selected.clear();
        self.anchor = None;
    }

    // ---- running ----

    fn start_job(&mut self, ctx: &Context) {
        if self.job.is_some() {
            return;
        }
        let chunks_only = self.extra.chunks_only;
        let dry = self.settings.config.dry_run;
        let kind = if chunks_only {
            JobKind::ChunksOnly
        } else if dry {
            JobKind::DryRun
        } else {
            JobKind::Run
        };
        if let Err(p) = check_ready(
            &self.settings.config,
            &self.api_key,
            &self.settings.inputs,
            kind == JobKind::Run,
        ) {
            self.modals.push(Modal::Error {
                title: p.title().into(),
                text: p.text().into(),
            });
            return;
        }
        let out = self.output_dir();
        if !self.settings.output_dir.trim().is_empty()
            || std::env::var_os("OCRRR_DEFAULT_OUTPUT").is_some()
        {
            if let Err(e) = std::fs::create_dir_all(&out) {
                self.modals.push(Modal::Error {
                    title: "Output folder".into(),
                    text: format!("Could not create {}: {e}", out.display()),
                });
                return;
            }
        }
        let job = build_job(
            &self.settings.config,
            &self.api_key,
            &self.settings.inputs,
            out,
            &self.settings.job_name,
        );
        self.log.clear();
        self.stream.clear();
        self.downloads.clear();
        self.progress = Some((0, job.inputs.len()));
        self.push_log(&format!(
            "Starting {} of {} image(s) with {}",
            kind.label(),
            job.inputs.len(),
            worker::describe_choice(&job.config.model)
        ));
        let cancel = Arc::new(AtomicBool::new(false));
        self.job = Some(RunningJob {
            cancel: cancel.clone(),
            kind,
        });
        worker::spawn_job(job, kind, cancel, self.tx.clone(), ctx.clone());
    }

    fn stop_job(&mut self) {
        if let Some(j) = &self.job {
            j.cancel.store(true, Ordering::SeqCst);
            let text = "Stop requested. Waiting for the current image/request to finish.";
            self.push_log(text);
        }
    }

    fn install(&mut self, ctx: &Context, target: InstallTarget) {
        let Some(root) = self.catalog.models_root.clone() else {
            self.modals.push(Modal::Error {
                title: "Models".into(),
                text: "The local model folder is unavailable.".into(),
            });
            return;
        };
        let key = target.key();
        if !self.busy_models.insert(key.clone()) {
            return;
        }
        self.model_msgs.remove(&key);
        worker::spawn_model_task(target, root, self.tx.clone(), ctx.clone());
    }

    fn install_custom(&mut self, ctx: &Context, id: &str) {
        let id = strip_hf_prefix(id).to_string();
        let key = custom_key(&id);
        match safe(|| ocrrr_models::resolve_custom(&id)) {
            Some(Ok(spec)) => {
                self.aliases.insert(spec.key.clone(), key.clone());
                self.busy_models.insert(key.clone());
                self.install(ctx, InstallTarget::Recognizer(spec));
            }
            Some(Err(e)) => {
                self.model_msgs.insert(key, Err(e.to_string()));
            }
            None => {
                self.model_msgs
                    .insert(key, Err("custom models are unavailable".into()));
            }
        }
    }

    // ---- dialogs ----

    fn open_results(&mut self) {
        self.dialogs.results = Some(ResultsDialog::new(self.output_dir()));
    }

    fn selected_or_first(&self) -> Option<usize> {
        if self.settings.inputs.is_empty() {
            None
        } else {
            Some(
                self.selected
                    .iter()
                    .next()
                    .copied()
                    .filter(|i| *i < self.settings.inputs.len())
                    .unwrap_or(0),
            )
        }
    }

    fn open_preview(&mut self, ctx: &Context) {
        match self.selected_or_first() {
            Some(i) => {
                self.dialogs.preview = Some(ChunkPreview::new(
                    ctx,
                    self.settings.inputs.clone(),
                    i,
                    self.settings.config.clone(),
                ));
            }
            None => self.modals.push(Modal::Error {
                title: "No images".into(),
                text: "Add at least one image first.".into(),
            }),
        }
    }

    fn open_compare(&mut self, ctx: &Context) {
        let _ = ctx;
        if self.settings.inputs.is_empty() {
            self.modals.push(Modal::Error {
                title: "No images".into(),
                text: "Add at least one image first.".into(),
            });
            return;
        }
        let mut images = self.settings.inputs.clone();
        if let Some(i) = self.selected_or_first() {
            images.swap(0, i);
        }
        self.dialogs.compare = Some(CompareDialog::new(
            images,
            &self.catalog,
            &self.settings.custom_models,
            &self.settings.config.model,
        ));
    }

    fn open_progress(&mut self) {
        let name = self.settings.job_name.trim().to_string();
        if name.is_empty() {
            self.modals.push(Modal::Info {
                title: "Progress".into(),
                text: "Enter a job name first.".into(),
            });
            return;
        }
        self.dialogs.progress = Some(ProgressDialog::new(
            name,
            self.results_dir(),
            self.settings.inputs.len(),
        ));
    }

    fn compare_env(&self) -> CompareEnv {
        let mut cloud = self.settings.config.cloud.clone();
        cloud.api_key = self.api_key.trim().to_string();
        CompareEnv {
            cloud,
            language: self.settings.config.language,
            use_detector: self.settings.config.use_detector,
            models_root: self.catalog.models_root.clone(),
        }
    }

    fn show_dialogs(&mut self, ctx: &Context) {
        if let Some(mut d) = self.dialogs.custom_models.take() {
            if d.show(ctx, &mut self.settings.custom_models) {
                self.dialogs.custom_models = Some(d);
            }
        }
        if let Some(mut d) = self.dialogs.results.take() {
            if d.show(ctx) {
                self.dialogs.results = Some(d);
            }
        }
        if let Some(mut d) = self.dialogs.preview.take() {
            let (open, apply) = d.show(ctx);
            if let Some(h) = apply {
                self.settings.config.target_chunk_height = h;
            }
            if open {
                self.dialogs.preview = Some(d);
            }
        }
        if let Some(mut d) = self.dialogs.cleanup.take() {
            let dir = self.results_dir();
            if d.show(ctx, &mut self.settings.config.cleanup_rules, dir) {
                self.dialogs.cleanup = Some(d);
            }
        }
        if let Some(mut d) = self.dialogs.compare.take() {
            let env = self.compare_env();
            if d.show(ctx, &env) {
                self.dialogs.compare = Some(d);
            }
        }
        if let Some(mut d) = self.dialogs.progress.take() {
            d.set_total(self.settings.inputs.len());
            if d.show(ctx) {
                self.dialogs.progress = Some(d);
            }
        }
        if let Some(mut d) = self.dialogs.models.take() {
            let view = ModelsView {
                catalog: &self.catalog,
                downloads: &self.downloads,
                busy: &self.busy_models,
                messages: &self.model_msgs,
            };
            let (open, actions) = d.show(ctx, &view);
            if open {
                self.dialogs.models = Some(d);
            }
            for a in actions {
                match a {
                    ModelsAction::Install(t) => self.install(ctx, t),
                    ModelsAction::InstallCustom(id) => self.install_custom(ctx, &id),
                    ModelsAction::Remove(key) => {
                        let label = self
                            .catalog
                            .local(&key)
                            .map(|m| m.label.clone())
                            .unwrap_or_else(|| key.clone());
                        self.modals.push(Modal::Confirm {
                            title: "Remove model".into(),
                            text: format!("Delete the downloaded files of \"{label}\"? They are downloaded again when needed."),
                            action: ConfirmAction::RemoveModel(key),
                        });
                    }
                }
            }
        }
        if !self.modals.is_empty() {
            let mut modal = self.modals[0].clone();
            match show_modal(ctx, &mut modal) {
                ModalResult::None => self.modals[0] = modal,
                ModalResult::Close => {
                    self.modals.remove(0);
                }
                ModalResult::Confirmed(action) => {
                    self.modals.remove(0);
                    match action {
                        ConfirmAction::DeleteProfile(name) => {
                            self.settings.profiles.retain(|p| p.name != name);
                            if self.profile_sel == name {
                                self.profile_sel.clear();
                            }
                        }
                        ConfirmAction::RemoveModel(key) => {
                            self.install(ctx, InstallTarget::Remove(key));
                        }
                    }
                }
                ModalResult::Input(InputAction::SaveProfile, name) => {
                    self.modals.remove(0);
                    let p = profile_from_config(&name, &self.settings.config);
                    upsert_profile(&mut self.settings.profiles, p);
                    self.profile_sel = name;
                }
            }
        }
    }
}

fn load_extra() -> GuiExtra {
    extra_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn save_extra(extra: &GuiExtra) {
    if let Some(p) = extra_path() {
        if let Ok(t) = serde_json::to_string_pretty(extra) {
            let _ = std::fs::write(p, t);
        }
    }
}

fn extra_path() -> Option<PathBuf> {
    safe(AppSettings::path).and_then(|p| p.parent().map(|d| d.join("gui.json")))
}

/// Initial window size from saved state (desktop).
pub fn saved_window_size() -> Option<(f32, f32)> {
    let e = load_extra();
    if e.window_w >= 400.0 && e.window_h >= 300.0 {
        Some((e.window_w, e.window_h))
    } else {
        None
    }
}

/// Save an egui screenshot as PNG.
pub fn save_color_image(img: &egui::ColorImage, path: &Path) -> Result<(), String> {
    let [w, h] = img.resolution();
    let mut raw = Vec::with_capacity(w * h * 4);
    for p in img.pixels() {
        raw.extend_from_slice(&[p.r(), p.g(), p.b(), 255]);
    }
    let buf = image::RgbaImage::from_raw(w as u32, h as u32, raw).ok_or("bad screenshot size")?;
    if let Some(dir) = path.parent() {
        if !dir.as_os_str().is_empty() {
            let _ = std::fs::create_dir_all(dir);
        }
    }
    buf.save(path).map_err(|e| e.to_string())
}

impl eframe::App for OcrrrApp {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.update_ui(ui);
    }

    #[cfg(not(target_os = "ios"))]
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.stop_job();
        self.save_now();
    }

    // iOS uses the wgpu backend: no GL context is passed.
    #[cfg(target_os = "ios")]
    fn on_exit(&mut self) {
        self.stop_job();
        self.save_now();
    }
}

impl OcrrrApp {
    /// One frame (also driven directly by tests).
    pub fn update_ui(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        self.frame_start(&ctx);
        self.layout(ui);
        self.show_dialogs(&ctx);
        self.drop_overlay(&ctx);
        self.frame_end(&ctx);
    }
}

mod ui;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::run_sized;

    fn app(ctx: &Context) -> OcrrrApp {
        OcrrrApp::new(ctx, &GuiOptions::default())
    }

    fn temp_images(tag: &str, names: &[&str]) -> (PathBuf, Vec<PathBuf>) {
        let dir = std::env::temp_dir()
            .join(format!("ocrrr-gui-app-{tag}-{}", std::process::id()))
            .join("Chapter 7");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let files: Vec<PathBuf> = names
            .iter()
            .map(|n| {
                let p = dir.join(n);
                image::RgbImage::from_pixel(8, 8, image::Rgb([255, 255, 255]))
                    .save(&p)
                    .unwrap();
                p
            })
            .collect();
        (dir, files)
    }

    #[test]
    fn renders_every_model_kind_wide_and_narrow() {
        let ctx = Context::default();
        let mut a = app(&ctx);
        let models = [
            ModelChoice::Auto,
            ModelChoice::Local("nope".into()),
            ModelChoice::Custom("owner/name".into()),
            ModelChoice::Custom(String::new()),
            ModelChoice::Cloud("gemini-3.1-flash-lite".into()),
            ModelChoice::Cloud(GOOGLE_CLOUD_VISION_MODEL.into()),
            ModelChoice::Cloud("ollama/llava".into()),
        ];
        for m in models {
            a.settings.config.model = m;
            a.extra.chunks_only = false;
            for (w, h) in [(1000.0, 800.0), (360.0, 740.0)] {
                for _ in 0..2 {
                    run_sized(&ctx, w, h, |ui| a.update_ui(ui));
                }
            }
        }
        a.settings.config.model = ModelChoice::Cloud("gpt-5".into());
        a.settings.config.cloud.send_thinking_parameters = true;
        a.extra.chunks_only = true;
        run_sized(&ctx, 1000.0, 800.0, |ui| a.update_ui(ui));
    }

    #[test]
    fn every_dialog_opens_and_renders() {
        let ctx = Context::default();
        let (dir, files) = temp_images("dialogs", &["1.png", "2.png"]);
        let mut a = app(&ctx);
        a.add_paths(files);
        a.settings.output_dir = dir.to_string_lossy().into_owned();
        for name in [
            "models", "results", "compare", "cleanup", "preview", "progress", "custom", "unknown",
        ] {
            a.open_dialog(&ctx, name);
        }
        assert!(a.has_dialog_open());
        for _ in 0..4 {
            run_sized(&ctx, 1000.0, 800.0, |ui| a.update_ui(ui));
            run_sized(&ctx, 360.0, 740.0, |ui| a.update_ui(ui));
        }
        let _ = std::fs::remove_dir_all(dir.parent().unwrap());
    }

    #[test]
    fn adding_paths_dedupes_and_names_the_job() {
        let ctx = Context::default();
        let (dir, files) = temp_images("add", &["10.png", "2.png"]);
        std::fs::write(dir.join("notes.txt"), "x").unwrap();
        let mut a = app(&ctx);
        a.add_paths(vec![dir.clone()]);
        assert_eq!(a.inputs().len(), 2);
        assert!(
            a.inputs()[0].ends_with("2.png"),
            "natural order: {:?}",
            a.inputs()
        );
        assert_eq!(a.settings.job_name, "Chapter 7");
        a.add_paths(files.clone());
        assert_eq!(a.inputs().len(), 2, "no duplicates");
        a.add_paths(vec![dir.join("notes.txt")]);
        assert!(a.log.back().unwrap().contains("No supported image files"));
        a.selected.insert(0);
        a.remove_selected();
        assert_eq!(a.inputs().len(), 1);
        let _ = std::fs::remove_dir_all(dir.parent().unwrap());
    }

    #[test]
    fn start_job_validates() {
        let ctx = Context::default();
        let mut a = app(&ctx);
        a.start_job(&ctx);
        assert!(
            matches!(a.modals.last(), Some(Modal::Error { title, .. }) if title == "No images")
        );
        a.modals.clear();
        a.settings.inputs = vec!["x.png".into()];
        a.settings.config.model = ModelChoice::Cloud("gpt-5".into());
        a.start_job(&ctx);
        assert!(
            matches!(a.modals.last(), Some(Modal::Error { title, .. }) if title == "Missing credentials")
        );
        assert!(!a.is_running());
    }

    #[test]
    fn job_runs_and_reports_back() {
        let ctx = Context::default();
        let mut a = app(&ctx);
        a.settings.inputs = vec!["x.png".into()];
        a.settings.config.dry_run = true;
        a.start_job(&ctx);
        assert!(a.is_running());
        for _ in 0..400 {
            run_sized(&ctx, 900.0, 700.0, |ui| a.update_ui(ui));
            if !a.is_running() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!a.is_running(), "job finished or failed with a message");
        assert!(a.log.iter().any(|l| l.starts_with("Starting")));
    }

    #[test]
    fn events_update_state() {
        let ctx = Context::default();
        let mut a = app(&ctx);
        a.on_event(Event::Log("a\nb".into()));
        assert_eq!(a.log.iter().cloned().collect::<Vec<_>>(), vec!["a", "b"]);
        a.on_event(Event::Progress { done: 2, total: 5 });
        assert_eq!(a.progress, Some((2, 5)));
        a.on_event(Event::Download {
            file: "r/f.onnx".into(),
            done: 10,
            total: Some(100),
        });
        assert_eq!(a.downloads.len(), 1);
        a.on_event(Event::Download {
            file: "r/f.onnx".into(),
            done: 100,
            total: Some(100),
        });
        assert!(a.downloads.is_empty());
        a.on_event(Event::Stream("x".repeat(30_000)));
        assert!(a.stream.len() <= 20_000);
        a.on_event(Event::ImageFailed {
            image: PathBuf::from("a/1.png"),
            error: "bad".into(),
        });
        assert!(a.log.back().unwrap().contains("FAILED  1.png: bad"));
        for i in 0..6000 {
            a.push_log(&format!("l{i}"));
        }
        assert_eq!(a.log.len(), MAX_LOG_LINES);
    }

    #[test]
    fn profile_modal_flow() {
        let ctx = Context::default();
        let mut a = app(&ctx);
        a.settings.config.cloud.temperature = 0.9;
        a.settings.config.cloud.api_key = "never-saved".into();
        a.modals.push(Modal::Input {
            title: "Save Profile".into(),
            label: "Profile name:".into(),
            value: "fast".into(),
            action: InputAction::SaveProfile,
        });
        // simulate pressing OK through the same path as the UI
        let name = "fast".to_string();
        let p = profile_from_config(&name, &a.settings.config);
        upsert_profile(&mut a.settings.profiles, p);
        assert_eq!(a.settings.profiles[0].config.cloud.temperature, 0.9);
        assert!(a.settings.profiles[0].config.cloud.api_key.is_empty());
        run_sized(&ctx, 900.0, 700.0, |ui| a.update_ui(ui));
    }

    #[test]
    fn autosave_snapshot_changes_with_settings() {
        let ctx = Context::default();
        let mut a = app(&ctx);
        run_sized(&ctx, 900.0, 700.0, |ui| a.update_ui(ui)); // first frame records the window size
        a.dirty_since = None;
        a.last_snapshot = a.snapshot();
        run_sized(&ctx, 900.0, 700.0, |ui| a.update_ui(ui));
        assert!(a.dirty_since.is_none(), "an idle frame changes nothing");
        a.settings.job_name = "changed".into();
        run_sized(&ctx, 900.0, 700.0, |ui| a.update_ui(ui));
        assert!(
            a.dirty_since.is_some(),
            "a change starts the debounce timer"
        );
        a.api_key = "k".into();
        let before = a.snapshot();
        a.api_key = "k2".into();
        assert_ne!(before, a.snapshot());
    }

    #[test]
    fn screenshot_png_roundtrip() {
        let img = egui::ColorImage::filled([5, 3], Color32::from_rgb(10, 20, 30));
        let path = std::env::temp_dir()
            .join(format!("ocrrr-gui-shot-{}", std::process::id()))
            .join("s.png");
        save_color_image(&img, &path).unwrap();
        let back = image::open(&path).unwrap().to_rgba8();
        assert_eq!(back.dimensions(), (5, 3));
        assert_eq!(back.get_pixel(0, 0).0, [10, 20, 30, 255]);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn demo_dialog_options() {
        let ctx = Context::default();
        let opts = GuiOptions {
            demo: true,
            open: vec!["results".into(), "models".into()],
            dark: Some(true),
            ..Default::default()
        };
        let mut a = OcrrrApp::new(&ctx, &opts);
        assert!(a.settings.dark_mode);
        assert!(a.has_dialog_open());
        run_sized(&ctx, 1100.0, 800.0, |ui| a.update_ui(ui));
    }
}
