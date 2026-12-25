//! Bitmap loading and outline tracing.
//!
//! [`load`] decodes PNG, JPEG, WebP, BMP or GIF (first frame) to greyscale, compositing any
//! transparency onto white. [`trace`] turns the dark areas of a greyscale image into closed
//! outlines in millimetres.
//!
//! The tracer is a port of draw.html's (`buildInkField`, `traceMarchingSquares`,
//! `refineContour`, `finalizeContour`, draw.html:1615-1838), the best of the three in
//! GORDIX Studio: marching squares on the grey levels place each edge between pixels with
//! sub-pixel accuracy, real corners are detected and pinned, Taubin smoothing removes the
//! pixel staircase without shrinking curves, and a curvature-adaptive Douglas-Peucker pass
//! keeps straight edges to their end points. CNC.html and vc.html used a Moore-neighbour
//! trace of pixel centres with Laplacian smoothing instead (CNC.html:346-360, 1041-1079),
//! which loses half a pixel at every edge and rounds corners.
//!
//! Outer outlines are counter-clockwise and holes clockwise (Y up). The image's bottom-left
//! corner is the origin; one pixel is [`TraceOptions::scale`] wide.

use std::io::Cursor;

use beltcam_core::{Diagnostic, Diagnostics, Drawing, DrawingPath, Point};
use image::GrayImage;
use serde::{Deserialize, Serialize};

use crate::error::ImportError;
use crate::util::{MAX_POINTS, finish_path, js_round, warn_if_empty};

/// Largest image side accepted by [`load`], in pixels.
pub const MAX_SIDE: u32 = 16_384;
/// Largest image accepted by [`load`], in pixels (width × height).
pub const MAX_PIXELS: u64 = 64_000_000;

/// How big one pixel is in the traced drawing.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum TraceScale {
    /// Millimetres per pixel.
    MmPerPixel(f64),
    /// Width of the whole image in mm (GORDIX Studio's "Output Width").
    TargetWidth(f64),
}

impl Default for TraceScale {
    fn default() -> Self {
        TraceScale::TargetWidth(100.0)
    }
}

/// Options for [`trace`]. Defaults equal draw.html's.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TraceOptions {
    /// Pixels darker than this grey level (0 = black, 255 = white) are ink. Default 128.
    pub threshold: u8,
    /// Outlines enclosing less than this many square pixels are dropped as noise (holes
    /// too). Default 8, which removes a 2 × 2 speck; draw.html's 10 px noise slider measured
    /// perimeter instead.
    pub min_area_px: f64,
    /// Smoothing level 0 (none) to 6 (most). Default 3. Higher levels round small details;
    /// real corners stay sharp at every level.
    pub smoothing: u8,
    /// Douglas-Peucker tolerance in pixels. `None` uses draw.html's rule: 0.35 px without
    /// smoothing, else the larger of 0.08 px and 0.02 mm.
    pub simplify_px: Option<f64>,
    /// Size of a pixel in the output. Default: the image is 100 mm wide.
    pub scale: TraceScale,
}

impl Default for TraceOptions {
    fn default() -> Self {
        Self { threshold: 128, min_area_px: 8.0, smoothing: 3, simplify_px: None, scale: TraceScale::default() }
    }
}

/// Decodes an image to greyscale (luma 0.299 R + 0.587 G + 0.114 B), compositing
/// transparent pixels onto white. Corrupt, truncated or oversized images return
/// [`ImportError::Image`].
pub fn load(bytes: &[u8]) -> Result<GrayImage, ImportError> {
    let (w, h) = reader(bytes)?.into_dimensions().map_err(|e| ImportError::Image(e.to_string()))?;
    if u64::from(w) * u64::from(h) > MAX_PIXELS {
        return Err(ImportError::Image(format!("the image is {w} × {h} pixels; the limit is {MAX_PIXELS} pixels")));
    }
    let img = reader(bytes)?.decode().map_err(|e| ImportError::Image(e.to_string()))?;
    let rgba = img.to_rgba8();
    let mut out = GrayImage::new(rgba.width(), rgba.height());
    for (o, p) in out.pixels_mut().zip(rgba.pixels()) {
        let [r, g, b, a] = p.0;
        let alpha = f64::from(a) / 255.0;
        let lum = f64::from(r) * 0.299 + f64::from(g) * 0.587 + f64::from(b) * 0.114;
        o.0[0] = (lum * alpha + 255.0 * (1.0 - alpha)).round().clamp(0.0, 255.0) as u8;
    }
    Ok(out)
}

