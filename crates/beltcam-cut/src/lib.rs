//! Cut Converter: turns the outlines of a drawing into router and laser G-code for the
//! Cubiio GORDIX, replacing GORDIX Studio's `CNC.html`.
//!
//! 1. [`build_parts`] splits a placed [`Drawing`](beltcam_core::Drawing) (work coordinates,
//!    mm) into [`Part`]s and works out which parts lie inside which.
//! 2. A [`CutJob`] gives each part an [`Operation`] (laser, outside, inside, pocket) and its
//!    [`CutSettings`].
//! 3. [`generate`] makes the program: offsets with round corners, zig-zag pockets with
//!    islands, multi-pass depths, holding tabs, and the page's machining order (laser,
//!    pocket, inner, outer; deepest nested first; nearest next).
//!
//! The output follows GORDIX Studio's G-code (`; CNC V4.0`, `G21`, `G90`,
//! `G0 X0 Y0 F2000`, `G0`/`G1` only, `M03 S..`/`M05` for the laser, `G0 Z<safe>` after each
//! router part and `G0 X0 Y0` at the end). Where the page is unsafe or buggy beltcam differs
//! on purpose; `PARITY.md` lists every difference.

#![warn(missing_docs)]

mod clip;
mod generate;
pub mod job;
pub mod part;
mod pocket;
pub mod tabs;

use beltcam_core::JobOutput;

pub use job::{CutError, CutJob, CutSettings, MAX_MOVES, MAX_PASSES, Operation, PartJob};
pub use part::{GroupBy, Part, PartGroup, PartKind, build_parts, group_parts};

/// Makes the G-code for `parts` with the settings in `job` (one [`PartJob`] per part, in the
/// same order). Tab warnings and other problems are returned as diagnostics; an `Err` means
/// no program could be made (invalid settings, nothing to cut).
pub fn generate(parts: &[Part], job: &CutJob) -> Result<JobOutput, CutError> {
    let p = generate::run(parts, job)?;
    Ok(JobOutput { gcode: p.gcode, diagnostics: p.diagnostics })
}

/// Machining time in seconds with GORDIX Studio's model (`CNC.html:2231-2389`): rapids and
/// retracts at 2000 mm/min, plunges at the start of a path at 300 mm/min, everything else at
/// the part's cutting feed (tab ends included), no acceleration. Use it to show the same
/// number the page shows; `beltcam-gcode` has a better estimate.
pub fn estimate_like_original(parts: &[Part], job: &CutJob) -> Result<f64, CutError> {
    generate::run(parts, job).map(|p| p.seconds)
}

/// Seconds as `HH:MM:SS`, rounded down, as the page displays the estimate.
pub fn format_hms(seconds: f64) -> String {
    let t = if seconds.is_finite() && seconds > 0.0 { seconds } else { 0.0 };
    let total = t.floor() as u64;
    let (h, m, s) = (total / 3600, (total % 3600) / 60, total % 60);
    format!("{h:02}:{m:02}:{s:02}")
}

#[cfg(test)]
mod tests;
