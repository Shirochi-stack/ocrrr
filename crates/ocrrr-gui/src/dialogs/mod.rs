//! Dialog windows. Each is a plain struct with a `show` method returning whether it stays open.

use eframe::egui::{self, Align2, Context, Vec2};

pub mod chunk_preview;
pub mod cleanup;
pub mod compare;
pub mod custom_models;
pub mod models;
pub mod progress;
pub mod results;

/// A window sized for the screen it is on: `w` x `h` where there is room, never larger than the
/// screen, so it also works on phones and narrow desktop windows.
pub fn dialog_window<'a>(
    ctx: &Context,
    title: impl Into<egui::WidgetText>,
    id: &'static str,
    w: f32,
    h: f32,
) -> egui::Window<'a> {
    let screen = ctx.content_rect().size();
    let size = Vec2::new(
        w.min((screen.x - 16.0).max(200.0)),
        h.min((screen.y - 16.0).max(200.0)),
    );
    let mut win = egui::Window::new(title)
        .id(egui::Id::unique(id))
        .default_size(size)
        .max_size(Vec2::new(
            (screen.x - 8.0).max(200.0),
            (screen.y - 8.0).max(200.0),
        ))
        .collapsible(false)
        .resizable(true);
    if screen.x < 700.0 {
        win = win.anchor(Align2::CENTER_CENTER, Vec2::ZERO);
    }
    win
}

/// True when the dialog should stack its panes (narrow screens).
pub fn is_narrow(ui: &egui::Ui) -> bool {
    ui.available_width() < 560.0
}

/// A small modal question / message.
#[derive(Debug, Clone)]
pub enum Modal {
    Info {
        title: String,
        text: String,
    },
    Error {
        title: String,
        text: String,
    },
    Confirm {
        title: String,
        text: String,
        action: ConfirmAction,
    },
    Input {
        title: String,
        label: String,
        value: String,
        action: InputAction,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfirmAction {
    DeleteProfile(String),
    RemoveModel(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputAction {
    SaveProfile,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModalResult {
    None,
    Close,
    Confirmed(ConfirmAction),
    Input(InputAction, String),
}

pub fn show_modal(ctx: &Context, modal: &mut Modal) -> ModalResult {
    let mut result = ModalResult::None;
    let title = match modal {
        Modal::Info { title, .. }
        | Modal::Error { title, .. }
        | Modal::Confirm { title, .. }
        | Modal::Input { title, .. } => title.clone(),
    };
    let screen = ctx.content_rect().size();
    egui::Window::new(title)
        .id(egui::Id::unique("ocrrr-modal"))
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .max_width((screen.x - 24.0).clamp(200.0, 520.0))
        .show(ctx, |ui| match modal {
            Modal::Info { text, .. } => {
                ui.label(text.as_str());
                if ui.button("OK").clicked() {
                    result = ModalResult::Close;
                }
            }
            Modal::Error { text, .. } => {
                ui.colored_label(ui.visuals().error_fg_color, text.as_str());
                if ui.button("OK").clicked() {
                    result = ModalResult::Close;
                }
            }
            Modal::Confirm { text, action, .. } => {
                ui.label(text.as_str());
                ui.horizontal(|ui| {
                    if ui.button("Yes").clicked() {
                        result = ModalResult::Confirmed(action.clone());
                    }
                    if ui.button("No").clicked() {
                        result = ModalResult::Close;
                    }
                });
            }
            Modal::Input {
                label,
                value,
                action,
                ..
            } => {
                ui.label(label.as_str());
                let r = ui.add(egui::TextEdit::singleline(value).desired_width(f32::INFINITY));
                r.request_focus();
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                ui.horizontal(|ui| {
                    if (ui.button("OK").clicked() || enter) && !value.trim().is_empty() {
                        result = ModalResult::Input(action.clone(), value.trim().to_string());
                    }
                    if ui.button("Cancel").clicked() {
                        result = ModalResult::Close;
                    }
                });
            }
        });
    result
}
