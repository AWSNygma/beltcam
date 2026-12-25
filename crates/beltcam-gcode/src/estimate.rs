//! How long a program runs.
//!
//! Two models are returned side by side:
//!
//! - **page**: what GORDIX Studio's G-code Adjuster shows (`Gcodetrans.html:2110-2118`): every
//!   move, rapids included, runs at the modal `F` (F1000 before any F), with no acceleration.
//! - **realistic**: rapids at the machine's rapid speed, feeds capped at the XY limit (F2000)
//!   and the Z limit (500 mm/min), trapezoidal acceleration and junction speeds as GRBL plans
//!   them. The acceleration values are estimates for a belt-driven GORDIX until they are
//!   measured on a real machine.

use beltcam_core::machine::MachineLimits;
use beltcam_core::{Move, MoveKind, Toolpath};
use serde::{Deserialize, Serialize};

use crate::parse::Parsed;

/// Settings of the realistic model.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EstimateOptions {
    /// XY acceleration in mm/s². Not published for the GORDIX; 250 is a conservative guess.
    pub accel_xy: f64,
    /// Z acceleration in mm/s² (guess).
    pub accel_z: f64,
    /// GRBL-style junction deviation in mm, which sets how fast the machine takes corners.
    pub junction_deviation: f64,
    /// Feed (mm/min) assumed for G1 moves when the file never set F. GORDIX Studio uses 1000.
    pub default_feed: f64,
}

impl Default for EstimateOptions {
    fn default() -> Self {
        Self { accel_xy: 250.0, accel_z: 50.0, junction_deviation: 0.02, default_feed: 1000.0 }
    }
}

/// Time and distance for one kind of move.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct KindTime {
    /// Time in seconds.
    pub seconds: f64,
    /// Path length in mm (3D).
    pub distance: f64,
    /// Number of toolpath moves (arc chords counted one by one).
    pub moves: usize,
}

impl KindTime {
    fn add(&mut self, seconds: f64, distance: f64) {
        self.seconds += seconds;
        self.distance += distance;
        self.moves += 1;
    }
}

/// What a move does, for the time breakdown.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MoveClass {
    /// G0.
    Rapid,
    /// Straight G1 with XY travel.
    Cut,
    /// G1 chord of a flattened G2/G3.
    Arc,
    /// Z-only G1 down.
    Plunge,
    /// Z-only G1 up.
    Retract,
}

impl MoveClass {
    /// Classifies a toolpath move.
    pub fn of(m: &Move) -> MoveClass {
        if m.kind == MoveKind::Rapid {
            return MoveClass::Rapid;
        }
        if m.arc {
            return MoveClass::Arc;
        }
        let xy = m.from.xy().distance(m.to.xy());
        if xy < 1e-9 {
            if m.to.z < m.from.z {
                return MoveClass::Plunge;
            }
            if m.to.z > m.from.z {
                return MoveClass::Retract;
            }
        }
        MoveClass::Cut
    }
}

/// Job time split by kind of move.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TimeBreakdown {
    /// Whole job time in seconds.
    pub total_seconds: f64,
    /// G0 moves.
    pub rapid: KindTime,
    /// Straight G1 moves with XY travel.
    pub cut: KindTime,
    /// Flattened G2/G3 arcs.
    pub arc: KindTime,
    /// Z-only moves down.
    pub plunge: KindTime,
    /// Z-only G1 moves up.
    pub retract: KindTime,
}

impl TimeBreakdown {
    fn add(&mut self, class: MoveClass, seconds: f64, distance: f64) {
        self.total_seconds += seconds;
        match class {
            MoveClass::Rapid => self.rapid.add(seconds, distance),
            MoveClass::Cut => self.cut.add(seconds, distance),
            MoveClass::Arc => self.arc.add(seconds, distance),
            MoveClass::Plunge => self.plunge.add(seconds, distance),
            MoveClass::Retract => self.retract.add(seconds, distance),
        }
    }

    /// Whole minutes and rounded seconds, as the Adjuster displays the time (`0 min 27 sec`).
    pub fn minutes_seconds(&self) -> (u64, u64) {
        let t = if self.total_seconds.is_finite() { self.total_seconds.max(0.0) } else { 0.0 };
        ((t / 60.0).floor() as u64, (t % 60.0).round() as u64)
    }
}

/// Both time models.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Estimate {
    /// GORDIX Studio's constant-speed estimate.
    pub page: TimeBreakdown,
    /// Estimate with machine limits and acceleration.
    pub realistic: TimeBreakdown,
}

/// Estimates a toolpath with default [`EstimateOptions`].
///
/// The page model takes the speed of a rapid from the last G1 feed before it; a toolpath does
/// not record an `F` written on a G0 line. Use [`estimate_parsed`] for the exact page number.
pub fn estimate(tp: &Toolpath, limits: &MachineLimits) -> Estimate {
    estimate_with(tp, limits, &EstimateOptions::default())
}

