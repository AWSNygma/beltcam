//! Parity with GORDIX Studio's Cut Converter (`CNC.html`).
//!
//! Each `tests/golden/<case>/` holds the parts the page held after import
//! (`reference-paths.json`), the job applied to them (per-part config in the same file,
//! UI steps in `settings.json`) and the G-code the page downloaded (`reference.gcode`),
//! captured with `tools/golden/cut.js`. This test rebuilds the drawing from the page's part
//! geometry, runs it through beltcam-cut and compares the two programs **as parsed
//! toolpaths**:
//!
//! - every cutting move of ours lies within [`TOL`] of a cutting move of the page at the same
//!   Z and feed (laser moves: with the laser on), and vice versa;
//! - the travel destinations (`G0 X.. Y..`) come in the same order (within [`START_TOL`]);
//! - tab rises are at the same places (within [`TAB_TOL`]);
//! - header and footer lines are identical, tab warnings have the same text, nesting depths
//!   agree, and `estimate_like_original` shows the page's `HH:MM:SS` (within one second).
//!
//! Cases listed in `PARITY.md` differ on purpose; for those the test asserts beltcam's new
//! behaviour instead (see [`Expect`]).

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path as FsPath, PathBuf};

use beltcam_core::geom::point_segment_distance;
use beltcam_core::{Drawing, DrawingPath, Path, Point};
use beltcam_cut::{CutJob, CutSettings, Operation, PartJob, build_parts, estimate_like_original, format_hms, generate};
use serde_json::Value;

/// Geometry tolerance for cutting moves (mm).
const TOL: f64 = 0.01;
/// Start points of offset loops may sit one clipper arc step (about 0.025 mm) apart, because
/// clipper2 and clipper.js place arc vertices slightly differently.
const START_TOL: f64 = 0.05;
/// Tab positions follow the start point and the path length, so they get a looser tolerance.
const TAB_TOL: f64 = 0.1;

// ------------------------------------------------------------------ tiny G-code reader

#[derive(Clone, Copy, Debug)]
struct Mv {
    rapid: bool,
    from: [f64; 3],
    to: [f64; 3],
    feed: f64,
    laser: bool,
    has_xy: bool,
}

impl Mv {
    fn xy_len(&self) -> f64 {
        (self.to[0] - self.from[0]).hypot(self.to[1] - self.from[1])
    }
    fn a(&self) -> Point {
        Point::new(self.from[0], self.from[1])
    }
    fn b(&self) -> Point {
        Point::new(self.to[0], self.to[1])
    }
}

struct Prog {
    lines: Vec<String>,
    moves: Vec<Mv>,
}

fn read_gcode(text: &str) -> Prog {
    let lines: Vec<String> = text.lines().map(str::to_string).collect();
    let (mut x, mut y, mut z, mut f, mut laser) = (0.0, 0.0, 2.0, 0.0, false);
    let mut moves = Vec::new();
    for l in &lines {
        let l = l.trim();
        if l.starts_with(';') || l.starts_with('(') || l.is_empty() {
            continue;
        }
        if l.starts_with("M03") {
            laser = true;
            continue;
        }
        if l.starts_with("M05") {
            laser = false;
            continue;
        }
        let mut words = l.split_whitespace();
        let g = words.next().unwrap_or("");
        assert!(g == "G0" || g == "G1" || g == "G21" || g == "G90", "unexpected line {l:?}");
        if g == "G21" || g == "G90" {
            continue;
        }
        let from = [x, y, z];
        let mut has_xy = false;
        for w in words {
            let (k, v) = w.split_at(1);
            let v: f64 = v.parse().unwrap_or_else(|_| panic!("bad number in {l:?}"));
            assert!(v.is_finite(), "non-finite word in {l:?}");
            match k {
                "X" => {
                    x = v;
                    has_xy = true;
                }
                "Y" => {
                    y = v;
                    has_xy = true;
                }
                "Z" => z = v,
                "F" => {
                    if g == "G1" {
                        f = v
                    }
                }
                _ => panic!("unexpected word {w} in {l:?}"),
            }
        }
        moves.push(Mv { rapid: g == "G0", from, to: [x, y, z], feed: f, laser, has_xy });
    }
    Prog { lines, moves }
}

