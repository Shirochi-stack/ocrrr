//! Browse `OCR Results`, preview a result, search in it and across all files.

use std::collections::HashMap;
use std::path::PathBuf;

use eframe::egui::{self, text::LayoutJob, Align, Color32, Context, FontId, TextFormat};

use super::{dialog_window, is_narrow};
use crate::platform;
use crate::util::{self, find_matches, html_to_text, strip_tags};

type Job = (String, PathBuf, Vec<PathBuf>);

pub struct ResultsDialog {
    output_dir: PathBuf,
    jobs: Vec<Job>,
    selected: Option<PathBuf>,
    /// Path of a selected job folder (for "Open Folder").
    selected_job_dir: Option<PathBuf>,
    cache: HashMap<PathBuf, String>,
    paragraphs: Vec<String>,
    search: String,
    /// The term currently highlighted (set by Find / Scan).
    active_term: String,
    par_matches: Vec<Vec<(usize, usize)>>,
    /// (paragraph, match within paragraph) of every hit, in order.
    hits: Vec<(usize, usize)>,
    hit_index: Option<usize>,
    scroll_to: Option<usize>,
    scan_hits: Option<Vec<(String, PathBuf)>>,
    status: String,
}

impl ResultsDialog {
    pub fn new(output_dir: PathBuf) -> Self {
        let mut d = Self {
            output_dir,
            jobs: Vec::new(),
            selected: None,
            selected_job_dir: None,
            cache: HashMap::new(),
            paragraphs: Vec::new(),
            search: String::new(),
            active_term: String::new(),
            par_matches: Vec::new(),
            hits: Vec::new(),
            hit_index: None,
            scroll_to: None,
            scan_hits: None,
            status: String::new(),
        };
        d.refresh();
        d
    }

    /// Open with a file already previewed (screenshots, tests).
    pub fn select_first(&mut self) {
        if let Some(file) = self.jobs.first().and_then(|j| j.2.first()).cloned() {
            self.select(file);
        }
    }

    pub fn refresh(&mut self) {
        self.cache.clear();
        self.jobs = util::list_jobs(&self.output_dir);
    }

    fn content(&mut self, path: &PathBuf) -> String {
        if let Some(c) = self.cache.get(path) {
            return c.clone();
        }
        let text =
            std::fs::read_to_string(path).unwrap_or_else(|_| "(Could not read file)".to_string());
        self.cache.insert(path.clone(), text.clone());
        text
    }

    fn is_html(path: &std::path::Path) -> bool {
        matches!(
            path.extension()
                .and_then(|e| e.to_str())
                .map(|e| e.to_ascii_lowercase())
                .as_deref(),
            Some("html") | Some("htm")
        )
    }

    fn select(&mut self, path: PathBuf) {
        let raw = self.content(&path);
        let text = if Self::is_html(&path) {
            html_to_text(&raw)
        } else {
            raw
        };
        self.paragraphs = text.split("\n\n").map(|s| s.to_string()).collect();
        self.selected_job_dir = path.parent().map(|p| p.to_path_buf());
        self.selected = Some(path);
        self.recompute_matches();
    }

    fn recompute_matches(&mut self) {
        self.par_matches = self
            .paragraphs
            .iter()
            .map(|p| find_matches(p, &self.active_term))
            .collect();
        self.hits = self
            .par_matches
            .iter()
            .enumerate()
            .flat_map(|(pi, ms)| (0..ms.len()).map(move |mi| (pi, mi)))
            .collect();
        self.hit_index = None;
    }

    fn find_next(&mut self) {
        let term = self.search.trim().to_string();
        if term.is_empty() {
            return;
        }
        if term != self.active_term {
            self.active_term = term;
            self.recompute_matches();
        }
        if self.hits.is_empty() {
            self.status = format!("\"{}\" not found in this file.", self.active_term);
            return;
        }
        let next = match self.hit_index {
            Some(i) => (i + 1) % self.hits.len(),
            None => 0,
        };
        self.hit_index = Some(next);
        self.scroll_to = Some(self.hits[next].0);
        self.status = format!("Match {} of {}", next + 1, self.hits.len());
    }

