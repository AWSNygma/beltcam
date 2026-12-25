//! Helpers shared by the importers.

use beltcam_core::{Diagnostic, Drawing, Path, Point, Transform};

/// An open path whose ends are closer than this (mm) is reported as closed.
pub(crate) const CLOSE_EPS: f64 = 1e-6;

/// Consecutive points closer than this (mm) are merged.
const DEDUP_EPS: f64 = 1e-9;

/// Most points one import may produce; past this the importer stops and reports it.
pub(crate) const MAX_POINTS: usize = 20_000_000;

/// Why [`finish_path`] dropped a path.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Dropped {
    /// Fewer than two distinct points.
    Degenerate,
    /// A coordinate was NaN or infinite.
    NotFinite,
}

/// Turns raw points into a [`Path`]: rejects non-finite points, merges exact duplicates, and
/// marks an open path whose ends meet as closed (dropping the repeated end point).
pub(crate) fn finish_path(mut points: Vec<Point>, closed: bool) -> Result<Path, Dropped> {
    if points.iter().any(|p| !p.is_finite()) {
        return Err(Dropped::NotFinite);
    }
    points.dedup_by(|b, a| a.distance(*b) < DEDUP_EPS);
    let closed = closed
        || (points.len() > 2
            && match (points.first(), points.last()) {
                (Some(a), Some(b)) => a.distance(*b) < CLOSE_EPS,
                _ => false,
            });
    if closed {
        while points.len() > 1 && points.first().zip(points.last()).is_some_and(|(a, b)| a.distance(*b) < CLOSE_EPS) {
            points.pop();
        }
    }
    if points.len() < 2 {
        return Err(Dropped::Degenerate);
    }
    Ok(Path { points, closed })
}

/// JavaScript's `Math.round`: halves round up (towards +infinity).
pub(crate) fn js_round(x: f64) -> f64 {
    (x + 0.5).floor()
}

/// Largest stretch factor of a transform's linear part (its largest singular value).
pub(crate) fn max_scale(t: &Transform) -> f64 {
    let s = t.a * t.a + t.b * t.b + t.c * t.c + t.d * t.d;
    let det = t.determinant();
    let disc = (s * s - 4.0 * det * det).max(0.0).sqrt();
    ((s + disc) * 0.5).sqrt()
}

/// Adds the "nothing to import" warning when a drawing has no paths.
pub(crate) fn warn_if_empty(d: &mut Drawing) {
    if d.paths.is_empty() {
        d.diagnostics.push(Diagnostic::warning("import.empty", "The file contains no paths that can be imported."));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finish_path_rules() {
        let sq = vec![Point::new(0., 0.), Point::new(1., 0.), Point::new(1., 1.), Point::new(0., 0.)];
        let p = finish_path(sq.clone(), false).unwrap();
        assert!(p.closed, "ends meet -> closed");
        assert_eq!(p.len(), 3);
        let open = finish_path(vec![Point::new(0., 0.), Point::new(1., 0.), Point::new(1., 1.)], false).unwrap();
        assert!(!open.closed);
        assert_eq!(finish_path(vec![Point::new(1., 1.), Point::new(1., 1.)], false), Err(Dropped::Degenerate));
        assert_eq!(finish_path(vec![Point::new(f64::NAN, 1.), Point::new(1., 1.)], false), Err(Dropped::NotFinite));
        let dup = finish_path(vec![Point::new(0., 0.), Point::new(0., 0.), Point::new(2., 0.)], false).unwrap();
        assert_eq!(dup.len(), 2);
    }

    #[test]
    fn js_round_and_scale() {
        assert_eq!(js_round(2.5), 3.0);
        assert_eq!(js_round(-2.5), -2.0);
        assert!((max_scale(&Transform::scale(2.0, -3.0)) - 3.0).abs() < 1e-12);
        assert!((max_scale(&Transform::rotate_deg(30.0).then(Transform::uniform(4.0))) - 4.0).abs() < 1e-12);
    }
}
