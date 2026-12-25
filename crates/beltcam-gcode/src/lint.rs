//! Checks a parsed program against the machine before it goes on the SD card.
//!
//! [`lint`] returns the parser's own diagnostics (unknown words, bad arcs, ...) followed by
//! these checks, each with a stable code:
//!
//! | Code | Severity | Problem |
//! |---|---|---|
//! | `machine.outside_work_area` | error | a move leaves the table's working area (tool radius counted for cuts) |
//! | `gcode.feed_too_high` | warning | G1/G2/G3 feed above the XY limit (F2000) |
//! | `gcode.plunge_at_xy_feed` | warning | the tool goes down into the material faster than the Z limit (500 mm/min) |
//! | `gcode.too_deep` | error | Z below the machine's 30 mm cutting depth |
//! | `gcode.below_material` | warning | Z below the bottom of the material |
//! | `gcode.power_too_high` | error | laser power S above 255 (e.g. a LightBurn file with S1000) |
//! | `gcode.laser_left_on` | warning | M3/M4 still on at the end (missing M05) |
//! | `gcode.relative_mode` | warning | G91 relative moves |
//! | `gcode.inch_units` | warning | G20 inch units |
//! | `gcode.arc_radius_mismatch` | error | an arc's end is not on its circle, or R does not match I/J |
//! | `gcode.rapid_into_material` | error | G0 below Z0 |
//! | `gcode.missing_feed` | error | G1/G2/G3 before any F |
//! | `gcode.arcs_untested` | info | G2/G3 used; arc support of the firmware is not confirmed |
//! | `gcode.dynamic_power_untested` | info | M4 used; not confirmed on the firmware |
//! | `gcode.empty` | warning | the file has no moves |

use beltcam_core::machine::{MachineLimits, Table, check_work_area};
use beltcam_core::{Diagnostic, Diagnostics, MoveKind};
use serde::{Deserialize, Serialize};

use crate::fmt::{format_num, js_num};
use crate::parse::Parsed;
use crate::sink::Sink;

/// What the program is checked against.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LintContext {
    /// Table whose working area every move must stay inside. None skips the check.
    pub table: Option<Table>,
    /// Tool diameter in mm; cutting moves must keep the whole tool inside the working area.
    /// GORDIX Studio's default router bit is 6.35 mm; use 0 for laser and pen.
    pub tool_diameter: f64,
    /// Material thickness in mm, if known.
    pub material_thickness: Option<f64>,
    /// Feed, depth and power limits of the machine.
    pub limits: MachineLimits,
}

impl Default for LintContext {
    fn default() -> Self {
        Self {
            table: Some(Table::default()),
            tool_diameter: 6.35,
            material_thickness: None,
            limits: MachineLimits::default(),
        }
    }
}

