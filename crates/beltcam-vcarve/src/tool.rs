//! Cutter geometry: how deep a tool goes for a given half-width of groove, how wide it can reach
//! at a given depth, and the limits GORDIX Studio shows next to the depth and stepover fields.

use serde::{Deserialize, Serialize};

use crate::VCarveError;

/// The kind of cutter.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ToolKind {
    /// Conical V-bit with an included angle (`Tool::angle_deg`). GORDIX Studio's default.
    #[default]
    VBit,
    /// Ball-nose cutter; its radius is half of `Tool::diameter`.
    BallNose,
    /// Flat end mill. Not offered by GORDIX Studio; it always cuts at the full depth.
    Flat,
}

/// A cutter. Defaults are GORDIX Studio's: 6 mm, 90° V-bit (`vc.html:277-281`).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Tool {
    /// Which kind of cutter.
    pub kind: ToolKind,
    /// Diameter of the cutter (mm). For a V-bit this is the widest part of the cone.
    pub diameter: f64,
    /// Included angle of a V-bit in degrees (60, 90, 120, ...). Ignored for other kinds.
    pub angle_deg: f64,
}

impl Default for Tool {
    fn default() -> Self {
        Self { kind: ToolKind::VBit, diameter: 6.0, angle_deg: 90.0 }
    }
}

/// Smallest stepover GORDIX Studio accepts for relief passes (mm).
pub const MIN_STEPOVER: f64 = 0.10;

impl Tool {
    /// A V-bit of the given diameter and included angle.
    pub fn vbit(diameter: f64, angle_deg: f64) -> Self {
        Self { kind: ToolKind::VBit, diameter, angle_deg }
    }

    /// A ball-nose cutter of the given diameter.
    pub fn ball_nose(diameter: f64) -> Self {
        Self { kind: ToolKind::BallNose, diameter, angle_deg: 90.0 }
    }

    /// A flat end mill of the given diameter.
    pub fn flat(diameter: f64) -> Self {
        Self { kind: ToolKind::Flat, diameter, angle_deg: 90.0 }
    }

    /// Checks that the diameter is a positive number and a V-bit angle is between 0° and 180°.
    pub fn validate(&self) -> Result<(), VCarveError> {
        if !(self.diameter.is_finite() && self.diameter > 0.0) {
            return Err(VCarveError::BadTool(format!("tool diameter {} must be greater than zero", self.diameter)));
        }
        if self.kind == ToolKind::VBit
            && !(self.angle_deg.is_finite() && self.angle_deg > 0.0 && self.angle_deg < 180.0)
        {
            return Err(VCarveError::BadTool(format!("V-bit angle {}° must be between 0 and 180", self.angle_deg)));
        }
        Ok(())
    }

    /// Half the diameter (mm).
    pub fn radius(&self) -> f64 {
        self.diameter / 2.0
    }

    /// `tan(angle / 2)` of a V-bit: how much the groove widens per mm of depth, on each side.
    pub fn tan_half(&self) -> f64 {
        ((self.angle_deg / 2.0) * std::f64::consts::PI / 180.0).tan()
    }

    /// Deepest a V-bit can cut before its cone is fully buried: `d / (2 tan(angle/2))`
    /// (`vc.html:1800-1821`). 6 mm 90° gives 3.0 mm, 120° gives 1.73 mm, 60° gives 5.20 mm.
    /// `None` for ball-nose and flat cutters, for which GORDIX Studio sets no limit.
    pub fn max_depth(&self) -> Option<f64> {
        match self.kind {
            ToolKind::VBit => Some(self.diameter / (2.0 * self.tan_half())),
            ToolKind::BallNose | ToolKind::Flat => None,
        }
    }

    /// The hint GORDIX Studio shows next to the depth field: `"(Max: 3.0 mm)"`, or `""` when the
    /// tool has no limit.
    pub fn max_depth_hint(&self) -> String {
        match self.max_depth() {
            Some(d) => format!("(Max: {d:.1} mm)"),
            None => String::new(),
        }
    }

    /// The depth actually used for a requested depth: a V-bit is limited to [`Tool::max_depth`],
    /// as GORDIX Studio does when Apply is pressed. Returns the depth and whether it was reduced.
    pub fn effective_depth(&self, depth: f64) -> (f64, bool) {
        match self.max_depth() {
            Some(m) if depth > m => (m, true),
            _ => (depth, false),
        }
    }

    /// Allowed relief stepover range (min, max) = (0.10, 0.9 × diameter) (`vc.html:1781-1798`).
    pub fn stepover_range(&self) -> (f64, f64) {
        (MIN_STEPOVER, 0.9 * self.diameter)
    }

    /// The stepover hint GORDIX Studio shows, e.g. `"(0.10 ~ 5.40 mm)"`.
    pub fn stepover_hint(&self) -> String {
        let (lo, hi) = self.stepover_range();
        format!("({lo:.2} ~ {hi:.2} mm)")
    }

    /// Stepover GORDIX Studio falls back to when the typed one is out of range: 0.3 × diameter,
    /// rounded to 0.01 mm.
    pub fn default_stepover(&self) -> f64 {
        round2(0.3 * self.diameter)
    }

