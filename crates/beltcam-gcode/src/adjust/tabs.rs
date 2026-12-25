//! Automatic tabs, ported from the G-code Adjuster (`Gcodetrans.html:1345-1730`).
//!
//! Tabs are spread evenly along each contour at its final depth: ≤ 200 mm gets 2, ≤ 600 mm 3,
//! longer 4. Each tab is moved up to 40 mm (at most 30 % of the spacing) to stay clear of
//! corners and of ramps on other layers. Every layer below the tab top keeps the tab. Lines
//! and arcs can both carry tabs.

use beltcam_core::{Diagnostic, Point, Point3};

use super::{ASeg, Kind};
use crate::fmt::{js_num, js_to_fixed};

/// A line or arc in XY, the shape tabs are measured along.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Geom {
    arc: bool,
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
    len: f64,
    ux: f64,
    uy: f64,
    cx: f64,
    cy: f64,
    r: f64,
    a0: f64,
    dir: f64,
}

/// `segGeom` (`Gcodetrans.html:1385-1410`).
pub(crate) fn seg_geom(seg: &ASeg) -> Option<Geom> {
    let (x0, y0, x1, y1) = (seg.from.x, seg.from.y, seg.to.x, seg.to.y);
    let blank =
        Geom { arc: false, x0, y0, x1, y1, len: 0.0, ux: 0.0, uy: 0.0, cx: 0.0, cy: 0.0, r: 0.0, a0: 0.0, dir: 1.0 };
    match seg.kind {
        Kind::G1 => {
            let len = (x1 - x0).hypot(y1 - y0);
            if len < 1e-4 {
                return None;
            }
            Some(Geom { len, ux: (x1 - x0) / len, uy: (y1 - y0) / len, ..blank })
        }
        Kind::G2 | Kind::G3 => {
            let cw = seg.kind == Kind::G2;
            let c = seg.center?;
            let (cx, cy) = (c.x, c.y);
            let r = (x0 - cx).hypot(y0 - cy);
            if r < 1e-4 {
                return None;
            }
            let a0 = (y0 - cy).atan2(x0 - cx);
            let a1 = (y1 - cy).atan2(x1 - cx);
            let mut diff = a1 - a0;
            if cw {
                if diff >= 0.0 {
                    diff -= 2.0 * std::f64::consts::PI;
                }
            } else if diff <= 0.0 {
                diff += 2.0 * std::f64::consts::PI;
            }
            Some(Geom { arc: true, cx, cy, r, a0, dir: if cw { -1.0 } else { 1.0 }, len: diff.abs() * r, ..blank })
        }
        Kind::G0 => None,
    }
}

/// Length of a geometry in XY (mm).
pub(crate) fn geom_len(g: &Geom) -> f64 {
    g.len
}

fn point_at(g: &Geom, t: f64) -> Point {
    if t <= 1e-9 {
        return Point::new(g.x0, g.y0);
    }
    if t >= g.len - 1e-9 {
        return Point::new(g.x1, g.y1);
    }
    if !g.arc {
        return Point::new(g.x0 + g.ux * t, g.y0 + g.uy * t);
    }
    let a = g.a0 + g.dir * t / g.r;
    Point::new(g.cx + g.r * a.cos(), g.cy + g.r * a.sin())
}

fn tangent(g: &Geom, t: f64) -> Point {
    if !g.arc {
        return Point::new(g.ux, g.uy);
    }
    let a = g.a0 + g.dir * t / g.r;
    Point::new(-g.dir * a.sin(), g.dir * a.cos())
}

/// A piece `t0..t1` (arc length) of geometry `g` covered by a tab.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Piece {
    g: Geom,
    t0: f64,
    t1: f64,
}

