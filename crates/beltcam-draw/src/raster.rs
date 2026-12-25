//! Bitmap → contours, ported from GORDIX Studio's `draw.html`.
//!
//! Coordinates are image pixels: +x right, +y **down**, pixel `(i, j)` covers
//! `[i, i+1] × [j, j+1]` (its centre is at `i + 0.5`). The caller maps them to millimetres.
//!
//! - Contour mode (`draw.html:1615-1680`, `:2227-2238`): a sub-pixel "ink field" from the grey
//!   levels, marching squares with saddle handling, then [`refine`] (uniform resampling, corner
//!   pinning and snapping, Taubin smoothing) and [`finalize`] (Douglas-Peucker).
//! - Single-line mode (`draw.html:1842-2022`, `:2220-2226`): connected ink regions whose
//!   estimated stroke width is within the limit become centrelines (topology-preserving
//!   thinning, then a pixel-graph walk); wider regions keep their pixel outlines.
//!
//! Every loop is bounded by the number of pixels or edges, so no input can hang it.

use std::collections::HashMap;

use beltcam_core::Point;
use image::GrayImage;

use crate::util::{js_round, path_length};

/// A traced path in pixel coordinates.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RawPath {
    pub points: Vec<Point>,
    pub closed: bool,
}

/// Taubin iterations for each smoothing level 0..=6 (`draw.html:1797`).
const SMOOTH_ITERS: [usize; 7] = [0, 6, 12, 22, 36, 60, 100];

/// Contour mode: closed outlines of everything darker than `threshold`.
/// Rings whose length is `<= noise_px` are dropped. `seg_px` is the resolution in pixels.
pub(crate) fn trace_contours(img: &GrayImage, threshold: u8, noise_px: u32, level: u8, seg_px: f64) -> Vec<RawPath> {
    let (w, h) = (img.width() as usize, img.height() as usize);
    if w == 0 || h == 0 {
        return Vec::new();
    }
    let field = ink_field(img, f64::from(threshold));
    let mut out = Vec::new();
    for raw in marching_squares(&field, w + 2, h + 2) {
        if path_length(&raw, true) <= f64::from(noise_px) {
            continue;
        }
        let path = refine(raw, true, level, false);
        let path = finalize(path, true, seg_px, level);
        if path.len() >= 3 {
            out.push(RawPath { points: path, closed: true });
        }
    }
    out
}

/// Single-line mode: centrelines of strokes up to `max_width_px` wide, outlines of wider areas.
/// Ink regions of `<= noise_px` pixels are dropped.
pub(crate) fn trace_single_line(
    img: &GrayImage,
    threshold: u8,
    noise_px: u32,
    max_width_px: u32,
    level: u8,
    seg_px: f64,
) -> Vec<RawPath> {
    let (w, h) = (img.width() as usize, img.height() as usize);
    if w == 0 || h == 0 {
        return Vec::new();
    }
    // draw.html:1466-1469 and :2211 — a pixel is ink when its grey level is below the threshold.
    let mask: Vec<u8> = img.pixels().map(|p| u8::from(p.0[0] < threshold)).collect();
    hybrid_lines(&mask, w, h, noise_px as usize, f64::from(max_width_px))
        .into_iter()
        .filter_map(|raw| {
            let closed = raw.closed;
            let path = refine(raw.points, closed, level, true);
            let path = finalize(path, closed, seg_px, level);
            (path.len() >= 2).then_some(RawPath { points: path, closed })
        })
        .collect()
}

/// `buildInkField` (draw.html:1615-1629): `threshold - grey` per pixel, inside a one-pixel border
/// of "paper" so shapes touching the image edge still close. Stored as f32 like the original.
fn ink_field(img: &GrayImage, threshold: f64) -> Vec<f32> {
    let (w, h) = (img.width() as usize, img.height() as usize);
    let (fw, fh) = (w + 2, h + 2);
    let mut f = vec![(-threshold.max(1.0)) as f32; fw * fh];
    for (y, row) in img.rows().enumerate() {
        for (o, p) in ((y + 1) * fw + 1..).zip(row) {
            f[o] = (threshold - f64::from(p.0[0])) as f32;
        }
    }
    f
}

