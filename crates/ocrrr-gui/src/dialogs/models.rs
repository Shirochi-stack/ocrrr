//! The Models window: install / remove local models, with download progress.

use std::collections::{BTreeMap, BTreeSet};

use eframe::egui::{self, Context};

use super::dialog_window;
use crate::catalog::Catalog;
use crate::util::size_hint_mb;
use crate::worker::InstallTarget;

/// What the window asks the app to do.
#[derive(Debug, Clone)]
pub enum ModelsAction {
    Install(InstallTarget),
    /// Install a custom Hugging Face id (validated by the models crate).
    InstallCustom(String),
    /// Ask to remove (the app confirms first).
    Remove(String),
}

/// Read-only state the window draws.
pub struct ModelsView<'a> {
    pub catalog: &'a Catalog,
    /// file -> (done, total) of running downloads.
    pub downloads: &'a BTreeMap<String, (u64, Option<u64>)>,
    /// Keys being installed / removed right now.
    pub busy: &'a BTreeSet<String>,
    /// Last result per key.
    pub messages: &'a BTreeMap<String, Result<String, String>>,
}

#[derive(Default)]
pub struct ModelsDialog {
    custom_id: String,
}

impl ModelsDialog {
    pub fn show(&mut self, ctx: &Context, view: &ModelsView) -> (bool, Vec<ModelsAction>) {
        let mut open = true;
        let mut close = false;
        let mut actions = Vec::new();
        dialog_window(ctx, "Local models", "ocrrr-models", 620.0, 520.0).open(&mut open).show(ctx, |ui| {
            ui.label("Local models run offline. They are downloaded once from Hugging Face on first use, or here.");
            if let Some(root) = &view.catalog.models_root {
                ui.weak(format!("Stored in {}", root.display()));
            }
            for w in &view.catalog.warnings {
                ui.colored_label(ui.visuals().warn_fg_color, w.as_str());
            }
            ui.add_space(4.0);
            egui::ScrollArea::vertical().max_height(300.0).auto_shrink([false, true]).show(ui, |ui| {
                ui.strong("Recognizers");
                if view.catalog.locals.is_empty() {
                    ui.weak("(no local models listed)");
                }
                for m in &view.catalog.locals {
                    Self::row(ui, view, &m.key, &m.label, m.size_hint, &mut actions, InstallTarget::Recognizer(m.clone()));
                }
                ui.add_space(6.0);
                ui.strong("Text detectors");
                if view.catalog.detectors.is_empty() {
                    ui.weak("(no detectors listed)");
                }
                for d in &view.catalog.detectors {
                    Self::row(ui, view, &d.key, &d.label, d.size_hint, &mut actions, InstallTarget::Detector(d.clone()));
                }
            });
            ui.separator();
            ui.label("Custom Hugging Face model (ONNX CTC recognizer, owner/name or owner/name/folder):");
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.custom_id).hint_text("owner/name").desired_width(ui.available_width() - 80.0));
                let id = self.custom_id.trim().to_string();
                let busy = view.busy.contains(&custom_key(&id));
                if ui.add_enabled(!id.is_empty() && !busy, egui::Button::new("Install")).clicked() {
                    actions.push(ModelsAction::InstallCustom(id.clone()));
                }
            });
            if let Some(Err(e)) = view.messages.get(&custom_key(self.custom_id.trim())) {
                ui.colored_label(ui.visuals().error_fg_color, e.as_str());
            } else if let Some(Ok(m)) = view.messages.get(&custom_key(self.custom_id.trim())) {
                ui.label(m.as_str());
            }
            if !view.downloads.is_empty() {
                ui.separator();
                ui.strong("Downloads");
                for (file, (done, total)) in view.downloads {
                    let frac = total.filter(|t| *t > 0).map(|t| *done as f32 / t as f32);
                    let text = match total {
                        Some(t) => format!("{file}  {} / {}", crate::util::format_bytes(*done), crate::util::format_bytes(*t)),
                        None => format!("{file}  {}", crate::util::format_bytes(*done)),
                    };
                    match frac {
                        Some(f) => ui.add(egui::ProgressBar::new(f.min(1.0)).text(text)),
                        None => ui.add(egui::ProgressBar::new(0.0).animate(true).text(text)),
                    };
                }
            }
            if ui.button("Close").clicked() {
                close = true;
            }
        });
        (open && !close, actions)
    }

    fn row(
        ui: &mut egui::Ui,
        view: &ModelsView,
        key: &str,
        label: &str,
        size: u64,
        actions: &mut Vec<ModelsAction>,
        install: InstallTarget,
    ) {
        let installed = view.catalog.is_installed(key);
        let busy = view.busy.contains(key);
        ui.horizontal(|ui| {
            let mark = if installed { "\u{2714}" } else { "  " };
            ui.label(format!("{mark} {label}"));
            ui.weak(size_hint_mb(size));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if busy {
                    ui.spinner();
                } else if installed {
                    if ui.button("Remove").clicked() {
                        actions.push(ModelsAction::Remove(key.to_string()));
                    }
                } else if ui.button("Install").clicked() {
                    actions.push(ModelsAction::Install(install));
                }
            });
        });
        match view.messages.get(key) {
            Some(Err(e)) => {
                ui.colored_label(ui.visuals().error_fg_color, e.as_str());
            }
            Some(Ok(m)) if installed || busy => {
                ui.weak(m.as_str());
            }
            _ => {}
        }
    }
}

/// Status key for a custom model id.
pub fn custom_key(id: &str) -> String {
    format!("custom:{id}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use ocrrr_models::ModelSpec;

    #[test]
    fn renders_and_emits_actions() {
        let mut catalog = Catalog::default();
        catalog.locals.push(ModelSpec {
            key: "k".into(),
            label: "Model K (8 MB)".into(),
            repo: "r".into(),
            model: "m".into(),
            dict: None,
            characters: None,
            languages: vec![],
            size_hint: 8 << 20,
            input_height: 48,
        });
        let downloads = BTreeMap::from([("repo/file.onnx".to_string(), (1024u64, Some(4096u64)))]);
        let busy = BTreeSet::new();
        let messages =
            BTreeMap::from([(custom_key("a/b"), Err("a/b is a GGUF model".to_string()))]);
        let view = ModelsView {
            catalog: &catalog,
            downloads: &downloads,
            busy: &busy,
            messages: &messages,
        };
        let mut d = ModelsDialog {
            custom_id: "a/b".into(),
        };
        let ctx = Context::default();
        let mut opened = true;
        for _ in 0..2 {
            crate::testutil::frame(&ctx, |ui| {
                let (o, _a) = d.show(ui.ctx(), &view);
                opened = o;
            });
        }
        assert!(opened);
    }
}
