//! The G-code interpreter shared by [`crate::parse`] and [`crate::adjust`]: runs the file line
//! by line with modal state and produces [`Segment`]s in absolute millimetres.

use beltcam_core::{Diagnostic, Diagnostics, Point, Point3, Units};
use std::collections::BTreeMap;

use crate::arc;
use crate::lex::{self, Issue, Lexed};
use crate::parse::{ArcGeom, Motion, Segment};
use crate::sink::Sink;

/// Interpreter output.
pub(crate) struct Interp {
    pub segments: Vec<Segment>,
    pub diagnostics: Diagnostics,
    pub units_seen: Vec<Units>,
    pub codes_seen: BTreeMap<String, usize>,
    pub program_end: Option<usize>,
    pub tool_on_at_end: bool,
    pub line_count: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Plane {
    Xy,
    Zx,
    Yz,
}

struct State {
    /// Tool position in work coordinates (mm).
    pos: Point3,
    /// G92 offset: work = program + offset.
    offset: Point3,
    inch: bool,
    relative: bool,
    ij_absolute: bool,
    plane: Plane,
    motion: Option<Motion>,
    feed: Option<f64>,
    power: f64,
    tool_on: bool,
}

/// Lines split on `\n`, with a trailing `\r` removed. An empty text has no lines, and a
/// final line ending does not start an extra empty line (so "G0\n" is one line, as editors
/// and `wc -l` count it).
pub(crate) fn lines(text: &str) -> impl Iterator<Item = &str> {
    let body = text.strip_suffix('\n').unwrap_or(text);
    let n = if text.is_empty() { 0 } else { usize::MAX };
    body.split('\n').take(n).map(|l| l.strip_suffix('\r').unwrap_or(l))
}

/// Name of a G or M code: `G1`, `G90.1`, `M3`.
pub(crate) fn code_name(letter: u8, code10: i64) -> String {
    if code10 % 10 == 0 {
        format!("{}{}", letter as char, code10 / 10)
    } else {
        format!("{}{}.{}", letter as char, code10 / 10, (code10 % 10).abs())
    }
}

const KNOWN_LETTERS: &[u8] = b"GMXYZIJKRFSPNTHDLQO";

pub(crate) fn interpret(text: &str) -> Interp {
    let mut st = State {
        pos: Point3::default(),
        offset: Point3::default(),
        inch: false,
        relative: false,
        ij_absolute: false,
        plane: Plane::Xy,
        motion: None,
        feed: None,
        power: 0.0,
        tool_on: false,
    };
    let mut sink = Sink::default();
    let mut segments = Vec::new();
    let mut units_seen = Vec::new();
    let mut codes_seen = BTreeMap::new();
    let mut program_end = None;
    let mut lexed = Lexed::default();
    let mut line_count = 0;

    for (idx, raw) in lines(text).enumerate() {
        let ln = idx + 1;
        line_count = ln;
        lex::lex_into(raw, &mut lexed);
        for issue in &lexed.issues {
            match issue {
                Issue::UnclosedComment => sink.report("gcode.unclosed_comment", "", || {
                    Diagnostic::warning(
                        "gcode.unclosed_comment",
                        format!("Line {ln}: a comment opened with ( is not closed; the rest of the line was ignored"),
                    )
                    .line(ln)
                }),
                Issue::BadNumber { letter } => sink.report("gcode.syntax", "number", || {
                    Diagnostic::warning(
                        "gcode.syntax",
                        format!("Line {ln}: {letter} has no valid number after it and was ignored"),
                    )
                    .arg("word", letter)
                    .line(ln)
                }),
                Issue::Stray { ch } => sink.report("gcode.syntax", "stray", || {
                    Diagnostic::warning(
                        "gcode.syntax",
                        format!("Line {ln}: '{ch}' is not part of any G-code word and was ignored"),
                    )
                    .arg("char", ch)
                    .line(ln)
                }),
            }
        }
        if lexed.is_wordless() {
            continue;
        }

        // Gather the line's words.
        let mut g_codes: Vec<i64> = Vec::new();
        let mut m_codes: Vec<i64> = Vec::new();
        let mut val: [Option<f64>; 26] = [None; 26];
        for w in &lexed.words {
            let li = (w.letter - b'A') as usize;
            match w.letter {
                b'G' | b'M' => match w.code10() {
                    Some(c) => {
                        codes_seen.entry(code_name(w.letter, c)).or_insert(ln);
                        if w.letter == b'G' { g_codes.push(c) } else { m_codes.push(c) }
                    }
                    None => {
                        sink.report("gcode.unsupported_command", &format!("{}{}", w.letter as char, w.value), || {
                            Diagnostic::warning(
                                "gcode.unsupported_command",
                                format!(
                                    "Line {ln}: {}{} is not a known command and was ignored",
                                    w.letter as char, w.value
                                ),
                            )
                            .arg("command", format!("{}{}", w.letter as char, w.value))
                            .line(ln)
                        })
                    }
                },
                l if KNOWN_LETTERS.contains(&l) => {
                    if val[li].is_some() {
                        sink.report("gcode.repeated_word", &(l as char).to_string(), || {
                            Diagnostic::warning(
                                "gcode.repeated_word",
                                format!("Line {ln}: {} appears twice; the last value is used", l as char),
                            )
                            .arg("word", l as char)
                            .line(ln)
                        });
                    }
                    val[li] = Some(w.value);
                }
                l => sink.report("gcode.unknown_word", &(l as char).to_string(), || {
                    Diagnostic::warning(
                        "gcode.unknown_word",
                        format!(
                            "Line {ln}: the word {}{} is not used by the GORDIX and was ignored",
                            l as char,
                            crate::fmt::js_num(w.value)
                        ),
                    )
                    .arg("word", l as char)
                    .line(ln)
                }),
            }
        }
        let get = |c: u8| val[(c - b'A') as usize];

        // Modal settings that apply to the whole line come first (GRBL order of execution).
        for &c in &g_codes {
            match c {
                200 => {
                    st.inch = true;
                    if !units_seen.contains(&Units::Inch) {
                        units_seen.push(Units::Inch);
                    }
                }
                210 => {
                    st.inch = false;
                    if !units_seen.contains(&Units::Millimetre) {
                        units_seen.push(Units::Millimetre);
                    }
                }
                900 => st.relative = false,
                910 => st.relative = true,
                901 => st.ij_absolute = true,
                911 => st.ij_absolute = false,
                170 => st.plane = Plane::Xy,
                180 => st.plane = Plane::Zx,
                190 => st.plane = Plane::Yz,
                _ => {}
            }
        }
        let u = if st.inch { 25.4 } else { 1.0 };
        if let Some(f) = get(b'F') {
            st.feed = Some(f * u);
        }
        if let Some(s) = get(b'S') {
            st.power = s;
        }
        for &c in &m_codes {
            match c {
                30 | 40 => st.tool_on = true,
                50 => st.tool_on = false,
                0 | 10 | 70 | 80 | 90 => {}
                20 | 300 => {
                    if program_end.is_none() {
                        program_end = Some(ln);
                    }
                }
                60 => sink.report("gcode.tool_change", "", || {
                    Diagnostic::info(
                        "gcode.tool_change",
                        format!("Line {ln}: M6 tool change; the GORDIX has no tool changer, so change the bit by hand"),
                    )
                    .line(ln)
                }),
                c => {
                    let name = code_name(b'M', c);
                    sink.report("gcode.unsupported_command", &name, || unsupported(&name, ln))
                }
            }
        }

        // Non-motion G codes and motion mode.
        let mut axes_consumed = false;
        let mut motion_words = 0;
        for &c in &g_codes {
            match c {
                0 => set_motion(&mut st, Motion::Rapid, &mut motion_words),
                10 => set_motion(&mut st, Motion::Linear, &mut motion_words),
                20 => set_motion(&mut st, Motion::ArcCw, &mut motion_words),
                30 => set_motion(&mut st, Motion::ArcCcw, &mut motion_words),
                800 => st.motion = None,
                200 | 210 | 900 | 910 | 901 | 911 | 170 | 180 | 190 | 400 | 490 | 540 | 610 | 640 | 940 => {}
                40 => {} // dwell: no motion
                920 => {
                    axes_consumed = true;
                    for (i, a) in b"XYZ".iter().copied().enumerate() {
                        if let Some(v) = get(a) {
                            let p = v * u;
                            match i {
                                0 => st.offset.x = st.pos.x - p,
                                1 => st.offset.y = st.pos.y - p,
                                _ => st.offset.z = st.pos.z - p,
                            }
                        }
                    }
                    sink.report("gcode.g92_offset", "", || {
                        Diagnostic::info(
                            "gcode.g92_offset",
                            format!("Line {ln}: G92 shifts the coordinates of the rest of the program"),
                        )
                        .line(ln)
                    });
                }
                921 => st.offset = Point3::default(),
                280 | 300 => {
                    axes_consumed = true;
                    let name = code_name(b'G', c);
                    sink.report("gcode.unsupported_command", &name, || {
                        Diagnostic::warning(
                            "gcode.unsupported_command",
                            format!("Line {ln}: {name} moves to a stored machine position that beltcam cannot know; it is not shown or checked"),
                        )
                        .arg("command", &name)
                        .line(ln)
                    });
                }
                c => {
                    let name = code_name(b'G', c);
                    sink.report("gcode.unsupported_command", &name, || unsupported(&name, ln))
                }
            }
        }
        if motion_words > 1 {
            sink.report("gcode.modal_conflict", "", || {
                Diagnostic::warning(
                    "gcode.modal_conflict",
                    format!("Line {ln}: more than one of G0/G1/G2/G3 on one line; the last one is used"),
                )
                .line(ln)
            });
        }

        let has_xyz = get(b'X').is_some() || get(b'Y').is_some() || get(b'Z').is_some();
        let has_arc_words = get(b'I').is_some() || get(b'J').is_some() || get(b'R').is_some();
        let wants_move = has_xyz || (st.motion.is_some_and(|m| m.is_arc()) && has_arc_words);
        if !axes_consumed && wants_move {
            match st.motion {
                None => sink.report("gcode.no_motion_mode", "", || {
                    Diagnostic::warning(
                        "gcode.no_motion_mode",
                        format!(
                            "Line {ln}: coordinates without G0/G1/G2/G3 before them; the line was not read as a move"
                        ),
                    )
                    .line(ln)
                }),
                Some(motion) => {
                    let target = |cur: f64, off: f64, w: Option<f64>| match w {
                        Some(v) if st.relative => cur + v * u,
                        Some(v) => v * u + off,
                        None => cur,
                    };
                    let from = st.pos;
                    let to = Point3::new(
                        target(from.x, st.offset.x, get(b'X')),
                        target(from.y, st.offset.y, get(b'Y')),
                        target(from.z, st.offset.z, get(b'Z')),
                    );
                    let mut seg = Segment {
                        motion,
                        from,
                        to,
                        feed: st.feed,
                        power: st.power,
                        tool_on: st.tool_on,
                        arc: None,
                        has_xy: get(b'X').is_some() || get(b'Y').is_some(),
                        has_z: get(b'Z').is_some(),
                        s_word: get(b'S'),
                        line: ln,
                    };
                    if motion.is_arc() {
                        arc_geometry(&mut seg, &st, u, [get(b'I'), get(b'J'), get(b'R')], &mut sink);
                    }
                    if to.x.is_finite() && to.y.is_finite() && to.z.is_finite() {
                        st.pos = to;
                        segments.push(seg);
                    }
                }
            }
        }
    }

    Interp {
        segments,
        diagnostics: sink.finish(),
        units_seen,
        codes_seen,
        program_end,
        tool_on_at_end: st.tool_on,
        line_count,
    }
}

fn set_motion(st: &mut State, m: Motion, count: &mut usize) {
    st.motion = Some(m);
    *count += 1;
}

fn unsupported(name: &str, ln: usize) -> Diagnostic {
    Diagnostic::warning(
        "gcode.unsupported_command",
        format!(
            "Line {ln}: {name} is not a command GORDIX Studio uses; beltcam ignores it and the machine may reject it"
        ),
    )
    .arg("command", name)
    .line(ln)
}

/// Fills in `seg.arc` for a G2/G3, or turns the segment into a straight G1 with an error when
/// the arc cannot be drawn.
fn arc_geometry(seg: &mut Segment, st: &State, u: f64, [i, j, r]: [Option<f64>; 3], sink: &mut Sink) {
    let ln = seg.line;
    let clockwise = seg.motion == Motion::ArcCw;
    let invalid = |seg: &mut Segment, sink: &mut Sink, why: &str| {
        seg.motion = Motion::Linear;
        let at = seg.to.xy();
        sink.report("gcode.arc_invalid", why, || {
            Diagnostic::error("gcode.arc_invalid", format!("Line {ln}: {why}; it is read as a straight line"))
                .line(ln)
                .at(at)
        });
    };
    if st.plane != Plane::Xy {
        seg.motion = Motion::Linear;
        sink.report("gcode.arc_plane_unsupported", "", || {
            Diagnostic::warning(
                "gcode.arc_plane_unsupported",
                format!("Line {ln}: arcs in the XZ/YZ plane (G18/G19) are not supported; read as straight lines"),
            )
            .line(ln)
        });
        return;
    }
    let from = seg.from.xy();
    let to = seg.to.xy();
    let r_word = r.map(|v| v * u);
    let center = if i.is_some() || j.is_some() {
        let c = if st.ij_absolute {
            Point::new(i.map_or(from.x, |v| v * u + st.offset.x), j.map_or(from.y, |v| v * u + st.offset.y))
        } else {
            Point::new(from.x + i.unwrap_or(0.0) * u, from.y + j.unwrap_or(0.0) * u)
        };
        if from.distance(c) < 1e-9 {
            return invalid(seg, sink, "the arc centre is on its start point");
        }
        (c, true)
    } else if let Some(rv) = r_word {
        match arc::center_from_radius(from, to, rv, clockwise) {
            None if from.approx_eq(to, 1e-9) => {
                return invalid(seg, sink, "an R arc cannot end where it starts (use I/J for a full circle)");
            }
            None => return invalid(seg, sink, "the arc radius R is zero"),
            Some((c, enlarged)) => {
                let half = from.distance(to) / 2.0;
                if enlarged && half - rv.abs() > 0.01 {
                    sink.report("gcode.arc_radius_too_small", "", || {
                        Diagnostic::warning(
                            "gcode.arc_radius_too_small",
                            format!(
                                "Line {ln}: radius R{} is shorter than half the distance between the arc ends ({}); drawn as a half circle",
                                crate::fmt::format_num(rv, 4),
                                crate::fmt::format_num(half, 4)
                            ),
                        )
                        .line(ln)
                    });
                }
                (c, false)
            }
        }
    } else {
        return invalid(seg, sink, "the arc has no I, J or R");
    };
    let (c, from_ij) = center;
    seg.arc = Some(ArcGeom {
        center: c,
        clockwise,
        sweep: arc::sweep(c, from, to, clockwise),
        radius: from.distance(c),
        end_radius: to.distance(c),
        r_word,
        from_ij,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modal_relative_inch_and_g92() {
        let it = interpret("G21 G90\nG0 X10 Y10\nG91\nG1 X5 F100\nY5\nG90 G20\nG1 X1\nG21\nG92 X0 Y0\nG1 X1 Y1\n");
        let ends: Vec<(f64, f64)> = it.segments.iter().map(|s| (s.to.x, s.to.y)).collect();
        assert_eq!(ends, vec![(10.0, 10.0), (15.0, 10.0), (15.0, 15.0), (25.4, 15.0), (26.4, 16.0)]);
        assert_eq!(it.segments[1].feed, Some(100.0));
        assert_eq!(it.units_seen, vec![Units::Millimetre, Units::Inch]);
        assert!(it.codes_seen.contains_key("G91"));
    }

    #[test]
    fn arcs() {
        let it = interpret("G0 X50 Y30\nG2 X50 Y30 I-20 J0 F800\nG0 X10 Y0\nG3 X-10 Y0 R10\n");
        let a = it.segments[1].arc.unwrap();
        assert_eq!(a.center, Point::new(30.0, 30.0));
        assert!((a.sweep + std::f64::consts::TAU).abs() < 1e-12);
        let b = it.segments[3].arc.unwrap();
        assert!(b.center.approx_eq(Point::ZERO, 1e-9));
        assert!(b.sweep > 0.0);
        // Absolute I/J.
        let it = interpret("G90.1\nG0 X10 Y0\nG3 X0 Y10 I0 J0\n");
        assert!(it.segments[1].arc.unwrap().center.approx_eq(Point::ZERO, 1e-12));
        // Bad arcs become lines with errors.
        let it = interpret("G0 X1\nG2 X1 Y0 R5\nG2 X3\n");
        assert!(it.segments[1].arc.is_none());
        assert_eq!(it.segments[1].motion, Motion::Linear);
        assert_eq!(it.diagnostics.with_code("gcode.arc_invalid").count(), 2);
    }

    #[test]
    fn diagnostics_are_folded() {
        let text = "G1 X1 E5\n".repeat(1000);
        let it = interpret(&text);
        assert_eq!(it.diagnostics.with_code("gcode.unknown_word").count(), 1);
        let d = it.diagnostics.with_code("gcode.unknown_word").next().unwrap();
        assert!(d.args.iter().any(|(k, v)| k == "count" && v == "1000"));
        let it = interpret("G1 X1 G5 M99\nX5 Y\n");
        assert_eq!(it.diagnostics.with_code("gcode.unsupported_command").count(), 2);
    }

    #[test]
    fn coordinates_without_motion_mode_are_reported() {
        let it = interpret("X10 Y10\n");
        assert!(it.segments.is_empty());
        assert_eq!(it.diagnostics.with_code("gcode.no_motion_mode").count(), 1);
    }

    #[test]
    fn tool_state_and_end() {
        let it = interpret("M3 S200\nG1 X1 F100\nM5\nG1 X2 S100 M3\nM30\n");
        assert!(it.segments[0].tool_on);
        assert_eq!(it.segments[0].power, 200.0);
        assert!(it.segments[1].tool_on);
        assert_eq!(it.segments[1].s_word, Some(100.0));
        assert!(it.tool_on_at_end);
        assert_eq!(it.program_end, Some(5));
    }
}
