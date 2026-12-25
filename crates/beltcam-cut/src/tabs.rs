//! Holding tabs: where they go on a path, how the path is split around them, and the
//! warnings GORDIX Studio shows for them.
//!
//! Ported from `CNC.html:480-489` (count by length, width/height clamps, tab top),
//! `:493-587` (`planTabsForPath`), `:589-616` (`buildTabbedPath`) and `:657-677`
//! (`collectTabWarnings`). One change: besides sharp corners (> 35 degrees within +-1 mm, as
//! the page), tabs also keep off tight curves (radius below [`MIN_TAB_RADIUS`]) when the path
//! has room for them elsewhere near their ideal spot.

use beltcam_core::{Diagnostic, Point};

/// Curves tighter than this radius (mm) count as corners when placing tabs.
pub const MIN_TAB_RADIUS: f64 = 10.0;

/// Number of tabs for a path of length `l` (`tabCountForLength`, `CNC.html:480`).
pub fn tab_count_for_length(l: f64) -> usize {
    if l <= 200.0 {
        2
    } else if l <= 600.0 {
        3
    } else {
        4
    }
}

/// One tab, as arc-length positions along the path.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TabSpan {
    /// Distance along the path where the tab starts (mm).
    pub s0: f64,
    /// Distance along the path where the tab ends (mm).
    pub s1: f64,
    /// Point at the middle of the tab.
    pub center: Point,
}

/// A tab warning, before it is turned into a [`Diagnostic`].
#[derive(Clone, Debug, PartialEq)]
pub enum TabWarn {
    /// The path is too short for even one tab; none is added.
    Short,
    /// The path is short, so `n` tabs are used instead of `n0`.
    Reduced {
        /// Tabs the length would call for.
        n0: usize,
        /// Tabs that fit.
        n: usize,
    },
    /// Two tabs are closer along the path than `min` (mm).
    Gap {
        /// Smallest clear gap between tabs (mm).
        gap: f64,
        /// Recommended gap (mm).
        min: f64,
    },
    /// Two tabs are closer in a straight line than `min` (mm): the part is small or narrow.
    Near {
        /// Smallest straight-line distance between tab centres (mm).
        d: f64,
        /// Recommended distance (mm).
        min: f64,
    },
    /// Tabs take more than 40 % of the path.
    Ratio {
        /// Share of the path covered by tabs (percent).
        pct: f64,
    },
}

/// Result of planning tabs on one path.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TabPlan {
    /// Path length (mm).
    pub length: f64,
    /// Distance along the path at each point (mm), same length as the path.
    pub cum: Vec<f64>,
    /// The tabs, in path order.
    pub spans: Vec<TabSpan>,
    /// Warnings about the tabs.
    pub warns: Vec<TabWarn>,
    /// Tabs the length calls for.
    pub n0: usize,
    /// Tabs placed.
    pub n: usize,
}

fn point_at(path: &[Point], cum: &[f64], s: f64) -> Point {
    let l = cum.last().copied().unwrap_or(0.0);
    let s = s.clamp(0.0, l);
    if path.len() < 2 {
        return path.first().copied().unwrap_or(Point::ZERO);
    }
    let (mut lo, mut hi) = (0usize, cum.len() - 1);
    while hi - lo > 1 {
        let m = (lo + hi) >> 1;
        if cum[m] <= s {
            lo = m;
        } else {
            hi = m;
        }
    }
    let seg = cum[hi] - cum[lo];
    let t = if seg > 1e-9 { (s - cum[lo]) / seg } else { 0.0 };
    path[lo].lerp(path[hi], t)
}

fn turn_deg(pb: Point, p: Point, pa: Point) -> Option<f64> {
    let v1 = p - pb;
    let v2 = pa - p;
    let (n1, n2) = (v1.length(), v2.length());
    if n1 < 1e-6 || n2 < 1e-6 {
        return None;
    }
    let c = (v1.dot(v2) / (n1 * n2)).clamp(-1.0, 1.0);
    Some(c.acos().to_degrees())
}