/// Marching squares with saddle disambiguation (draw.html:1631-1678). Ink is always on the right
/// of the direction of travel. Returns closed rings without a repeated first point.
fn marching_squares(f: &[f32], fw: usize, fh: usize) -> Vec<Vec<Point>> {
    const T: usize = 0;
    const R: usize = 1;
    const B: usize = 2;
    const L: usize = 3;
    const TABLE: [&[[usize; 2]]; 16] = [
        &[],
        &[[T, L]],
        &[[R, T]],
        &[[R, L]],
        &[[B, R]],
        &[],
        &[[B, T]],
        &[[B, L]],
        &[[L, B]],
        &[[T, B]],
        &[],
        &[[R, B]],
        &[[L, R]],
        &[[T, R]],
        &[[L, T]],
        &[],
    ];
    // The JS version keeps a Map in insertion order; `order` + `next` reproduce that.
    let mut next: HashMap<usize, usize> = HashMap::new();
    let mut order: Vec<usize> = Vec::new();
    for y in 0..fh.saturating_sub(1) {
        for x in 0..fw.saturating_sub(1) {
            let i = y * fw + x;
            let (v0, v1, v2, v3) = (f[i], f[i + 1], f[i + fw + 1], f[i + fw]);
            let c = usize::from(v0 > 0.0)
                | (usize::from(v1 > 0.0) << 1)
                | (usize::from(v2 > 0.0) << 2)
                | (usize::from(v3 > 0.0) << 3);
            if c == 0 || c == 15 {
                continue;
            }
            let saddle: [[usize; 2]; 2];
            let segs: &[[usize; 2]] = if c == 5 || c == 10 {
                let center_ink = (f64::from(v0) + f64::from(v1) + f64::from(v2) + f64::from(v3)) > 0.0;
                saddle = if c == 5 {
                    if center_ink { [[T, R], [B, L]] } else { [[T, L], [B, R]] }
                } else if center_ink {
                    [[L, T], [R, B]]
                } else {
                    [[R, T], [L, B]]
                };
                &saddle
            } else {
                TABLE[c]
            };
            let key = [2 * i, 2 * i + 1 + 2, 2 * (i + fw), 2 * i + 1];
            for s in segs {
                if next.insert(key[s[0]], key[s[1]]).is_none() {
                    order.push(key[s[0]]);
                }
            }
        }
    }
    let pos = |k: usize| -> Point {
        let vert = k & 1;
        let idx = (k - vert) / 2;
        let (x, y) = ((idx % fw) as f64, (idx / fw) as f64);
        let va = f64::from(f[idx]);
        let vb = f64::from(if vert == 1 { f[idx + fw] } else { f[idx + 1] });
        let t = va / (va - vb);
        if vert == 1 { Point::new(x - 0.5, y + t - 0.5) } else { Point::new(x + t - 0.5, y - 0.5) }
    };
    let mut loops = Vec::new();
    for &start in &order {
        if !next.contains_key(&start) {
            continue;
        }
        let mut ring = Vec::new();
        let mut k = start;
        while let Some(nk) = next.remove(&k) {
            ring.push(pos(k));
            k = nk;
        }
        if ring.len() >= 3 && k == start {
            loops.push(ring);
        }
    }
    loops
}

/// Uniform arc-length resampling (draw.html:1688-1709). Closed rings do not repeat the start.
fn resample_uniform(pts: &[Point], closed: bool, step: f64) -> Vec<Point> {
    let mut src = pts.to_vec();
    if closed {
        src.push(pts[0]);
    }
    if src.len() < 2 {
        return pts.to_vec();
    }
    let total_len = path_length(&src, false);
    if total_len < 1e-9 {
        return pts.to_vec();
    }
    let min = if closed { 8.0 } else { 2.0 };
    let count = js_round(total_len / step).max(min);
    let ds = total_len / count;
    let total = if closed { count as usize } else { count as usize + 1 };
    let mut out = Vec::with_capacity(total);
    let (mut seg, mut seg_start) = (0usize, 0.0);
    let mut seg_len = (src[1].x - src[0].x).hypot(src[1].y - src[0].y);
    for k in 0..total {
        let target = k as f64 * ds;
        while seg < src.len() - 2 && seg_start + seg_len < target {
            seg_start += seg_len;
            seg += 1;
            seg_len = (src[seg + 1].x - src[seg].x).hypot(src[seg + 1].y - src[seg].y);
        }
        let r = if seg_len > 0.0 { ((target - seg_start) / seg_len).clamp(0.0, 1.0) } else { 0.0 };
        out.push(Point::new(
            src[seg].x + (src[seg + 1].x - src[seg].x) * r,
            src[seg].y + (src[seg + 1].y - src[seg].y) * r,
        ));
    }
    if !closed && let (Some(o), Some(&l)) = (out.last_mut(), pts.last()) {
        *o = l;
    }
    out
}

