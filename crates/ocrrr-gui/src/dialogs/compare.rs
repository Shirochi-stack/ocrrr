//! Model comparison: one image through two models, side by side, in the background.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};

use eframe::egui::{self, Context};

use ocrrr_cloud::CloudSettings;
use ocrrr_core::{Language, ModelChoice};
use ocrrr_models::ModelStore;

use super::{dialog_window, is_narrow};
use crate::catalog::Catalog;
use crate::safe::safe_result;
use crate::util::{html_to_text, mime_for};

/// Everything a run needs from the main window.
#[derive(Clone)]
pub struct CompareEnv {
    pub cloud: CloudSettings,
    pub language: Language,
    pub use_detector: bool,
    pub models_root: Option<PathBuf>,
}

enum SideMsg {
    Stream(String),
    Status(String),
    Done(Result<String, String>),
}

#[derive(Default)]
struct Side {
    text: String,
    status: String,
    error: Option<String>,
    running: bool,
    rx: Option<Receiver<SideMsg>>,
}

pub struct CompareDialog {
    images: Vec<String>,
    index: usize,
    choices: Vec<ModelChoice>,
    labels: Vec<String>,
    a: usize,
    b: usize,
    side_a: Side,
    side_b: Side,
    filter: String,
}

impl CompareDialog {
    pub fn new(
        images: Vec<String>,
        catalog: &Catalog,
        custom_models: &[String],
        current: &ModelChoice,
    ) -> Self {
        let choices = catalog.all_choices(custom_models);
        let labels: Vec<String> = choices.iter().map(|c| catalog.choice_label(c)).collect();
        let a = choices.iter().position(|c| c == current).unwrap_or(0);
        let b = (0..choices.len()).find(|&i| i != a).unwrap_or(a);
        Self {
            images,
            index: 0,
            choices,
            labels,
            a,
            b,
            side_a: Side::default(),
            side_b: Side::default(),
            filter: String::new(),
        }
    }

    pub fn set_models(&mut self, a: usize, b: usize) {
        self.a = a.min(self.choices.len().saturating_sub(1));
        self.b = b.min(self.choices.len().saturating_sub(1));
    }

    fn start(&mut self, ctx: &Context, env: &CompareEnv) {
        let Some(path) = self.images.get(self.index).map(PathBuf::from) else {
            return;
        };
        for (side, idx) in [(&mut self.side_a, self.a), (&mut self.side_b, self.b)] {
            let Some(choice) = self.choices.get(idx).cloned() else {
                continue;
            };
            let (tx, rx) = channel();
            *side = Side {
                running: true,
                status: "Running...".into(),
                rx: Some(rx),
                ..Default::default()
            };
            let (env, path, ctx) = (env.clone(), path.clone(), ctx.clone());
            std::thread::spawn(move || {
                let result =
                    safe_result(|| run_one(&choice, &path, &env, &tx, &ctx)).and_then(|r| r);
                let _ = tx.send(SideMsg::Done(result));
                ctx.request_repaint();
            });
        }
    }

    fn poll(side: &mut Side) {
        let Some(rx) = &side.rx else { return };
        let mut finished = false;
        while let Ok(m) = rx.try_recv() {
            match m {
                SideMsg::Stream(s) => {
                    side.text.push_str(&s);
                    side.status = "Streaming...".into();
                }
                SideMsg::Status(s) => side.status = s,
                SideMsg::Done(Ok(text)) => {
                    side.text = text;
                    side.status = "Done.".into();
                    side.running = false;
                    finished = true;
                }
                SideMsg::Done(Err(e)) => {
                    side.error = Some(e);
                    side.status = "Failed.".into();
                    side.running = false;
                    finished = true;
                }
            }
        }
        if finished {
            side.rx = None;
        }
    }

    fn model_combo(
        ui: &mut egui::Ui,
        id: &str,
        current: &mut usize,
        labels: &[String],
        filter: &mut String,
    ) {
        egui::ComboBox::from_id_salt(id)
            .width(ui.available_width().min(300.0))
            .selected_text(labels.get(*current).cloned().unwrap_or_default())
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show_ui(ui, |ui| {
                ui.add(egui::TextEdit::singleline(filter).hint_text("Filter..."));
                let f = filter.to_lowercase();
                egui::ScrollArea::vertical()
                    .max_height(260.0)
                    .show(ui, |ui| {
                        for (i, l) in labels.iter().enumerate() {
                            if (f.is_empty() || l.to_lowercase().contains(&f))
                                && ui.selectable_label(*current == i, l.as_str()).clicked()
                            {
                                *current = i;
                                ui.close();
                            }
                        }
                    });
            });
    }

