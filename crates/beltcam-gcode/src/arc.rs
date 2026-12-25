//! Arc geometry for G2/G3 in the XY plane.

use beltcam_core::Point;
use std::f64::consts::{PI, TAU};

/// Centre of an arc given by its radius word `R`, following the usual G-code rule (GRBL,
/// LinuxCNC): positive R is the short way round (≤ 180°), negative R the long way.
///
/// Returns the centre and whether the radius had to be enlarged because it was shorter than
/// half the chord (then the arc is a half circle). None when start and end are the same point,
/// which does not define an R arc.
pub fn center_from_radius(from: Point, to: Point, r: f64, clockwise: bool) -> Option<(Point, bool)> {
    let d = to - from;
    let chord = d.length();
    if chord < 1e-9 || !r.is_finite() || r == 0.0 {
        return None;
    }
    let h2 = r * r - chord * chord / 4.0;
    let enlarged = h2 < 0.0;
    let h = h2.max(0.0).sqrt();
    // Unit normal to the left of the chord direction.
    let left = Point::new(-d.y / chord, d.x / chord);
    // A clockwise short arc has its centre to the right of the chord; counter-clockwise to the left.
    let mut side = if clockwise { -1.0 } else { 1.0 };
    if r < 0.0 {
        side = -side;
    }
    let mid = from.lerp(to, 0.5);
    Some((mid + left * (side * h), enlarged))
}

/// Signed sweep angle from `from` to `to` around `center` (negative = clockwise). Equal start
/// and end points give a full turn, as GORDIX Studio and GRBL do for I/J arcs.
pub fn sweep(center: Point, from: Point, to: Point, clockwise: bool) -> f64 {
    let a0 = (from.y - center.y).atan2(from.x - center.x);
    let a1 = (to.y - center.y).atan2(to.x - center.x);
    let mut diff = a1 - a0;
    if from.approx_eq(to, 1e-7) {
        diff = 0.0;
    }
    if clockwise {
        if diff >= 0.0 {
            diff -= TAU;
        }
    } else if diff <= 0.0 {
        diff += TAU;
    }
    diff
}

/// Number of chords for an arc so that no chord is farther than `tol` from the true arc,
/// between 1 and `max`.
pub fn chord_count(radius: f64, sweep: f64, tol: f64, max: usize) -> usize {
    let max = max.max(1);
    if !(radius.is_finite() && sweep.is_finite()) || radius <= 0.0 {
        return 1;
    }
    let tol = tol.max(1e-6);
    let step = if tol >= radius { PI / 2.0 } else { 2.0 * (1.0 - tol / radius).acos() };
    if step <= 0.0 || !step.is_finite() {
        return max;
    }
    let n = (sweep.abs() / step).ceil();
    if n.is_finite() { (n as usize).clamp(1, max) } else { max }
}

/// Points along an arc (excluding the start, including the exact end), interpolating radius
/// and Z linearly so arcs whose end radius differs slightly still end on their end point.
pub fn flatten(
    center: Point,
    (from, z0): (Point, f64),
    (to, z1): (Point, f64),
    sweep: f64,
    tol: f64,
    max: usize,
) -> Vec<(Point, f64)> {
    let r0 = from.distance(center);
    let r1 = to.distance(center);
    let n = chord_count(r0.max(r1), sweep, tol, max);
    let a0 = (from.y - center.y).atan2(from.x - center.x);
    let mut out = Vec::with_capacity(n);
    for k in 1..=n {
        if k == n {
            out.push((to, z1));
            break;
        }
        let t = k as f64 / n as f64;
        let a = a0 + sweep * t;
        let r = r0 + (r1 - r0) * t;
        out.push((Point::new(center.x + r * a.cos(), center.y + r * a.sin()), z0 + (z1 - z0) * t));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn radius_centres() {
        // CW quarter from (0,1) to (1,0): short way is around the origin.
        let (c, e) = center_from_radius(Point::new(0.0, 1.0), Point::new(1.0, 0.0), 1.0, true).unwrap();
        assert!(c.approx_eq(Point::ZERO, 1e-9), "{c:?}");
        assert!(!e);
        // Negative R: the long way, centre at (1,1).
        let (c, _) = center_from_radius(Point::new(0.0, 1.0), Point::new(1.0, 0.0), -1.0, true).unwrap();
        assert!(c.approx_eq(Point::new(1.0, 1.0), 1e-9));
        // CCW quarter from (1,0) to (0,1) around the origin.
        let (c, _) = center_from_radius(Point::new(1.0, 0.0), Point::new(0.0, 1.0), 1.0, false).unwrap();
        assert!(c.approx_eq(Point::ZERO, 1e-9));
        // Too small a radius gives a half circle and is flagged.
        let (c, e) = center_from_radius(Point::new(-1.0, 0.0), Point::new(1.0, 0.0), 0.5, false).unwrap();
        assert!(c.approx_eq(Point::ZERO, 1e-9) && e);
        assert!(center_from_radius(Point::ZERO, Point::ZERO, 1.0, false).is_none());
    }

    #[test]
    fn sweeps_and_full_circles() {
        let c = Point::ZERO;
        let s = sweep(c, Point::new(1.0, 0.0), Point::new(1.0, 0.0), true);
        assert!((s + TAU).abs() < 1e-12);
        let s = sweep(c, Point::new(1.0, 0.0), Point::new(0.0, 1.0), false);
        assert!((s - PI / 2.0).abs() < 1e-12);
        let s = sweep(c, Point::new(1.0, 0.0), Point::new(0.0, 1.0), true);
        assert!((s + 1.5 * PI).abs() < 1e-12);
    }

    #[test]
    fn flatten_ends_exactly() {
        let pts = flatten(Point::ZERO, (Point::new(20.0, 0.0), 0.0), (Point::new(20.0, 0.0), -1.0), -TAU, 0.01, 1024);
        assert_eq!(pts.len(), 100);
        assert_eq!(pts.last().unwrap().0, Point::new(20.0, 0.0));
        assert_eq!(pts.last().unwrap().1, -1.0);
        for (p, _) in &pts {
            assert!((p.length() - 20.0).abs() < 1e-9);
        }
        assert_eq!(chord_count(1e9, TAU, 0.01, 1024), 1024);
        assert_eq!(chord_count(0.0, TAU, 0.01, 1024), 1);
    }
}