/// One Laplacian step with factor `f` (draw.html:1711-1721). End points of open paths and
/// pinned points stay put.
fn laplacian_pass(xs: &[f64], ys: &[f64], nx: &mut [f64], ny: &mut [f64], closed: bool, f: f64, pinned: Option<&[u8]>) {
    let n = xs.len();
    nx.copy_from_slice(xs);
    ny.copy_from_slice(ys);
    let (lo, hi) = if closed { (0, n) } else { (1, n.saturating_sub(1)) };
    for i in lo..hi {
        if pinned.is_some_and(|p| p[i] != 0) {
            continue;
        }
        let a = if i == 0 { n - 1 } else { i - 1 };
        let b = if i == n - 1 { 0 } else { i + 1 };
        nx[i] = xs[i] + f * ((xs[a] + xs[b]) * 0.5 - xs[i]);
        ny[i] = ys[i] + f * ((ys[a] + ys[b]) * 0.5 - ys[i]);
    }
}

/// Finds sharp corners (turn > 40° at two scales) so smoothing does not round them
/// (draw.html:1723-1761).
fn detect_corners(pts: &[Point], closed: bool, step: f64) -> Vec<u8> {
    let n = pts.len();
    let mut pinned = vec![0u8; n];
    let k = js_round(4.0 / step).max(3.0) as usize;
    let k2 = js_round(k as f64 / 2.0).max(2.0) as usize;
    if n < 3 * k {
        return pinned;
    }
    let mut xs: Vec<f64> = pts.iter().map(|p| p.x).collect();
    let mut ys: Vec<f64> = pts.iter().map(|p| p.y).collect();
    let mut nx = vec![0.0; n];
    let mut ny = vec![0.0; n];
    for _ in 0..6 {
        laplacian_pass(&xs, &ys, &mut nx, &mut ny, closed, 0.5, None);
        std::mem::swap(&mut xs, &mut nx);
        std::mem::swap(&mut ys, &mut ny);
    }
    let ni = n as isize;
    let wrap = |i: isize| -> usize { (((i % ni) + ni) % ni) as usize };
    let turn = |i: usize, a: usize| -> f64 {
        let (p, q) = if closed { (wrap(i as isize - a as isize), wrap((i + a) as isize)) } else { (i - a, i + a) };
        let (ax, ay) = (xs[i] - xs[p], ys[i] - ys[p]);
        let (bx, by) = (xs[q] - xs[i], ys[q] - ys[i]);
        let (la, lb) = (ax.hypot(ay), bx.hypot(by));
        if la < 1e-9 || lb < 1e-9 {
            return 0.0;
        }
        ((ax * bx + ay * by) / (la * lb)).clamp(-1.0, 1.0).acos()
    };
    let thr = 40.0 * std::f64::consts::PI / 180.0;
    let mut t = vec![0f32; n];
    let (lo, hi) = if closed { (0, n) } else { (k, n - k) };
    for (i, ti) in t.iter_mut().enumerate().take(hi).skip(lo) {
        let a = turn(i, k);
        *ti = if a > thr && turn(i, k2) > 0.55 * a { a as f32 } else { 0.0 };
    }
    for i in lo..hi {
        if t[i] == 0.0 {
            continue;
        }
        let mut is_max = true;
        let ki = k as isize;
        let mut d = -ki;
        while d <= ki && is_max {
            if d != 0 {
                let j = if closed { wrap(i as isize + d) as isize } else { i as isize + d };
                if j >= lo as isize && j < hi as isize {
                    let tj = t[j as usize];
                    if tj > t[i] || (tj == t[i] && d < 0) {
                        is_max = false;
                    }
                }
            }
            d += 1;
        }
        if is_max {
            pinned[i] = 1;
        }
    }
    pinned
}