/// Plans tabs of width `w` on `path` (a polyline; closed loops repeat the first point).
pub fn plan_tabs(path: &[Point], w: f64) -> TabPlan {
    let mut res = TabPlan::default();
    if path.len() < 3 {
        return res;
    }
    let mut cum = vec![0.0];
    for i in 1..path.len() {
        cum.push(cum[i - 1] + path[i].distance(path[i - 1]));
    }
    let l = cum[cum.len() - 1];
    res.length = l;
    let closed = path[0].distance(path[path.len() - 1]) < 0.01;
    let pat = |s: f64| point_at(path, &cum, s);

    // Corners: turn > 35 deg between the chords 1 mm back and 1 mm ahead (the page). Tight
    // curves: turn above what an arc of MIN_TAB_RADIUS makes there (look / radius radians).
    // Outside offsets round every sharp corner to the tool radius, which the page's 35 deg
    // test does not see (a 3.175 mm radius turns only 18 deg).
    let look = 1.0;
    let tight_deg = (look / MIN_TAB_RADIUS).to_degrees();
    let mut corners: Vec<f64> = Vec::new();
    let mut tight: Vec<f64> = Vec::new();
    for i in 1..path.len() - 1 {
        let s = cum[i];
        let Some(a) = turn_deg(pat(s - look), path[i], pat(s + look)) else { continue };
        if a > 35.0 && corners.last().is_none_or(|&c| s - c > 0.5) {
            corners.push(s);
        }
        if a > tight_deg {
            tight.push(s);
        }
    }
    if closed && let Some(a) = turn_deg(pat(l - look), path[0], pat(look)) {
        if a > 35.0 {
            corners.push(0.0);
            corners.push(l);
        }
        if a > tight_deg {
            tight.push(0.0);
            tight.push(l);
        }
    }

    let n0 = tab_count_for_length(l);
    let mut n = n0;
    let margin = 1.0;
    while n > 1 && (l - 2.0 * margin) / (n as f64) < w + 2.0 {
        n -= 1;
    }
    if l - 2.0 * margin < w + 0.5 {
        res.warns.push(TabWarn::Short);
        res.cum = cum;
        return res;
    }
    res.n0 = n0;
    res.n = n;
    if n < n0 {
        res.warns.push(TabWarn::Reduced { n0, n });
    }

    let lo = w / 2.0 + margin;
    let hi = l - w / 2.0 - margin;
    let spacing = l / n as f64;
    let half_win = (0.3 * spacing).min(40.0);
    // Scores a candidate centre against a corner list (`CNC.html:550-560`).
    let clearance = |s: f64, list: &[f64]| {
        let mut clear: f64 = 10.0;
        for &c in list {
            clear = clear.min((s - c).abs() - w / 2.0);
            if clear < 0.0 {
                break;
            }
        }
        clear
    };
    let best_in = |ideal: f64, list: &[f64]| {
        let a = lo.max(ideal - half_win);
        let b = hi.min(ideal + half_win);
        let (mut best, mut best_score, mut best_clear) = (ideal, f64::NEG_INFINITY, f64::NEG_INFINITY);
        let steps = (((b - a) / 0.5).floor().max(0.0) as usize).min(10_000);
        for k in 0..=steps {
            let s = a + k as f64 * 0.5;
            if s > b + 1e-9 {
                break;
            }
            let clear = clearance(s, list);
            let mut score = clear.min(10.0) - 0.01 * (s - ideal).abs();
            if clear < 0.0 {
                score -= 20.0;
            }
            if score > best_score {
                best_score = score;
                best = s;
                best_clear = clear;
            }
        }
        (best, best_clear)
    };
    let mut all: Vec<f64> = corners.clone();
    all.extend(tight.iter().copied());
    all.sort_by(f64::total_cmp);
    for k in 0..n {
        let ideal = lo.max(hi.min((k as f64 + 0.5) * spacing));
        let (s_all, clear_all) = best_in(ideal, &all);
        let best = if clear_all >= 0.0 { s_all } else { best_in(ideal, &corners).0 };
        res.spans.push(TabSpan { s0: best - w / 2.0, s1: best + w / 2.0, center: pat(best) });
    }

    let min_gap = (2.0 * w).max(10.0);
    let t = &res.spans;
    let mut worst_gap = f64::INFINITY;
    let mut worst_euc = f64::INFINITY;
    if t.len() >= 2 {
        for i in 0..t.len() {
            let (a, b) = (t[i], t[(i + 1) % t.len()]);
            let gap = if i + 1 < t.len() {
                b.s0 - a.s1
            } else if closed {
                b.s0 + l - a.s1
            } else {
                f64::INFINITY
            };
            worst_gap = worst_gap.min(gap);
        }
    }
    for i in 0..t.len() {
        for j in i + 1..t.len() {
            worst_euc = worst_euc.min(t[i].center.distance(t[j].center));
        }
    }
    if worst_gap < min_gap {
        res.warns.push(TabWarn::Gap { gap: worst_gap, min: min_gap });
    }
    let min_euc = (1.5 * w).max(12.0);
    if worst_euc < min_euc && worst_gap >= min_gap {
        res.warns.push(TabWarn::Near { d: worst_euc, min: min_euc });
    }
    let ratio = t.len() as f64 * w / l;
    if ratio > 0.4 {
        res.warns.push(TabWarn::Ratio { pct: ratio * 100.0 });
    }
    res.cum = cum;
    res
}

