//! DB text detection (PP-OCRv5 / v3 det ONNX, as RapidOCR runs it): resize to a multiple of
//! 32 (limit side), normalize with ImageNet mean/std, threshold the probability map, find boxes,
//! unclip, map back to the image.

use std::path::Path;
use std::sync::Mutex;

use image::{imageops, RgbImage};
use ort::session::Session;
use ort::value::Tensor;

use crate::{runtime, EngineError, Result};

/// A detected text region: four corners clockwise from top-left, in image pixels.
#[derive(Debug, Clone, PartialEq)]
pub struct TextBox {
    pub points: [(f32, f32); 4],
    pub score: f32,
}

impl TextBox {
    /// left, top, right, bottom of the corners.
    pub fn bounds(&self) -> (f32, f32, f32, f32) {
        let xs = self.points.map(|p| p.0);
        let ys = self.points.map(|p| p.1);
        (
            xs.iter().cloned().fold(f32::MAX, f32::min),
            ys.iter().cloned().fold(f32::MAX, f32::min),
            xs.iter().cloned().fold(f32::MIN, f32::max),
            ys.iter().cloned().fold(f32::MIN, f32::max),
        )
    }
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
        Self {
            limit_side_len: 960,
            thresh: 0.3,
            box_thresh: 0.5,
            unclip_ratio: 1.6,
            max_candidates: 1000,
        }
    }
}

pub struct DbDetector {
    session: Mutex<Session>,
    input: String,
    options: DetectorOptions,
}

const MEAN: [f32; 3] = [0.485, 0.456, 0.406];
const STD: [f32; 3] = [0.229, 0.224, 0.225];

impl DbDetector {
    pub fn new(model: &Path, options: DetectorOptions) -> Result<Self> {
        let session = runtime::load_session(model)?;
        let input = session
            .inputs()
            .first()
            .map(|i| i.name().to_string())
            .ok_or_else(|| EngineError::Model("the detector model has no input".into()))?;
        Ok(Self {
            session: Mutex::new(session),
            input,
            options,
        })
    }

    /// Text boxes in reading order (top to bottom, then left to right).
    pub fn detect(&self, image: &RgbImage) -> Result<Vec<TextBox>> {
        let (w, h) = (image.width(), image.height());
        if w < 2 || h < 2 {
            return Ok(Vec::new());
        }
        let (rw, rh) = resized_size(w, h, self.options.limit_side_len);
        let resized = if (rw, rh) == (w, h) {
            image.clone()
        } else {
            imageops::resize(image, rw, rh, imageops::FilterType::Triangle)
        };
        let (rw_u, rh_u) = (rw as usize, rh as usize);
        let plane = rw_u * rh_u;
        let mut data = vec![0f32; 3 * plane];
        for (i, p) in resized.pixels().enumerate() {
            for c in 0..3 {
                data[c * plane + i] = (p.0[c] as f32 / 255.0 - MEAN[c]) / STD[c];
            }
        }
        let tensor = Tensor::from_array(([1usize, 3, rh_u, rw_u], data))?;
        let prob: Vec<f32> = {
            let mut session = self.session.lock().unwrap_or_else(|e| e.into_inner());
            let outputs = session.run(ort::inputs![self.input.as_str() => tensor])?;
            let (shape, values) = outputs[0].try_extract_tensor::<f32>()?;
            if values.len() < plane {
                return Err(EngineError::Model(format!(
                    "unexpected detector output shape {:?}",
                    &**shape
                )));
            }
            values[values.len() - plane..].to_vec()
        };
        let boxes = boxes_from_map(
            &prob,
            rw_u,
            rh_u,
            &self.options,
            (w as f32 / rw as f32, h as f32 / rh as f32),
            (w, h),
        );
        Ok(order_boxes(boxes))
    }
}

/// The size the image is detected at: long side at most `limit`, both sides multiples of 32.
pub fn resized_size(w: u32, h: u32, limit: u32) -> (u32, u32) {
    let long = w.max(h);
    let ratio = if long > limit {
        limit as f64 / long as f64
    } else {
        1.0
    };
    let snap = |v: u32| (((v as f64 * ratio) / 32.0).round() as u32).max(1) * 32;
    (snap(w), snap(h))
}

