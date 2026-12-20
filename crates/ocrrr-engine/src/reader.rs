//! One image in, ordered lines and paragraphs out.
//!
//! Strategy: a plain prose page (`page::is_text_page`) is cut by rows of ink (fast and exact for
//! typeset prose, no detector needed). Anything else (photos, screenshots, coloured or textured
//! backgrounds, multi-column, comics) goes through the DB detector when one is loaded; the boxes
//! are grouped into lines in reading order and joined into paragraphs. Without a detector a
//! non-text page falls back to ink-row cutting after flattening the background.

use image::{Rgb, RgbImage};

use crate::detector::{crop_box, group_into_lines};
use crate::paragraphs::is_cjk;
use crate::{cut_lines, is_text_page, page_text, DbDetector, Line, LineRecognizer, Result};

#[derive(Debug, Clone)]
pub struct ReadOptions {
    /// Never use the detector, always cut by rows of ink.
    pub force_line_cut: bool,
    /// Always use the detector (when loaded), even on plain prose pages.
    pub force_detector: bool,
    /// Lines read less sure than this are dropped (0 keeps everything).
    pub min_line_score: f32,
}

impl Default for ReadOptions {
    fn default() -> Self {
        Self {
            force_line_cut: false,
            force_detector: false,
            min_line_score: 0.3,
        }
    }
}

/// One read line with its place on the page.
#[derive(Debug, Clone, PartialEq)]
pub struct ReadLine {
    pub text: String,
    pub score: f32,
    /// left, top, right, bottom in image pixels.
    pub bbox: (u32, u32, u32, u32),
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct PageResult {
    pub lines: Vec<ReadLine>,
    pub paragraphs: Vec<String>,
    /// First line carries on the previous page's paragraph.
    pub opens_paragraph: bool,
    pub mean_score: f32,
    /// True when the page went through the detector, false when cut by rows of ink.
    pub used_detector: bool,
}

pub struct LocalReader {
    pub recognizer: Box<dyn LineRecognizer>,
    pub detector: Option<DbDetector>,
    pub options: ReadOptions,
}

/// Paper-and-ink version of any picture: the background (median luminance) becomes white and
/// whatever differs from it becomes dark grey, so dark pages, coloured pages and light text on
/// dark are cut and read like black on white.
pub fn flatten(image: &RgbImage) -> RgbImage {
    let lum = |p: &Rgb<u8>| {
        ((299 * p.0[0] as u32 + 587 * p.0[1] as u32 + 114 * p.0[2] as u32) / 1000) as i32
    };
    let mut hist = [0usize; 256];
    for p in image.pixels() {
        hist[lum(p) as usize] += 1;
    }
    let total = image.pixels().len();
    let mut acc = 0;
    let mut background = 255i32;
    for (v, &n) in hist.iter().enumerate() {
        acc += n;
        if acc * 2 >= total {
            background = v as i32;
            break;
        }
    }
    let mut dist = [0usize; 256];
    for p in image.pixels() {
        dist[(lum(p) - background).unsigned_abs() as usize] += 1;
    }
    let mut acc = 0;
    let mut p99 = 0usize;
    for (d, &n) in dist.iter().enumerate() {
        acc += n;
        if acc as f64 >= 0.99 * total as f64 {
            p99 = d;
            break;
        }
    }
    let dmax = p99.max(64) as i32;
    RgbImage::from_fn(image.width(), image.height(), |x, y| {
        let d = (lum(image.get_pixel(x, y)) - background).abs();
        let g = 255 - (d * 255 / dmax).min(255);
        Rgb([g as u8; 3])
    })
}

/// Text of the boxes of one line, left to right: a space between boxes, none for CJK.
///
/// Boxes are already grown by the unclip step (about 0.3 of the line height on each side), so two
/// boxes whose true gap is a word space touch or overlap (measured up to 0.45 of the line height
/// next to a short word such as "is" or "a"). A space is therefore added unless the boxes overlap
/// by more than 0.6 of the line height (a word the detector split).
fn join_boxes(parts: &[(String, f32, f32)], line_height: f32) -> String {
    // (text, left, right) in order
    let mut out = String::new();
    let mut prev_right = 0f32;
    for (i, (text, left, right)) in parts.iter().enumerate() {
        if i > 0 {
            let gap = left - prev_right;
            let cjk =
                out.chars().last().is_some_and(is_cjk) || text.chars().next().is_some_and(is_cjk);
            if gap > -0.6 * line_height && !cjk && !out.ends_with(' ') && !text.starts_with(' ') {
                out.push(' ');
            }
        }
        out.push_str(text.trim());
        prev_right = *right;
    }
    out
}

impl LocalReader {
    pub fn new(
        recognizer: Box<dyn LineRecognizer>,
        detector: Option<DbDetector>,
        options: ReadOptions,
    ) -> Self {
        Self {
            recognizer,
            detector,
            options,
        }
    }

