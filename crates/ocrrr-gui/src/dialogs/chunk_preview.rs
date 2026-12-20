//! Chunk preview: the source image with the chunk cut lines, and a target-height slider.

use std::path::PathBuf;
use std::sync::Arc;

use eframe::egui::{
    self, Color32, ColorImage, Context, Pos2, Rect, Stroke, TextureHandle, TextureOptions, Vec2,
};
use image::RgbImage;

use ocrrr_core::PipelineConfig;

use super::dialog_window;
use crate::safe::safe;
use crate::worker::Bg;

/// Preview images are shrunk to at most this wide, and cut into tiles this tall (texture limits).
const MAX_PREVIEW_WIDTH: u32 = 1100;
const TILE_HEIGHT: u32 = 1400;

struct Loaded {
    rgb: Arc<RgbImage>,
    scale: f32,
    preview_w: u32,
    tiles: Vec<ColorImage>,
}

struct Ranges {
    ranges: Vec<(u32, u32)>,
    /// The pipeline's own chunking was not available and plain steps were used.
    approximate: bool,
}

pub struct ChunkPreview {
    inputs: Vec<String>,
    index: usize,
    config: PipelineConfig,
    height: u32,
    loading: Option<Bg<Loaded>>,
    loaded: Option<Loaded>,
    textures: Vec<TextureHandle>,
    computing: Option<(u32, Bg<Ranges>)>,
    ranges: Vec<(u32, u32)>,
    ranges_height: Option<u32>,
    approximate: bool,
    error: Option<String>,
    zoom: f32,
}

/// Plain `step`-pixel chunks (the Python preview's rule), used when the pipeline cannot be asked.
pub fn fallback_ranges(height: u32, step: u32) -> Vec<(u32, u32)> {
    let step = step.max(1);
    let mut v = Vec::new();
    let mut y = 0;
    while y < height {
        let end = (y + step).min(height);
        v.push((y, end));
        y = end;
    }
    v
}

impl ChunkPreview {
    pub fn new(ctx: &Context, inputs: Vec<String>, start: usize, config: PipelineConfig) -> Self {
        let mut d = Self {
            height: config.target_chunk_height.clamp(200, 4000),
            inputs,
            index: start,
            config,
            loading: None,
            loaded: None,
            textures: Vec::new(),
            computing: None,
            ranges: Vec::new(),
            ranges_height: None,
            approximate: false,
            error: None,
            zoom: 1.0,
        };
        d.load(ctx);
        d
    }

    fn load(&mut self, ctx: &Context) {
        self.loaded = None;
        self.textures.clear();
        self.ranges.clear();
        self.ranges_height = None;
        self.computing = None;
        self.error = None;
        let Some(path) = self.inputs.get(self.index).map(PathBuf::from) else {
            self.error = Some("No image".into());
            return;
        };
        let flatten = self.config.flatten_to_white_background;
        self.loading = Some(Bg::spawn(ctx, move || load_image(&path, flatten)));
    }

    fn start_ranges(&mut self, ctx: &Context) {
        let Some(loaded) = &self.loaded else { return };
        let rgb = loaded.rgb.clone();
        let mut config = self.config.clone();
        config.target_chunk_height = self.height;
        let height = self.height;
        self.computing = Some((
            height,
            Bg::spawn(ctx, move || {
                let h = rgb.height();
                Ok(
                    match safe(|| ocrrr_core::chunking::chunk_ranges(&rgb, &config)) {
                        Some(r) => Ranges {
                            ranges: r,
                            approximate: false,
                        },
                        None => Ranges {
                            ranges: fallback_ranges(h, height),
                            approximate: true,
                        },
                    },
                )
            }),
        ));
    }

