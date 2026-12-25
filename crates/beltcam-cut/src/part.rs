//! Parts: the closed and open paths of a drawing, how they nest inside each other, and the
//! groupings GORDIX Studio's part list offers (by containment, layer or method).
//!
//! Ported from `CNC.html`: `isPointInPolygon` / `isPartInsideOther` (432-463),
//! `updateAllNestingDepths` (1392-1415), `processVectorIntoParts` (1417-1476) and
//! `getGroups` / `renderPartList` sorting (1498-1550, 1726-1736).

use beltcam_core::{Bounds, Drawing, Path, Point};
use serde::{Deserialize, Serialize};

use crate::job::{CutJob, Operation};

/// Paths whose first and last points are closer than this (mm) count as closed, as in
/// `planTabsForPath` (`CNC.html:500`).
pub const CLOSE_TOLERANCE: f64 = 0.01;

/// What a part is, from its shape and how deep it is nested.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PartKind {
    /// A closed outline at an even nesting depth (0, 2, ...): the outside of a piece.
    Outer,
    /// A closed outline at an odd nesting depth (1, 3, ...): a hole or cut-out in a piece.
    Hole,
    /// An open path (a line or polyline with two ends), or a closed path with no area.
    Open,
}

/// One path of the drawing, with its place in the containment tree.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Part {
    /// 1-based number shown to the user ("Part 3"), as in GORDIX Studio.
    pub id: usize,
    /// Index of the path in `Drawing::paths`.
    pub source_index: usize,
    /// The geometry in work coordinates (mm). Closed paths do not repeat the first point.
    pub path: Path,
    /// Layer name from the drawing.
    pub layer: String,
    /// Colour from the drawing, as 0xRRGGBB.
    pub color: Option<u32>,
    /// Bounding box of `path`.
    pub bounds: Bounds,
    /// How many other closed parts contain this one (GORDIX Studio's "Nesting Depth" minus 1).
    pub nesting_depth: usize,
    /// Index (into the `Vec<Part>`) of the innermost part that contains this one.
    pub parent: Option<usize>,
    /// Indices of the parts whose `parent` is this part.
    pub children: Vec<usize>,
    /// Outer outline, hole, or open path.
    pub kind: PartKind,
    /// True for a closed path that turns the same way at every corner.
    pub convex: bool,
}

impl Part {
    /// True when the part is a closed outline (outer or hole).
    pub fn is_closed(&self) -> bool {
        self.kind != PartKind::Open
    }

    /// The operation GORDIX Studio's habits suggest: outer outlines are cut outside, holes
    /// inside, open paths are left alone. GORDIX Studio itself starts every part at "none".
    pub fn suggested_operation(&self) -> Operation {
        match self.kind {
            PartKind::Outer => Operation::Outside,
            PartKind::Hole => Operation::Inside,
            PartKind::Open => Operation::None,
        }
    }
}

/// Builds the part list for a drawing: one part per path with at least two finite points,
/// closed/open detection, nesting depth, parent and children, and kind.
///
/// A part A is inside a closed part B when A's bounding box lies within B's (0.01 mm slack)
/// and the centre of A's bounding box is inside B (even-odd), exactly as GORDIX Studio
/// decides it. Open paths never contain other parts.
pub fn build_parts(drawing: &Drawing) -> Vec<Part> {
    let mut parts: Vec<Part> = Vec::new();
    for (i, dp) in drawing.paths.iter().enumerate() {
        if dp.path.points.len() < 2 || !dp.path.is_finite() {
            continue;
        }
        let mut path = dp.path.clone();
        if !path.closed && path.points.len() >= 3 {
            let (a, b) = (path.points[0], path.points[path.points.len() - 1]);
            if a.distance(b) < CLOSE_TOLERANCE {
                path.closed = true;
                path.points.pop();
            }
        }
        path.normalize_closure();
        let degenerate = path.points.len() < 3 || path.area() < 1e-9;
        if degenerate {
            path.closed = false;
        }
        let kind = if path.closed { PartKind::Outer } else { PartKind::Open };
        let convex = path.closed && is_convex(&path.points);
        let bounds = path.bounds();
        parts.push(Part {
            id: parts.len() + 1,
            source_index: i,
            path,
            layer: dp.layer.clone(),
            color: dp.color,
            bounds,
            nesting_depth: 0,
            parent: None,
            children: Vec::new(),
            kind,
            convex,
        });
    }

    let n = parts.len();
    // inside[i] = indices of the parts that contain part i
    let mut containers: Vec<Vec<usize>> = vec![Vec::new(); n];
    for i in 0..n {
        for j in 0..n {
            if i != j && is_inside(&parts[i], &parts[j]) {
                containers[i].push(j);
            }
        }
    }
    for i in 0..n {
        parts[i].nesting_depth = containers[i].len();
    }
    for i in 0..n {
        // Innermost container: the deepest one. Two identical outlines contain each other;
        // only the earlier one may then be the parent, so the tree has no cycles.
        let parent =
            containers[i].iter().copied().filter(|&j| !containers[j].contains(&i) || j < i).max_by(|&a, &b| {
                parts[a]
                    .nesting_depth
                    .cmp(&parts[b].nesting_depth)
                    .then(parts[b].path.area().total_cmp(&parts[a].path.area()))
            });
        parts[i].parent = parent;
        if parts[i].kind != PartKind::Open && parts[i].nesting_depth % 2 == 1 {
            parts[i].kind = PartKind::Hole;
        }
    }
    for i in 0..n {
        if let Some(p) = parts[i].parent {
            parts[p].children.push(i);
        }
    }
    parts
}

