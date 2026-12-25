//! Hatch fill, ported from `generateFillLines` (draw.html:2044-2109).
//!
//! All selected shapes are filled together with the even-odd rule, so a selected hole inside a
//! selected outline stays empty. Scan lines run at `angle` (degrees, in the page's Y-down frame)
//! and are `spacing` apart, starting one spacing in from the lowest rotated coordinate.

use beltcam_core::Point;

/// The original gives up above this many scan lines (draw.html:2078-2081).
pub(crate) const MAX_LINES: f64 = 200_000.0;

/// Result of [`fill_lines`].
pub(crate) enum Hatch {
    /// Each line is `[start, end]`, start at the lower rotated x.
    Lines(Vec<[Point; 2]>),
    /// More than [`MAX_LINES`] scan lines would be needed; `estimate` is how many.
    TooMany { estimate: f64 },
}

/// Scan-line fill of `paths` (each treated as a closed polygon) at `deg` degrees, `spacing` apart.
pub(crate) fn fill_lines(paths: &[&[Point]], deg: f64, spacing: f64) -> Hatch {
    let mut lines = Vec::new();
    if paths.is_empty() || spacing.is_nan() || spacing <= 1e-6 {
        return Hatch::Lines(lines);
    }
    let rad = deg * std::f64::consts::PI / 180.0;
    let (cos, sin) = (rad.cos(), rad.sin());

    struct Edge {
        x1: f64,
        y1: f64,
        x2: f64,
        y2: f64,
        ymin: f64,
        ymax: f64,
    }
    let mut edges = Vec::new();
    let (mut min_y, mut max_y) = (f64::INFINITY, f64::NEG_INFINITY);
    for path in paths {
        let n = path.len();
        let rot: Vec<(f64, f64)> = path.iter().map(|p| (p.x * cos + p.y * sin, -p.x * sin + p.y * cos)).collect();
        for &(_, ry) in &rot {
            min_y = min_y.min(ry);
            max_y = max_y.max(ry);
        }
        for i in 0..n {
            let k = (i + 1) % n;
            let ((x1, y1), (x2, y2)) = (rot[i], rot[k]);
            if y1 == y2 {
                continue; // horizontal edges never cross a scan line
            }
            edges.push(Edge { x1, y1, x2, y2, ymin: y1.min(y2), ymax: y1.max(y2) });
        }
    }
    if max_y.partial_cmp(&min_y).is_none_or(|o| o.is_lt()) {
        return Hatch::Lines(lines);
    }
    let estimate = (max_y - min_y) / spacing;
    if estimate > MAX_LINES {
        return Hatch::TooMany { estimate };
    }
    edges.sort_by(|a, b| a.ymin.total_cmp(&b.ymin));
    let mut next_edge = 0;
    let mut active: Vec<usize> = Vec::new();
    let line_count = ((max_y - min_y) / spacing).floor() as usize;
    let mut inters: Vec<f64> = Vec::new();
    for n in 1..=line_count {
        let y = min_y + n as f64 * spacing;
        if y >= max_y {
            break;
        }
        while next_edge < edges.len() && edges[next_edge].ymin <= y {
            active.push(next_edge);
            next_edge += 1;
        }
        active.retain(|&e| edges[e].ymax > y);
        inters.clear();
        for &e in &active {
            let e = &edges[e];
            inters.push(e.x1 + (y - e.y1) * (e.x2 - e.x1) / (e.y2 - e.y1));
        }
        inters.sort_by(f64::total_cmp);
        for pair in inters.chunks_exact(2) {
            let (a, b) = (pair[0], pair[1]);
            lines.push([
                Point::new(a * cos - y * sin, a * sin + y * cos),
                Point::new(b * cos - y * sin, b * sin + y * cos),
            ]);
        }
    }
    Hatch::Lines(lines)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<Point> {
        vec![Point::new(x0, y0), Point::new(x1, y0), Point::new(x1, y1), Point::new(x0, y1)]
    }

    fn lines(h: Hatch) -> Vec<[Point; 2]> {
        match h {
            Hatch::Lines(l) => l,
            Hatch::TooMany { .. } => panic!("too many"),
        }
    }

    #[test]
    fn square_rows_follow_spacing() {
        let sq = rect(0.0, 0.0, 10.0, 10.0);
        let l = lines(fill_lines(&[&sq], 0.0, 1.0));
        assert_eq!(l.len(), 9);
        assert!(l.iter().all(|s| s[0].y == s[1].y && (s[1].x - s[0].x - 10.0).abs() < 1e-9));
        // cos(90°) is not exactly 0, so the last scan line may land on the edge (as in the page).
        let l = lines(fill_lines(&[&sq], 90.0, 2.0));
        assert!((4..=5).contains(&l.len()), "{}", l.len());
        assert!(l.iter().all(|s| (s[0].x - s[1].x).abs() < 1e-9));
    }

    #[test]
    fn holes_are_skipped() {
        let outer = rect(0.0, 0.0, 30.0, 30.0);
        let hole = rect(10.0, 10.0, 20.0, 20.0);
        let l = lines(fill_lines(&[&outer, &hole], 0.0, 1.0));
        for s in &l {
            let mid = s[0].lerp(s[1], 0.5);
            assert!(!(mid.x > 10.0 && mid.x < 20.0 && mid.y > 10.0 && mid.y < 20.0));
        }
        assert_eq!(l.iter().filter(|s| s[0].y > 10.0 && s[0].y < 20.0).count(), 2 * 9);
    }

    #[test]
    fn cap_and_degenerate() {
        let big = rect(0.0, 0.0, 10.0, 1e6);
        assert!(matches!(fill_lines(&[&big], 0.0, 1.0), Hatch::TooMany { .. }));
        assert!(lines(fill_lines(&[&big], 0.0, 0.0)).is_empty());
        assert!(lines(fill_lines(&[], 0.0, 1.0)).is_empty());
        let flat = vec![Point::new(0.0, 0.0), Point::new(1.0, 0.0)];
        assert!(lines(fill_lines(&[&flat], 0.0, 1.0)).is_empty());
    }
}