// -- probability map to boxes -------------------------------------------------------------------

/// A rectangle of any rotation: centre, unit axis `u` (v is its normal), half extents along each.
#[derive(Debug, Clone, Copy)]
struct Rect {
    c: (f64, f64),
    u: (f64, f64),
    a: f64,
    b: f64,
}

impl Rect {
    fn corners(&self) -> [(f64, f64); 4] {
        let v = (-self.u.1, self.u.0);
        let p = |s: f64, t: f64| {
            (
                self.c.0 + self.u.0 * self.a * s + v.0 * self.b * t,
                self.c.1 + self.u.1 * self.a * s + v.1 * self.b * t,
            )
        };
        [p(-1.0, -1.0), p(1.0, -1.0), p(1.0, 1.0), p(-1.0, 1.0)]
    }

    fn contains(&self, x: f64, y: f64) -> bool {
        let (dx, dy) = (x - self.c.0, y - self.c.1);
        let v = (-self.u.1, self.u.0);
        (dx * self.u.0 + dy * self.u.1).abs() <= self.a && (dx * v.0 + dy * v.1).abs() <= self.b
    }
}

fn cross(o: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
    (a.0 - o.0) * (b.1 - o.1) - (a.1 - o.1) * (b.0 - o.0)
}

/// Convex hull (Andrew's monotone chain).
fn convex_hull(mut pts: Vec<(f64, f64)>) -> Vec<(f64, f64)> {
    pts.sort_by(|p, q| p.partial_cmp(q).unwrap_or(std::cmp::Ordering::Equal));
    pts.dedup();
    if pts.len() < 3 {
        return pts;
    }
    let mut hull: Vec<(f64, f64)> = Vec::new();
    for pass in 0..2 {
        let start = hull.len();
        let iter: Box<dyn Iterator<Item = &(f64, f64)>> = if pass == 0 {
            Box::new(pts.iter())
        } else {
            Box::new(pts.iter().rev())
        };
        for &p in iter {
            while hull.len() >= start + 2
                && cross(hull[hull.len() - 2], hull[hull.len() - 1], p) <= 0.0
            {
                hull.pop();
            }
            hull.push(p);
        }
        hull.pop();
    }
    hull
}

/// Minimum-area bounding rectangle of a point set (rotating calipers over the hull's edges).
fn min_area_rect(points: Vec<(f64, f64)>) -> Option<Rect> {
    let hull = convex_hull(points);
    match hull.len() {
        0 => return None,
        1 => {
            return Some(Rect {
                c: hull[0],
                u: (1.0, 0.0),
                a: 0.0,
                b: 0.0,
            })
        }
        _ => {}
    }
    let mut best: Option<(f64, Rect)> = None;
    for i in 0..hull.len() {
        let (p, q) = (hull[i], hull[(i + 1) % hull.len()]);
        let (dx, dy) = (q.0 - p.0, q.1 - p.1);
        let len = dx.hypot(dy);
        if len == 0.0 {
            continue;
        }
        let u = (dx / len, dy / len);
        let v = (-u.1, u.0);
        let (mut umin, mut umax, mut vmin, mut vmax) = (f64::MAX, f64::MIN, f64::MAX, f64::MIN);
        for &(x, y) in &hull {
            let (pu, pv) = (x * u.0 + y * u.1, x * v.0 + y * v.1);
            umin = umin.min(pu);
            umax = umax.max(pu);
            vmin = vmin.min(pv);
            vmax = vmax.max(pv);
        }
        let area = (umax - umin) * (vmax - vmin);
        if best.as_ref().is_none_or(|(a, _)| area < *a - 1e-9) {
            let (cu, cv) = ((umin + umax) / 2.0, (vmin + vmax) / 2.0);
            best = Some((
                area,
                Rect {
                    c: (cu * u.0 + cv * v.0, cu * u.1 + cv * v.1),
                    u,
                    a: (umax - umin) / 2.0,
                    b: (vmax - vmin) / 2.0,
                },
            ));
        }
    }
    best.map(|(_, r)| r)
}

