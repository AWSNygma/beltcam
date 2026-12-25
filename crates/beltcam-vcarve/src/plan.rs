//! A computed job before it becomes text: the strokes in the order they will be cut, plus the
//! settings needed to write them. Writing G-code, the time estimate and the path ordering are
//! shared by V-carve, line V-carve and relief, as they are in GORDIX Studio (`vc.html:1576-1709`,
//! `3611-3705`).

use beltcam_core::nc::{CommentStyle, Writer, WriterOptions};
use beltcam_core::{Diagnostics, Point3};
use serde::{Deserialize, Serialize};

use crate::VCarveError;

/// First line of every file, as GORDIX Studio writes it.
pub const HEADER_COMMENT: &str = "CNC V6.4 - Medial-Axis V-Carving (VC 2.0) & Grayscale Relief Pro";

/// Speeds GORDIX Studio's time estimate assumes (`vc.html:1629-1631`), in mm/min.
pub const ESTIMATE_RAPID_XY: f64 = 3000.0;
/// Z rapid speed of the estimate (mm/min).
pub const ESTIMATE_RAPID_Z: f64 = 1200.0;

/// A point of a stroke with the half-width `r` of the area at that point (0 where unknown).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Sp {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub r: f64,
}

impl Sp {
    pub fn new(x: f64, y: f64, z: f64, r: f64) -> Self {
        Self { x, y, z, r }
    }
}

/// Drops points closer than `resolution` (3D) to the last kept point; always keeps the first and
/// last point (`cleanPath`, `vc.html:710-726`).
pub(crate) fn clean_path(path: &[Sp], resolution: f64) -> Vec<Sp> {
    if path.len() < 2 {
        return path.to_vec();
    }
    let mut out = vec![path[0]];
    let mut last = path[0];
    for (i, &pt) in path.iter().enumerate().skip(1) {
        let dx = pt.x - last.x;
        let dy = pt.y - last.y;
        let dz = pt.z - last.z;
        let dist = (dx * dx + dy * dy + dz * dz).sqrt();
        if dist >= resolution || i == path.len() - 1 {
            out.push(pt);
            last = pt;
        }
    }
    out
}

/// Nearest-neighbour ordering from `(x0, y0)`; a stroke may be reversed when its end is closer
/// (`optimizePathOrder` / `orderPathsNearest`, `vc.html:788-838`, `1576-1621`).
pub(crate) fn order_nearest<T: Clone>(
    paths: Vec<Vec<T>>,
    x0: f64,
    y0: f64,
    xy: impl Fn(&T) -> (f64, f64),
) -> Vec<Vec<T>> {
    if paths.len() <= 1 {
        return paths;
    }
    let mut unvisited = paths;
    let mut out = Vec::with_capacity(unvisited.len());
    let (mut cx, mut cy) = (x0, y0);
    while !unvisited.is_empty() {
        let mut best: Option<(usize, bool)> = None;
        let mut best_d = f64::INFINITY;
        for (i, p) in unvisited.iter().enumerate() {
            let (Some(s), Some(e)) = (p.first(), p.last()) else { continue };
            let (sx, sy) = xy(s);
            let ds = (sx - cx) * (sx - cx) + (sy - cy) * (sy - cy);
            if ds < best_d {
                best_d = ds;
                best = Some((i, false));
            }
            let (ex, ey) = xy(e);
            let de = (ex - cx) * (ex - cx) + (ey - cy) * (ey - cy);
            if de < best_d {
                best_d = de;
                best = Some((i, true));
            }
        }
        let Some((i, rev)) = best else { break };
        let mut p = unvisited.remove(i);
        if rev {
            p.reverse();
        }
        if let Some(l) = p.last() {
            (cx, cy) = xy(l);
        }
        out.push(p);
    }
    out
}

/// Feeds and heights used to write a [`Plan`].
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Motion {
    /// Cutting feed (mm/min), written on the first move of each stroke.
    pub feed: f64,
    /// Feed for vertical moves into the material (mm/min). GORDIX Studio uses 300.
    pub plunge_feed: f64,
    /// Height for rapid moves (mm above the material). GORDIX Studio uses 1.0.
    pub safe_z: f64,
}

impl Default for Motion {
    fn default() -> Self {
        Self { feed: 1000.0, plunge_feed: 300.0, safe_z: 1.0 }
    }
}

