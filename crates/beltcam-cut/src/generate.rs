//! Toolpaths for each part, machining order, and the G-code program.
//!
//! Ported from `CNC.html`: `calculateStandardToolpath` (1976-1996), pocket batches
//! (1998-2061), the time estimate `updateStats` (2231-2389) and the exporter (2416-2605).

use beltcam_core::machine::MachineLimits;
use beltcam_core::nc::Writer;
use beltcam_core::{Diagnostic, Diagnostics, Point};
use clipper2_rust::{JoinType, Paths64};

use crate::clip;
use crate::job::{CutError, CutJob, MAX_MOVES, Operation, Resolved, resolve, validate_job};
use crate::part::{Part, PartKind, is_inside};
use crate::pocket;
use crate::tabs;

/// Speeds GORDIX Studio's estimate assumes (`CNC.html:2237-2238`).
const EST_RAPID: f64 = 2000.0;
const EST_PLUNGE: f64 = 300.0;
/// Coordinates beyond this (mm) are rejected; no GORDIX table is bigger than 3 m.
const MAX_COORD: f64 = 1e6;

struct Phase {
    paths: Vec<Vec<Point>>,
    contour: bool,
}

/// Everything cut with one set of settings: one part, or one pocket group.
struct Unit {
    s: Resolved,
    part_id: usize,
    depth: usize,
    phases: Vec<Phase>,
    first_point: Option<Point>,
    area: Option<Paths64>,
}

impl Unit {
    fn last_point(&self) -> Option<Point> {
        self.phases
            .iter()
            .rev()
            .find_map(|ph| ph.paths.iter().rev().find(|p| p.len() >= 2).and_then(|p| p.last().copied()))
    }
}

fn check_geometry(p: &Part) -> Result<(), CutError> {
    if p.path.points.iter().all(|q| q.is_finite() && q.x.abs() < MAX_COORD && q.y.abs() < MAX_COORD) {
        Ok(())
    } else {
        Err(CutError::BadGeometry { part: p.id })
    }
}

fn tool_points(p: &Part) -> Vec<Point> {
    p.path.tool_points().collect()
}

fn limit_warnings(id: usize, s: &Resolved, diags: &mut Diagnostics) {
    let lim = MachineLimits::default();
    if s.feed > lim.max_feed_xy {
        diags.push(
            Diagnostic::warning(
                "cut.feed.above_machine_max",
                format!("Part #{id}: feed F{} is above the GORDIX maximum of F{}", s.feed, lim.max_feed_xy),
            )
            .arg("part", id)
            .arg("feed", s.feed)
            .arg("max", lim.max_feed_xy),
        );
    }
    if s.op.is_milling() && s.depth > lim.max_depth {
        diags.push(
            Diagnostic::warning(
                "cut.depth.above_machine_max",
                format!("Part #{id}: depth {} mm is deeper than the GORDIX maximum of {} mm", s.depth, lim.max_depth),
            )
            .arg("part", id)
            .arg("depth", s.depth)
            .arg("max", lim.max_depth),
        );
    }
}

