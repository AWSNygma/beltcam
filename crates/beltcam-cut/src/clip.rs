//! Polygon offsets and unions with clipper2-rust, set up like GORDIX Studio's clipper.js:
//! coordinates scaled by 10 000 and rounded to integers, round joins with an arc tolerance of
//! 0.25 units, miter limit 2 (`CNC.html:1976-1996`, `:2063-2075`).

use beltcam_core::Point;
use clipper2_rust::{
    Clipper64, ClipperOffset, EndType, FillRule, JoinType, Path64, Paths64, Point64, PolyTree64, area as area64,
};

/// Clipper integer units per millimetre (`scale = 10000` in `CNC.html`).
pub const SCALE: f64 = 10_000.0;

/// JavaScript's `Math.round` (halves round towards +infinity).
pub fn js_round(v: f64) -> f64 {
    (v + 0.5).floor()
}

/// mm polyline (closed loops may repeat the first point) to Clipper integers.
pub fn to64(pts: &[Point]) -> Path64 {
    let mut out: Path64 =
        pts.iter().map(|p| Point64::new(js_round(p.x * SCALE) as i64, js_round(p.y * SCALE) as i64)).collect();
    while out.len() > 1 && out.first() == out.last() {
        out.pop();
    }
    out
}

/// Clipper integers to mm.
pub fn from64(p: &Path64) -> Vec<Point> {
    p.iter().map(|q| Point::new(q.x as f64 / SCALE, q.y as f64 / SCALE)).collect()
}

/// Signed area in Clipper units (positive = counter-clockwise with Y up).
pub fn area(p: &Path64) -> f64 {
    area64(p)
}

/// Offsets closed polygons by `delta_mm` (positive grows) with the given join.
pub fn offset(paths: &Paths64, delta_mm: f64, join: JoinType) -> Paths64 {
    let mut co = ClipperOffset::new(2.0, 0.25, false, false);
    co.add_paths(paths, join, EndType::Polygon);
    let mut out = Paths64::new();
    co.execute(delta_mm * SCALE, &mut out);
    out.retain(|p| p.len() >= 3);
    out
}

/// Union with a fill rule, as a tree of outers and holes.
pub fn union_tree(paths: &Paths64, fill: FillRule) -> PolyTree64 {
    let mut c = Clipper64::new();
    c.add_subject(paths);
    let mut tree = PolyTree64::new();
    let mut open = Paths64::new();
    c.execute_tree(clipper2_rust::ClipType::Union, fill, &mut tree, &mut open);
    tree
}

/// Puts a loop in the form clipper.js's offset returns it in: counter-clockwise, starting
/// at the vertex after the lowest one (rightmost of the lowest), as the page's G-code shows
/// (e.g. `G0 X50.025 Y-28.175` for a 100 x 50 rectangle offset by 3.175 mm).
pub fn canonical_loop(mut p: Path64) -> Path64 {
    if area(&p) < 0.0 {
        p.reverse();
    }
    let n = p.len();
    if n == 0 {
        return p;
    }
    let mut low = 0usize;
    for (i, q) in p.iter().enumerate() {
        let b = p[low];
        if q.y < b.y || (q.y == b.y && q.x > b.x) {
            low = i;
        }
    }
    p.rotate_left((low + 1) % n);
    p
}

/// `cleanPath` (`CNC.html:421-429`): drops points closer than `resolution` to the last kept
/// point, always keeping the first and last.
pub fn clean_path(path: &[Point], resolution: f64) -> Vec<Point> {
    if path.len() < 2 {
        return path.to_vec();
    }
    let mut out = vec![path[0]];
    let mut last = path[0];
    for (i, &p) in path.iter().enumerate().skip(1) {
        if p.distance(last) >= resolution || i == path.len() - 1 {
            out.push(p);
            last = p;
        }
    }
    out
}

/// A canonical loop in mm, closed by repeating its first point, then cleaned.
pub fn loop_points(p: Path64, resolution: f64) -> Vec<Point> {
    let mut pts = from64(&canonical_loop(p));
    if let Some(&f) = pts.first() {
        pts.push(f);
    }
    clean_path(&pts, resolution)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rect_offset_starts_like_clipper_js() {
        let r = to64(&[Point::new(-50., -25.), Point::new(50., -25.), Point::new(50., 25.), Point::new(-50., 25.)]);
        let out = offset(&vec![r.clone()], 3.175, JoinType::Round);
        assert_eq!(out.len(), 1);
        let l = loop_points(out[0].clone(), 0.1);
        assert!(l[0].approx_eq(Point::new(50.025, -28.175), 0.03), "{:?}", l[0]);
        assert!(l[1].x > l[0].x);
        let inner = offset(&vec![r], -3.175, JoinType::Round);
        let l = loop_points(inner[0].clone(), 0.1);
        assert!(l[0].approx_eq(Point::new(46.825, 21.825), 1e-6), "{:?}", l[0]);
        assert!(l[1].approx_eq(Point::new(-46.825, 21.825), 1e-6));
        assert_eq!(js_round(-2.5), -2.0);
        assert_eq!(js_round(2.5), 3.0);
    }

    #[test]
    fn clean_keeps_ends() {
        let pts: Vec<Point> = (0..=10).map(|i| Point::new(i as f64 * 0.03, 0.)).collect();
        let c = clean_path(&pts, 0.1);
        assert_eq!(c.first(), pts.first());
        assert_eq!(c.last(), pts.last());
        assert_eq!(c.len(), 4);
    }
}