/// `geomOverlap`: where a tab piece lies on another geometry (in that geometry's arc length).
fn overlap(pc: &Piece, g2: &Geom) -> Vec<(f64, f64)> {
    let g1 = &pc.g;
    let mut out = Vec::new();
    const TOL: f64 = 0.005;
    if !g1.arc && !g2.arc {
        let p0 = point_at(g1, pc.t0);
        let p1 = point_at(g1, pc.t1);
        let d0 = (p0.x - g2.x0) * g2.uy - (p0.y - g2.y0) * g2.ux;
        let d1 = (p1.x - g2.x0) * g2.uy - (p1.y - g2.y0) * g2.ux;
        if d0.abs() > TOL || d1.abs() > TOL {
            return out;
        }
        let mut ta = (p0.x - g2.x0) * g2.ux + (p0.y - g2.y0) * g2.uy;
        let mut tb = (p1.x - g2.x0) * g2.ux + (p1.y - g2.y0) * g2.uy;
        if ta > tb {
            std::mem::swap(&mut ta, &mut tb);
        }
        let lo = ta.max(0.0);
        let hi = g2.len.min(tb);
        if hi - lo > 1e-4 {
            out.push((lo, hi));
        }
        return out;
    }
    if g1.arc && g2.arc {
        if (g1.cx - g2.cx).hypot(g1.cy - g2.cy) > 0.01 || (g1.r - g2.r).abs() > 0.01 {
            return out;
        }
        let two = 2.0 * std::f64::consts::PI;
        let w = (pc.t1 - pc.t0) / g1.r;
        let th0 = g1.a0 + g1.dir * pc.t0 / g1.r;
        let th1 = g1.a0 + g1.dir * pc.t1 / g1.r;
        let prog = |th: f64| {
            let v = g2.dir * (th - g2.a0);
            ((v % two) + two) % two
        };
        let base = if g1.dir == g2.dir { prog(th0) } else { prog(th1) };
        let sweep2 = g2.len / g2.r;
        for b in [base - two, base] {
            let lo = b.max(0.0);
            let hi = sweep2.min(b + w);
            if (hi - lo) * g2.r > 1e-4 {
                out.push((lo * g2.r, hi * g2.r));
            }
        }
    }
    out
}

/// One planned tab.
#[derive(Clone, Debug)]
pub(crate) struct Tab {
    s0: f64,
    s1: f64,
    center: Point,
    pieces: Vec<Piece>,
}

#[derive(Clone, Debug, PartialEq)]
enum Warn {
    Short,
    Reduced { n0: usize, n: usize },
    Gap { gap: String, min: String },
    Near { d: String, min: String },
    Ratio { pct: String },
}

struct Plan {
    len: f64,
    tabs: Vec<Tab>,
    warns: Vec<Warn>,
}

fn tab_count_for_length(l: f64) -> usize {
    if l <= 200.0 {
        2
    } else if l <= 600.0 {
        3
    } else {
        4
    }
}