impl Motion {
    pub(crate) fn validate(&self) -> Result<(), VCarveError> {
        if !(self.feed.is_finite() && self.feed > 0.0) {
            return Err(VCarveError::BadFeed(self.feed));
        }
        if !(self.plunge_feed.is_finite() && self.plunge_feed > 0.0) {
            return Err(VCarveError::BadFeed(self.plunge_feed));
        }
        if !(self.safe_z.is_finite() && self.safe_z > 0.0) {
            return Err(VCarveError::BadSafeZ(self.safe_z));
        }
        Ok(())
    }
}

/// A finished job: strokes in cutting order (each starts where the tool plunges and is followed
/// with linear moves), and how to move between them.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Plan {
    /// Strokes in cutting order. Every stroke has at least two points and every Z is in
    /// `-depth..=0`.
    pub strokes: Vec<Vec<Point3>>,
    /// Feeds and safe height.
    pub motion: Motion,
    /// Things the user should know (clamped depth, adjusted settings, ...).
    pub diagnostics: Diagnostics,
}

impl Plan {
    /// Orders `strokes` nearest-first from the origin, as GORDIX Studio's export does.
    pub(crate) fn from_strokes(strokes: Vec<Vec<Point3>>, motion: Motion, diagnostics: Diagnostics) -> Plan {
        let strokes: Vec<Vec<Point3>> = strokes.into_iter().filter(|s| s.len() >= 2).collect();
        let strokes = order_nearest(strokes, 0.0, 0.0, |p| (p.x, p.y));
        Plan { strokes, motion, diagnostics }
    }

    /// The G-code GORDIX Studio's export writes for these strokes (`vc.html:3611-3705`):
    /// header, then for each stroke a rapid at safe Z and a plunge at the plunge feed (or, when
    /// the stroke starts within 0.1 mm of where the last one ended, a move at depth), then the
    /// stroke at the cutting feed; finally safe Z and `G0 X0 Y0`.
    pub fn to_gcode(&self) -> Result<String, VCarveError> {
        let m = self.motion;
        m.validate()?;
        let mut w =
            Writer::new(WriterOptions { decimals: 3, comment_style: CommentStyle::Semicolon, modal_feed: false });
        w.comment(HEADER_COMMENT).raw("G21").raw("G90").raw("G0 X0 Y0 F2000");
        let (mut cx, mut cy) = (0.0f64, 0.0f64);
        let mut cz: Option<f64> = None;
        for path in &self.strokes {
            let Some(start) = path.first() else { continue };
            let dist_sq = (start.x - cx) * (start.x - cx) + (start.y - cy) * (start.y - cy);
            let moved = (cx - start.x).abs() > 1e-4 || (cy - start.y).abs() > 1e-4;
            if dist_sq < 0.01 {
                if cz.is_none_or(|z| (z - start.z).abs() > 1e-4) {
                    w.linear_z(start.z, Some(m.plunge_feed));
                    cz = Some(start.z);
                }
                if moved {
                    w.linear_xy(start.x, start.y, Some(m.feed));
                }
            } else {
                if cz.is_none_or(|z| z < m.safe_z) {
                    w.rapid_z(m.safe_z);
                }
                if moved {
                    w.rapid_xy(start.x, start.y);
                }
                w.linear_z(start.z, Some(m.plunge_feed));
                cz = Some(start.z);
            }
            let mut first = true;
            for pt in &path[1..] {
                let z = if cz.is_none_or(|z| (pt.z - z).abs() > 1e-4) {
                    cz = Some(pt.z);
                    Some(pt.z)
                } else {
                    None
                };
                w.linear(Some(pt.x), Some(pt.y), z, if first { Some(m.feed) } else { None });
                first = false;
            }
            if let Some(last) = path.last() {
                (cx, cy) = (last.x, last.y);
                cz = Some(last.z);
            }
        }
        if cz.is_none_or(|z| z < m.safe_z) {
            w.rapid_z(m.safe_z);
        }
        w.raw("G0 X0 Y0");
        w.finish().map_err(VCarveError::Gcode)
    }

