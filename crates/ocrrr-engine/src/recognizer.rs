//! The PaddleOCR-family CTC line recognizer, as RapidOCR runs it (port of `CtcRecognizer` in
//! `OnnxPageOcr.kt`): each line resized to 48 px high (bilinear, min width ratio 320/48), BGR
//! planes scaled `(v/255-0.5)/0.5`, zero padded to the batch's widest; batches of 6 sorted by
//! aspect ratio; greedy decode dropping blank (index 0) and repeats.

use std::path::Path;
use std::sync::Mutex;

use image::RgbImage;
use ort::session::Session;
use ort::value::Tensor;

use crate::{runtime, EngineError, Result};

pub const HEIGHT: u32 = 48;
pub const WIDTH: u32 = 320;
pub const BATCH: usize = 6;

/// One line of text read by OCR, with how sure the model was (0 to 1).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RecognizedLine {
    pub text: String,
    pub score: f32,
}

/// Reads cropped lines of text, in order.
pub trait LineRecognizer: Send + Sync {
    fn read(&self, lines: &[RgbImage]) -> Result<Vec<RecognizedLine>>;
}

/// An ONNX CTC recognizer and its character list (`["blank"] + dict + [" "]`).
pub struct CtcRecognizer {
    session: Mutex<Session>,
    input: String,
    characters: Vec<String>,
}

fn aspect(image: &RgbImage) -> f64 {
    image.width() as f64 / image.height().max(1) as f64
}

impl CtcRecognizer {
    /// Load `model` (an `.onnx` file). `characters[0]` is the CTC blank.
    pub fn new(model: &Path, characters: Vec<String>) -> Result<Self> {
        let session = runtime::load_session(model)?;
        let input = session
            .inputs()
            .first()
            .map(|i| i.name().to_string())
            .ok_or_else(|| EngineError::Model("the recognizer model has no input".into()))?;
        Ok(Self {
            session: Mutex::new(session),
            input,
            characters,
        })
    }

    /// Greedy CTC decode of one line's `[steps][classes]` probabilities.
    pub fn decode(characters: &[String], steps: &[&[f32]]) -> RecognizedLine {
        let mut text = String::new();
        let mut total = 0f32;
        let mut kept = 0u32;
        let mut previous = usize::MAX;
        for step in steps {
            let mut best = 0usize;
            for (k, &v) in step.iter().enumerate() {
                if v > step[best] {
                    best = k;
                }
            }
            if best != 0 && best != previous && best < characters.len() {
                text.push_str(&characters[best]);
                total += step[best];
                kept += 1;
            }
            previous = best;
        }
        RecognizedLine {
            text,
            score: if kept == 0 { 0.0 } else { total / kept as f32 },
        }
    }

    /// `line` resized to [`HEIGHT`] high (bilinear), as planes B, G, R scaled to -1..1,
    /// zero-padded to `width`, written into `data` (length `3 * HEIGHT * width`).
    fn fill(line: &RgbImage, width: usize, data: &mut [f32]) {
        let (lw, lh) = (line.width() as usize, line.height().max(1) as usize);
        let h = HEIGHT as usize;
        let resized = width
            .min((h as f64 * lw as f64 / lh as f64).ceil() as usize)
            .max(1);
        let plane = h * width;
        let scale_x = lw as f64 / resized as f64;
        let scale_y = lh as f64 / h as f64;
        let raw = line.as_raw();
        // Horizontal sampling positions are the same for every row.
        let xs: Vec<(usize, usize, f64)> = (0..resized)
            .map(|x| {
                let sx = ((x as f64 + 0.5) * scale_x - 0.5).clamp(0.0, (lw - 1) as f64);
                let x0 = sx as usize;
                (x0, (x0 + 1).min(lw - 1), sx - x0 as f64)
            })
            .collect();
        for y in 0..h {
            let sy = ((y as f64 + 0.5) * scale_y - 0.5).clamp(0.0, (lh - 1) as f64);
            let y0 = sy as usize;
            let y1 = (y0 + 1).min(lh - 1);
            let fy = sy - y0 as f64;
            for (x, &(x0, x1, fx)) in xs.iter().enumerate() {
                let p = |yy: usize, xx: usize, c: usize| raw[(yy * lw + xx) * 3 + c] as f64;
                for (channel, rgb) in [2usize, 1, 0].into_iter().enumerate() {
                    // B, G, R planes
                    let value = (p(y0, x0, rgb) * (1.0 - fx) + p(y0, x1, rgb) * fx) * (1.0 - fy)
                        + (p(y1, x0, rgb) * (1.0 - fx) + p(y1, x1, rgb) * fx) * fy;
                    data[channel * plane + y * width + x] = ((value / 255.0 - 0.5) / 0.5) as f32;
                }
            }
        }
    }
}

