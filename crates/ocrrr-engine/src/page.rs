//! Page kinds and line cutting (port of `KpageOcr.kt`: `isTextPage`, `bands`, `cutLines`).

use image::{imageops, RgbImage};

/// One line of text on a page, cropped with a margin. `text`/`score` are filled by a recognizer.
#[derive(Debug, Clone)]
pub struct Line {
    pub left: u32,
    pub top: u32,
    pub right: u32,
    pub bottom: u32,
    pub crop: RgbImage,
    pub text: String,
    pub score: f32,
}

/// Paper: bright and without a tint (a cream or grey page is a picture, not paper).
fn white(p: &image::Rgb<u8>) -> bool {
    let [r, g, b] = p.0;
    let low = r.min(g).min(b);
    low >= 215 && r.max(g).max(b) - low <= 24
}

/// `image` scaled to about `width` pixels across by taking every n-th pixel (no new colours).
fn small(image: &RgbImage, width: u32) -> std::borrow::Cow<'_, RgbImage> {
    let step = (image.width() / width).max(1);
    if step == 1 {
        return std::borrow::Cow::Borrowed(image);
    }
    let w = image.width().div_ceil(step);
    let h = image.height().div_ceil(step);
    let mut out = RgbImage::new(w, h);
    for y in 0..h {
        for x in 0..w {
            out.put_pixel(x, y, *image.get_pixel(x * step, y * step));
        }
    }
    std::borrow::Cow::Owned(out)
}

/// (top, bottom) runs of `true` in `rows`; bottom is exclusive.
pub fn bands(rows: &[bool]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut start: Option<usize> = None;
    for y in 0..=rows.len() {
        let on = y < rows.len() && rows[y];
        match (on, start) {
            (true, None) => start = Some(y),
            (false, Some(s)) => {
                out.push((s, y));
                start = None;
            }
            _ => {}
        }
    }
    out
}

/// Ink pixels whose whole `size` x `size` square is ink: thin strokes vanish, filled areas stay.
fn solid_count(ink: &[bool], width: usize, height: usize, size: usize) -> usize {
    let half = size / 2;
    let mut rows = vec![false; ink.len()];
    let mut counts = vec![0usize; width.max(height) + 1];
    for y in 0..height {
        let mut run = 0;
        for x in 0..width {
            if ink[y * width + x] {
                run += 1;
            }
            counts[x + 1] = run;
        }
        for x in 0..width {
            if x < half {
                continue;
            }
            let from = x - half;
            let to = from + size;
            if to <= width {
                rows[y * width + x] = counts[to] - counts[from] == size;
            }
        }
    }
    let mut solid = 0;
    for x in 0..width {
        let mut run = 0;
        for y in 0..height {
            if rows[y * width + x] {
                run += 1;
            }
            counts[y + 1] = run;
        }
        for y in 0..height {
            if y < half {
                continue;
            }
            let from = y - half;
            let to = from + size;
            if to <= height && counts[to] - counts[from] == size {
                solid += 1;
            }
        }
    }
    solid
}

/// True for a page of prose: dark or coloured lettering on a white background with no filled
/// areas and no ink block taller than 10% of the page.
pub fn is_text_page(image: &RgbImage) -> bool {
    let page = small(image, 425);
    let (width, height) = (page.width() as usize, page.height() as usize);
    if height < 50 || width < 50 {
        return false;
    }
    let ink: Vec<bool> = page.pixels().map(|p| !white(p)).collect();
    let ink_count = ink.iter().filter(|&&b| b).count();
    if ink_count as f64 > 0.30 * ink.len() as f64 {
        return false;
    }
    if ink_count == 0 {
        return false; // a blank page: nothing to read
    }
    // Strokes of body text are about 1% of the page width at most: wider areas are paint.
    let size = ((width as f32 / 60.0 + 0.5).floor() as usize).max(3);
    if solid_count(&ink, width, height, size) as f64 > 0.004 * ink.len() as f64 {
        return false;
    }
    // Text lies in rows of letters; a drawing is a tall block of ink.
    let rows: Vec<bool> = (0..height).map(|y| ink[y * width..(y + 1) * width].iter().any(|&b| b)).collect();
    bands(&rows).iter().all(|&(top, bottom)| (bottom - top) as f64 <= 0.10 * height as f64)
}