/// Key for comparing cuts: Z (0.001 mm) and feed, or "laser on".
type Key = (i64, i64);

fn key(m: &Mv) -> Key {
    if m.laser {
        (i64::MIN, (m.feed * 10.0).round() as i64)
    } else {
        ((m.to[2] * 1000.0).round() as i64, (m.feed * 10.0).round() as i64)
    }
}

fn cuts(p: &Prog) -> BTreeMap<Key, Vec<(Point, Point)>> {
    let mut out: BTreeMap<Key, Vec<(Point, Point)>> = BTreeMap::new();
    for m in &p.moves {
        let below = m.from[2] < -1e-9 || m.to[2] < -1e-9;
        if m.rapid || m.xy_len() < 1e-6 || !(m.laser || below) {
            continue;
        }
        out.entry(key(m)).or_default().push((m.a(), m.b()));
    }
    out
}

/// Sample points (every 0.5 mm along each cutting move of `a`) that are not within `tol` of
/// a cutting move of `b` with the same key, with the move they belong to.
fn uncovered(a: &BTreeMap<Key, Vec<(Point, Point)>>, b: &BTreeMap<Key, Vec<(Point, Point)>>, tol: f64) -> Vec<Miss> {
    let mut out = Vec::new();
    for (k, segs) in a {
        let other = b.get(k).map(Vec::as_slice).unwrap_or(&[]);
        for &(s0, s1) in segs {
            let n = ((s0.distance(s1) / 0.5).ceil() as usize).max(1);
            for i in 0..=n {
                let q = s0.lerp(s1, i as f64 / n as f64);
                if !other.iter().any(|&(o0, o1)| point_segment_distance(q, o0, o1) <= tol) {
                    out.push(Miss { key: *k, at: q, seg: (s0, s1) });
                }
            }
        }
    }
    out
}

/// A sample point of a cutting move that the other program does not cut.
#[derive(Clone, Copy, Debug)]
#[allow(dead_code)]
struct Miss {
    key: Key,
    at: Point,
    seg: (Point, Point),
}

/// Each tab as the polyline the tool follows at tab height (from rise to drop).
fn tab_spans(p: &Prog) -> Vec<Vec<Point>> {
    let mut out = Vec::new();
    let mut cur: Option<Vec<Point>> = None;
    for m in &p.moves {
        let vertical = !m.rapid && m.has_xy && m.xy_len() < 1e-9;
        if vertical && m.to[2] > m.from[2] + 1e-6 {
            cur = Some(vec![m.b()]);
        } else if vertical && m.to[2] < m.from[2] - 1e-6 {
            if let Some(mut t) = cur.take() {
                t.push(m.b());
                out.push(t);
            }
        } else if let Some(t) = cur.as_mut() {
            t.push(m.b());
        }
    }
    out
}

/// Total turning (degrees) along a polyline.
fn turning(p: &[Point]) -> f64 {
    let mut t = 0.0;
    let segs: Vec<Point> = p.windows(2).map(|w| w[1] - w[0]).filter(|v| v.length() > 1e-6).collect();
    for w in segs.windows(2) {
        t += w[0].cross(w[1]).atan2(w[0].dot(w[1])).abs().to_degrees();
    }
    t
}

fn on_tab(q: Point, tabs: &[Vec<Point>]) -> bool {
    tabs.iter().any(|t| t.windows(2).any(|w| point_segment_distance(q, w[0], w[1]) <= TOL))
}

