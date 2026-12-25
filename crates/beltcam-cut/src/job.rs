//! Job settings: what to do with each part, and with which tool and feeds.
//!
//! Defaults equal GORDIX Studio's Cut Converter (`CNC.html:1460`, `:887`, form defaults at
//! `:235-293`). Values the page clamps are clamped the same way; values it would turn into
//! `NaN`, an infinite loop or an empty toolpath are rejected up front with a [`CutError`].

use beltcam_core::nc::NcError;
use serde::{Deserialize, Serialize};

/// Most depth passes one part may need (`ceil(depth / step_down)`). The GORDIX cuts at most
/// 30 mm deep, so even a 0.03 mm step stays below this.
pub const MAX_PASSES: usize = 1000;

/// Most G-code moves one program may have (about 150 MB of text). Larger jobs are rejected
/// with [`CutError::TooLarge`] instead of filling memory.
pub const MAX_MOVES: usize = 5_000_000;

/// What to do with a part.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Operation {
    /// Not cut (GORDIX Studio: "None").
    #[default]
    None,
    /// Laser follows the path itself, no Z moves, no kerf offset ("Laser Cutting").
    Laser,
    /// Router cuts outside the outline, offset by the tool radius ("Mill Outside").
    Outside,
    /// Router cuts inside the outline, offset by the tool radius ("Mill Inside").
    Inside,
    /// Router clears the area inside the outline, leaving islands ("Mill Pocket").
    Pocket,
}

impl Operation {
    /// The key GORDIX Studio uses for the method (`"none"`, `"laser"`, `"outer"`, `"inner"`,
    /// `"pocket"`).
    pub fn key(self) -> &'static str {
        match self {
            Operation::None => "none",
            Operation::Laser => "laser",
            Operation::Outside => "outer",
            Operation::Inside => "inner",
            Operation::Pocket => "pocket",
        }
    }

    /// Machining order: laser, then pocket, inner, outer (`CNC.html:2429`).
    pub(crate) fn order(self) -> u8 {
        match self {
            Operation::Laser => 0,
            Operation::Pocket => 1,
            Operation::Inside => 2,
            Operation::Outside => 3,
            Operation::None => 99,
        }
    }

    /// True for the router operations.
    pub fn is_milling(self) -> bool {
        matches!(self, Operation::Outside | Operation::Inside | Operation::Pocket)
    }
}

/// Tool, depth, feeds and tabs for one part. Lengths in mm, feeds in mm/min.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CutSettings {
    /// Router bit diameter. Default 6.35 (1/4").
    pub tool_diameter: f64,
    /// Total cutting depth below the material top. Default 3.
    pub depth: f64,
    /// Depth of each pass. Default 1. Must be greater than zero.
    pub step_down: f64,
    /// Cutting feed, also the laser's speed. Default 1000.
    pub feed: f64,
    /// Feed for plunges and for the vertical moves at tab ends. Default 300.
    pub plunge_feed: f64,
    /// Pocket step-over as a fraction of the tool diameter that overlaps the previous line.
    /// Clamped to 0.1..=0.9. Default 0.5.
    pub overlap: f64,
    /// Smallest distance between toolpath points; closer points are dropped. At least 0.1.
    /// Default 0.1.
    pub resolution: f64,
    /// Leave holding tabs on outside, inside and pocket contours. Default off.
    pub use_tabs: bool,
    /// Tab length along the path, clamped to 3..=8. Default 5.
    pub tab_width: f64,
    /// Tab height above the cut bottom, clamped to 2..=6. Default 3.
    pub tab_height: f64,
    /// Laser power `S` for laser cuts, 0..=`CutJob::laser_s_max`. Default 255.
    pub laser_power: f64,
}

impl Default for CutSettings {
    fn default() -> Self {
        Self {
            tool_diameter: 6.35,
            depth: 3.0,
            step_down: 1.0,
            feed: 1000.0,
            plunge_feed: 300.0,
            overlap: 0.5,
            resolution: 0.1,
            use_tabs: false,
            tab_width: 5.0,
            tab_height: 3.0,
            laser_power: 255.0,
        }
    }
}

