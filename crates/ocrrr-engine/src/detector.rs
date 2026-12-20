//! DB text detection (PP-OCRv5 / v3 det ONNX, as RapidOCR runs it): resize to a multiple of
//! 32 (limit side), normalize with ImageNet mean/std, threshold the probability map, find boxes,
//! unclip, map back to the image.

use std::path::Path;

use image::RgbImage;

use crate::Result;

/// A detected text region: four corners clockwise from top-left, in image pixels.
#[derive(Debug, Clone, PartialEq)]
pub struct TextBox {
    pub points: [(f32, f32); 4],
    pub score: f32,
}

#[derive(Debug, Clone)]
pub struct DetectorOptions {
    /// Longest side the image is scaled to before detection.
    pub limit_side_len: u32,
    pub thresh: f32,
    pub box_thresh: f32,
    pub unclip_ratio: f32,
    pub max_candidates: usize,
}

impl Default for DetectorOptions {
    fn default() -> Self {
        Self { limit_side_len: 960, thresh: 0.3, box_thresh: 0.5, unclip_ratio: 1.6, max_candidates: 1000 }
    }
}

pub struct DbDetector {
    _private: (),
}

impl DbDetector {
    pub fn new(model: &Path, options: DetectorOptions) -> Result<Self> {
        let _ = (model, options);
        todo!("DbDetector::new")
    }

    /// Text boxes in reading order (top to bottom, then left to right).
    pub fn detect(&self, image: &RgbImage) -> Result<Vec<TextBox>> {
        let _ = image;
        todo!("DbDetector::detect")
    }
}

/// The box's region cut out and straightened (perspective crop), rotated upright when it is
/// much taller than wide (vertical text).
pub fn crop_box(image: &RgbImage, b: &TextBox) -> RgbImage {
    let _ = (image, b);
    todo!("crop_box")
}