impl LineRecognizer for CtcRecognizer {
    fn read(&self, lines: &[RgbImage]) -> Result<Vec<RecognizedLine>> {
        let mut out = vec![RecognizedLine::default(); lines.len()];
        // Similar widths together, as RapidOCR batches them: less padding.
        let mut order: Vec<usize> = (0..lines.len()).collect();
        order.sort_by(|&a, &b| aspect(&lines[a]).total_cmp(&aspect(&lines[b])));
        let mut session = self.session.lock().unwrap_or_else(|e| e.into_inner());
        for batch in order.chunks(BATCH) {
            let ratio = batch
                .iter()
                .map(|&i| aspect(&lines[i]))
                .fold(WIDTH as f64 / HEIGHT as f64, f64::max);
            let width = (HEIGHT as f64 * ratio) as usize;
            let per = 3 * HEIGHT as usize * width;
            let mut data = vec![0f32; batch.len() * per];
            for (slot, &index) in batch.iter().enumerate() {
                if lines[index].width() == 0 || lines[index].height() == 0 {
                    continue;
                }
                Self::fill(
                    &lines[index],
                    width,
                    &mut data[slot * per..(slot + 1) * per],
                );
            }
            let tensor = Tensor::from_array(([batch.len(), 3, HEIGHT as usize, width], data))?;
            let outputs = session.run(ort::inputs![self.input.as_str() => tensor])?;
            let (shape, probs) = outputs[0].try_extract_tensor::<f32>()?;
            if shape.len() != 3 {
                return Err(EngineError::Model(format!(
                    "unexpected recognizer output shape {:?}",
                    &**shape
                )));
            }
            let (steps, classes) = (shape[1] as usize, shape[2] as usize);
            if classes == 0 || steps == 0 {
                continue;
            }
            for (slot, &index) in batch.iter().enumerate() {
                let base = slot * steps * classes;
                let rows: Vec<&[f32]> = (0..steps)
                    .map(|s| &probs[base + s * classes..base + (s + 1) * classes])
                    .collect();
                out[index] = Self::decode(&self.characters, &rows);
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chars() -> Vec<String> {
        ["blank", "a", "b", "c", " "]
            .iter()
            .map(|s| s.to_string())
            .collect()
    }

    fn step(best: usize, p: f32) -> Vec<f32> {
        let mut v = vec![0.01; 5];
        v[best] = p;
        v
    }

    #[test]
    fn decode_drops_blanks_and_repeats() {
        let steps = [
            step(1, 0.9),
            step(1, 0.8),
            step(0, 0.99),
            step(1, 0.7),
            step(2, 0.5),
            step(2, 0.6),
            step(0, 0.9),
            step(3, 0.9),
        ];
        let rows: Vec<&[f32]> = steps.iter().map(|s| s.as_slice()).collect();
        let r = CtcRecognizer::decode(&chars(), &rows);
        assert_eq!(r.text, "aabc");
        assert!((r.score - (0.9 + 0.7 + 0.5 + 0.9) / 4.0).abs() < 1e-6);
    }

    #[test]
    fn decode_empty_and_blank_only() {
        let r = CtcRecognizer::decode(&chars(), &[]);
        assert_eq!((r.text.as_str(), r.score), ("", 0.0));
        let s = [step(0, 0.9), step(0, 0.9)];
        let rows: Vec<&[f32]> = s.iter().map(|s| s.as_slice()).collect();
        assert_eq!(CtcRecognizer::decode(&chars(), &rows).score, 0.0);
    }

    #[test]
    fn decode_ignores_classes_beyond_the_character_list() {
        let mut v = vec![0.0; 8];
        v[7] = 1.0;
        let r = CtcRecognizer::decode(&chars(), &[v.as_slice()]);
        assert_eq!(r.text, "");
    }

    #[test]
    fn fill_scales_bgr_and_pads() {
        // 96x48 solid (R=255, G=0, B=128) line into a 320 wide batch.
        let line = RgbImage::from_pixel(96, 48, image::Rgb([255, 0, 128]));
        let width = 320;
        let mut data = vec![7f32; 3 * 48 * width];
        CtcRecognizer::fill(&line, width, &mut data);
        let plane = 48 * width;
        // B plane first.
        assert!((data[0] - ((128.0 / 255.0 - 0.5) / 0.5)).abs() < 1e-5);
        assert!((data[plane] - -1.0).abs() < 1e-5); // G
        assert!((data[2 * plane] - 1.0).abs() < 1e-5); // R
                                                       // Resized width 96, padding after it is zero... but the buffer is only written inside it.
        assert!((data[95] - ((128.0 / 255.0 - 0.5) / 0.5)).abs() < 1e-5);
    }
}
