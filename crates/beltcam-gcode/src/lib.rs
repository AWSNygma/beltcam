//! G-code for the GORDIX: read it, adjust it, check it and estimate how long it runs.
//!
//! This crate replaces two GORDIX Studio pages:
//!
//! - **G-code Adjuster** (`Gcodetrans.html`): [`adjust`] scales, moves and rotates a G-code
//!   file, re-layers its depth, overrides feeds, changes the retract height and adds tabs.
//! - **Parameters Guide** (`params.html`): [`params`] has the router feeds-and-speeds
//!   calculator and the laser parameter table.
//!
//! It also provides what the rest of beltcam checks every program with:
//!
//! - [`parse`]: reads any G-code into a [`beltcam_core::Toolpath`] in millimetres.
//! - [`lint`]: finds problems such as moves outside the table's working area, feeds above the
//!   machine limit or laser power above S255.
//! - [`estimate`]: job time, both as GORDIX Studio computes it and with acceleration.
//!
//! All functions are pure: they take text and values and return values.

#![warn(missing_docs)]

pub mod adjust;
mod analyze;
mod arc;
pub mod estimate;
pub mod fmt;
mod interp;
mod lex;
pub mod lint;
pub mod params;
mod parse;
mod sink;

pub use adjust::{
    AdjustError, AdjustOptions, AdjustSummary, Adjusted, Bounds3, DepthAdjust, Detected, FeedAdjust, TabOptions,
    adjust, adjust_report, detect,
};
pub use analyze::{Analysis, analyze};
pub use estimate::{
    Estimate, EstimateOptions, KindTime, MoveClass, TimeBreakdown, estimate, estimate_parsed, estimate_with,
};
pub use lint::{LintContext, lint};
pub use parse::{ArcGeom, Motion, ParseOptions, Parsed, Segment, parse, parse_with};
