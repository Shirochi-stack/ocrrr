//! Progress viewer: the images listed in a job's `progress.json`.

use std::path::PathBuf;

use eframe::egui::{self, Context};

use super::dialog_window;
use crate::platform;
use crate::util;

pub struct ProgressDialog {
    job_name: String,
    results_dir: PathBuf,
    total_loaded: usize,
    state: Result<Vec<String>, String>,
    status: String,
}

impl ProgressDialog {
    pub fn new(job_name: String, results_dir: PathBuf, total_loaded: usize) -> Self {
        let mut d = Self {
            job_name,
            results_dir,
            total_loaded,
            state: Ok(Vec::new()),
            status: String::new(),
        };
        d.reload();
        d
    }

    pub fn set_total(&mut self, total: usize) {
        self.total_loaded = total;
    }

    pub fn reload(&mut self) {
        let path = self.results_dir.join("progress.json");
        self.state = if !path.exists() {
            Err(format!(
                "No progress recorded yet for \"{}\".\n\nResults will appear in:\n{}",
                self.job_name,
                self.results_dir.display()
            ))
        } else {
            match std::fs::read_to_string(&path) {
                Ok(t) => util::parse_progress(&t)
                    .map_err(|_| format!("Could not read progress file:\n{}", path.display())),
                Err(_) => Err(format!("Could not read progress file:\n{}", path.display())),
            }
        };
    }

    pub fn show(&mut self, ctx: &Context) -> bool {
        let mut open = true;
        let mut close = false;
        let title = format!("Progress: {}", self.job_name);
        dialog_window(ctx, title, "ocrrr-progress", 440.0, 360.0)
            .open(&mut open)
            .show(ctx, |ui| {
                match &self.state {
                    Err(msg) => {
                        ui.label(msg.as_str());
                    }
                    Ok(done) => {
                        let total = if self.total_loaded > 0 {
                            self.total_loaded
                        } else {
                            done.len()
                        };
                        let mut summary = format!("{} image(s) completed", done.len());
                        if total > 0 && self.total_loaded > 0 {
                            summary.push_str(&format!(" (of {total} loaded)"));
                        }
                        ui.strong(summary);
                        if total > 0 {
                            ui.add(
                                egui::ProgressBar::new((done.len() as f32 / total as f32).min(1.0))
                                    .show_percentage(),
                            );
                        }
                        egui::ScrollArea::vertical()
                            .max_height(220.0)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                if done.is_empty() {
                                    ui.weak("(none yet)");
                                }
                                for b in done {
                                    ui.label(format!("\u{2714} {b}"));
                                }
                            });
                    }
                }
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Refresh").clicked() {
                        self.reload();
                    }
                    if ui.button("Open Results Folder").clicked() {
                        if let Err(e) = platform::open_path(&self.results_dir) {
                            self.status = e;
                        }
                    }
                    if ui.button("OK").clicked() {
                        close = true;
                    }
                });
                if !self.status.is_empty() {
                    ui.weak(self.status.as_str());
                }
            });
        open && !close
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_progress() {
        let dir = std::env::temp_dir().join(format!("ocrrr-gui-prog-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let d = ProgressDialog::new("job".into(), dir.clone(), 5);
        assert!(d
            .state
            .as_ref()
            .unwrap_err()
            .contains("No progress recorded yet"));
        std::fs::write(
            dir.join("progress.json"),
            r#"{"completed":["b.png","a.png"]}"#,
        )
        .unwrap();
        let mut d = ProgressDialog::new("job".into(), dir.clone(), 5);
        assert_eq!(
            d.state.as_ref().unwrap(),
            &vec!["a.png".to_string(), "b.png".to_string()]
        );
        std::fs::write(dir.join("progress.json"), "garbage").unwrap();
        d.reload();
        assert!(d.state.is_err());
        let ctx = Context::default();
        crate::testutil::frame(&ctx, |ui| {
            d.show(ui.ctx());
        });
        let _ = std::fs::remove_dir_all(&dir);
    }
}