/// `planTabsForGroup` (`Gcodetrans.html:1461-1570`).
fn plan_tabs(segs: &[&ASeg], w: f64, ramps: &[&ASeg]) -> Plan {
    let mut items: Vec<(Geom, f64)> = Vec::new();
    let mut l = 0.0;
    for seg in segs {
        if let Some(g) = seg_geom(seg) {
            items.push((g, l));
            l += g.len;
        }
    }
    let mut res = Plan { len: l, tabs: Vec::new(), warns: Vec::new() };
    let (Some(&(first, _)), Some(&(last, _))) = (items.first(), items.last()) else {
        return res;
    };
    let closed = (first.x0 - last.x1).hypot(first.y0 - last.y1) < 0.01;

    let turn_at = |ga: &Geom, gb: &Geom| {
        let ta = tangent(ga, ga.len);
        let tb = tangent(gb, 0.0);
        let c = (ta.x * tb.x + ta.y * tb.y).clamp(-1.0, 1.0);
        c.acos() * 180.0 / std::f64::consts::PI
    };
    let mut corners = Vec::new();
    for pair in items.windows(2) {
        if turn_at(&pair[0].0, &pair[1].0) > 30.0 {
            corners.push(pair[1].1);
        }
    }
    if closed && turn_at(&last, &first) > 30.0 {
        corners.push(0.0);
        corners.push(l);
    }

    let mut forbidden: Vec<(f64, f64)> = Vec::new();
    for rs in ramps {
        let Some(rg) = seg_geom(rs) else { continue };
        let pc = Piece { g: rg, t0: 0.0, t1: rg.len };
        for (g, s0) in &items {
            if g.arc != rg.arc {
                continue;
            }
            for (a, b) in overlap(&pc, g) {
                forbidden.push((s0 + a, s0 + b));
            }
        }
    }

    let n0 = tab_count_for_length(l);
    let mut n = n0;
    let margin = 1.0;
    while n > 1 && (l - 2.0 * margin) / (n as f64) < w + 2.0 {
        n -= 1;
    }
    if l - 2.0 * margin < w + 0.5 {
        res.warns.push(Warn::Short);
        return res;
    }
    if n < n0 {
        res.warns.push(Warn::Reduced { n0, n });
    }

    let lo = w / 2.0 + margin;
    let hi = l - w / 2.0 - margin;
    let spacing = l / n as f64;
    let half_win = (0.3 * spacing).min(40.0);
    let mut centers = Vec::with_capacity(n);
    for k in 0..n {
        let ideal = lo.max(hi.min((k as f64 + 0.5) * spacing));
        let mut best = ideal;
        let mut best_score = f64::NEG_INFINITY;
        let a = lo.max(ideal - half_win);
        let b = hi.min(ideal + half_win);
        let mut s = a;
        // At most 161 candidates (an 80 mm window in 0.5 mm steps). The count is also capped
        // because `s += 0.5` stops changing `s` on absurdly long paths (~1e16 mm).
        for _ in 0..=161 {
            if s.is_nan() || s > b + 1e-9 {
                break;
            }
            let mut clear: f64 = 10.0;
            for &c in &corners {
                clear = clear.min((s - c).abs() - w / 2.0);
                if clear < 0.0 {
                    break;
                }
            }
            let mut score = clear.min(10.0) - 0.01 * (s - ideal).abs();
            if clear < 0.0 {
                score -= 20.0;
            }
            if forbidden.iter().any(|f| s + w / 2.0 > f.0 && s - w / 2.0 < f.1) {
                score -= 100.0;
            }
            if score > best_score {
                best_score = score;
                best = s;
            }
            s += 0.5;
        }
        centers.push(best);
    }

    for sc in centers {
        let s0 = sc - w / 2.0;
        let s1 = sc + w / 2.0;
        let mut pieces = Vec::new();
        let mut ctr = None;
        for (g, is0) in &items {
            let e = is0 + g.len;
            if sc >= *is0 && sc <= e && ctr.is_none() {
                ctr = Some(point_at(g, sc - is0));
            }
            if e <= s0 || *is0 >= s1 {
                continue;
            }
            pieces.push(Piece { g: *g, t0: (s0 - is0).max(0.0), t1: g.len.min(s1 - is0) });
        }
        res.tabs.push(Tab { s0, s1, center: ctr.unwrap_or(Point::new(first.x0, first.y0)), pieces });
    }

    let min_gap = (2.0 * w).max(10.0);
    let mut worst_gap = f64::INFINITY;
    let mut worst_euc = f64::INFINITY;
    let nt = res.tabs.len();
    if nt >= 2 {
        for i in 0..nt {
            let a = &res.tabs[i];
            let b = &res.tabs[(i + 1) % nt];
            let gap = if i + 1 < nt {
                b.s0 - a.s1
            } else if closed {
                b.s0 + l - a.s1
            } else {
                f64::INFINITY
            };
            worst_gap = worst_gap.min(gap);
        }
    }
    for i in 0..nt {
        for j in i + 1..nt {
            worst_euc = worst_euc.min(res.tabs[i].center.distance(res.tabs[j].center));
        }
    }
    if worst_gap < min_gap {
        res.warns.push(Warn::Gap { gap: js_to_fixed(worst_gap, 1), min: js_to_fixed(min_gap, 0) });
    }
    let min_euc = (1.5 * w).max(12.0);
    if worst_euc < min_euc && worst_gap >= min_gap {
        res.warns.push(Warn::Near { d: js_to_fixed(worst_euc, 1), min: js_to_fixed(min_euc, 0) });
    }
    let ratio = nt as f64 * w / l;
    if ratio > 0.4 {
        res.warns.push(Warn::Ratio { pct: js_to_fixed(ratio * 100.0, 0) });
    }
    res
}