/// The page's lines of text, top to bottom, cut by rows of ink.
pub fn cut_lines(image: &RgbImage) -> Vec<Line> {
    let (width, height) = (image.width() as usize, image.height() as usize);
    let ink: Vec<bool> = image.pixels().map(|p| !white(p)).collect();
    let rows: Vec<bool> = (0..height).map(|y| ink[y * width..(y + 1) * width].iter().any(|&b| b)).collect();
    let found = bands(&rows);
    let mut heights: Vec<usize> = found.iter().map(|&(t, b)| b - t).collect();
    heights.sort_unstable();
    let typical = if heights.is_empty() { 0 } else { heights[heights.len() / 2] };
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for &(top, bottom) in &found {
        // Dots, ellipses and diacritics a little apart from their line belong to it.
        match merged.last_mut() {
            Some(last) if ((top - last.1) as f64) < typical as f64 / 3.0 => last.1 = bottom,
            _ => merged.push((top, bottom)),
        }
    }
    let mut lines = Vec::new();
    for (top, bottom) in merged {
        if bottom - top < 4 {
            continue; // specks, rules
        }
        let mut first: Option<usize> = None;
        let mut last = 0;
        for x in 0..width {
            if (top..bottom).any(|y| ink[y * width + x]) {
                if first.is_none() {
                    first = Some(x);
                }
                last = x;
            }
        }
        let Some(first) = first else { continue };
        let pad = 4.max((bottom - top) / 4);
        let left = first.saturating_sub(pad);
        let right = (last + pad + 1).min(width);
        let upper = top.saturating_sub(pad);
        let lower = (bottom + pad).min(height);
        let crop = imageops::crop_imm(image, left as u32, upper as u32, (right - left) as u32, (lower - upper) as u32).to_image();
        lines.push(Line {
            left: left as u32,
            top: upper as u32,
            right: right as u32,
            bottom: lower as u32,
            crop,
            text: String::new(),
            score: 0.0,
        });
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    fn page(w: u32, h: u32, paint: impl Fn(u32, u32) -> u32) -> RgbImage {
        RgbImage::from_fn(w, h, |x, y| {
            let c = paint(x, y);
            Rgb([(c >> 16) as u8, (c >> 8) as u8, c as u8])
        })
    }

    #[test]
    fn bands_runs() {
        let rows = [false, true, true, false, true, false, false, true];
        assert_eq!(bands(&rows), vec![(1, 3), (4, 5), (7, 8)]);
        assert!(bands(&[]).is_empty());
        assert!(bands(&[false, false]).is_empty());
        assert_eq!(bands(&[true, true]), vec![(0, 2)]);
    }

    #[test]
    fn text_pages_and_pictures_are_told() {
        // Rows of thin black strokes on white: text.
        let text = page(400, 600, |x, y| if (10..=20).contains(&(y % 30)) && (40..=360).contains(&x) && x % 6 == 0 { 0 } else { 0xFFFFFF });
        assert!(is_text_page(&text));
        assert_eq!(cut_lines(&text).len(), 20);
        // A filled coloured block: a picture.
        let picture = page(400, 600, |x, y| if (50..=350).contains(&x) && (100..=400).contains(&y) { 0x3366AA } else { 0xFFFFFF });
        assert!(!is_text_page(&picture));
        // A blank page and a tiny page are not text.
        assert!(!is_text_page(&page(400, 600, |_, _| 0xFFFFFF)));
        assert!(!is_text_page(&page(40, 40, |_, _| 0)));
        // A cream page is not paper.
        assert!(!is_text_page(&page(400, 600, |_, _| 0xF5E6C8)));
    }

    #[test]
    fn cut_lines_boxes_and_merging() {
        // Two lines of height 12 with a 3 px gap inside the second (a dot over a letter).
        let img = page(300, 200, |x, y| {
            let line1 = (20..32).contains(&y);
            let line2 = (60..72).contains(&y) || (75..90).contains(&y) && x % 2 == 0;
            if (50..250).contains(&x) && (line1 || line2) && x % 3 != 0 { 0 } else { 0xFFFFFF }
        });
        let lines = cut_lines(&img);
        assert_eq!(lines.len(), 2);
        assert!(lines[0].top < 20 && lines[0].bottom > 31);
        assert!(lines[1].top < 60 && lines[1].bottom > 89);
        assert!(lines[0].left <= 50 && lines[0].right >= 249);
        assert_eq!(lines[0].crop.width(), lines[0].right - lines[0].left);
        assert_eq!(lines[0].crop.height(), lines[0].bottom - lines[0].top);
    }

    #[test]
    fn specks_are_dropped() {
        let img = page(200, 100, |x, y| if (40..42).contains(&y) && (10..60).contains(&x) { 0 } else { 0xFFFFFF });
        assert!(cut_lines(&img).is_empty());
    }

    #[test]
    fn tall_ink_block_is_a_picture() {
        // Thin strokes, but one block of ink rows over 10% of the page height.
        let img = page(400, 600, |x, y| if (100..200).contains(&y) && x % 5 == 0 { 0 } else { 0xFFFFFF });
        assert!(!is_text_page(&img));
    }
}