    fn scan_all(&mut self) {
        let term = self.search.trim().to_string();
        if term.is_empty() {
            return;
        }
        self.active_term = term.clone();
        let jobs = self.jobs.clone();
        let mut hits = Vec::new();
        for (name, _dir, files) in &jobs {
            for f in files {
                let raw = self.content(f);
                let text = if Self::is_html(f) {
                    strip_tags(&raw)
                } else {
                    raw
                };
                if !find_matches(&text, &term).is_empty() {
                    let fname = f
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    hits.push((format!("{name}/{fname}"), f.clone()));
                }
            }
        }
        self.status = if hits.is_empty() {
            format!("No files contain \"{term}\".")
        } else {
            format!("{} file(s) contain \"{term}\":", hits.len())
        };
        self.scan_hits = Some(hits);
        if let Some(sel) = self.selected.clone() {
            self.select(sel);
        } else {
            self.recompute_matches();
        }
    }

    fn tree_ui(&mut self, ui: &mut egui::Ui) {
        if self.jobs.is_empty() {
            ui.label("(No results found)");
            ui.weak(format!(
                "Looked in {}",
                self.output_dir
                    .join(ocrrr_core::config::RESULTS_DIR_NAME)
                    .display()
            ));
            return;
        }
        let jobs = self.jobs.clone();
        for (name, dir, files) in &jobs {
            let open_default = jobs.len() == 1 || self.selected_job_dir.as_ref() == Some(dir);
            egui::CollapsingHeader::new(name.as_str())
                .id_salt(("job", name))
                .default_open(open_default)
                .show(ui, |ui| {
                    for f in files {
                        let stem = f
                            .file_stem()
                            .map(|s| s.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        let ext = f
                            .extension()
                            .map(|s| s.to_string_lossy().to_lowercase())
                            .unwrap_or_default();
                        let label = if ext == "html" {
                            stem
                        } else {
                            format!("{stem}.{ext}")
                        };
                        if ui
                            .selectable_label(self.selected.as_ref() == Some(f), label)
                            .clicked()
                        {
                            self.select(f.clone());
                        }
                    }
                });
        }
    }

    fn preview_ui(&mut self, ui: &mut egui::Ui) {
        if self.selected.is_none() {
            ui.weak("Select a file to preview it.");
            return;
        }
        let term_len = self.active_term.chars().count();
        let hit = self.hit_index.map(|i| self.hits[i]);
        let font = FontId::proportional(14.0);
        let text_color = ui.visuals().text_color();
        egui::ScrollArea::vertical()
            .id_salt("results-preview")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for (pi, par) in self.paragraphs.iter().enumerate() {
                    let matches = &self.par_matches.get(pi).cloned().unwrap_or_default();
                    let resp = if matches.is_empty() || term_len == 0 {
                        ui.add(egui::Label::new(par.as_str()).selectable(true))
                    } else {
                        let mut job = LayoutJob::default();
                        job.wrap.max_width = ui.available_width();
                        let mut pos = 0;
                        for (mi, (s, e)) in matches.iter().enumerate() {
                            if *s > pos {
                                job.append(
                                    &par[pos..*s],
                                    0.0,
                                    TextFormat::simple(font.clone(), text_color),
                                );
                            }
                            let current = hit == Some((pi, mi));
                            let bg = if current {
                                Color32::from_rgb(255, 165, 0)
                            } else {
                                Color32::from_rgb(255, 235, 120)
                            };
                            job.append(
                                &par[*s..*e],
                                0.0,
                                TextFormat {
                                    font_id: font.clone(),
                                    color: Color32::BLACK,
                                    background: bg,
                                    ..Default::default()
                                },
                            );
                            pos = *e;
                        }
                        if pos < par.len() {
                            job.append(
                                &par[pos..],
                                0.0,
                                TextFormat::simple(font.clone(), text_color),
                            );
                        }
                        ui.add(egui::Label::new(job).selectable(true))
                    };
                    if self.scroll_to == Some(pi) {
                        ui.scroll_to_rect(resp.rect, Some(Align::Center));
                    }
                    ui.add_space(6.0);
                }
            });
        self.scroll_to = None;
    }

    pub fn show(&mut self, ctx: &Context) -> bool {
        let mut open = true;
        let mut close = false;
        dialog_window(ctx, "OCR Results Browser", "ocrrr-results", 880.0, 580.0)
            .open(&mut open)
            .show(ctx, |ui| {
                // bottom bar first so it keeps its space
                egui::Panel::bottom("results-bottom")
                    .show_separator_line(false)
                    .show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            let r = ui.add(
                                egui::TextEdit::singleline(&mut self.search)
                                    .hint_text("Search in preview...")
                                    .desired_width(220.0),
                            );
                            if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                self.find_next();
                                r.request_focus();
                            }
                            if ui.button("Find").clicked() {
                                self.find_next();
                            }
                            if ui.button("Scan All").clicked() {
                                self.scan_all();
                            }
                            if ui
                                .add_enabled(
                                    self.selected.is_some(),
                                    egui::Button::new("Open File"),
                                )
                                .clicked()
                            {
                                if let Some(p) = &self.selected {
                                    if let Err(e) = platform::open_path(p) {
                                        self.status = e;
                                    }
                                }
                            }
                            if ui
                                .add_enabled(
                                    self.selected_job_dir.is_some(),
                                    egui::Button::new("Open Folder"),
                                )
                                .clicked()
                            {
                                if let Some(p) = &self.selected_job_dir {
                                    if let Err(e) = platform::open_path(p) {
                                        self.status = e;
                                    }
                                }
                            }
                            if ui.button("Refresh").clicked() {
                                self.refresh();
                                if let Some(sel) = self.selected.clone() {
                                    self.select(sel);
                                }
                            }
                            if ui.button("Close").clicked() {
                                close = true;
                            }
                        });
                        if !self.status.is_empty() {
                            ui.weak(self.status.as_str());
                        }
                        if let Some(hits) = self.scan_hits.clone() {
                            egui::ScrollArea::vertical()
                                .id_salt("scan-hits")
                                .max_height(90.0)
                                .show(ui, |ui| {
                                    for (label, path) in hits {
                                        if ui.link(label).clicked() {
                                            self.select(path);
                                        }
                                    }
                                });
                        }
                    });
                if is_narrow(ui) {
                    egui::CollapsingHeader::new("Jobs / Files")
                        .default_open(self.selected.is_none())
                        .show(ui, |ui| {
                            egui::ScrollArea::vertical()
                                .id_salt("results-tree")
                                .max_height(160.0)
                                .show(ui, |ui| self.tree_ui(ui));
                        });
                    ui.separator();
                    self.preview_ui(ui);
                } else {
                    egui::Panel::left("results-tree-panel")
                        .resizable(true)
                        .default_size(230.0)
                        .show(ui, |ui| {
                            ui.strong("Jobs / Files:");
                            egui::ScrollArea::vertical()
                                .id_salt("results-tree")
                                .auto_shrink([false, false])
                                .show(ui, |ui| self.tree_ui(ui));
                        });
                    egui::CentralPanel::default_margins().show(ui, |ui| {
                        ui.strong("Preview:");
                        self.preview_ui(ui);
                    });
                }
            });
        open && !close
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_results() -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "ocrrr-gui-resdlg-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let job = dir.join("OCR Results").join("Job A");
        std::fs::create_dir_all(&job).unwrap();
        std::fs::write(
            job.join("001.html"),
            "<html><body><p>Hello World</p><p>second hello</p></body></html>",
        )
        .unwrap();
        std::fs::write(
            job.join("002.html"),
            "<html><body><p>nothing here</p></body></html>",
        )
        .unwrap();
        dir
    }

    #[test]
    fn find_and_scan() {
        let dir = make_results();
        let mut d = ResultsDialog::new(dir.clone());
        assert_eq!(d.jobs.len(), 1);
        d.select_first();
        assert_eq!(d.paragraphs, vec!["Hello World", "second hello"]);
        d.search = "hello".into();
        d.find_next();
        assert_eq!(d.hits.len(), 2);
        assert_eq!(d.hit_index, Some(0));
        d.find_next();
        assert_eq!(d.hit_index, Some(1));
        d.find_next();
        assert_eq!(d.hit_index, Some(0));
        d.scan_all();
        let hits = d.scan_hits.clone().unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].0, "Job A/001.html");
        d.search = "zzz".into();
        d.scan_all();
        assert!(d.scan_hits.clone().unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn renders_without_panicking() {
        let dir = make_results();
        let mut d = ResultsDialog::new(dir.clone());
        d.select_first();
        d.search = "world".into();
        d.find_next();
        let ctx = Context::default();
        for _ in 0..3 {
            crate::testutil::frame(&ctx, |ui| {
                d.show(ui.ctx());
            });
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
