//! V-carve along the medial axis, and line V-carve (`calculateAllVCarvePaths`,
//! `vc.html:2069-2200`, and `computeNestedVCarve2`, `vc.html:3275-3322`).

use beltcam_core::{Diagnostic, Diagnostics, Path, Point, Point3};
use serde::{Deserialize, Serialize};

use crate::VCarveError;
use crate::medial::{CORNER_ANGLE, CORNER_TURN, MedialOpts, medial_axis_strokes};
use crate::plan::{Motion, Plan, Sp, clean_path, order_nearest};
use crate::tool::{Tool, ToolKind};

/// Which nesting levels are carved (`vcarve-layer-select`, `vc.html:315-318`).
///
/// Paths are nested by containment: a path not inside any other is level 1, a path inside it is
/// level 2 (a hole), and so on. The carved area of a level is bounded by its own path and its
/// direct children.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CarveRegion {
    /// Carve the even levels: the inside of holes, letters' counters... GORDIX Studio's
    /// "Carve Cavity (Default Blue Fill)".
    #[default]
    Even,
    /// Carve the odd levels, i.e. the shapes themselves: "Carve Core (Inverted)".
    Odd,
}

/// What kind of V-carve to make.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum VCarveMode {
    /// Follow the medial axis of each area, with depth from the area's width (VC 2.0).
    #[default]
    MedialAxis,
    /// Follow each path itself at the fixed depth ("Line V-Carve", `vc.html:2079-2097`).
    Line,
}

/// Settings of a V-carve job. Defaults are GORDIX Studio's (`vc.html:1369-1373`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VCarveJob {
    /// Medial-axis V-carve or line V-carve.
    pub mode: VCarveMode,
    /// The cutter.
    pub tool: Tool,
    /// Maximum depth (mm, positive). A V-bit is limited to the depth of its cone. In line mode
    /// this is the engraving depth.
    pub depth: f64,
    /// Resolution (mm): sampling of the outline and the smallest step between output points.
    /// GORDIX Studio's limits apply: 0 or invalid becomes 0.2, anything below 0.05 becomes 0.05.
    pub resolution: f64,
    /// Cutting feed (mm/min).
    pub feed: f64,
    /// Feed for moves down into the material (mm/min).
    pub plunge_feed: f64,
    /// Height for rapid moves (mm). GORDIX Studio always uses 1.0.
    pub safe_z: f64,
    /// Which nesting levels are carved.
    pub region: CarveRegion,
    /// GORDIX Studio's "Simplification" slider (0.01..2, default 0.1). Here it only sets how
    /// much the outline is smoothed before the medial axis is found.
    pub smoothing: f64,
    /// When an area is wider than the bit reaches at `depth`: `false` (GORDIX Studio) refuses
    /// the job with [`VCarveError::TooWide`]; `true` carves it with a flat bottom at `depth`
    /// along the centre line and reports the area left uncut as a warning
    /// (`vcarve.flat_bottom`).
    pub flat_bottom: bool,
}

impl Default for VCarveJob {
    fn default() -> Self {
        Self {
            mode: VCarveMode::MedialAxis,
            tool: Tool::default(),
            depth: 3.0,
            resolution: 0.2,
            feed: 1000.0,
            plunge_feed: 300.0,
            safe_z: 1.0,
            region: CarveRegion::Even,
            smoothing: 0.1,
            flat_bottom: false,
        }
    }
}

/// Replaces an invalid resolution the way GORDIX Studio's Apply does
/// (`Math.max(0.05, parseFloat(v) || 0.2)`), recording a warning when it changes.
pub(crate) fn sanitize_resolution(res: f64, diags: &mut Diagnostics) -> f64 {
    let out = if !res.is_finite() || res == 0.0 { 0.2 } else { res.max(0.05) };
    if out != res {
        diags.push(
            Diagnostic::warning(
                "vcarve.resolution.adjusted",
                format!("Resolution {res} mm is not usable; using {out} mm."),
            )
            .arg("requested", res)
            .arg("used", out),
        );
    }
    out
}

