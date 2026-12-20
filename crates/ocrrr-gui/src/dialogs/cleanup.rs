//! Regex text cleanup rules: edit, save/load JSON, apply to existing results.

use std::path::PathBuf;

use eframe::egui::{self, Context};

use ocrrr_core::CleanupRule;

use super::dialog_window;
use crate::platform;
use crate::util;
use crate::worker::Bg;

/// Rules from JSON: either a list of `{pattern, replacement, enabled}` objects or the Python
/// `{"replacements": [[pattern, replacement], ...]}` form.
pub fn parse_rules(json: &str) -> Result<Vec<CleanupRule>, String> {
    let v: serde_json::Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    if v.is_array() {
        return serde_json::from_value(v).map_err(|e| e.to_string());
    }
    if let Some(pairs) = v.get("replacements").and_then(|r| r.as_array()) {
        let mut rules = Vec::new();
        for p in pairs {
            let a = p
                .as_array()
                .filter(|a| a.len() >= 2)
                .ok_or("each replacement must be [pattern, replacement]")?;
            rules.push(CleanupRule {
                pattern: a[0].as_str().ok_or("pattern must be text")?.to_string(),
                replacement: a[1].as_str().ok_or("replacement must be text")?.to_string(),
                enabled: true,
            });
        }
        return Ok(rules);
    }
    Err("not a list of rules or a {\"replacements\": ...} file".into())
}

pub fn rules_to_json(rules: &[CleanupRule]) -> String {
    serde_json::to_string_pretty(rules).unwrap_or_else(|_| "[]".into())
}

/// Error text when `pattern` is not a valid regular expression.
pub fn pattern_error(pattern: &str) -> Option<String> {
    regex::Regex::new(pattern).err().map(|e| e.to_string())
}

#[derive(Default)]
pub struct CleanupDialog {
    status: String,
    /// Path typed on platforms without file dialogs.
    path_text: String,
    confirm: Option<usize>,
    applying: Option<Bg<usize>>,
}

