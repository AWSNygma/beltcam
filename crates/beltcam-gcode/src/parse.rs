//! Reading G-code into a [`Toolpath`].
//!
//! [`parse`] runs the file the way a GRBL-like controller would: modal G0/G1/G2/G3, G20/G21,
//! G90/G91, G90.1/G91.1, G92/G92.1, F, S and M3/M4/M5. Every coordinate in the result is in
//! millimetres in the work coordinate system, starting at (0, 0, 0) as GORDIX Studio assumes.
//! Arcs are kept as [`Segment`]s and also flattened into short G1 moves tagged `arc: true` in
//! the [`Toolpath`]. Problems become diagnostics; parsing never fails or panics, and takes time
//! linear in the size of the file.

use beltcam_core::{Diagnostics, Point, Point3, Toolpath, Units};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use crate::interp;

/// How [`parse_with`] flattens arcs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ParseOptions {
    /// Largest distance (mm) between a flattened arc and the true arc.
    pub arc_tolerance: f64,
    /// Most line segments one arc is split into, which bounds the work for huge arcs.
    pub max_arc_segments: usize,
}

impl Default for ParseOptions {
    fn default() -> Self {
        Self { arc_tolerance: 0.01, max_arc_segments: 1024 }
    }
}

/// The motion mode of a segment.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Motion {
    /// G0
    Rapid,
    /// G1
    Linear,
    /// G2
    ArcCw,
    /// G3
    ArcCcw,
}

impl Motion {
    /// The G-code word for this motion (`"G0"` to `"G3"`).
    pub fn code(self) -> &'static str {
        match self {
            Motion::Rapid => "G0",
            Motion::Linear => "G1",
            Motion::ArcCw => "G2",
            Motion::ArcCcw => "G3",
        }
    }
    /// True for G2 and G3.
    pub fn is_arc(self) -> bool {
        matches!(self, Motion::ArcCw | Motion::ArcCcw)
    }
}

/// Geometry of a G2/G3 arc in the XY plane, in absolute work coordinates (mm).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ArcGeom {
    /// Arc centre.
    pub center: Point,
    /// True for G2.
    pub clockwise: bool,
    /// Signed sweep in radians (negative = clockwise). A full circle is ±2π.
    pub sweep: f64,
    /// Distance from the centre to the start point.
    pub radius: f64,
    /// Distance from the centre to the end point. Differs from `radius` when I/J are inexact.
    pub end_radius: f64,
    /// The `R` word in mm, if the line had one.
    pub r_word: Option<f64>,
    /// True when the centre came from I/J; false when it came from R.
    pub from_ij: bool,
}

impl ArcGeom {
    /// Length of the arc in XY (mm).
    pub fn length(&self) -> f64 {
        self.sweep.abs() * (self.radius + self.end_radius) / 2.0
    }
}

/// One motion command as written in the file (arcs not flattened).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Segment {
    /// G0, G1, G2 or G3.
    pub motion: Motion,
    /// Where the move starts.
    pub from: Point3,
    /// Where the move ends.
    pub to: Point3,
    /// Modal feed in mm/min when this command ran (also for rapids), None if no F was set yet.
    pub feed: Option<f64>,
    /// Modal `S` value.
    pub power: f64,
    /// M3/M4 on.
    pub tool_on: bool,
    /// Set for G2/G3 with valid arc data. Arcs with bad data are read as straight G1 moves.
    pub arc: Option<ArcGeom>,
    /// The line had an X or Y word.
    pub has_xy: bool,
    /// The line had a Z word.
    pub has_z: bool,
    /// The `S` word on this line, if any.
    pub s_word: Option<f64>,
    /// 1-based source line.
    pub line: usize,
}

impl Segment {
    /// Distance travelled in XY (arc length for arcs).
    pub fn xy_length(&self) -> f64 {
        match &self.arc {
            Some(a) => a.length(),
            None => self.from.xy().distance(self.to.xy()),
        }
    }
}

/// The result of reading a G-code file.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Parsed {
    /// Every move in millimetres, arcs flattened. Preview, checks and time estimates read this.
    pub toolpath: Toolpath,
    /// The motion commands as written (arcs kept), in mm and absolute coordinates.
    pub segments: Vec<Segment>,
    /// Problems found while reading (unknown words, bad arcs, ...). See also [`crate::lint`].
    pub diagnostics: Diagnostics,
    /// Length units the file switched to with G20/G21, in order of first use.
    pub units_seen: Vec<Units>,
    /// Every G and M code used (`"G1"`, `"G90.1"`, `"M3"`), with the 1-based line it first appears on.
    pub codes_seen: BTreeMap<String, usize>,
    /// Line of the first M2/M30, if any.
    pub program_end: Option<usize>,
    /// M3/M4 was still on at the end of the file (no M5 after it).
    pub tool_on_at_end: bool,
    /// Number of lines in the file.
    pub line_count: usize,
}

impl Parsed {
    /// True when the file uses the given code, e.g. `parsed.uses("G91")`.
    pub fn uses(&self, code: &str) -> bool {
        self.codes_seen.contains_key(code)
    }
    /// First line that uses the given code.
    pub fn first_use(&self, code: &str) -> Option<usize> {
        self.codes_seen.get(code).copied()
    }
}

/// Reads G-code with the default [`ParseOptions`].
pub fn parse(text: &str) -> Parsed {
    parse_with(text, &ParseOptions::default())
}

/// Reads G-code, flattening arcs as `opts` says.
pub fn parse_with(text: &str, opts: &ParseOptions) -> Parsed {
    let it = interp::interpret(text);
    let toolpath = flatten_segments(&it.segments, opts);
    Parsed {
        toolpath,
        segments: it.segments,
        diagnostics: it.diagnostics,
        units_seen: it.units_seen,
        codes_seen: it.codes_seen,
        program_end: it.program_end,
        tool_on_at_end: it.tool_on_at_end,
        line_count: it.line_count,
    }
}

/// Turns segments into toolpath moves, splitting arcs into chords.
pub(crate) fn flatten_segments(segments: &[Segment], opts: &ParseOptions) -> Toolpath {
    use beltcam_core::{Move, MoveKind};
    let tol = if opts.arc_tolerance.is_finite() { opts.arc_tolerance.clamp(1e-4, 10.0) } else { 0.01 };
    let max = opts.max_arc_segments.clamp(1, 100_000);
    let mut moves = Vec::with_capacity(segments.len());
    for s in segments {
        let kind = if s.motion == Motion::Rapid { MoveKind::Rapid } else { MoveKind::Linear };
        let feed = if kind == MoveKind::Rapid { None } else { s.feed };
        let base =
            Move { kind, from: s.from, to: s.to, feed, power: s.power, tool_on: s.tool_on, arc: false, line: s.line };
        match &s.arc {
            Some(a) => {
                let pts =
                    crate::arc::flatten(a.center, (s.from.xy(), s.from.z), (s.to.xy(), s.to.z), a.sweep, tol, max);
                let mut prev = s.from;
                for (p, z) in pts {
                    let to = Point3::new(p.x, p.y, z);
                    moves.push(Move { from: prev, to, arc: true, ..base });
                    prev = to;
                }
            }
            None => moves.push(base),
        }
    }
    Toolpath { moves }
}
