//! Pocket clearing: zig-zag scan lines plus a contour pass, leaving islands.
//!
//! Ported from `CNC.html:1998-2061` (`calculateV3PocketPaths`) and `:2063-2132`
//! (`computeScanlinePocket`). Fixes: islands are decided by containment, not by winding
//! (the page unions the outlines with NonZero, so an island wound the same way as its frame
//! disappears and gets milled through); and the contour is the pocket region offset as a
//! whole, so an island contour can never run into the pocket wall.

use beltcam_core::Point;
use clipper2_rust::{FillRule, JoinType, Path64, Paths64, Point64};

use crate::clip::{self, SCALE, js_round};

/// Most scan lines one pocket may have.
pub const MAX_SCAN_LINES: usize = 100_000;

/// The paths of one pocket.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PocketPaths {
    /// Contour loops (islands first, then the outline), closed by repeating the first point.
    pub contours: Vec<Vec<Point>>,
    /// Scan lines (two points each), in the page's order.
    pub scans: Vec<Vec<Point>>,
    /// Where the tool centre may go: the pocket region shrunk by the tool radius.
    pub area: Paths64,
}

/// Pockets the region made of `outlines`. Each outline is `(points, is_island)`; islands are
/// outlines inside an odd number of the group's other outlines. Returns `None` when the
/// pocket would need more than [`MAX_SCAN_LINES`] scan lines.
pub fn pocket(outlines: &[(Vec<Point>, bool)], d: f64, overlap: f64, resolution: f64) -> Option<PocketPaths> {
    let mut subj: Paths64 = Vec::new();
    for (pts, island) in outlines {
        let mut p = clip::to64(pts);
        if p.len() < 3 {
            continue;
        }
        let a = clip::area(&p);
        if (a < 0.0) != *island {
            p.reverse();
        }
        subj.push(p);
    }
    let tree = clip::union_tree(&subj, FillRule::Positive);
    let r = d / 2.0;
    let mut out = PocketPaths::default();
    // Depth-first over outer nodes, as the page's traverseTree.
    let mut stack: Vec<usize> = tree.root().children().iter().rev().copied().collect();
    while let Some(outer) = stack.pop() {
        let Some(node) = tree.nodes.get(outer) else { continue };
        let mut region: Paths64 = vec![node.polygon().clone()];
        let mut nested: Vec<usize> = Vec::new();
        for &h in node.children() {
            if let Some(hn) = tree.nodes.get(h) {
                region.push(hn.polygon().clone());
                nested.extend(hn.children().iter().copied());
            }
        }
        let loops = clip::offset(&region, -r, JoinType::Round);
        let (holes, outers): (Vec<Path64>, Vec<Path64>) = loops.into_iter().partition(|l| clip::area(l) < 0.0);
        for l in holes.into_iter().chain(outers) {
            out.contours.push(clip::loop_points(l, resolution));
        }
        let area = clip::offset(&region, -r, JoinType::Miter);
        out.scans.extend(scan_lines(&area, d, overlap)?);
        out.area.extend(area);
        for &n in nested.iter().rev() {
            stack.push(n);
        }
    }
    Some(out)
}

/// x positions where the horizontal line `y` crosses `area`, as filled intervals
/// `(x_left, x_right)` under the non-zero rule.
fn intervals(area: &Paths64, y: f64) -> Vec<(f64, f64)> {
    let mut xs: Vec<(f64, i32)> = Vec::new();
    for p in area {
        let n = p.len();
        for i in 0..n {
            let (a, b) = (p[i], p[(i + 1) % n]);
            let (ay, by) = (a.y as f64, b.y as f64);
            if (ay > y) != (by > y) {
                let x = a.x as f64 + (y - ay) * (b.x - a.x) as f64 / (by - ay);
                xs.push((x, if by > ay { 1 } else { -1 }));
            }
        }
    }
    xs.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out = Vec::new();
    let mut wind = 0;
    let mut start = 0.0;
    for (x, w) in xs {
        let before = wind;
        wind += w;
        if before == 0 && wind != 0 {
            start = x;
        } else if before != 0 && wind == 0 && x - start > 0.0 {
            out.push((start, x));
        }
    }
    out
}

/// `computeScanlinePocket` on an already shrunk working area (integer units).
fn scan_lines(area: &Paths64, d: f64, overlap: f64) -> Option<Vec<Vec<Point>>> {
    if area.is_empty() {
        return Some(Vec::new());
    }
    let shrink = d * 0.5 * SCALE;
    let (mut min_y, mut max_y) = (i64::MAX, i64::MIN);
    for q in area.iter().flatten() {
        min_y = min_y.min(q.y);
        max_y = max_y.max(q.y);
    }
    let step = (d * (1.0 - overlap) * SCALE).max(1.0);
    let rows = ((max_y - min_y) as f64 / step).ceil();
    if !rows.is_finite() || rows > MAX_SCAN_LINES as f64 {
        return None;
    }
    let mut groups: Vec<Vec<[Point64; 2]>> = Vec::new();
    let mut y = min_y as f64 + step / 2.0;
    while y <= max_y as f64 {
        let yy = js_round(y);
        // clipper.js returns each clipped scan line from right to left, sorted by that first X.
        for (gi, (xl, xr)) in intervals(area, yy).into_iter().enumerate() {
            let seg = [Point64::new(js_round(xr) as i64, yy as i64), Point64::new(js_round(xl) as i64, yy as i64)];
            if groups.len() <= gi {
                groups.push(Vec::new());
            }
            groups[gi].push(seg);
        }
        y += step;
    }
    let mut out = Vec::new();
    for g in groups {
        let mut reverse = false;
        for [mut p1, mut p2] in g {
            let (dx, dy) = ((p2.x - p1.x) as f64, (p2.y - p1.y) as f64);
            let len = dx.hypot(dy);
            if len > shrink * 2.5 {
                let (ux, uy) = (dx / len, dy / len);
                p1 = Point64::new(
                    js_round(p1.x as f64 + ux * shrink) as i64,
                    js_round(p1.y as f64 + uy * shrink) as i64,
                );
                p2 = Point64::new(
                    js_round(p2.x as f64 - ux * shrink) as i64,
                    js_round(p2.y as f64 - uy * shrink) as i64,
                );
            }
            let mut p = clip::from64(&vec![p1, p2] as &Path64);
            if reverse {
                p.reverse();
            }
            out.push(p);
            reverse = !reverse;
        }
    }
    Some(out)
}