    pub fn read_image(&self, image: &RgbImage) -> Result<PageResult> {
        if image.width() == 0 || image.height() == 0 {
            return Ok(PageResult {
                opens_paragraph: true,
                ..Default::default()
            });
        }
        let text_page = is_text_page(image);
        let use_detector = self.detector.is_some()
            && !self.options.force_line_cut
            && (self.options.force_detector || !text_page);
        log::debug!(
            "local OCR: {}x{} page, text page {}, detector {}",
            image.width(),
            image.height(),
            text_page,
            use_detector
        );
        match (&self.detector, use_detector) {
            (Some(detector), true) => self.read_with_detector(detector, image),
            _ => self.read_by_cutting(image, text_page),
        }
    }

    fn read_by_cutting(&self, image: &RgbImage, text_page: bool) -> Result<PageResult> {
        let flat;
        let source = if text_page {
            image
        } else {
            flat = flatten(image);
            &flat
        };
        let mut lines = cut_lines(source);
        if !lines.is_empty() {
            let crops: Vec<RgbImage> = lines.iter().map(|l| l.crop.clone()).collect();
            let read = self.recognizer.read(&crops)?;
            for (line, r) in lines.iter_mut().zip(read) {
                line.text = r.text;
                line.score = r.score;
            }
        }
        lines.retain(|l| !l.text.trim().is_empty() && l.score >= self.options.min_line_score);
        Ok(self.assemble(lines, false))
    }

    fn read_with_detector(&self, detector: &DbDetector, image: &RgbImage) -> Result<PageResult> {
        let boxes = detector.detect(image)?;
        if boxes.is_empty() {
            return Ok(PageResult {
                opens_paragraph: true,
                used_detector: true,
                ..Default::default()
            });
        }
        let crops: Vec<RgbImage> = boxes.iter().map(|b| crop_box(image, b)).collect();
        let read = self.recognizer.read(&crops)?;
        let keep: Vec<bool> = read
            .iter()
            .map(|r| !r.text.trim().is_empty() && r.score >= self.options.min_line_score)
            .collect();
        let (iw, ih) = (image.width(), image.height());
        let mut lines = Vec::new();
        for group in group_into_lines(&boxes) {
            let members: Vec<usize> = group
                .into_iter()
                .filter(|&i| keep.get(i).copied().unwrap_or(false))
                .collect();
            if members.is_empty() {
                continue;
            }
            let bounds: Vec<_> = members.iter().map(|&i| boxes[i].bounds()).collect();
            let mut heights: Vec<f32> = bounds.iter().map(|b| b.3 - b.1).collect();
            heights.sort_by(|a, b| a.total_cmp(b));
            let line_height = heights[heights.len() / 2];
            let parts: Vec<(String, f32, f32)> = members
                .iter()
                .zip(&bounds)
                .map(|(&i, b)| (read[i].text.clone(), b.0, b.2))
                .collect();
            let text = join_boxes(&parts, line_height);
            let score = members.iter().map(|&i| read[i].score).sum::<f32>() / members.len() as f32;
            let left = bounds.iter().map(|b| b.0).fold(f32::MAX, f32::min).max(0.0) as u32;
            let top = bounds.iter().map(|b| b.1).fold(f32::MAX, f32::min).max(0.0) as u32;
            let right = (bounds.iter().map(|b| b.2).fold(f32::MIN, f32::max).ceil() as u32 + 1)
                .min(iw)
                .max(left + 1);
            let bottom = (bounds.iter().map(|b| b.3).fold(f32::MIN, f32::max).ceil() as u32 + 1)
                .min(ih)
                .max(top + 1);
            let crop = image::imageops::crop_imm(
                image,
                left.min(iw - 1),
                top.min(ih - 1),
                (right - left).min(iw),
                (bottom - top).min(ih),
            )
            .to_image();
            lines.push(Line {
                left,
                top,
                right,
                bottom,
                crop,
                text,
                score,
            });
        }
        Ok(self.assemble(lines, true))
    }