impl CleanupDialog {
    pub fn show(
        &mut self,
        ctx: &Context,
        rules: &mut Vec<CleanupRule>,
        results_dir: PathBuf,
    ) -> bool {
        if let Some(bg) = &self.applying {
            if let Some(r) = bg.poll() {
                self.status = match r {
                    Ok(n) => format!("Cleaned {n} file(s). Backups saved as *.bak."),
                    Err(e) => format!("Apply failed: {e}"),
                };
                self.applying = None;
            }
        }
        let mut open = true;
        let mut close = false;
        dialog_window(ctx, "Text Cleanup Rules", "ocrrr-cleanup", 720.0, 420.0)
            .open(&mut open)
            .show(ctx, |ui| {
                let mut remove = None;
                egui::ScrollArea::vertical()
                    .max_height(260.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        egui::Grid::new("cleanup-grid")
                            .num_columns(4)
                            .striped(true)
                            .show(ui, |ui| {
                                ui.strong("Pattern (regex)");
                                ui.strong("Replacement");
                                ui.strong("On");
                                ui.label("");
                                ui.end_row();
                                for (i, rule) in rules.iter_mut().enumerate() {
                                    let err = pattern_error(&rule.pattern);
                                    let mut edit = egui::TextEdit::singleline(&mut rule.pattern)
                                        .desired_width(200.0);
                                    if err.is_some() {
                                        edit = edit.text_color(ui.visuals().error_fg_color);
                                    }
                                    let r = ui.add(edit);
                                    if let Some(e) = err {
                                        r.on_hover_text(e);
                                    }
                                    ui.add(
                                        egui::TextEdit::singleline(&mut rule.replacement)
                                            .desired_width(200.0),
                                    );
                                    ui.checkbox(&mut rule.enabled, "");
                                    if ui.button("Remove").clicked() {
                                        remove = Some(i);
                                    }
                                    ui.end_row();
                                }
                            });
                    });
                if let Some(i) = remove {
                    rules.remove(i);
                }
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Add Rule").clicked() {
                        rules.push(CleanupRule {
                            pattern: String::new(),
                            replacement: String::new(),
                            enabled: true,
                        });
                    }
                    if platform::HAS_DIALOGS {
                        if ui.button("Load...").clicked() {
                            if let Some(p) = platform::pick_json() {
                                self.load(&p, rules);
                            }
                        }
                        if ui.button("Save As...").clicked() {
                            if let Some(p) = platform::save_json("cleanup_rules.json") {
                                self.save(&p, rules);
                            }
                        }
                    }
                    if ui.button("Apply to Existing Results").clicked() {
                        let enabled = rules
                            .iter()
                            .filter(|r| r.enabled && !r.pattern.is_empty())
                            .count();
                        let files = util::result_files(&results_dir).len();
                        if enabled == 0 {
                            self.status = "Add at least one rule first.".into();
                        } else if !results_dir.is_dir() {
                            self.status =
                                format!("No results directory: {}", results_dir.display());
                        } else if files == 0 {
                            self.status = "No result files to process.".into();
                        } else {
                            self.confirm = Some(files);
                        }
                    }
                    if ui.button("Close").clicked() {
                        close = true;
                    }
                });
                if !platform::HAS_DIALOGS {
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.path_text)
                                .hint_text("Rules file path (.json)")
                                .desired_width(ui.available_width() - 120.0),
                        );
                        let p = PathBuf::from(self.path_text.trim());
                        if ui.button("Load").clicked() {
                            self.load(&p, rules);
                        }
                        if ui.button("Save").clicked() {
                            self.save(&p, rules);
                        }
                    });
                }
                ui.weak(format!("Results folder: {}", results_dir.display()));
                if self.applying.is_some() {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Applying...");
                    });
                }
                if let Some(files) = self.confirm {
                    ui.separator();
                    let n = rules
                        .iter()
                        .filter(|r| r.enabled && !r.pattern.is_empty())
                        .count();
                    ui.label(format!(
                        "Apply {n} rule(s) to {files} file(s)? Backups are kept as *.bak."
                    ));
                    ui.horizontal(|ui| {
                        if ui.button("Yes, apply").clicked() {
                            let rules_copy = rules.clone();
                            let dir = results_dir.clone();
                            self.applying = Some(Bg::spawn(ui.ctx(), move || {
                                ocrrr_core::cleanup_only(&dir, &rules_copy, true)
                                    .map_err(|e| format!("{e:#}"))
                            }));
                            self.confirm = None;
                        }
                        if ui.button("No").clicked() {
                            self.confirm = None;
                        }
                    });
                }
                if !self.status.is_empty() {
                    ui.label(self.status.as_str());
                }
            });
        open && !close
    }

    fn load(&mut self, path: &PathBuf, rules: &mut Vec<CleanupRule>) {
        match std::fs::read_to_string(path)
            .map_err(|e| e.to_string())
            .and_then(|t| parse_rules(&t))
        {
            Ok(r) => {
                self.status = format!("Loaded {} rule(s) from {}", r.len(), path.display());
                *rules = r;
            }
            Err(e) => self.status = format!("Load error: {e}"),
        }
    }

    fn save(&mut self, path: &PathBuf, rules: &[CleanupRule]) {
        match std::fs::write(path, rules_to_json(rules)) {
            Ok(()) => self.status = format!("Saved {} rule(s) to {}", rules.len(), path.display()),
            Err(e) => self.status = format!("Save error: {e}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_both_formats() {
        let list = r#"[{"pattern":"a","replacement":"b","enabled":false},{"pattern":"c","replacement":"d"}]"#;
        let r = parse_rules(list).unwrap();
        assert_eq!(r.len(), 2);
        assert!(!r[0].enabled);
        assert!(r[1].enabled);
        let py = r#"{"replacements": [["x","y"],["1","2"]]}"#;
        let r = parse_rules(py).unwrap();
        assert_eq!(
            r[1],
            CleanupRule {
                pattern: "1".into(),
                replacement: "2".into(),
                enabled: true
            }
        );
        assert!(parse_rules("{}").is_err());
        assert!(parse_rules(r#"{"replacements": [["only"]]}"#).is_err());
        assert!(parse_rules("nope").is_err());
    }

    #[test]
    fn roundtrip() {
        let rules = vec![CleanupRule {
            pattern: r"\s+".into(),
            replacement: " ".into(),
            enabled: false,
        }];
        assert_eq!(parse_rules(&rules_to_json(&rules)).unwrap(), rules);
    }

    #[test]
    fn regex_errors() {
        assert!(pattern_error("a+").is_none());
        assert!(pattern_error("(").is_some());
    }

    #[test]
    fn load_save_files() {
        let path =
            std::env::temp_dir().join(format!("ocrrr-gui-rules-{}.json", std::process::id()));
        let mut d = CleanupDialog::default();
        let mut rules = vec![CleanupRule {
            pattern: "a".into(),
            replacement: "b".into(),
            enabled: true,
        }];
        d.save(&path, &rules);
        assert!(d.status.starts_with("Saved"));
        rules.clear();
        d.load(&path, &mut rules);
        assert_eq!(rules.len(), 1);
        d.load(&PathBuf::from("does/not/exist.json"), &mut rules);
        assert!(d.status.starts_with("Load error"));
        let _ = std::fs::remove_file(&path);
    }
}