/// The job for one part.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PartJob {
    /// What to do with the part.
    pub operation: Operation,
    /// Tool and feeds.
    pub settings: CutSettings,
    /// Pocket parts with the same group number and the same settings are pocketed together,
    /// so outlines inside other outlines of the group become islands. GORDIX Studio pockets
    /// together the parts selected when "Mill Pocket" is applied; give those parts one number.
    pub pocket_group: u32,
}

impl PartJob {
    /// A job with the given operation and default settings.
    pub fn new(operation: Operation) -> Self {
        Self { operation, ..Default::default() }
    }

    /// A job with the given operation and settings.
    pub fn with(operation: Operation, settings: CutSettings) -> Self {
        Self { operation, settings, pocket_group: 0 }
    }
}

/// A whole Cut Converter job.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CutJob {
    /// One entry per part, in the same order as the part list. Parts past the end of this
    /// list are not cut.
    pub parts: Vec<PartJob>,
    /// Height for rapid moves between cuts (mm above the material). Default 2, as GORDIX
    /// Studio (`CNC.html:887`).
    pub safe_z: f64,
    /// Highest laser power allowed. Default 255.
    pub laser_s_max: f64,
    /// Z the laser works at. The tool goes there with the laser off before the first laser
    /// cut and never moves in Z while the laser is on. `None` writes no Z for laser parts.
    /// Default `Some(0.0)` (GORDIX Studio lasers at Z0).
    pub laser_z: Option<f64>,
    /// Stay at depth between two pocket paths when the straight link between them is at most
    /// two tool diameters long and runs only over material this pocket has already cleared
    /// (tool centre within the cleared band and inside the pocket). Otherwise, and always
    /// when this is off, the tool retracts to `safe_z` between paths. Default off.
    pub stay_down_links: bool,
}

impl Default for CutJob {
    fn default() -> Self {
        Self { parts: Vec::new(), safe_z: 2.0, laser_s_max: 255.0, laser_z: Some(0.0), stay_down_links: false }
    }
}

impl CutJob {
    /// A job that applies the same part job to `count` parts.
    pub fn uniform(count: usize, part: PartJob) -> Self {
        Self { parts: vec![part; count], ..Default::default() }
    }
}

/// Why no program could be made.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum CutError {
    /// No part has an operation, or none of them produced a toolpath.
    #[error("nothing to cut: no part has an operation that produces a toolpath")]
    NothingToCut,
    /// The job lists more parts than there are.
    #[error("the job has settings for {jobs} parts but there are only {parts}")]
    JobLength {
        /// Number of parts.
        parts: usize,
        /// Number of part jobs.
        jobs: usize,
    },
    /// A part setting is missing, not a number, or out of range.
    #[error("part {part}: {field} = {value} is invalid: {reason}")]
    InvalidSetting {
        /// Part id (1-based).
        part: usize,
        /// Name of the `CutSettings` field.
        field: &'static str,
        /// The value given.
        value: f64,
        /// What is wrong with it.
        reason: &'static str,
    },
    /// Depth divided by step-down needs more passes than [`MAX_PASSES`].
    #[error("part {part}: depth / step down needs {passes} passes (at most {MAX_PASSES})")]
    TooManyPasses {
        /// Part id (1-based).
        part: usize,
        /// Passes needed.
        passes: f64,
    },
    /// A job-wide setting is not a number or out of range.
    #[error("{field} = {value} is invalid: {reason}")]
    InvalidJob {
        /// Name of the `CutJob` field.
        field: &'static str,
        /// The value given.
        value: f64,
        /// What is wrong with it.
        reason: &'static str,
    },
    /// A part has a coordinate that is not a finite number or is absurdly large.
    #[error("part {part} has a coordinate that is not a finite number below 1e6 mm")]
    BadGeometry {
        /// Part id (1-based).
        part: usize,
    },
    /// The program would have more than [`MAX_MOVES`] moves (e.g. a huge pocket with a tiny
    /// tool and step-down).
    #[error(
        "the program would have about {moves} moves (at most {MAX_MOVES}); use a larger tool, step-over or step-down"
    )]
    TooLarge {
        /// Moves the program would need.
        moves: usize,
    },
    /// The G-code writer refused a value (should not happen after validation).
    #[error("G-code writer: {0}")]
    Writer(#[from] NcError),
}