/// `isPartInsideOther` (`CNC.html:446-463`): bounding box inside (0.01 mm slack) and the
/// box centre inside the container's outline.
pub(crate) fn is_inside(a: &Part, b: &Part) -> bool {
    if b.kind == PartKind::Open || a.bounds.is_empty() || b.bounds.is_empty() {
        return false;
    }
    let (ab, bb) = (&a.bounds, &b.bounds);
    if ab.min.x < bb.min.x - 0.01
        || ab.max.x > bb.max.x + 0.01
        || ab.min.y < bb.min.y - 0.01
        || ab.max.y > bb.max.y + 0.01
    {
        return false;
    }
    b.path.contains(ab.center())
}

fn is_convex(pts: &[Point]) -> bool {
    let n = pts.len();
    if n < 3 {
        return false;
    }
    let mut sign = 0.0f64;
    for i in 0..n {
        let a = pts[i];
        let b = pts[(i + 1) % n];
        let c = pts[(i + 2) % n];
        let cr = (b - a).cross(c - b);
        if cr.abs() < 1e-12 {
            continue;
        }
        if sign == 0.0 {
            sign = cr.signum();
        } else if cr.signum() != sign {
            return false;
        }
    }
    true
}

/// How the part list is grouped (GORDIX Studio's "Group By" menu).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum GroupBy {
    /// One flat list.
    None,
    /// By nesting depth (GORDIX Studio's default).
    #[default]
    Containment,
    /// By layer name.
    Layer,
    /// By the operation assigned in the job.
    Method,
}

/// One group of the part list.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PartGroup {
    /// Stable key: `"all"`, `"depth-<n>"`, the layer name, or the operation's
    /// [`Operation::key`].
    pub key: String,
    /// Nesting depth, for containment groups.
    pub depth: Option<usize>,
    /// Layer name, for layer groups (`"Default"` when the part has no layer).
    pub layer: Option<String>,
    /// Operation, for method groups.
    pub operation: Option<Operation>,
    /// Indices into the part list, in part order.
    pub parts: Vec<usize>,
}

/// Groups parts as GORDIX Studio's part list does. Containment groups are sorted by depth,
/// other groups by key. `job` supplies the operations for [`GroupBy::Method`]; parts without
/// a job entry count as [`Operation::None`].
pub fn group_parts(parts: &[Part], job: &CutJob, by: GroupBy) -> Vec<PartGroup> {
    let mut groups: Vec<PartGroup> = Vec::new();
    let mut add = |key: String, depth, layer, operation, idx: usize| {
        if let Some(g) = groups.iter_mut().find(|g| g.key == key) {
            g.parts.push(idx);
        } else {
            groups.push(PartGroup { key, depth, layer, operation, parts: vec![idx] });
        }
    };
    for (i, p) in parts.iter().enumerate() {
        match by {
            GroupBy::None => add("all".into(), None, None, None, i),
            GroupBy::Containment => add(format!("depth-{}", p.nesting_depth), Some(p.nesting_depth), None, None, i),
            GroupBy::Layer => {
                let layer = if p.layer.is_empty() { "Default".to_string() } else { p.layer.clone() };
                add(layer.clone(), None, Some(layer), None, i)
            }
            GroupBy::Method => {
                let op = job.parts.get(i).map(|j| j.operation).unwrap_or_default();
                add(op.key().to_string(), None, None, Some(op), i)
            }
        }
    }
    groups.sort_by(|a, b| match (a.depth, b.depth) {
        (Some(x), Some(y)) => x.cmp(&y),
        _ => a.key.to_lowercase().cmp(&b.key.to_lowercase()).then(a.key.cmp(&b.key)),
    });
    groups
}

