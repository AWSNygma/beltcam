//! An imported drawing: paths at true size in millimetres, plus where they came from.
//!
//! Importers produce a [`Drawing`] in the file's own coordinates converted to mm, Y up. They do
//! not centre or rescale it; that is [`Placement`]'s job, so "true size" is the default and any
//! rescale is an explicit user choice.

use serde::{Deserialize, Serialize};

use crate::diag::Diagnostics;
use crate::geom::{Bounds, Path, Point, Transform, bounds_of};
use crate::units::Units;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DrawingPath {
    pub path: Path,
    /// Layer name (DXF layer, SVG `inkscape:label`/`id` of the group, or `""`).
    pub layer: String,
    /// Stroke or entity colour as 0xRRGGBB, when known.
    pub color: Option<u32>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Drawing {
    pub paths: Vec<DrawingPath>,
    /// Units the file declared, or None when it declared none and a default was assumed.
    pub source_units: Option<Units>,
    /// Warnings found while importing (unsupported entities, assumed units, ...).
    pub diagnostics: Diagnostics,
}

impl Drawing {
    pub fn bounds(&self) -> Bounds {
        bounds_of(self.paths.iter().map(|p| &p.path))
    }
    pub fn is_empty(&self) -> bool {
        self.paths.iter().all(|p| p.path.points.len() < 2)
    }
    pub fn transform(&mut self, t: &Transform) {
        let mirror = t.determinant() < 0.0;
        for p in &mut self.paths {
            p.path.transform(t);
            if mirror {
                // Keep each closed path's winding as it was before mirroring.
                p.path.reverse();
            }
        }
    }
    pub fn layers(&self) -> Vec<String> {
        let mut v: Vec<String> = Vec::new();
        for p in &self.paths {
            if !v.contains(&p.layer) {
                v.push(p.layer.clone());
            }
        }
        v
    }

    /// Chains open paths on the same layer whose end points meet within `tol` mm into longer
    /// paths, and closes chains (and single open paths) whose two ends meet. CAD programs
    /// often export a rectangle as four separate LINEs; after joining it is one closed shape
    /// that can be pocketed or cut on the outside. Returns how many joins were made.
    pub fn join_open_paths(&mut self, tol: f64) -> usize {
        use std::collections::HashMap;
        let tol = if tol.is_finite() && tol > 0.0 { tol } else { return 0 };
        let cell = |p: Point| ((p.x / tol).floor() as i64, (p.y / tol).floor() as i64);
        let open: Vec<usize> =
            (0..self.paths.len()).filter(|&i| !self.paths[i].path.closed && self.paths[i].path.len() >= 2).collect();
        let mut grid: HashMap<(i64, i64), Vec<(usize, bool)>> = HashMap::new();
        for &i in &open {
            let p = &self.paths[i].path;
            grid.entry(cell(p.points[0])).or_default().push((i, false));
            grid.entry(cell(*p.points.last().unwrap_or(&p.points[0]))).or_default().push((i, true));
        }
        let mut used = vec![false; self.paths.len()];
        let mut joins = 0;
        let mut out_paths: Vec<DrawingPath> = Vec::new();

        // Finds an unused open path on `layer` with an end within tol of `at`.
        let find = |at: Point, layer: &str, used: &[bool], paths: &[DrawingPath]| -> Option<(usize, bool)> {
            let (cx, cy) = cell(at);
            let mut best: Option<(f64, usize, bool)> = None;
            for dx in -1..=1 {
                for dy in -1..=1 {
                    for &(j, at_end) in grid.get(&(cx + dx, cy + dy)).into_iter().flatten() {
                        if used[j] || paths[j].layer != layer {
                            continue;
                        }
                        let pts = &paths[j].path.points;
                        let q = if at_end { pts[pts.len() - 1] } else { pts[0] };
                        let d = q.distance(at);
                        if d <= tol && best.is_none_or(|b| d < b.0) {
                            best = Some((d, j, at_end));
                        }
                    }
                }
            }
            best.map(|(_, j, e)| (j, e))
        };

        for &i in &open {
            if used[i] {
                continue;
            }
            used[i] = true;
            let layer = self.paths[i].layer.clone();
            let mut chain: Vec<Point> = self.paths[i].path.points.clone();
            // Extend forward from the chain's end, then backward from its start.
            for backward in [false, true] {
                loop {
                    let tip = if backward { chain[0] } else { chain[chain.len() - 1] };
                    if chain.len() > 2 && chain[0].distance(chain[chain.len() - 1]) <= tol {
                        break; // already a loop
                    }
                    let Some((j, at_end)) = find(tip, &layer, &used, &self.paths) else { break };
                    used[j] = true;
                    joins += 1;
                    let mut pts = self.paths[j].path.points.clone();
                    // Orient `pts` so it starts at `tip` when extending forward, ends there backward.
                    if at_end != backward {
                        pts.reverse();
                    }
                    if backward {
                        pts.pop();
                        pts.extend_from_slice(&chain);
                        chain = pts;
                    } else {
                        chain.extend_from_slice(&pts[1..]);
                    }
                }
            }
            let closes = chain.len() > 2 && chain[0].distance(chain[chain.len() - 1]) <= tol;
            if closes {
                chain.pop();
                if chain.len() < 3 {
                    chain = self.paths[i].path.points.clone();
                }
            }
            let closed = closes && chain.len() >= 3;
            out_paths.push(DrawingPath { path: Path::new(chain, closed), layer, color: self.paths[i].color });
        }
        // Keep closed paths and untouched paths in their original order, then the joined ones.
        let mut result: Vec<DrawingPath> =
            self.paths.iter().enumerate().filter(|(i, _)| !open.contains(i)).map(|(_, p)| p.clone()).collect();
        result.extend(out_paths);
        self.paths = result;
        joins
    }
}

/// Where and how big a drawing goes on the table.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Placement {
    /// Uniform scale applied about the drawing's bounding-box centre. 1.0 = true size.
    pub scale: f64,
    /// Rotation in degrees, counter-clockwise, about the bounding-box centre.
    pub rotate_deg: f64,
    pub mirror_x: bool,
    /// Where the bounding-box centre goes, in work coordinates (table centre = 0,0).
    pub center: Point,
}