fn build_units(parts: &[Part], job: &CutJob, diags: &mut Diagnostics) -> Result<Vec<Unit>, CutError> {
    validate_job(job, parts.len())?;
    let mut units = Vec::new();
    // pocket groups: (group number, settings) -> member part indices, in part order
    let mut pockets: Vec<(u32, Resolved, Vec<usize>)> = Vec::new();
    for (i, (part, pj)) in parts.iter().zip(&job.parts).enumerate() {
        if pj.operation == Operation::None {
            continue;
        }
        check_geometry(part)?;
        let s = resolve(part.id, pj, job.laser_s_max)?;
        limit_warnings(part.id, &s, diags);
        match s.op {
            Operation::None => {}
            Operation::Laser => {
                let pts = clip::clean_path(&tool_points(part), s.resolution);
                units.push(Unit {
                    first_point: pts.first().copied(),
                    phases: vec![Phase { paths: vec![pts], contour: false }],
                    part_id: part.id,
                    depth: part.nesting_depth,
                    s,
                    area: None,
                });
            }
            Operation::Outside | Operation::Inside => {
                let paths: Vec<Vec<Point>> = if part.kind == PartKind::Open {
                    diags.push(
                        Diagnostic::warning(
                            "cut.open_path.centre_line",
                            format!(
                                "Part #{}: open path has no inside or outside; it is cut along its centre line",
                                part.id
                            ),
                        )
                        .arg("part", part.id),
                    );
                    vec![clip::clean_path(&part.path.points, s.resolution)]
                } else {
                    let delta = if s.op == Operation::Outside { s.d / 2.0 } else { -s.d / 2.0 };
                    let src = vec![clip::to64(&part.path.points)];
                    clip::offset(&src, delta, JoinType::Round)
                        .into_iter()
                        .map(|l| clip::loop_points(l, s.resolution))
                        .filter(|l| l.len() >= 2)
                        .collect()
                };
                if paths.is_empty() {
                    diags.push(
                        Diagnostic::warning(
                            "cut.offset.empty",
                            format!(
                                "Part #{}: the {} mm tool does not fit inside this outline; nothing is cut",
                                part.id, s.d
                            ),
                        )
                        .arg("part", part.id)
                        .arg("tool_diameter", s.d),
                    );
                    continue;
                }
                units.push(Unit {
                    first_point: paths.first().and_then(|p| p.first().copied()),
                    phases: vec![Phase { paths, contour: true }],
                    part_id: part.id,
                    depth: part.nesting_depth,
                    s,
                    area: None,
                });
            }
            Operation::Pocket => {
                if part.kind == PartKind::Open {
                    diags.push(
                        Diagnostic::warning(
                            "cut.pocket.open_path",
                            format!("Part #{}: an open path cannot be pocketed; it is skipped", part.id),
                        )
                        .arg("part", part.id),
                    );
                    continue;
                }
                if let Some(g) = pockets.iter_mut().find(|g| g.0 == pj.pocket_group && g.1 == s) {
                    g.2.push(i);
                } else {
                    pockets.push((pj.pocket_group, s, vec![i]));
                }
            }
        }
    }
    for (_, s, members) in pockets {
        let Some(&first) = members.first() else { continue };
        let outlines: Vec<(Vec<Point>, bool)> = members
            .iter()
            .map(|&i| {
                let inside = members.iter().filter(|&&j| j != i && is_inside(&parts[i], &parts[j])).count();
                (parts[i].path.points.clone(), inside % 2 == 1)
            })
            .collect();
        let id = parts[first].id;
        let Some(pp) = pocket::pocket(&outlines, s.d, s.overlap, s.resolution) else {
            return Err(CutError::InvalidSetting {
                part: id,
                field: "tool_diameter",
                value: s.d,
                reason: "pocket would need more than 100 000 scan lines",
            });
        };
        if pp.contours.is_empty() && pp.scans.is_empty() {
            diags.push(
                Diagnostic::warning(
                    "cut.pocket.empty",
                    format!("Part #{id}: the {} mm tool does not fit inside this pocket; nothing is cut", s.d),
                )
                .arg("part", id)
                .arg("tool_diameter", s.d),
            );
            continue;
        }
        let first_point = pp.contours.first().or(pp.scans.first()).and_then(|p| p.first().copied());
        units.push(Unit {
            first_point,
            phases: vec![Phase { paths: pp.scans, contour: false }, Phase { paths: pp.contours, contour: true }],
            part_id: id,
            depth: parts[first].nesting_depth,
            s,
            area: Some(pp.area),
        });
    }
    Ok(units)
}

/// Machining order (`CNC.html:2429-2470`): laser, pocket, inner, outer; within each, the
/// deepest nested parts first, nearest first-point from where the previous part ended.
fn order(units: Vec<Unit>) -> Vec<Unit> {
    let mut by_type: Vec<Vec<Unit>> = (0..4).map(|_| Vec::new()).collect();
    for u in units {
        let k = u.s.op.order() as usize;
        if let Some(v) = by_type.get_mut(k) {
            v.push(u);
        }
    }
    let mut out = Vec::new();
    let mut cur = Point::ZERO;
    for mut group in by_type {
        while !group.is_empty() {
            let max_depth = group.iter().map(|u| u.depth).max().unwrap_or(0);
            let nearest = |only_depth: Option<usize>| {
                let mut best: Option<(usize, f64)> = None;
                for (i, u) in group.iter().enumerate() {
                    if only_depth.is_some_and(|d| u.depth != d) {
                        continue;
                    }
                    let Some(fp) = u.first_point else { continue };
                    let d2 = fp.distance_sq(cur);
                    if best.is_none_or(|(_, b)| d2 < b) {
                        best = Some((i, d2));
                    }
                }
                best.map(|b| b.0)
            };
            let Some(idx) = nearest(Some(max_depth)).or_else(|| nearest(None)) else { break };
            let u = group.remove(idx);
            if let Some(lp) = u.last_point() {
                cur = lp;
            }
            out.push(u);
        }
    }
    out
}