/// Moves each pinned corner to the intersection of the straight runs on either side
/// (draw.html:1763-1780). Works in place, so later corners see earlier snaps, like the original.
fn snap_corners(pts: &mut [Point], pinned: &[u8], closed: bool) {
    let n = pts.len();
    let (a, b) = (3isize, 7isize);
    if n < (2 * b + 2) as usize {
        return;
    }
    let ni = n as isize;
    for i in 0..n {
        if pinned[i] == 0 {
            continue;
        }
        let ii = i as isize;
        if !closed && (ii - b < 0 || ii + b >= ni) {
            continue;
        }
        let get = |pts: &[Point], j: isize| pts[(((j % ni) + ni) % ni) as usize];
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

/// Taubin λ|μ smoothing (λ 0.5, μ −0.53) that does not shrink shapes (draw.html:1782-1794).
/// Results are rounded to 0.001 px like the original.
fn taubin_smooth(pts: Vec<Point>, closed: bool, pinned: &[u8], iters: usize) -> Vec<Point> {
    let n = pts.len();
    if n < 3 || iters == 0 {
        return pts;
    }
    let mut xs: Vec<f64> = pts.iter().map(|p| p.x).collect();
    let mut ys: Vec<f64> = pts.iter().map(|p| p.y).collect();
    let mut nx = vec![0.0; n];
    let mut ny = vec![0.0; n];
    for _ in 0..iters {
        for f in [0.5, -0.53] {
            laplacian_pass(&xs, &ys, &mut nx, &mut ny, closed, f, Some(pinned));
            std::mem::swap(&mut xs, &mut nx);
            std::mem::swap(&mut ys, &mut ny);
        }
    }
    xs.iter()
        .zip(&ys)
        .map(|(&x, &y)| Point::new(js_round(x * 1000.0) / 1000.0, js_round(y * 1000.0) / 1000.0))
        .collect()
}

/// `refineContour` (draw.html:1801-1816): resample, pin corners, smooth. `pin_start` keeps the
/// first point fixed (single-line paths that meet at a junction).
fn refine(raw: Vec<Point>, closed: bool, level: u8, pin_start: bool) -> Vec<Point> {
    let mut pts = raw;
    if closed && pts.len() > 1 && pts[0] == pts[pts.len() - 1] {
        pts.pop();
    }
    if pts.len() < 3 || level == 0 {
        return pts;
    }
    let step = 0.75;
    let mut pts = resample_uniform(&pts, closed, step);
    // Tiny shapes (perimeter < 30 px) skip corner detection so small dots stay round.
    let mut pinned =
        if path_length(&pts, closed) < 30.0 { vec![0u8; pts.len()] } else { detect_corners(&pts, closed, step) };
    snap_corners(&mut pts, &pinned, closed);
    if pin_start && let Some(p) = pinned.first_mut() {
        *p = 1;
    }
    let iters = SMOOTH_ITERS[usize::from(level).min(SMOOTH_ITERS.len() - 1)];
    taubin_smooth(pts, closed, &pinned, iters)
}

/// Squared distance from `p` to segment `p1`-`p2` (draw.html:1502-1510).
fn dist_to_segment_sq(p: Point, p1: Point, p2: Point) -> f64 {
    let (mut x, mut y) = (p1.x, p1.y);
    let (dx, dy) = (p2.x - x, p2.y - y);
    if dx != 0.0 || dy != 0.0 {
        let t = ((p.x - x) * dx + (p.y - y) * dy) / (dx * dx + dy * dy);
        if t > 1.0 {
            x = p2.x;
            y = p2.y;
        } else if t > 0.0 {
            x += dx * t;
            y += dy * t;
        }
    }
    (p.x - x).powi(2) + (p.y - y).powi(2)
}

/// Douglas-Peucker on an open polyline (draw.html:1477-1500).
pub(crate) fn simplify_path(pts: &[Point], epsilon: f64) -> Vec<Point> {
    let n = pts.len();
    if n <= 2 {
        return pts.to_vec();
    }
    let eps2 = epsilon * epsilon;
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
            let d = dist_to_segment_sq(pts[i], pts[lo], pts[hi]);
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

/// Douglas-Peucker on a closed ring, split at the point farthest from the start
/// (draw.html:1818-1831).
fn simplify_ring(pts: &[Point], eps: f64) -> Vec<Point> {
    let n = pts.len();
    if n < 4 {
        return pts.to_vec();
    }
    let (mut far, mut best) = (1usize, -1.0);
    for (i, p) in pts.iter().enumerate().skip(1) {
        let d = (p.x - pts[0].x).powi(2) + (p.y - pts[0].y).powi(2);
        if d > best {
            best = d;
            far = i;
        }
    }
    let a = simplify_path(&pts[..=far], eps);
    let mut second = pts[far..].to_vec();
    second.push(pts[0]);
    let b = simplify_path(&second, eps);
    let mut out = a;
    if b.len() > 2 {
        out.extend_from_slice(&b[1..b.len() - 1]);
    }
    out
}

/// Curvature-adaptive point reduction (draw.html:1833-1840): tolerance 0.35 px when not
/// smoothed, else 2 % of the resolution (at least 0.08 px).
fn finalize(pts: Vec<Point>, closed: bool, seg_px: f64, level: u8) -> Vec<Point> {
    if pts.len() < 3 {
        return pts;
    }
    let eps = if level == 0 { 0.35 } else { (seg_px * 0.02).max(0.08) };
    if closed { simplify_ring(&pts, eps) } else { simplify_path(&pts, eps) }
}

/// `traceHybridLines` (draw.html:1842-1878): splits ink into thin strokes and wide blocks by
/// each connected region's largest distance-to-paper (chamfer distance, stored as f32).
fn hybrid_lines(mask: &[u8], width: usize, height: usize, noise_min: usize, width_limit: f64) -> Vec<RawPath> {
    let (w, h) = (width + 2, height + 2);
    let mut distance = vec![0f32; w * h];
    let diagonal = std::f64::consts::SQRT_2;
    for y in 0..height {
        for x in 0..width {
            if mask[y * width + x] != 0 {
                distance[(y + 1) * w + x + 1] = (w + h) as f32;
            }
        }
    }
    let d = |v: f32| f64::from(v);
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            let i = y * w + x;
            if distance[i] != 0.0 {
                let m = d(distance[i])
                    .min(d(distance[i - 1]) + 1.0)
                    .min(d(distance[i - w]) + 1.0)
                    .min(d(distance[i - w - 1]) + diagonal)
                    .min(d(distance[i - w + 1]) + diagonal);
                distance[i] = m as f32;
            }
        }
    }
    for y in (1..h - 1).rev() {
        for x in (1..w - 1).rev() {
            let i = y * w + x;
            if distance[i] != 0.0 {
                let m = d(distance[i])
                    .min(d(distance[i + 1]) + 1.0)
                    .min(d(distance[i + w]) + 1.0)
                    .min(d(distance[i + w - 1]) + diagonal)
                    .min(d(distance[i + w + 1]) + diagonal);
                distance[i] = m as f32;
            }
        }
    }
    let mut seen = vec![false; w * h];
    let mut thin = vec![0u8; width * height];
    let mut blocks = vec![0u8; width * height];
    let offsets: [isize; 8] =
        [-(w as isize) - 1, -(w as isize), -(w as isize) + 1, -1, 1, w as isize - 1, w as isize, w as isize + 1];
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            let start = y * w + x;
            if distance[start] == 0.0 || seen[start] {
                continue;
            }
            let mut component = vec![start];
            seen[start] = true;
            let mut max_radius = 0f64;
            let mut k = 0;
            while k < component.len() {
                let i = component[k];
                max_radius = max_radius.max(d(distance[i]));
                for off in offsets {
                    let j = (i as isize + off) as usize;
                    if distance[j] != 0.0 && !seen[j] {
                        seen[j] = true;
                        component.push(j);
                    }
                }
                k += 1;
            }
            if component.len() <= noise_min {
                continue;
            }
            let dest = if 2.0 * max_radius - 1.0 > width_limit { &mut blocks } else { &mut thin };
            for i in component {
                dest[(i / w - 1) * width + i % w - 1] = 1;
            }
        }
    }
    let mut out = trace_centerlines(&thin, width, height, 0);
    out.extend(trace_block_outlines(&blocks, width, height));
    out
}

