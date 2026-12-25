//! The GORDIX machine model: the `table.cfg` file, the working area of a table and the
//! machine's motion limits.
//!
//! A *table* is the quadrilateral formed by the four corner anchor posts. Its sides are named
//! by compass direction as in GORDIX Studio's Table Configurator: S along the bottom (the long
//! X side), N on top, W on the left and E on the right (the short Y sides), and D the diagonal
//! from the top-left to the bottom-right corner. X/Y are per-axis scale corrections.
//!
//! The working area is centred on the table centre (the work origin) and is computed with the
//! same formula as the Table Configurator (`table_conf.html:707-713`).

use serde::{Deserialize, Serialize};

use crate::diag::{Diagnostic, Diagnostics};
use crate::geom::{Bounds, Point};

pub const SIDE_MIN: f64 = 600.0;
pub const SIDE_MAX: f64 = 2600.0;
pub const DIAGONAL_MAX: f64 = 2990.0;
pub const TABLE_COUNT: usize = 5;

/// Motion and tool limits of the GORDIX (published specs and GORDIX Studio's caps).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct MachineLimits {
    /// Highest XY feed GORDIX Studio allows (mm/min).
    pub max_feed_xy: f64,
    /// Highest Z feed (mm/min).
    pub max_feed_z: f64,
    /// Deepest Z below the material top (mm, positive number).
    pub max_depth: f64,
    /// Highest laser `S` value.
    pub laser_s_max: f64,
    /// Rapid speed assumed for time estimates (mm/min).
    pub rapid_feed: f64,
}