/// Settings after validation and the page's clamps.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Resolved {
    pub op: Operation,
    pub d: f64,
    pub depth: f64,
    pub step: f64,
    pub feed: f64,
    pub plunge: f64,
    pub overlap: f64,
    pub resolution: f64,
    pub use_tabs: bool,
    pub tab_w: f64,
    pub tab_h: f64,
    pub power: f64,
    pub passes: usize,
}

impl Resolved {
    /// Z of the tab top: `min(0, -depth + tab_height)` (`CNC.html:489`).
    pub fn tab_top_z(&self) -> f64 {
        (-self.depth + self.tab_h).min(0.0)
    }

    /// Z of pass `i` (1-based), rounded to 0.001 as the page does (`CNC.html:2502`).
    pub fn pass_z(&self, i: usize) -> f64 {
        let z = self.depth.min(i as f64 * self.step);
        -((z * 1000.0).round() / 1000.0)
    }
}

fn check(part: usize, field: &'static str, v: f64, positive: bool) -> Result<f64, CutError> {
    if !v.is_finite() {
        return Err(CutError::InvalidSetting { part, field, value: v, reason: "not a number" });
    }
    if positive && v <= 0.0 {
        return Err(CutError::InvalidSetting { part, field, value: v, reason: "must be greater than zero" });
    }
    Ok(v)
}

pub(crate) fn validate_job(job: &CutJob, part_count: usize) -> Result<(), CutError> {
    if job.parts.len() > part_count {
        return Err(CutError::JobLength { parts: part_count, jobs: job.parts.len() });
    }
    if !job.safe_z.is_finite() || job.safe_z <= 0.0 {
        return Err(CutError::InvalidJob {
            field: "safe_z",
            value: job.safe_z,
            reason: "must be a number above the material (> 0)",
        });
    }
    if !job.laser_s_max.is_finite() || !(0.0..=255.0).contains(&job.laser_s_max) {
        return Err(CutError::InvalidJob { field: "laser_s_max", value: job.laser_s_max, reason: "must be 0..=255" });
    }
    if let Some(z) = job.laser_z
        && !z.is_finite()
    {
        return Err(CutError::InvalidJob { field: "laser_z", value: z, reason: "not a number" });
    }
    Ok(())
}

