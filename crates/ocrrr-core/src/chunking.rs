//! Line-boundary-aware image splitting with overlap fallback (port of `_smart_chunk_ranges`,
//! `_find_smart_cut_points`, `_overlap_chunk_ranges`, `split_image`, `should_split`,
//! `_flatten_to_white`, `_has_meaningful_ocr_foreground`).

use image::{DynamicImage, RgbImage};

use crate::config::PipelineConfig;

/// PIL's `convert("L")`: `(R*19595 + G*38470 + B*7471 + 0x8000) >> 16`.
fn luma(p: &image::Rgb<u8>) -> u8 {
    let [r, g, b] = p.0;
    ((r as u32 * 19595 + g as u32 * 38470 + b as u32 * 7471 + 0x8000) >> 16) as u8
}

fn histogram(image: &RgbImage) -> [u64; 256] {
    let mut h = [0u64; 256];
    for p in image.pixels() {
        h[luma(p) as usize] += 1;
    }
    h
}

/// `_percentile_from_histogram`.
fn percentile_from_histogram(histogram: &[u64; 256], percentile: f64) -> f64 {
    let total: u64 = histogram.iter().sum();
    if total == 0 {
        return 0.0;
    }
    let target = total as f64 * percentile;
    let mut seen = 0u64;
    for (value, count) in histogram.iter().enumerate() {
        seen += count;
        if seen as f64 >= target {
            return value as f64;
        }
    }
    255.0
}

/// `_foreground_classifier`: `(threshold, dark_is_foreground)`, or `None` when the contrast is
/// too low.
fn foreground_classifier(
    histogram: &[u64; 256],
    low: Option<f64>,
    high: Option<f64>,
) -> Option<(f64, bool)> {
    let low = low.unwrap_or_else(|| percentile_from_histogram(histogram, 0.05));
    let high = high.unwrap_or_else(|| percentile_from_histogram(histogram, 0.95));
    let med = percentile_from_histogram(histogram, 0.50);
    let contrast = high - low;
    if contrast < 18.0 {
        return None;
    }
    if med >= 128.0 {
        let threshold = (low + (contrast * 0.35).max(25.0)).min(245.0);
        Some((threshold, true))
    } else {
        let threshold = (high - (contrast * 0.35).max(25.0)).max(10.0);
        Some((threshold, false))
    }
}

/// Likely foreground (text) pixels per row: dark pixels on a light background, bright pixels on
/// a dark one. A low-contrast image counts as all foreground.
pub fn row_foreground_counts(image: &RgbImage) -> Vec<u32> {
    let (w, h) = image.dimensions();
    let hist = histogram(image);
    let Some((threshold, dark_is_fg)) = foreground_classifier(&hist, None, None) else {
        return vec![w; h as usize];
    };
    (0..h)
        .map(|y| {
            (0..w)
                .filter(|&x| {
                    let v = luma(image.get_pixel(x, y)) as f64;
                    if dark_is_fg {
                        v <= threshold
                    } else {
                        v >= threshold
                    }
                })
                .count() as u32
        })
        .collect()
}

/// `_likely_ocr_foreground_pixels` (without the alpha shortcut: images are flattened first).
fn likely_ocr_foreground_pixels(image: &RgbImage) -> u64 {
    let hist = histogram(image);
    let mut classifier = foreground_classifier(&hist, None, None);
    if classifier.is_none() {
        let observed_low = hist.iter().position(|&c| c > 0).unwrap_or(0) as f64;
        let observed_high = (0..256usize).rev().find(|&v| hist[v] > 0).unwrap_or(255) as f64;
        classifier = foreground_classifier(&hist, Some(observed_low), Some(observed_high));
    }
    let Some((threshold, dark_is_fg)) = classifier else {
        return 0;
    };
    image
        .pixels()
        .filter(|p| {
            let v = luma(p) as f64;
            if dark_is_fg {
                v <= threshold
            } else {
                v >= threshold
            }
        })
        .count() as u64
}

