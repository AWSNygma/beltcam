//! 2D geometry: points, polylines, bounds and affine transforms. Units are millimetres.

use serde::{Deserialize, Serialize};
use std::ops::{Add, AddAssign, Mul, Neg, Sub, SubAssign};

/// Values closer than this are treated as equal (mm).
pub const EPS: f64 = 1e-9;

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

impl Point {
    pub const ZERO: Point = Point { x: 0.0, y: 0.0 };

    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }
    pub fn dot(self, o: Point) -> f64 {
        self.x * o.x + self.y * o.y
    }
    /// z component of the 3D cross product.
    pub fn cross(self, o: Point) -> f64 {
        self.x * o.y - self.y * o.x
    }
    pub fn length(self) -> f64 {
        self.x.hypot(self.y)
    }
    pub fn distance(self, o: Point) -> f64 {
        (self - o).length()
    }
    pub fn distance_sq(self, o: Point) -> f64 {
        let d = self - o;
        d.dot(d)
    }
    pub fn lerp(self, o: Point, t: f64) -> Point {
        self + (o - self) * t
    }
    /// Unit vector in the same direction, or zero for a zero vector.
    pub fn normalized(self) -> Point {
        let l = self.length();
        if l < EPS { Point::ZERO } else { self * (1.0 / l) }
    }
    /// Rotated 90° counter-clockwise.
    pub fn perp(self) -> Point {
        Point::new(-self.y, self.x)
    }
    pub fn rotated(self, radians: f64) -> Point {
        let (s, c) = radians.sin_cos();
        Point::new(self.x * c - self.y * s, self.x * s + self.y * c)
    }
    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite()
    }
    pub fn approx_eq(self, o: Point, tol: f64) -> bool {
        self.distance_sq(o) <= tol * tol
    }
}

impl Add for Point {
    type Output = Point;
    fn add(self, o: Point) -> Point {
        Point::new(self.x + o.x, self.y + o.y)
    }
}
impl AddAssign for Point {
    fn add_assign(&mut self, o: Point) {
        self.x += o.x;
        self.y += o.y;
    }
}
impl Sub for Point {
    type Output = Point;
    fn sub(self, o: Point) -> Point {
        Point::new(self.x - o.x, self.y - o.y)
    }
}
impl SubAssign for Point {
    fn sub_assign(&mut self, o: Point) {
        self.x -= o.x;
        self.y -= o.y;
    }
}
impl Mul<f64> for Point {
    type Output = Point;
    fn mul(self, k: f64) -> Point {
        Point::new(self.x * k, self.y * k)
    }
}
impl Neg for Point {
    type Output = Point;
    fn neg(self) -> Point {
        Point::new(-self.x, -self.y)
    }
}

/// Axis-aligned bounding box. An empty box has `min > max`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Bounds {
    pub min: Point,
    pub max: Point,
}

impl Default for Bounds {
    fn default() -> Self {
        Self::EMPTY
    }
}

impl Bounds {
    pub const EMPTY: Bounds = Bounds {
        min: Point { x: f64::INFINITY, y: f64::INFINITY },
        max: Point { x: f64::NEG_INFINITY, y: f64::NEG_INFINITY },
    };

    pub fn from_points<'a>(pts: impl IntoIterator<Item = &'a Point>) -> Bounds {
        let mut b = Bounds::EMPTY;
        for p in pts {
            b.include(*p);
        }
        b
    }
    pub fn include(&mut self, p: Point) {
        self.min.x = self.min.x.min(p.x);
        self.min.y = self.min.y.min(p.y);
        self.max.x = self.max.x.max(p.x);
        self.max.y = self.max.y.max(p.y);
    }
    pub fn union(self, o: Bounds) -> Bounds {
        Bounds {
            min: Point::new(self.min.x.min(o.min.x), self.min.y.min(o.min.y)),
            max: Point::new(self.max.x.max(o.max.x), self.max.y.max(o.max.y)),
        }
    }
    pub fn is_empty(&self) -> bool {
        !(self.min.x <= self.max.x && self.min.y <= self.max.y)
    }
    /// Width, or 0 for an empty box.
    pub fn width(&self) -> f64 {
        if self.is_empty() { 0.0 } else { self.max.x - self.min.x }
    }
    /// Height, or 0 for an empty box.
    pub fn height(&self) -> f64 {
        if self.is_empty() { 0.0 } else { self.max.y - self.min.y }
    }
    pub fn center(&self) -> Point {
        if self.is_empty() { Point::ZERO } else { self.min.lerp(self.max, 0.5) }
    }
    pub fn contains(&self, p: Point) -> bool {
        p.x >= self.min.x && p.x <= self.max.x && p.y >= self.min.y && p.y <= self.max.y
    }
    pub fn contains_bounds(&self, o: &Bounds) -> bool {
        !o.is_empty() && self.contains(o.min) && self.contains(o.max)
    }
    pub fn expanded(&self, by: f64) -> Bounds {
        if self.is_empty() {
            return *self;
        }
        Bounds { min: self.min - Point::new(by, by), max: self.max + Point::new(by, by) }
    }
}