/// An image reader for `bytes` with the format guessed from the content and size limits set.
fn reader(bytes: &[u8]) -> Result<image::ImageReader<Cursor<&[u8]>>, ImportError> {
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| ImportError::Image(e.to_string()))?;
    if reader.format().is_none() {
        return Err(ImportError::Image("not a PNG, JPEG, WebP, BMP or GIF image".into()));
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    reader.limits(limits);
    Ok(reader)
}

/// Traces the ink (pixels darker than the threshold) of `img` into closed outlines in mm.
pub fn trace(img: &GrayImage, opts: &TraceOptions) -> Drawing {
    let (w, h) = img.dimensions();
    let mut diags = Diagnostics::new();
    let mm_per_px = match opts.scale {
        TraceScale::MmPerPixel(s) if s.is_finite() && s > 0.0 => s,
        TraceScale::TargetWidth(t) if t.is_finite() && t > 0.0 && w > 0 => t / f64::from(w),
        other => {
            diags.push(
                Diagnostic::warning(
                    "import.raster.bad_scale",
                    "The image scale must be a positive number; made the image 100 mm wide.",
                )
                .arg("scale", format!("{other:?}")),
            );
            100.0 / f64::from(w.max(1))
        }
    };
    let mut d = Drawing { paths: Vec::new(), source_units: None, diagnostics: diags };
    if w == 0 || h == 0 {
        warn_if_empty(&mut d);
        return d;
    }
    let level = opts.smoothing.min(6);
    let eps = match opts.simplify_px {
        Some(e) if e.is_finite() && e >= 0.0 => e,
        _ if level == 0 => 0.35,
        _ => (0.02 / mm_per_px).max(0.08),
    };
    let field = InkField { img, w: w as usize + 2, h: h as usize + 2, threshold: f64::from(opts.threshold) };
    let mut points = 0usize;
    let mut too_large = false;
    let img_h = f64::from(h);
    field.trace(|raw| {
        if ring_area(&raw) < opts.min_area_px {
            return true;
        }
        let ring = finalize_ring(refine_ring(raw, level), eps);
        if ring.len() < 3 {
            return true;
        }
        points += ring.len();
        if points > MAX_POINTS {
            too_large = true;
            return false;
        }
        // Canvas pixels (Y down) -> mm (Y up). Reverse, keeping the start point, so outer
        // outlines are counter-clockwise.
        let n = ring.len();
        let mm: Vec<Point> =
            (0..n).map(|i| ring[(n - i) % n]).map(|p| Point::new(p.x * mm_per_px, (img_h - p.y) * mm_per_px)).collect();
        if let Ok(path) = finish_path(mm, true) {
            d.paths.push(DrawingPath { path, layer: String::new(), color: None });
        }
        true
    });
    if too_large {
        d.diagnostics.push(
            Diagnostic::error(
                "import.too_large",
                format!("The trace has more than {MAX_POINTS} points; the rest was not imported."),
            )
            .arg("max", MAX_POINTS),
        );
    }
    warn_if_empty(&mut d);
    d
}

// ---------------------------------------------------------------- marching squares

/// The "ink field" of draw.html:1615-1628: `threshold − grey` inside the image (positive is
/// ink) and a border of paper (`−max(1, threshold)`) one pixel wide around it, computed on
/// demand instead of stored.
struct InkField<'a> {
    img: &'a GrayImage,
    /// Grid size including the border.
    w: usize,
    h: usize,
    threshold: f64,
}

const T: u8 = 0;
const R: u8 = 1;
const B: u8 = 2;
const L: u8 = 3;