/// True when a chunk has enough foreground to be worth OCRing.
pub fn has_meaningful_foreground(image: &RgbImage, config: &PipelineConfig) -> bool {
    let (w, h) = image.dimensions();
    if w == 0 || h == 0 {
        return false;
    }
    let fg = likely_ocr_foreground_pixels(image);
    let required = (config.min_ocr_foreground_pixels as u64)
        .max((w as f64 * h as f64 * config.min_ocr_foreground_ratio as f64) as u64);
    fg >= required
}

/// Transparent images composited onto white (the Python `_flatten_to_white`); anything else is
/// just converted to RGB.
pub fn flatten_to_white(image: &DynamicImage) -> RgbImage {
    if !image.color().has_alpha() {
        return image.to_rgb8();
    }
    let rgba = image.to_rgba8();
    let mut out = RgbImage::new(rgba.width(), rgba.height());
    for (x, y, p) in rgba.enumerate_pixels() {
        let a = p[3] as u32;
        let blend = |c: u8| ((c as u32 * a + 255 * (255 - a) + 127) / 255) as u8;
        out.put_pixel(x, y, image::Rgb([blend(p[0]), blend(p[1]), blend(p[2])]));
    }
    out
}

/// `_find_smart_cut_points`.
fn find_smart_cut_points(
    counts: &[u32],
    width: u32,
    total_height: u32,
    c: &PipelineConfig,
) -> Vec<u32> {
    let max_fg = (width as f64 * c.max_foreground_ratio as f64) as i64;
    let max_fg = max_fg.max(0) as u32;
    let total = total_height as usize;
    let counts = &counts[..counts.len().min(total)];

    let mut candidates: Vec<u32> = Vec::new();
    let mut in_gap = false;
    let mut gap_start = 0u32;
    for (y, &fg) in counts.iter().enumerate() {
        let y = y as u32;
        if fg <= max_fg {
            if !in_gap {
                in_gap = true;
                gap_start = y;
            }
        } else if in_gap {
            if y - gap_start >= c.min_gap_rows {
                candidates.push((gap_start + y) / 2);
            }
            in_gap = false;
        }
    }
    if in_gap && total_height.saturating_sub(gap_start) >= c.min_gap_rows {
        candidates.push((gap_start + total_height) / 2);
    }

    let pad = c.cut_padding_rows as usize;
    let mut cuts: Vec<u32> = Vec::new();
    let mut last = 0u32;
    while last + c.target_chunk_height < total_height {
        let target = last + c.target_chunk_height;
        let min_next = last + c.min_chunk_height;
        let best = candidates
            .iter()
            .copied()
            .filter(|&cand| cand > min_next)
            .min_by_key(|&cand| {
                let lo = (cand as usize).saturating_sub(pad);
                let hi = (cand as usize + pad + 1).min(total);
                let window = if lo < hi {
                    counts.get(lo..hi.min(counts.len())).unwrap_or(&[])
                } else {
                    &[]
                };
                let mx = window.iter().copied().max().unwrap_or(width);
                (cand.abs_diff(target), mx)
            });
        let Some(best) = best else { break };
        if best >= total_height {
            break;
        }
        cuts.push(best);
        last = best;
    }

    for &cut in &cuts {
        let start = (cut as usize).saturating_sub(pad);
        let end = (cut as usize + pad + 1).min(total);
        if start < end
            && counts
                .get(start..end.min(counts.len()))
                .unwrap_or(&[])
                .iter()
                .any(|&n| n > max_fg)
        {
            return Vec::new();
        }
    }
    cuts
}

/// `_smart_chunk_ranges`: ranges cut on clean gaps, or empty when no reliable cuts exist.
pub fn smart_chunk_ranges(image: &RgbImage, config: &PipelineConfig) -> Vec<(u32, u32)> {
    let (w, h) = image.dimensions();
    if h <= config.target_chunk_height {
        return vec![(0, h)];
    }
    let counts = row_foreground_counts(image);
    let cuts = find_smart_cut_points(&counts, w, h, config);
    if cuts.is_empty() {
        return Vec::new();
    }
    let mut starts = vec![0u32];
    starts.extend(&cuts);
    let mut ends = cuts.clone();
    ends.push(h);
    let ranges: Vec<(u32, u32)> = starts.into_iter().zip(ends).collect();
    let max_reasonable =
        (config.target_chunk_height * 2).max(config.target_chunk_height + config.min_chunk_height);
    if ranges.iter().any(|&(a, b)| b - a > max_reasonable) {
        return Vec::new();
    }
    ranges
}