/// `buildTabbedPath`: the path with each tab's ends inserted twice (same XY, flag off/on) so
/// the Z moves at tab ends are vertical. `flags[j]` is true where the tool is at tab height.
pub fn build_tabbed(path: &[Point], plan: &TabPlan) -> (Vec<Point>, Vec<bool>) {
    let mut pts = Vec::with_capacity(path.len() + 4 * plan.spans.len());
    let mut flags = Vec::with_capacity(pts.capacity());
    if path.is_empty() || plan.cum.len() != path.len() {
        return (path.to_vec(), vec![false; path.len()]);
    }
    pts.push(path[0]);
    flags.push(false);
    let mut inside = false;
    for i in 0..path.len() - 1 {
        let (sa, sb) = (plan.cum[i], plan.cum[i + 1]);
        let (a, b) = (path[i], path[i + 1]);
        let seg = sb - sa;
        let mut events: Vec<(f64, bool)> = Vec::new();
        for sp in &plan.spans {
            if sp.s0 >= sa && sp.s0 < sb {
                events.push((sp.s0, true));
            }
            if sp.s1 > sa && sp.s1 <= sb {
                events.push((sp.s1, false));
            }
        }
        events.sort_by(|x, y| x.0.total_cmp(&y.0));
        for (s, start) in events {
            let t = if seg > 1e-9 { (s - sa) / seg } else { 0.0 };
            let p = a.lerp(b, t);
            if start {
                pts.push(p);
                flags.push(false);
                pts.push(p);
                flags.push(true);
                inside = true;
            } else {
                pts.push(p);
                flags.push(true);
                pts.push(p);
                flags.push(false);
                inside = false;
            }
        }
        if let Some(last) = pts.last()
            && last.distance(b) > 1e-6
        {
            pts.push(b);
            flags.push(inside);
        }
    }
    (pts, flags)
}

fn f1(v: f64) -> String {
    format!("{v:.1}")
}

