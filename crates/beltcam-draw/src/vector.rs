//! Resolution for vector paths (SVG / DXF), ported from `draw.html:1529-1613`: collinear runs
//! become one segment, segments at least one resolution step long are kept as they are, and
//! the short segments of flattened curves are resampled at the resolution step.

use beltcam_core::Point;

/// `mergeCollinear` (draw.html:1529-1566): a sleeve algorithm that drops points lying within
/// `tol` of the line through their neighbours. O(n).
fn merge_collinear(pts: &[Point], tol: f64) -> Vec<Point> {
    let n = pts.len();
    if n == 0 {
        return Vec::new();
    }
    let mut out = vec![pts[0]];
    let mut i = 0;
    while i < n - 1 {
        let a = pts[i];
        let (mut lo_x, mut lo_y, mut hi_x, mut hi_y, mut has) = (0.0, 0.0, 0.0, 0.0, false);
        let mut j = i + 1;
        loop {
            // pts[j] is a candidate middle point: narrow the allowed direction cone.
            let (vx, vy) = (pts[j].x - a.x, pts[j].y - a.y);
            let dist = (vx * vx + vy * vy).sqrt();
            if dist > tol {
                let sn = tol / dist;
                let cs = (1.0 - sn * sn).sqrt();
                let (nlx, nly) = (vx * cs + vy * sn, -vx * sn + vy * cs);
                let (nhx, nhy) = (vx * cs - vy * sn, vx * sn + vy * cs);
                if !has {
                    (lo_x, lo_y, hi_x, hi_y, has) = (nlx, nly, nhx, nhy, true);
                } else {
                    if lo_x * nly - lo_y * nlx > 0.0 {
                        (lo_x, lo_y) = (nlx, nly);
                    }
                    if nhx * hi_y - nhy * hi_x > 0.0 {
                        (hi_x, hi_y) = (nhx, nhy);
                    }
                }
            }
            if j + 1 >= n {
                break;
            }
            let (wx, wy) = (pts[j + 1].x - a.x, pts[j + 1].y - a.y);
            let w2 = wx * wx + wy * wy;
            if w2 == 0.0 || w2 < dist * dist {
                break; // repeated point or turning back
            }
            if has {
                if lo_x * wy - lo_y * wx < 0.0 || wx * hi_y - wy * hi_x < 0.0 {
                    break;
                }
                if wx * (lo_x + hi_x) + wy * (lo_y + hi_y) <= 0.0 {
                    break;
                }
            }
            j += 1;
        }
        out.push(pts[j]);
        i = j;
    }
    out
}

/// `resamplePath` (draw.html:1568-1613). `seg` is the resolution step and `min_seg` the smallest
/// step allowed, both in the units of `pts`; `collinear_tol` is the sleeve width.
pub(crate) fn resample_path(pts: &[Point], seg: f64, min_seg: f64, collinear_tol: f64) -> Vec<Point> {
    if pts.len() < 2 {
        return pts.to_vec();
    }
    let target = seg.max(min_seg);
    let merged = merge_collinear(pts, collinear_tol);
    if merged.len() < 2 {
        return merged;
    }
    let mut res = vec![merged[0]];
    let mut last = merged[0];
    let mut acc = 0.0;
    for k in 1..merged.len() {
        let (p1, p2) = (merged[k - 1], merged[k]);
        let (dx, dy) = (p2.x - p1.x, p2.y - p1.y);
        let d = (dx * dx + dy * dy).sqrt();
        if d == 0.0 {
            continue;
        }
        if d >= target {
            // A long straight segment: keep only its end points.
            if acc > 0.0 && (last.x != p1.x || last.y != p1.y) {
                res.push(p1);
            }
            res.push(p2);
            last = p2;
            acc = 0.0;
            continue;
        }
        let (mut rem, mut pos) = (d, 0.0);
        // `rem` shrinks by `target - acc > 0` per step; the counter also guards against
        // floating-point absorption when `target` is tiny compared with `d`.
        let max_steps = (d / target) as usize + 2;
        let mut steps = 0;
        while rem + acc >= target && steps < max_steps {
            steps += 1;
            let mv = target - acc;
            let r = (pos + mv) / d;
            let n = Point::new(p1.x + dx * r, p1.y + dy * r);
            res.push(n);
            last = n;
            pos += mv;
            rem -= mv;
            acc = 0.0;
        }
        acc += rem;
    }
    let end = merged[merged.len() - 1];
    if (end.x - last.x).hypot(end.y - last.y) > 1e-6 {
        res.push(end);
    }
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn straight_runs_collapse_and_curves_resample() {
        let line: Vec<Point> = (0..=100).map(|i| Point::new(i as f64 * 0.1, 0.0)).collect();
        let r = resample_path(&line, 1.0, 0.01, 0.02);
        assert_eq!(r, vec![Point::new(0.0, 0.0), Point::new(10.0, 0.0)]);

        let circle: Vec<Point> = (0..=360)
            .map(|i| {
                let a = (i as f64).to_radians();
                Point::new(10.0 * a.cos(), 10.0 * a.sin())
            })
            .collect();
        let r = resample_path(&circle, 1.0, 0.01, 0.02);
        // Circumference 62.8 at 1 unit steps.
        // Collinear merging joins some 1° chords into segments >= 1 that are kept whole.
        assert!((45..=66).contains(&r.len()), "{}", r.len());
        assert_eq!(r.first(), circle.first());
        assert!(r.last().unwrap().approx_eq(*circle.last().unwrap(), 1e-9));
    }

    #[test]
    fn degenerate_input() {
        assert!(resample_path(&[], 1.0, 0.01, 0.02).is_empty());
        let same = vec![Point::new(1.0, 1.0); 5];
        let r = resample_path(&same, 1.0, 0.01, 0.02);
        assert!(!r.is_empty());
    }
}