/// `traceBlockOutlines` (draw.html:1882-1919): every black/white boundary as a closed loop of
/// pixel corners, outer and hole loops alike. The returned loops repeat their first point.
fn trace_block_outlines(mask: &[u8], w: usize, h: usize) -> Vec<RawPath> {
    struct Edge {
        start: usize,
        end: usize,
        dir: u8,
        used: bool,
    }
    let stride = w + 1;
    let mut edges: Vec<Edge> = Vec::new();
    let mut outgoing: HashMap<usize, Vec<usize>> = HashMap::new();
    let mut add = |x: usize, y: usize, dx: isize, dy: isize, dir: u8| {
        let start = y * stride + x;
        let end = ((y as isize + dy) as usize) * stride + (x as isize + dx) as usize;
        outgoing.entry(start).or_default().push(edges.len());
        edges.push(Edge { start, end, dir, used: false });
    };
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            if mask[i] == 0 {
                continue;
            }
            if y == 0 || mask[i - w] == 0 {
                add(x, y, 1, 0, 0);
            }
            if x == w - 1 || mask[i + 1] == 0 {
                add(x + 1, y, 0, 1, 1);
            }
            if y == h - 1 || mask[i + w] == 0 {
                add(x + 1, y + 1, -1, 0, 2);
            }
            if x == 0 || mask[i - 1] == 0 {
                add(x, y + 1, 0, -1, 3);
            }
        }
    }
    let pt = |k: usize| Point::new((k % stride) as f64, (k / stride) as f64);
    let rank = |d: u8| match d {
        1 => 0,
        0 => 1,
        3 => 2,
        _ => 3,
    };
    let mut paths = Vec::new();
    for first in 0..edges.len() {
        if edges[first].used {
            continue;
        }
        let first_start = edges[first].start;
        let mut edge = Some(first);
        let mut area = 0.0;
        let mut path = vec![pt(first_start)];
        while let Some(e) = edge {
            if edges[e].used {
                break;
            }
            edges[e].used = true;
            let p = path[path.len() - 1];
            let q = pt(edges[e].end);
            area += p.x * q.y - q.x * p.y;
            path.push(q);
            if edges[e].end == first_start {
                break;
            }
            let dir = edges[e].dir;
            // Prefer turning one way, then straight, then the other way (stable, like JS sort).
            edge = outgoing
                .get(&edges[e].end)
                .into_iter()
                .flatten()
                .copied()
                .filter(|&c| !edges[c].used)
                .min_by_key(|&c| rank((edges[c].dir + 4 - dir) % 4));
        }
        if area != 0.0 && path.len() > 3 && path[0] == path[path.len() - 1] {
            paths.push(RawPath { points: path, closed: true });
        }
    }
    paths
}

