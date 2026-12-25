//! Shared building blocks for beltcam.
//!
//! Every length in this crate is in **millimetres**, and every coordinate is in the machine's
//! work coordinate system: origin at the table centre, +X to the right, +Y away from the
//! operator (up on screen), Z = 0 at the material top and negative into the material.
//!
//! - [`geom`]: points, paths, bounds and affine transforms.
//! - [`units`]: length units found in input files.
//! - [`nc`]: the G-code writer every generator uses. It refuses NaN/inf and formats numbers
//!   the way GORDIX Studio did.
//! - [`machine`]: the GORDIX table model (`table.cfg`), its working area and machine limits.
//! - [`diag`]: warnings and errors reported to the user.

//! - [`drawing`]: an imported drawing at true size, and how it is placed on the table.
//! - [`toolpath`]: parsed G-code as 3D moves, read by preview, simulation and checks.

pub mod diag;
pub mod drawing;
pub mod geom;
pub mod machine;
pub mod nc;
pub mod toolpath;
pub mod units;

pub use diag::{Diagnostic, Diagnostics, Severity};
pub use drawing::{Drawing, DrawingPath, Placement};
pub use geom::{Bounds, Path, Point, Transform};
pub use toolpath::{Move, MoveKind, Point3, Toolpath};
pub use units::Units;

/// What every generator returns: the G-code text and anything the user should know about it.
/// A generator returns `Err` only when it cannot produce a program at all (e.g. no paths
/// selected); problems with a program it did produce go in `diagnostics`.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct JobOutput {
    pub gcode: String,
    pub diagnostics: Diagnostics,
}