/// `_overlap_chunk_ranges`: fixed-height chunks overlapping by `overlap_percent` (80 px floor).
pub fn overlap_chunk_ranges(total_height: u32, config: &PipelineConfig) -> Vec<(u32, u32)> {
    let target = config.target_chunk_height.max(1);
    let overlap = ((target as f64 * (config.overlap_percent as f64 / 100.0)) as u32)
        .max(config.min_overlap_pixels);
    let overlap = overlap.min(target - 1);
    let mut ranges = Vec::new();
    let mut start = 0u32;
    while start < total_height {
        let end = total_height.min(start + target);
        ranges.push((start, end));
        if end >= total_height {
            break;
        }
        let mut next = end - overlap;
        if next <= start {
            next = end;
        }
        start = next;
    }
    ranges
}

/// Chunk row ranges (y0, y1) for an image: smart line-boundary chunks when enabled and
/// reliable, otherwise overlapped fixed-height chunks.
pub fn chunk_ranges(image: &RgbImage, config: &PipelineConfig) -> Vec<(u32, u32)> {
    if config.smart_line_chunking {
        let r = smart_chunk_ranges(image, config);
        if !r.is_empty() {
            return r;
        }
    }
    overlap_chunk_ranges(image.height(), config)
}

/// `should_split`: taller than the minimum chunk height, or a file over the size cap.
pub fn should_split(height: u32, file_size: u64, config: &PipelineConfig) -> bool {
    height > config.min_chunk_height || file_size > config.max_chunk_bytes
}

/// One piece of an image sent to OCR.
#[derive(Debug, Clone)]
pub struct Chunk {
    /// 1-based position among the ranges (blank chunks leave gaps, as in the Python names).
    pub index: usize,
    /// File stem, e.g. `chunk_0001` or `chunk_0001_sub00`.
    pub name: String,
    pub y0: u32,
    pub y1: u32,
    pub image: RgbImage,
}

impl Chunk {
    pub fn file_name(&self) -> String {
        format!("{}.png", self.name)
    }
}

pub fn chunk_name(index: usize) -> String {
    format!("chunk_{index:04}")
}

/// `split_image` in memory: crop every range, dropping chunks with no meaningful foreground.
/// Returns the chunks and how many blank ones were skipped.
pub fn split_image(image: &RgbImage, config: &PipelineConfig) -> (Vec<Chunk>, usize) {
    let ranges = chunk_ranges(image, config);
    let w = image.width();
    let mut chunks = Vec::new();
    let mut skipped = 0;
    for (i, (y0, y1)) in ranges.into_iter().enumerate() {
        let crop = image::imageops::crop_imm(image, 0, y0, w, y1 - y0).to_image();
        if !has_meaningful_foreground(&crop, config) {
            skipped += 1;
            continue;
        }
        chunks.push(Chunk {
            index: i + 1,
            name: chunk_name(i + 1),
            y0,
            y1,
            image: crop,
        });
    }
    (chunks, skipped)
}

/// PNG-encode an image.
pub fn encode_png(image: &RgbImage) -> Vec<u8> {
    let mut buf = std::io::Cursor::new(Vec::new());
    image
        .write_to(&mut buf, image::ImageFormat::Png)
        .expect("encoding PNG into memory cannot fail");
    buf.into_inner()
}

/// The `max_chunk_bytes` guard: a chunk whose PNG is larger than `max_bytes` is halved
/// (recursively, down to 16 rows) until every piece fits. Returns `(chunk, png)` pairs.
pub fn fit_to_byte_limit(chunk: Chunk, max_bytes: u64) -> Vec<(Chunk, Vec<u8>)> {
    let png = encode_png(&chunk.image);
    if png.len() as u64 <= max_bytes || chunk.image.height() < 32 {
        return vec![(chunk, png)];
    }
    let h = chunk.image.height();
    let half = h / 2;
    let w = chunk.image.width();
    let mut out = Vec::new();
    for (i, (a, b)) in [(0, half), (half, h)].into_iter().enumerate() {
        let crop = image::imageops::crop_imm(&chunk.image, 0, a, w, b - a).to_image();
        let part = Chunk {
            index: chunk.index,
            name: format!("{}_part{}", chunk.name, i),
            y0: chunk.y0 + a,
            y1: chunk.y0 + b,
            image: crop,
        };
        out.extend(fit_to_byte_limit(part, max_bytes));
    }
    out
}