impl InkField<'_> {
    fn at(&self, gx: usize, gy: usize) -> f64 {
        if gx == 0 || gy == 0 || gx + 1 >= self.w || gy + 1 >= self.h {
            return -self.threshold.max(1.0);
        }
        // In bounds: 1 <= gx <= w-2 maps to pixel 0..width-1.
        self.threshold - f64::from(self.img.get_pixel((gx - 1) as u32, (gy - 1) as u32).0[0])
    }
    fn at_index(&self, i: usize) -> f64 {
        self.at(i % self.w, i / self.w)
    }

    /// Directed segments (start edge key, end edge key) in cell `i`, ink on the right of the
    /// direction of travel (draw.html:1631-1657).
    fn cell_segments(&self, i: usize) -> ([(usize, usize); 2], usize) {
        let (x, y) = (i % self.w, i / self.w);
        let v0 = self.at(x, y);
        let v1 = self.at(x + 1, y);
        let v2 = self.at(x + 1, y + 1);
        let v3 = self.at(x, y + 1);
        let c = (v0 > 0.0) as u8 | ((v1 > 0.0) as u8) << 1 | ((v2 > 0.0) as u8) << 2 | ((v3 > 0.0) as u8) << 3;
        let key = |e: u8| match e {
            T => 2 * i,
            R => 2 * (i + 1) + 1,
            B => 2 * (i + self.w),
            _ => 2 * i + 1,
        };
        let center_ink = (v0 + v1 + v2 + v3) > 0.0;
        let segs: &[(u8, u8)] = match c {
            1 => &[(T, L)],
            2 => &[(R, T)],
            3 => &[(R, L)],
            4 => &[(B, R)],
            5 if center_ink => &[(T, R), (B, L)],
            5 => &[(T, L), (B, R)],
            6 => &[(B, T)],
            7 => &[(B, L)],
            8 => &[(L, B)],
            9 => &[(T, B)],
            10 if center_ink => &[(L, T), (R, B)],
            10 => &[(R, T), (L, B)],
            11 => &[(R, B)],
            12 => &[(L, R)],
            13 => &[(T, R)],
            14 => &[(L, T)],
            _ => &[],
        };
        let mut out = [(0, 0); 2];
        for (o, &(s, e)) in out.iter_mut().zip(segs) {
            *o = (key(s), key(e));
        }
        (out, segs.len())
    }

    /// The segment that starts at edge `k`, found in one of the two cells beside the edge.
    fn next(&self, k: usize) -> Option<usize> {
        let e = k / 2;
        let (gx, gy) = (e % self.w, e / self.w);
        let cells: [Option<usize>; 2] = if k % 2 == 0 {
            // Horizontal edge from grid point e to e+1: top of cell e, bottom of cell e-W.
            let below = (gx + 1 < self.w && gy + 1 < self.h).then_some(e);
            let above = (gx + 1 < self.w && gy >= 1).then(|| e - self.w);
            [below, above]
        } else {
            // Vertical edge from grid point e to e+W: left of cell e, right of cell e-1.
            let right = (gx + 1 < self.w && gy + 1 < self.h).then_some(e);
            let left = (gx >= 1 && gy + 1 < self.h).then(|| e - 1);
            [right, left]
        };
        for cell in cells.into_iter().flatten() {
            let (segs, n) = self.cell_segments(cell);
            if let Some(&(_, end)) = segs[..n].iter().find(|(s, _)| *s == k) {
                return Some(end);
            }
        }
        None
    }

    /// Where the field crosses zero on edge `k`, in canvas pixels (the image spans 0..width).
    fn pos(&self, k: usize) -> Point {
        let vert = k % 2 == 1;
        let idx = k / 2;
        let (x, y) = ((idx % self.w) as f64, (idx / self.w) as f64);
        let va = self.at_index(idx);
        let vb = if vert { self.at_index(idx + self.w) } else { self.at_index(idx + 1) };
        let t = va / (va - vb);
        if vert { Point::new(x - 0.5, y + t - 0.5) } else { Point::new(x + t - 0.5, y - 0.5) }
    }

    /// Calls `ring` with every closed loop, in draw.html's order. Stops when it returns false.
    fn trace(&self, mut ring: impl FnMut(Vec<Point>) -> bool) {
        let mut used = vec![0u64; (2 * self.w * self.h).div_ceil(64)];
        let is_used = |u: &[u64], k: usize| u[k / 64] >> (k % 64) & 1 == 1;
        for y in 0..self.h - 1 {
            for x in 0..self.w - 1 {
                let (segs, n) = self.cell_segments(y * self.w + x);
                for &(start, _) in &segs[..n] {
                    if is_used(&used, start) {
                        continue;
                    }
                    let mut pts = Vec::new();
                    let mut k = start;
                    loop {
                        if is_used(&used, k) {
                            break;
                        }
                        let Some(nk) = self.next(k) else { break };
                        pts.push(self.pos(k));
                        used[k / 64] |= 1 << (k % 64);
                        k = nk;
                    }
                    if pts.len() >= 3 && k == start && !ring(pts) {
                        return;
                    }
                }
            }
        }
    }
}