/// Checks the depth and limits it to what the tool can cut (`updateDepthLimit`).
pub(crate) fn effective_depth(tool: &Tool, depth: f64, diags: &mut Diagnostics) -> Result<f64, VCarveError> {
    tool.validate()?;
    if !(depth.is_finite() && depth > 0.0) {
        return Err(VCarveError::BadDepth(depth));
    }
    let (d, clamped) = tool.effective_depth(depth);
    if clamped {
        diags.push(
            Diagnostic::info(
                "vcarve.depth.limited_by_tool",
                format!("Depth {depth} mm is deeper than the V-bit's cone; using its maximum {d:.3} mm."),
            )
            .arg("requested", depth)
            .arg("used", format!("{d:.3}")),
        );
    }
    Ok(d)
}

fn polygon_area(poly: &[Point]) -> f64 {
    let n = poly.len();
    if n < 3 {
        return 0.0;
    }
    let mut a = 0.0;
    for i in 0..n {
        let (p1, p2) = (poly[i], poly[(i + 1) % n]);
        a += p1.x * p2.y - p2.x * p1.y;
    }
    a / 2.0
}

fn point_in_polygon(pt: Point, poly: &[Point]) -> bool {
    let n = poly.len();
    if n == 0 {
        return false;
    }
    let mut inside = false;
    let mut j = n - 1;
    for i in 0..n {
        let (xi, yi, xj, yj) = (poly[i].x, poly[i].y, poly[j].x, poly[j].y);
        if (yi > pt.y) != (yj > pt.y) && pt.x < (xj - xi) * (pt.y - yi) / (yj - yi) + xi {
            inside = !inside;
        }
        j = i;
    }
    inside
}

/// Parent (smallest larger polygon containing the first point) and nesting level (1 = top) of
/// every polygon (`computePartNestingTopologyUncached`, `vc.html:848-889`).
pub(crate) fn nesting(polys: &[Vec<Point>]) -> (Vec<Option<usize>>, Vec<usize>) {
    let areas: Vec<f64> = polys.iter().map(|p| polygon_area(p).abs()).collect();
    let parents: Vec<Option<usize>> = (0..polys.len())
        .map(|a| {
            let pt = polys[a].first().copied().unwrap_or(Point::ZERO);
            let mut best = None;
            let mut min_area = f64::INFINITY;
            for b in 0..polys.len() {
                if a == b {
                    continue;
                }
                if areas[b] > areas[a] && point_in_polygon(pt, &polys[b]) && areas[b] < min_area {
                    min_area = areas[b];
                    best = Some(b);
                }
            }
            best
        })
        .collect();
    let depths = (0..polys.len())
        .map(|i| {
            let mut d = 1;
            let mut cur = parents[i];
            while let Some(p) = cur {
                d += 1;
                cur = parents[p];
                if d > polys.len() {
                    break;
                }
            }
            d
        })
        .collect();
    (parents, depths)
}

fn is_carved(region: CarveRegion, level: usize) -> bool {
    match region {
        CarveRegion::Even => level % 2 == 0,
        CarveRegion::Odd => level % 2 != 0,
    }
}

/// Largest coordinate accepted (mm). Far beyond any table; keeps all arithmetic finite.
pub const MAX_COORD: f64 = 1e9;

/// Validates the input paths: at least one, all coordinates finite and within [`MAX_COORD`].
fn check_paths(paths: &[Path]) -> Result<(), VCarveError> {
    if paths.iter().all(|p| p.points.is_empty()) {
        return Err(VCarveError::NoPaths);
    }
    if paths.iter().any(|p| !p.is_finite()) {
        return Err(VCarveError::NonFinite);
    }
    if let Some(v) = paths.iter().flat_map(|p| &p.points).flat_map(|q| [q.x, q.y]).find(|v| v.abs() > MAX_COORD) {
        return Err(VCarveError::OutOfRange(v));
    }
    Ok(())
}