/// True when `p` (mm) is inside the working area or within `tol` mm of its boundary.
pub fn area_contains(area: &Paths64, p: Point, tol: f64) -> bool {
    let (x, y) = (p.x * SCALE, p.y * SCALE);
    let mut wind = 0;
    let tol2 = (tol * SCALE).powi(2);
    for path in area {
        let n = path.len();
        for i in 0..n {
            let (a, b) = (path[i], path[(i + 1) % n]);
            let (ax, ay, bx, by) = (a.x as f64, a.y as f64, b.x as f64, b.y as f64);
            // near the boundary counts as inside
            let (ex, ey) = (bx - ax, by - ay);
            let l2 = ex * ex + ey * ey;
            let t = if l2 > 0.0 { (((x - ax) * ex + (y - ay) * ey) / l2).clamp(0.0, 1.0) } else { 0.0 };
            let (cx, cy) = (ax + t * ex - x, ay + t * ey - y);
            if cx * cx + cy * cy <= tol2 {
                return true;
            }
            if (ay > y) != (by > y) {
                let xc = ax + (y - ay) * ex / ey;
                if x < xc {
                    wind += if by > ay { 1 } else { -1 };
                }
            }
        }
    }
    wind != 0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<Point> {
        vec![Point::new(x0, y0), Point::new(x1, y0), Point::new(x1, y1), Point::new(x0, y1)]
    }
    fn circle(cx: f64, cy: f64, r: f64, ccw: bool) -> Vec<Point> {
        let mut v: Vec<Point> = (0..72)
            .map(|k| {
                let a = k as f64 / 72.0 * std::f64::consts::TAU;
                Point::new(cx + r * a.cos(), cy + r * a.sin())
            })
            .collect();
        if !ccw {
            v.reverse();
        }
        v
    }

    #[test]
    fn rect_pocket_scan_rows_like_the_page() {
        let p = pocket(&[(rect(-20., -15., 20., 15.), false)], 6.0, 0.5, 0.1).unwrap();
        let ys: Vec<f64> = p.scans.iter().map(|s| s[0].y).collect();
        assert_eq!(ys, vec![-10.5, -7.5, -4.5, -1.5, 1.5, 4.5, 7.5, 10.5]);
        assert_eq!(p.scans[0], vec![Point::new(14., -10.5), Point::new(-14., -10.5)]);
        assert_eq!(p.scans[1], vec![Point::new(-14., -7.5), Point::new(14., -7.5)]);
        assert_eq!(p.contours.len(), 1);
        assert!(p.contours[0][0].approx_eq(Point::new(17., 12.), 1e-9));
    }

    #[test]
    fn island_kept_whatever_the_winding() {
        for ccw in [true, false] {
            let p =
                pocket(&[(rect(-30., -20., 30., 20.), false), (circle(0., 0., 8., ccw), true)], 6.0, 0.5, 0.1).unwrap();
            for s in &p.scans {
                let d = beltcam_core::geom::point_segment_distance(Point::ZERO, s[0], s[1]);
                assert!(d > 8.0 + 3.0 - 0.1, "scan {s:?} too close to the island");
            }
            assert_eq!(p.contours.len(), 2);
            assert!(p.contours[0].iter().all(|q| (q.length() - 11.0).abs() < 0.05), "island contour first");
        }
    }

    #[test]
    fn island_near_wall_contour_stays_in_pocket() {
        // island 1 mm from the wall: separate offsets (the page) would cut 2 mm into the wall
        let p = pocket(&[(rect(0., 0., 40., 30.), false), (rect(1., 10., 10., 20.), true)], 6.0, 0.5, 0.1).unwrap();
        for c in &p.contours {
            for q in c {
                assert!(q.x >= 3.0 - 1e-3 && q.x <= 37.0 + 1e-3 && q.y >= 3.0 - 1e-3 && q.y <= 27.0 + 1e-3, "{q:?}");
            }
        }
    }

    #[test]
    fn too_small_pocket_is_empty() {
        let p = pocket(&[(rect(0., 0., 4., 4.), false)], 6.0, 0.5, 0.1).unwrap();
        assert!(p.contours.is_empty() && p.scans.is_empty());
    }

    #[test]
    fn area_contains_works() {
        let a = vec![clip::to64(&rect(0., 0., 10., 10.))];
        assert!(area_contains(&a, Point::new(5., 5.), 0.0));
        assert!(!area_contains(&a, Point::new(15., 5.), 0.0));
        assert!(area_contains(&a, Point::new(10.005, 5.), 0.01));
    }
}
