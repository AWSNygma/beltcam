//! Small helpers that reproduce JavaScript number behaviour, so ported code gives the same
//! numbers as GORDIX Studio.

use beltcam_core::Point;

/// JavaScript `Math.round`: halves round towards +infinity (`-2.5` → `-2`).
pub(crate) fn js_round(x: f64) -> f64 {
    let f = x.floor();
    if x - f >= 0.5 { f + 1.0 } else { f }
}

/// `parseFloat(x.toFixed(3))` as JavaScript computes it. Exact ties (only possible for
/// multiples of 1/16 with an odd numerator) round away from zero, as `toFixed` does (it rounds
/// the magnitude and picks the larger candidate); every other value rounds to the nearest
/// thousandth. Rust's `{:.3}` rounds those ties to even instead.
pub(crate) fn js_fixed3(x: f64) -> f64 {
    if !x.is_finite() {
        return x;
    }
    let m = x * 16.0;
    if m.fract() == 0.0 && m.abs() < 1e15 && (m as i64) % 2 != 0 {
        return x.signum() * (((x.abs() * 1000.0).floor() + 1.0) / 1000.0);
    }
    format!("{x:.3}").parse().unwrap_or(x)
}

/// A number the way JavaScript's `String(n)` writes it for ordinary magnitudes
/// (`100`, `0.5`, `33.333333333333336`).
pub(crate) fn js_num(x: f64) -> String {
    if x == 0.0 {
        return "0".to_string();
    }
    format!("{x}")
}

/// `Math.hypot(dx, dy)`.
pub(crate) fn hypot(dx: f64, dy: f64) -> f64 {
    dx.hypot(dy)
}

/// Length of a polyline, plus the closing segment when `closed`.
pub(crate) fn path_length(pts: &[Point], closed: bool) -> f64 {
    let mut l = 0.0;
    for i in 1..pts.len() {
        l += hypot(pts[i].x - pts[i - 1].x, pts[i].y - pts[i - 1].y);
    }
    if closed && pts.len() > 1 {
        let (a, b) = (pts[0], pts[pts.len() - 1]);
        l += hypot(a.x - b.x, a.y - b.y);
    }
    l
}

/// Even-odd point-in-polygon test (the polygon is treated as closed).
pub(crate) fn polygon_contains(pts: &[Point], p: Point) -> bool {
    let n = pts.len();
    if n < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = n - 1;
    for i in 0..n {
        let (a, b) = (pts[i], pts[j]);
        if (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x {
            inside = !inside;
        }
        j = i;
    }
    inside
}

/// Unsigned shoelace area.
pub(crate) fn polygon_area(pts: &[Point]) -> f64 {
    let n = pts.len();
    let mut a = 0.0;
    for i in 0..n {
        a += pts[i].cross(pts[(i + 1) % n]);
    }
    (a * 0.5).abs()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounding_matches_javascript() {
        assert_eq!(js_round(2.5), 3.0);
        assert_eq!(js_round(-2.5), -2.0);
        assert_eq!(js_round(0.49999999999999994), 0.0);
        assert_eq!(js_fixed3(0.0625), 0.063);
        assert_eq!(js_fixed3(-0.0625), -0.063);
        assert_eq!(js_fixed3(-23.3125), -23.313);
        assert_eq!(js_fixed3(1.23449), 1.234);
        assert_eq!(js_fixed3(-25.0005), -25.0); // not an exact tie in binary
        assert_eq!(js_num(100.0), "100");
        assert_eq!(js_num(0.5), "0.5");
        assert_eq!(js_num(-0.0), "0");
    }
}