/// 8-connected components of `mask`: each as the hull candidates (row extremes) and pixel count.
fn components(mask: &[bool], w: usize, h: usize) -> Vec<(Vec<(f64, f64)>, usize)> {
    let mut seen = vec![false; mask.len()];
    let mut out = Vec::new();
    let mut stack: Vec<usize> = Vec::new();
    for start in 0..mask.len() {
        if !mask[start] || seen[start] {
            continue;
        }
        seen[start] = true;
        stack.push(start);
        // Per-row extremes (min x, max x), keyed by y.
        let mut rows: std::collections::BTreeMap<usize, (usize, usize)> =
            std::collections::BTreeMap::new();
        let mut count = 0usize;
        while let Some(i) = stack.pop() {
            let (x, y) = (i % w, i / w);
            count += 1;
            let e = rows.entry(y).or_insert((x, x));
            e.0 = e.0.min(x);
            e.1 = e.1.max(x);
            for dy in -1i64..=1 {
                for dx in -1i64..=1 {
                    let (nx, ny) = (x as i64 + dx, y as i64 + dy);
                    if nx < 0 || ny < 0 || nx >= w as i64 || ny >= h as i64 {
                        continue;
                    }
                    let j = ny as usize * w + nx as usize;
                    if mask[j] && !seen[j] {
                        seen[j] = true;
                        stack.push(j);
                    }
                }
            }
        }
        let mut pts = Vec::with_capacity(rows.len() * 2);
        for (y, (x0, x1)) in rows {
            pts.push((x0 as f64, y as f64));
            pts.push((x1 as f64, y as f64));
        }
        out.push((pts, count));
    }
    out
}

/// Boxes from a DB probability map (`w` x `h`), mapped back to the image by `scale`.
fn boxes_from_map(
    prob: &[f32],
    w: usize,
    h: usize,
    o: &DetectorOptions,
    scale: (f32, f32),
    size: (u32, u32),
) -> Vec<TextBox> {
    let mask: Vec<bool> = prob.iter().map(|&p| p > o.thresh).collect();
    let mut comps = components(&mask, w, h);
    // Biggest first so the candidate limit drops specks, not text.
    comps.sort_by_key(|c| std::cmp::Reverse(c.1));
    comps.truncate(o.max_candidates);
    let mut boxes = Vec::new();
    for (pts, _) in comps {
        let Some(rect) = min_area_rect(pts) else {
            continue;
        };
        if (2.0 * rect.a).min(2.0 * rect.b) < 3.0 {
            continue;
        }
        // Box score: mean probability inside the rectangle.
        let corners = rect.corners();
        let x0 = corners
            .iter()
            .map(|p| p.0)
            .fold(f64::MAX, f64::min)
            .floor()
            .max(0.0) as usize;
        let x1 = (corners
            .iter()
            .map(|p| p.0)
            .fold(f64::MIN, f64::max)
            .ceil()
            .max(0.0) as usize)
            .min(w - 1);
        let y0 = corners
            .iter()
            .map(|p| p.1)
            .fold(f64::MAX, f64::min)
            .floor()
            .max(0.0) as usize;
        let y1 = (corners
            .iter()
            .map(|p| p.1)
            .fold(f64::MIN, f64::max)
            .ceil()
            .max(0.0) as usize)
            .min(h - 1);
        let (mut sum, mut n) = (0f64, 0usize);
        for y in y0..=y1 {
            for x in x0..=x1 {
                if rect.contains(x as f64, y as f64) {
                    sum += prob[y * w + x] as f64;
                    n += 1;
                }
            }
        }
        let score = if n == 0 { 0.0 } else { (sum / n as f64) as f32 };
        if score < o.box_thresh {
            continue;
        }
        // Unclip: grow by area * ratio / perimeter on every side (the offset of a rectangle).
        let (side_a, side_b) = (2.0 * rect.a, 2.0 * rect.b);
        let d = side_a * side_b * o.unclip_ratio as f64 / (2.0 * (side_a + side_b));
        let grown = Rect {
            a: rect.a + d,
            b: rect.b + d,
            ..rect
        };
        if (2.0 * grown.a).min(2.0 * grown.b) < 5.0 {
            continue;
        }
        let pts = order_corners(grown.corners());
        let mut points = [(0f32, 0f32); 4];
        for (k, p) in pts.iter().enumerate() {
            points[k] = (
                ((p.0 as f32) * scale.0).clamp(0.0, size.0 as f32 - 1.0),
                ((p.1 as f32) * scale.1).clamp(0.0, size.1 as f32 - 1.0),
            );
        }
        boxes.push(TextBox { points, score });
    }
    boxes
}