    fn result_ui(ui: &mut egui::Ui, id: &str, side: &Side) {
        if side.running {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.weak(side.status.as_str());
            });
        } else if !side.status.is_empty() {
            ui.weak(side.status.as_str());
        }
        if let Some(e) = &side.error {
            ui.colored_label(ui.visuals().error_fg_color, e.as_str());
        }
        egui::ScrollArea::vertical()
            .id_salt(id)
            .auto_shrink([false, false])
            .max_height(ui.available_height().max(120.0))
            .show(ui, |ui| {
                ui.add(egui::Label::new(side.text.as_str()).selectable(true));
            });
    }

    pub fn show(&mut self, ctx: &Context, env: &CompareEnv) -> bool {
        Self::poll(&mut self.side_a);
        Self::poll(&mut self.side_b);
        let mut open = true;
        let mut close = false;
        let mut run = false;
        let name = self
            .images
            .get(self.index)
            .map(|p| {
                Path::new(p)
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default()
            })
            .unwrap_or_default();
        let title = format!("Model Comparison \u{2014} {name}");
        dialog_window(ctx, title, "ocrrr-compare", 900.0, 600.0)
            .open(&mut open)
            .show(ctx, |ui| {
                if self.images.len() > 1 {
                    ui.horizontal(|ui| {
                        ui.label("Image:");
                        egui::ComboBox::from_id_salt("compare-image")
                            .selected_text(name.as_str())
                            .show_ui(ui, |ui| {
                                for (i, p) in self.images.iter().enumerate() {
                                    let n = Path::new(p)
                                        .file_name()
                                        .map(|n| n.to_string_lossy().into_owned())
                                        .unwrap_or_default();
                                    if ui.selectable_label(self.index == i, n).clicked() {
                                        self.index = i;
                                    }
                                }
                            });
                    });
                } else {
                    ui.label(format!("Image: {name}"));
                }
                let narrow = is_narrow(ui);
                let labels = self.labels.clone();
                if narrow {
                    ui.horizontal(|ui| {
                        ui.label("Model A:");
                        Self::model_combo(ui, "compare-a", &mut self.a, &labels, &mut self.filter);
                    });
                    ui.horizontal(|ui| {
                        ui.label("Model B:");
                        Self::model_combo(ui, "compare-b", &mut self.b, &labels, &mut self.filter);
                    });
                } else {
                    ui.horizontal(|ui| {
                        ui.label("Model A:");
                        Self::model_combo(ui, "compare-a", &mut self.a, &labels, &mut self.filter);
                        ui.label("Model B:");
                        Self::model_combo(ui, "compare-b", &mut self.b, &labels, &mut self.filter);
                    });
                }
                ui.horizontal(|ui| {
                    let busy = self.side_a.running || self.side_b.running;
                    if ui
                        .add_enabled(
                            !busy && !self.images.is_empty(),
                            egui::Button::new("Run Comparison"),
                        )
                        .clicked()
                    {
                        run = true;
                    }
                    if ui.button("Close").clicked() {
                        close = true;
                    }
                });
                ui.separator();
                if narrow {
                    ui.strong("Model A output:");
                    Self::result_ui(ui, "compare-out-a", &self.side_a);
                    ui.separator();
                    ui.strong("Model B output:");
                    Self::result_ui(ui, "compare-out-b", &self.side_b);
                } else {
                    ui.columns(2, |cols| {
                        cols[0].strong("Model A output:");
                        Self::result_ui(&mut cols[0], "compare-out-a", &self.side_a);
                        cols[1].strong("Model B output:");
                        Self::result_ui(&mut cols[1], "compare-out-b", &self.side_b);
                    });
                }
            });
        if run {
            self.start(ctx, env);
        }
        open && !close
    }
}