    /// Z (≤ 0) of the tool tip where the distance to the outline on both sides is `r`, so the
    /// tool just touches both sides; never below `-max_depth` (`vc.html:3279-3284`).
    ///
    /// - V-bit: `-r / tan(angle/2)`.
    /// - Ball nose: `-(R - sqrt(R² - r²))`, or `-max_depth` once `r ≥ R`.
    /// - Flat: always `-max_depth`.
    pub fn z_for_half_width(&self, r: f64, max_depth: f64) -> f64 {
        let z = match self.kind {
            ToolKind::VBit => -r / self.tan_half(),
            ToolKind::BallNose => {
                let rt = self.radius();
                if r >= rt { -max_depth } else { -(rt - (rt * rt - r * r).max(0.0).sqrt()) }
            }
            ToolKind::Flat => -max_depth,
        };
        z.max(-max_depth)
    }

    /// Widest half-width the tool cuts when it is at `max_depth` (`vc.html:2133`). Areas whose
    /// inscribed radius is larger than this cannot be carved by following the centre line.
    pub fn reach_at_depth(&self, max_depth: f64) -> f64 {
        let rt = self.radius();
        match self.kind {
            ToolKind::VBit => rt.min(max_depth * self.tan_half()),
            ToolKind::BallNose => {
                if max_depth >= rt {
                    rt
                } else {
                    (2.0 * rt * max_depth - max_depth * max_depth).max(0.0).sqrt()
                }
            }
            ToolKind::Flat => rt,
        }
    }
}

/// Rounds to 0.01 like JavaScript's `parseFloat(v.toFixed(2))` for the values used here.
pub(crate) fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64, tol: f64) -> bool {
        (a - b).abs() <= tol
    }

    #[test]
    fn max_depth_and_hint_match_the_page() {
        assert!(close(Tool::default().max_depth().unwrap(), 3.0, 1e-12));
        assert_eq!(Tool::default().max_depth_hint(), "(Max: 3.0 mm)");
        assert_eq!(Tool::vbit(6.0, 120.0).max_depth_hint(), "(Max: 1.7 mm)");
        assert_eq!(Tool::vbit(6.0, 60.0).max_depth_hint(), "(Max: 5.2 mm)");
        assert_eq!(Tool::ball_nose(6.0).max_depth_hint(), "");
        assert_eq!(Tool::flat(6.0).max_depth(), None);
    }

    #[test]
    fn depth_for_the_4mm_slot() {
        // half-width 2 mm
        assert!(close(Tool::vbit(6.0, 90.0).z_for_half_width(2.0, 3.0), -2.0, 1e-12));
        assert!(close(Tool::vbit(6.0, 120.0).z_for_half_width(2.0, 1.73), -1.1547, 1e-4));
        assert!(close(Tool::vbit(6.0, 60.0).z_for_half_width(2.0, 5.0), -3.4641, 1e-4));
        assert!(close(Tool::ball_nose(6.0).z_for_half_width(2.0, 3.0), -0.7639, 1e-4));
        assert_eq!(Tool::flat(6.0).z_for_half_width(2.0, 1.5), -1.5);
        // clamped
        assert_eq!(Tool::vbit(6.0, 90.0).z_for_half_width(10.0, 3.0), -3.0);
        assert_eq!(Tool::ball_nose(6.0).z_for_half_width(4.0, 2.0), -2.0);
    }

    #[test]
    fn reach_and_effective_depth() {
        assert!(close(Tool::default().reach_at_depth(3.0), 3.0, 1e-12));
        assert!(close(Tool::default().reach_at_depth(1.0), 1.0, 1e-12));
        assert!(close(Tool::ball_nose(6.0).reach_at_depth(1.0), 5f64.sqrt(), 1e-12));
        assert_eq!(Tool::ball_nose(6.0).reach_at_depth(4.0), 3.0);
        let (d, clamped) = Tool::vbit(6.0, 120.0).effective_depth(3.0);
        assert!(clamped && close(d, 1.7320508, 1e-6));
        assert_eq!(Tool::ball_nose(6.0).effective_depth(10.0), (10.0, false));
    }

    #[test]
    fn stepover_limits() {
        assert_eq!(Tool::default().stepover_hint(), "(0.10 ~ 5.40 mm)");
        assert_eq!(Tool::vbit(1.0, 90.0).stepover_hint(), "(0.10 ~ 0.90 mm)");
        assert_eq!(Tool::vbit(1.0, 90.0).default_stepover(), 0.3);
        assert_eq!(Tool::default().default_stepover(), 1.8);
    }

    #[test]
    fn validation() {
        assert!(Tool::default().validate().is_ok());
        assert!(Tool::vbit(0.0, 90.0).validate().is_err());
        assert!(Tool::vbit(6.0, 180.0).validate().is_err());
        assert!(Tool::vbit(f64::NAN, 90.0).validate().is_err());
        assert!(Tool::ball_nose(6.0).validate().is_ok());
    }
}