/// A polyline. `closed` means there is an implicit segment from the last point back to the
/// first; the first point is **not** repeated at the end.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Path {
    pub points: Vec<Point>,
    pub closed: bool,
}

impl Path {
    pub fn new(points: Vec<Point>, closed: bool) -> Self {
        let mut p = Self { points, closed };
        p.normalize_closure();
        p
    }
    pub fn open(points: Vec<Point>) -> Self {
        Self::new(points, false)
    }
    pub fn closed(points: Vec<Point>) -> Self {
        Self::new(points, true)
    }

    /// For a closed path, drop a repeated final point equal to the first.
    pub fn normalize_closure(&mut self) {
        if self.closed {
            while self.points.len() > 1 && self.points[0].approx_eq(*self.points.last().unwrap(), 1e-7) {
                self.points.pop();
            }
        }
    }

    pub fn len(&self) -> usize {
        self.points.len()
    }
    pub fn is_empty(&self) -> bool {
        self.points.is_empty()
    }
    pub fn first(&self) -> Option<Point> {
        self.points.first().copied()
    }
    /// Where the tool ends after following the path (the first point again if closed).
    pub fn end(&self) -> Option<Point> {
        if self.closed { self.first() } else { self.points.last().copied() }
    }

    /// Segments, including the closing one for a closed path.
    pub fn segments(&self) -> impl Iterator<Item = (Point, Point)> + '_ {
        let n = self.points.len();
        let count = if self.closed && n > 1 { n } else { n.saturating_sub(1) };
        (0..count).map(move |i| (self.points[i], self.points[(i + 1) % n]))
    }

    /// Points in the order the tool visits them, repeating the first at the end when closed.
    pub fn tool_points(&self) -> impl Iterator<Item = Point> + '_ {
        let extra = if self.closed { self.points.first().copied() } else { None };
        self.points.iter().copied().chain(extra)
    }

    pub fn length(&self) -> f64 {
        self.segments().map(|(a, b)| a.distance(b)).sum()
    }

    /// Shoelace area; positive when counter-clockwise (Y up). Treats the path as closed.
    pub fn signed_area(&self) -> f64 {
        let n = self.points.len();
        if n < 3 {
            return 0.0;
        }
        let mut a = 0.0;
        for i in 0..n {
            a += self.points[i].cross(self.points[(i + 1) % n]);
        }
        a * 0.5
    }
    pub fn area(&self) -> f64 {
        self.signed_area().abs()
    }
    pub fn is_ccw(&self) -> bool {
        self.signed_area() > 0.0
    }

    pub fn reverse(&mut self) {
        self.points.reverse();
    }
    pub fn reversed(&self) -> Path {
        let mut p = self.clone();
        p.reverse();
        p
    }

    pub fn bounds(&self) -> Bounds {
        Bounds::from_points(&self.points)
    }

    pub fn is_finite(&self) -> bool {
        self.points.iter().all(|p| p.is_finite())
    }

    /// Even-odd point-in-polygon test (treats the path as closed).
    pub fn contains(&self, p: Point) -> bool {
        let n = self.points.len();
        if n < 3 {
            return false;
        }
        let mut inside = false;
        let mut j = n - 1;
        for i in 0..n {
            let (a, b) = (self.points[i], self.points[j]);
            if (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x {
                inside = !inside;
            }
            j = i;
        }
        inside
    }

    pub fn transform(&mut self, t: &Transform) {
        for p in &mut self.points {
            *p = t.apply(*p);
        }
    }
    pub fn transformed(&self, t: &Transform) -> Path {
        let mut p = self.clone();
        p.transform(t);
        p
    }

    /// Ramer-Douglas-Peucker simplification with tolerance `tol` (mm). Keeps the end points of
    /// open paths. Closed paths keep at least 3 points.
    pub fn simplified(&self, tol: f64) -> Path {
        if self.points.len() < 3 || tol <= 0.0 {
            return self.clone();
        }
        let pts: Vec<Point> = if self.closed {
            // Split a closed loop at the point farthest from the first so both halves are open.
            let far = (1..self.points.len())
                .max_by(|&a, &b| {
                    self.points[0].distance_sq(self.points[a]).total_cmp(&self.points[0].distance_sq(self.points[b]))
                })
                .unwrap();
            let mut first: Vec<Point> = self.points[..=far].to_vec();
            let mut second: Vec<Point> = self.points[far..].to_vec();
            second.push(self.points[0]);
            first = rdp(&first, tol);
            second = rdp(&second, tol);
            first.pop();
            first.extend(second);
            first.pop();
            if first.len() < 3 {
                return self.clone();
            }
            first
        } else {
            rdp(&self.points, tol)
        };
        Path { points: pts, closed: self.closed }
    }

    /// Splits segments so none is longer than `max_len` (mm).
    pub fn densified(&self, max_len: f64) -> Path {
        if max_len <= 0.0 || self.points.is_empty() {
            return self.clone();
        }
        let mut out = Vec::with_capacity(self.points.len());
        for (a, b) in self.segments() {
            out.push(a);
            let n = (a.distance(b) / max_len).ceil() as usize;
            for k in 1..n {
                out.push(a.lerp(b, k as f64 / n as f64));
            }
        }
        if !self.closed {
            out.push(*self.points.last().unwrap());
        }
        Path { points: out, closed: self.closed }
    }

    /// Removes consecutive points closer than `min_dist` (mm), keeping the last point of an
    /// open path.
    pub fn dedup(&self, min_dist: f64) -> Path {
        let mut out: Vec<Point> = Vec::with_capacity(self.points.len());
        for &p in &self.points {
            if out.last().is_none_or(|q| q.distance(p) >= min_dist) {
                out.push(p);
            }
        }
        if !self.closed
            && let (Some(&last), Some(q)) = (self.points.last(), out.last_mut())
        {
            *q = last;
        }
        Path::new(out, self.closed)
    }

    /// Point at distance `s` along the path (clamped).
    pub fn point_at(&self, s: f64) -> Option<Point> {
        let mut left = s.max(0.0);
        let mut last = None;
        for (a, b) in self.segments() {
            let l = a.distance(b);
            if left <= l {
                return Some(if l < EPS { a } else { a.lerp(b, left / l) });
            }
            left -= l;
            last = Some(b);
        }
        last.or(self.first())
    }
}