impl Default for MachineLimits {
    fn default() -> Self {
        Self { max_feed_xy: 2000.0, max_feed_z: 500.0, max_depth: 30.0, laser_s_max: 255.0, rapid_feed: 2000.0 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Table {
    pub n: f64,
    pub s: f64,
    pub w: f64,
    pub e: f64,
    pub d: f64,
    pub scale_x: f64,
    pub scale_y: f64,
}

impl Table {
    pub const fn new(n: f64, s: f64, w: f64, e: f64, d: f64) -> Self {
        Self { n, s, w, e, d, scale_x: 1.0, scale_y: 1.0 }
    }

    /// GORDIX Studio's five default tables.
    pub const DEFAULTS: [Table; TABLE_COUNT] = [
        Table::new(2560.0, 2560.0, 1460.0, 1460.0, 2947.0),
        Table::new(1340.0, 1340.0, 1460.0, 1460.0, 1982.0),
        Table::new(1320.0, 1320.0, 1440.0, 1440.0, 1953.0),
        Table::new(1320.0, 1320.0, 840.0, 840.0, 1565.0),
        Table::new(720.0, 720.0, 840.0, 840.0, 1106.0),
    ];

    /// Clamps sides to 600..=2600 and the diagonal to at most 2990, as the configurator does.
    pub fn clamped(mut self) -> Table {
        for v in [&mut self.n, &mut self.s, &mut self.w, &mut self.e] {
            *v = v.clamp(SIDE_MIN, SIDE_MAX);
        }
        self.d = self.d.min(DIAGONAL_MAX);
        self
    }

    /// Half-extents of the working area around the table centre, before rounding.
    ///
    /// `x = min(S/2 − 140, 100 + S/2 − (W − 240)/2 · tan 15°)` and the same for y with S and W
    /// swapped.
    pub fn work_half_extents(&self) -> Point {
        let t = 15f64.to_radians().tan();
        let x = (100.0 + self.s / 2.0 - (self.w - 240.0) / 2.0 * t).min(self.s / 2.0 - 140.0);
        let y = (100.0 + self.w / 2.0 - (self.s - 240.0) / 2.0 * t).min(self.w / 2.0 - 140.0);
        Point::new(x, y)
    }

    /// The working area in work coordinates, using the rounded values the configurator shows
    /// (e.g. ±1140 × ±519 mm for table 1).
    pub fn work_area(&self) -> Bounds {
        let h = self.work_half_extents();
        let (x, y) = (h.x.round().max(0.0), h.y.round().max(0.0));
        Bounds { min: Point::new(-x, -y), max: Point::new(x, y) }
    }

    /// Corner anchor positions solved from S, W, N and D with the law of cosines, with the
    /// bottom-left corner at the origin and S along +X. Returns None when the sides cannot form
    /// a quadrilateral. Order: bottom-left, bottom-right, top-right, top-left.
    pub fn corners(&self) -> Option<[Point; 4]> {
        // Triangle BL-BR-TL is fixed by S, W and diagonal D (TL-BR).
        let (s, w, d) = (self.s, self.w, self.d);
        if !(s > 0.0 && w > 0.0 && d > 0.0) || d >= s + w || s >= w + d || w >= s + d {
            return None;
        }
        let cos_bl = (s * s + w * w - d * d) / (2.0 * s * w);
        let bl = Point::ZERO;
        let br = Point::new(s, 0.0);
        let tl = Point::new(w * cos_bl, w * (1.0 - cos_bl * cos_bl).sqrt());
        // TR from TL by N and from BR by E.
        let (n, e) = (self.n, self.e);
        let dist = tl.distance(br);
        if dist >= n + e || n >= dist + e || e >= dist + n {
            return None;
        }
        let a = (n * n - e * e + dist * dist) / (2.0 * dist);
        let h = (n * n - a * a).max(0.0).sqrt();
        let dir = (br - tl).normalized();
        let mid = tl + dir * a;
        let c1 = mid + dir.perp() * h;
        let c2 = mid - dir.perp() * h;
        // TR is the solution on the far side of the TL-BR diagonal from BL.
        let side = |p: Point| (br - tl).cross(p - tl);
        let tr = if side(c1).signum() != side(bl).signum() { c1 } else { c2 };
        Some([bl, br, tr, tl])
    }

    /// Checks the measurements describe a real, roughly rectangular table.
    pub fn validate(&self) -> Diagnostics {
        let mut out = Diagnostics::new();
        for (name, v) in [("N", self.n), ("S", self.s), ("W", self.w), ("E", self.e)] {
            if !(SIDE_MIN..=SIDE_MAX).contains(&v) {
                out.push(
                    Diagnostic::error("table.side_range", format!("Side {name} = {v} mm is outside 600–2600 mm"))
                        .arg("side", name)
                        .arg("value", v),
                );
            }
        }
        if self.d > DIAGONAL_MAX {
            out.push(
                Diagnostic::error("table.diagonal_range", format!("Diagonal D = {} mm is over 2990 mm", self.d))
                    .arg("value", self.d),
            );
        }
        match self.corners() {
            None => out.push(Diagnostic::error(
                "table.impossible",
                "These sides and diagonal cannot form a table. Re-measure the sides and the diagonal.",
            )),
            Some(c) => {
                let ideal = (self.s.powi(2) + self.w.powi(2)).sqrt();
                let off = self.d - ideal;
                if off.abs() > 0.02 * ideal {
                    out.push(
                        Diagnostic::warning(
                            "table.out_of_square",
                            format!(
                                "The diagonal is {:.0} mm {} than a rectangle with these sides would have. Check the measurement.",
                                off.abs(),
                                if off > 0.0 { "longer" } else { "shorter" }
                            ),
                        )
                        .arg("mm", format!("{:.0}", off.abs())),
                    );
                }
                let _ = c;
            }
        }
        for (name, v) in [("X", self.scale_x), ("Y", self.scale_y)] {
            if !(0.9..=1.1).contains(&v) {
                out.push(
                    Diagnostic::warning("table.scale_range", format!("Scale {name} = {v:.4} is far from 1.0000"))
                        .arg("axis", name)
                        .arg("value", format!("{v:.4}")),
                );
            }
        }
        out
    }
}

impl Default for Table {
    fn default() -> Self {
        Table::DEFAULTS[0]
    }
}

/// The five tables stored in `table.cfg`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TableConfig {
    pub tables: [Table; TABLE_COUNT],
}

impl Default for TableConfig {
    fn default() -> Self {
        Self { tables: Table::DEFAULTS }
    }
}

impl TableConfig {
    /// Table by its 1-based number as written in the file.
    pub fn table(&self, number: usize) -> Option<&Table> {
        number.checked_sub(1).and_then(|i| self.tables.get(i))
    }

    /// Parses `table.cfg`, starting from the defaults, like the configurator's upload.
    ///
    /// Accepts any line ending and case (`TABLE1E 1460`, `table1e 1460`). Values are clamped
    /// to the configurator's limits. Lines that do not match, unknown table numbers and
    /// negative values are reported instead of being silently dropped.
    pub fn parse(text: &str) -> (TableConfig, Diagnostics) {
        let mut cfg = TableConfig::default();
        let mut diags = Diagnostics::new();
        let mut matched = 0;
        for (i, raw) in text.lines().enumerate() {
            let line_no = i + 1;
            let line = raw.trim();
            if line.is_empty() {
                continue;
            }
            match parse_line(line) {
                Some((num, key, value)) => {
                    let Some(t) = num.checked_sub(1).and_then(|i| cfg.tables.get_mut(i)) else {
                        diags.push(
                            Diagnostic::warning(
                                "table.cfg.unknown_table",
                                format!("TABLE{num} is not one of tables 1–5; ignored"),
                            )
                            .arg("table", num)
                            .line(line_no),
                        );
                        continue;
                    };
                    matched += 1;
                    let v = match key {
                        'E' | 'S' | 'W' | 'N' => value.clamp(SIDE_MIN, SIDE_MAX),
                        'D' => value.min(DIAGONAL_MAX),
                        _ => value,
                    };
                    if v != value {
                        diags.push(
                            Diagnostic::warning(
                                "table.cfg.clamped",
                                format!("TABLE{num}{key} {value} was limited to {v}"),
                            )
                            .arg("table", num)
                            .arg("key", key)
                            .arg("from", value)
                            .arg("to", v)
                            .line(line_no),
                        );
                    }
                    match key {
                        'E' => t.e = v,
                        'S' => t.s = v,
                        'W' => t.w = v,
                        'N' => t.n = v,
                        'D' => t.d = v,
                        'X' => t.scale_x = v,
                        'Y' => t.scale_y = v,
                        _ => unreachable!(),
                    }
                }
                None => diags.push(
                    Diagnostic::warning(
                        "table.cfg.bad_line",
                        format!("Line {line_no} is not a table setting; ignored: {line}"),
                    )
                    .line(line_no),
                ),
            }
        }
        if matched == 0 {
            diags.push(Diagnostic::error("table.cfg.empty", "No table settings were found in this file"));
        }
        (cfg, diags)
    }

    /// Writes `table.cfg` byte-for-byte as the configurator does (values clamped first).
    pub fn to_cfg(&self) -> String {
        let mut out = String::new();
        for (i, t) in self.tables.iter().enumerate() {
            let t = t.clamped();
            let n = i + 1;
            out += &format!(
                "TABLE{n}E {}\nTABLE{n}S {}\nTABLE{n}W {}\nTABLE{n}N {}\nTABLE{n}D {}\nTABLE{n}X {:.4}\nTABLE{n}Y {:.4}\n\n",
                js_num(t.e),
                js_num(t.s),
                js_num(t.w),
                js_num(t.n),
                js_num(t.d),
                t.scale_x,
                t.scale_y
            );
        }
        out
    }
}

fn parse_line(line: &str) -> Option<(usize, char, f64)> {
    let up = line.to_ascii_uppercase();
    let rest = up.strip_prefix("TABLE")?;
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    let num: usize = digits.parse().ok()?;
    let rest = &rest[digits.len()..];
    let key = rest.chars().next()?;
    if !"ESWNDXY".contains(key) {
        return None;
    }
    let value: f64 = rest[1..].trim().parse().ok()?;
    if !value.is_finite() || value < 0.0 {
        return None;
    }
    Some((num, key, value))
}

/// Number formatting like JavaScript's default `${v}` for the values this file holds.
fn js_num(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 { format!("{}", v as i64) } else { format!("{v}") }
}

/// Checks whether every point of a job stays inside a table's working area.
/// Returns the farthest violation per side so the user sees how much it is over by.
pub fn check_work_area(table: &Table, job: &Bounds) -> Diagnostics {
    let mut out = Diagnostics::new();
    if job.is_empty() {
        return out;
    }
    let area = table.work_area();
    let checks = [
        ("left", area.min.x - job.min.x),
        ("right", job.max.x - area.max.x),
        ("front", area.min.y - job.min.y),
        ("back", job.max.y - area.max.y),
    ];
    for (side, over) in checks {
        if over > 1e-6 {
            out.push(
                Diagnostic::error(
                    "machine.outside_work_area",
                    format!("The job goes {over:.1} mm past the {side} edge of the working area"),
                )
                .arg("side", side)
                .arg("mm", format!("{over:.1}")),
            );
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_table_work_area_matches_configurator() {
        let a = Table::DEFAULTS[0].work_area();
        assert_eq!(a.max, Point::new(1140.0, 519.0));
        assert_eq!(a.min, Point::new(-1140.0, -519.0));
    }

    #[test]
    fn corners_of_rectangle() {
        let t = Table::new(1000.0, 1000.0, 600.0, 600.0, (1000f64.powi(2) + 600f64.powi(2)).sqrt());
        let c = t.corners().unwrap();
        assert!(c[2].approx_eq(Point::new(1000.0, 600.0), 1e-6), "{:?}", c);
        assert!(c[3].approx_eq(Point::new(0.0, 600.0), 1e-6));
        assert!(t.validate().is_empty());
    }

    #[test]
    fn impossible_table() {
        let mut t = Table::DEFAULTS[0];
        t.d = 0.0;
        assert!(t.corners().is_none());
        assert!(t.validate().has_errors());
    }

    #[test]
    fn cfg_roundtrip_default_is_byte_identical() {
        let expected =
            "TABLE1E 1460\nTABLE1S 2560\nTABLE1W 1460\nTABLE1N 2560\nTABLE1D 2947\nTABLE1X 1.0000\nTABLE1Y 1.0000\n\n";
        let out = TableConfig::default().to_cfg();
        assert!(out.starts_with(expected));
        let (back, diags) = TableConfig::parse(&out);
        assert!(diags.is_empty(), "{diags:?}");
        assert_eq!(back, TableConfig::default());
    }

    #[test]
    fn cfg_parse_tolerates_and_reports() {
        let (cfg, diags) = TableConfig::parse("table1s 3000\r\nTABLE9E 900\r\njunk\r\nTABLE2X 1.002\r\n");
        assert_eq!(cfg.tables[0].s, 2600.0);
        assert_eq!(cfg.tables[1].scale_x, 1.002);
        assert_eq!(diags.with_code("table.cfg.clamped").count(), 1);
        assert_eq!(diags.with_code("table.cfg.unknown_table").count(), 1);
        assert_eq!(diags.with_code("table.cfg.bad_line").count(), 1);
        let (_, diags) = TableConfig::parse("");
        assert!(diags.has_errors());
    }

    #[test]
    fn work_area_check() {
        let t = Table::DEFAULTS[0];
        let ok = Bounds { min: Point::new(-100.0, -100.0), max: Point::new(100.0, 100.0) };
        assert!(check_work_area(&t, &ok).is_empty());
        let bad = Bounds { min: Point::new(-1150.0, 0.0), max: Point::new(0.0, 600.0) };
        let d = check_work_area(&t, &bad);
        assert_eq!(d.len(), 2);
        assert!(d.has_errors());
    }
}