#[cfg(test)]
mod tests {
    use super::*;
    use beltcam_core::DrawingPath;

    fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Path {
        Path::closed(vec![Point::new(x0, y0), Point::new(x1, y0), Point::new(x1, y1), Point::new(x0, y1)])
    }
    fn drawing(paths: Vec<(Path, &str)>) -> Drawing {
        Drawing {
            paths: paths.into_iter().map(|(path, l)| DrawingPath { path, layer: l.into(), color: None }).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn nesting_parent_children_kind() {
        let d = drawing(vec![
            (rect(0., 0., 100., 60.), "Plate"),
            (rect(10., 10., 50., 50.), "Holes"),
            (rect(20., 20., 40., 40.), "Parts"),
            (Path::open(vec![Point::new(60., 10.), Point::new(90., 10.)]), "Open"),
            (rect(120., 10., 150., 40.), "Plate"),
        ]);
        let p = build_parts(&d);
        assert_eq!(p.iter().map(|p| p.nesting_depth).collect::<Vec<_>>(), vec![0, 1, 2, 1, 0]);
        assert_eq!(
            p.iter().map(|p| p.kind).collect::<Vec<_>>(),
            vec![PartKind::Outer, PartKind::Hole, PartKind::Outer, PartKind::Open, PartKind::Outer]
        );
        assert_eq!(p[2].parent, Some(1));
        assert_eq!(p[1].parent, Some(0));
        assert_eq!(p[3].parent, Some(0));
        assert_eq!(p[0].children, vec![1, 3]);
        assert!(p[0].convex);
        assert_eq!(p[4].id, 5);
    }

    #[test]
    fn closed_detection_and_degenerate_paths() {
        let d = drawing(vec![
            // open polyline whose ends meet: closed
            (
                Path::open(vec![Point::new(0., 0.), Point::new(10., 0.), Point::new(10., 10.), Point::new(0., 0.005)]),
                "",
            ),
            // closed but only two points: a line
            (Path::closed(vec![Point::new(0., 0.), Point::new(0., 40.)]), ""),
            // a single point and a NaN path are skipped
            (Path::open(vec![Point::new(1., 1.)]), ""),
            (Path::open(vec![Point::new(f64::NAN, 1.), Point::new(2., 2.)]), ""),
        ]);
        let p = build_parts(&d);
        assert_eq!(p.len(), 2);
        assert_eq!(p[0].kind, PartKind::Outer);
        assert_eq!(p[0].path.points.len(), 3);
        assert_eq!(p[1].kind, PartKind::Open);
        assert!(!p[1].path.closed);
        assert_eq!(p[1].source_index, 1);
    }

    #[test]
    fn duplicate_outlines_have_no_parent_cycle() {
        let d = drawing(vec![(rect(0., 0., 10., 10.), ""), (rect(0., 0., 10., 10.), "")]);
        let p = build_parts(&d);
        assert_eq!(p[0].nesting_depth, 1);
        assert_eq!(p[1].nesting_depth, 1);
        assert_eq!(p[0].parent, None);
        assert_eq!(p[1].parent, Some(0));
    }

    #[test]
    fn concave_is_not_convex() {
        let l = Path::closed(vec![
            Point::new(0., 0.),
            Point::new(10., 0.),
            Point::new(10., 5.),
            Point::new(5., 5.),
            Point::new(5., 10.),
            Point::new(0., 10.),
        ]);
        let p = build_parts(&drawing(vec![(l, "")]));
        assert!(!p[0].convex);
    }

    #[test]
    fn groups() {
        let d = drawing(vec![
            (rect(0., 0., 100., 60.), "b"),
            (rect(10., 10., 50., 50.), "A"),
            (rect(20., 20., 40., 40.), ""),
        ]);
        let p = build_parts(&d);
        let job = CutJob::default();
        let g = group_parts(&p, &job, GroupBy::Containment);
        assert_eq!(g.iter().map(|g| g.key.as_str()).collect::<Vec<_>>(), vec!["depth-0", "depth-1", "depth-2"]);
        let g = group_parts(&p, &job, GroupBy::Layer);
        assert_eq!(g.iter().map(|g| g.key.as_str()).collect::<Vec<_>>(), vec!["A", "b", "Default"]);
        let g = group_parts(&p, &job, GroupBy::Method);
        assert_eq!(g.len(), 1);
        assert_eq!(g[0].key, "none");
        assert_eq!(group_parts(&p, &job, GroupBy::None)[0].parts, vec![0, 1, 2]);
    }
}