fn rdp(pts: &[Point], tol: f64) -> Vec<Point> {
    if pts.len() < 3 {
        return pts.to_vec();
    }
    let mut keep = vec![false; pts.len()];
    keep[0] = true;
    *keep.last_mut().unwrap() = true;
    let mut stack = vec![(0usize, pts.len() - 1)];
    while let Some((s, e)) = stack.pop() {
        let (a, b) = (pts[s], pts[e]);
        let mut best = (0.0, 0);
        for (i, &p) in pts.iter().enumerate().take(e).skip(s + 1) {
            let d = point_segment_distance(p, a, b);
            if d > best.0 {
                best = (d, i);
            }
        }
        if best.0 > tol {
            keep[best.1] = true;
            stack.push((s, best.1));
            stack.push((best.1, e));
        }
    }
    pts.iter().zip(keep).filter(|(_, k)| *k).map(|(p, _)| *p).collect()
}

/// Distance from `p` to segment `a`-`b`.
pub fn point_segment_distance(p: Point, a: Point, b: Point) -> f64 {
    let ab = b - a;
    let l2 = ab.dot(ab);
    if l2 < EPS * EPS {
        return p.distance(a);
    }
    let t = ((p - a).dot(ab) / l2).clamp(0.0, 1.0);
    p.distance(a + ab * t)
}

/// Bounds of many paths.
pub fn bounds_of<'a>(paths: impl IntoIterator<Item = &'a Path>) -> Bounds {
    paths.into_iter().fold(Bounds::EMPTY, |b, p| b.union(p.bounds()))
}

/// 2D affine transform: `x' = a*x + c*y + e`, `y' = b*x + d*y + f` (SVG matrix order).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Transform {
    pub a: f64,
    pub b: f64,
    pub c: f64,
    pub d: f64,
    pub e: f64,
    pub f: f64,
}

impl Default for Transform {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Transform {
    pub const IDENTITY: Transform = Transform { a: 1.0, b: 0.0, c: 0.0, d: 1.0, e: 0.0, f: 0.0 };

