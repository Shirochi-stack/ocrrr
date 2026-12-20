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

/// Ink pixels per row.
fn row_counts(ink: &[bool], width: usize, height: usize) -> Vec<usize> {
    (0..height)
        .map(|y| {
            ink[y * width..(y + 1) * width]
                .iter()
                .filter(|&&b| b)
                .count()
        })
        .collect()
}

/// Smallest line pitch (rows) a tall band is split at.
const MIN_PITCH: usize = 6;

/// The line pitch of a stack of lines whose rows of ink touch, from the repetition of the ink
/// profile (autocorrelation). `None` when the profile does not repeat (a single line, a picture).
fn line_pitch(profile: &[f64]) -> Option<usize> {
    let n = profile.len();
    if n < 2 * MIN_PITCH {
        return None;
    }
    let mean = profile.iter().sum::<f64>() / n as f64;
    let d: Vec<f64> = profile.iter().map(|v| v - mean).collect();
    let energy = d.iter().map(|v| v * v).sum::<f64>() / n as f64;
    if energy <= f64::EPSILON {
        return None;
    }
    let max_lag = (n as f64 / 1.6) as usize;
    if max_lag < MIN_PITCH {
        return None;
    }
    let mut r = vec![0f64; max_lag + 2];
    for (lag, slot) in r.iter_mut().enumerate().skip(1) {
        if lag >= n {
            break;
        }
        let sum: f64 = (0..n - lag).map(|i| d[i] * d[i + lag]).sum();
        *slot = sum / (n - lag) as f64 / energy;
    }
    let best = (MIN_PITCH..=max_lag).map(|l| r[l]).fold(f64::MIN, f64::max);
    if best < 0.3 {
        return None;
    }
    // The shortest strong peak: multiples of the pitch repeat as well.
    (MIN_PITCH..=max_lag).find(|&l| r[l] >= 0.75 * best && r[l] >= r[l - 1] && r[l] >= r[l + 1])
}

/// Rows at which the band `top..bottom` (touching lines) is cut into lines, empty for a band that
/// is one line. Cuts sit at the lowest point of the ink profile between two lines.
fn split_band(counts: &[usize], top: usize, bottom: usize) -> Vec<usize> {
    let profile: Vec<f64> = counts[top..bottom].iter().map(|&c| c as f64).collect();
    let Some(pitch) = line_pitch(&profile) else {
        return Vec::new();
    };
    if (bottom - top) as f64 <= 1.6 * pitch as f64 {
        return Vec::new();
    }
    // Lightly smoothed profile (box of about a tenth of the pitch).
    let radius = (pitch / 10).max(1);
    let smooth: Vec<f64> = (0..profile.len())
        .map(|i| {
            let (a, b) = (
                i.saturating_sub(radius),
                (i + radius + 1).min(profile.len()),
            );
            profile[a..b].iter().sum::<f64>() / (b - a) as f64
        })
        .collect();
    let mut cuts = Vec::new();
    let mut pos = 0usize;
    let len = profile.len();
    while len - pos > (1.5 * pitch as f64) as usize {
        let lo = pos + (0.6 * pitch as f64) as usize;
        let hi = (pos + (1.4 * pitch as f64) as usize).min(len - (0.4 * pitch as f64) as usize);
        if lo >= hi {
            break;
        }
        // Lowest point of the window; the middle one of a flat stretch.
        let min = (lo..=hi).map(|y| smooth[y]).fold(f64::MAX, f64::min);
        let flat: Vec<usize> = (lo..=hi).filter(|&y| smooth[y] <= min + 1e-9).collect();
        let cut = flat[flat.len() / 2];
        let peak = smooth[pos..cut].iter().cloned().fold(0.0, f64::max);
        if min > 0.5 * peak {
            break; // no valley between lines here
        }
        cuts.push(top + cut);
        pos = cut;
    }
    cuts
}

/// A run of rows holding one line; `split_*` say its edge is a cut through touching lines.
struct Seg {
    top: usize,
    bottom: usize,
    origin: usize,
    split_top: bool,
    split_bottom: bool,
}