/// Writes the program and adds up the page's time estimate at the same time.
struct Emitter<'a> {
    w: Writer,
    job: &'a CutJob,
    cur: Point,
    z: f64,
    secs: f64,
}

impl Emitter<'_> {
    fn rapid_to_safe(&mut self) {
        let safe = self.job.safe_z;
        self.secs += (self.z - safe).abs() / EST_RAPID * 60.0;
        if (self.z - safe).abs() > 0.001 {
            self.w.rapid_z(safe);
            self.z = safe;
        }
    }

    fn unit(&mut self, u: &Unit) {
        let s = &u.s;
        let laser = s.op == Operation::Laser;
        let passes = if laser { 1 } else { s.passes };
        let r = s.d / 2.0;
        let tab_top = s.tab_top_z();
        let mut last_of_part: Option<Point> = None;
        // cut segments of this unit and the Z they were cut at, for the stay-down check
        let mut cut: Vec<(Point, Point, f64)> = Vec::new();
        for phase in &u.phases {
            if phase.paths.is_empty() {
                continue;
            }
            for i in 1..=passes {
                let target_z = if laser { self.job.laser_z.unwrap_or(self.z) } else { s.pass_z(i) };
                let mut last_in_layer: Option<Point> = None;
                for (path_idx, path) in phase.paths.iter().enumerate() {
                    if path.len() < 2 {
                        continue;
                    }
                    let tabbed = if !laser && s.use_tabs && phase.contour && target_z < tab_top - 1e-6 {
                        let plan = tabs::plan_tabs(path, s.tab_w);
                        (!plan.spans.is_empty()).then(|| tabs::build_tabbed(path, &plan))
                    } else {
                        None
                    };
                    let (pts, flags): (&[Point], Option<&[bool]>) = match &tabbed {
                        Some((p, f)) => (p, Some(f)),
                        None => (path, None),
                    };
                    let z_at = |j: usize| {
                        if flags.is_some_and(|f| f.get(j).copied().unwrap_or(false)) { tab_top } else { target_z }
                    };
                    let start = pts[0];
                    let start_z = z_at(0);

                    let mut retract = true;
                    if laser {
                        // the laser always switches off and travels between paths
                    } else if i > 1 && path_idx == 0 && last_of_part.is_some_and(|p| p.distance(start) < 0.5) {
                        // same loop, next depth: plunge in the slot already cut
                        retract = false;
                    } else if let (true, Some(from), Some(area)) = (self.job.stay_down_links, last_in_layer, &u.area) {
                        retract = !link_is_cleared(from, start, start_z, r, &cut, area);
                    }

                    if retract {
                        if !laser {
                            self.rapid_to_safe();
                        }
                        self.secs += start.distance(self.cur) / EST_RAPID * 60.0;
                        self.w.rapid_xy(start.x, start.y);
                        self.cur = start;
                        if laser {
                            if let Some(lz) = self.job.laser_z
                                && (self.z - lz).abs() > 0.001
                            {
                                self.w.rapid_z(lz);
                                self.z = lz;
                            }
                            self.w.laser_on(s.power);
                        } else {
                            self.secs += (self.z - start_z).abs() / EST_PLUNGE * 60.0;
                            if (self.z - start_z).abs() > 0.001 {
                                self.w.linear_z(start_z, Some(s.plunge));
                                self.z = start_z;
                            }
                        }
                    } else {
                        self.secs += (self.z - start_z).abs() / EST_PLUNGE * 60.0;
                        if (self.z - start_z).abs() > 0.001 {
                            self.w.linear_z(start_z, Some(s.plunge));
                            self.z = start_z;
                        }
                        self.secs += start.distance(self.cur) / s.feed * 60.0;
                        if start.distance(self.cur) > 1e-9 {
                            self.w.linear_xy(start.x, start.y, Some(s.feed));
                            cut.push((self.cur, start, self.z));
                        }
                        self.cur = start;
                    }

                    let mut last_z = start_z;
                    for j in 1..pts.len() {
                        let (p, prev) = (pts[j], pts[j - 1]);
                        let pz = z_at(j);
                        let xy = p.distance(prev);
                        self.secs += xy.hypot(pz - last_z) / s.feed * 60.0;
                        let vertical = flags.is_some() && (p.x - prev.x).abs() < 1e-6 && (p.y - prev.y).abs() < 1e-6;
                        let feed = if vertical { s.plunge } else { s.feed };
                        if (pz - last_z).abs() > 0.001 || (self.z - pz).abs() > 0.001 {
                            self.w.linear(Some(p.x), Some(p.y), Some(pz), Some(feed));
                            self.z = pz;
                        } else if xy > 1e-9 {
                            self.w.linear_xy(p.x, p.y, Some(feed));
                        }
                        last_z = pz;
                        if xy > 1e-9 && !laser {
                            cut.push((prev, p, pz));
                        }
                    }
                    if laser {
                        self.w.laser_off();
                    }
                    let end = pts[pts.len() - 1];
                    self.cur = end;
                    last_in_layer = Some(end);
                    last_of_part = Some(end);
                    self.z = z_at(pts.len() - 1);
                }
            }
        }
        if !laser {
            self.rapid_to_safe();
        }
        if let Some(p) = last_of_part {
            self.cur = p;
        }
    }
}