/// Plans a V-carve job without writing G-code. See [`crate::vcarve`].
pub fn plan_vcarve(paths: &[Path], job: &VCarveJob) -> Result<Plan, VCarveError> {
    check_paths(paths)?;
    let motion = Motion { feed: job.feed, plunge_feed: job.plunge_feed, safe_z: job.safe_z };
    motion.validate()?;
    let mut diags = Diagnostics::new();
    let depth = effective_depth(&job.tool, job.depth, &mut diags)?;
    let res = sanitize_resolution(job.resolution, &mut diags);
    let strokes = match job.mode {
        VCarveMode::Line => line_strokes(paths, depth, res),
        VCarveMode::MedialAxis => area_strokes(paths, job, depth, res, &mut diags)?,
    };
    // Depth never below -depth and never above the material top.
    let strokes: Vec<Vec<Point3>> = strokes
        .into_iter()
        .map(|s| s.into_iter().map(|p| Point3::new(p.x, p.y, p.z.clamp(-depth, 0.0))).collect::<Vec<_>>())
        .filter(|s| s.len() >= 2)
        .collect();
    if strokes.is_empty() {
        return Err(VCarveError::NothingToCarve);
    }
    Ok(Plan::from_strokes(strokes, motion, diags))
}

/// Paths sorted largest area first, as GORDIX Studio lists its parts (`vc.html:1336-1340`).
fn by_area_desc(paths: &[Path]) -> Vec<&Path> {
    let mut v: Vec<(&Path, f64)> = paths.iter().map(|p| (p, p.area())).collect();
    v.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    v.into_iter().map(|(p, _)| p).collect()
}

/// Line V-carve: every path followed at `-depth`. Open paths stay open (GORDIX Studio closes
/// them).
fn line_strokes(paths: &[Path], depth: f64, res: f64) -> Vec<Vec<Sp>> {
    by_area_desc(paths)
        .into_iter()
        .map(|p| {
            let pts: Vec<Sp> = p.tool_points().map(|q| Sp::new(q.x, q.y, -depth, 0.0)).collect();
            clean_path(&pts, res)
        })
        .filter(|s| s.len() >= 2)
        .collect()
}

/// A closed path as GORDIX Studio stores a part outline: the first point repeated at the end.
fn as_ring(p: &Path) -> Vec<Point> {
    let mut v = p.points.clone();
    if v.len() > 2 && v.first() != v.last() {
        v.push(v[0]);
    }
    v
}