/// Bands of ink rows with tall bands (lines whose ascenders and descenders touch) split into
/// their lines.
fn line_segments(counts: &[usize]) -> Vec<Seg> {
    let rows: Vec<bool> = counts.iter().map(|&c| c > 0).collect();
    let found = bands(&rows);
    let mut heights: Vec<usize> = found.iter().map(|&(t, b)| b - t).collect();
    heights.sort_unstable();
    let median = if heights.is_empty() {
        0
    } else {
        heights[heights.len() / 2]
    };
    let mut segs = Vec::new();
    for (origin, &(top, bottom)) in found.iter().enumerate() {
        // With three or more bands, one about as tall as the typical band is a line.
        let cuts = if found.len() >= 3 && (bottom - top) as f64 <= 1.6 * median as f64 {
            Vec::new()
        } else {
            split_band(counts, top, bottom)
        };
        let mut edges = vec![top];
        edges.extend(&cuts);
        edges.push(bottom);
        let last = edges.len() - 2;
        for (k, w) in edges.windows(2).enumerate() {
            segs.push(Seg {
                top: w[0],
                bottom: w[1],
                origin,
                split_top: k > 0,
                split_bottom: k < last,
            });
        }
    }
    segs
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
    // Lines whose ascenders and descenders touch (tight leading) form one tall band: split first.
    let counts = row_counts(&ink, width, height);
    line_segments(&counts)
        .iter()
        .all(|s| (s.bottom - s.top) as f64 <= 0.10 * height as f64)
}

