//! Layout of the main window.

use super::*;

const LABEL_W: f32 = 120.0;

fn dim(ui: &Ui) -> Color32 {
    ui.visuals().weak_text_color()
}

/// "Label: [widgets...]" on one line when there is room, else the label above.
fn labeled(ui: &mut Ui, label: &str, trailing: f32, add: impl FnOnce(&mut Ui, f32)) {
    if ui.available_width() < 480.0 {
        ui.label(label);
        ui.horizontal(|ui| {
            let w = (ui.available_width() - trailing).max(80.0);
            add(ui, w);
        });
    } else {
        ui.horizontal(|ui| {
            ui.allocate_ui_with_layout(
                egui::vec2(LABEL_W, ui.spacing().interact_size.y),
                egui::Layout::left_to_right(Align::Center),
                |ui| {
                    ui.label(label);
                },
            );
            let w = (ui.available_width() - trailing).max(80.0);
            add(ui, w);
        });
    }
}

fn text_row(ui: &mut Ui, label: &str, text: &mut String, hint: &str) -> egui::Response {
    let mut resp = None;
    labeled(ui, label, 0.0, |ui, w| {
        resp = Some(
            ui.add(
                egui::TextEdit::singleline(text)
                    .hint_text(hint)
                    .desired_width(w),
            ),
        );
    });
    resp.unwrap()
}