    /// GORDIX Studio's machining-time estimate in seconds (`updateStats`, `vc.html:1623-1709`):
    /// rapids at 3000 mm/min (XY) and 1200 mm/min (Z), plunges at 300 mm/min, cutting at the
    /// feed, no acceleration. Uses [`Motion::plunge_feed`] for plunges.
    pub fn estimate_seconds(&self) -> f64 {
        let m = self.motion;
        let feed = if m.feed > 0.0 { m.feed } else { 1000.0 };
        let plunge = if m.plunge_feed > 0.0 { m.plunge_feed } else { 300.0 };
        let safe = m.safe_z;
        let (mut cx, mut cy, mut cz) = (0.0f64, 0.0f64, safe);
        let mut total = 0.0;
        for path in &self.strokes {
            let Some(start) = path.first() else { continue };
            let dist_sq = (start.x - cx) * (start.x - cx) + (start.y - cy) * (start.y - cy);
            if dist_sq < 0.01 {
                total += ((cz - start.z).abs() / plunge) * 60.0;
                total += (dist_sq.sqrt() / feed) * 60.0;
            } else {
                total += ((cz - safe).abs() / ESTIMATE_RAPID_Z) * 60.0;
                total += (dist_sq.sqrt() / ESTIMATE_RAPID_XY) * 60.0;
                total += ((safe - start.z).abs() / plunge) * 60.0;
            }
            for seg in path.windows(2) {
                let (a, b) = (seg[0], seg[1]);
                let d = ((b.x - a.x).powi(2) + (b.y - a.y).powi(2) + (b.z - a.z).powi(2)).sqrt();
                total += (d / feed) * 60.0;
            }
            if let Some(last) = path.last() {
                (cx, cy, cz) = (last.x, last.y, last.z);
            }
        }
        total += ((cz - safe).abs() / ESTIMATE_RAPID_Z) * 60.0;
        total += ((cx * cx + cy * cy).sqrt() / ESTIMATE_RAPID_XY) * 60.0;
        total
    }
}

/// Formats seconds as GORDIX Studio's `HH:MM:SS` (whole seconds, rounded down).
pub fn format_hms(seconds: f64) -> String {
    let s = if seconds.is_finite() && seconds > 0.0 { seconds } else { 0.0 };
    let h = (s / 3600.0).floor();
    let m = ((s % 3600.0) / 60.0).floor();
    let sec = (s % 60.0).floor();
    format!("{:02}:{:02}:{:02}", h as u64, m as u64, sec as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sq(z: f64) -> Vec<Point3> {
        [(-50.0, 50.0), (50.0, 50.0), (50.0, -50.0), (-50.0, -50.0), (-50.0, 50.0)]
            .iter()
            .map(|&(x, y)| Point3::new(x, y, z))
            .collect()
    }

    #[test]
    fn line_square_gcode_and_estimate_match_the_page() {
        let plan = Plan::from_strokes(vec![sq(-3.0)], Motion::default(), Diagnostics::new());
        let g = plan.to_gcode().unwrap();
        let expected = "; CNC V6.4 - Medial-Axis V-Carving (VC 2.0) & Grayscale Relief Pro\nG21\nG90\nG0 X0 Y0 F2000\n\
G0 Z1.000\nG0 X-50.000 Y50.000\nG1 Z-3.000 F300\nG1 X50.000 Y50.000 F1000\nG1 X50.000 Y-50.000\n\
G1 X-50.000 Y-50.000\nG1 X-50.000 Y50.000\nG0 Z1.000\nG0 X0 Y0\n";
        assert_eq!(g, expected);
        assert_eq!(format_hms(plan.estimate_seconds()), "00:00:27");
        let slow = Plan { motion: Motion { feed: 100.0, ..Motion::default() }, ..plan };
        assert_eq!(format_hms(slow.estimate_seconds()), "00:04:03");
    }

    #[test]
    fn bad_motion_is_an_error() {
        let mut plan = Plan::from_strokes(vec![sq(-1.0)], Motion::default(), Diagnostics::new());
        plan.motion.feed = 0.0;
        assert!(matches!(plan.to_gcode(), Err(VCarveError::BadFeed(_))));
        plan.motion.feed = 100.0;
        plan.motion.safe_z = f64::NAN;
        assert!(matches!(plan.to_gcode(), Err(VCarveError::BadSafeZ(_))));
    }

    #[test]
    fn clean_path_keeps_ends() {
        let p: Vec<Sp> = (0..10).map(|i| Sp::new(i as f64 * 0.05, 0.0, 0.0, 0.0)).collect();
        let c = clean_path(&p, 0.2);
        assert_eq!(c.first(), p.first());
        assert_eq!(c.last(), p.last());
        assert!(c.len() < p.len());
    }

    #[test]
    fn hms() {
        assert_eq!(format_hms(243.8), "00:04:03");
        assert_eq!(format_hms(3725.0), "01:02:05");
        assert_eq!(format_hms(f64::NAN), "00:00:00");
    }
}