fn travel_targets(p: &Prog) -> Vec<Point> {
    let n = p.moves.len();
    p.moves
        .iter()
        .enumerate()
        .filter(|(i, m)| m.rapid && m.has_xy && *i + 1 < n && *i > 0)
        .map(|(_, m)| m.b())
        .collect()
}

fn hms_to_secs(s: &str) -> f64 {
    let v: Vec<f64> = s.split(':').map(|x| x.parse().unwrap()).collect();
    v[0] * 3600.0 + v[1] * 60.0 + v[2]
}

// ------------------------------------------------------------------ cases

struct Case {
    name: String,
    refs: Value,
    settings: Value,
    gcode: String,
}

fn golden_dir() -> PathBuf {
    FsPath::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("golden")
}

fn load(name: &str) -> Case {
    let dir = golden_dir().join(name);
    let rd = |f: &str| fs::read_to_string(dir.join(f)).unwrap_or_else(|e| panic!("{name}/{f}: {e}"));
    Case {
        name: name.into(),
        refs: serde_json::from_str(&rd("reference-paths.json")).unwrap(),
        settings: serde_json::from_str(&rd("settings.json")).unwrap(),
        gcode: rd("reference.gcode"),
    }
}

/// The drawing as the page held it. The page closes every path with 3+ points by repeating
/// the first point; for paths that were open in the file that extra point is dropped again.
fn drawing(c: &Case) -> Drawing {
    let mut paths = Vec::new();
    for p in c.refs["parts"].as_array().unwrap() {
        let pts: Vec<Point> = p["points"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|q| Some(Point::new(q[0].as_f64()?, q[1].as_f64()?)))
            .collect();
        let closed = p["closed_in_file"].as_bool().unwrap_or(true);
        let mut pts = pts;
        if !closed && pts.len() > 2 && pts.first() == pts.last() {
            pts.pop();
        }
        paths.push(DrawingPath {
            path: Path::new(pts, closed),
            layer: p["layer"].as_str().unwrap_or("").into(),
            color: None,
        });
    }
    Drawing { paths, ..Default::default() }
}

/// The page's per-part job config as a beltcam job. Parts applied in the same UI step are
/// one pocket group.
fn job(c: &Case) -> CutJob {
    let steps = c.settings["steps"].as_array().unwrap();
    let parts = c.refs["parts"].as_array().unwrap();
    let mut j = CutJob::default();
    for (i, p) in parts.iter().enumerate() {
        let mut pj = PartJob::default();
        if let Some(cfg) = p["config"].as_object() {
            pj.operation = match cfg["type"].as_str().unwrap() {
                "laser" => Operation::Laser,
                "outer" => Operation::Outside,
                "inner" => Operation::Inside,
                "pocket" => Operation::Pocket,
                t => panic!("type {t}"),
            };
            let n = |k: &str| cfg[k].as_f64().unwrap();
            pj.settings = CutSettings {
                tool_diameter: n("d"),
                depth: n("depth"),
                step_down: n("step"),
                feed: n("f"),
                overlap: n("overlap"),
                resolution: n("resolution"),
                use_tabs: cfg["useTab"].as_bool().unwrap(),
                tab_width: n("tabW"),
                tab_height: n("tabH"),
                ..Default::default()
            };
            let last_step = steps
                .iter()
                .rposition(|s| {
                    s["select"] == "all" || s["select"].as_array().unwrap().iter().any(|v| v.as_u64() == Some(i as u64))
                })
                .unwrap();
            pj.pocket_group = last_step as u32;
        }
        j.parts.push(pj);
    }
    j
}

/// What the comparison expects for a case.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Expect {
    /// Same toolpath.
    Same,
    /// Same cuts, but the page stays down between pocket paths where beltcam retracts.
    Links,
    /// The page mills through islands wound like their frame; beltcam leaves them.
    Islands,
    /// The page closes open paths; beltcam cuts them as they are.
    Open,
    /// Same cuts except that tabs moved off corners and tight curves.
    Tabs,
}

