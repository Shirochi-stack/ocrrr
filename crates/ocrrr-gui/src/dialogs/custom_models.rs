//! Manage the user's extra model ids (they appear in the model dropdown).

use eframe::egui::{self, Context};

use super::dialog_window;

#[derive(Default)]
pub struct CustomModelsDialog {
    new_text: String,
    selected: Option<usize>,
}

impl CustomModelsDialog {
    /// Returns false when the dialog was closed.
    pub fn show(&mut self, ctx: &Context, models: &mut Vec<String>) -> bool {
        let mut open = true;
        let mut close = false;
        dialog_window(ctx, "Manage Custom Models", "ocrrr-custom-models", 420.0, 340.0).open(&mut open).show(ctx, |ui| {
            ui.label("Custom model names (they appear in the model dropdown).");
            ui.weak("Cloud ids are used as typed. Prefix a Hugging Face repo with hf: (for example hf:owner/name) for a local ONNX recognizer.");
            ui.add_space(4.0);
            egui::ScrollArea::vertical().max_height(200.0).auto_shrink([false, true]).show(ui, |ui| {
                if models.is_empty() {
                    ui.weak("(none yet)");
                }
                for (i, m) in models.iter().enumerate() {
                    if ui.selectable_label(self.selected == Some(i), m.as_str()).clicked() {
                        self.selected = Some(i);
                    }
                }
            });
            ui.horizontal(|ui| {
                let r = ui.add(egui::TextEdit::singleline(&mut self.new_text).hint_text("Model name").desired_width(ui.available_width() - 70.0));
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if (ui.button("Add").clicked() || enter) && !self.new_text.trim().is_empty() {
                    let name = self.new_text.trim().to_string();
                    if !models.contains(&name) {
                        models.push(name);
                    }
                    self.new_text.clear();
                }
            });
            ui.horizontal(|ui| {
                if ui.add_enabled(self.selected.is_some(), egui::Button::new("Remove Selected")).clicked() {
                    if let Some(i) = self.selected.take() {
                        if i < models.len() {
                            models.remove(i);
                        }
                    }
                }
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        });
        open && !close
    }
}