/// Validates one part's settings for its operation and applies the page's clamps.
pub(crate) fn resolve(part_id: usize, pj: &PartJob, laser_s_max: f64) -> Result<Resolved, CutError> {
    let s = &pj.settings;
    let op = pj.operation;
    let feed = check(part_id, "feed", s.feed, true)?;
    let resolution = check(part_id, "resolution", s.resolution, false)?.max(0.1);
    let mut r = Resolved {
        op,
        d: 0.0,
        depth: 0.0,
        step: 1.0,
        feed,
        plunge: 300.0,
        overlap: 0.5,
        resolution,
        use_tabs: false,
        tab_w: 5.0,
        tab_h: 3.0,
        power: 255.0,
        passes: 1,
    };
    if op == Operation::Laser {
        let p = check(part_id, "laser_power", s.laser_power, false)?;
        if !(0.0..=laser_s_max).contains(&p) {
            return Err(CutError::InvalidSetting {
                part: part_id,
                field: "laser_power",
                value: p,
                reason: "must be between 0 and the job's laser_s_max",
            });
        }
        r.power = p;
        return Ok(r);
    }
    r.d = check(part_id, "tool_diameter", s.tool_diameter, true)?;
    r.depth = check(part_id, "depth", s.depth, true)?;
    r.step = check(part_id, "step_down", s.step_down, true)?;
    r.plunge = check(part_id, "plunge_feed", s.plunge_feed, true)?;
    r.overlap = check(part_id, "overlap", s.overlap, false)?.clamp(0.1, 0.9);
    r.use_tabs = s.use_tabs;
    r.tab_w = check(part_id, "tab_width", s.tab_width, false)?.clamp(3.0, 8.0);
    r.tab_h = check(part_id, "tab_height", s.tab_height, false)?.clamp(2.0, 6.0);
    let passes = (r.depth / r.step).ceil();
    if passes > MAX_PASSES as f64 {
        return Err(CutError::TooManyPasses { part: part_id, passes });
    }
    r.passes = (passes as usize).max(1);
    Ok(r)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_gordix_studio() {
        let s = CutSettings::default();
        assert_eq!((s.tool_diameter, s.depth, s.step_down, s.feed), (6.35, 3.0, 1.0, 1000.0));
        assert_eq!((s.overlap, s.resolution, s.use_tabs, s.tab_width, s.tab_height), (0.5, 0.1, false, 5.0, 3.0));
        let j = CutJob::default();
        assert_eq!((j.safe_z, j.laser_s_max, j.laser_z, j.stay_down_links), (2.0, 255.0, Some(0.0), false));
    }

    #[test]
    fn rejects_bad_numbers_and_clamps_like_the_page() {
        let mk = |f: fn(&mut CutSettings)| {
            let mut pj = PartJob::new(Operation::Outside);
            f(&mut pj.settings);
            resolve(1, &pj, 255.0)
        };
        assert!(matches!(mk(|s| s.step_down = 0.0), Err(CutError::InvalidSetting { field: "step_down", .. })));
        assert!(matches!(mk(|s| s.step_down = -1.0), Err(CutError::InvalidSetting { field: "step_down", .. })));
        assert!(matches!(mk(|s| s.step_down = f64::NAN), Err(CutError::InvalidSetting { field: "step_down", .. })));
        assert!(matches!(mk(|s| s.step_down = 1e-9), Err(CutError::TooManyPasses { .. })));
        assert!(matches!(mk(|s| s.feed = f64::NAN), Err(CutError::InvalidSetting { field: "feed", .. })));
        assert!(matches!(mk(|s| s.feed = 0.0), Err(CutError::InvalidSetting { field: "feed", .. })));
        assert!(matches!(mk(|s| s.tool_diameter = 0.0), Err(CutError::InvalidSetting { field: "tool_diameter", .. })));
        assert!(matches!(mk(|s| s.depth = f64::INFINITY), Err(CutError::InvalidSetting { field: "depth", .. })));
        assert!(matches!(mk(|s| s.plunge_feed = -3.0), Err(CutError::InvalidSetting { field: "plunge_feed", .. })));
        let r = mk(|s| {
            s.overlap = 5.0;
            s.resolution = 0.01;
            s.tab_width = 20.0;
            s.tab_height = 0.5;
        })
        .unwrap();
        assert_eq!((r.overlap, r.resolution, r.tab_w, r.tab_h), (0.9, 0.1, 8.0, 2.0));
        assert_eq!(r.passes, 3);
        assert_eq!(r.pass_z(3), -3.0);

        let mut laser = PartJob::new(Operation::Laser);
        laser.settings.laser_power = 300.0;
        assert!(matches!(resolve(1, &laser, 255.0), Err(CutError::InvalidSetting { field: "laser_power", .. })));
        laser.settings.laser_power = 200.0;
        assert!(resolve(1, &laser, 180.0).is_err());
        // laser ignores the router fields
        laser.settings.step_down = 0.0;
        assert!(resolve(1, &laser, 255.0).is_ok());
    }

    #[test]
    fn job_checks() {
        let mut j = CutJob::default();
        assert!(validate_job(&j, 0).is_ok());
        j.safe_z = 0.0;
        assert!(validate_job(&j, 0).is_err());
        j.safe_z = 2.0;
        j.laser_s_max = 256.0;
        assert!(validate_job(&j, 0).is_err());
        j.laser_s_max = 255.0;
        j.laser_z = Some(f64::NAN);
        assert!(validate_job(&j, 0).is_err());
        j.laser_z = None;
        j.parts = vec![PartJob::default(); 2];
        assert!(matches!(validate_job(&j, 1), Err(CutError::JobLength { .. })));
    }
}