fn area_strokes(
    paths: &[Path],
    job: &VCarveJob,
    depth: f64,
    res: f64,
    diags: &mut Diagnostics,
) -> Result<Vec<Vec<Sp>>, VCarveError> {
    let mut rings: Vec<Vec<Point>> = Vec::new();
    let mut open = 0usize;
    for p in by_area_desc(paths) {
        if !p.closed || p.points.len() < 3 {
            open += 1;
            continue;
        }
        rings.push(as_ring(p));
    }
    if open > 0 {
        diags.push(
            Diagnostic::warning(
                "vcarve.open_paths_ignored",
                format!("{open} open path(s) have no inside to carve and were left out; use line V-carve for them."),
            )
            .arg("count", open),
        );
    }
    if rings.is_empty() {
        return Err(VCarveError::NothingToCarve);
    }
    let (parents, levels) = nesting(&rings);
    let tool = job.tool;
    let reach = tool.reach_at_depth(depth);
    let smoothing = if job.smoothing.is_finite() { job.smoothing.clamp(0.01, 2.0) } else { 0.1 };
    let z_of = move |r: f64| tool.z_for_half_width(r, depth);

    // (outline loops, strokes) of each carved area
    let mut shapes: Vec<Shape> = Vec::new();
    for idx in 0..rings.len() {
        if !is_carved(job.region, levels[idx]) {
            continue;
        }
        let mut loops = vec![rings[idx].clone()];
        for (c, ring) in rings.iter().enumerate() {
            if parents[c] == Some(idx) && !is_carved(job.region, levels[c]) {
                loops.push(ring.clone());
            }
        }
        let strokes = carve_shape(&loops, res, smoothing, &z_of)?;
        shapes.push((loops, strokes));
    }

    // Areas wider than the bit reaches at full depth (`vc.html:2150-2181`).
    let too_wide = |strokes: &[Vec<Sp>]| -> Option<Sp> {
        let mut widest: Option<Sp> = None;
        for p in strokes.iter().flatten() {
            if p.r > reach + 1e-3 && widest.is_none_or(|w| p.r > w.r) {
                widest = Some(*p);
            }
        }
        widest
    };
    let widest = shapes.iter().filter_map(|(_, s)| too_wide(s)).max_by(|a, b| a.r.total_cmp(&b.r));
    if let Some(w) = widest {
        if !job.flat_bottom {
            return Err(VCarveError::TooWide { half_width: w.r, reach, at: Point::new(w.x, w.y) });
        }
        let (mut area, mut bounds) = (0.0, beltcam_core::Bounds::EMPTY);
        for (loops, strokes) in &shapes {
            if too_wide(strokes).is_some() {
                let (a, b) = uncut_estimate(loops, strokes, &tool);
                area += a;
                bounds = bounds.union(b);
            }
        }
        diags.push(flat_bottom_report(reach, depth, w, area, bounds));
    }
    let mut all: Vec<Vec<Sp>> = shapes.into_iter().flat_map(|(_, s)| s).collect();

    if tool.kind == ToolKind::Flat {
        all = trim_for_flat(all, tool.radius(), diags);
    }

    // Shallowest strokes first (stable), as the page stores them (`vc.html:2183-2190`).
    let mut keyed: Vec<(f64, Vec<Sp>)> =
        all.into_iter().map(|s| (s.iter().map(|p| p.z).fold(f64::NEG_INFINITY, f64::max), s)).collect();
    keyed.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    Ok(keyed.into_iter().map(|(_, s)| s).collect())
}

/// One carved area: its loops (outer first, then holes) and its strokes.
type Shape = (Vec<Vec<Point>>, Vec<Vec<Sp>>);

/// Medial-axis strokes of one area (outer loop + holes), cleaned and ordered
/// (`computeNestedVCarve2`).
fn carve_shape(
    loops: &[Vec<Point>],
    res: f64,
    smoothing: f64,
    z_of: &dyn Fn(f64) -> f64,
) -> Result<Vec<Vec<Sp>>, VCarveError> {
    let mut perimeter = 0.0;
    for l in loops {
        for i in 0..l.len() {
            let (a, b) = (l[i], l[(i + 1) % l.len()]);
            perimeter += (b.x - a.x).hypot(b.y - a.y);
        }
    }
    let h = (0.6f64).min((0.15f64).max(res * 1.5)).max(perimeter / 120000.0);
    let opts = MedialOpts {
        h,
        theta: CORNER_ANGLE,
        prune_len: (0.6f64).max(3.0 * h),
        fair: 2,
        corner_turn: CORNER_TURN,
        sagitta: (0.15f64).max(smoothing * 1.5),
        simplify_tol: (0.01f64).max(res * 0.2),
    };
    let mut trails = medial_axis_strokes(loops, &opts, z_of)?;
    for t in &mut trails {
        for p in t.iter_mut() {
            if p.z.abs() < 5e-4 {
                p.z = 0.0;
            }
        }
    }
    let cleaned: Vec<Vec<Sp>> = trails.iter().map(|t| clean_path(t, res)).filter(|t| t.len() >= 2).collect();
    Ok(order_nearest(cleaned, 0.0, 0.0, |p| (p.x, p.y)))
}