/// Corners as top-left, top-right, bottom-right, bottom-left.
fn order_corners(mut p: [(f64, f64); 4]) -> [(f64, f64); 4] {
    p.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (mut left, mut right) = ([p[0], p[1]], [p[2], p[3]]);
    left.sort_by(|a, b| a.1.total_cmp(&b.1));
    right.sort_by(|a, b| a.1.total_cmp(&b.1));
    [left[0], right[0], right[1], left[1]]
}

// -- reading order ------------------------------------------------------------------------------

/// Group boxes into text lines: boxes that overlap vertically (by at least half the shorter
/// one's height) share a line. Lines come top to bottom, each line's boxes left to right.
/// Returns indices into `boxes`.
pub fn group_into_lines(boxes: &[TextBox]) -> Vec<Vec<usize>> {
    struct Group {
        members: Vec<usize>,
        top: f32,
        bottom: f32,
    }
    let bounds: Vec<_> = boxes.iter().map(|b| b.bounds()).collect();
    let mut order: Vec<usize> = (0..boxes.len()).collect();
    order.sort_by(|&a, &b| {
        bounds[a]
            .1
            .total_cmp(&bounds[b].1)
            .then(bounds[a].0.total_cmp(&bounds[b].0))
    });
    let mut groups: Vec<Group> = Vec::new();
    for i in order {
        let (_, top, _, bottom) = bounds[i];
        let height = (bottom - top).max(1.0);
        let mut best: Option<(usize, f32)> = None;
        for (g, group) in groups.iter().enumerate() {
            let overlap = bottom.min(group.bottom) - top.max(group.top);
            let shorter = height.min((group.bottom - group.top).max(1.0));
            if overlap >= 0.5 * shorter && best.is_none_or(|(_, o)| overlap > o) {
                best = Some((g, overlap));
            }
        }
        match best {
            Some((g, _)) => {
                let group = &mut groups[g];
                let n = group.members.len() as f32;
                group.top = (group.top * n + top) / (n + 1.0);
                group.bottom = (group.bottom * n + bottom) / (n + 1.0);
                group.members.push(i);
            }
            None => groups.push(Group {
                members: vec![i],
                top,
                bottom,
            }),
        }
    }
    groups.sort_by(|a, b| a.top.total_cmp(&b.top));
    groups
        .into_iter()
        .map(|mut g| {
            g.members
                .sort_by(|&a, &b| bounds[a].0.total_cmp(&bounds[b].0));
            g.members
        })
        .collect()
}

/// Boxes in reading order: [`group_into_lines`] flattened.
pub fn order_boxes(boxes: Vec<TextBox>) -> Vec<TextBox> {
    let order: Vec<usize> = group_into_lines(&boxes).into_iter().flatten().collect();
    order.into_iter().map(|i| boxes[i].clone()).collect()
}

// -- cropping -----------------------------------------------------------------------------------

/// Homography mapping the unit-corner rectangle `(0,0),(w,0),(w,h),(0,h)` onto `dst` points
/// (solved as in `cv2.getPerspectiveTransform`), as `[h11..h32]` with `h33 = 1`.
fn homography(w: f64, h: f64, dst: &[(f64, f64); 4]) -> Option<[f64; 8]> {
    let src = [(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)];
    let mut m = [[0f64; 9]; 8];
    for i in 0..4 {
        let (x, y) = src[i];
        let (u, v) = dst[i];
        m[2 * i] = [x, y, 1.0, 0.0, 0.0, 0.0, -x * u, -y * u, u];
        m[2 * i + 1] = [0.0, 0.0, 0.0, x, y, 1.0, -x * v, -y * v, v];
    }
    for col in 0..8 {
        let pivot = (col..8).max_by(|&a, &b| m[a][col].abs().total_cmp(&m[b][col].abs()))?;
        if m[pivot][col].abs() < 1e-12 {
            return None;
        }
        m.swap(col, pivot);
        for row in 0..8 {
            if row != col {
                let f = m[row][col] / m[col][col];
                for k in col..9 {
                    m[row][k] -= f * m[col][k];
                }
            }
        }
    }
    let mut out = [0f64; 8];
    for i in 0..8 {
        out[i] = m[i][8] / m[i][i];
    }
    Some(out)
}

