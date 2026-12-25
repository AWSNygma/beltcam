//! V-carving and grayscale relief for the GORDIX: the Rust port of GORDIX Studio's
//! "V-Carve & Grayscale Relief Tool 2.0" (`vc.html`).
//!
//! - [`vcarve`] with [`VCarveMode::MedialAxis`]: the tool follows the centre line (medial axis)
//!   of each area and goes as deep as the area is wide, so the cone touches both sides. Which
//!   areas are carved follows the nesting of the paths ([`CarveRegion`]).
//! - [`vcarve`] with [`VCarveMode::Line`]: every path is engraved at a fixed depth.
//! - [`relief`]: raster passes over a grayscale image, depth from brightness.
//!
//! Inputs are in millimetres in work coordinates (origin at the table centre, Y up); they are
//! cut where they are, without recentring. Output G-code uses only `G0 G1 G21 G90`, Z = 0 at the
//! material top, and never goes below `-depth`.
//!
//! The `plan_*` functions return a [`Plan`] (ordered strokes) for previews and GORDIX Studio's
//! time estimate; [`Plan::to_gcode`] writes the program.

#![warn(missing_docs)]

mod medial;
mod plan;
mod relief;
mod tool;
mod vcarve;

use beltcam_core::nc::NcError;
use beltcam_core::{Diagnostic, JobOutput, Path, Point};

pub use plan::{ESTIMATE_RAPID_XY, ESTIMATE_RAPID_Z, HEADER_COMMENT, Motion, Plan, format_hms};
pub use relief::{MAX_RELIEF_WORK, ReliefJob, ReliefMode, plan_relief};
pub use tool::{MIN_STEPOVER, Tool, ToolKind};
pub use vcarve::{CarveRegion, MAX_COORD, VCarveJob, VCarveMode, plan_vcarve};

/// Why no program could be made.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum VCarveError {
    /// No paths were given.
    #[error("no paths to carve")]
    NoPaths,
    /// The settings and paths leave nothing to cut (e.g. only top-level shapes in
    /// [`CarveRegion::Even`]).
    #[error("nothing to carve with these settings")]
    NothingToCarve,
    /// A coordinate or setting is NaN or infinite.
    #[error("input contains a number that is not finite")]
    NonFinite,
    /// A coordinate is larger than [`MAX_COORD`] (1e9 mm).
    #[error("coordinate {0} mm is outside ±1e9 mm")]
    OutOfRange(f64),
    /// Feed or plunge feed is zero, negative or not a number.
    #[error("feed {0} mm/min must be greater than zero")]
    BadFeed(f64),
    /// Safe Z is zero, negative or not a number.
    #[error("safe Z {0} mm must be greater than zero")]
    BadSafeZ(f64),
    /// Depth is zero, negative or not a number.
    #[error("depth {0} mm must be greater than zero")]
    BadDepth(f64),
    /// Tool diameter or angle is invalid.
    #[error("{0}")]
    BadTool(String),
    /// Relief size is zero, negative or not a number.
    #[error("relief size {width} x {height} mm is not valid")]
    BadSize {
        /// Requested width (mm).
        width: f64,
        /// Requested or derived height (mm).
        height: f64,
    },
    /// The relief image has no pixels.
    #[error("the image is empty")]
    EmptyImage,
    /// An area is wider than the bit reaches at the maximum depth (GORDIX Studio's
    /// "Current configuration cannot execute V-Carve"). Use a deeper cut, a wider angle or
    /// diameter, a smaller drawing, or [`VCarveJob::flat_bottom`].
    #[error(
        "Current configuration cannot execute V-Carve. Please increase cutting depth, bit angle or tool diameter, \
         or reduce overall width. (An area {:.2} mm wide needs more than the {:.2} mm the bit reaches.)",
        2.0 * half_width,
        2.0 * reach
    )]
    TooWide {
        /// Half-width (inscribed radius) of the widest area found (mm).
        half_width: f64,
        /// Half-width the bit reaches at the maximum depth (mm).
        reach: f64,
        /// Centre of the widest area.
        at: Point,
    },
    /// The job would take too many samples (it would hang the program).
    #[error("job too large: about {work:.0} samples (limit {limit:.0}); use a coarser resolution or stepover")]
    TooLarge {
        /// Estimated work.
        work: f64,
        /// Limit.
        limit: f64,
    },
    /// The triangulation of the outline failed.
    #[error("triangulation failed: {0}")]
    Triangulation(String),
    /// The G-code writer rejected a value.
    #[error(transparent)]
    Gcode(NcError),
}

impl VCarveError {
    /// Stable code for translation, like [`Diagnostic::code`].
    pub fn code(&self) -> &'static str {
        match self {
            VCarveError::NoPaths => "vcarve.no_paths",
            VCarveError::NothingToCarve => "vcarve.nothing_to_carve",
            VCarveError::NonFinite => "vcarve.non_finite",
            VCarveError::OutOfRange(_) => "vcarve.out_of_range",
            VCarveError::BadFeed(_) => "vcarve.bad_feed",
            VCarveError::BadSafeZ(_) => "vcarve.bad_safe_z",
            VCarveError::BadDepth(_) => "vcarve.bad_depth",
            VCarveError::BadTool(_) => "vcarve.bad_tool",
            VCarveError::BadSize { .. } => "relief.bad_size",
            VCarveError::EmptyImage => "relief.empty_image",
            VCarveError::TooWide { .. } => "vcarve.too_wide",
            VCarveError::TooLarge { .. } => "vcarve.too_large",
            VCarveError::Triangulation(_) => "vcarve.triangulation",
            VCarveError::Gcode(_) => "vcarve.gcode",
        }
    }

    /// The error as an error-severity [`Diagnostic`] (with arguments and location where known),
    /// for UIs that show every problem the same way.
    pub fn to_diagnostic(&self) -> Diagnostic {
        let d = Diagnostic::error(self.code(), self.to_string());
        match self {
            VCarveError::TooWide { half_width, reach, at } => d
                .arg("width", format!("{:.3}", 2.0 * half_width))
                .arg("reach_width", format!("{:.3}", 2.0 * reach))
                .at(*at),
            VCarveError::BadFeed(v)
            | VCarveError::BadSafeZ(v)
            | VCarveError::BadDepth(v)
            | VCarveError::OutOfRange(v) => d.arg("value", v),
            _ => d,
        }
    }
}

/// V-carve (medial axis) or line V-carve of closed paths given in mm, work coordinates.
///
/// Medial-axis mode carves the areas selected by [`VCarveJob::region`]; open paths are left out
/// with a warning. Returns `Err(VCarveError::TooWide)` when an area is wider than the bit
/// reaches at the depth, unless [`VCarveJob::flat_bottom`] is set.
pub fn vcarve(paths: &[Path], job: &VCarveJob) -> Result<JobOutput, VCarveError> {
    let plan = plan_vcarve(paths, job)?;
    Ok(JobOutput { gcode: plan.to_gcode()?, diagnostics: plan.diagnostics })
}

/// Grayscale relief of `img`, placed by [`ReliefJob::width`], [`ReliefJob::height`] and
/// [`ReliefJob::center`]. Pixel rows go from the top of the image (largest Y) down.
pub fn relief(img: &image::GrayImage, job: &ReliefJob) -> Result<JobOutput, VCarveError> {
    let plan = plan_relief(img, job)?;
    Ok(JobOutput { gcode: plan.to_gcode()?, diagnostics: plan.diagnostics })
}