impl Default for Placement {
    fn default() -> Self {
        Self { scale: 1.0, rotate_deg: 0.0, mirror_x: false, center: Point::ZERO }
    }
}

impl Placement {
    /// Scale that makes a drawing of width `current` come out `target` wide (GORDIX Studio's
    /// "Total Width"). Returns 1.0 when either is not a positive finite number.
    pub fn scale_for_width(current: f64, target: f64) -> f64 {
        if current.is_finite() && target.is_finite() && current > 0.0 && target > 0.0 { target / current } else { 1.0 }
    }

    /// The transform from drawing coordinates to work coordinates.
    pub fn transform_for(&self, bounds: &Bounds) -> Transform {
        let c = bounds.center();
        let s = if self.scale.is_finite() && self.scale > 0.0 { self.scale } else { 1.0 };
        let mut t = Transform::translate(-c.x, -c.y).then(Transform::uniform(s));
        if self.mirror_x {
            t = t.then(Transform::scale(-1.0, 1.0));
        }
        t.then(Transform::rotate_deg(self.rotate_deg)).then(Transform::translate(self.center.x, self.center.y))
    }

    pub fn apply(&self, drawing: &Drawing) -> Drawing {
        let t = self.transform_for(&drawing.bounds());
        let mut d = drawing.clone();
        d.transform(&t);
        d
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placement_centres_and_keeps_true_size() {
        let d = Drawing {
            paths: vec![DrawingPath {
                path: Path::closed(vec![Point::new(100., 100.), Point::new(130., 100.), Point::new(130., 120.)]),
                ..Default::default()
            }],
            ..Default::default()
        };
        let placed = Placement::default().apply(&d);
        let b = placed.bounds();
        assert!((b.width() - 30.).abs() < 1e-9 && (b.height() - 20.).abs() < 1e-9);
        assert!(b.center().approx_eq(Point::ZERO, 1e-9));
        assert!(placed.paths[0].path.is_ccw());
        let mirrored = Placement { mirror_x: true, ..Default::default() }.apply(&d);
        assert!(mirrored.paths[0].path.is_ccw(), "winding preserved under mirror");
        assert_eq!(Placement::scale_for_width(0.0, 100.0), 1.0);
    }

    fn line(a: (f64, f64), b: (f64, f64), layer: &str) -> DrawingPath {
        DrawingPath {
            path: Path::open(vec![Point::new(a.0, a.1), Point::new(b.0, b.1)]),
            layer: layer.into(),
            color: None,
        }
    }

    #[test]
    fn joins_four_lines_into_a_closed_rectangle() {
        // Mixed directions and order, as CAD exports often are.
        let mut d = Drawing {
            paths: vec![
                line((0., 0.), (10., 0.), "0"),
                line((10., 5.), (0., 5.), "0"),
                line((10., 0.), (10., 5.0000004), "0"),
                line((0., 0.), (0., 5.), "0"),
                line((50., 50.), (60., 50.), "other"),
            ],
            ..Default::default()
        };
        let joins = d.join_open_paths(0.01);
        assert_eq!(joins, 3);
        assert_eq!(d.paths.len(), 2);
        let rect = d.paths.iter().find(|p| p.layer == "0").unwrap();
        assert!(rect.path.closed);
        assert_eq!(rect.path.len(), 4);
        assert!((rect.path.area() - 50.0).abs() < 1e-3);
        let other = d.paths.iter().find(|p| p.layer == "other").unwrap();
        assert!(!other.path.closed);
    }

    #[test]
    fn does_not_join_across_layers_or_gaps() {
        let mut d = Drawing {
            paths: vec![
                line((0., 0.), (10., 0.), "a"),
                line((10., 0.), (20., 0.), "b"),
                line((20.5, 0.), (30., 0.), "b"),
            ],
            ..Default::default()
        };
        assert_eq!(d.join_open_paths(0.01), 0);
        assert_eq!(d.paths.len(), 3);
    }

    #[test]
    fn closes_single_path_whose_ends_meet() {
        let mut d = Drawing {
            paths: vec![DrawingPath {
                path: Path::open(vec![
                    Point::new(0., 0.),
                    Point::new(5., 0.),
                    Point::new(5., 5.),
                    Point::new(0., 0.005),
                ]),
                ..Default::default()
            }],
            ..Default::default()
        };
        d.join_open_paths(0.01);
        assert!(d.paths[0].path.closed);
        assert_eq!(d.paths[0].path.len(), 3);
    }
}