/// Turns tab warnings for one path into diagnostics with GORDIX Studio's English text.
pub fn diagnostics(
    part_id: usize,
    path_no: Option<usize>,
    plan: &TabPlan,
    w: f64,
    tab_h: f64,
    depth: f64,
) -> Vec<Diagnostic> {
    let name = match path_no {
        Some(k) => format!("Part #{part_id}-{k}"),
        None => format!("Part #{part_id}"),
    };
    let base = |code: &str, msg: String| {
        let mut d = Diagnostic::warning(code, msg).arg("part", part_id);
        if let Some(k) = path_no {
            d = d.arg("path", k);
        }
        d
    };
    let l = f1(plan.length);
    let mut out = Vec::new();
    for warn in &plan.warns {
        out.push(match warn {
            TabWarn::Short => base(
                "cut.tab.short",
                format!("{name}: path is only {l} mm, too short for a {w} mm tab. No tab added"),
            )
            .arg("length", &l)
            .arg("width", w),
            TabWarn::Reduced { n0, n } => base(
                "cut.tab.reduced",
                format!("{name}: path ({l} mm) is short, tab count reduced from {n0} to {n}"),
            )
            .arg("length", &l)
            .arg("from", n0)
            .arg("to", n),
            TabWarn::Gap { gap, min } => base(
                "cut.tab.gap",
                format!("{name}: tabs are too close (min clear gap {} mm, recommended >= {:.0} mm)", f1(*gap), min),
            )
            .arg("gap", f1(*gap))
            .arg("min", format!("{min:.0}")),
            TabWarn::Near { d, min } => base(
                "cut.tab.near",
                format!(
                    "{name}: two tabs are only {} mm apart in a straight line (recommended >= {:.0} mm). Part is too small/narrow",
                    f1(*d),
                    min
                ),
            )
            .arg("distance", f1(*d))
            .arg("min", format!("{min:.0}")),
            TabWarn::Ratio { pct } => base(
                "cut.tab.ratio",
                format!("{name}: tabs occupy {pct:.0}% of the path, the part will be hard to remove"),
            )
            .arg("percent", format!("{pct:.0}")),
        });
    }
    if depth > 0.0 && tab_h >= depth - 0.001 && !plan.spans.is_empty() {
        out.push(
            base(
                "cut.tab.too_high",
                format!(
                    "{name}: tab height {tab_h} mm >= cutting depth {depth} mm, tab reaches the material surface (not cut through)"
                ),
            )
            .arg("height", tab_h)
            .arg("depth", depth),
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect_loop(w: f64, h: f64) -> Vec<Point> {
        let mut v =
            vec![Point::new(0., 0.), Point::new(w, 0.), Point::new(w, h), Point::new(0., h), Point::new(0., 0.)];
        v = v.windows(2).flat_map(|s| (0..100).map(move |k| s[0].lerp(s[1], k as f64 / 100.0))).collect();
        v.push(Point::new(0., 0.));
        v
    }

    #[test]
    fn count_by_length() {
        assert_eq!(tab_count_for_length(200.0), 2);
        assert_eq!(tab_count_for_length(200.1), 3);
        assert_eq!(tab_count_for_length(600.0), 3);
        assert_eq!(tab_count_for_length(601.0), 4);
        let p = plan_tabs(&rect_loop(100., 50.), 5.0);
        assert_eq!(p.spans.len(), 3);
        assert!(p.warns.is_empty());
    }

    #[test]
    fn tabs_avoid_corners() {
        // 100 x 50 rectangle, first tab ideally at s = 50 (mid bottom edge), far from corners.
        let path = rect_loop(100., 50.);
        let p = plan_tabs(&path, 5.0);
        for sp in &p.spans {
            for c in [0.0, 100.0, 150.0, 250.0, 300.0] {
                assert!((sp.s0 - c).abs() > 2.4 && (sp.s1 - c).abs() > 2.4, "{sp:?}");
            }
        }
    }

    #[test]
    fn tabs_avoid_tight_curves_when_there_is_room() {
        // A straight 60 mm edge, a tight r=4 quarter arc, then another straight 60 mm edge.
        let mut path: Vec<Point> = (0..=600).map(|i| Point::new(i as f64 * 0.1, 0.)).collect();
        for k in 1..=60 {
            let a = -std::f64::consts::FRAC_PI_2 + k as f64 / 60.0 * std::f64::consts::FRAC_PI_2;
            path.push(Point::new(60. + 4. * a.cos(), 4. + 4. * a.sin()));
        }
        for i in 1..=600 {
            path.push(Point::new(64., 4. + i as f64 * 0.1));
        }
        let p = plan_tabs(&path, 5.0);
        let arc = (60.0, 60.0 + 4.0 * std::f64::consts::FRAC_PI_2);
        // the ideal centre of the first tab is L/4 ~ 31; the second ~ 94, which is clear too;
        // nothing may overlap the arc
        for sp in &p.spans {
            assert!(sp.s1 < arc.0 - 1e-6 || sp.s0 > arc.1 + 1e-6, "{sp:?} overlaps arc {arc:?}");
        }
    }

    #[test]
    fn short_paths_warn() {
        let tiny: Vec<Point> = (0..=20)
            .map(|k| {
                let a = k as f64 / 20.0 * std::f64::consts::TAU;
                Point::new(0.8 * a.cos(), 0.8 * a.sin())
            })
            .collect();
        let p = plan_tabs(&tiny, 5.0);
        assert_eq!(p.warns, vec![TabWarn::Short]);
        assert!(p.spans.is_empty());
        let d = diagnostics(3, None, &p, 5.0, 2.0, 3.0);
        assert_eq!(d[0].code, "cut.tab.short");
        assert!(d[0].message.starts_with("Part #3: path is only 5.0 mm"));
    }

    #[test]
    fn build_inserts_vertical_steps() {
        let path = rect_loop(100., 50.);
        let plan = plan_tabs(&path, 5.0);
        let (pts, flags) = build_tabbed(&path, &plan);
        assert_eq!(pts.len(), flags.len());
        let rises = flags.windows(2).filter(|f| !f[0] && f[1]).count();
        assert_eq!(rises, 3);
        let mut w = 0.0;
        for i in 1..pts.len() {
            if flags[i] && flags[i - 1] {
                w += pts[i].distance(pts[i - 1]);
            }
        }
        assert!((w - 15.0).abs() < 1e-6, "{w}");
    }
}