/// Material a carve leaves inside an area, estimated on a grid of at most ~100 000 points: a
/// point is cut when it lies within the tool's cutting radius at the depth of some point of
/// the strokes. Returns the area (mm²) and the bounds of the uncut points.
fn uncut_estimate(loops: &[Vec<Point>], strokes: &[Vec<Sp>], tool: &Tool) -> (f64, beltcam_core::Bounds) {
    use std::collections::BTreeMap;
    let mut b = beltcam_core::Bounds::EMPTY;
    for p in loops.iter().flatten() {
        b.include(*p);
    }
    let mut uncut = beltcam_core::Bounds::EMPTY;
    if b.is_empty() || b.width() <= 0.0 || b.height() <= 0.0 {
        return (0.0, uncut);
    }
    let g = (0.1f64).max((b.width() * b.height() / 100_000.0).sqrt());
    // stroke samples with the radius the tool cuts there
    let mut pts: Vec<(f64, f64, f64)> = Vec::new();
    for s in strokes {
        for w in s.windows(2) {
            let (a, c) = (w[0], w[1]);
            let n = ((a.x - c.x).hypot(a.y - c.y) / (g / 2.0)).ceil().clamp(1.0, 1e6) as usize;
            for k in 0..=n {
                let t = k as f64 / n as f64;
                let z = a.z + (c.z - a.z) * t;
                pts.push((a.x + (c.x - a.x) * t, a.y + (c.y - a.y) * t, tool.reach_at_depth(-z.min(0.0))));
            }
        }
    }
    let cell = pts.iter().map(|p| p.2).fold(g, f64::max);
    let key = |x: f64, y: f64| ((x / cell).floor() as i64, (y / cell).floor() as i64);
    let mut hash: BTreeMap<(i64, i64), Vec<usize>> = BTreeMap::new();
    for (i, p) in pts.iter().enumerate() {
        hash.entry(key(p.0, p.1)).or_default().push(i);
    }
    let covered = |x: f64, y: f64| -> bool {
        let (kx, ky) = key(x, y);
        for dx in -1..=1 {
            for dy in -1..=1 {
                if let Some(v) = hash.get(&(kx + dx, ky + dy))
                    && v.iter().any(|&i| (pts[i].0 - x).hypot(pts[i].1 - y) <= pts[i].2 + 1e-9)
                {
                    return true;
                }
            }
        }
        false
    };
    let mut count = 0usize;
    let mut y = b.min.y + g / 2.0;
    while y < b.max.y {
        // even-odd spans of the area on this row
        let mut xs: Vec<f64> = Vec::new();
        for l in loops {
            for i in 0..l.len() {
                let (p, q) = (l[i], l[(i + 1) % l.len()]);
                if (p.y > y) != (q.y > y) {
                    xs.push(p.x + (y - p.y) * (q.x - p.x) / (q.y - p.y));
                }
            }
        }
        xs.sort_by(f64::total_cmp);
        for span in xs.chunks_exact(2) {
            let mut x = b.min.x + g / 2.0 + ((span[0] - b.min.x - g / 2.0) / g).ceil().max(0.0) * g;
            while x < span[1] {
                if !covered(x, y) {
                    count += 1;
                    uncut.include(Point::new(x, y));
                }
                x += g;
            }
        }
        y += g;
    }
    (count as f64 * g * g, uncut.expanded(g / 2.0))
}

/// Warning for `flat_bottom`: areas wider than the bit reaches were cut at full depth along
/// their centre line, leaving material for a clearing pass with another tool.
fn flat_bottom_report(reach: f64, depth: f64, widest: Sp, area: f64, bounds: beltcam_core::Bounds) -> Diagnostic {
    let d = Diagnostic::warning(
        "vcarve.flat_bottom",
        format!(
            "Areas up to {:.2} mm wide are wider than the bit reaches at {depth:.3} mm ({:.2} mm). They are cut \
             at the full depth along their centre line, leaving about {area:.1} mm² for a flat-bottom clearing pass.",
            2.0 * widest.r,
            2.0 * reach
        ),
    )
    .arg("max_width", format!("{:.3}", 2.0 * widest.r))
    .arg("reach_width", format!("{:.3}", 2.0 * reach))
    .arg("depth", format!("{depth:.3}"))
    .arg("uncut_area_mm2", format!("{area:.1}"));
    let d = if bounds.is_empty() {
        d
    } else {
        d.arg("min_x", format!("{:.3}", bounds.min.x))
            .arg("min_y", format!("{:.3}", bounds.min.y))
            .arg("max_x", format!("{:.3}", bounds.max.x))
            .arg("max_y", format!("{:.3}", bounds.max.y))
    };
    d.at(Point::new(widest.x, widest.y))
}