impl OcrrrApp {
    pub(super) fn layout(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let wide = ctx.content_rect().width() >= WIDE_LAYOUT_MIN;
        if self.touch {
            // keep clear of the status bar / gesture bar (the surface is edge-to-edge)
            let (top, bottom) = platform::system_insets_px();
            let ppp = ctx.pixels_per_point().max(0.5);
            egui::Panel::top("inset-top")
                .frame(egui::Frame::NONE)
                .exact_size(top / ppp)
                .show_separator_line(false)
                .show(ui, |_| {});
            egui::Panel::bottom("inset-bottom")
                .frame(egui::Frame::NONE)
                .exact_size(bottom / ppp)
                .show_separator_line(false)
                .show(ui, |_| {});
        }
        egui::Panel::top("toolbar").show(ui, |ui| self.toolbar(ui, &ctx));
        egui::Panel::bottom("runbar").show(ui, |ui| self.run_bar(ui, &ctx));
        if wide {
            egui::Panel::left("inputs-panel")
                .resizable(true)
                .default_size(400.0)
                .min_size(260.0)
                .show(ui, |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt("left-scroll")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            self.section_inputs(ui);
                            ui.add_space(6.0);
                            self.section_output(ui);
                        });
                });
            egui::Panel::bottom("log-panel")
                .resizable(true)
                .default_size(210.0)
                .min_size(80.0)
                .show(ui, |ui| {
                    self.section_log(ui, false);
                });
            egui::CentralPanel::default_margins().show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("main-scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        self.section_profile(ui);
                        ui.add_space(6.0);
                        self.section_model(ui, &ctx);
                        ui.add_space(6.0);
                        self.section_options(ui);
                        self.section_cloud(ui);
                        self.section_prompts(ui);
                    });
            });
        } else {
            egui::CentralPanel::default_margins().show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("single-scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        self.section_inputs(ui);
                        ui.add_space(6.0);
                        self.section_output(ui);
                        ui.add_space(6.0);
                        self.section_profile(ui);
                        ui.add_space(6.0);
                        self.section_model(ui, &ctx);
                        ui.add_space(6.0);
                        self.section_options(ui);
                        self.section_cloud(ui);
                        self.section_prompts(ui);
                        ui.add_space(6.0);
                        self.section_log(ui, true);
                    });
            });
        }
    }

    fn toolbar(&mut self, ui: &mut Ui, ctx: &Context) {
        ui.horizontal_wrapped(|ui| {
            ui.heading("ocrrr");
            ui.label(RichText::new(format!("v{}", ocrrr_core::VERSION)).color(dim(ui)));
            ui.separator();
            if ui
                .button("Models")
                .on_hover_text("Install or remove local OCR models")
                .clicked()
            {
                self.dialogs.models = Some(ModelsDialog::default());
            }
            if ui
                .button("Compare")
                .on_hover_text("Run one image through two models side by side")
                .clicked()
            {
                self.open_compare(ctx);
            }
            if ui.button("Cleanup Rules").clicked() {
                self.dialogs.cleanup = Some(CleanupDialog::default());
            }
            if ui.button("View Results").clicked() {
                self.open_results();
            }
            if ui.button("Preview Chunks").clicked() {
                self.open_preview(ctx);
            }
            ui.checkbox(&mut self.settings.dark_mode, "Dark");
        });
    }

    fn run_bar(&mut self, ui: &mut Ui, ctx: &Context) {
        let running = self.job.is_some();
        let label = if self.extra.chunks_only {
            "Make Chunks"
        } else if self.settings.config.dry_run {
            "Dry Run"
        } else {
            "Run OCR"
        };
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(!running, egui::Button::new(RichText::new(label).strong()))
                .clicked()
            {
                self.start_job(ctx);
            }
            if ui
                .add_enabled(running, egui::Button::new("Stop After Current Image"))
                .clicked()
            {
                self.stop_job();
            }
            if running {
                ui.spinner();
                if let Some(j) = &self.job {
                    ui.label(format!("Running {}...", j.kind.label()));
                }
            }
        });
        if let Some((done, total)) = self.progress {
            if running || done > 0 {
                let frac = if total > 0 {
                    done as f32 / total as f32
                } else {
                    0.0
                };
                ui.add(
                    egui::ProgressBar::new(frac.min(1.0)).text(format!("{done} / {total} images")),
                );
            }
        }
        for (file, (done, total)) in &self.downloads {
            let text = match total {
                Some(t) => format!(
                    "Downloading {file}: {} / {}",
                    util::format_bytes(*done),
                    util::format_bytes(*t)
                ),
                None => format!("Downloading {file}: {}", util::format_bytes(*done)),
            };
            match total.filter(|t| *t > 0) {
                Some(t) => {
                    ui.add(egui::ProgressBar::new((*done as f32 / t as f32).min(1.0)).text(text))
                }
                None => ui.add(egui::ProgressBar::new(0.0).animate(true).text(text)),
            };
        }
    }

    fn section_inputs(&mut self, ui: &mut Ui) {
        ui.label(
            RichText::new("Drop image files or folders below")
                .size(16.0)
                .strong(),
        );
        let n = self.settings.inputs.len();
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.set_min_height(110.0);
            ui.set_width(ui.available_width());
            egui::ScrollArea::vertical()
                .id_salt("inputs-list")
                .max_height(240.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    if n == 0 {
                        ui.add_space(30.0);
                        ui.vertical_centered(|ui| {
                            ui.label(
                                RichText::new("Drag and drop images or a folder here")
                                    .color(dim(ui)),
                            );
                        });
                    }
                    let mut click = None;
                    for (i, p) in self.settings.inputs.iter().enumerate() {
                        let r = ui.add(
                            egui::Button::selectable(self.selected.contains(&i), p.as_str())
                                .truncate(),
                        );
                        if r.clicked() {
                            click = Some(i);
                        }
                    }
                    if let Some(i) = click {
                        let m = ui.input(|i| i.modifiers);
                        if let (true, Some(a)) = (m.shift, self.anchor) {
                            let (lo, hi) = (a.min(i), a.max(i));
                            self.selected = (lo..=hi).collect();
                        } else if m.command {
                            if !self.selected.remove(&i) {
                                self.selected.insert(i);
                            }
                            self.anchor = Some(i);
                        } else {
                            self.selected.clear();
                            self.selected.insert(i);
                            self.anchor = Some(i);
                        }
                    }
                });
        });
        ui.horizontal_wrapped(|ui| {
            if platform::HAS_DIALOGS {
                if ui.button("Add Files").clicked() {
                    let files = platform::pick_files(None);
                    if !files.is_empty() {
                        self.add_paths(files);
                    }
                }
                if ui.button("Add Folder").clicked() {
                    if let Some(f) = platform::pick_folder(None) {
                        self.add_paths(vec![f]);
                    }
                }
            }
            if ui
                .add_enabled(
                    !self.selected.is_empty(),
                    egui::Button::new("Remove Selected"),
                )
                .clicked()
            {
                self.remove_selected();
            }
            if ui.add_enabled(n > 0, egui::Button::new("Clear")).clicked() {
                self.settings.inputs.clear();
                self.selected.clear();
                self.anchor = None;
            }
            ui.label(RichText::new(format!("{n} image(s)")).color(dim(ui)));
        });
        if !platform::HAS_DIALOGS {
            ui.horizontal(|ui| {
                if self.path_input.is_empty() {
                    self.path_input = platform::default_browse_dir();
                }
                let w = (ui.available_width() - 60.0).max(80.0);
                ui.add(
                    egui::TextEdit::singleline(&mut self.path_input)
                        .hint_text("Folder or image path")
                        .desired_width(w),
                );
                if ui.button("Add").clicked() {
                    let p = PathBuf::from(self.path_input.trim());
                    if p.exists() {
                        self.add_paths(vec![p]);
                    } else {
                        let text = format!("{} does not exist.", p.display());
                        self.push_log(&text);
                        self.modals.push(Modal::Error {
                            title: "Add images".into(),
                            text,
                        });
                    }
                }
            });
        }
    }

    fn section_output(&mut self, ui: &mut Ui) {
        let browse = platform::HAS_DIALOGS;
        let mut pick = false;
        labeled(
            ui,
            "Output folder:",
            if browse { 80.0 } else { 0.0 },
            |ui, w| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.settings.output_dir)
                        .hint_text(if cfg!(target_os = "android") {
                            "Blank = app folder (Android/data/.../files/ocrrr)"
                        } else {
                            "Blank = current folder"
                        })
                        .desired_width(w),
                );
                if browse && ui.button("Browse").clicked() {
                    pick = true;
                }
            },
        );
        if pick {
            if let Some(f) = platform::pick_folder(None) {
                self.settings.output_dir = f.to_string_lossy().into_owned();
            }
        }
        let mut progress = false;
        labeled(ui, "Job name:", 120.0, |ui, w| {
            ui.add(
                egui::TextEdit::singleline(&mut self.settings.job_name)
                    .hint_text("Derived from image folder")
                    .desired_width(w),
            );
            if ui.button("View Progress").clicked() {
                progress = true;
            }
        });
        if progress {
            self.open_progress();
        }
        ui.horizontal(|ui| {
            ui.label("Format:");
            egui::ComboBox::from_id_salt("format")
                .selected_text(
                    self.settings
                        .config
                        .output_format
                        .extension()
                        .to_uppercase(),
                )
                .show_ui(ui, |ui| {
                    for f in [
                        OutputFormat::Html,
                        OutputFormat::Txt,
                        OutputFormat::Md,
                        OutputFormat::Json,
                    ] {
                        ui.selectable_value(
                            &mut self.settings.config.output_format,
                            f,
                            f.extension().to_uppercase(),
                        );
                    }
                });
        });
    }

    fn section_profile(&mut self, ui: &mut Ui) {
        let mut picked: Option<String> = None;
        let mut save = false;
        let mut delete = false;
        ui.horizontal_wrapped(|ui| {
            ui.label("Profile:");
            let text = if self.profile_sel.is_empty() {
                "\u{2014} none \u{2014}".to_string()
            } else {
                self.profile_sel.clone()
            };
            egui::ComboBox::from_id_salt("profile")
                .width(150.0)
                .selected_text(text)
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(self.profile_sel.is_empty(), "\u{2014} none \u{2014}")
                        .clicked()
                    {
                        picked = Some(String::new());
                    }
                    ui.separator();
                    for p in &self.settings.profiles {
                        if ui
                            .selectable_label(self.profile_sel == p.name, p.name.as_str())
                            .clicked()
                        {
                            picked = Some(p.name.clone());
                        }
                    }
                });
            if ui.button("Save As...").clicked() {
                save = true;
            }
            if ui
                .add_enabled(!self.profile_sel.is_empty(), egui::Button::new("Delete"))
                .clicked()
            {
                delete = true;
            }
        });
        if let Some(name) = picked {
            if !name.is_empty() {
                if let Some(p) = self
                    .settings
                    .profiles
                    .iter()
                    .find(|p| p.name == name)
                    .cloned()
                {
                    self.settings.config = apply_profile(&self.settings.config, &p);
                }
            }
            self.profile_sel = name;
        }
        if save {
            self.modals.push(Modal::Input {
                title: "Save Profile".into(),
                label: "Profile name:".into(),
                value: self.profile_sel.clone(),
                action: InputAction::SaveProfile,
            });
        }
        if delete {
            let name = self.profile_sel.clone();
            self.modals.push(Modal::Confirm {
                title: "Delete Profile".into(),
                text: format!("Delete profile \"{name}\"?"),
                action: ConfirmAction::DeleteProfile(name),
            });
        }
    }

    fn model_hint(&mut self) -> Option<String> {
        let key = HintKey {
            choice: self.settings.config.model.clone(),
            language: self.settings.config.language,
            detector: self.settings.config.use_detector,
            version: self.catalog_version,
        };
        if self.hint.as_ref().map(|(k, _)| k) != Some(&key) {
            let h = self
                .catalog
                .download_hint(&key.choice, key.language, key.detector);
            self.hint = Some((key, h));
        }
        self.hint.as_ref().and_then(|(_, h)| h.clone())
    }

    fn section_model(&mut self, ui: &mut Ui, ctx: &Context) {
        let mut new_choice: Option<ModelChoice> = None;
        let mut add_custom: Option<String> = None;
        let mut manage = false;
        let current = self.settings.config.model.clone();
        labeled(ui, "Model:", 0.0, |ui, w| {
            let text = self.catalog.choice_label(&current);
            egui::ComboBox::from_id_salt("model-combo")
                .width(w)
                .selected_text(text)
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .show_ui(ui, |ui| {
                    ui.set_min_width(260.0);
                    if ui
                        .selectable_label(current == ModelChoice::Auto, AUTO_LABEL)
                        .clicked()
                    {
                        new_choice = Some(ModelChoice::Auto);
                        ui.close();
                    }
                    ui.separator();
                    ui.label(RichText::new("Local models (offline)").weak());
                    for m in &self.catalog.locals {
                        let sel = current == ModelChoice::Local(m.key.clone());
                        if ui
                            .selectable_label(sel, self.catalog.local_label(m))
                            .clicked()
                        {
                            new_choice = Some(ModelChoice::Local(m.key.clone()));
                            ui.close();
                        }
                    }
                    let is_custom = matches!(current, ModelChoice::Custom(_));
                    if ui.selectable_label(is_custom, CUSTOM_LABEL).clicked() {
                        new_choice = Some(match &current {
                            ModelChoice::Custom(id) => ModelChoice::Custom(id.clone()),
                            _ => ModelChoice::Custom(String::new()),
                        });
                        ui.close();
                    }
                    ui.separator();
                    ui.label(RichText::new("Cloud models").weak());
                    ui.add(
                        egui::TextEdit::singleline(&mut self.cloud_filter)
                            .hint_text("Filter or type a model id..."),
                    );
                    let f = self.cloud_filter.trim().to_lowercase();
                    let mut ids: Vec<String> = self.catalog.cloud.clone();
                    ids.extend(
                        self.settings
                            .custom_models
                            .iter()
                            .filter(|m| !is_hf_id(m))
                            .cloned(),
                    );
                    crate::catalog::dedup_keep_order(&mut ids);
                    egui::ScrollArea::vertical()
                        .max_height(260.0)
                        .show(ui, |ui| {
                            let mut any = false;
                            for id in &ids {
                                if !f.is_empty() && !id.to_lowercase().contains(&f) {
                                    continue;
                                }
                                any = true;
                                let sel = current == ModelChoice::Cloud(id.clone());
                                if ui.selectable_label(sel, id.as_str()).clicked() {
                                    new_choice = Some(ModelChoice::Cloud(id.clone()));
                                    ui.close();
                                }
                            }
                            let typed = self.cloud_filter.trim();
                            if !typed.is_empty() && !ids.iter().any(|i| i == typed) {
                                if ui
                                    .button(format!("Use \"{typed}\" as a cloud model id"))
                                    .clicked()
                                {
                                    add_custom = Some(typed.to_string());
                                    ui.close();
                                }
                            } else if !any && typed.is_empty() {
                                ui.weak("(no cloud models listed)");
                            }
                        });
                });
        });
        if let Some(id) = add_custom {
            if !self.settings.custom_models.contains(&id) {
                self.settings.custom_models.push(id.clone());
            }
            new_choice = Some(ModelChoice::Cloud(id));
            self.cloud_filter.clear();
        }
        if let Some(c) = new_choice {
            self.settings.config.model = c;
        }
        ui.horizontal_wrapped(|ui| {
            if ui.button("Manage Custom Models").clicked() {
                manage = true;
            }
        });
        if manage {
            self.dialogs.custom_models = Some(CustomModelsDialog::default());
        }

        // Source language + detector, then the hints (local models only for the latter).
        labeled(ui, "Source language:", 0.0, |ui, w| {
            let text = self.catalog.language_label(self.settings.config.language);
            egui::ComboBox::from_id_salt("language")
                .width(w.min(320.0))
                .selected_text(text)
                .show_ui(ui, |ui| {
                    for (l, label) in &self.catalog.languages {
                        ui.selectable_value(&mut self.settings.config.language, *l, label.as_str());
                    }
                });
        });

        let model = self.settings.config.model.clone();
        if model.is_local() {
            ui.checkbox(&mut self.settings.config.use_detector, "Detector for non-prose pages")
                .on_hover_text("Finds text boxes on screenshots, comics and multi-column pages (downloads the detector on first use).");
            if let ModelChoice::Custom(_) = &model {
                self.custom_model_ui(ui, ctx);
            }
            if let Some(h) = self.model_hint() {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(h).color(ui.visuals().warn_fg_color));
                    let target = match &self.settings.config.model {
                        ModelChoice::Local(k) => self.catalog.local(k).cloned(),
                        ModelChoice::Auto if self.settings.config.language != Language::Auto => {
                            safe(|| ocrrr_models::auto_model(self.settings.config.language))
                                .flatten()
                                .cloned()
                        }
                        _ => None,
                    };
                    if let Some(spec) = target {
                        if !self.catalog.is_installed(&spec.key)
                            && !self.busy_models.contains(&spec.key)
                            && ui.small_button("Download now").clicked()
                        {
                            self.install(ctx, InstallTarget::Recognizer(spec));
                        }
                    }
                    if ui.small_button("Models...").clicked() {
                        self.dialogs.models = Some(ModelsDialog::default());
                    }
                });
            }
        }
        if let Some(w) = self.catalog.warnings.first() {
            ui.label(RichText::new(w.as_str()).color(ui.visuals().warn_fg_color));
        }
    }

    /// The text field for a Hugging Face id, with its check/install button and result.
    fn custom_model_ui(&mut self, ui: &mut Ui, ctx: &Context) {
        let ModelChoice::Custom(id) = &mut self.settings.config.model else {
            return;
        };
        let mut install = false;
        ui.horizontal(|ui| {
            ui.label("Hugging Face id:");
            let w = (ui.available_width() - 130.0).max(100.0);
            ui.add(
                egui::TextEdit::singleline(id)
                    .hint_text("owner/name or owner/name/folder")
                    .desired_width(w),
            );
        });
        let id_now = id.trim().to_string();
        if self
            .custom_check
            .as_ref()
            .map(|(i, _)| i != &id_now)
            .unwrap_or(true)
        {
            let check = if id_now.is_empty() {
                None
            } else {
                safe(|| {
                    ocrrr_models::resolve_custom(&id_now)
                        .map(|_| ())
                        .map_err(|e| e.to_string())
                })
            };
            self.custom_check = Some((id_now.clone(), check));
        }
        let key = custom_key(strip_hf_prefix(&id_now));
        let busy = self.busy_models.contains(&key);
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    !id_now.is_empty() && !busy,
                    egui::Button::new("Check / Install"),
                )
                .clicked()
            {
                install = true;
            }
            if busy {
                ui.spinner();
            }
            if let Some((_, Some(Err(e)))) = &self.custom_check {
                ui.colored_label(ui.visuals().error_fg_color, e.as_str());
            }
        });
        match self.model_msgs.get(&key) {
            Some(Err(e)) => {
                ui.colored_label(ui.visuals().error_fg_color, e.as_str());
            }
            Some(Ok(m)) => {
                ui.label(m.as_str());
            }
            None => {}
        }
        if install {
            self.install_custom(ctx, &id_now);
        }
    }

    fn section_options(&mut self, ui: &mut Ui) {
        egui::CollapsingHeader::new("Options")
            .default_open(true)
            .show(ui, |ui| {
                let local = self.settings.config.model.is_local();
                let c = &mut self.settings.config;
                ui.horizontal_wrapped(|ui| {
                    ui.checkbox(&mut c.smart_line_chunking, "Smart line chunking");
                    ui.checkbox(&mut c.flatten_to_white_background, "White background");
                    ui.checkbox(&mut c.skip_pinyin_lines, "Skip pinyin");
                    ui.checkbox(&mut c.skip_romanization_lines, "Skip romanization");
                    ui.checkbox(&mut c.enable_dedupe, "Dedupe cut overlap");
                    ui.checkbox(&mut self.extra.chunks_only, "Chunks only");
                    ui.checkbox(&mut c.use_existing_chunks, "Use existing chunks");
                    ui.checkbox(&mut c.resume_processing, "Resume (skip finished images)")
                        .on_hover_text("Off = process all images even if output already exists");
                    ui.checkbox(&mut c.export_epub, "Create EPUB");
                    ui.checkbox(&mut c.dry_run, "Dry run")
                        .on_hover_text("Show what would be done without OCR or API calls");
                    ui.checkbox(&mut c.cleanup, "Apply cleanup");
                    ui.checkbox(&mut c.debug_chunks, "Debug chunks");
                });
                ui.horizontal_wrapped(|ui| {
                    ui.label("Batch size:");
                    ui.add(egui::DragValue::new(&mut c.max_workers).range(1..=64));
                    if !local {
                        ui.label("API delay:");
                        ui.add(
                            egui::DragValue::new(&mut c.api_call_delay_seconds)
                                .range(0.0..=600.0)
                                .speed(0.1)
                                .suffix(" s"),
                        );
                        ui.label("Truncation retries:");
                        ui.add(egui::DragValue::new(&mut c.truncation_retries).range(0..=10));
                    }
                });
            });
    }

    fn section_cloud(&mut self, ui: &mut Ui) {
        let ModelChoice::Cloud(model) = self.settings.config.model.clone() else {
            return;
        };
        let chunks_only = self.extra.chunks_only;
        let base_url_empty = self.settings.config.cloud.base_url.trim().is_empty();
        let lower = model.to_ascii_lowercase();
        let is_google = model == GOOGLE_CLOUD_VISION_MODEL;
        let native_gemini = lower.starts_with("gemini") && base_url_empty;
        let native_claude = lower.starts_with("claude") && base_url_empty;
        let local_ep = is_local_endpoint(&model);
        let thinking_applicable = !native_claude && !local_ep;
        egui::CollapsingHeader::new("Cloud request settings")
            .default_open(true)
            .show(ui, |ui| {
                // API key
                ui.add_enabled_ui(!chunks_only && !local_ep, |ui| {
                    let hint = if local_ep {
                        "Optional for local endpoints"
                    } else if chunks_only {
                        "Not needed for chunk-only mode"
                    } else if is_google {
                        "Google Cloud Vision API key, or use service JSON"
                    } else {
                        "Gemini, OpenAI, or Anthropic API key"
                    };
                    labeled(ui, "API key:", 70.0, |ui, w| {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.api_key)
                                .password(!self.show_key)
                                .hint_text(hint)
                                .desired_width(w),
                        );
                        ui.toggle_value(&mut self.show_key, "Show");
                    });
                });
                let mut url = std::mem::take(&mut self.settings.config.cloud.base_url);
                text_row(ui, "URL route:", &mut url, "Blank = auto routing");
                self.settings.config.cloud.base_url = url;
                ui.add_enabled_ui(!chunks_only && is_google, |ui| {
                    let mut pick = false;
                    let browse = platform::HAS_DIALOGS;
                    labeled(
                        ui,
                        "Service account JSON:",
                        if browse { 80.0 } else { 0.0 },
                        |ui, w| {
                            let hint = if local_ep {
                                "Not used by local models"
                            } else if is_google {
                                "Optional service-account JSON"
                            } else {
                                "Only used by google-cloud-vision"
                            };
                            ui.add(
                                egui::TextEdit::singleline(
                                    &mut self.settings.config.cloud.credentials_path,
                                )
                                .hint_text(hint)
                                .desired_width(w),
                            );
                            if browse && ui.button("Browse").clicked() {
                                pick = true;
                            }
                        },
                    );
                    if pick {
                        if let Some(p) = platform::pick_json() {
                            self.settings.config.cloud.credentials_path =
                                p.to_string_lossy().into_owned();
                        }
                    }
                });
                let cloud = &mut self.settings.config.cloud;
                ui.horizontal_wrapped(|ui| {
                    ui.label("Temperature:");
                    ui.add(
                        egui::DragValue::new(&mut cloud.temperature)
                            .range(0.0..=2.0)
                            .speed(0.05),
                    );
                    ui.label("Max tokens:");
                    ui.add(
                        egui::DragValue::new(&mut cloud.max_output_tokens)
                            .range(1..=1_000_000)
                            .speed(64.0),
                    );
                    ui.checkbox(&mut cloud.streaming, "Streaming");
                });
                ui.horizontal_wrapped(|ui| {
                    ui.checkbox(&mut cloud.send_thinking_parameters, "Send thinking params");
                    let thinking = cloud.send_thinking_parameters;
                    ui.add_enabled_ui(!chunks_only && thinking && native_gemini, |ui| {
                        ui.label("Gemini:");
                        egui::ComboBox::from_id_salt("gemini-thinking")
                            .width(90.0)
                            .selected_text(cloud.gemini_thinking_level.clone())
                            .show_ui(ui, |ui| {
                                for l in ["minimal", "low", "medium", "high"] {
                                    ui.selectable_value(
                                        &mut cloud.gemini_thinking_level,
                                        l.to_string(),
                                        l,
                                    );
                                }
                            });
                    });
                    ui.add_enabled_ui(
                        !chunks_only
                            && thinking
                            && !is_google
                            && thinking_applicable
                            && !native_gemini,
                        |ui| {
                            ui.label("OpenAI:");
                            egui::ComboBox::from_id_salt("openai-thinking")
                                .width(90.0)
                                .selected_text(cloud.openai_thinking_effort.clone())
                                .show_ui(ui, |ui| {
                                    for l in ["none", "low", "medium", "high", "xhigh"] {
                                        ui.selectable_value(
                                            &mut cloud.openai_thinking_effort,
                                            l.to_string(),
                                            l,
                                        );
                                    }
                                });
                        },
                    );
                });
            });
    }

    fn section_prompts(&mut self, ui: &mut Ui) {
        if !matches!(self.settings.config.model, ModelChoice::Cloud(_)) {
            return;
        }
        egui::CollapsingHeader::new("Prompts")
            .default_open(false)
            .show(ui, |ui| {
                ui.label(RichText::new("Leave blank to use the built-in defaults.").color(dim(ui)));
                let c = &mut self.settings.config.cloud;
                ui.horizontal(|ui| {
                    ui.label("System prompt:");
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        if ui.button("Reset to default").clicked() {
                            c.system_prompt = DEFAULT_VISION_OCR_PROMPT.to_string();
                        }
                    });
                });
                ui.add(
                    egui::TextEdit::multiline(&mut c.system_prompt)
                        .desired_rows(4)
                        .desired_width(f32::INFINITY),
                );
                ui.horizontal(|ui| {
                    ui.label("User prompt:");
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        if ui.button("Reset to default").clicked() {
                            c.user_prompt = DEFAULT_VISION_OCR_USER_PROMPT.to_string();
                        }
                    });
                });
                ui.add(
                    egui::TextEdit::multiline(&mut c.user_prompt)
                        .desired_rows(3)
                        .desired_width(f32::INFINITY),
                );
            });
    }

    fn section_log(&mut self, ui: &mut Ui, narrow: bool) {
        ui.horizontal(|ui| {
            ui.strong("Log");
            if ui.small_button("Clear").clicked() {
                self.log.clear();
            }
            if ui.small_button("Copy").clicked() {
                let text = self.log.iter().cloned().collect::<Vec<_>>().join("\n");
                ui.ctx().copy_text(text);
            }
        });
        let row_h = ui.text_style_height(&egui::TextStyle::Monospace);
        let n = self.log.len();
        let mut area = egui::ScrollArea::both()
            .id_salt("log-scroll")
            .stick_to_bottom(true)
            .auto_shrink([false, !narrow]);
        if narrow {
            area = area.min_scrolled_height(180.0).max_height(280.0);
        }
        area.show_rows(ui, row_h, n, |ui, range| {
            for i in range {
                if let Some(line) = self.log.get(i) {
                    ui.add(
                        egui::Label::new(RichText::new(line.as_str()).monospace())
                            .wrap_mode(egui::TextWrapMode::Extend),
                    );
                }
            }
        });
        if !self.stream.is_empty() {
            egui::CollapsingHeader::new("Live output")
                .default_open(true)
                .show(ui, |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt("stream-scroll")
                        .max_height(120.0)
                        .stick_to_bottom(true)
                        .show(ui, |ui| {
                            ui.add(egui::Label::new(self.stream.as_str()).selectable(true));
                        });
                });
        }
    }

    pub(super) fn drop_overlay(&mut self, ctx: &Context) {
        let hovering = ctx.input(|i| !i.raw.hovered_files.is_empty());
        if !hovering {
            return;
        }
        let painter = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::unique("drop-overlay"),
        ));
        let rect = ctx.content_rect();
        painter.rect_filled(rect, 0.0, Color32::from_black_alpha(160));
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            "Drop image files or folders to add them",
            egui::FontId::proportional(22.0),
            Color32::WHITE,
        );
    }
}