/// Read one image with one model and return plain text.
fn run_one(
    choice: &ModelChoice,
    path: &Path,
    env: &CompareEnv,
    tx: &Sender<SideMsg>,
    ctx: &Context,
) -> Result<String, String> {
    match choice {
        ModelChoice::Cloud(id) => {
            let bytes = std::fs::read(path)
                .map_err(|e| format!("Could not read {}: {e}", path.display()))?;
            let mut settings = env.cloud.clone();
            if settings.api_key.is_empty() {
                settings.api_key = std::env::var("GOOGLE_VISION_API_KEY").unwrap_or_default();
            }
            if id != ocrrr_cloud::GOOGLE_CLOUD_VISION_MODEL {
                settings.credentials_path.clear();
            }
            if settings.system_prompt.trim().is_empty() {
                settings.system_prompt = ocrrr_cloud::DEFAULT_VISION_OCR_PROMPT.into();
            }
            if settings.user_prompt.trim().is_empty() {
                settings.user_prompt = ocrrr_cloud::DEFAULT_VISION_OCR_USER_PROMPT.into();
            }
            let stream_tx = tx.clone();
            let stream_ctx = ctx.clone();
            let on_stream = move |s: &str| {
                let _ = stream_tx.send(SideMsg::Stream(s.to_string()));
                stream_ctx.request_repaint();
            };
            let out = ocrrr_cloud::ocr_image(id, &bytes, mime_for(path), &settings, &on_stream)
                .map_err(|e| e.to_string())?;
            let mut text = html_to_text(&out.blocks.join("\n"));
            if out.truncated {
                text.push_str("\n\n[output was truncated at the token limit]");
            }
            Ok(text)
        }
        local => {
            let img =
                image::open(path).map_err(|e| format!("Could not open {}: {e}", path.display()))?;
            let rgb = img.to_rgb8();
            let root = env
                .models_root
                .clone()
                .ok_or("local model folder unavailable")?;
            let engine = ocrrr_core::LocalOcr::new(ModelStore::new(root), env.use_detector);
            let status_tx = tx.clone();
            let status_ctx = ctx.clone();
            let events = move |e: ocrrr_core::Event| {
                let msg = match e {
                    ocrrr_core::Event::Download { file, done, total } => match total {
                        Some(t) => format!(
                            "Downloading {file}: {} / {}",
                            crate::util::format_bytes(done),
                            crate::util::format_bytes(t)
                        ),
                        None => format!("Downloading {file}: {}", crate::util::format_bytes(done)),
                    },
                    ocrrr_core::Event::Log(l) => l,
                    _ => return,
                };
                let _ = status_tx.send(SideMsg::Status(msg));
                status_ctx.request_repaint();
            };
            let page = engine
                .read(&rgb, local, env.language, &events)
                .map_err(|e| format!("{e:#}"))?;
            if page.paragraphs.is_empty() {
                Ok(page
                    .lines
                    .iter()
                    .map(|l| l.text.as_str())
                    .collect::<Vec<_>>()
                    .join("\n"))
            } else {
                Ok(page.paragraphs.join("\n\n"))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dialog() -> CompareDialog {
        let mut c = Catalog::default();
        c.cloud = vec!["google-cloud-vision".into(), "gpt-5".into()];
        CompareDialog::new(
            vec!["x/1.png".into()],
            &c,
            &["extra".to_string()],
            &ModelChoice::Cloud("gpt-5".into()),
        )
    }

    #[test]
    fn picks_two_distinct_models() {
        let d = dialog();
        assert_ne!(d.a, d.b);
        assert_eq!(d.choices[d.a], ModelChoice::Cloud("gpt-5".into()));
        assert!(d.labels.iter().any(|l| l == "extra"));
    }

    #[test]
    fn polling_collects_stream_and_done() {
        let (tx, rx) = channel();
        let mut side = Side {
            running: true,
            rx: Some(rx),
            ..Default::default()
        };
        tx.send(SideMsg::Stream("ab".into())).unwrap();
        tx.send(SideMsg::Stream("cd".into())).unwrap();
        CompareDialog::poll(&mut side);
        assert_eq!(side.text, "abcd");
        assert!(side.running);
        tx.send(SideMsg::Done(Err("bad key".into()))).unwrap();
        CompareDialog::poll(&mut side);
        assert!(!side.running);
        assert_eq!(side.error.as_deref(), Some("bad key"));
        assert!(side.rx.is_none());
    }

    #[test]
    fn renders() {
        let mut d = dialog();
        let env = CompareEnv {
            cloud: CloudSettings::default(),
            language: Language::Auto,
            use_detector: true,
            models_root: None,
        };
        let ctx = Context::default();
        for _ in 0..2 {
            crate::testutil::frame(&ctx, |ui| {
                d.show(ui.ctx(), &env);
            });
        }
    }

    #[test]
    fn missing_image_reports_error() {
        let (tx, _rx) = channel();
        let env = CompareEnv {
            cloud: CloudSettings::default(),
            language: Language::Auto,
            use_detector: true,
            models_root: None,
        };
        let r = run_one(
            &ModelChoice::Cloud("gpt-5".into()),
            Path::new("no/such/file.png"),
            &env,
            &tx,
            &Context::default(),
        );
        assert!(r.unwrap_err().contains("Could not read"));
    }
}