    pub fn translate(dx: f64, dy: f64) -> Self {
        Transform { e: dx, f: dy, ..Self::IDENTITY }
    }
    pub fn scale(sx: f64, sy: f64) -> Self {
        Transform { a: sx, d: sy, ..Self::IDENTITY }
    }
    pub fn uniform(s: f64) -> Self {
        Self::scale(s, s)
    }
    /// Counter-clockwise rotation about the origin.
    pub fn rotate(radians: f64) -> Self {
        let (s, c) = radians.sin_cos();
        Transform { a: c, b: s, c: -s, d: c, e: 0.0, f: 0.0 }
    }
    pub fn rotate_deg(degrees: f64) -> Self {
        Self::rotate(degrees.to_radians())
    }
    /// `self` followed by `next`.
    pub fn then(self, next: Transform) -> Transform {
        Transform {
            a: next.a * self.a + next.c * self.b,
            b: next.b * self.a + next.d * self.b,
            c: next.a * self.c + next.c * self.d,
            d: next.b * self.c + next.d * self.d,
            e: next.a * self.e + next.c * self.f + next.e,
            f: next.b * self.e + next.d * self.f + next.f,
        }
    }
    pub fn apply(&self, p: Point) -> Point {
        Point::new(self.a * p.x + self.c * p.y + self.e, self.b * p.x + self.d * p.y + self.f)
    }
    /// Determinant; negative means the transform mirrors (and flips path winding).
    pub fn determinant(&self) -> f64 {
        self.a * self.d - self.b * self.c
    }
    /// The inverse transform, or None when this one collapses the plane (determinant ≈ 0).
    pub fn inverse(&self) -> Option<Transform> {
        let det = self.determinant();
        if !det.is_finite() || det.abs() < 1e-12 {
            return None;
        }
        let (a, b, c, d) = (self.d / det, -self.b / det, -self.c / det, self.a / det);
        Some(Transform { a, b, c, d, e: -(a * self.e + c * self.f), f: -(b * self.e + d * self.f) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use approx::assert_relative_eq;

    fn square() -> Path {
        Path::closed(vec![Point::new(0., 0.), Point::new(10., 0.), Point::new(10., 10.), Point::new(0., 10.)])
    }

    #[test]
    fn area_length_winding() {
        let s = square();
        assert_relative_eq!(s.signed_area(), 100.0);
        assert!(s.is_ccw());
        assert_relative_eq!(s.length(), 40.0);
        assert!(!s.reversed().is_ccw());
        let open = Path::open(s.points.clone());
        assert_relative_eq!(open.length(), 30.0);
    }

    #[test]
    fn closed_drops_repeated_end() {
        let p = Path::closed(vec![Point::new(0., 0.), Point::new(1., 0.), Point::new(1., 1.), Point::new(0., 0.)]);
        assert_eq!(p.len(), 3);
        assert_eq!(p.tool_points().count(), 4);
    }

    #[test]
    fn contains() {
        let s = square();
        assert!(s.contains(Point::new(5., 5.)));
        assert!(!s.contains(Point::new(15., 5.)));
    }

    #[test]
    fn simplify_keeps_corners() {
        let s = square().densified(1.0);
        assert_eq!(s.len(), 40);
        let k = s.simplified(0.01);
        assert_eq!(k.len(), 4);
        assert_relative_eq!(k.area(), 100.0);
    }

    #[test]
    fn transform_compose() {
        let t = Transform::translate(5., 0.).then(Transform::rotate_deg(90.));
        let p = t.apply(Point::new(1., 0.));
        assert!(p.approx_eq(Point::new(0., 6.), 1e-12));
        assert!(Transform::scale(1., -1.).determinant() < 0.);
        let inv = t.inverse().unwrap();
        assert!(inv.apply(t.apply(Point::new(3., -7.))).approx_eq(Point::new(3., -7.), 1e-12));
        assert!(Transform::scale(0., 1.).inverse().is_none());
    }

    #[test]
    fn bounds() {
        let b = square().bounds();
        assert_eq!(b.width(), 10.);
        assert_eq!(b.center(), Point::new(5., 5.));
        assert!(Bounds::EMPTY.is_empty());
        assert_eq!(Bounds::EMPTY.width(), 0.);
    }

    #[test]
    fn point_at() {
        let s = square();
        assert!(s.point_at(15.).unwrap().approx_eq(Point::new(10., 5.), 1e-12));
        assert!(s.point_at(1000.).unwrap().approx_eq(Point::new(0., 0.), 1e-12));
    }
}