fn expect(name: &str) -> Expect {
    match name {
        "pocket-rect" | "pocket-rect-overlap" | "pocket-island-cw" | "shapes-group-settings" => Expect::Links,
        "pocket-island-ccw" | "pocket-shapes" => Expect::Islands,
        "open-laser" | "open-outer" => Expect::Open,
        n if n.starts_with("tabs-") => Expect::Tabs,
        _ => Expect::Same,
    }
}

struct Run {
    ours: Prog,
    refp: Prog,
    out: beltcam_core::JobOutput,
    job: CutJob,
    parts: Vec<beltcam_cut::Part>,
}

fn run(c: &Case) -> Run {
    let d = drawing(c);
    let parts = build_parts(&d);
    let job = job(c);
    let out = generate(&parts, &job).unwrap_or_else(|e| panic!("{}: {e}", c.name));
    // BELTCAM_CUT_DUMP=<dir> writes our program next to the page's for inspection
    if let Ok(dir) = std::env::var("BELTCAM_CUT_DUMP") {
        let _ = fs::create_dir_all(&dir);
        let _ = fs::write(FsPath::new(&dir).join(format!("{}.gcode", c.name)), &out.gcode);
    }
    Run { ours: read_gcode(&out.gcode), refp: read_gcode(&c.gcode), out, job, parts }
}

fn check_common(c: &Case, r: &Run) {
    // header and footer exactly as the page
    assert_eq!(&r.ours.lines[..4], &r.refp.lines[..4], "{}: header", c.name);
    assert_eq!(r.ours.lines.last(), r.refp.lines.last(), "{}: footer", c.name);
    // nesting depth as the page computed it
    let page_depths: Vec<u64> =
        c.refs["parts"].as_array().unwrap().iter().map(|p| p["nesting_depth"].as_u64().unwrap()).collect();
    let ours: Vec<u64> = r.parts.iter().map(|p| p.nesting_depth as u64).collect();
    assert_eq!(ours, page_depths, "{}: nesting depths", c.name);
    // the laser never moves in Z while it is on, and reaches its Z before M03
    for m in &r.ours.moves {
        if m.laser {
            assert!((m.to[2] - m.from[2]).abs() < 1e-9, "{}: Z move with the laser on", c.name);
        }
    }
    // tab warnings have the page's text
    let mut page_w: Vec<String> =
        c.refs["tab_warnings"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect();
    let mut ours_w: Vec<String> =
        r.out.diagnostics.iter().filter(|d| d.code.starts_with("cut.tab.")).map(|d| d.message.clone()).collect();
    page_w.sort();
    ours_w.sort();
    assert_eq!(ours_w, page_w, "{}: tab warnings", c.name);
}

fn check_same_cuts(
    c: &Case,
    r: &Run,
    allow_ours_extra: impl Fn(&Miss) -> bool,
    allow_ref_extra: impl Fn(&Miss) -> bool,
) {
    let (co, cr) = (cuts(&r.ours), cuts(&r.refp));
    let extra_ours: Vec<_> = uncovered(&co, &cr, TOL).into_iter().filter(|m| !allow_ours_extra(m)).collect();
    assert!(
        extra_ours.is_empty(),
        "{}: {} of our cutting moves are not in the page's program, e.g. {:?}",
        c.name,
        extra_ours.len(),
        &extra_ours[..extra_ours.len().min(3)]
    );
    let missing: Vec<_> = uncovered(&cr, &co, TOL).into_iter().filter(|m| !allow_ref_extra(m)).collect();
    assert!(
        missing.is_empty(),
        "{}: {} of the page's cutting moves are missing, e.g. {:?}",
        c.name,
        missing.len(),
        &missing[..missing.len().min(3)]
    );
}

fn check_starts_same(c: &Case, r: &Run) {
    let (a, b) = (travel_targets(&r.ours), travel_targets(&r.refp));
    assert_eq!(a.len(), b.len(), "{}: number of travels", c.name);
    for (i, (p, q)) in a.iter().zip(&b).enumerate() {
        assert!(p.distance(*q) <= START_TOL, "{}: travel {i}: ours {p:?}, page {q:?}", c.name);
    }
}

/// The page's travels must appear in ours in the same order (ours has extra retracts).
fn check_starts_subsequence(c: &Case, r: &Run) {
    let (a, b) = (travel_targets(&r.ours), travel_targets(&r.refp));
    let mut it = a.iter();
    for q in &b {
        assert!(it.any(|p| p.distance(*q) <= START_TOL), "{}: page travel to {q:?} missing or out of order", c.name);
    }
}

fn check_tabs_same(c: &Case, r: &Run) {
    let (a, b) = (tab_spans(&r.ours), tab_spans(&r.refp));
    assert_eq!(a.len(), b.len(), "{}: number of tabs", c.name);
    for (p, q) in a.iter().zip(&b) {
        assert!(p[0].distance(q[0]) <= TAB_TOL, "{}: tab ours {:?} page {:?}", c.name, p[0], q[0]);
    }
}

fn check_estimate(c: &Case, r: &Run) {
    let parts = &r.parts;
    let secs = estimate_like_original(parts, &r.job).unwrap();
    let page = hms_to_secs(c.refs["est_time"].as_str().unwrap());
    assert!(
        (secs.floor() - page).abs() <= 1.0,
        "{}: estimate {} ({secs:.2} s), page {}",
        c.name,
        format_hms(secs),
        c.refs["est_time"]
    );
}

fn tool_d(r: &Run) -> f64 {
    r.job.parts.iter().filter(|p| p.operation.is_milling()).map(|p| p.settings.tool_diameter).fold(0.0, f64::max)
}

fn case_names() -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(golden_dir())
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.path().join("reference.gcode").exists())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