/// Estimates a toolpath with the given acceleration settings.
pub fn estimate_with(tp: &Toolpath, limits: &MachineLimits, opts: &EstimateOptions) -> Estimate {
    let default_feed = positive(opts.default_feed, 1000.0);
    let mut page = TimeBreakdown::default();
    let mut modal = default_feed;
    for m in &tp.moves {
        let f = match (m.kind, m.feed) {
            (MoveKind::Linear, Some(f)) if f > 0.0 => {
                modal = f;
                f
            }
            (MoveKind::Linear, _) => modal,
            (MoveKind::Rapid, _) => modal,
        };
        let d = m.length();
        page.add(MoveClass::of(m), d / (f / 60.0), d);
    }
    Estimate { page, realistic: realistic(tp, limits, opts) }
}

/// Estimates a parsed file. The page model is exactly the Adjuster's: modal F on every move
/// (also F words on G0 lines) and arcs drawn as π/16 chords, 8 to 64 per arc.
pub fn estimate_parsed(parsed: &Parsed, limits: &MachineLimits) -> Estimate {
    let opts = EstimateOptions::default();
    let mut page = TimeBreakdown::default();
    for s in &parsed.segments {
        let f = positive(s.feed.unwrap_or(1000.0), 1000.0);
        let (d, class) = match &s.arc {
            Some(a) => {
                let n = ((a.sweep.abs() / (std::f64::consts::PI / 16.0)).ceil() as usize).clamp(8, 64);
                let a0 = (s.from.y - a.center.y).atan2(s.from.x - a.center.x);
                let r = a.radius;
                let mut prev = s.from;
                let mut d = 0.0;
                for k in 1..=n {
                    let t = k as f64 / n as f64;
                    let ang = a0 + a.sweep * t;
                    let p = beltcam_core::Point3::new(
                        a.center.x + r * ang.cos(),
                        a.center.y + r * ang.sin(),
                        s.from.z + (s.to.z - s.from.z) * t,
                    );
                    d += prev.distance(p);
                    prev = p;
                }
                (d, MoveClass::Arc)
            }
            None => {
                let m = Move {
                    kind: if s.motion == crate::Motion::Rapid { MoveKind::Rapid } else { MoveKind::Linear },
                    from: s.from,
                    to: s.to,
                    feed: s.feed,
                    power: s.power,
                    tool_on: s.tool_on,
                    arc: false,
                    line: s.line,
                };
                (m.length(), MoveClass::of(&m))
            }
        };
        page.add(class, d / (f / 60.0), d);
    }
    Estimate { page, realistic: realistic(&parsed.toolpath, limits, &opts) }
}

fn positive(v: f64, fallback: f64) -> f64 {
    if v.is_finite() && v > 0.0 { v } else { fallback }
}

struct Plan {
    len: f64,
    unit: [f64; 3],
    vmax: f64,
    accel: f64,
    class: MoveClass,
}