/// `splitSegmentWithTabs` (`Gcodetrans.html:1573-1622`): cuts a flat segment into pieces that
/// rise to `bridge_z` over each tab.
fn split_segment(seg: &ASeg, tabs: &[Tab], bridge_z: f64, plunge_f: f64) -> Vec<ASeg> {
    let Some(g) = seg_geom(seg) else { return vec![*seg] };
    let mut iv: Vec<(f64, f64)> = Vec::new();
    for tb in tabs {
        for pc in &tb.pieces {
            iv.extend(overlap(pc, &g));
        }
    }
    if iv.is_empty() {
        return vec![*seg];
    }
    iv.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut merged: Vec<(f64, f64)> = Vec::with_capacity(iv.len());
    for x in iv {
        match merged.last_mut() {
            Some(m) if x.0 <= m.1 + 1e-4 => m.1 = m.1.max(x.1),
            _ => merged.push(x),
        }
    }
    let base_z = seg.to.z;
    let mk = |t0: f64, t1: f64, z0: f64, z1: f64, is_tab: bool, has_z: bool, piece0: bool| {
        let a = point_at(&g, t0);
        let b = point_at(&g, t1);
        ASeg {
            from: Point3::new(a.x, a.y, z0),
            to: Point3::new(b.x, b.y, z1),
            center: if g.arc { Some(Point::new(g.cx, g.cy)) } else { None },
            r_word: None,
            home: false,
            is_tab,
            has_z,
            piece0,
            ..*seg
        }
    };
    let vert = |t: f64, z0: f64, z1: f64, f: f64| {
        let p = point_at(&g, t);
        ASeg {
            kind: Kind::G1,
            from: Point3::new(p.x, p.y, z0),
            to: Point3::new(p.x, p.y, z1),
            f,
            center: None,
            r_word: None,
            home: false,
            is_tab: true,
            has_z: true,
            piece0: false,
            ..*seg
        }
    };
    let mut out = Vec::new();
    let mut cur = 0.0;
    let mut first_piece = true;
    for m in merged {
        if m.0 > cur + 1e-4 {
            let z0 = if first_piece { seg.from.z } else { base_z };
            out.push(mk(cur, m.0, z0, base_z, false, first_piece && seg.has_z, first_piece && seg.piece0));
        }
        out.push(vert(m.0, base_z, bridge_z, seg.f));
        out.push(mk(m.0, m.1, bridge_z, bridge_z, true, true, false));
        out.push(vert(m.1, bridge_z, base_z, plunge_f));
        first_piece = false;
        cur = m.1;
    }
    if cur < g.len - 1e-4 {
        out.push(mk(cur, g.len, base_z, base_z, false, false, false));
    }
    out
}

/// English text of a tab warning, word for word as GORDIX Studio shows it.
fn warn_diag(w: &Warn, name: &str, no: usize, at: Point, len: f64, width: f64) -> Diagnostic {
    let l = js_to_fixed(len, 1);
    let wv = js_num(width);
    let (code, msg) = match w {
        Warn::Short => {
            ("gcode.tab.too_short", format!("{name}: path is only {l} mm, too short for a {wv} mm tab. No tab added"))
        }
        Warn::Reduced { n0, n } => {
            ("gcode.tab.reduced", format!("{name}: path ({l} mm) is short, tab count reduced from {n0} to {n}"))
        }
        Warn::Gap { gap, min } => (
            "gcode.tab.too_close",
            format!("{name}: tabs are too close (min clear gap {gap} mm, recommended >= {min} mm)"),
        ),
        Warn::Near { d, min } => (
            "gcode.tab.too_near",
            format!(
                "{name}: two tabs are only {d} mm apart in straight line (recommended >= {min} mm). Part is too small/narrow"
            ),
        ),
        Warn::Ratio { pct } => {
            ("gcode.tab.ratio", format!("{name}: tabs occupy {pct}% of the path, the part will be hard to remove"))
        }
    };
    let mut d = Diagnostic::warning(code, msg)
        .arg("contour", no)
        .arg("x", js_to_fixed(at.x, 1))
        .arg("y", js_to_fixed(at.y, 1))
        .at(at);
    d = d.arg("length", l).arg("width", wv);
    match w {
        Warn::Short => d,
        Warn::Reduced { n0, n } => d.arg("from", n0).arg("to", n),
        Warn::Gap { gap, min } => d.arg("gap", gap).arg("min", min),
        Warn::Near { d: dist, min } => d.arg("distance", dist).arg("min", min),
        Warn::Ratio { pct } => d.arg("percent", pct),
    }
}

/// Result of adding tabs.
pub(crate) struct TabResult {
    pub segs: Vec<ASeg>,
    pub warnings: Vec<Diagnostic>,
    pub tab_count: usize,
}