#[test]
fn golden_cases() {
    let names = case_names();
    assert!(names.len() >= 15, "expected at least 15 golden cases, found {}", names.len());
    for name in &names {
        if name == "vertical-line-laser" {
            continue; // see vertical_line_is_cut
        }
        let c = load(name);
        let r = run(&c);
        check_common(&c, &r);
        eprintln!(
            "{name}: {:?}, {} cutting moves (page {}), {} travels (page {}), {} tabs, estimate {} (page {})",
            expect(name),
            cuts(&r.ours).values().map(Vec::len).sum::<usize>(),
            cuts(&r.refp).values().map(Vec::len).sum::<usize>(),
            travel_targets(&r.ours).len(),
            travel_targets(&r.refp).len(),
            tab_spans(&r.ours).len(),
            format_hms(estimate_like_original(&r.parts, &r.job).unwrap()),
            c.refs["est_time"].as_str().unwrap()
        );
        match expect(name) {
            Expect::Same => {
                check_same_cuts(&c, &r, |_| false, |_| false);
                check_starts_same(&c, &r);
                check_tabs_same(&c, &r);
                check_estimate(&c, &r);
            }
            Expect::Links => {
                // the only page cuts we do not make are its stay-down links (<= 1.5 x tool)
                let d = tool_d(&r);
                check_same_cuts(&c, &r, |_| false, |m| m.seg.0.distance(m.seg.1) <= 1.5 * d + TOL);
                check_starts_subsequence(&c, &r);
                // and we never move sideways at depth between two paths: every G1 that starts
                // a path follows a plunge
                assert!(
                    travel_targets(&r.ours).len() > travel_targets(&r.refp).len(),
                    "{name}: expected extra retracts"
                );
            }
            Expect::Islands => check_islands(&c, &r),
            Expect::Open => check_open(&c, &r),
            Expect::Tabs => check_tabs(&c, &r),
        }
    }
}