fn ring_area(p: &[Point]) -> f64 {
    let n = p.len();
    (0..n).map(|i| p[i].cross(p[(i + 1) % n])).sum::<f64>().abs() * 0.5
}

// ---------------------------------------------------------------- refinement (closed rings)

/// Taubin iterations per smoothing level (draw.html:1798).
const SMOOTH_ITERS: [usize; 7] = [0, 6, 12, 22, 36, 60, 100];
const STEP: f64 = 0.75;

fn ring_length(p: &[Point]) -> f64 {
    let n = p.len();
    if n < 2 {
        return 0.0;
    }
    (0..n).map(|i| p[i].distance(p[(i + 1) % n])).sum()
}

fn hypot(a: Point, b: Point) -> f64 {
    (b.x - a.x).hypot(b.y - a.y)
}

/// Equal arc-length resampling of a closed ring (draw.html:1668-1691).
fn resample_ring(pts: &[Point], step: f64) -> Vec<Point> {
    let mut src = pts.to_vec();
    src.push(pts[0]);
    let total_len: f64 = src.windows(2).map(|s| hypot(s[0], s[1])).sum();
    if total_len < 1e-9 {
        return pts.to_vec();
    }
    let count = js_round(total_len / step).max(8.0) as usize;
    let ds = total_len / count as f64;
    let mut out = Vec::with_capacity(count);
    let (mut seg, mut seg_start) = (0usize, 0.0);
    let mut seg_len = hypot(src[0], src[1]);
    for k in 0..count {
        let target = k as f64 * ds;
        while seg < src.len() - 2 && seg_start + seg_len < target {
            seg_start += seg_len;
            seg += 1;
            seg_len = hypot(src[seg], src[seg + 1]);
        }
        let r = if seg_len > 0.0 { ((target - seg_start) / seg_len).clamp(0.0, 1.0) } else { 0.0 };
        out.push(Point::new(
            src[seg].x + (src[seg + 1].x - src[seg].x) * r,
            src[seg].y + (src[seg + 1].y - src[seg].y) * r,
        ));
    }
    out
}

/// One Laplacian step of strength `f` on a closed ring (draw.html:1693-1702).
fn laplacian_pass(xs: &[f64], ys: &[f64], nx: &mut [f64], ny: &mut [f64], f: f64, pinned: Option<&[bool]>) {
    let n = xs.len();
    nx.copy_from_slice(xs);
    ny.copy_from_slice(ys);
    for i in 0..n {
        if pinned.is_some_and(|p| p[i]) {
            continue;
        }
        let a = if i == 0 { n - 1 } else { i - 1 };
        let b = if i == n - 1 { 0 } else { i + 1 };
        nx[i] = xs[i] + f * ((xs[a] + xs[b]) * 0.5 - xs[i]);
        ny[i] = ys[i] + f * ((ys[a] + ys[b]) * 0.5 - ys[i]);
    }
}