    /// Returns (open, Some(height)) when "Use this height" was pressed.
    pub fn show(&mut self, ctx: &Context) -> (bool, Option<u32>) {
        if let Some(bg) = &self.loading {
            if let Some(r) = bg.poll() {
                self.loading = None;
                match r {
                    Ok(l) => {
                        self.loaded = Some(l);
                        self.start_ranges(ctx);
                    }
                    Err(e) => self.error = Some(e),
                }
            }
        }
        if let Some((h, bg)) = &self.computing {
            if let Some(r) = bg.poll() {
                let h = *h;
                self.computing = None;
                match r {
                    Ok(r) => {
                        self.ranges = r.ranges;
                        self.approximate = r.approximate;
                        self.ranges_height = Some(h);
                    }
                    Err(e) => self.error = Some(e),
                }
            }
        }
        if let Some(l) = &mut self.loaded {
            if self.textures.is_empty() {
                for (i, tile) in l.tiles.drain(..).enumerate() {
                    self.textures.push(ctx.load_texture(
                        format!("chunk-preview-{i}"),
                        tile,
                        TextureOptions::LINEAR,
                    ));
                }
            }
        }

        let mut open = true;
        let mut apply = None;
        let mut close = false;
        let name = self
            .inputs
            .get(self.index)
            .map(|p| {
                std::path::Path::new(p)
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default()
            })
            .unwrap_or_default();
        let title = format!("Chunk Preview \u{2014} {name}");
        let mut reload = false;
        let mut changed_height = false;
        dialog_window(ctx, title, "ocrrr-chunk-preview", 680.0, 720.0)
            .open(&mut open)
            .show(ctx, |ui| {
                if self.inputs.len() > 1 {
                    ui.horizontal(|ui| {
                        ui.label("Image:");
                        egui::ComboBox::from_id_salt("chunk-preview-image")
                            .width((ui.available_width() - 8.0).max(120.0))
                            .selected_text(name.as_str())
                            .show_ui(ui, |ui| {
                                for (i, p) in self.inputs.iter().enumerate() {
                                    let n = std::path::Path::new(p)
                                        .file_name()
                                        .map(|n| n.to_string_lossy().into_owned())
                                        .unwrap_or_default();
                                    if ui.selectable_label(self.index == i, n).clicked()
                                        && self.index != i
                                    {
                                        self.index = i;
                                        reload = true;
                                    }
                                }
                            });
                    });
                }
                ui.horizontal_wrapped(|ui| {
                    ui.label("Chunk height:");
                    ui.spacing_mut().slider_width = 240.0;
                    let r = ui.add(
                        egui::Slider::new(&mut self.height, 200..=4000)
                            .suffix(" px")
                            .step_by(50.0),
                    );
                    changed_height |= r.changed();
                    if ui
                        .button("Use this height")
                        .on_hover_text("Set the target chunk height in the settings")
                        .clicked()
                    {
                        apply = Some(self.height);
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    ui.label("Zoom:");
                    ui.spacing_mut().slider_width = 160.0;
                    ui.add(egui::Slider::new(&mut self.zoom, 0.25..=2.0).fixed_decimals(2));
                    if let Some(l) = &self.loaded {
                        ui.weak(format!("{}x{} px", l.rgb.width(), l.rgb.height()));
                    }
                    if !self.ranges.is_empty() {
                        ui.weak(format!("{} chunk(s)", self.ranges.len()));
                    }
                    if self.computing.is_some() || self.loading.is_some() {
                        ui.spinner();
                    }
                });
                if self.approximate {
                    ui.colored_label(
                        ui.visuals().warn_fg_color,
                        "Approximate: plain fixed-height cuts (smart line chunking unavailable).",
                    );
                }
                if let Some(e) = &self.error {
                    ui.colored_label(ui.visuals().error_fg_color, e.as_str());
                }
                if ui.button("Close").clicked() {
                    close = true;
                }
                ui.separator();
                self.image_ui(ui);
            });
        if reload {
            self.load(ctx);
        }
        // recompute cut lines once the slider settles
        let dragging = ctx.input(|i| i.pointer.any_down());
        if self.loaded.is_some()
            && self.computing.is_none()
            && !dragging
            && self.ranges_height != Some(self.height)
            && self.error.is_none()
        {
            self.start_ranges(ctx);
        }
        let _ = changed_height;
        (open && !close, apply)
    }

    fn image_ui(&self, ui: &mut egui::Ui) {
        let Some(l) = &self.loaded else {
            if self.loading.is_some() {
                ui.label("Loading image...");
            }
            return;
        };
        egui::ScrollArea::both()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let avail = (ui.available_width() - 12.0).max(100.0);
                let disp_w = avail * self.zoom;
                let k = disp_w / l.preview_w as f32; // display px per preview px
                let to_display = k * l.scale; // display px per source px
                let origin = ui.cursor().min;
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                for tex in &self.textures {
                    let size = tex.resolution_vec2() * k;
                    ui.add(egui::Image::new((tex.id(), size)));
                }
                let total_h = l.rgb.height() as f32 * to_display;
                let painter = ui.painter();
                let red = Color32::from_rgb(230, 30, 30);
                let band = Color32::from_rgba_unmultiplied(255, 140, 0, 60);
                for (i, (y0, y1)) in self.ranges.iter().enumerate() {
                    let (ty0, ty1) = (
                        origin.y + *y0 as f32 * to_display,
                        origin.y + *y1 as f32 * to_display,
                    );
                    if i > 0 {
                        painter.line_segment(
                            [Pos2::new(origin.x, ty0), Pos2::new(origin.x + disp_w, ty0)],
                            Stroke::new(2.0, red),
                        );
                    }
                    if i + 1 < self.ranges.len() {
                        let next_y0 = self.ranges[i + 1].0;
                        if next_y0 < *y1 {
                            // overlap with the next chunk
                            let r = Rect::from_min_max(
                                Pos2::new(origin.x, origin.y + next_y0 as f32 * to_display),
                                Pos2::new(origin.x + disp_w, ty1),
                            );
                            painter.rect_filled(r, 0.0, band);
                        }
                    }
                    painter.text(
                        Pos2::new(origin.x + 4.0, ty0 + 2.0),
                        egui::Align2::LEFT_TOP,
                        format!("#{}", i + 1),
                        egui::FontId::proportional(12.0),
                        red,
                    );
                }
                let _ = total_h;
            });
    }
}