fn realistic(tp: &Toolpath, limits: &MachineLimits, opts: &EstimateOptions) -> TimeBreakdown {
    let max_xy = positive(limits.max_feed_xy, 2000.0) / 60.0;
    let max_z = positive(limits.max_feed_z, 500.0) / 60.0;
    let rapid = positive(limits.rapid_feed, 2000.0) / 60.0;
    let acc_xy = positive(opts.accel_xy, 250.0);
    let acc_z = positive(opts.accel_z, 50.0);
    let jd = if opts.junction_deviation.is_finite() { opts.junction_deviation.max(0.0) } else { 0.02 };
    let default_feed = positive(opts.default_feed, 1000.0) / 60.0;

    let mut plans: Vec<Plan> = Vec::with_capacity(tp.moves.len());
    for m in &tp.moves {
        let (dx, dy, dz) = (m.to.x - m.from.x, m.to.y - m.from.y, m.to.z - m.from.z);
        let len = (dx * dx + dy * dy + dz * dz).sqrt();
        if !len.is_finite() || len <= 1e-9 {
            continue;
        }
        let lxy = dx.hypot(dy);
        let mut v = match m.kind {
            MoveKind::Rapid => rapid,
            MoveKind::Linear => m.feed.filter(|f| *f > 0.0 && f.is_finite()).map_or(default_feed, |f| f / 60.0),
        };
        let mut a = f64::INFINITY;
        if lxy > 1e-12 {
            v = v.min(max_xy * len / lxy);
            a = a.min(acc_xy * len / lxy);
        }
        if dz.abs() > 1e-12 {
            v = v.min(max_z * len / dz.abs());
            a = a.min(acc_z * len / dz.abs());
        }
        plans.push(Plan { len, unit: [dx / len, dy / len, dz / len], vmax: v, accel: a, class: MoveClass::of(m) });
    }
    let n = plans.len();
    let mut out = TimeBreakdown::default();
    if n == 0 {
        return out;
    }
    // Junction speed limits (mm/s); junction k is the start of plan k.
    let mut jn = vec![0.0f64; n + 1];
    for k in 1..n {
        let (p, q) = (&plans[k - 1], &plans[k]);
        let cos = -(p.unit[0] * q.unit[0] + p.unit[1] * q.unit[1] + p.unit[2] * q.unit[2]);
        let lim = if cos > 0.999_999 {
            0.0
        } else if cos < -0.999_999 {
            f64::INFINITY
        } else {
            let s = (0.5 * (1.0 - cos)).sqrt();
            (p.accel.min(q.accel) * jd * s / (1.0 - s)).sqrt()
        };
        jn[k] = lim.min(p.vmax).min(q.vmax);
    }
    for k in (0..n).rev() {
        let p = &plans[k];
        jn[k] = jn[k].min((jn[k + 1] * jn[k + 1] + 2.0 * p.accel * p.len).sqrt());
    }
    for k in 0..n {
        let p = &plans[k];
        jn[k + 1] = jn[k + 1].min((jn[k] * jn[k] + 2.0 * p.accel * p.len).sqrt());
    }
    for (k, p) in plans.iter().enumerate() {
        let (v0, v1, vm, a, l) = (jn[k], jn[k + 1], p.vmax, p.accel, p.len);
        let d_acc = (vm * vm - v0 * v0) / (2.0 * a);
        let d_dec = (vm * vm - v1 * v1) / (2.0 * a);
        let t = if d_acc + d_dec <= l {
            (vm - v0) / a + (vm - v1) / a + (l - d_acc - d_dec) / vm
        } else {
            let vp = ((2.0 * a * l + v0 * v0 + v1 * v1) / 2.0).sqrt().max(v0).max(v1);
            (vp - v0) / a + (vp - v1) / a
        };
        out.add(p.class, if t.is_finite() { t.max(0.0) } else { 0.0 }, l);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse;

    #[test]
    fn page_model_matches_hand_calculation() {
        // From the web test suite: square.gcode with Z5 retracts shown as Z3 = 27.4 s.
        let text = "G21\nG90\nG0 Z3\nG0 X0 Y0\nG0 X10 Y10\nG1 Z-1.5 F300\nG1 X60 Y10 F1000\nG1 X60 Y60\nG1 X10 Y60\nG1 X10 Y10\nG1 Z-3 F300\nG1 X60 Y10 F1000\nG1 X60 Y60\nG1 X10 Y60\nG1 X10 Y10\nG0 Z3\nG0 X0 Y0\nM30\n";
        let p = parse(text);
        let e = estimate_parsed(&p, &MachineLimits::default());
        assert!((e.page.total_seconds - 27.4).abs() < 0.05, "{}", e.page.total_seconds);
        assert_eq!(e.page.minutes_seconds(), (0, 27));
        let e2 = estimate(&p.toolpath, &MachineLimits::default());
        assert!((e2.page.total_seconds - e.page.total_seconds).abs() < 1e-9);
        assert_eq!(e.page.cut.moves, 8);
        assert_eq!(e.page.plunge.moves, 2);
        // Realistic: plunges at F300 are under the Z limit, rapids faster, so it differs.
        assert!(e.realistic.total_seconds > 0.0);
        assert!(e.realistic.cut.seconds > 24.0, "acceleration only adds time to the 24 s of cutting");
    }

    #[test]
    fn circle_page_time() {
        // Web test: 3@1000 + 58.31@1000 + 5@200 + 125.6@800 + 5@800 + 58.31@800 = 19.3 s
        let text = "G21\nG90\nG0 Z3\nG0 X50 Y30\nG1 Z-2 F200\nG2 X50 Y30 I-20 J0 F800\nG0 Z3\nG0 X0 Y0\nM2\n";
        let e = estimate_parsed(&parse(text), &MachineLimits::default());
        assert_eq!(e.page.minutes_seconds(), (0, 19));
        assert_eq!(e.page.arc.moves, 1);
    }

    #[test]
    fn realistic_respects_z_limit_and_accel() {
        // 10 mm plunge at F2000 must take at least 10 / (500/60) = 1.2 s.
        let p = parse("G1 Z-10 F2000\n");
        let e = estimate(&p.toolpath, &MachineLimits::default());
        assert!(e.realistic.plunge.seconds >= 1.2 - 1e-9);
        assert!((e.page.plunge.seconds - 0.3).abs() < 1e-9);
        // A long straight line approaches distance / feed.
        let p = parse("G1 X1000 F1200\n");
        let e = estimate(&p.toolpath, &MachineLimits::default());
        assert!(e.realistic.total_seconds > 50.0 && e.realistic.total_seconds < 50.2);
        // Zig-zag with sharp reversals is slower than its straight-line time.
        let mut zz = String::from("G1 F2000\n");
        for i in 0..100 {
            zz += &format!("G1 X{} Y{}\n", (i % 2) * 2, i);
        }
        let e = estimate(&parse(&zz).toolpath, &MachineLimits::default());
        assert!(e.realistic.total_seconds > e.page.total_seconds * 1.2);
        // Empty.
        assert_eq!(estimate(&Toolpath::default(), &MachineLimits::default()), Estimate::default());
    }
}