/// The page's lines of text, top to bottom, cut by rows of ink.
pub fn cut_lines(image: &RgbImage) -> Vec<Line> {
    let (width, height) = (image.width() as usize, image.height() as usize);
    let ink: Vec<bool> = image.pixels().map(|p| !white(p)).collect();
    let counts = row_counts(&ink, width, height);
    let found = line_segments(&counts);
    let mut heights: Vec<usize> = found.iter().map(|s| s.bottom - s.top).collect();
    heights.sort_unstable();
    let typical = if heights.is_empty() {
        0
    } else {
        heights[heights.len() / 2]
    };
    let mut merged: Vec<Seg> = Vec::new();
    for seg in found {
        // Dots, ellipses and diacritics a little apart from their line belong to it.
        match merged.last_mut() {
            // Only fragments: two bands as tall as a line are two lines however tight the leading.
            Some(last)
                if last.origin != seg.origin
                    && ((seg.top - last.bottom) as f64) < typical as f64 / 3.0
                    && (((seg.bottom - seg.top).min(last.bottom - last.top)) as f64)
                        < 0.4 * typical as f64 =>
            {
                last.bottom = seg.bottom;
                last.split_bottom = seg.split_bottom;
            }
            _ => merged.push(seg),
        }
    }
    let mut lines = Vec::new();
    for Seg {
        top,
        bottom,
        split_top,
        split_bottom,
        ..
    } in merged
    {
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
        let mut crop = imageops::crop_imm(
            image,
            left as u32,
            upper as u32,
            (right - left) as u32,
            (lower - upper) as u32,
        )
        .to_image();
        // Next to a line it was cut from, the margin holds that line's ink: blank it.
        for y in upper..lower {
            if (split_top && y < top) || (split_bottom && y >= bottom) {
                for x in 0..crop.width() {
                    crop.put_pixel(x, (y - upper) as u32, image::Rgb([255, 255, 255]));
                }
            }
        }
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
        let text = page(400, 600, |x, y| {
            if (10..=20).contains(&(y % 30)) && (40..=360).contains(&x) && x % 6 == 0 {
                0
            } else {
                0xFFFFFF
            }
        });
        assert!(is_text_page(&text));
        assert_eq!(cut_lines(&text).len(), 20);
        // A filled coloured block: a picture.
        let picture = page(400, 600, |x, y| {
            if (50..=350).contains(&x) && (100..=400).contains(&y) {
                0x3366AA
            } else {
                0xFFFFFF
            }
        });
        assert!(!is_text_page(&picture));
        // A blank page and a tiny page are not text.
        assert!(!is_text_page(&page(400, 600, |_, _| 0xFFFFFF)));
        assert!(!is_text_page(&page(40, 40, |_, _| 0)));
        // A cream page is not paper.
        assert!(!is_text_page(&page(400, 600, |_, _| 0xF5E6C8)));
    }

    #[test]
    fn cut_lines_boxes_and_merging() {
        // Two lines of height 12 with a 3 px gap inside the second (a dot apart from its line).
        let img = page(300, 200, |x, y| {
            let line1 = (20..32).contains(&y);
            let line2 = (60..72).contains(&y) || (75..79).contains(&y) && x % 2 == 0;
            if (50..250).contains(&x) && (line1 || line2) && x % 3 != 0 {
                0
            } else {
                0xFFFFFF
            }
        });
        let lines = cut_lines(&img);
        assert_eq!(lines.len(), 2);
        assert!(lines[0].top < 20 && lines[0].bottom > 31);
        assert!(lines[1].top < 60 && lines[1].bottom > 78);
        assert!(lines[0].left <= 50 && lines[0].right >= 249);
        assert_eq!(lines[0].crop.width(), lines[0].right - lines[0].left);
        assert_eq!(lines[0].crop.height(), lines[0].bottom - lines[0].top);
    }

    #[test]
    fn specks_are_dropped() {
        let img = page(200, 100, |x, y| {
            if (40..42).contains(&y) && (10..60).contains(&x) {
                0
            } else {
                0xFFFFFF
            }
        });
        assert!(cut_lines(&img).is_empty());
    }

    /// One 26-row line of text: ascender, x-height and descender rows, so that the descenders of
    /// one line meet the ascenders of the next when lines are stacked 26 rows apart.
    fn line_ink(x: u32, rel: u32) -> bool {
        if !(40..460).contains(&x) {
            false
        } else if rel < 6 {
            x.is_multiple_of(14)
        } else if rel < 20 {
            !x.is_multiple_of(4)
        } else {
            x.is_multiple_of(17)
        }
    }

    /// `lines` lines starting at row 30, `pitch` rows apart.
    fn dense_page(lines: u32, pitch: u32, height: u32) -> RgbImage {
        page(500, height, |x, y| {
            let on = y >= 30
                && (y - 30) / pitch < lines
                && (y - 30) % pitch < 26
                && line_ink(x, (y - 30) % pitch);
            if on {
                0
            } else {
                0xFFFFFF
            }
        })
    }

    #[test]
    fn touching_lines_are_split() {
        // Five lines with no empty row between them: one band of 130 rows.
        let img = dense_page(5, 26, 400);
        let lines = cut_lines(&img);
        assert_eq!(
            lines.len(),
            5,
            "{:?}",
            lines.iter().map(|l| (l.top, l.bottom)).collect::<Vec<_>>()
        );
        for (i, l) in lines.iter().enumerate() {
            let mid = 30 + 26 * i as u32 + 13;
            assert!(
                l.top <= mid && l.bottom >= mid,
                "line {i} {}..{} misses row {mid}",
                l.top,
                l.bottom
            );
        }
        assert!(lines.windows(2).all(|w| w[0].top < w[1].top));
        // Tight leading is still prose, not a picture (the band is a third of the page).
        assert!(is_text_page(&img));
        // A pair of touching lines among separated ones.
        let mixed = page(500, 300, |x, y| {
            let rel = if (30..56).contains(&y) {
                y - 30
            } else if (100..152).contains(&y) {
                (y - 100) % 26
            } else if (200..226).contains(&y) {
                y - 200
            } else {
                return 0xFFFFFF;
            };
            if line_ink(x, rel) {
                0
            } else {
                0xFFFFFF
            }
        });
        assert_eq!(cut_lines(&mixed).len(), 4);
    }
    #[test]
    fn near_lines_stay_apart_and_a_single_line_stays_whole() {
        // Lines of 12 rows 5 rows apart (a gap far smaller than a line): still one line each.
        let tight = page(400, 300, |x, y| {
            if (y % 17) < 12 && (10..180).contains(&y) && (40..360).contains(&x) && x % 3 != 0 {
                0
            } else {
                0xFFFFFF
            }
        });
        assert_eq!(cut_lines(&tight).len(), 10);
        // One line alone is not cut, however its strokes are shaped.
        assert_eq!(cut_lines(&dense_page(1, 26, 120)).len(), 1);
        assert_eq!(
            cut_lines(&page(300, 120, |x, y| {
                if (30..60).contains(&y) && (20..280).contains(&x) && (x / 5 + y / 5) % 2 == 0 {
                    0
                } else {
                    0xFFFFFF
                }
            }))
            .len(),
            1
        );
    }

    #[test]
    fn tall_ink_block_is_a_picture() {
        // Thin strokes, but one block of ink rows over 10% of the page height.
        let img = page(400, 600, |x, y| {
            if (100..200).contains(&y) && x % 5 == 0 {
                0
            } else {
                0xFFFFFF
            }
        });
        assert!(!is_text_page(&img));
    }
}
