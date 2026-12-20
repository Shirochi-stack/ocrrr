//! Line-boundary-aware image splitting with overlap fallback (port of `_smart_chunk_ranges`,
//! `_find_smart_cut_points`, `_overlap_chunk_ranges`, `split_image`, `should_split`,
//! `_flatten_to_white`, `_has_meaningful_ocr_foreground`).

use image::RgbImage;

use crate::config::PipelineConfig;

/// Chunk row ranges (y0, y1) for an image.
pub fn chunk_ranges(image: &RgbImage, config: &PipelineConfig) -> Vec<(u32, u32)> {
    let _ = (image, config);
    todo!("chunk_ranges")
}

/// True when a chunk has enough foreground to be worth OCRing.
pub fn has_meaningful_foreground(image: &RgbImage, config: &PipelineConfig) -> bool {
    let _ = (image, config);
    todo!("has_meaningful_foreground")
}

/// Transparent / dark-mode images flattened to dark-on-white.
pub fn flatten_to_white(image: &image::DynamicImage) -> RgbImage {
    let _ = image;
    todo!("flatten_to_white")
}