/// `_rechunk_truncated`: the row ranges (relative to the chunk) of 2-3 smaller sub-chunks.
pub fn rechunk_ranges(height: u32, config: &PipelineConfig) -> Vec<(u32, u32)> {
    let count = if height > config.target_chunk_height {
        3
    } else {
        2
    };
    let sub = height / count;
    (0..count)
        .map(|i| {
            let a = i * sub;
            let b = if i == count - 1 {
                height
            } else {
                (i + 1) * sub
            };
            (a, b)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    /// White page with black text-like bars; `bars` are (y0, y1) row spans.
    fn page(w: u32, h: u32, bars: &[(u32, u32)]) -> RgbImage {
        let mut img = RgbImage::from_pixel(w, h, Rgb([255, 255, 255]));
        for &(a, b) in bars {
            for y in a..b.min(h) {
                for x in 20..w - 20 {
                    img.put_pixel(x, y, Rgb([0, 0, 0]));
                }
            }
        }
        img
    }

    fn lines(h: u32, pitch: u32) -> Vec<(u32, u32)> {
        (0..h / pitch)
            .map(|i| (i * pitch + 10, i * pitch + 30))
            .collect()
    }

    #[test]
    fn short_image_single_range() {
        let cfg = PipelineConfig::default();
        let img = page(300, 1000, &lines(1000, 50));
        assert_eq!(chunk_ranges(&img, &cfg), vec![(0, 1000)]);
    }

    #[test]
    fn smart_cuts_land_in_gaps() {
        let cfg = PipelineConfig::default();
        let img = page(300, 3000, &lines(3000, 50));
        let ranges = chunk_ranges(&img, &cfg);
        assert!(ranges.len() >= 2, "{ranges:?}");
        assert_eq!(ranges[0].0, 0);
        assert_eq!(ranges.last().unwrap().1, 3000);
        let counts = row_foreground_counts(&img);
        for w in ranges.windows(2) {
            assert_eq!(w[0].1, w[1].0, "contiguous, no overlap");
            let cut = w[0].1 as usize;
            assert_eq!(counts[cut], 0, "cut at {cut} crosses ink");
        }
        // target is 1200: no chunk absurdly large
        assert!(ranges.iter().all(|&(a, b)| b - a <= 2400));
    }

    #[test]
    fn solid_ink_falls_back_to_overlap() {
        let cfg = PipelineConfig::default();
        // one giant ink block: no gaps at all
        let img = page(300, 3000, &[(0, 3000)]);
        let ranges = chunk_ranges(&img, &cfg);
        assert_eq!(ranges[0], (0, 1200));
        assert_eq!(ranges.last().unwrap().1, 3000);
        // overlap = max(3% of 1200 = 36, 80) = 80
        assert_eq!(ranges[1].0, 1200 - 80);
    }

    #[test]
    fn overlap_ranges_cover_everything() {
        let cfg = PipelineConfig::default();
        let r = overlap_chunk_ranges(5000, &cfg);
        assert_eq!(r.first().unwrap().0, 0);
        assert_eq!(r.last().unwrap().1, 5000);
        for w in r.windows(2) {
            assert!(w[1].0 < w[0].1);
        }
        assert_eq!(overlap_chunk_ranges(900, &cfg), vec![(0, 900)]);
    }

    #[test]
    fn smart_disabled_uses_overlap() {
        let cfg = PipelineConfig {
            smart_line_chunking: false,
            ..PipelineConfig::default()
        };
        let img = page(300, 3000, &lines(3000, 50));
        let r = chunk_ranges(&img, &cfg);
        assert_eq!(r[0], (0, 1200));
        assert!(r[1].0 < 1200);
    }

    #[test]
    fn blank_chunks_are_skipped_and_numbering_keeps_gaps() {
        let cfg = PipelineConfig {
            smart_line_chunking: false,
            ..PipelineConfig::default()
        };
        // text only in the first 200 rows and the last 200 rows
        let img = page(300, 3600, &[(10, 30), (3500, 3520)]);
        let (chunks, skipped) = split_image(&img, &cfg);
        assert!(skipped >= 1);
        assert_eq!(chunks.first().unwrap().index, 1);
        assert!(chunks.last().unwrap().index > chunks.len());
    }

    #[test]
    fn meaningful_foreground() {
        let cfg = PipelineConfig::default();
        assert!(!has_meaningful_foreground(
            &RgbImage::from_pixel(100, 100, Rgb([255, 255, 255])),
            &cfg
        ));
        assert!(!has_meaningful_foreground(
            &RgbImage::from_pixel(100, 100, Rgb([20, 20, 20])),
            &cfg
        ));
        assert!(has_meaningful_foreground(
            &page(200, 200, &[(50, 70)]),
            &cfg
        ));
        // light text on dark background counts too
        let mut dark = RgbImage::from_pixel(200, 200, Rgb([10, 10, 10]));
        for y in 50..70 {
            for x in 20..180 {
                dark.put_pixel(x, y, Rgb([240, 240, 240]));
            }
        }
        assert!(has_meaningful_foreground(&dark, &cfg));
    }

    #[test]
    fn classifier_matches_python() {
        let mut hist = [0u64; 256];
        hist[0] = 50;
        hist[255] = 950;
        // low=0 (5%), high=255, med=255 -> dark foreground, threshold = min(245, 0 + max(25, 89.25))
        let (t, dark) = foreground_classifier(&hist, None, None).unwrap();
        assert!(dark);
        assert!((t - 89.25).abs() < 1e-9);
        let mut flat = [0u64; 256];
        flat[100] = 10;
        assert!(foreground_classifier(&flat, None, None).is_none());
    }

    #[test]
    fn flatten_composites_over_white() {
        let mut rgba = image::RgbaImage::new(2, 1);
        rgba.put_pixel(0, 0, image::Rgba([0, 0, 0, 0]));
        rgba.put_pixel(1, 0, image::Rgba([0, 0, 0, 255]));
        let out = flatten_to_white(&DynamicImage::ImageRgba8(rgba));
        assert_eq!(out.get_pixel(0, 0).0, [255, 255, 255]);
        assert_eq!(out.get_pixel(1, 0).0, [0, 0, 0]);
    }

    #[test]
    fn byte_limit_halves_noisy_chunks() {
        // pseudo-random noise compresses badly
        let mut img = RgbImage::new(200, 400);
        let mut s = 12345u32;
        for p in img.pixels_mut() {
            s = s.wrapping_mul(1664525).wrapping_add(1013904223);
            *p = Rgb([(s >> 24) as u8, (s >> 16) as u8, (s >> 8) as u8]);
        }
        let chunk = Chunk {
            index: 1,
            name: chunk_name(1),
            y0: 100,
            y1: 500,
            image: img,
        };
        let full = encode_png(&chunk.image).len() as u64;
        let parts = fit_to_byte_limit(chunk, full / 3);
        assert!(parts.len() >= 4);
        assert_eq!(parts[0].0.y0, 100);
        assert_eq!(parts.last().unwrap().0.y1, 500);
        assert!(parts.iter().all(|(_, png)| png.len() as u64 <= full / 3));
    }

    #[test]
    fn rechunk_two_or_three() {
        let cfg = PipelineConfig::default();
        assert_eq!(rechunk_ranges(1000, &cfg), vec![(0, 500), (500, 1000)]);
        assert_eq!(
            rechunk_ranges(1500, &cfg),
            vec![(0, 500), (500, 1000), (1000, 1500)]
        );
    }

    #[test]
    fn should_split_rules() {
        let cfg = PipelineConfig::default();
        assert!(!should_split(600, 100, &cfg));
        assert!(should_split(601, 100, &cfg));
        assert!(should_split(100, cfg.max_chunk_bytes + 1, &cfg));
    }
}