/// `traceCenterlines` (draw.html:1921-2022): Zhang-Suen style thinning, then a walk over the
/// pixel graph. Each graph edge is emitted once; junction pixels collapse into one shared point
/// and isolated loops come back closed.
fn trace_centerlines(source: &[u8], width: usize, height: usize, noise_min: usize) -> Vec<RawPath> {
    let (w, h) = (width + 2, height + 2);
    let mut a = vec![0u8; w * h];
    for y in 0..height {
        a[(y + 1) * w + 1..(y + 1) * w + 1 + width].copy_from_slice(&source[y * width..(y + 1) * width]);
    }
    let wi = w as isize;
    let offsets: [isize; 8] = [-wi, -wi + 1, 1, wi + 1, wi, wi - 1, -1, -wi - 1];
    let at = |i: usize, off: isize| (i as isize + off) as usize;
    if noise_min > 0 {
        let mut seen = vec![false; a.len()];
        for i in w + 1..a.len() - w - 1 {
            if a[i] == 0 || seen[i] {
                continue;
            }
            let mut component = vec![i];
            seen[i] = true;
            let mut k = 0;
            while k < component.len() {
                for off in offsets {
                    let j = at(component[k], off);
                    if a[j] != 0 && !seen[j] {
                        seen[j] = true;
                        component.push(j);
                    }
                }
                k += 1;
            }
            if component.len() <= noise_min {
                for j in component {
                    a[j] = 0;
                }
            }
        }
    }
    // Thinning. Each round removes at least one pixel or stops, so it ends.
    loop {
        let mut changed = false;
        for pass in 0..2 {
            let mut remove = Vec::new();
            for y in 1..h - 1 {
                for x in 1..w - 1 {
                    let i = y * w + x;
                    if a[i] == 0 {
                        continue;
                    }
                    let p: [u8; 8] = std::array::from_fn(|k| a[at(i, offsets[k])]);
                    let count: u8 = p.iter().sum();
                    if !(2..=6).contains(&count) {
                        continue;
                    }
                    let transitions = (0..8).filter(|&k| p[k] == 0 && p[(k + 1) % 8] != 0).count();
                    if transitions != 1 {
                        continue;
                    }
                    let keep = if pass == 0 {
                        p[0] * p[2] * p[4] != 0 || p[2] * p[4] * p[6] != 0
                    } else {
                        p[0] * p[2] * p[6] != 0 || p[0] * p[4] * p[6] != 0
                    };
                    if keep {
                        continue;
                    }
                    remove.push(i);
                }
            }
            for &i in &remove {
                a[i] = 0;
            }
            if !remove.is_empty() {
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    // Neighbours, without diagonal shortcuts where a cardinal connection exists.
    let neighbors = |i: usize| -> Vec<usize> {
        let mut r = Vec::with_capacity(8);
        for k in 0..8 {
            let j = at(i, offsets[k]);
            if a[j] == 0 {
                continue;
            }
            if k % 2 == 1 && (a[at(i, offsets[(k + 7) % 8])] != 0 || a[at(i, offsets[(k + 1) % 8])] != 0) {
                continue;
            }
            r.push(j);
        }
        r
    };
    let mut pixels = Vec::new();
    let mut degree = vec![0u8; a.len()];
    for i in w + 1..a.len() - w - 1 {
        if a[i] != 0 {
            pixels.push(i);
            degree[i] = neighbors(i).len() as u8;
        }
    }
    let mut group = vec![-1i32; a.len()];
    let point = |i: usize| Point::new((i % w) as f64 - 0.5, (i / w) as f64 - 0.5);
    let mut centers: Vec<Point> = Vec::new();
    let mut node_members: Vec<Vec<usize>> = Vec::new();
    for &i in &pixels {
        if degree[i] == 2 || group[i] >= 0 {
            continue;
        }
        let id = centers.len() as i32;
        let mut members = vec![i];
        group[i] = id;
        if degree[i] > 2 {
            let mut k = 0;
            while k < members.len() {
                for j in neighbors(members[k]) {
                    if degree[j] > 2 && group[j] < 0 {
                        group[j] = id;
                        members.push(j);
                    }
                }
                k += 1;
            }
        }
        let n = members.len() as f64;
        let mut c = Point::ZERO;
        for &j in &members {
            let q = point(j);
            c.x += q.x / n;
            c.y += q.y / n;
        }
        centers.push(c);
        node_members.push(members);
    }
    let edge_index = |i: usize, j: usize| -> u8 {
        let d = j as isize - i as isize;
        offsets.iter().position(|&o| o == d).unwrap_or(0) as u8
    };
    let mut used = vec![0u8; a.len()];
    let visited = |used: &[u8], i: usize, j: usize| used[i] & (1 << edge_index(i, j)) != 0;
    let mark = |used: &mut [u8], i: usize, j: usize| {
        used[i] |= 1 << edge_index(i, j);
        used[j] |= 1 << edge_index(j, i);
    };
    let mut paths = Vec::new();
    let mut walk = |used: &mut Vec<u8>, start: usize, next: usize| {
        let start_group = group[start];
        let mut path = vec![if start_group >= 0 { centers[start_group as usize] } else { point(start) }];
        let (mut previous, mut current) = (start, next);
        mark(used, previous, current);
        loop {
            let id = group[current];
            path.push(if id >= 0 { centers[id as usize] } else { point(current) });
            if id >= 0 || current == start {
                break;
            }
            let Some(next_pixel) =
                neighbors(current).into_iter().find(|&j| j != previous && !visited(used, current, j))
            else {
                break;
            };
            mark(used, current, next_pixel);
            previous = current;
            current = next_pixel;
        }
        let closed = current == start || (start_group >= 0 && group[current] == start_group);
        if path.len() > 1 {
            paths.push(RawPath { points: path, closed });
        }
    };
    for members in &node_members {
        for &i in members {
            for j in neighbors(i) {
                if group[i] == group[j] {
                    mark(&mut used, i, j);
                    continue;
                }
                if !visited(&used, i, j) {
                    walk(&mut used, i, j);
                }
            }
        }
    }
    // What is left are isolated loops of degree-two pixels.
    for &i in &pixels {
        for j in neighbors(i) {
            if !visited(&used, i, j) {
                walk(&mut used, i, j);
            }
        }
    }
    paths
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Luma;

    fn img(w: u32, h: u32, ink: impl Fn(u32, u32) -> bool) -> GrayImage {
        GrayImage::from_fn(w, h, |x, y| Luma([if ink(x, y) { 0 } else { 255 }]))
    }

    #[test]
    fn square_contour_is_one_closed_ring_on_pixel_edges() {
        let im = img(40, 30, |x, y| (10..30).contains(&x) && (5..25).contains(&y));
        let c = trace_contours(&im, 128, 10, 0, 2.0);
        assert_eq!(c.len(), 1);
        let b = beltcam_core::Bounds::from_points(&c[0].points);
        assert!((b.min.x - 10.0).abs() < 0.01 && (b.max.x - 30.0).abs() < 0.01, "{b:?}");
        assert!((b.min.y - 5.0).abs() < 0.01 && (b.max.y - 25.0).abs() < 0.01, "{b:?}");
        // Unsmoothed marching squares cuts each corner once: 8 points.
        assert!(c[0].points.len() <= 8, "{:?}", c[0].points);
    }

    #[test]
    fn hole_gives_two_rings_and_noise_removes_specks() {
        let im = img(60, 60, |x, y| {
            let outer = (10..50).contains(&x) && (10..50).contains(&y);
            let hole = (25..35).contains(&x) && (25..35).contains(&y);
            (outer && !hole) || (x < 2 && y < 2)
        });
        assert_eq!(trace_contours(&im, 128, 10, 3, 2.0).len(), 2);
        assert_eq!(trace_contours(&im, 128, 0, 3, 2.0).len(), 3);
    }

    #[test]
    fn single_line_stroke_is_open_and_block_is_outline() {
        let im = img(120, 80, |x, y| {
            ((10..110).contains(&x) && (10..14).contains(&y)) || ((40..70).contains(&x) && (40..70).contains(&y))
        });
        let p = trace_single_line(&im, 128, 10, 12, 3, 2.0);
        assert_eq!(p.len(), 2, "{p:?}");
        assert_eq!(p.iter().filter(|p| !p.closed).count(), 1);
        assert_eq!(p.iter().filter(|p| p.closed).count(), 1);
        // A high width limit turns the block into centrelines too.
        let p = trace_single_line(&im, 128, 10, 100, 3, 2.0);
        assert!(p.iter().all(|p| !p.closed || beltcam_core::Bounds::from_points(&p.points).width() < 25.0));
    }

    #[test]
    fn empty_and_full_images() {
        assert!(trace_contours(&img(10, 10, |_, _| false), 128, 0, 3, 1.0).is_empty());
        let full = trace_contours(&img(10, 10, |_, _| true), 128, 0, 0, 1.0);
        assert_eq!(full.len(), 1, "ink touching the border still closes");
        assert!(trace_single_line(&img(0, 0, |_, _| true), 128, 0, 12, 3, 1.0).is_empty());
        let _ = trace_single_line(&img(10, 10, |_, _| true), 128, 0, 12, 3, 1.0);
        let _ = trace_single_line(&img(1, 1, |_, _| true), 128, 0, 12, 3, 1.0);
    }
}
