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
}