fn sample(image: &RgbImage, x: f64, y: f64) -> [u8; 3] {
    let (w, h) = (image.width() as usize, image.height() as usize);
    let x = x.clamp(0.0, (w - 1) as f64);
    let y = y.clamp(0.0, (h - 1) as f64);
    let (x0, y0) = (x as usize, y as usize);
    let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
    let (fx, fy) = (x - x0 as f64, y - y0 as f64);
    let raw = image.as_raw();
    let px = |xx: usize, yy: usize, c: usize| raw[(yy * w + xx) * 3 + c] as f64;
    let mut out = [0u8; 3];
    for (c, o) in out.iter_mut().enumerate() {
        let v = (px(x0, y0, c) * (1.0 - fx) + px(x1, y0, c) * fx) * (1.0 - fy)
            + (px(x0, y1, c) * (1.0 - fx) + px(x1, y1, c) * fx) * fy;
        *o = v.round().clamp(0.0, 255.0) as u8;
    }
    out
}

/// The box's region cut out and straightened (perspective crop), rotated upright when it is
/// much taller than wide (vertical text).
pub fn crop_box(image: &RgbImage, b: &TextBox) -> RgbImage {
    let p = b.points.map(|(x, y)| (x as f64, y as f64));
    let dist = |a: (f64, f64), c: (f64, f64)| (a.0 - c.0).hypot(a.1 - c.1);
    let w = dist(p[0], p[1]).max(dist(p[3], p[2])).floor().max(1.0);
    let h = dist(p[0], p[3]).max(dist(p[1], p[2])).floor().max(1.0);
    let (wi, hi) = (w as u32, h as u32);
    if image.width() == 0 || image.height() == 0 {
        return RgbImage::new(wi, hi);
    }
    let out = match homography(w, h, &p) {
        Some(hm) => RgbImage::from_fn(wi, hi, |x, y| {
            let (x, y) = (x as f64, y as f64);
            let den = hm[6] * x + hm[7] * y + 1.0;
            let sx = (hm[0] * x + hm[1] * y + hm[2]) / den;
            let sy = (hm[3] * x + hm[4] * y + hm[5]) / den;
            image::Rgb(sample(image, sx, sy))
        }),
        None => {
            let (l, t, r, bt) = b.bounds();
            imageops::crop_imm(
                image,
                l as u32,
                t as u32,
                ((r - l) as u32).max(1),
                ((bt - t) as u32).max(1),
            )
            .to_image()
        }
    };
    if out.height() as f64 >= 1.5 * out.width() as f64 {
        imageops::rotate270(&out)
    } else {
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect_box(l: f32, t: f32, r: f32, b: f32) -> TextBox {
        TextBox {
            points: [(l, t), (r, t), (r, b), (l, b)],
            score: 0.9,
        }
    }

    #[test]
    fn size_is_multiple_of_32_and_limited() {
        assert_eq!(resized_size(100, 50, 960), (96, 64));
        let (w, h) = resized_size(4000, 2000, 960);
        assert!(w <= 960 + 16 && w % 32 == 0 && h % 32 == 0);
        assert_eq!((w, h), (960, 480));
        assert_eq!(resized_size(5, 5, 960), (32, 32));
    }

    #[test]
    fn min_rect_of_axis_aligned_blob() {
        let pts: Vec<(f64, f64)> = (10..=50)
            .flat_map(|x| (20..=30).map(move |y| (x as f64, y as f64)))
            .collect();
        let r = min_area_rect(pts).unwrap();
        assert!((2.0 * r.a.max(r.b) - 40.0).abs() < 1e-6);
        assert!((2.0 * r.a.min(r.b) - 10.0).abs() < 1e-6);
        assert!((r.c.0 - 30.0).abs() < 1e-6 && (r.c.1 - 25.0).abs() < 1e-6);
    }

    #[test]
    fn min_rect_of_rotated_blob() {
        // A 60x10 bar rotated 30 degrees.
        let (s, c) = (
            30f64.to_radians().sin_cos().0,
            30f64.to_radians().sin_cos().1,
        );
        let mut pts = Vec::new();
        for i in 0..=60 {
            for j in 0..=10 {
                let (x, y) = (i as f64 - 30.0, j as f64 - 5.0);
                pts.push((100.0 + x * c - y * s, 100.0 + x * s + y * c));
            }
        }
        let r = min_area_rect(pts).unwrap();
        assert!((2.0 * r.a.max(r.b) - 60.0).abs() < 0.5, "{r:?}");
        assert!((2.0 * r.a.min(r.b) - 10.0).abs() < 0.5, "{r:?}");
    }

    #[test]
    fn boxes_from_a_synthetic_map() {
        let (w, h) = (128usize, 96usize);
        let mut prob = vec![0.0f32; w * h];
        for y in 20..32 {
            for x in 10..100 {
                prob[y * w + x] = 0.9;
            }
        }
        for y in 60..70 {
            for x in 30..60 {
                prob[y * w + x] = 0.8;
            }
        }
        // A weak blob below box_thresh and a hairline.
        for y in 80..90 {
            for x in 5..20 {
                prob[y * w + x] = 0.35;
            }
        }
        for x in 0..120 {
            prob[5 * w + x] = 0.9;
        }
        let o = DetectorOptions::default();
        let boxes = boxes_from_map(&prob, w, h, &o, (1.0, 1.0), (w as u32, h as u32));
        let boxes = order_boxes(boxes);
        assert_eq!(boxes.len(), 2, "{boxes:?}");
        let (l, t, r, b) = boxes[0].bounds();
        // 12 high text grows by area*1.6/perimeter on every side.
        assert!(
            l < 10.0 && r > 99.0 && t < 20.0 && b > 31.0,
            "{:?}",
            boxes[0]
        );
        assert!(boxes[0].score > 0.85);
        assert!(boxes[1].bounds().1 > boxes[0].bounds().3);
    }

    #[test]
    fn lines_group_by_vertical_overlap() {
        let boxes = vec![
            rect_box(200.0, 12.0, 300.0, 32.0),
            rect_box(10.0, 10.0, 100.0, 30.0),
            rect_box(10.0, 60.0, 100.0, 80.0),
            rect_box(120.0, 14.0, 180.0, 36.0),
        ];
        let groups = group_into_lines(&boxes);
        assert_eq!(groups, vec![vec![1, 3, 0], vec![2]]);
    }

    #[test]
    fn crop_straightens_and_rotates_vertical_text() {
        let img = RgbImage::from_fn(100, 100, |x, y| image::Rgb([x as u8 * 2, y as u8 * 2, 0]));
        let c = crop_box(&img, &rect_box(10.0, 20.0, 50.0, 30.0));
        assert_eq!((c.width(), c.height()), (40, 10));
        assert_eq!(c.get_pixel(0, 0).0, [20, 40, 0]);
        assert_eq!(c.get_pixel(5, 3).0, [30, 46, 0]);
        // A tall box is turned on its side: 10 wide, 40 high becomes 40 wide, 10 high.
        let v = crop_box(&img, &rect_box(10.0, 20.0, 20.0, 60.0));
        assert_eq!((v.width(), v.height()), (40, 10));
        // Counter-clockwise: the top-left of the source ends at the bottom-left.
        assert_eq!(v.get_pixel(0, 9).0, [20, 40, 0]);
        // A rotated quad (45 degrees) becomes upright.
        let q = TextBox {
            points: [(50.0, 20.0), (70.0, 40.0), (56.0, 54.0), (36.0, 34.0)],
            score: 1.0,
        };
        let c = crop_box(&img, &q);
        assert!(
            (c.width() as i32 - 28).abs() <= 1 && (c.height() as i32 - 19).abs() <= 1,
            "{}x{}",
            c.width(),
            c.height()
        );
    }
}