fn load_image(path: &std::path::Path, flatten: bool) -> Result<Loaded, String> {
    let img = image::open(path).map_err(|e| format!("Could not open {}: {e}", path.display()))?;
    let rgb: RgbImage = if flatten {
        safe(|| ocrrr_core::chunking::flatten_to_white(&img)).unwrap_or_else(|| img.to_rgb8())
    } else {
        img.to_rgb8()
    };
    let (w, h) = rgb.dimensions();
    let (preview, scale) = if w > MAX_PREVIEW_WIDTH {
        let nh = ((h as f64) * (MAX_PREVIEW_WIDTH as f64) / (w as f64))
            .round()
            .max(1.0) as u32;
        let resized = image::imageops::resize(
            &rgb,
            MAX_PREVIEW_WIDTH,
            nh,
            image::imageops::FilterType::Triangle,
        );
        (resized, w as f32 / MAX_PREVIEW_WIDTH as f32)
    } else {
        (rgb.clone(), 1.0)
    };
    Ok(Loaded {
        rgb: Arc::new(rgb),
        scale,
        preview_w: preview.width(),
        tiles: tiles_of(&preview),
    })
}

/// Cut an image into stacked `ColorImage` tiles of at most [`TILE_HEIGHT`] rows.
pub fn tiles_of(img: &RgbImage) -> Vec<ColorImage> {
    let (w, h) = img.dimensions();
    let mut tiles = Vec::new();
    let mut y = 0;
    while y < h {
        let th = TILE_HEIGHT.min(h - y);
        let start = (y as usize) * (w as usize) * 3;
        let end = start + (th as usize) * (w as usize) * 3;
        tiles.push(ColorImage::from_rgb(
            [w as usize, th as usize],
            &img.as_raw()[start..end],
        ));
        y += th;
    }
    tiles
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fallback_steps() {
        assert_eq!(
            fallback_ranges(250, 100),
            vec![(0, 100), (100, 200), (200, 250)]
        );
        assert!(fallback_ranges(0, 100).is_empty());
        assert_eq!(fallback_ranges(10, 0).len(), 10);
    }

    #[test]
    fn tiles_cover_the_image() {
        let img = RgbImage::from_pixel(10, 3000, image::Rgb([1, 2, 3]));
        let tiles = tiles_of(&img);
        assert_eq!(tiles.len(), 3);
        let total: usize = tiles.iter().map(|t| t.resolution()[1]).sum();
        assert_eq!(total, 3000);
        assert!(tiles
            .iter()
            .all(|t| t.resolution()[0] == 10 && t.resolution()[1] <= TILE_HEIGHT as usize));
    }

    #[test]
    fn loads_and_renders() {
        let dir = std::env::temp_dir().join(format!("ocrrr-gui-chunk-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("tall.png");
        RgbImage::from_pixel(1500, 2600, image::Rgb([255, 255, 255]))
            .save(&path)
            .unwrap();
        let l = load_image(&path, false).unwrap();
        assert_eq!(l.preview_w, MAX_PREVIEW_WIDTH);
        assert!(l.scale > 1.3 && l.scale < 1.4);
        assert!(l.tiles.len() >= 2);
        assert!(load_image(&dir.join("missing.png"), false).is_err());

        let ctx = Context::default();
        let mut d = ChunkPreview::new(
            &ctx,
            vec![path.to_string_lossy().into_owned()],
            0,
            PipelineConfig::default(),
        );
        let mut apply = None;
        // pump frames until the image loaded and ranges were computed
        for _ in 0..400 {
            crate::testutil::frame(&ctx, |ui| {
                let (_o, a) = d.show(ui.ctx());
                if a.is_some() {
                    apply = a;
                }
            });
            if d.ranges_height.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(d.loaded.is_some());
        assert!(
            !d.ranges.is_empty(),
            "chunk ranges computed (fallback when the pipeline is unavailable)"
        );
        assert_eq!(d.ranges.last().unwrap().1, 2600);
        let _ = std::fs::remove_dir_all(&dir);
        let _ = apply;
    }
}
