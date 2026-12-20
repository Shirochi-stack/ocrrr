//! The PaddleOCR-family CTC line recognizer, as RapidOCR runs it (port of `CtcRecognizer` in
//! `OnnxPageOcr.kt`): each line resized to 48 px high (bilinear, min width ratio 320/48), BGR
//! planes scaled `(v/255-0.5)/0.5`, zero padded to the batch's widest; batches of 6 sorted by
//! aspect ratio; greedy decode dropping blank (index 0) and repeats.

use std::path::Path;

use image::RgbImage;

use crate::Result;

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
    _private: (),
}

impl CtcRecognizer {
    /// Load `model` (an `.onnx` file). `characters[0]` is the CTC blank.
    pub fn new(model: &Path, characters: Vec<String>) -> Result<Self> {
        let _ = (model, characters);
        todo!("CtcRecognizer::new")
    }

    /// Greedy CTC decode of one line's `[steps][classes]` probabilities.
    pub fn decode(characters: &[String], steps: &[&[f32]]) -> RecognizedLine {
        let _ = (characters, steps);
        todo!("CtcRecognizer::decode")
    }
}

impl LineRecognizer for CtcRecognizer {
    fn read(&self, lines: &[RgbImage]) -> Result<Vec<RecognizedLine>> {
        let _ = lines;
        todo!("CtcRecognizer::read")
    }
}