/// Finds real corners (turn > 40° at two scales) so smoothing does not round them
/// (draw.html:1705-1742).
fn detect_corners(pts: &[Point], step: f64) -> Vec<bool> {
    let n = pts.len();
    let mut pinned = vec![false; n];
    let k = js_round(4.0 / step).max(3.0) as usize;
    let k2 = js_round(k as f64 / 2.0).max(2.0) as usize;
    if n < 3 * k {
        return pinned;
    }
    let mut xs: Vec<f64> = pts.iter().map(|p| p.x).collect();
    let mut ys: Vec<f64> = pts.iter().map(|p| p.y).collect();
    let (mut nx, mut ny) = (vec![0.0; n], vec![0.0; n]);
    for _ in 0..6 {
        laplacian_pass(&xs, &ys, &mut nx, &mut ny, 0.5, None);
        std::mem::swap(&mut xs, &mut nx);
        std::mem::swap(&mut ys, &mut ny);
    }
    let wrap = |i: isize| i.rem_euclid(n as isize) as usize;
    let turn = |i: usize, a: usize| {
        let (p, q) = (wrap(i as isize - a as isize), wrap(i as isize + a as isize));
        let (ax, ay, bx, by) = (xs[i] - xs[p], ys[i] - ys[p], xs[q] - xs[i], ys[q] - ys[i]);
        let (la, lb) = (ax.hypot(ay), bx.hypot(by));
        if la < 1e-9 || lb < 1e-9 {
            return 0.0;
        }
        ((ax * bx + ay * by) / (la * lb)).clamp(-1.0, 1.0).acos()
    };
    let thr = 40.0 * std::f64::consts::PI / 180.0;
    let t: Vec<f32> = (0..n)
        .map(|i| {
            let a = turn(i, k);
            if a > thr && turn(i, k2) > 0.55 * a { a as f32 } else { 0.0 }
        })
        .collect();
    for i in 0..n {
        if t[i] == 0.0 {
            continue;
        }
        let is_max = (-(k as isize)..=k as isize).filter(|&d| d != 0).all(|d| {
            let j = wrap(i as isize + d);
            !(t[j] > t[i] || (t[j] == t[i] && d < 0))
        });
        pinned[i] = is_max;
    }
    pinned
}

/// Moves each pinned corner to the intersection of the straight runs on either side
/// (draw.html:1745-1762).
fn snap_corners(pts: &mut [Point], pinned: &[bool]) {
    let n = pts.len();
    let (a, b) = (3isize, 7isize);
    if n < 2 * b as usize + 2 {
        return;
    }
    for i in 0..n {
        if !pinned[i] {
            continue;
        }
        let get = |p: &[Point], j: isize| p[j.rem_euclid(n as isize) as usize];
        let ii = i as isize;
        let (p1, p2, q1, q2) = (get(pts, ii - b), get(pts, ii - a), get(pts, ii + a), get(pts, ii + b));
        let (d1x, d1y, d2x, d2y) = (p2.x - p1.x, p2.y - p1.y, q2.x - q1.x, q2.y - q1.y);
        let den = d1x * d2y - d1y * d2x;
        let (l1, l2) = (d1x.hypot(d1y), d2x.hypot(d2y));
        if l1 < 1e-6 || l2 < 1e-6 || den.abs() / (l1 * l2) < 0.3 {
            continue;
        }
        let t = ((q1.x - p1.x) * d2y - (q1.y - p1.y) * d2x) / den;
        let x = Point::new(p1.x + d1x * t, p1.y + d1y * t);
        if (x.x - pts[i].x).hypot(x.y - pts[i].y) < 2.5 {
            pts[i] = x;
        }
    }
}

/// Taubin λ|μ smoothing, results rounded to 0.001 px (draw.html:1765-1777).
fn taubin(pts: &[Point], pinned: &[bool], iters: usize) -> Vec<Point> {
    let n = pts.len();
    if n < 3 || iters == 0 {
        return pts.to_vec();
    }
    let mut xs: Vec<f64> = pts.iter().map(|p| p.x).collect();
    let mut ys: Vec<f64> = pts.iter().map(|p| p.y).collect();
    let (mut nx, mut ny) = (vec![0.0; n], vec![0.0; n]);
    for _ in 0..iters {
        for f in [0.5, -0.53] {
            laplacian_pass(&xs, &ys, &mut nx, &mut ny, f, Some(pinned));
            std::mem::swap(&mut xs, &mut nx);
            std::mem::swap(&mut ys, &mut ny);
        }
    }
    xs.iter()
        .zip(&ys)
        .map(|(&x, &y)| Point::new(js_round(x * 1000.0) / 1000.0, js_round(y * 1000.0) / 1000.0))
        .collect()
}