/// A flat end mill at full depth would cut outside the outline wherever the area is narrower
/// than the tool; keep only the parts of strokes at least as wide as the tool.
fn trim_for_flat(all: Vec<Vec<Sp>>, radius: f64, diags: &mut Diagnostics) -> Vec<Vec<Sp>> {
    let mut out = Vec::new();
    let mut trimmed = false;
    for s in all {
        let mut run: Vec<Sp> = Vec::new();
        for p in s {
            if p.r >= radius - 1e-3 {
                run.push(p);
            } else {
                trimmed = true;
                if run.len() >= 2 {
                    out.push(std::mem::take(&mut run));
                }
                run.clear();
            }
        }
        if run.len() >= 2 {
            out.push(run);
        }
    }
    if trimmed {
        diags.push(
            Diagnostic::warning(
                "vcarve.flat.narrow_skipped",
                format!(
                    "Parts of the area narrower than the {:.2} mm flat end mill are not cut (it would cut outside the outline).",
                    2.0 * radius
                ),
            )
            .arg("tool_diameter", format!("{:.3}", 2.0 * radius)),
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Path {
        Path::closed(vec![Point::new(x0, y0), Point::new(x1, y0), Point::new(x1, y1), Point::new(x0, y1)])
    }

    fn slot() -> Vec<Path> {
        vec![rect(-50.0, -50.0, 50.0, 50.0), rect(-30.0, -2.0, 30.0, 2.0)]
    }

    fn zmin(plan: &Plan) -> f64 {
        plan.strokes.iter().flatten().map(|p| p.z).fold(0.0, f64::min)
    }

    #[test]
    fn nesting_levels() {
        let rings: Vec<Vec<Point>> = slot().iter().map(as_ring).collect();
        let (parents, levels) = nesting(&rings);
        assert_eq!(parents, vec![None, Some(0)]);
        assert_eq!(levels, vec![1, 2]);
    }

    #[test]
    fn slot_depths_by_tool() {
        let mut job = VCarveJob::default();
        let z = zmin(&plan_vcarve(&slot(), &job).unwrap());
        assert!((z + 2.0).abs() < 0.01, "{z}");
        job.tool = Tool::vbit(6.0, 120.0);
        let plan = plan_vcarve(&slot(), &job).unwrap();
        assert!((zmin(&plan) + 1.1547).abs() < 0.01);
        assert_eq!(plan.diagnostics.with_code("vcarve.depth.limited_by_tool").count(), 1);
        job.tool = Tool::vbit(6.0, 60.0);
        job.depth = 5.0;
        assert!((zmin(&plan_vcarve(&slot(), &job).unwrap()) + 3.4641).abs() < 0.01);
        job.tool = Tool::ball_nose(6.0);
        job.depth = 3.0;
        assert!((zmin(&plan_vcarve(&slot(), &job).unwrap()) + 0.7639).abs() < 0.01);
    }

    #[test]
    fn too_wide_and_flat_bottom() {
        let shapes = vec![rect(-50.0, -50.0, 50.0, 50.0), rect(-20.0, -20.0, 20.0, 20.0)];
        let job = VCarveJob::default();
        let err = plan_vcarve(&shapes, &job).unwrap_err();
        assert!(matches!(err, VCarveError::TooWide { .. }));
        assert_eq!(err.code(), "vcarve.too_wide");
        let job = VCarveJob { flat_bottom: true, ..VCarveJob::default() };
        let plan = plan_vcarve(&shapes, &job).unwrap();
        assert!(zmin(&plan) >= -3.0 - 1e-12);
        assert!((zmin(&plan) + 3.0).abs() < 1e-9);
        let d = plan.diagnostics.with_code("vcarve.flat_bottom").next().expect("flat-bottom warning");
        let area: f64 = d.args.iter().find(|(k, _)| k == "uncut_area_mm2").unwrap().1.parse().unwrap();
        // The medial axis of a square is its two diagonals: at 3 mm the 90° bit cuts a 6 mm band
        // along each (about 600 mm² together), so about 1000 of the 1600 mm² is left.
        assert!(area > 850.0 && area < 1100.0, "{area}");
        // a 4 mm slot with the same option is not too wide: no warning
        let plan = plan_vcarve(&slot(), &job).unwrap();
        assert_eq!(plan.diagnostics.with_code("vcarve.flat_bottom").count(), 0);
    }

    #[test]
    fn inverted_and_line_modes() {
        let sq = vec![rect(-2.5, -2.5, 2.5, 2.5)];
        let even = plan_vcarve(&sq, &VCarveJob::default());
        assert!(matches!(even, Err(VCarveError::NothingToCarve)));
        let odd = plan_vcarve(&sq, &VCarveJob { region: CarveRegion::Odd, ..Default::default() }).unwrap();
        assert!((zmin(&odd) + 2.5).abs() < 0.01);
        let line = plan_vcarve(&sq, &VCarveJob { mode: VCarveMode::Line, ..Default::default() }).unwrap();
        assert!(line.strokes.iter().flatten().all(|p| p.z == -3.0));
        // open path stays open in line mode
        let open = vec![Path::open(vec![Point::new(0.0, 0.0), Point::new(10.0, 0.0), Point::new(10.0, 10.0)])];
        let plan = plan_vcarve(&open, &VCarveJob { mode: VCarveMode::Line, ..Default::default() }).unwrap();
        assert_eq!(plan.strokes.len(), 1);
        assert_eq!(plan.strokes[0].len(), 3);
    }

    #[test]
    fn flat_tool_never_cuts_outside() {
        // 6 mm slot for a 6 mm flat end mill
        let shapes = vec![rect(-50.0, -50.0, 50.0, 50.0), rect(-30.0, -3.0, 30.0, 3.0)];
        let job = VCarveJob { tool: Tool::flat(6.0), depth: 1.0, ..Default::default() };
        let plan = plan_vcarve(&shapes, &job).unwrap();
        for p in plan.strokes.iter().flatten() {
            assert!(p.x.abs() <= 27.0 + 0.05 && p.y.abs() < 0.05, "{p:?}");
            assert_eq!(p.z, -1.0);
        }
        assert_eq!(plan.diagnostics.with_code("vcarve.flat.narrow_skipped").count(), 1);
    }

    #[test]
    fn bad_settings() {
        let s = slot();
        assert!(matches!(
            plan_vcarve(&s, &VCarveJob { feed: 0.0, ..Default::default() }),
            Err(VCarveError::BadFeed(_))
        ));
        assert!(matches!(
            plan_vcarve(&s, &VCarveJob { feed: -5.0, ..Default::default() }),
            Err(VCarveError::BadFeed(_))
        ));
        assert!(matches!(
            plan_vcarve(&s, &VCarveJob { depth: 0.0, ..Default::default() }),
            Err(VCarveError::BadDepth(_))
        ));
        assert!(matches!(plan_vcarve(&[], &VCarveJob::default()), Err(VCarveError::NoPaths)));
        let nan = vec![Path::closed(vec![Point::new(f64::NAN, 0.0), Point::new(1.0, 0.0), Point::new(0.0, 1.0)])];
        assert!(matches!(plan_vcarve(&nan, &VCarveJob::default()), Err(VCarveError::NonFinite)));
        // resolution 0 and 0.01 are replaced as the page does
        for (r, used) in [(0.0, 0.2), (0.01, 0.05)] {
            let plan = plan_vcarve(&s, &VCarveJob { resolution: r, ..Default::default() }).unwrap();
            let d = plan.diagnostics.with_code("vcarve.resolution.adjusted").next().unwrap();
            assert_eq!(d.args[1].1, used.to_string());
        }
    }
}