/// True when the straight link `a`-`b` at height `z` is at most two tool diameters long,
/// stays on material already cleared at that height or below (tool centre within the tool
/// radius of an earlier cut) and stays inside the pocket's working area.
fn link_is_cleared(a: Point, b: Point, z: f64, r: f64, cut: &[(Point, Point, f64)], area: &Paths64) -> bool {
    let len = a.distance(b);
    if len > 4.0 * r {
        return false;
    }
    let step = (r / 2.0).clamp(0.01, 0.25);
    let n = (len / step).ceil();
    if n > 100_000.0 {
        return false;
    }
    let n = (n as usize).max(1);
    (0..=n).all(|k| {
        let q = a.lerp(b, k as f64 / n as f64);
        pocket::area_contains(area, q, 0.01)
            && cut.iter().rev().any(|&(s0, s1, sz)| {
                sz <= z + 1e-6 && beltcam_core::geom::point_segment_distance(q, s0, s1) <= r + 1e-3
            })
    })
}

fn tab_diagnostics(units: &[Unit], diags: &mut Diagnostics) {
    for u in units {
        let s = &u.s;
        if !s.use_tabs || !s.op.is_milling() {
            continue;
        }
        let Some(phase) = u.phases.iter().find(|p| p.contour) else { continue };
        let many = phase.paths.len() > 1;
        for (k, path) in phase.paths.iter().enumerate() {
            if path.len() < 3 {
                continue;
            }
            let plan = tabs::plan_tabs(path, s.tab_w);
            let no = many.then_some(k + 1);
            for d in tabs::diagnostics(u.part_id, no, &plan, s.tab_w, s.tab_h, s.depth) {
                diags.push(d);
            }
        }
    }
}

pub(crate) struct Program {
    pub gcode: String,
    pub seconds: f64,
    pub diagnostics: Diagnostics,
}

pub(crate) fn run(parts: &[Part], job: &CutJob) -> Result<Program, CutError> {
    let mut diags = Diagnostics::new();
    let units = build_units(parts, job, &mut diags)?;
    let units = order(units.into_iter().filter(|u| u.first_point.is_some()).collect());
    if units.is_empty() {
        return Err(CutError::NothingToCut);
    }
    let moves: usize = units
        .iter()
        .map(|u| {
            let per_pass: usize = u.phases.iter().flat_map(|p| &p.paths).map(|p| p.len() + 4).sum();
            per_pass.saturating_mul(if u.s.op == Operation::Laser { 1 } else { u.s.passes })
        })
        .fold(0usize, usize::saturating_add);
    if moves > MAX_MOVES {
        return Err(CutError::TooLarge { moves });
    }
    tab_diagnostics(&units, &mut diags);
    let mut e = Emitter { w: Writer::default(), job, cur: Point::ZERO, z: job.safe_z, secs: 0.0 };
    e.w.comment("CNC V4.0").raw("G21").raw("G90").raw("G0 X0 Y0 F2000");
    for u in &units {
        e.unit(u);
    }
    e.secs += e.cur.length() / EST_RAPID * 60.0;
    e.w.raw("G0 X0 Y0");
    let seconds = e.secs;
    let gcode = e.w.finish()?;
    Ok(Program { gcode, seconds, diagnostics: diags })
}