/// Resample → pin corners → Taubin (draw.html:1801-1815), for a closed ring.
fn refine_ring(mut pts: Vec<Point>, level: u8) -> Vec<Point> {
    if pts.len() > 1 && pts.first() == pts.last() {
        pts.pop();
    }
    if pts.len() < 3 || level == 0 {
        return pts;
    }
    let mut pts = resample_ring(&pts, STEP);
    // Tiny shapes (dots) skip corner detection so a small circle does not become a diamond.
    let pinned = if ring_length(&pts) < 30.0 { vec![false; pts.len()] } else { detect_corners(&pts, STEP) };
    snap_corners(&mut pts, &pinned);
    taubin(&pts, &pinned, SMOOTH_ITERS[level as usize])
}

/// Squared distance from `p` to segment `a`-`b` (draw.html:1501-1509).
fn seg_dist_sq(p: Point, a: Point, b: Point) -> f64 {
    let (mut x, mut y) = (a.x, a.y);
    let (dx, dy) = (b.x - x, b.y - y);
    if dx != 0.0 || dy != 0.0 {
        let t = ((p.x - x) * dx + (p.y - y) * dy) / (dx * dx + dy * dy);
        if t > 1.0 {
            x = b.x;
            y = b.y;
        } else if t > 0.0 {
            x += dx * t;
            y += dy * t;
        }
    }
    (p.x - x).powi(2) + (p.y - y).powi(2)
}

/// Douglas-Peucker on an open polyline (draw.html:1478-1499).
fn simplify_open(pts: &[Point], eps: f64) -> Vec<Point> {
    let n = pts.len();
    if n <= 2 {
        return pts.to_vec();
    }
    let eps2 = eps * eps;
    let mut keep = vec![false; n];
    keep[0] = true;
    keep[n - 1] = true;
    let mut stack = vec![(0usize, n - 1)];
    while let Some((lo, hi)) = stack.pop() {
        if hi - lo < 2 {
            continue;
        }
        let (mut dmax, mut idx) = (0.0, lo);
        for i in lo + 1..hi {
            let d = seg_dist_sq(pts[i], pts[lo], pts[hi]);
            if d > dmax {
                idx = i;
                dmax = d;
            }
        }
        if dmax > eps2 {
            keep[idx] = true;
            stack.push((lo, idx));
            stack.push((idx, hi));
        }
    }
    pts.iter().zip(keep).filter(|(_, k)| *k).map(|(p, _)| *p).collect()
}

/// Douglas-Peucker on a closed ring, split at the point farthest from the first
/// (draw.html:1818-1830, 1833-1837).
fn finalize_ring(pts: Vec<Point>, eps: f64) -> Vec<Point> {
    let n = pts.len();
    if n < 4 {
        return pts;
    }
    let (mut far, mut best) = (1usize, -1.0);
    for (i, p) in pts.iter().enumerate().skip(1) {
        let d = (p.x - pts[0].x).powi(2) + (p.y - pts[0].y).powi(2);
        if d > best {
            best = d;
            far = i;
        }
    }
    let mut a = simplify_open(&pts[..=far], eps);
    let mut tail = pts[far..].to_vec();
    tail.push(pts[0]);
    let b = simplify_open(&tail, eps);
    if b.len() > 2 {
        a.extend_from_slice(&b[1..b.len() - 1]);
    }
    a
}

#[cfg(test)]
mod tests {
    use super::*;
    use approx::assert_relative_eq;
    use image::{Luma, Rgba, RgbaImage};

    fn img(w: u32, h: u32, ink: impl Fn(u32, u32) -> bool) -> GrayImage {
        GrayImage::from_fn(w, h, |x, y| Luma([if ink(x, y) { 0 } else { 255 }]))
    }

    fn opts_px() -> TraceOptions {
        TraceOptions { scale: TraceScale::MmPerPixel(1.0), ..Default::default() }
    }

    #[test]
    fn square_is_exact_and_ccw() {
        // 100 x 50 px black rectangle at (50,25) in a 200 x 100 image (draw fixture square.png).
        let im = img(200, 100, |x, y| (50..150).contains(&x) && (25..75).contains(&y));
        let d = trace(&im, &TraceOptions::default());
        assert_eq!(d.paths.len(), 1);
        let p = &d.paths[0].path;
        assert!(p.closed && p.is_ccw());
        let b = p.bounds();
        // Threshold 128 sits just past mid-grey, so ink grows by 0.002 px on each side.
        assert!(b.min.approx_eq(Point::new(25., 12.5), 0.01) && b.max.approx_eq(Point::new(75., 37.5), 0.01), "{b:?}");
        assert_eq!(p.len(), 4, "corners snapped, straight edges reduced to their ends");
    }