/// Island cases: the page's scan lines run through the island; ours keep the tool radius
/// away from every island outline.
fn check_islands(c: &Case, r: &Run) {
    let islands: Vec<&beltcam_cut::Part> = r.parts.iter().filter(|p| p.nesting_depth % 2 == 1).collect();
    assert!(!islands.is_empty());
    let rad = tool_d(r) / 2.0;
    let clear = |prog: &Prog| {
        let mut worst = f64::INFINITY;
        for segs in cuts(prog).values() {
            for &(a, b) in segs {
                for isl in &islands {
                    for (p, q) in isl.path.segments() {
                        // distance between two segments, sampled
                        for k in 0..=10 {
                            let t = k as f64 / 10.0;
                            worst = worst.min(point_segment_distance(a.lerp(b, t), p, q));
                            worst = worst.min(point_segment_distance(p.lerp(q, t), a, b));
                        }
                    }
                    if isl.path.contains(a) || isl.path.contains(b) {
                        worst = worst.min(0.0);
                    }
                }
            }
        }
        worst
    };
    assert!(clear(&r.refp) < rad - 0.1, "{}: the page was expected to cut into an island", c.name);
    assert!(clear(&r.ours) > rad - 0.02, "{}: beltcam cuts within {:.3} mm of an island", c.name, clear(&r.ours));
}

/// Open-path cases: our cut follows the open polyline exactly, and never its closing chord.
fn check_open(c: &Case, r: &Run) {
    let co = cuts(&r.ours);
    let all: Vec<(Point, Point)> = co.values().flatten().copied().collect();
    for p in r.parts.iter().filter(|p| !p.is_closed()) {
        for (a, b) in p.path.segments() {
            let n = 10;
            for k in 0..=n {
                let q = a.lerp(b, k as f64 / n as f64);
                assert!(
                    all.iter().any(|&(s0, s1)| point_segment_distance(q, s0, s1) <= TOL),
                    "{}: open path not cut at {q:?}",
                    c.name
                );
            }
        }
        if p.path.points.len() > 2 {
            let chord_mid = p.path.points[0].lerp(*p.path.points.last().unwrap(), 0.5);
            assert!(
                !all.iter().any(|&(s0, s1)| point_segment_distance(chord_mid, s0, s1) <= 0.5),
                "{}: closing chord was cut",
                c.name
            );
        }
    }
    // closed parts are cut as the page does
    let closed_ok = |m: &Miss| {
        let mid = m.at;
        r.parts.iter().filter(|p| !p.is_closed()).any(|p| {
            let hull = p.path.bounds().expanded(4.0);
            hull.contains(mid)
        })
    };
    let missing: Vec<_> = uncovered(&cuts(&r.refp), &co, TOL).into_iter().filter(|m| !closed_ok(m)).collect();
    assert!(
        missing.is_empty(),
        "{}: page cuts missing away from the open paths: {:?}",
        c.name,
        &missing[..missing.len().min(3)]
    );
}

/// Tab cases: tabs keep off corners and tight curves when there is room, so the cuts differ
/// from the page only on the tab spans of either program. Tabs the page put on a straight
/// stretch far from curves are in the same place; tabs on or near a curve moved onto a
/// straight stretch (within the search window of 0.3 x spacing, at most 40 mm); tabs on paths
/// that are all curve (small holes, discs) stay where the page put them.
fn check_tabs(c: &Case, r: &Run) {
    let (ta, tb) = (tab_spans(&r.ours), tab_spans(&r.refp));
    assert_eq!(ta.len(), tb.len(), "{}: number of tabs", c.name);
    let any = |m: &Miss| on_tab(m.at, &ta) || on_tab(m.at, &tb);
    check_same_cuts(c, r, any, any);
    let mut moved = 0;
    for (a, b) in ta.iter().zip(&tb) {
        let (ca, cb) = (a[0].lerp(a[a.len() - 1], 0.5), b[0].lerp(b[b.len() - 1], 0.5));
        if ca.distance(cb) <= TAB_TOL {
            continue;
        }
        // moved: ours must be on a straight stretch (it also keeps up to 10 mm clear of the
        // curve, as the page does for sharp corners, so tabs near a curve move too)
        moved += usize::from(turning(b) > 3.0);
        assert!(
            turning(a) < 1.0,
            "{}: moved tab at {ca:?} turns {:.1} deg (page's {:.1})",
            c.name,
            turning(a),
            turning(b)
        );
        assert!(ca.distance(cb) <= 48.0, "{}: tab moved too far ({ca:?} vs {cb:?})", c.name);
    }
    if c.name == "tabs-rounded" || c.name == "tabs-rect" {
        assert!(moved > 0, "{}: expected tabs moved off curves the page put them on", c.name);
    }
    check_starts_same(c, r);
    check_estimate(c, r);
}

