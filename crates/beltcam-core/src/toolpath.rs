//! Toolpaths as a list of 3D moves. The G-code parser (`beltcam-gcode`) produces this from any
//! G-code text, and the preview, simulator, time estimate and limit checks all read it, so
//! every check runs on exactly what will be sent to the machine.

use serde::{Deserialize, Serialize};

use crate::geom::{Bounds, Point};

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Point3 {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

impl Point3 {
    pub const fn new(x: f64, y: f64, z: f64) -> Self {
        Self { x, y, z }
    }
    pub fn xy(self) -> Point {
        Point::new(self.x, self.y)
    }
    pub fn distance(self, o: Point3) -> f64 {
        ((self.x - o.x).powi(2) + (self.y - o.y).powi(2) + (self.z - o.z).powi(2)).sqrt()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MoveKind {
    /// G0
    Rapid,
    /// G1 (and arcs, which the parser flattens into G1 segments tagged with `arc`)
    Linear,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Move {
    pub kind: MoveKind,
    pub from: Point3,
    pub to: Point3,
    /// Feed in mm/min for linear moves (None for rapids or when no F was ever set).
    pub feed: Option<f64>,
    /// Laser/spindle power `S` in effect, and whether M03/M04 is on.
    pub power: f64,
    pub tool_on: bool,
    /// True when this segment came from flattening a G2/G3 arc.
    pub arc: bool,
    /// 1-based source line.
    pub line: usize,
}

impl Move {
    pub fn length(&self) -> f64 {
        self.from.distance(self.to)
    }
    pub fn is_plunge(&self) -> bool {
        self.kind == MoveKind::Linear && self.to.z < self.from.z - 1e-9 && self.from.xy().approx_eq(self.to.xy(), 1e-9)
    }
    /// A move with the tool below the material top (Z < 0).
    pub fn is_cutting(&self) -> bool {
        self.kind == MoveKind::Linear && (self.from.z < -1e-9 || self.to.z < -1e-9)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Toolpath {
    pub moves: Vec<Move>,
}

impl Toolpath {
    pub fn xy_bounds(&self) -> Bounds {
        let mut b = Bounds::EMPTY;
        for m in &self.moves {
            b.include(m.from.xy());
            b.include(m.to.xy());
        }
        b
    }
    /// Bounds of moves that cut or burn: below Z0, or with the laser on.
    pub fn work_bounds(&self) -> Bounds {
        let mut b = Bounds::EMPTY;
        for m in
            self.moves.iter().filter(|m| m.is_cutting() || (m.tool_on && m.power > 0.0 && m.kind == MoveKind::Linear))
        {
            b.include(m.from.xy());
            b.include(m.to.xy());
        }
        b
    }
    pub fn z_range(&self) -> Option<(f64, f64)> {
        let mut it = self.moves.iter().flat_map(|m| [m.from.z, m.to.z]);
        let first = it.next()?;
        Some(it.fold((first, first), |(lo, hi), z| (lo.min(z), hi.max(z))))
    }
}