    #[test]
    fn ring_has_hole_cw_and_noise_filter() {
        let im = img(200, 200, |x, y| {
            let outer = (40..160).contains(&x) && (40..160).contains(&y);
            let hole = (80..120).contains(&x) && (80..120).contains(&y);
            let speck = (10..12).contains(&x) && (10..12).contains(&y);
            (outer && !hole) || speck
        });
        let d = trace(&im, &opts_px());
        assert_eq!(d.paths.len(), 2, "the 2 x 2 speck is noise");
        let outer = d.paths.iter().find(|p| p.path.area() > 10_000.0).unwrap();
        let hole = d.paths.iter().find(|p| p.path.area() < 10_000.0).unwrap();
        assert!(outer.path.is_ccw());
        assert!(!hole.path.is_ccw());
        assert_relative_eq!(hole.path.area(), 1600.0, epsilon = 1.0);
        let keep = trace(&im, &TraceOptions { min_area_px: 0.0, ..opts_px() });
        assert_eq!(keep.paths.len(), 3);
    }

    #[test]
    fn circle_stays_round() {
        let im = img(200, 200, |x, y| (f64::from(x) + 0.5 - 100.0).hypot(f64::from(y) + 0.5 - 100.0) < 60.0);
        for smoothing in 0..=6 {
            let d = trace(&im, &TraceOptions { smoothing, ..opts_px() });
            assert_eq!(d.paths.len(), 1);
            let dev = d.paths[0]
                .path
                .points
                .iter()
                .map(|p| (p.distance(Point::new(100., 100.)) - 60.0).abs())
                .fold(0.0, f64::max);
            assert!(dev < 0.75, "smoothing {smoothing}: max deviation {dev}");
        }
    }

    #[test]
    fn edge_touching_ink_and_empty() {
        let full = img(10, 10, |_, _| true);
        let d = trace(&full, &opts_px());
        let b = d.paths[0].path.bounds();
        assert!(b.min.approx_eq(Point::ZERO, 1e-9) && b.max.approx_eq(Point::new(10., 10.), 1e-9), "{b:?}");
        let blank = trace(&img(10, 10, |_, _| false), &opts_px());
        assert!(blank.paths.is_empty());
        assert!(blank.diagnostics.with_code("import.empty").next().is_some());
        assert!(trace(&GrayImage::new(0, 0), &opts_px()).paths.is_empty());
        let bad = trace(&full, &TraceOptions { scale: TraceScale::MmPerPixel(f64::NAN), ..Default::default() });
        assert!(bad.diagnostics.with_code("import.raster.bad_scale").next().is_some());
    }

    #[test]
    fn checkerboard_saddles_terminate() {
        let im = img(64, 64, |x, y| (x + y) % 2 == 0);
        let d = trace(&im, &TraceOptions { min_area_px: 0.0, ..opts_px() });
        assert!(!d.paths.is_empty());
        assert!(d.paths.iter().all(|p| p.path.is_finite()));
    }

    #[test]
    fn load_composites_alpha_and_rejects_garbage() {
        let mut rgba = RgbaImage::from_pixel(4, 2, Rgba([0, 0, 0, 0]));
        rgba.put_pixel(0, 0, Rgba([0, 0, 0, 255]));
        rgba.put_pixel(1, 0, Rgba([0, 0, 0, 128]));
        rgba.put_pixel(2, 0, Rgba([150, 150, 150, 255]));
        let mut png = Vec::new();
        rgba.write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let g = load(&png).unwrap();
        assert_eq!(g.get_pixel(0, 0).0[0], 0);
        assert_eq!(g.get_pixel(1, 0).0[0], 127);
        assert_eq!(g.get_pixel(2, 0).0[0], 150);
        assert_eq!(g.get_pixel(3, 1).0[0], 255);
        assert!(load(b"this is not a png file\n").is_err());
        assert!(load(&png[..png.len() / 2]).is_err());
        assert!(load(&[]).is_err());
    }
}