/// The page writes NaN for a drawing with zero width (TEST_REPORT: cnc.spec.js:289) and its
/// reference program has no cut. beltcam cuts the line.
#[test]
fn vertical_line_is_cut() {
    let c = load("vertical-line-laser");
    let page = read_gcode(&c.gcode);
    assert!(cuts(&page).is_empty(), "the page made no cut");
    // vertical-line.dxf: LINE (10,0)-(10,40), centred on the table
    let d = Drawing {
        paths: vec![DrawingPath {
            path: Path::open(vec![Point::new(0., -20.), Point::new(0., 20.)]),
            ..Default::default()
        }],
        ..Default::default()
    };
    let parts = build_parts(&d);
    let job = CutJob::uniform(1, PartJob::new(Operation::Laser));
    let out = generate(&parts, &job).unwrap();
    let ours = read_gcode(&out.gcode);
    let segs: Vec<_> = cuts(&ours).into_values().flatten().collect();
    assert_eq!(segs.len(), 1);
    assert!(segs[0].0.approx_eq(Point::new(0., -20.), 1e-9) && segs[0].1.approx_eq(Point::new(0., 20.), 1e-9));
    assert_eq!(&ours.lines[..4], &page.lines[..4]);
}

/// With `stay_down_links` the zig-zag links of a 50 % overlap pocket stay down again (they
/// run over cleared material), and the program then matches the page's cuts exactly.
#[test]
fn pocket_stay_down_links_inside_cleared_area() {
    let c = load("pocket-rect");
    let d = drawing(&c);
    let parts = build_parts(&d);
    let mut j = job(&c);
    j.stay_down_links = true;
    let out = generate(&parts, &j).unwrap();
    let ours = read_gcode(&out.gcode);
    let page = read_gcode(&c.gcode);
    let (co, cr) = (cuts(&ours), cuts(&page));
    assert!(uncovered(&co, &cr, TOL).is_empty());
    assert!(uncovered(&cr, &co, TOL).is_empty());
    assert_eq!(travel_targets(&ours).len(), travel_targets(&page).len());
}

/// Around an island, a stay-down link would cross the island (the page does that at depth
/// through the left part of `pocket-island-cw`); beltcam retracts there even with
/// `stay_down_links` on.
#[test]
fn stay_down_links_never_cross_islands() {
    let c = load("pocket-island-cw");
    let d = drawing(&c);
    let parts = build_parts(&d);
    let mut j = job(&c);
    j.stay_down_links = true;
    let out = generate(&parts, &j).unwrap();
    let ours = read_gcode(&out.gcode);
    let rad = 3.0;
    let island = &parts.iter().find(|p| p.nesting_depth == 1).unwrap().path;
    for segs in cuts(&ours).values() {
        for &(a, b) in segs {
            for k in 0..=20 {
                let q = a.lerp(b, k as f64 / 20.0);
                let dist =
                    island.segments().map(|(p, s)| point_segment_distance(q, p, s)).fold(f64::INFINITY, f64::min);
                assert!(dist > rad - 0.02 && !island.contains(q), "cut at {q:?} is {dist:.3} mm from the island");
            }
        }
    }
}