/// `applyTabsToPaths` (`Gcodetrans.html:1640-1730`).
pub(crate) fn apply_tabs(path: Vec<ASeg>, width: f64, height: f64, plunge_f: f64) -> TabResult {
    let mut result: Vec<ASeg> = Vec::with_capacity(path.len());
    let mut warnings = Vec::new();
    let mut tab_count = 0;
    let mut contour_no = 0;
    let mut run: Vec<ASeg> = Vec::new();
    let is_xy_cut = |s: &ASeg| matches!(s.kind, Kind::G1 | Kind::G2 | Kind::G3);

    let mut flush = |run: &mut Vec<ASeg>, result: &mut Vec<ASeg>| {
        if run.is_empty() {
            return;
        }
        let zd = run.iter().map(|s| s.to.z).fold(f64::INFINITY, f64::min);
        if zd.is_nan() || zd >= -0.01 {
            result.append(run);
            return;
        }
        let is_final_flat = |s: &ASeg| {
            is_xy_cut(s) && (s.from.z - zd).abs() < 0.01 && (s.to.z - zd).abs() < 0.01 && seg_geom(s).is_some()
        };
        let ramps: Vec<&ASeg> =
            run.iter().filter(|s| is_xy_cut(s) && (s.from.z - s.to.z).abs() > 0.01 && seg_geom(s).is_some()).collect();
        let mut groups: Vec<Vec<&ASeg>> = Vec::new();
        let mut open = false;
        for s in run.iter() {
            if is_final_flat(s) {
                if !open {
                    groups.push(Vec::new());
                    open = true;
                }
                if let Some(g) = groups.last_mut() {
                    g.push(s);
                }
            } else {
                open = false;
            }
        }
        let bridge_z = (zd + height).min(0.0);
        let mut all_tabs: Vec<Tab> = Vec::new();
        for gs in &groups {
            let plan = plan_tabs(gs, width, &ramps);
            if plan.len < 3.0 {
                continue;
            }
            contour_no += 1;
            let start = gs.first().map(|s| s.from.xy()).unwrap_or_default();
            let name = format!("Contour #{contour_no} (X{} Y{})", js_to_fixed(start.x, 1), js_to_fixed(start.y, 1));
            for w in &plan.warns {
                warnings.push(warn_diag(w, &name, contour_no, start, plan.len, width));
            }
            if bridge_z > -0.001 && !plan.tabs.is_empty() {
                let depth = js_to_fixed(zd.abs(), 1);
                let h = js_num(height);
                warnings.push(
                    Diagnostic::warning(
                        "gcode.tab.too_high",
                        format!(
                            "{name}: tab height {h} mm >= cutting depth {depth} mm, tab reaches the material surface (not cut through at all)"
                        ),
                    )
                    .arg("contour", contour_no)
                    .arg("x", js_to_fixed(start.x, 1))
                    .arg("y", js_to_fixed(start.y, 1))
                    .arg("height", h)
                    .arg("depth", depth)
                    .at(start),
                );
            }
            tab_count += plan.tabs.len();
            all_tabs.extend(plan.tabs);
        }
        for seg in run.drain(..) {
            let flat = (seg.from.z - seg.to.z).abs() < 0.01;
            if !all_tabs.is_empty() && flat && is_xy_cut(&seg) && seg.to.z < bridge_z - 0.001 {
                result.extend(split_segment(&seg, &all_tabs, bridge_z, plunge_f));
            } else {
                result.push(seg);
            }
        }
    };

    for seg in path {
        if seg.home || seg.kind == Kind::G0 {
            flush(&mut run, &mut result);
            result.push(seg);
        } else {
            run.push(seg);
        }
    }
    flush(&mut run, &mut result);

    // Drop a tab's "down" immediately followed by the next tab's "up" at the same point.
    let vertical = |s: &ASeg| (s.from.x - s.to.x).abs() < 1e-4 && (s.from.y - s.to.y).abs() < 1e-4;
    let mut clean = Vec::with_capacity(result.len());
    let mut i = 0;
    while i < result.len() {
        let cur = result[i];
        if cur.is_tab
            && vertical(&cur)
            && cur.from.z > cur.to.z
            && let Some(next) = result.get(i + 1)
            && next.is_tab
            && vertical(next)
            && next.to.z > next.from.z
            && (cur.to.x - next.from.x).abs() < 1e-4
            && (cur.to.y - next.from.y).abs() < 1e-4
        {
            i += 2;
            continue;
        }
        clean.push(cur);
        i += 1;
    }
    TabResult { segs: clean, warnings, tab_count }
}