    fn assemble(&self, lines: Vec<Line>, used_detector: bool) -> PageResult {
        let text = page_text(&lines);
        let mean_score = if lines.is_empty() {
            0.0
        } else {
            lines.iter().map(|l| l.score).sum::<f32>() / lines.len() as f32
        };
        PageResult {
            lines: lines
                .iter()
                .map(|l| ReadLine {
                    text: l.text.trim().to_string(),
                    score: l.score,
                    bbox: (l.left, l.top, l.right, l.bottom),
                })
                .collect(),
            paragraphs: text.paragraphs,
            opens_paragraph: text.opens_paragraph,
            mean_score,
            used_detector,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RecognizedLine;

    /// "L<width>" per crop, so tests can tell which crop was read.
    struct Fake;
    impl LineRecognizer for Fake {
        fn read(&self, lines: &[RgbImage]) -> Result<Vec<RecognizedLine>> {
            Ok(lines
                .iter()
                .map(|l| RecognizedLine {
                    text: format!("L{}", l.width()),
                    score: 0.9,
                })
                .collect())
        }
    }

    struct LowScore;
    impl LineRecognizer for LowScore {
        fn read(&self, lines: &[RgbImage]) -> Result<Vec<RecognizedLine>> {
            Ok(lines
                .iter()
                .map(|_| RecognizedLine {
                    text: "x".into(),
                    score: 0.1,
                })
                .collect())
        }
    }

    fn lines_image(bg: [u8; 3], fg: [u8; 3]) -> RgbImage {
        RgbImage::from_fn(300, 200, |x, y| {
            let line = (30..42).contains(&y) || (80..92).contains(&y) || (130..142).contains(&y);
            if line && (40..260).contains(&x) && x % 4 != 0 {
                Rgb(fg)
            } else {
                Rgb(bg)
            }
        })
    }

    #[test]
    fn plain_prose_is_cut_and_read() {
        let reader = LocalReader::new(Box::new(Fake), None, ReadOptions::default());
        let r = reader.read_image(&lines_image([255; 3], [0; 3])).unwrap();
        assert!(!r.used_detector);
        assert_eq!(r.lines.len(), 3);
        assert!((r.mean_score - 0.9).abs() < 1e-6);
        assert!(r.lines[0].bbox.1 < r.lines[1].bbox.1);
        assert!(!r.paragraphs.is_empty());
    }

    #[test]
    fn dark_page_without_detector_is_flattened() {
        let reader = LocalReader::new(Box::new(Fake), None, ReadOptions::default());
        let r = reader
            .read_image(&lines_image([20, 20, 30], [240, 240, 240]))
            .unwrap();
        assert_eq!(r.lines.len(), 3);
        // Coloured background, dark text.
        let r = reader
            .read_image(&lines_image([200, 120, 60], [20, 10, 0]))
            .unwrap();
        assert_eq!(r.lines.len(), 3);
    }

    #[test]
    fn low_scores_are_dropped() {
        let reader = LocalReader::new(Box::new(LowScore), None, ReadOptions::default());
        let r = reader.read_image(&lines_image([255; 3], [0; 3])).unwrap();
        assert!(r.lines.is_empty());
        assert!(r.paragraphs.is_empty());
        assert_eq!(r.mean_score, 0.0);
        let keep = LocalReader::new(
            Box::new(LowScore),
            None,
            ReadOptions {
                min_line_score: 0.0,
                ..Default::default()
            },
        );
        assert_eq!(
            keep.read_image(&lines_image([255; 3], [0; 3]))
                .unwrap()
                .lines
                .len(),
            3
        );
    }

    #[test]
    fn blank_and_empty_images() {
        let reader = LocalReader::new(Box::new(Fake), None, ReadOptions::default());
        let r = reader
            .read_image(&RgbImage::from_pixel(200, 200, Rgb([255; 3])))
            .unwrap();
        assert!(r.lines.is_empty());
        let r = reader.read_image(&RgbImage::new(0, 0)).unwrap();
        assert!(r.lines.is_empty());
    }

    #[test]
    fn flatten_makes_ink_dark_on_white() {
        let img = lines_image([20, 20, 30], [240, 240, 240]);
        let flat = flatten(&img);
        assert_eq!(flat.get_pixel(5, 5).0, [255, 255, 255]);
        assert!(flat.get_pixel(41, 35).0[0] < 100);
    }

    #[test]
    fn boxes_join_with_spaces_unless_cjk() {
        let p = |t: &str, l: f32, r: f32| (t.to_string(), l, r);
        assert_eq!(
            join_boxes(&[p("Hello", 0.0, 50.0), p("world", 60.0, 110.0)], 20.0),
            "Hello world"
        );
        assert_eq!(
            join_boxes(&[p("Hello", 0.0, 50.0), p("world", 52.0, 110.0)], 20.0),
            "Hello world"
        );
        assert_eq!(
            join_boxes(&[p("Hel", 0.0, 50.0), p("lo", 36.0, 110.0)], 20.0),
            "Hello"
        );
        assert_eq!(
            join_boxes(&[p("is", 0.0, 50.0), p("a", 40.0, 110.0)], 20.0),
            "is a",
            "overlap of a word gap next to a short word"
        );
        assert_eq!(
            join_boxes(&[p("日本", 0.0, 50.0), p("語", 70.0, 110.0)], 20.0),
            "日本語"
        );
    }
}