/// Runs every check. See the [module documentation](self) for the list.
pub fn lint(parsed: &Parsed, ctx: &LintContext) -> Diagnostics {
    let mut out = parsed.diagnostics.clone();
    let mut sink = Sink::default();
    let tp = &parsed.toolpath;
    let lim = &ctx.limits;

    if tp.moves.is_empty() {
        out.push(Diagnostic::warning("gcode.empty", "The file has no moves"));
        return out;
    }

    // Working area.
    if let Some(table) = &ctx.table {
        let r = if ctx.tool_diameter.is_finite() { ctx.tool_diameter.max(0.0) / 2.0 } else { 0.0 };
        let bounds = tp.xy_bounds().union(tp.work_bounds().expanded(r));
        let area = table.work_area();
        for mut d in check_work_area(table, &bounds) {
            let side = d.args.iter().find(|(k, _)| k == "side").map(|(_, v)| v.clone()).unwrap_or_default();
            let first = tp.moves.iter().find(|m| {
                let rr =
                    if m.is_cutting() || (m.tool_on && m.power > 0.0 && m.kind == MoveKind::Linear) { r } else { 0.0 };
                [m.from, m.to].iter().any(|p| match side.as_str() {
                    "left" => p.x - rr < area.min.x - 1e-6,
                    "right" => p.x + rr > area.max.x + 1e-6,
                    "front" => p.y - rr < area.min.y - 1e-6,
                    _ => p.y + rr > area.max.y + 1e-6,
                })
            });
            if let Some(m) = first {
                d = d.line(m.line).at(m.to.xy());
            }
            out.push(d);
        }
    }

    // Per-move checks.
    let mut min_z = f64::INFINITY;
    let mut min_z_line = 0;
    for m in &tp.moves {
        for z in [m.from.z, m.to.z] {
            if z < min_z {
                min_z = z;
                min_z_line = m.line;
            }
        }
        let ln = m.line;
        match m.kind {
            MoveKind::Rapid => {
                let moves_xy = m.from.xy().distance(m.to.xy()) > 1e-6;
                if m.to.z < -1e-6 || (m.from.z < -1e-6 && moves_xy) {
                    sink.report("gcode.rapid_into_material", "", || {
                        Diagnostic::error(
                            "gcode.rapid_into_material",
                            format!(
                                "Line {ln}: G0 rapid move below the material top (Z{})",
                                format_num(m.to.z.min(m.from.z), 3)
                            ),
                        )
                        .line(ln)
                        .at(m.to.xy())
                    });
                }
            }
            MoveKind::Linear => match m.feed {
                None => sink.report("gcode.missing_feed", "", || {
                    Diagnostic::error("gcode.missing_feed", format!("Line {ln}: G1 move before any feed (F) was set"))
                        .line(ln)
                }),
                Some(f) if f.is_nan() || f <= 0.0 => sink.report("gcode.missing_feed", "", || {
                    Diagnostic::error(
                        "gcode.missing_feed",
                        format!("Line {ln}: feed F{} cannot move the tool", js_num(f)),
                    )
                    .line(ln)
                }),
                Some(f) => {
                    if f > lim.max_feed_xy + 1e-9 {
                        sink.report("gcode.feed_too_high", "", || {
                            Diagnostic::warning(
                                "gcode.feed_too_high",
                                format!(
                                    "Line {ln}: feed F{} is above the GORDIX's maximum of F{}",
                                    js_num(f),
                                    js_num(lim.max_feed_xy)
                                ),
                            )
                            .arg("feed", js_num(f))
                            .arg("max", js_num(lim.max_feed_xy))
                            .line(ln)
                        });
                    }
                    let dz = m.from.z - m.to.z;
                    let len = m.length();
                    if dz > 1e-9 && m.to.z < 0.0 && len > 0.0 {
                        let z_speed = f * dz / len;
                        if z_speed > lim.max_feed_z + 1e-6 {
                            sink.report("gcode.plunge_at_xy_feed", "", || {
                                    Diagnostic::warning(
                                        "gcode.plunge_at_xy_feed",
                                        format!(
                                            "Line {ln}: the tool goes down into the material at {} mm/min, faster than the Z axis limit of {} mm/min (often the XY feed used for a plunge)",
                                            format_num(z_speed, 0),
                                            js_num(lim.max_feed_z)
                                        ),
                                    )
                                    .arg("feed", format_num(z_speed, 0))
                                    .arg("max", js_num(lim.max_feed_z))
                                    .line(ln)
                                    .at(m.to.xy())
                                });
                        }
                    }
                }
            },
        }
    }

    if min_z < -lim.max_depth - 1e-9 {
        out.push(
            Diagnostic::error(
                "gcode.too_deep",
                format!(
                    "Line {min_z_line}: Z{} is deeper than the GORDIX's {} mm maximum cutting depth",
                    format_num(min_z, 3),
                    js_num(lim.max_depth)
                ),
            )
            .arg("z", format_num(min_z, 3))
            .arg("max", js_num(lim.max_depth))
            .line(min_z_line),
        );
    }
    if let Some(t) = ctx.material_thickness.filter(|t| t.is_finite() && *t > 0.0)
        && min_z < -t - 1e-9
    {
        let over = -t - min_z;
        out.push(
            Diagnostic::warning(
                "gcode.below_material",
                format!(
                    "Line {min_z_line}: Z{} goes {} mm below the bottom of the {} mm material, into the table",
                    format_num(min_z, 3),
                    format_num(over, 2),
                    js_num(t)
                ),
            )
            .arg("z", format_num(min_z, 3))
            .arg("mm", format_num(over, 2))
            .arg("thickness", js_num(t))
            .line(min_z_line),
        );
    }

    // Program-level checks.
    if let Some(s) = parsed
        .segments
        .iter()
        .find(|s| s.power > lim.laser_s_max + 1e-9 || s.s_word.is_some_and(|v| v > lim.laser_s_max + 1e-9))
    {
        let max = parsed.segments.iter().map(|s| s.power.max(s.s_word.unwrap_or(0.0))).fold(0.0, f64::max);
        out.push(
            Diagnostic::error(
                "gcode.power_too_high",
                format!(
                    "Line {}: laser power S{} is above the GORDIX's S{} maximum (files made for S0-1000, e.g. from LightBurn, must be rescaled)",
                    s.line,
                    js_num(max),
                    js_num(lim.laser_s_max)
                ),
            )
            .arg("power", js_num(max))
            .arg("max", js_num(lim.laser_s_max))
            .line(s.line),
        );
    }
    if parsed.tool_on_at_end {
        let on = parsed.first_use("M3").or(parsed.first_use("M4"));
        let mut d = Diagnostic::warning(
            "gcode.laser_left_on",
            "The laser/spindle is still on (M03) at the end of the program; add M05 at the end",
        );
        if let Some(l) = on {
            d = d.line(l);
        }
        out.push(d);
    }
    if let Some(l) = parsed.first_use("G91") {
        out.push(
            Diagnostic::warning(
                "gcode.relative_mode",
                format!("Line {l}: G91 relative moves. GORDIX Studio's apps do not handle them; adjust the file with beltcam to convert them to absolute"),
            )
            .line(l),
        );
    }
    if let Some(l) = parsed.first_use("G20") {
        out.push(
            Diagnostic::warning(
                "gcode.inch_units",
                format!("Line {l}: G20 inch units. GORDIX Studio works in millimetres; adjust the file with beltcam to convert it to G21"),
            )
            .line(l),
        );
    }
    let mut arcs = false;
    for s in &parsed.segments {
        let Some(a) = &s.arc else { continue };
        arcs = true;
        let ln = s.line;
        let tol = |r: f64| (0.001 * r).max(0.005);
        let delta = (a.radius - a.end_radius).abs();
        if delta > 0.5 || (delta > tol(a.radius)) {
            sink.report("gcode.arc_radius_mismatch", "", || {
                Diagnostic::error(
                    "gcode.arc_radius_mismatch",
                    format!(
                        "Line {ln}: the arc ends {} mm off its circle (start radius {}, end radius {})",
                        format_num(delta, 4),
                        format_num(a.radius, 4),
                        format_num(a.end_radius, 4)
                    ),
                )
                .arg("mm", format_num(delta, 4))
                .line(ln)
                .at(s.to.xy())
            });
        } else if let (true, Some(r)) = (a.from_ij, a.r_word)
            && (r.abs() - a.radius).abs() > tol(a.radius)
        {
            sink.report("gcode.arc_radius_mismatch", "", || {
                Diagnostic::error(
                    "gcode.arc_radius_mismatch",
                    format!(
                        "Line {ln}: R{} does not match the radius {} given by I/J",
                        format_num(r, 4),
                        format_num(a.radius, 4)
                    ),
                )
                .line(ln)
                .at(s.to.xy())
            });
        }
    }
    if arcs {
        let l = parsed.first_use("G2").or(parsed.first_use("G3"));
        let mut d = Diagnostic::info(
            "gcode.arcs_untested",
            "The file uses G2/G3 arcs. GORDIX Studio's Adjuster keeps arcs, but the firmware's arc support is not confirmed",
        );
        if let Some(l) = l {
            d = d.line(l);
        }
        out.push(d);
    }
    if let Some(l) = parsed.first_use("M4") {
        out.push(
            Diagnostic::info(
                "gcode.dynamic_power_untested",
                format!("Line {l}: M4 (dynamic laser power) is not used by GORDIX Studio and is not confirmed on the firmware"),
            )
            .line(l),
        );
    }
    out.extend(sink.finish());
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse;

    fn codes(text: &str, ctx: &LintContext) -> Vec<String> {
        lint(&parse(text), ctx).iter().map(|d| d.code.clone()).collect()
    }

    #[test]
    fn clean_file_has_no_findings() {
        let t = "G21\nG90\nG0 Z2\nG0 X10 Y10\nG1 Z-1 F300\nG1 X60 F1000\nG0 Z2\nG0 X0 Y0\n";
        assert!(codes(t, &LintContext::default()).is_empty(), "{:?}", codes(t, &LintContext::default()));
    }

    #[test]
    fn each_check_fires() {
        let ctx = LintContext { material_thickness: Some(18.0), ..Default::default() };
        let t = "G20\nG91\nG90\nM3 S1000\nG1 X1 F3000\nG0 Z-1\nG1 Z-40 F1500\nG2 X2 Y0 I0.3 J0 F100\nG4 P1\nG1 X1 E5\n";
        let c = codes(t, &ctx);
        for code in [
            "gcode.unknown_word",
            "gcode.feed_too_high",
            "gcode.plunge_at_xy_feed",
            "gcode.too_deep",
            "gcode.below_material",
            "gcode.power_too_high",
            "gcode.laser_left_on",
            "gcode.relative_mode",
            "gcode.inch_units",
            "gcode.arc_radius_mismatch",
            "gcode.rapid_into_material",
            "gcode.arcs_untested",
        ] {
            assert!(c.iter().any(|x| x == code), "{code} missing from {c:?}");
        }
        assert!(codes("G1 X1\n", &LintContext::default()).contains(&"gcode.missing_feed".to_string()));
        assert!(
            codes("M4 S10\nG1 X1 F100\nM5\n", &LintContext::default())
                .contains(&"gcode.dynamic_power_untested".to_string())
        );
        assert_eq!(codes("; nothing\n", &LintContext::default()), vec!["gcode.empty"]);
        let c = codes("G0 X0 Y0\nG2 X10 Y0 I5 J0 R6 F100\n", &LintContext::default());
        assert!(c.contains(&"gcode.arc_radius_mismatch".to_string()), "{c:?}");
    }

    #[test]
    fn work_area_counts_tool_radius_and_reports_line() {
        // Table 1 is ±1140 × ±519. A cut at X1138 with a 6.35 mm bit pokes 1.175 mm out.
        let t = "G0 X0 Y0\nG0 X1138 Y0\nG1 Z-1 F300\nG1 Y10 F1000\nG0 Z2\n";
        let d = lint(&parse(t), &LintContext::default());
        let w: Vec<_> = d.with_code("machine.outside_work_area").collect();
        assert_eq!(w.len(), 1);
        assert_eq!(w[0].line, Some(3));
        assert!(lint(&parse(t), &LintContext { tool_diameter: 0.0, ..Default::default() }).is_empty());
        // Rapids count without radius.
        let t = "G0 X0 Y-600\n";
        assert_eq!(lint(&parse(t), &LintContext::default()).with_code("machine.outside_work_area").count(), 1);
        assert!(lint(&parse(t), &LintContext { table: None, ..Default::default() }).is_empty());
    }
}
